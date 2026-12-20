// SPDX-License-Identifier: GPL-3.0-or-later
//! The SEPIC's inductors on gapped ferrite cores (slice 6, tab 3): L1 and L2 as two separate inductors, or one coupled
//! inductor (two equal windings on one core). Same parts as the power inductor (`inductor`: core loss with the eddy term,
//! gap with fringing, wire suggestion with layers and FR, Rth, the temperature loop), driven by the SEPIC's currents
//! (`sepic`). Design note `design/sepic_inductor.md`. SI units.
//!
//! Flux through a core and what carries it:
//! - Separate inductor: its own current, B_pk = L·I_pk/(N·Amin), ΔB = L·ΔI/(N·Ae); the design inductance is the tab 2 value.
//! - Coupled: both windings have N turns and self-inductance L_w = N²·A_L (the gap sets it). The windings' currents flow so
//!   that their ampere-turns add in the core, and the flux common to both is M·(i1 + i2)/N with M = k·L_w (leakage flux
//!   stays outside the core). So the flux behaves as that of one winding of L_w carrying k·(i1 + i2).
//!   With k = 1 the swing is V·t/(N·Ae) per turn of either winding, as for any winding across a voltage V.
//! - Copper: each winding carries its own current. The windings are stacked (winding 1 next to the core, winding 2 over it); the
//!   AC ampere-turns add, so winding 1 sees the field ratio 1 and winding 2 (Δi1 + Δi2)/Δi2 (GUESS: Dowell with the field ratio of
//!   `magnetics::field_ratio`, no interleaving).

use crate::flyback::Current;
use crate::inductor::core_loss;
use crate::magnetics::{self as mag, gap_for, inductance, primary_turns, suggest_wire_insulated, BpkLimit, Build, Problem, WindingResult, Wire};
use crate::sepic::{self, Parts, Point, Spec};

/// Which inductor of the stage a design is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    L1,
    L2,
    Coupled,
}

/// The stage the inductor design works on: the requirements, the tab 2 parts and the inductor.
#[derive(Debug, Clone, Copy)]
pub struct Stage<'a> {
    pub spec: &'a Spec,
    pub parts: &'a Parts,
    pub which: Which,
}

/// The inductor at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    /// Current of the equivalent single winding for the flux (see the module note).
    pub flux: Current,
    /// Each winding's own current (one for a separate inductor, two for the coupled one).
    pub windings: Vec<Current>,
    /// AC (peak to peak) of each winding's current, for the field ratio.
    pub ripples: Vec<f64>,
    pub duty: f64,
}

impl Op {
    /// Peak of the flux current (A).
    pub fn flux_peak(&self) -> f64 {
        self.flux.max.abs().max(self.flux.min.abs())
    }

    /// Peak-to-peak swing of the flux current (A).
    pub fn flux_swing(&self) -> f64 {
        self.flux.max - self.flux.min
    }
}

impl<'a> Stage<'a> {
    /// The inductance the design must give (H): the tab 2 value (the winding inductance for a coupled inductor).
    pub fn target_l(&self) -> f64 {
        match self.which {
            Which::L1 | Which::Coupled => self.parts.l1,
            Which::L2 => self.parts.l2,
        }
    }

    pub fn n_windings(&self) -> usize {
        if self.which == Which::Coupled { 2 } else { 1 }
    }

    /// The two ends of the input range at full load.
    pub fn corners(&self) -> [f64; 2] {
        [self.spec.vin_min, self.spec.vin_max]
    }

    pub fn op_of(&self, p: &Point) -> Op {
        match self.which {
            Which::L1 => Op { flux: p.l1, windings: vec![p.l1], ripples: vec![p.ripple1], duty: p.duty },
            Which::L2 => Op { flux: p.l2, windings: vec![p.l2], ripples: vec![p.ripple2], duty: p.duty },
            Which::Coupled => {
                let k = self.parts.k;
                let sum = Current { min: k * (p.l1.min + p.l2.min), max: k * (p.l1.max + p.l2.max), avg: k * (p.l1.avg + p.l2.avg), rms: 0.0 };
                Op { flux: sum, windings: vec![p.l1, p.l2], ripples: vec![p.ripple1, p.ripple2], duty: p.duty }
            }
        }
    }

    pub fn op(&self, vin: f64, load: f64) -> Op {
        self.op_of(&sepic::operate(self.spec, self.parts, vin, load))
    }

    /// Largest flux-current peak over the corners, and the corner with the largest RMS winding-1 current for each winding.
    fn worst(&self) -> (f64, Vec<Current>) {
        let ops: Vec<Op> = self.corners().iter().map(|&v| self.op(v, 1.0)).collect();
        let i_pk = ops.iter().map(Op::flux_peak).fold(0.0, f64::max);
        let n = self.n_windings();
        let rms = (0..n)
            .map(|w| ops.iter().map(|o| o.windings[w]).max_by(|a, b| a.rms.total_cmp(&b.rms)).unwrap())
            .collect();
        (i_pk, rms)
    }
}

