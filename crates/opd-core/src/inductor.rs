// SPDX-License-Identifier: GPL-3.0-or-later
//! Power inductor for the non-isolated stages (slice 2, tab 3): turns, gap, wire, core and copper losses and the
//! temperature, built from the transformer model's parts (`magnetics`: the same core / material library, core-loss
//! fit with the eddy term, gap with fringing, wire suggestion with layers and FR, insulation kinds, Rth = 30.5e-3 ·
//! Ve^−0.54, the temperature loop). An inductor is one winding: the build's `primary`, no secondaries.
//!
//! Flux: B_pk = L·I_pk/(N·Amin) and the swing ΔB = L·ΔI/(N·Ae) (ΔI = I_pk in DCM); the core loss uses b_ac = ΔB/2.
//! Turns: the fewest with B_pk at or below the limit, more until the gap reaches its minimum (as the transformer).
//! The limit follows the transformer's rule: the lower of 80 % of Bsat and the B whose core loss fits the budget.

use std::f64::consts::PI;

use crate::magnetics::{self as mag, gap_for, inductance, primary_turns, suggest_wire_insulated, BpkLimit, Build, Problem, WindingResult};
use crate::nonisolated::{self as ni, Point};

/// The worst inductor current of the full-load corners: (largest peak, the corner with the largest RMS).
fn corners(spec: &ni::Spec, l: f64) -> (f64, Point) {
    let pts: Vec<Point> = [spec.vin_min, spec.vin_max].iter().map(|&v| ni::operate(spec, l, v, 1.0)).collect();
    let i_pk = pts.iter().map(|p| p.inductor.max).fold(0.0, f64::max);
    let worst = pts.into_iter().max_by(|a, b| a.inductor.rms.total_cmp(&b.inductor.rms)).unwrap();
    (i_pk, worst)
}

/// Core loss (hysteresis fit + eddy) of `build`'s core at `f`, AC flux `b_ac` and `t_c` (W), and the eddy part.
pub(crate) fn core_loss(build: &Build, f: f64, b_ac: f64, t_c: f64) -> (f64, Option<f64>) {
    let core = &build.core;
    let hyst = build.material.fit_for(f).map_or(0.0, |fit| fit.pv(f, b_ac, t_c) * core.ve);
    let eddy = build.material.rho(f, t_c).map(|rho| PI * f * f * b_ac * b_ac * core.ae * core.ve / (4.0 * rho));
    (hyst + eddy.unwrap_or(0.0), eddy)
}

/// The peak-flux limits for inductance `l`: 80 % of Bsat, and the B whose core loss is the budget (the lower of
/// `of_power` × the output power and half the allowed loss), at ambient + allowed rise.
pub fn bpk_limit(spec: &ni::Spec, l: f64, build: &Build, of_power: f64) -> BpkLimit {
    let saturation = mag::default_bpk_max(&build.material, build.ambient, build.rise_max);
    let (f, t) = (spec.fsw, build.ambient + build.rise_max);
    let thermal = mag::CORE_LOSS_SHARE * build.rise_max / mag::thermal_resistance(build.core.ve);
    let power = of_power * spec.vout * spec.iout;
    let (budget, by_power) = if power < thermal { (power, true) } else { (thermal, false) };
    let swing = [spec.vin_min, spec.vin_max]
        .iter()
        .map(|&v| ni::operate(spec, l, v, 1.0).inductor)
        .filter(|c| c.max > 0.0)
        .map(|c| (c.max - c.min) / c.max)
        .fold(0.0, f64::max);
    let loss = build.material.fit_for(f).filter(|_| swing > 0.0 && budget > 0.0).map(|_| {
        let (mut lo, mut hi) = (0.0, 1.0);
        if core_loss(build, f, hi, t).0 <= budget {
            lo = hi;
        }
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if core_loss(build, f, mid, t).0 > budget { hi = mid } else { lo = mid }
        }
        2.0 * lo * build.core.ae / (swing * build.core.amin)
    });
    BpkLimit { saturation, budget, by_power, loss }
}

/// Suggested turns, gap and wire.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub n: u32,
    /// `None`: L needs fewer turns than the flux limit allows even without a gap.
    pub gap: Option<f64>,
    /// Bare wire diameter (m).
    pub d: f64,
    pub i_pk: f64,
}

/// Turns, gap and wire for `build`'s core, material, limits and wire kind, for inductance `l`.
pub fn suggest(spec: &ni::Spec, l: f64, build: &Build) -> Suggestion {
    let (i_pk, worst) = corners(spec, l);
    let n_flux = primary_turns(l, i_pk, build.bpk_max, build.core.amin);
    let mut n = n_flux;
    // A low current needs few turns for the flux, but too few cannot give L even without a gap: add turns until it can
    // (the example buck on an ETD44 got 2 turns, 19.4 µH at most, for more than that).
    // Up to 2000 turns (the app's limit); beyond that L stays unreachable, as the check will say.
    while inductance(&build.core, build.material.mu_i, n, 0.0) < l && n < 2000 {
        n += 1;
    }
    if inductance(&build.core, build.material.mu_i, n, 0.0) < l {
        n = n_flux;
    }
    let n_flux = n;
    let mut gap = gap_for(&build.core, build.material.mu_i, n, l);
    while gap.is_some_and(|g| g < build.min_gap) && n < 2 * n_flux {
        n += 1;
        gap = gap_for(&build.core, build.material.mu_i, n, l);
    }
    let w = &build.primary;
    let free = build.core.hw / mag::BULGE;
    let d = suggest_wire_insulated(n, w.strands, w.insulation, w.coat, &worst.inductor, spec.fsw, build, free, build.ambient + build.rise_max, &[(n, 1.0)]);
    Suggestion { n, gap, d, i_pk }
}

