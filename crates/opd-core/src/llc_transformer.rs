// SPDX-License-Identifier: GPL-3.0-or-later
//! LLC transformer and resonant inductor (slice 9, tab 3), built from the transformer model's parts (`magnetics`: core and material library, core-loss fit with the eddy term,
//! wires with layers and FR, Rth, the temperature loop). Design note `design/llc_transformer.md` (assumptions X1-X9).
//!
//! The tank's three elements become hardware here. N1/N2 is the turns ratio. The transformer's open-circuit primary inductance L_p = Lm + L_leak is set by the gap, so the
//! core is gapped to Lm + the leakage. The series inductance Lr is the transformer's leakage plus a separate inductor where the leakage is too small: L_ext = Lr − L_leak.
//!
//! The flux follows the magnetising current, not the input voltage: λ(t) = Lm·i_m(t), B_pk = Lm·I_m,pk/(N1·Amin), ΔB = 2·Lm·I_m,pk/(N1·Ae). It is largest at the lowest
//! operating frequency. The winding's current is the exact tank's RMS, its loss taken at the operating frequency (which varies with the point).
//!
//! The build is `magnetics::Build` with `primary` = N1 and `secondaries` = [N2]; N2 is one half of a centre-tapped secondary (the two halves wound as a pair), else the whole
//! winding. The separate inductor is a `Build` with `primary` = its winding, no secondaries, `primary.turns` = 0 when none is fitted.

use crate::bridge_transformer::leakage_of;
use crate::flyback::Current;
use crate::inductor::core_loss;
use crate::llc::{self, Point, Secondary, Spec};
use crate::magnetics::{self as mag, geometry, inductance, sections, share_wires, suggest_wire_insulated, winding_at, BpkLimit, Build, Insulation, WindingResult, Wire, BULGE};

pub use crate::fwd_transformer::RATIO_TOLERANCE;

/// Largest bare diameter the wire suggestion tries (m): the end of `magnetics::suggest_wire_insulated`'s scan.
pub use crate::bridge_transformer::WIRE_SCAN_MAX;

/// Largest gap the suggestion uses (m): the range of the gap field.
const GAP_MAX: f64 = 5e-3;

/// The turns ratio as built may differ from tab 2's by this much before it is reported.
pub const RATIO_LIMIT: f64 = 0.05;
/// As built, Lm may differ from tab 2's by this much.
pub const LM_LIMIT: f64 = 0.10;
/// As built, the resonance may differ from tab 2's by this much.
pub const RESONANCE_LIMIT: f64 = 0.05;
/// The leakage may exceed tab 2's Lr by this much.
pub const LEAKAGE_LIMIT: f64 = 1.1;
/// Below this share of Lr a separate inductor is not worth fitting: the leakage alone is near enough.
pub const EXT_MIN_SHARE: f64 = 0.02;

/// The build's two wires as wound: the secondary's turns for both halves of a centre tap.
pub fn wires(spec: &Spec, build: &Build) -> [Wire; 2] {
    let s = build.secondaries.first().copied().unwrap_or(Wire::new(1, 0.5e-3, 1));
    let halves = if spec.secondary == Secondary::CenterTap { 2 } else { 1 };
    [build.primary, Wire { turns: s.turns * halves, ..s }]
}

/// Per winding: its sections as (turns, field ratio), and the number of sections (insulation layers).
fn layout(w: &[Wire; 2], split: bool) -> (Vec<Vec<(u32, f64)>>, usize) {
    let secs = sections(w[0].turns, &[w[1].turns], &[1.0], split);
    (geometry(&secs, 2), secs.len())
}

/// The windings' currents at `p`: primary (the resonant current), secondary (one half or the whole winding).
fn currents(p: &Point) -> [Current; 2] {
    [p.ir, p.sec]
}

/// Leakage estimate (H, primary referred) of concentric windings (`bridge_transformer::leakage_of`): `None` if a wire is wider than the winding.
pub fn leakage(spec: &Spec, build: &Build) -> Option<f64> {
    leakage_of(&wires(spec, build), 1.0, build)
}

/// The leakage the design uses: the measured value where one is given (a sectioned bobbin, whose leakage the estimate does not cover), else the estimate.
pub fn leakage_used(spec: &Spec, build: &Build, measured: Option<f64>) -> f64 {
    measured.or_else(|| leakage(spec, build)).unwrap_or(0.0)
}

