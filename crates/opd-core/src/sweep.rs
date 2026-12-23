// SPDX-License-Identifier: GPL-3.0-or-later
//! Design sweeps (maintainer's review 2026-10-24, R3 "should switching frequency be optimised for efficiency?" and P3
//! "it looks like we have duty to spare, how to optimise?"): the whole design redone at each value of one
//! parameter, the way the app does it (power stage suggestion, transformer turns, gap and wires on the chosen
//! core, leakage, clamp), then the loss budget and the stresses at Vin min and max, full load. One pass (the
//! losses are not fed back), so the efficiencies are a little optimistic and comparable with each other.

use crate::budget::{self, Parts, Thermal};
use crate::capacitors as caps;
use crate::flyback::{self, operate, suggest, Design, Spec};
use crate::magnetics as mag;
use crate::rectifier::Rectifier;
use crate::switching as sw;

/// What is swept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    /// Switching frequency (Hz).
    Fsw,
    /// Maximum duty at Vin min (sets V_R).
    Dmax,
}

impl Param {
    pub fn name(self) -> &'static str {
        match self {
            Param::Fsw => "Switching frequency",
            Param::Dmax => "Max duty cycle",
        }
    }

    /// The values swept around `current`: frequency 0.5× to 2× in 13 log steps (and the current value),
    /// max duty 0.30 to 0.60 in steps of 0.025 (and the current value).
    pub fn values(self, current: f64) -> Vec<f64> {
        let mut v: Vec<f64> = match self {
            Param::Fsw => (0..13).map(|i| current * 2f64.powf(-1.0 + i as f64 / 6.0)).collect(),
            Param::Dmax => (0..13).map(|i| 0.30 + 0.025 * i as f64).collect(),
        };
        if !v.iter().any(|x| (x / current - 1.0).abs() < 1e-6) {
            v.push(current);
        }
        v.sort_by(f64::total_cmp);
        v
    }
}

/// Where the clamp's leakage comes from at each point (as on tab 4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Leak {
    /// From the winding build of each point (1 % of Lp without a transformer).
    Estimate,
    /// This share of each point's Lp (%).
    PercentOfLp(f64),
    /// A fixed (measured) value (H).
    Fixed(f64),
}

/// Everything held fixed while one parameter moves.
pub struct Inputs<'a> {
    /// The requirements without fed-back losses.
    pub spec: &'a Spec,
    /// The transformer template: core, material, insulation, wire kinds and limits; turns, gap and wires are
    /// suggested again at each point. `None`: no transformer (its losses are left out).
    pub transformer: Option<&'a mag::Build>,
    /// When the B peak limit follows the suggestion: the core-loss share of the output power it uses.
    pub bpk_auto: Option<f64>,
    pub switching: &'a sw::Build,
    pub rectifiers: &'a [Rectifier],
    pub capacitors: Option<&'a caps::Build>,
    pub thermal: &'a Thermal,
    pub sense: f64,
    pub leak: Leak,
}

/// One design of the sweep.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub x: f64,
    pub v_r: f64,
    pub lp: f64,
    /// Primary and secondary turns and the gap (m); empty without a transformer.
    pub n1: u32,
    pub ns: Vec<u32>,
    pub gap: f64,
    /// Peak flux (T, the larger of Vin min and max).
    pub b_pk: f64,
    /// Efficiency and total loss (W) at Vin min and Vin max, full load.
    pub eff: [f64; 2],
    pub p_loss: [f64; 2],
    /// FET drain voltage at turn-off, Vin max (V), and its derated limit.
    pub v_ds: f64,
    pub v_ds_limit: f64,
    /// Largest rectifier reverse voltage (V), Vin max.
    pub v_rev: f64,
    /// Hottest transformer and FET junction temperature (°C; `None` = runs away).
    pub t_transformer: Option<f64>,
    pub tj_fet: f64,
    /// Which checks fail: "power stage", "transformer", "switching", "temperatures".
    pub issues: Vec<&'static str>,
}