/// The inductor at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    /// Inductance as built (turns and gap) (H).
    pub l: f64,
    /// Peak flux in Amin and swing in Ae (T); temperature (°C) and the saturation flux there.
    pub b_pk: f64,
    pub delta_b: f64,
    pub t: f64,
    pub bsat: f64,
    pub converged: bool,
    pub p_core: f64,
    pub p_eddy: Option<f64>,
    pub winding: WindingResult,
    pub p_total: f64,
    pub rth: f64,
    /// Build height with the bulge allowance (m).
    pub height: f64,
}

/// Losses and temperature at the operating point `op` (computed with the as-built inductance).
pub fn evaluate(build: &Build, spec: &ni::Spec, op: &Point) -> Result {
    let core = &build.core;
    let n = build.primary.turns.max(1) as f64;
    let l = inductance(core, build.material.mu_i, build.primary.turns, build.gap);
    let delta_i = op.inductor.max - op.inductor.min.max(0.0);
    let b_pk = l * op.inductor.max / (n * core.amin);
    let delta_b = l * delta_i / (n * core.ae);
    let rth = mag::thermal_resistance(core.ve);
    let at = |t: f64| {
        let (pc, eddy) = core_loss(build, spec.fsw, delta_b / 2.0, t);
        let w = mag::winding_at(&build.primary, &op.inductor, spec.fsw, build, t, &[(build.primary.turns, 1.0)]);
        (pc, eddy, w)
    };
    let mut t = build.ambient + build.rise_max / 2.0;
    let mut converged = false;
    for _ in 0..200 {
        let (pc, _, w) = at(t);
        let t_new = build.ambient + (pc + w.loss) * rth;
        if !t_new.is_finite() || t_new > 1000.0 {
            break;
        }
        if (t_new - t).abs() < 1e-6 {
            t = t_new;
            converged = true;
            break;
        }
        t = t_new;
    }
    let (p_core, p_eddy, winding) = at(t);
    let height = mag::BULGE * winding.height;
    Result { l, b_pk, delta_b, t, bsat: build.material.bsat(t), converged, p_core, p_eddy, p_total: p_core + winding.loss, winding, rth, height }
}

/// Problems of the build for inductance `l`, at Vin min and max, full load.
pub fn check(spec: &ni::Spec, l: f64, build: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    if build.material.fits.is_empty() {
        v.push(Problem::NoLossFit);
    } else if !build.material.fit_covers(spec.fsw) {
        v.push(Problem::FrequencyOutsideFit);
    }
    let l_max = inductance(&build.core, build.material.mu_i, build.primary.turns, 0.0);
    if l_max < l {
        v.push(Problem::LpNotReachable { lp_max: l_max });
    } else {
        let l_built = inductance(&build.core, build.material.mu_i, build.primary.turns, build.gap);
        if l > 0.0 && l_built.is_finite() && (l_built / l - 1.0).abs() > mag::L_TOLERANCE {
            v.push(Problem::InductanceOffTarget { l: l_built, target: l });
        }
    }
    if build.gap > 0.0 && build.gap < build.min_gap * (1.0 - 1e-9) {
        v.push(Problem::GapTooSmall { gap: build.gap, min: build.min_gap });
    }
    let mut first = true;
    for vin in [spec.vin_min, spec.vin_max] {
        let op = ni::operate(spec, l, vin, 1.0);
        let r = evaluate(build, spec, &op);
        if first {
            if r.winding.layers.is_none() {
                v.push(Problem::WireTooWide { winding: 0 });
            }
            if r.height > build.core.hw {
                v.push(Problem::WindowOverfull { height: r.height, hw: build.core.hw });
            }
            first = false;
        }
        if r.b_pk > r.bsat {
            v.push(Problem::Saturation { vin, b_pk: r.b_pk, bsat: r.bsat });
        } else if r.b_pk > build.bpk_max * crate::magnetics::B_LIMIT_OVER {
            v.push(Problem::AboveBLimit { vin, b_pk: r.b_pk, limit: build.bpk_max });
        }
        if !r.converged {
            v.push(Problem::NoThermalEquilibrium { vin });
        } else if r.t - build.ambient > build.rise_max {
            v.push(Problem::TooHot { vin, rise: r.t - build.ambient });
        }
    }
    v
}