/// The inductance of the separate inductor (H), 0 when it has no winding.
pub fn res_inductance(res: &Build) -> f64 {
    if res.primary.turns == 0 { 0.0 } else { inductance(&res.core, res.material.mu_i, res.primary.turns, res.gap) }
}

/// The stage as built: n = N1/N2; Lm = the core's primary inductance less the leakage; Lr = the leakage plus the separate inductor. Cr stays tab 2's.
pub fn as_built(spec: &Spec, build: &Build, res: Option<&Build>, measured: Option<f64>) -> Spec {
    let n1 = build.primary.turns.max(1);
    let mut s = spec.clone();
    if let Some(sec) = build.secondaries.first() {
        s.n = n1 as f64 / sec.turns.max(1) as f64;
    }
    let lp = inductance(&build.core, build.material.mu_i, n1, build.gap);
    let leak = leakage_used(&s, build, measured);
    s.lm = (lp - leak).max(0.05 * lp);
    s.lr = (leak + res.map_or(0.0, res_inductance)).max(1e-9);
    s
}

/// Peak flux linkage of the magnetising inductance at `p` (V·s).
pub fn flux_linkage(spec: &Spec, p: &Point) -> f64 {
    spec.lm * p.im.max.abs().max(p.im.min.abs())
}

/// The largest flux linkage over Vin min and max at full load, with its fallback where the design has no solution: the magnetising inductance clamped for a half period at the resonance.
fn peak_linkage(spec: &Spec) -> f64 {
    let l = [spec.vin_min, spec.vin_max].iter().map(|&v| flux_linkage(spec, &llc::operate(spec, v, 1.0))).fold(0.0, f64::max);
    if l.is_finite() && l > 0.0 { l } else { spec.clamp() / (4.0 * spec.fr()) }
}

/// The peak-flux limits (as the other transformers'): 80 % of Bsat at ambient + allowed rise, and the peak flux whose swing gives a core loss of the budget at the resonance (the lower of
/// `of_power` × the output power and half the allowed loss rise / Rth); the swing ΔB = 2·b_ac in Ae, peak ΔB/2 in Amin.
pub fn bpk_limit(spec: &Spec, build: &Build, of_power: f64) -> BpkLimit {
    let saturation = mag::default_bpk_max(&build.material, build.ambient, build.rise_max);
    let (f, t) = (spec.fr(), build.ambient + build.rise_max);
    let thermal = mag::CORE_LOSS_SHARE * build.rise_max / mag::thermal_resistance(build.core.ve);
    let power = of_power * spec.vout * spec.iout;
    let (budget, by_power) = if power < thermal { (power, true) } else { (thermal, false) };
    let loss = build.material.fit_for(f).filter(|_| budget > 0.0 && f > 0.0).map(|_| {
        let (mut lo, mut hi) = (0.0, 1.0);
        if core_loss(build, f, hi, t).0 <= budget {
            lo = hi;
        }
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if core_loss(build, f, mid, t).0 > budget { hi = mid } else { lo = mid }
        }
        lo * build.core.ae / build.core.amin
    });
    BpkLimit { saturation, budget, by_power, loss }
}

/// Suggested turns, wires and gap.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub n1: u32,
    pub n2: u32,
    /// Bare diameters: primary, secondary.
    pub d: Vec<f64>,
    /// The gap that gives Lm + the leakage; `None`: not reachable even ungapped (more turns or a larger core).
    pub gap: Option<f64>,
    /// The flux linkage the turns are set for (V·s).
    pub linkage: f64,
    /// Strands per wire: primary, secondary; more than one where a solid wire would end at the scan limit (finding 41).
    pub strands: [u32; 2],
}