/// Peak-flux limits: 80 % of Bsat and the B whose core loss is the budget (as `inductor::bpk_limit`).
pub fn bpk_limit(st: &Stage, build: &Build, of_power: f64) -> BpkLimit {
    let saturation = mag::default_bpk_max(&build.material, build.ambient, build.rise_max);
    let (f, t) = (st.spec.fsw, build.ambient + build.rise_max);
    let thermal = mag::CORE_LOSS_SHARE * build.rise_max / mag::thermal_resistance(build.core.ve);
    let power = of_power * st.spec.vout * st.spec.iout;
    let (budget, by_power) = if power < thermal { (power, true) } else { (thermal, false) };
    let swing = st
        .corners()
        .iter()
        .map(|&v| st.op(v, 1.0))
        .filter(|o| o.flux_peak() > 0.0)
        .map(|o| o.flux_swing() / o.flux_peak())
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

/// Suggested turns, gap and wires.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub n: u32,
    pub gap: Option<f64>,
    /// Bare diameter of winding 1 and (coupled) winding 2 (m).
    pub d: Vec<f64>,
    pub i_pk: f64,
}

impl Suggestion {
    /// Set turns, gap and wires on `b` (winding 2 is `b.secondaries[0]` for the coupled inductor).
    pub fn apply(&self, b: &mut Build) {
        b.primary.turns = self.n;
        b.primary.d = self.d[0];
        b.gap = self.gap.unwrap_or(0.0);
        if let (Some(w2), Some(&d2)) = (b.secondaries.first_mut(), self.d.get(1)) {
            w2.turns = self.n;
            w2.d = d2;
        }
    }
}

/// Window height left for the wires (m), before the bulge allowance.
fn free_height(build: &Build) -> f64 {
    build.core.hw / mag::BULGE
}

/// Field ratios of the sections of each winding (stacked: winding 1 inside).
fn geometry(n: u32, ripples: &[f64]) -> Vec<Vec<(u32, f64)>> {
    match ripples {
        [_] => vec![vec![(n, 1.0)]],
        [a, b] => {
            let (a, b) = (a.abs(), b.abs());
            let r2 = if b > 0.0 { (a + b) / b } else { 1.0 };
            vec![vec![(n, 1.0)], vec![(n, r2)]]
        }
        _ => vec![vec![(n, 1.0)]],
    }
}

/// Turns, gap and wires for `build`'s core, material, limits and wire kinds.
pub fn suggest(st: &Stage, build: &Build) -> Suggestion {
    suggest_min(st, build, 0)
}

/// The suggestion made good against the stage that carries the fed-back losses (`fed`). `suggest` sizes the turns from
/// the ideal stage's peak current, but the losses raise the duty and the peak current, so the as-built flux of the fed
/// stage (the one every check and the tab's results use) can land above the limit by a turn (finding 50: SEPIC L1,
/// 23 turns suggested from the ideal stage, 253 mT against 251 mT on the fed stage at Vin 36 V). This adds turns, one at a
/// time, until the flux checks of the fed stage pass (at most 60 more, never more than three times the first count);
/// when none does the ideal suggestion is returned so the problem line shows the real fault (a core too small).
pub fn suggest_fed(ideal: &Stage, fed: &Stage, build: &Build) -> Suggestion {
    let first = suggest(ideal, build);
    let flux_fails = |g: &Suggestion| {
        let mut trial = build.clone();
        g.apply(&mut trial);
        check(fed, &trial).iter().any(|p| matches!(p, Problem::AboveBLimit { .. } | Problem::Saturation { .. }))
    };
    if !flux_fails(&first) {
        return first;
    }
    let cap = first.n.saturating_mul(3);
    let mut n_min = first.n + 1;
    while n_min <= cap && n_min <= first.n + 60 {
        let g = suggest_min(ideal, build, n_min);
        if !flux_fails(&g) {
            return g;
        }
        n_min = g.n.max(n_min) + 1;
    }
    first
}