/// Copper loss split for display: R_dc·I_avg² and R_ac·I_ac² (W).
pub fn copper_split(w: &WindingResult) -> (f64, f64) {
    let dc = w.rdc * w.i_avg * w.i_avg;
    (dc, w.loss - dc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magnetics::{Core, LossFit, Material, RhoBand, Wire};
    use crate::topology::Topology;

    /// Made-up core (about an E25 / PQ20 size) and a ferrite-like material (no vendor data in this crate).
    fn build() -> Build {
        let core = Core {
            family: "X".into(), size: "X25".into(), le: 58e-3, ae: 52e-6, amin: 50e-6, ve: 3.0e-6, lleg: 16e-3,
            bcf: 15e-3, hw: 4.0e-3, lav: 50e-3, materials: vec!["M".into()],
        };
        let fit = LossFit { cm: 2.0, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = Material {
            name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 1e6,
            resistivity: vec![RhoBand { f_max: 2e6, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        };
        Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.3, gap: 0.0,
            min_gap: 0.05e-3, primary: Wire::new(1, 0.5e-3, 1), secondaries: vec![], split: false,
        }
    }

    /// A big core and a small current: the flux allows only 2 turns, which give less than L even without a gap, so the
    /// suggestion adds turns until L is reachable (the example buck on an ETD44 showed "not reachable").
    #[test]
    fn few_flux_turns_are_not_enough_for_l() {
        let spec = ni::Spec { topology: Topology::Buck, vin_min: 18.0, vin_max: 36.0, vout: 12.0, iout: 2.5, fsw: 200e3, vf: 0.5, ripple: 0.3, extra: None };
        let l = ni::suggest_l(&spec);
        let mut b = build();
        (b.core.le, b.core.ae, b.core.amin, b.core.ve, b.core.lleg, b.core.hw) = (103e-3, 173e-6, 172e-6, 17.8e-6, 22e-3, 9e-3);
        b.material.mu_i = 2300.0;
        let (i_pk, _) = corners(&spec, l);
        // The limit that lets 2 turns carry the flux.
        b.bpk_max = l * i_pk / (1.5 * b.core.amin);
        assert_eq!(primary_turns(l, i_pk, b.bpk_max, b.core.amin), 2);
        assert!(inductance(&b.core, b.material.mu_i, 2, 0.0) < l, "2 turns must fall short of {l}");
        let g = suggest(&spec, l, &b);
        assert!(g.n > 2 && g.gap.is_some(), "{g:?}");
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap();
        assert!(!check(&spec, l, &b).iter().any(|p| matches!(p, Problem::LpNotReachable { .. })));
    }

    #[test]
    fn buck_inductor() {
        let spec = ni::Spec { topology: Topology::Buck, vin_min: 36.0, vin_max: 60.0, vout: 12.0, iout: 4.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        let l = ni::suggest_l(&spec);
        let mut b = build();
        b.bpk_max = bpk_limit(&spec, l, &b, 0.05).value();
        let g = suggest(&spec, l, &b);
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap();
        // The gap was solved for L; B peak at the largest current is within the limit.
        let op = ni::operate(&spec, l, spec.vin_max, 1.0);
        let r = evaluate(&b, &spec, &op);
        assert!((r.l / l - 1.0).abs() < 1e-9, "{} vs {l}", r.l);
        assert!(r.b_pk <= b.bpk_max * (1.0 + 1e-9), "{} > {}", r.b_pk, b.bpk_max);
        // A buck inductor carries mostly DC: the swing is small next to the peak.
        assert!(r.delta_b < 0.5 * r.b_pk);
        assert!(r.converged && r.p_total > 0.0 && r.t > b.ambient);
        // The suggestion leaves the build without problems.
        let p = check(&spec, l, &b);
        assert!(p.is_empty(), "{p:?}");
        let (dc, ac) = copper_split(&r.winding);
        assert!((dc + ac - r.winding.loss).abs() < 1e-12 && dc > ac);
    }

    /// Walk-through 2026-11-10: fewer turns on the same gap gave a fraction of the inductance and no problem was raised.
    #[test]
    fn inductance_off_target_is_a_problem() {
        let spec = ni::Spec { topology: Topology::Buck, vin_min: 36.0, vin_max: 60.0, vout: 12.0, iout: 4.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        let l = ni::suggest_l(&spec);
        let mut b = build();
        b.bpk_max = bpk_limit(&spec, l, &b, 0.05).value();
        let g = suggest(&spec, l, &b);
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap();
        assert!(!check(&spec, l, &b).iter().any(|p| matches!(p, Problem::InductanceOffTarget { .. })));
        // Fewer turns: L falls with N².
        b.primary = Wire::new(g.n - 1, g.d, 1);
        let p = check(&spec, l, &b);
        assert!(p.iter().any(|p| matches!(p, Problem::InductanceOffTarget { l: built, target } if *built < *target)), "{p:?}");
        // A smaller gap raises it past the band the other way.
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap() * 0.5;
        let p = check(&spec, l, &b);
        assert!(p.iter().any(|p| matches!(p, Problem::InductanceOffTarget { l: built, target } if *built > *target)), "{p:?}");
    }
}