/// Turns, wires and gap for `build`'s core, material, flux limit, strands and insulation, from the tab 2 design `spec`. N1: the fewest turns with the peak flux at or below the limit, or a few
/// more (up to 1.5×) until the whole-turns ratio comes within [`RATIO_TOLERANCE`] of n; N2 = N1/n rounded (either way: a ratio too large needs more gain, too small less). Wires at the full-load corner with
/// the largest primary RMS, the window shared by ampere-turns.
pub fn suggest(spec: &Spec, build: &Build, measured: Option<f64>) -> Suggestion {
    let linkage = peak_linkage(spec);
    let amin = build.core.amin;
    let n_flux = if build.bpk_max > 0.0 { (linkage / (build.bpk_max * amin) * (1.0 - 1e-12)).ceil().clamp(1.0, 10_000.0) as u32 } else { 10_000 };
    let n2_for = |n1: u32| (n1 as f64 / spec.n).round().max(1.0) as u32;
    let err = |n1: u32| (n1 as f64 / n2_for(n1) as f64 / spec.n - 1.0).abs();
    let range = n_flux..=(n_flux + n_flux / 2).max(n_flux + 2);
    let n1 = range.clone().find(|&n1| err(n1) <= RATIO_TOLERANCE).unwrap_or_else(|| range.fold(n_flux, |best, n1| if err(n1) < err(best) { n1 } else { best }));
    let n2 = n2_for(n1);
    let mut shape = build.clone();
    shape.primary.turns = n1;
    if let Some(w) = shape.secondaries.get_mut(0) {
        w.turns = n2;
    }
    let s = Spec { n: n1 as f64 / n2 as f64, ..spec.clone() };
    let worst = [s.vin_min, s.vin_max].iter().map(|&v| llc::operate(&s, v, 1.0)).max_by(|a, b| a.ir.rms.total_cmp(&b.ir.rms)).unwrap();
    let mut strands = [shape.primary.strands.max(1), shape.secondaries.first().map_or(1, |w| w.strands.max(1))];
    let d = loop {
        let mut sh = shape.clone();
        sh.primary.strands = strands[0];
        if let Some(w) = sh.secondaries.get_mut(0) {
            w.strands = strands[1];
        }
        let w = wires(&s, &sh);
        let (geo, n_secs) = layout(&w, sh.split);
        let free = sh.core.hw / BULGE - sh.insulation * n_secs as f64;
        let d = share_wires(&w, &currents(&worst), &geo, worst.fs, &sh, free, sh.ambient + sh.rise_max);
        // A solid (not litz) winding at the end of the scan gets the next strand count.
        let mut bumped = false;
        for k in 0..2 {
            let wk = if k == 0 { &sh.primary } else { &sh.secondaries[0] };
            if wk.insulation != Insulation::Litz && d[k] >= WIRE_SCAN_MAX * (1.0 - 1e-9) && strands[k] < 12 {
                strands[k] = [1u32, 2, 3, 4, 6, 8, 10, 12].iter().copied().find(|&x| x > strands[k]).unwrap_or(12);
                bumped = true;
            }
        }
        if !bumped {
            shape.primary.strands = strands[0];
            if let Some(w) = shape.secondaries.get_mut(0) {
                w.strands = strands[1];
            }
            break d;
        }
    };
    shape.primary.d = d[0];
    if let Some(sec) = shape.secondaries.get_mut(0) {
        sec.d = d[1];
    }
    let leak = leakage_used(&s, &shape, measured);
    let gap = mag::gap_for(&build.core, build.material.mu_i, n1, spec.lm + leak).map(|g| g.min(GAP_MAX));
    Suggestion { n1, n2, d, gap, linkage, strands }
}

/// The transformer at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    /// Peak flux linkage (V·s), flux swing in Ae and peak flux in Amin (T).
    pub linkage: f64,
    pub delta_b: f64,
    pub b_pk: f64,
    /// Temperature (°C) and the saturation flux there (T).
    pub t: f64,
    pub bsat: f64,
    pub converged: bool,
    pub p_core: f64,
    pub p_eddy: Option<f64>,
    /// Primary, secondary (both halves of a centre tap).
    pub windings: Vec<WindingResult>,
    pub p_copper: f64,
    pub p_total: f64,
    pub rth: f64,
    /// Build height including insulation and bulge (m).
    pub height: f64,
}

/// T from T = Ta + P(T)·Rth by fixed-point iteration; (T, converged).
fn temperature(build: &Build, rth: f64, loss: impl Fn(f64) -> f64) -> (f64, bool) {
    let mut t = build.ambient + build.rise_max / 2.0;
    for _ in 0..200 {
        let t_new = build.ambient + loss(t) * rth;
        if !t_new.is_finite() || t_new > 1000.0 {
            return (t, false);
        }
        if (t_new - t).abs() < 1e-6 {
            return (t_new, true);
        }
        t = t_new;
    }
    (t, false)
}