/// The design with `param` set to `x`.
pub fn point(i: &Inputs, param: Param, x: f64) -> Point {
    let mut spec = i.spec.clone();
    spec.extra = None;
    match param {
        Param::Fsw => spec.fsw = x,
        Param::Dmax => spec.dmax = x,
    }
    let target = suggest(&spec);
    let mut issues = Vec::new();
    if !flyback::check(&spec, &target).is_empty() {
        issues.push("power stage");
    }
    let mut build = i.transformer.cloned();
    let (s, d): (Spec, Design) = match &mut build {
        Some(b) => {
            if let Some(share) = i.bpk_auto {
                b.bpk_max = mag::bpk_limit(&spec, &target, b, share).value();
            }
            let g = mag::suggest(&spec, &target, b);
            b.primary.turns = g.n1;
            b.primary.d = g.d[0];
            for (k, w) in b.secondaries.iter_mut().enumerate() {
                w.turns = g.ns[k];
                w.d = g.d[k + 1];
            }
            b.gap = g.gap.unwrap_or(0.0);
            if !mag::check(&spec, &target, b).is_empty() {
                issues.push("transformer");
            }
            b.as_built(&spec)
        }
        None => (spec.clone(), target),
    };
    let leak = match i.leak {
        Leak::Estimate => build.as_ref().and_then(|b| mag::leakage(b, &s)).unwrap_or(0.01 * d.lp),
        Leak::PercentOfLp(p) => p / 100.0 * d.lp,
        Leak::Fixed(l) => l,
    };
    let mut swb = i.switching.clone();
    swb.leakage = leak;
    if !sw::check(&s, &d, &swb).is_empty() {
        issues.push("switching");
    }
    let parts = Parts { transformer: build.as_ref(), switching: &swb, rectifiers: i.rectifiers, capacitors: i.capacitors, thermal: i.thermal, sense: i.sense };
    if !budget::check(&s, &d, &parts).is_empty() {
        issues.push("temperatures");
    }
    let (lo, hi) = (budget::budget(&s, &d, &parts, s.vin_min, 1.0), budget::budget(&s, &d, &parts, s.vin_max, 1.0));
    let op_hi = operate(&s, &d, s.vin_max, 1.0);
    let b_pk = build.as_ref().map_or(0.0, |b| {
        [s.vin_min, s.vin_max].iter().map(|&v| mag::evaluate(b, &s, &operate(&s, &d, v, 1.0)).b_pk).fold(0.0, f64::max)
    });
    let t_transformer = match (lo.t_transformer, hi.t_transformer) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ if build.is_some() => None,
        _ => Some(0.0),
    };
    Point {
        x,
        v_r: d.v_r,
        lp: d.lp,
        n1: build.as_ref().map_or(0, |b| b.primary.turns),
        ns: build.as_ref().map_or(Vec::new(), |b| b.secondaries.iter().map(|w| w.turns).collect()),
        gap: build.as_ref().map_or(0.0, |b| b.gap),
        b_pk,
        eff: [lo.efficiency, hi.efficiency],
        p_loss: [lo.p_loss, hi.p_loss],
        v_ds: sw::evaluate(&s, &d, &swb, &op_hi).v_off,
        v_ds_limit: swb.derating * swb.fet.vds_max,
        v_rev: op_hi.secondaries.iter().map(|x| x.v_diode_reverse.abs()).fold(0.0, f64::max),
        t_transformer,
        tj_fet: lo.tj_fet.max(hi.tj_fet),
        issues,
    }
}

/// The whole sweep.
pub fn run(i: &Inputs, param: Param) -> Vec<Point> {
    let current = match param {
        Param::Fsw => i.spec.fsw,
        Param::Dmax => i.spec.dmax,
    };
    param.values(current).into_iter().map(|x| point(i, param, x)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{Mode, Output};
    use crate::magnetics::{Core, LossFit, Material, RhoBand, Wire};
    use crate::switching::Fet;

    fn spec() -> Spec {
        Spec {
            vin_min: 100.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 3.0, vf: 0.5 }],
            main: 0, extra: None,
        }
    }

    /// Made-up ETD39-size core and a ferrite-like material (no vendor data in this crate).
    fn build() -> mag::Build {
        let core = Core {
            family: "X".into(), size: "X39".into(), le: 92e-3, ae: 125e-6, amin: 123e-6, ve: 11.5e-6, lleg: 28e-3,
            bcf: 25e-3, hw: 6.3e-3, lav: 69e-3, materials: vec!["M".into()],
        };
        let fit = LossFit { cm: 2.0, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = Material {
            name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 1e6,
            resistivity: vec![RhoBand { f_max: 2e6, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        };
        mag::Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.25, gap: 0.0,
            min_gap: 0.05e-3, primary: Wire::new(1, 0.5e-3, 1), secondaries: vec![Wire::new(1, 0.5e-3, 1)], split: true,
        }
    }

    #[test]
    fn frequency_and_duty_sweeps() {
        let s = spec();
        let b = build();
        let swb = sw::Build::new(Fet::example(), suggest(&s).lp);
        let rects: Vec<Rectifier> = s.outputs.iter().map(Rectifier::new).collect();
        let th = Thermal::default();
        let i = Inputs { spec: &s, transformer: Some(&b), bpk_auto: Some(mag::CORE_LOSS_OF_POWER), switching: &swb, rectifiers: &rects, capacitors: None, thermal: &th, sense: 0.0, leak: Leak::Estimate };
        let f = run(&i, Param::Fsw);
        assert_eq!(f.len(), 13, "the current value is one of the steps");
        assert!(f.iter().all(|p| p.eff[0] > 0.5 && p.eff[0] < 1.0 && p.n1 > 0), "{:?}", f.iter().map(|p| p.eff).collect::<Vec<_>>());
        // Higher frequency: smaller Lp, fewer primary turns.
        assert!(f.last().unwrap().lp < f[0].lp && f.last().unwrap().n1 < f[0].n1);
        let d = run(&i, Param::Dmax);
        // More duty: higher V_R, so more FET stress and less rectifier stress.
        let (a, z) = (&d[0], d.last().unwrap());
        assert!(z.v_r > a.v_r && z.v_ds > a.v_ds && z.v_rev < a.v_rev, "{a:?} {z:?}");
        // The point at the current values is the design the app would make: V_R as built, the target's within the
        // whole-turn rounding.
        let here = point(&i, Param::Fsw, s.fsw);
        assert!((here.v_r / suggest(&s).v_r - 1.0).abs() < 0.05, "{} vs {}", here.v_r, suggest(&s).v_r);
    }
}