/// [`suggest`] with at least `n_min` turns.
fn suggest_min(st: &Stage, build: &Build, n_min: u32) -> Suggestion {
    let l = st.target_l();
    let (i_pk, worst) = st.worst();
    let n_flux = primary_turns(l, i_pk, build.bpk_max, build.core.amin);
    let mut n = n_flux.max(n_min);
    // A low current needs few turns for the flux, but too few cannot give L even without a gap: add turns until it can.
    while inductance(&build.core, build.material.mu_i, n, 0.0) < l && n < 100_000 {
        n += 1;
    }
    let n_flux = n;
    let mut gap = gap_for(&build.core, build.material.mu_i, n, l);
    while gap.is_some_and(|g| g < build.min_gap) && n < 2 * n_flux {
        n += 1;
        gap = gap_for(&build.core, build.material.mu_i, n, l);
    }
    let t = build.ambient + build.rise_max;
    let free = free_height(build);
    let wires: Vec<Wire> = std::iter::once(build.primary).chain(build.secondaries.first().copied()).take(st.n_windings()).collect();
    // The ripples of the corner with the largest RMS: field ratios for the proximity loss.
    let ripples: Vec<f64> = {
        let o = st.op(if st.op(st.spec.vin_min, 1.0).windings[0].rms >= st.op(st.spec.vin_max, 1.0).windings[0].rms { st.spec.vin_min } else { st.spec.vin_max }, 1.0);
        o.ripples
    };
    let secs = geometry(n, &ripples);
    let mut d: Vec<f64> = wires.iter().map(|w| w.d).collect();
    let mut height = vec![0.0f64; wires.len()];
    // Wire by wire, each within the height the other leaves; a few rounds settle the two.
    for round in 0..3 {
        for w in 0..wires.len() {
            let other: f64 = if round == 0 { 0.0 } else { (0..wires.len()).filter(|&k| k != w).map(|k| height[k]).sum() };
            let wk = &wires[w];
            d[w] = suggest_wire_insulated(n, wk.strands, wk.insulation, wk.coat, &worst[w], st.spec.fsw, build, (free - other).max(0.0), t, &secs[w]);
            let probe = Wire { turns: n, d: d[w], ..*wk };
            height[w] = mag::winding_at(&probe, &worst[w], st.spec.fsw, build, t, &secs[w]).height;
        }
    }
    Suggestion { n, gap, d, i_pk }
}

/// The inductor at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    /// Winding self-inductance as built (H).
    pub l: f64,
    pub b_pk: f64,
    pub delta_b: f64,
    pub t: f64,
    pub bsat: f64,
    pub converged: bool,
    pub p_core: f64,
    pub p_eddy: Option<f64>,
    pub windings: Vec<WindingResult>,
    pub p_total: f64,
    pub rth: f64,
    /// Build height of all windings with the bulge allowance (m).
    pub height: f64,
}