/// Losses and temperature at `p`, an operating point of the as-built stage ([`as_built`]), at its own operating frequency.
pub fn evaluate(build: &Build, spec: &Spec, p: &Point) -> Result {
    let core = &build.core;
    let n1 = build.primary.turns.max(1) as f64;
    let linkage = flux_linkage(spec, p);
    let delta_b = 2.0 * linkage / (n1 * core.ae);
    let b_pk = linkage / (n1 * core.amin);
    let rth = mag::thermal_resistance(core.ve);
    let f = p.fs;
    let w = wires(spec, build);
    let (geo, n_secs) = layout(&w, build.split);
    let cur = currents(p);
    let at = |t: f64| {
        let (pc, eddy) = core_loss(build, f, delta_b / 2.0, t);
        let wr: Vec<WindingResult> = w.iter().zip(&cur).zip(&geo).map(|((w, c), g)| winding_at(w, c, f, build, t, g)).collect();
        (pc, eddy, wr)
    };
    let (t, converged) = temperature(build, rth, |t| {
        let (pc, _, wr) = at(t);
        pc + wr.iter().map(|w| w.loss).sum::<f64>()
    });
    let (p_core, p_eddy, windings) = at(t);
    let p_copper: f64 = windings.iter().map(|w| w.loss).sum();
    let height = BULGE * (windings.iter().map(|w| w.height).sum::<f64>() + build.insulation * n_secs as f64);
    Result { linkage, delta_b, b_pk, t, bsat: build.material.bsat(t), converged, p_core, p_eddy, windings, p_copper, p_total: p_core + p_copper, rth, height }
}

/// A failed check of the LLC transformer.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The transformer's own checks (loss fit, wire, window, flux, temperature); windings 0 primary, 1 secondary.
    Core(mag::Problem),
    /// The build does not have the two windings.
    Windings,
    /// As built, the tank cannot deliver the full load at `vin`.
    CannotDeliver { vin: f64 },
    /// The operating frequency at `vin` is outside the material's loss-fit range.
    FrequencyOutsideFit { vin: f64, fs: f64 },
    /// The winding's solid wire is at the end of the suggestion's scan: more strands or litz are the answer. Winding 0 primary, 1 secondary.
    WireAtScanLimit { winding: usize },
    /// The whole-turns ratio is further from tab 2's than [`RATIO_LIMIT`].
    RatioOff { built: f64, target: f64 },
    /// Lm as built is further from tab 2's than [`LM_LIMIT`].
    LmOff { built: f64, target: f64 },
    /// The leakage is above tab 2's Lr (by more than [`LEAKAGE_LIMIT`]): no inductor can take it away.
    LeakageAboveLr { leak: f64, lr: f64 },
    /// The resonance as built is further from tab 2's than [`RESONANCE_LIMIT`].
    ResonanceOff { built: f64, target: f64 },
}

/// Every failed check at Vin min and max, full load, for the tab 2 design `spec`.
/// The larger of the total transformer losses (W) at Vin min and max, full load, for ranking windings that pass.
pub fn worst_loss(spec: &Spec, build: &Build, res: Option<&Build>, measured: Option<f64>) -> f64 {
    let a = as_built(spec, build, res, measured);
    [a.vin_min, a.vin_max]
        .iter()
        .map(|&vin| llc::operate(&a, vin, 1.0))
        .filter(|p| !p.no_solution)
        .map(|p| evaluate(build, &a, &p).p_total)
        .filter(|x| x.is_finite())
        .fold(0.0, f64::max)
}

pub fn check(spec: &Spec, build: &Build, res: Option<&Build>, measured: Option<f64>) -> Vec<Problem> {
    let mut v = Vec::new();
    if build.secondaries.len() != 1 {
        v.push(Problem::Windings);
        return v;
    }
    if build.material.fits.is_empty() {
        v.push(Problem::Core(mag::Problem::NoLossFit));
    }
    for (k, w) in std::iter::once(&build.primary).chain(&build.secondaries).enumerate() {
        if w.insulation != Insulation::Litz && w.d >= WIRE_SCAN_MAX * (1.0 - 1e-9) {
            v.push(Problem::WireAtScanLimit { winding: k });
        }
    }
    let a = as_built(spec, build, res, measured);
    if (a.n / spec.n - 1.0).abs() > RATIO_LIMIT {
        v.push(Problem::RatioOff { built: a.n, target: spec.n });
    }
    if (a.lm / spec.lm - 1.0).abs() > LM_LIMIT {
        v.push(Problem::LmOff { built: a.lm, target: spec.lm });
    }
    let leak = leakage_used(&a, build, measured);
    if leak > LEAKAGE_LIMIT * spec.lr {
        v.push(Problem::LeakageAboveLr { leak, lr: spec.lr });
    }
    if (a.fr() / spec.fr() - 1.0).abs() > RESONANCE_LIMIT {
        v.push(Problem::ResonanceOff { built: a.fr(), target: spec.fr() });
    }
    let mut first = true;
    for vin in [a.vin_min, a.vin_max] {
        let p = llc::operate(&a, vin, 1.0);
        if p.no_solution {
            v.push(Problem::CannotDeliver { vin });
            continue;
        }
        if !build.material.fits.is_empty() && !build.material.fit_covers(p.fs) {
            v.push(Problem::FrequencyOutsideFit { vin, fs: p.fs });
        }
        let r = evaluate(build, &a, &p);
        if first {
            for (k, w) in r.windings.iter().enumerate() {
                if w.layers.is_none() {
                    v.push(Problem::Core(mag::Problem::WireTooWide { winding: k }));
                }
            }
            if r.height > build.core.hw {
                v.push(Problem::Core(mag::Problem::WindowOverfull { height: r.height, hw: build.core.hw }));
            }
            first = false;
        }
        if r.b_pk > r.bsat {
            v.push(Problem::Core(mag::Problem::Saturation { vin, b_pk: r.b_pk, bsat: r.bsat }));
        } else if r.b_pk > build.bpk_max * crate::magnetics::B_LIMIT_OVER {
            v.push(Problem::Core(mag::Problem::AboveBLimit { vin, b_pk: r.b_pk, limit: build.bpk_max }));
        }
        if !r.converged {
            v.push(Problem::Core(mag::Problem::NoThermalEquilibrium { vin }));
        } else if r.t - build.ambient > build.rise_max {
            v.push(Problem::Core(mag::Problem::TooHot { vin, rise: r.t - build.ambient }));
        }
    }
    v
}

// ---- the separate resonant inductor --------------------------------------------------------------------------------------------------------------------------

/// The inductance the separate inductor must add to the leakage (H), 0 when the leakage is near enough (below [`EXT_MIN_SHARE`] of Lr).
pub fn ext_needed(lr: f64, leak: f64) -> f64 {
    let l = lr - leak;
    if l > EXT_MIN_SHARE * lr { l } else { 0.0 }
}

/// The worst point for the inductor: the largest resonant current over Vin min and max, full load, on the stage `spec`.
pub fn res_point(spec: &Spec) -> Point {
    [spec.vin_min, spec.vin_max].iter().map(|&v| llc::operate(spec, v, 1.0)).max_by(|a, b| a.ir.rms.total_cmp(&b.ir.rms)).unwrap()
}

/// Suggested turns, wire and gap of the separate inductor.
#[derive(Debug, Clone, PartialEq)]
pub struct ResSuggestion {
    pub turns: u32,
    pub d: f64,
    pub gap: Option<f64>,
}

/// One winding's sections: a single section with the field starting at zero.
fn res_geometry(turns: u32) -> Vec<(u32, f64)> {
    vec![(turns, 1.0)]
}

/// Turns, wire and gap for inductance `l` carrying `p`'s resonant current on `build`'s core: N = L·I_pk/(B_limit·Amin), the wire with the lowest loss that fits the window.
pub fn res_suggest(l: f64, p: &Point, build: &Build) -> ResSuggestion {
    if l <= 0.0 {
        return ResSuggestion { turns: 0, d: build.primary.d, gap: None };
    }
    let i_pk = p.ir.max.abs().max(p.ir.min.abs());
    let turns = if build.bpk_max > 0.0 { (l * i_pk / (build.bpk_max * build.core.amin) * (1.0 - 1e-12)).ceil().clamp(1.0, 10_000.0) as u32 } else { 10_000 };
    let w = build.primary;
    let free = build.core.hw / BULGE;
    let d = suggest_wire_insulated(turns, w.strands, w.insulation, w.coat, &p.ir, p.fs, build, free, build.ambient + build.rise_max, &res_geometry(turns));
    let gap = mag::gap_for(&build.core, build.material.mu_i, turns, l).map(|g| g.min(GAP_MAX));
    ResSuggestion { turns, d, gap }
}

/// The separate inductor at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct ResResult {
    /// Inductance as built (H), peak flux in Amin and flux swing in Ae (T).
    pub l: f64,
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
    pub height: f64,
}