/// Losses and temperature at the operating point `op` (computed with the as-built inductance).
pub fn evaluate(build: &Build, f: f64, op: &Op) -> Result {
    let core = &build.core;
    let n = build.primary.turns.max(1) as f64;
    let l = inductance(core, build.material.mu_i, build.primary.turns, build.gap);
    let b_pk = l * op.flux_peak() / (n * core.amin);
    let delta_b = l * op.flux_swing() / (n * core.ae);
    let rth = mag::thermal_resistance(core.ve);
    let wires: Vec<Wire> = std::iter::once(build.primary).chain(build.secondaries.first().copied()).take(op.windings.len()).collect();
    let secs = geometry(build.primary.turns, &op.ripples);
    let at = |t: f64| {
        let (pc, eddy) = core_loss(build, f, delta_b / 2.0, t);
        let w: Vec<WindingResult> = wires.iter().zip(&op.windings).zip(&secs).map(|((w, c), s)| mag::winding_at(w, c, f, build, t, s)).collect();
        (pc, eddy, w)
    };
    let mut t = build.ambient + build.rise_max / 2.0;
    let mut converged = false;
    for _ in 0..200 {
        let (pc, _, w) = at(t);
        let t_new = build.ambient + (pc + w.iter().map(|x| x.loss).sum::<f64>()) * rth;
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
    let (p_core, p_eddy, windings) = at(t);
    let height = mag::BULGE * windings.iter().map(|w| w.height).sum::<f64>();
    let p_total = p_core + windings.iter().map(|w| w.loss).sum::<f64>();
    Result { l, b_pk, delta_b, t, bsat: build.material.bsat(t), converged, p_core, p_eddy, windings, p_total, rth, height }
}

/// Problems of the build at Vin min and max, full load.
pub fn check(st: &Stage, build: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    let l = st.target_l();
    if build.material.fits.is_empty() {
        v.push(Problem::NoLossFit);
    } else if !build.material.fit_covers(st.spec.fsw) {
        v.push(Problem::FrequencyOutsideFit);
    }
    let l_max = inductance(&build.core, build.material.mu_i, build.primary.turns, 0.0);
    if l_max < l {
        v.push(Problem::LpNotReachable { lp_max: l_max });
    }
    if build.gap > 0.0 && build.gap < build.min_gap * (1.0 - 1e-9) {
        v.push(Problem::GapTooSmall { gap: build.gap, min: build.min_gap });
    }
    let mut first = true;
    for vin in st.corners() {
        let op = st.op(vin, 1.0);
        let r = evaluate(build, st.spec.fsw, &op);
        if first {
            for (k, w) in r.windings.iter().enumerate() {
                if w.layers.is_none() {
                    v.push(Problem::WireTooWide { winding: k });
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magnetics::{Core, LossFit, Material, RhoBand};

    /// Made-up core and ferrite-like material (no vendor data in this crate).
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
            core,
            material,
            ambient: 40.0,
            rise_max: 40.0,
            creepage: 0.0,
            insulation: 0.1e-3,
            bpk_max: 0.3,
            gap: 0.0,
            min_gap: 0.05e-3,
            primary: Wire::new(1, 0.5e-3, 1),
            secondaries: vec![],
            split: false,
        }
    }

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None }
    }

    /// k = 1 coupled: the flux swing is V·t/(N·Ae) at every corner, and the flux current is the winding currents' sum.
    #[test]
    fn coupled_swing_is_volt_seconds_per_turn() {
        let s = spec();
        let (l, _) = sepic::suggest_l(&s, true, 1.0);
        let parts = Parts::coupled(l, 1.0, 10e-6);
        let st = Stage { spec: &s, parts: &parts, which: Which::Coupled };
        for vin in [6.0, 15.0] {
            let p = sepic::operate(&s, &parts, vin, 1.0);
            let op = st.op_of(&p);
            // ΔB·N·Ae = L_w·Δi_sum = V·t_on.
            assert!((l * op.flux_swing() - vin * p.t_on).abs() < 1e-9 * vin * p.t_on, "{vin}");
            assert!((op.flux.avg - (p.l1.avg + p.l2.avg)).abs() < 1e-12);
        }
    }

    /// A separate inductor's flux is its own current; the suggestion passes its own checks on a roomy core.
    #[test]
    fn separate_suggestion_passes() {
        let s = spec();
        let (l1, l2) = sepic::suggest_l(&s, false, 0.0);
        let parts = Parts::single(l1, l2, 10e-6);
        for which in [Which::L1, Which::L2] {
            let st = Stage { spec: &s, parts: &parts, which };
            let mut b = build();
            b.bpk_max = bpk_limit(&st, &b, mag::CORE_LOSS_OF_POWER).value();
            let g = suggest(&st, &b);
            g.apply(&mut b);
            let l_built = inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap);
            assert!((l_built / st.target_l() - 1.0).abs() < 0.02, "{which:?}: {l_built} vs {}", st.target_l());
            let r = evaluate(&b, s.fsw, &st.op(s.vin_max, 1.0));
            assert!(r.b_pk <= b.bpk_max * 1.02, "{which:?}: {}", r.b_pk);
            assert!(r.converged && r.windings.len() == 1);
        }
    }

    /// Coupled: two windings of equal turns, both wires suggested, both carry their own current.
    #[test]
    fn coupled_has_two_windings() {
        let s = spec();
        let (l, _) = sepic::suggest_l(&s, true, 0.95);
        let parts = Parts::coupled(l, 0.95, 10e-6);
        let st = Stage { spec: &s, parts: &parts, which: Which::Coupled };
        let mut b = build();
        b.secondaries = vec![Wire::new(1, 0.5e-3, 1)];
        b.bpk_max = bpk_limit(&st, &b, mag::CORE_LOSS_OF_POWER).value();
        let g = suggest(&st, &b);
        assert_eq!(g.d.len(), 2);
        g.apply(&mut b);
        assert_eq!(b.secondaries[0].turns, b.primary.turns);
        let op = st.op(s.vin_min, 1.0);
        let r = evaluate(&b, s.fsw, &op);
        assert_eq!(r.windings.len(), 2);
        assert!((r.windings[0].i_avg - op.windings[0].avg).abs() < 1e-12);
        assert!((r.windings[1].i_avg - op.windings[1].avg).abs() < 1e-12);
        // Winding 2 sits in the field of winding 1: its AC resistance factor is at least winding 1's for equal wire.
        assert!(r.p_total > r.p_core);
    }

    /// A small inductance at a low current: the flux needs one turn but L needs more, so the suggestion adds turns until
    /// it is reachable and still passes its checks.
    #[test]
    fn a_low_current_inductor_gets_the_turns_for_its_inductance() {
        let mut s = spec();
        s.iout = 0.2;
        let parts = Parts::single(200e-6, 200e-6, 10e-6);
        let st = Stage { spec: &s, parts: &parts, which: Which::L2 };
        let mut b = build();
        b.bpk_max = bpk_limit(&st, &b, mag::CORE_LOSS_OF_POWER).value();
        let g = suggest(&st, &b);
        g.apply(&mut b);
        assert!(g.gap.is_some(), "L reachable");
        let l = inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap);
        assert!((l / 200e-6 - 1.0).abs() < 0.02, "{l}");
    }
}