/// The inductor's losses and temperature at `p`.
pub fn res_evaluate(build: &Build, p: &Point) -> ResResult {
    let core = &build.core;
    let n = build.primary.turns.max(1) as f64;
    let l = res_inductance(build);
    let i_pk = p.ir.max.abs().max(p.ir.min.abs());
    let b_pk = l * i_pk / (n * core.amin);
    let delta_b = 2.0 * l * i_pk / (n * core.ae);
    let rth = mag::thermal_resistance(core.ve);
    let geo = res_geometry(build.primary.turns);
    let at = |t: f64| (core_loss(build, p.fs, delta_b / 2.0, t), winding_at(&build.primary, &p.ir, p.fs, build, t, &geo));
    let (t, converged) = temperature(build, rth, |t| {
        let ((pc, _), w) = at(t);
        pc + w.loss
    });
    let ((p_core, p_eddy), winding) = at(t);
    let height = BULGE * winding.height;
    ResResult { l, b_pk, delta_b, t, bsat: build.material.bsat(t), converged, p_core, p_eddy, p_total: p_core + winding.loss, winding, rth, height }
}

/// The inductor's own checks at `p`; `target` is the inductance it should give (H): a gap at its limit, or a core that does not reach it, shows as [`mag::Problem::LpNotReachable`].
pub fn res_check(build: &Build, target: f64, p: &Point) -> Vec<mag::Problem> {
    let mut v = Vec::new();
    if build.primary.turns == 0 {
        return v;
    }
    if build.material.fits.is_empty() {
        v.push(mag::Problem::NoLossFit);
    } else if !build.material.fit_covers(p.fs) {
        v.push(mag::Problem::FrequencyOutsideFit);
    }
    let r = res_evaluate(build, p);
    if target > 0.0 && (r.l / target - 1.0).abs() > LM_LIMIT {
        v.push(mag::Problem::LpNotReachable { lp_max: r.l });
    }
    if r.winding.layers.is_none() {
        v.push(mag::Problem::WireTooWide { winding: 0 });
    }
    if r.height > build.core.hw {
        v.push(mag::Problem::WindowOverfull { height: r.height, hw: build.core.hw });
    }
    if r.b_pk > r.bsat {
        v.push(mag::Problem::Saturation { vin: p.vin, b_pk: r.b_pk, bsat: r.bsat });
    } else if r.b_pk > build.bpk_max * crate::magnetics::B_LIMIT_OVER {
        v.push(mag::Problem::AboveBLimit { vin: p.vin, b_pk: r.b_pk, limit: build.bpk_max });
    }
    if !r.converged {
        v.push(mag::Problem::NoThermalEquilibrium { vin: p.vin });
    } else if r.t - build.ambient > build.rise_max {
        v.push(mag::Problem::TooHot { vin: p.vin, rise: r.t - build.ambient });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llc::Variant;
    use crate::magnetics::{Core, LossFit, Material, RhoBand};

    // Made-up core (about an ETD39 size) and a ferrite-like material (no vendor data in this crate).
    fn build() -> Build {
        let core = Core {
            family: "X".into(), size: "X39".into(), le: 92e-3, ae: 125e-6, amin: 125e-6, ve: 11.5e-6, lleg: 28e-3,
            bcf: 25.7e-3, hw: 7.8e-3, lav: 69e-3, materials: vec!["M".into()],
        };
        let fit = LossFit { cm: 2e-3, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = Material {
            name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 500e3,
            resistivity: vec![RhoBand { f_max: 500e3, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        };
        Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.2,
            gap: 0.0, min_gap: 0.0, primary: Wire::new(1, 0.1e-3, 40), secondaries: vec![Wire::new(1, 0.1e-3, 200)], split: false,
        }
    }

    fn apply(b: &mut Build, g: &Suggestion) {
        b.primary = Wire { turns: g.n1, d: g.d[0], strands: g.strands[0], ..b.primary };
        b.secondaries[0] = Wire { turns: g.n2, d: g.d[1], strands: g.strands[1], ..b.secondaries[0] };
        b.gap = g.gap.unwrap_or(0.0);
    }

    fn designs() -> Vec<Spec> {
        let mut v = Vec::new();
        for var in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                v.push(Spec::starter(var, sec));
            }
        }
        v
    }

    /// The flux swing near the resonance is the clamp's volt-seconds over a half period: the magnetising inductance is clamped at n·V' for all of it, so 2·Lm·I_m,pk = n·V'/(2·f).
    #[test]
    fn flux_follows_the_clamp_at_the_resonance() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        // The input voltage for unity gain puts the operating point on the resonance.
        let vin = s.clamp() / s.variant.share();
        let p = llc::operate(&s, vin, 1.0);
        assert!((p.fn_ - 1.0).abs() < 0.03, "f/fr {}", p.fn_);
        let want = s.clamp() / (2.0 * p.fs);
        assert!((2.0 * flux_linkage(&s, &p) / want - 1.0).abs() < 0.03, "{} vs {want}", 2.0 * flux_linkage(&s, &p));
    }

    /// The suggested turns are the fewest within the ratio tolerance that keep the flux at the limit; the gap gives Lm; the ratio as built is close; no problems on this core.
    #[test]
    fn suggestion_meets_the_limit() {
        for s in designs() {
            let mut b = build();
            let g = suggest(&s, &b, None);
            let n_flux = (g.linkage / (b.bpk_max * b.core.amin)).ceil() as u32;
            assert!(g.n1 >= n_flux && g.n1 <= n_flux + (n_flux / 2).max(2), "{:?}/{:?}: {} from {n_flux}", s.variant, s.secondary, g.n1);
            apply(&mut b, &g);
            let a = as_built(&s, &b, None, None);
            assert!((a.n / s.n - 1.0).abs() <= RATIO_LIMIT, "{:?}/{:?}: n {} vs {}", s.variant, s.secondary, a.n, s.n);
            assert!((a.lm / s.lm - 1.0).abs() < 1e-6, "{:?}/{:?}: Lm {} vs {}", s.variant, s.secondary, a.lm, s.lm);
            let p = llc::operate(&a, a.vin_min, 1.0);
            let r = evaluate(&b, &a, &p);
            assert!(r.b_pk <= b.bpk_max * 1.2, "{:?}/{:?}: B {}", s.variant, s.secondary, r.b_pk);
            assert!(r.converged && (r.t - b.ambient - r.p_total * r.rth).abs() < 1e-4);
            assert!((r.p_total - r.p_core - r.windings.iter().map(|w| w.loss).sum::<f64>()).abs() < 1e-12);
        }
    }

    /// As built: the leakage is part of the primary inductance and of Lr; a measured leakage takes the estimate's place; the separate inductor adds to Lr.
    #[test]
    fn as_built_splits_the_primary_inductance() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let mut b = build();
        let g = suggest(&s, &b, None);
        apply(&mut b, &g);
        let leak = leakage(&s, &b).expect("fits");
        assert!(leak > 0.0 && leak < s.lr, "leak {leak} vs Lr {}", s.lr);
        let lp = inductance(&b.core, b.material.mu_i, g.n1, b.gap);
        let a = as_built(&s, &b, None, None);
        assert!((a.lm - (lp - leak)).abs() < 1e-12 && (a.lr - leak).abs() < 1e-12);
        let m = as_built(&s, &b, None, Some(40e-6));
        assert!((m.lm - (lp - 40e-6)).abs() < 1e-12 && (m.lr - 40e-6).abs() < 1e-12);
        let mut r = build();
        r.secondaries.clear();
        r.primary = Wire::new(10, 0.5e-3, 1);
        r.gap = 1e-3;
        let with = as_built(&s, &b, Some(&r), None);
        assert!((with.lr - leak - res_inductance(&r)).abs() < 1e-12);
    }

    /// Checks: too few turns exceed the flux limit; a measured leakage above Lr is reported; the resonance moves without the separate inductor; a missing winding is reported.
    #[test]
    fn checks() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let mut b = build();
        let g = suggest(&s, &b, Some(s.lr));
        apply(&mut b, &g);
        let p = check(&s, &b, None, Some(s.lr));
        assert!(!p.iter().any(|x| matches!(x, Problem::Core(mag::Problem::Saturation { .. } | mag::Problem::AboveBLimit { .. }) | Problem::RatioOff { .. } | Problem::LmOff { .. } | Problem::LeakageAboveLr { .. } | Problem::ResonanceOff { .. })), "{p:?}");
        let mut few = b.clone();
        few.primary.turns = 8;
        few.secondaries[0].turns = 1;
        let p = check(&s, &few, None, Some(s.lr));
        assert!(p.iter().any(|x| matches!(x, Problem::Core(mag::Problem::Saturation { .. } | mag::Problem::AboveBLimit { .. }))), "{p:?}");
        let p = check(&s, &b, None, Some(1.5 * s.lr));
        assert!(p.iter().any(|x| matches!(x, Problem::LeakageAboveLr { .. })), "{p:?}");
        // The estimate alone, with no inductor, is far from Lr.
        let p = check(&s, &b, None, None);
        assert!(p.iter().any(|x| matches!(x, Problem::ResonanceOff { .. })), "{p:?}");
        let mut none = b.clone();
        none.secondaries.clear();
        assert_eq!(check(&s, &none, None, None), vec![Problem::Windings]);
    }

    /// The separate inductor: its turns keep the flux at the limit (B = L·I_pk/(N·Amin) on the AC flux around zero), the gap gives the inductance, its checks pass, and fewer turns exceed the limit.
    #[test]
    fn resonant_inductor() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let p = res_point(&s);
        let l = 3.0 * s.lr;
        let mut b = build();
        b.secondaries.clear();
        let g = res_suggest(l, &p, &b);
        assert!(g.turns > 0);
        b.primary = Wire { turns: g.turns, d: g.d, ..b.primary };
        b.gap = g.gap.expect("reachable");
        assert!((res_inductance(&b) / l - 1.0).abs() < 1e-6);
        let r = res_evaluate(&b, &p);
        assert!(r.b_pk <= b.bpk_max * (1.0 + 1e-9), "B {}", r.b_pk);
        let i_pk = p.ir.max.abs().max(p.ir.min.abs());
        assert!((r.b_pk - l * i_pk / (g.turns as f64 * b.core.amin)).abs() < 1e-6);
        let c = res_check(&b, l, &p);
        assert!(!c.iter().any(|x| matches!(x, mag::Problem::Saturation { .. } | mag::Problem::AboveBLimit { .. } | mag::Problem::LpNotReachable { .. })), "{c:?}");
        let mut few = b.clone();
        few.primary.turns = g.turns / 2;
        few.gap = mag::gap_for(&few.core, few.material.mu_i, few.primary.turns, l).unwrap_or(0.0);
        assert!(res_check(&few, l, &p).iter().any(|x| matches!(x, mag::Problem::Saturation { .. } | mag::Problem::AboveBLimit { .. })));
        // None needed: no winding, no checks.
        assert_eq!(ext_needed(10e-6, 9.9e-6), 0.0);
        assert!((ext_needed(10e-6, 4e-6) - 6e-6).abs() < 1e-12);
        assert_eq!(res_suggest(0.0, &p, &b).turns, 0);
        let mut off = b.clone();
        off.primary.turns = 0;
        assert!(res_check(&off, 0.0, &p).is_empty());
        assert_eq!(res_inductance(&off), 0.0);
    }

    /// The centre tap's two halves are wound as a pair: twice the turns for the layers and resistance, each half's own current (a unidirectional pulse); the full-bridge rectifier's winding carries AC.
    #[test]
    fn windings_carry_the_right_currents() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let mut b = build();
        let g = suggest(&s, &b, Some(s.lr));
        apply(&mut b, &g);
        assert_eq!(wires(&s, &b)[1].turns, 2 * g.n2);
        let a = as_built(&s, &b, None, Some(s.lr));
        let p = llc::operate(&a, a.vin_min, 1.0);
        let r = evaluate(&b, &a, &p);
        assert_eq!((r.windings[0].i_rms, r.windings[1].i_rms), (p.ir.rms, p.sec.rms));
        // The half's mean is half the output current; the primary carries no DC.
        assert!((r.windings[1].i_avg - 0.5 * a.iout).abs() < 1e-3 * a.iout, "{}", r.windings[1].i_avg);
        assert_eq!(r.windings[0].i_avg, 0.0);
        let f = Spec::starter(Variant::Half, Secondary::FullBridgeRect);
        let mut bf = build();
        let gf = suggest(&f, &bf, Some(f.lr));
        apply(&mut bf, &gf);
        assert_eq!(wires(&f, &bf)[1].turns, gf.n2);
        let af = as_built(&f, &bf, None, Some(f.lr));
        let pf = llc::operate(&af, af.vin_min, 1.0);
        assert_eq!(evaluate(&bf, &af, &pf).windings[1].i_avg, 0.0);
    }
}
