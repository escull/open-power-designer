// SPDX-License-Identifier: GPL-3.0-or-later
//! Bridge-family transformer (slice 5, step 3: tab 3, top section): primary N1 and secondary N2 on a library core,
//! ungapped by default, built from the transformer model's parts (`magnetics`: core / material library, core-loss fit
//! with the eddy term, wires with layers and FR, insulation kinds, Rth, the temperature loop). Design note
//! `design/bridge_transformer.md` (assumptions T1-T9).
//!
//! The windings are alternately driven by +V_p and −V_p for `t_on` each, so the flux swings both ways around zero:
//! λ = V_p·t_on, ΔB = λ/(N1·Ae), B_pk = λ/(2·N1·Amin) plus the DC bias flux of a pulse mismatch (B11 of the stage
//! note). N1 is ONE primary half for the push-pull (V_p across one half) and the whole primary for the bridges; N2 is
//! one half of a centre-tapped secondary, else the whole secondary, as the stage's turns ratio n = N1/N2.
//!
//! The build is `magnetics::Build` with `primary` = N1 and `secondaries` = [N2]. A push-pull primary and a
//! centre-tapped secondary are two series half-windings that never carry current together; they are wound as pairs
//! (bifilar), so the layers, the height and the DC resistance are those of `halves × N` turns, each half carrying its
//! own current. [`wires`] gives that view; every function here uses it.

use crate::bridge::{self as br, Point, Secondary, Variant};
use crate::flyback::Current;
use crate::inductor::core_loss;
use crate::magnetics::{self as mag, geometry, inductance, sections, share_wires, winding_at, BpkLimit, Build, Insulation, WindingResult, Wire, BULGE};

pub use crate::fwd_transformer::RATIO_TOLERANCE;

/// The build's two wires as wound: turns of all the series halves, the diameter and strands as chosen.
pub fn wires(spec: &br::Spec, build: &Build) -> [Wire; 2] {
    let (hp, hs) = (spec.variant.primary_halves(), spec.secondary.halves());
    let s = build.secondaries.first().copied().unwrap_or(Wire::new(1, 0.5e-3, 1));
    [Wire { turns: build.primary.turns * hp, ..build.primary }, Wire { turns: s.turns * hs, ..s }]
}

/// The stage as built: n = N1/N2 and Lm from the core, turns and gap (of one primary half for the push-pull).
pub fn as_built(spec: &br::Spec, build: &Build) -> br::Spec {
    let n1 = build.primary.turns.max(1);
    let mut s = spec.clone();
    if let Some(sec) = build.secondaries.first() {
        s.n = n1 as f64 / sec.turns.max(1) as f64;
    }
    s.lm = inductance(&build.core, build.material.mu_i, n1, build.gap);
    s
}

/// Per winding: its sections as (turns, field ratio), and the number of sections (insulation layers).
fn layout(w: &[Wire; 2], split: bool) -> (Vec<Vec<(u32, f64)>>, usize) {
    let secs = sections(w[0].turns, &[w[1].turns], &[1.0], split);
    (geometry(&secs, 2), secs.len())
}

/// The windings' currents at `p`: primary (one half), secondary (one half or the whole winding).
fn currents(p: &Point) -> [Current; 2] {
    [p.primary, p.secondary]
}

/// Largest volt-seconds per pulse over Vin min / max at full load (V·s).
fn volt_seconds(spec: &br::Spec, l: f64) -> f64 {
    [spec.vin_min, spec.vin_max].iter().map(|&v| br::operate(spec, l, v, 1.0)).map(|p| lambda_of(spec, &p)).fold(0.0, f64::max)
}

/// Volt-seconds of one pulse (V·s). The phase-shifted bridge: what Lm sees, k·V_in over t_eff (`design/psfb_stage.md`, P3, P11): the primary is clamped through the commutation, so the pulse's t_c adds none.
fn lambda_of(spec: &br::Spec, p: &Point) -> f64 {
    match &p.ps {
        Some(ps) => spec.v_sec(p.vin) * spec.n * ps.t_eff,
        None => spec.variant.vp_share() * p.vin * p.t_on,
    }
}

/// Peak flux in Amin for volt-seconds `lambda` on N1 turns and a DC bias current `i_dc` through Lm (T).
pub fn b_peak(lambda: f64, lm: f64, i_dc: f64, n1: u32, amin: f64) -> f64 {
    (lambda / 2.0 + lm * i_dc) / (n1.max(1) as f64 * amin)
}

/// The peak-flux limits (as the inductor's): 80 % of Bsat at ambient + allowed rise, and the peak flux whose swing gives a
/// core loss of the budget (the lower of `of_power` × the output power and half the allowed loss rise / Rth); the swing
/// ΔB = 2·b_ac in Ae, peak ΔB/2 in Amin.
pub fn bpk_limit(spec: &br::Spec, build: &Build, of_power: f64) -> BpkLimit {
    let saturation = mag::default_bpk_max(&build.material, build.ambient, build.rise_max);
    let (f, t) = (spec.fsw, build.ambient + build.rise_max);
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

/// Suggested turns and wires.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub n1: u32,
    pub n2: u32,
    /// Bare diameters: primary, secondary.
    pub d: Vec<f64>,
    /// The volt-seconds per pulse the turns are set for (V·s).
    pub volt_seconds: f64,
    /// Strands per wire: primary, secondary. Where a solid wire would end at the scan limit ([`WIRE_SCAN_MAX`]) the
    /// suggestion uses more strands instead (finding 41, 2026-11-21): a bundle of thinner wires beats one thick one at
    /// the switching frequency.
    pub strands: [u32; 2],
}

impl Suggestion {
    /// Put the suggested turns, wire diameters and strands (and no gap) into `b`.
    pub fn apply_to(&self, b: &mut Build) {
        b.gap = 0.0;
        (b.primary.turns, b.primary.d, b.primary.strands) = (self.n1, self.d[0], self.strands[0]);
        if let Some(w) = b.secondaries.get_mut(0) {
            (w.turns, w.d, w.strands) = (self.n2, self.d[1], self.strands[1]);
        }
    }
}

/// Strand counts the suggestion steps through when a solid wire hits the scan limit.
const STRAND_LADDER: [u32; 8] = [1, 2, 3, 4, 6, 8, 10, 12];

/// The suggestion made good against the stage that carries the fed-back losses (`fed`): `suggest` sizes the turns from
/// the ideal stage's volt-seconds, the checks run on the fed stage, whose pulse is longer (the duty rises to hold the
/// output), so with lossy parts the as-built flux can land above the limit (found on the forward, 2026-11-15). Adds primary
/// turns, one at a time with the ratio and wires re-chosen, until the flux checks of the fed stage pass (at most 60 more,
/// never above three times the first count; otherwise the ideal suggestion, so the problem line says what is wrong).
pub fn suggest_fed(spec: &br::Spec, fed: &br::Spec, l: f64, build: &Build, dmax: f64) -> Suggestion {
    let first = suggest(spec, l, build);
    let flux_fails = |g: &Suggestion| {
        let mut trial = build.clone();
        g.apply_to(&mut trial);
        check(fed, l, &trial, dmax).iter().any(|p| matches!(p, Problem::Core(mag::Problem::AboveBLimit { .. } | mag::Problem::Saturation { .. })))
    };
    if !flux_fails(&first) {
        return first;
    }
    let cap = first.n1.saturating_mul(3);
    let mut g = first.clone();
    for _ in 0..60 {
        let next = suggest_min(spec, l, build, g.n1 + 1);
        if next.n1 > cap {
            break;
        }
        g = next;
        if !flux_fails(&g) {
            return g;
        }
    }
    first
}

/// Turns and wires for `build`'s core, material, flux limit, strands and insulation, from the tab 2 design `spec` with
/// output inductance `l`. N1: the fewest turns with the peak flux (no bias) at or below the limit, or a few more (up to
/// 1.5×) until the whole-turns ratio comes within [`RATIO_TOLERANCE`] of n; N2 = ⌈N1/n⌉ (the ratio as built is then at most n,
/// so the duty at Vin min stays at or below the one n was chosen for). Wires at the full-load corner with the largest
/// primary RMS, the window shared by ampere-turns.
pub fn suggest(spec: &br::Spec, l: f64, build: &Build) -> Suggestion {
    suggest_min(spec, l, build, 0)
}

/// [`suggest`] with the primary turns for the flux taken as at least `min_n1`.
fn suggest_min(spec: &br::Spec, l: f64, build: &Build, min_n1: u32) -> Suggestion {
    let lambda = volt_seconds(spec, l);
    let amin = build.core.amin;
    let n_flux = if build.bpk_max > 0.0 { (lambda / (2.0 * build.bpk_max * amin) * (1.0 - 1e-12)).ceil().clamp(1.0, 10_000.0) as u32 } else { 10_000 };
    let n_flux = n_flux.max(min_n1);
    let n2_for = |n1: u32| ((n1 as f64 / spec.n) * (1.0 - 1e-9)).ceil().max(1.0) as u32;
    let ratio = |n1: u32| n1 as f64 / n2_for(n1) as f64;
    let range = n_flux..=(n_flux + n_flux / 2).max(n_flux + 2);
    let n1 = range
        .clone()
        .find(|&n1| ratio(n1) >= spec.n * (1.0 - RATIO_TOLERANCE))
        .unwrap_or_else(|| range.fold(n_flux, |best, n1| if ratio(n1) > ratio(best) { n1 } else { best }));
    let n2 = n2_for(n1);
    let mut shape = build.clone();
    shape.gap = 0.0;
    shape.primary.turns = n1;
    if let Some(w) = shape.secondaries.get_mut(0) {
        w.turns = n2;
    }
    let s = as_built(spec, &shape);
    let worst = [s.vin_min, s.vin_max]
        .iter()
        .map(|&v| br::operate(&s, l, v, 1.0))
        .max_by(|a, b| a.primary.rms.total_cmp(&b.primary.rms))
        .unwrap();
    let mut strands = [shape.primary.strands.max(1), shape.secondaries.first().map_or(1, |w| w.strands.max(1))];
    let (d, strands) = loop {
        let mut sh = shape.clone();
        sh.primary.strands = strands[0];
        if let Some(w) = sh.secondaries.get_mut(0) {
            w.strands = strands[1];
        }
        let w = wires(&s, &sh);
        let (geo, n_secs) = layout(&w, sh.split);
        let free = sh.core.hw / BULGE - sh.insulation * n_secs as f64;
        let d = share_wires(&w, &currents(&worst), &geo, spec.fsw, &sh, free, sh.ambient + sh.rise_max);
        // A solid (not litz) winding at the end of the scan gets the next strand count.
        let mut bumped = false;
        for k in 0..2 {
            let w = if k == 0 { &sh.primary } else { &sh.secondaries[0] };
            if w.insulation != Insulation::Litz && d[k] >= WIRE_SCAN_MAX * (1.0 - 1e-9) && strands[k] < 12 {
                strands[k] = STRAND_LADDER.iter().copied().find(|&x| x > strands[k]).unwrap_or(12);
                bumped = true;
            }
        }
        if !bumped {
            break (d, strands);
        }
    };
    Suggestion { n1, n2, d, volt_seconds: lambda, strands }
}

/// The transformer at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    /// Magnetising inductance as built (H).
    pub lm: f64,
    /// Volt-seconds per pulse (V·s); flux swing in Ae, peak flux in Amin without and with the DC bias (T).
    pub volt_seconds: f64,
    pub delta_b: f64,
    pub b_pk_ac: f64,
    pub b_pk: f64,
    /// Temperature (°C) and the saturation flux there (T).
    pub t: f64,
    pub bsat: f64,
    pub converged: bool,
    pub p_core: f64,
    pub p_eddy: Option<f64>,
    /// Primary, secondary (all series halves together).
    pub windings: Vec<WindingResult>,
    pub p_copper: f64,
    pub p_total: f64,
    pub rth: f64,
    /// Build height including insulation and bulge (m).
    pub height: f64,
}

/// Losses and temperature at `p`, an operating point of the as-built stage (`as_built`). T = Ta + P(T)·Rth by
/// fixed-point iteration (as the other transformers').
pub fn evaluate(build: &Build, spec: &br::Spec, p: &Point) -> Result {
    let core = &build.core;
    let n1 = build.primary.turns.max(1);
    let lambda = lambda_of(spec, p);
    let delta_b = lambda / (n1 as f64 * core.ae);
    let b_pk_ac = b_peak(lambda, spec.lm, 0.0, n1, core.amin);
    let b_pk = b_peak(lambda, spec.lm, p.i_dc, n1, core.amin);
    let rth = mag::thermal_resistance(core.ve);
    let f = spec.fsw;
    let w = wires(spec, build);
    let (geo, n_secs) = layout(&w, build.split);
    let cur = currents(p);
    let at = |t: f64| {
        let (pc, eddy) = core_loss(build, f, delta_b / 2.0, t);
        let wr: Vec<WindingResult> = w.iter().zip(&cur).zip(&geo).map(|((w, c), g)| winding_at(w, c, f, build, t, g)).collect();
        (pc, eddy, wr)
    };
    let mut t = build.ambient + build.rise_max / 2.0;
    let mut converged = false;
    for _ in 0..200 {
        let (pc, _, wr) = at(t);
        let t_new = build.ambient + (pc + wr.iter().map(|w| w.loss).sum::<f64>()) * rth;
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
    let p_copper: f64 = windings.iter().map(|w| w.loss).sum();
    let height = BULGE * (windings.iter().map(|w| w.height).sum::<f64>() + build.insulation * n_secs as f64);
    Result { lm: spec.lm, volt_seconds: lambda, delta_b, b_pk_ac, b_pk, t, bsat: build.material.bsat(t), converged, p_core, p_eddy, windings, p_copper, p_total: p_core + p_copper, rth, height }
}

/// Leakage inductance (H) referred to the conducting primary winding (one half for the push-pull), from the winding build: the energy in the field between the windings,
/// L = μ0·MLT/b · ∫ m(x)² dx with m the MMF per primary ampere (turns of the conducting primary), rising linearly across each section (h·(m0² + m0·m1 + m1²)/3 for a section of
/// height h) and constant across the insulation between sections (`build.insulation`·m²). A split (sandwiched) primary puts the secondary in the middle: about a quarter.
/// Estimate (assumption: layer-wound, uniform field along the breadth b, no edge or fringing effects, no gap between turns): `None` if a wire is wider than the winding.
pub fn leakage(spec: &br::Spec, build: &Build) -> Option<f64> {
    leakage_of(&wires(spec, build), spec.variant.primary_halves().max(1) as f64, build)
}

/// [`leakage`] for the wires as wound, with `hp` series primary halves.
pub(crate) fn leakage_of(w: &[Wire; 2], hp: f64, build: &Build) -> Option<f64> {
    let secs = sections(w[0].turns, &[w[1].turns], &[1.0], build.split);
    let b = build.breadth();
    let mut integral = 0.0;
    for (k, s) in secs.iter().enumerate() {
        let wire = &w[s.winding.min(1)];
        let layers = mag::layers_outer(s.turns, wire.side_by_side(), wire.outer(), b)?;
        let h = layers as f64 * wire.outer();
        let (m0, m1) = (s.m0 / hp, s.m1 / hp);
        integral += h * (m0 * m0 + m0 * m1 + m1 * m1) / 3.0;
        if k + 1 < secs.len() {
            integral += build.insulation * m1 * m1;
        }
    }
    Some(mag::MU0 * build.core.lav / b * integral)
}

/// A failed check of the bridge transformer.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The transformer's own checks (loss fit, wire, window, flux, temperature); windings 0 primary, 1 secondary.
    Core(mag::Problem),
    /// The build does not have the two windings.
    Windings,
    /// As built, the secondary cannot reach the output with a pulse under half a period at `vin`.
    CannotReach { vin: f64 },
    /// As built, the pulse leaves less than the dead time at `vin`.
    DeadTime { vin: f64, margin: f64 },
    /// As built, the duty at `vin` is above the requirements' maximum.
    DutyAboveMax { vin: f64, duty: f64, max: f64 },
    /// As built, the magnetising current is too large for the load current at `vin` at full load.
    MagnetisingTooLarge { vin: f64 },
    /// The winding's solid wire is at the end of the suggestion's scan ([`WIRE_SCAN_MAX`]): a bigger single wire is no answer at the
    /// switching frequency; more strands or litz are. Winding 0 primary, 1 secondary.
    WireAtScanLimit { winding: usize },
}

/// Largest bare diameter the wire suggestion tries (m): the end of `magnetics::suggest_wire_insulated`'s scan.
pub const WIRE_SCAN_MAX: f64 = 3.0e-3;

/// Every failed check at Vin min and max, full load, for the tab 2 design `spec`, output inductance `l` and the
/// requirements' maximum duty `dmax`.
/// The larger of the total transformer losses (W) at Vin min and max, full load, for ranking windings that pass.
pub fn worst_loss(spec: &br::Spec, l: f64, build: &Build) -> f64 {
    let s = as_built(spec, build);
    [s.vin_min, s.vin_max].iter().map(|&vin| evaluate(build, &s, &br::operate(&s, l, vin, 1.0)).p_total).filter(|x| x.is_finite()).fold(0.0, f64::max)
}

pub fn check(spec: &br::Spec, l: f64, build: &Build, dmax: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if build.secondaries.len() != 1 {
        v.push(Problem::Windings);
        return v;
    }
    if build.material.fits.is_empty() {
        v.push(Problem::Core(mag::Problem::NoLossFit));
    } else if !build.material.fit_covers(spec.fsw) {
        v.push(Problem::Core(mag::Problem::FrequencyOutsideFit));
    }
    for (k, w) in std::iter::once(&build.primary).chain(&build.secondaries).enumerate() {
        if w.insulation != Insulation::Litz && w.d >= WIRE_SCAN_MAX * (1.0 - 1e-9) {
            v.push(Problem::WireAtScanLimit { winding: k });
        }
    }
    let s = as_built(spec, build);
    let mut first = true;
    for vin in [s.vin_min, s.vin_max] {
        let p = br::operate(&s, l, vin, 1.0);
        if !(p.duty.is_finite() && p.duty > 0.0 && p.duty < 0.5) {
            v.push(Problem::CannotReach { vin });
            continue;
        }
        if p.dead_margin < 0.0 {
            v.push(Problem::DeadTime { vin, margin: p.dead_margin });
        }
        if p.duty > dmax * (1.0 + 1e-9) {
            v.push(Problem::DutyAboveMax { vin, duty: p.duty, max: dmax });
        }
        if !p.mag_ok {
            v.push(Problem::MagnetisingTooLarge { vin });
        }
        let r = evaluate(build, &s, &p);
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

/// Whether `secondary`/`variant` windings are halves: (primary halves, secondary halves).
pub fn halves(variant: Variant, secondary: Secondary) -> (u32, u32) {
    (variant.primary_halves(), secondary.halves())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magnetics::{Core, LossFit, Material, RhoBand, MU0};

    // Made-up core (about an ETD34 size) and a ferrite-like material (no vendor data in this crate).
    fn build() -> Build {
        let core = Core {
            family: "X".into(), size: "X34".into(), le: 78e-3, ae: 97e-6, amin: 91e-6, ve: 7.6e-6, lleg: 25e-3,
            bcf: 19.6e-3, hw: 6.0e-3, lav: 60e-3, materials: vec!["M".into()],
        };
        let fit = LossFit { cm: 2e-3, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = Material {
            name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 400e3,
            resistivity: vec![RhoBand { f_max: 400e3, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        };
        Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.2,
            gap: 0.0, min_gap: 0.0, primary: Wire::new(1, 0.3e-3, 1), secondaries: vec![Wire::new(1, 0.3e-3, 1)], split: false,
        }
    }

    fn spec(v: Variant, sec: Secondary) -> br::Spec {
        let mut s = br::Spec::starter(v, sec);
        s.fsw = 100e3;
        // Balanced pulses: the DC bias has its own test.
        s.vs_mismatch = 0.0;
        s.n = br::suggest_n(&s, v.default_dmax());
        s.lm = br::suggest_lm(&s, 0.1);
        s
    }

    fn apply(b: &mut Build, g: &Suggestion) {
        b.primary = Wire { turns: g.n1, d: g.d[0], strands: g.strands[0], ..b.primary };
        b.secondaries[0] = Wire { turns: g.n2, d: g.d[1], strands: g.strands[1], ..b.secondaries[0] };
    }

    /// The suggested turns are the fewest that keep the peak flux at the limit; N2 rounds up so the ratio as built is at
    /// most tab 2's; the stage's currents reach the windings; no problems, for all nine pairings.
    #[test]
    fn suggestion_meets_the_limit() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let l = br::suggest_l(&s);
                let mut b = build();
                let g = suggest(&s, l, &b);
                let bp = |n1| b_peak(g.volt_seconds, 0.0, 0.0, n1, b.core.amin);
                let n_flux = (1..).find(|&n1| bp(n1) <= b.bpk_max * (1.0 + 1e-12)).unwrap();
                assert!(g.n1 >= n_flux && g.n1 <= n_flux + (n_flux / 2).max(2), "{v:?}/{sec:?}: {} from {n_flux}", g.n1);
                assert!(g.n1 as f64 / g.n2 as f64 <= s.n && g.n1 as f64 / (g.n2 - 1).max(1) as f64 > s.n * 0.999, "{v:?}/{sec:?}");
                apply(&mut b, &g);
                let a = as_built(&s, &b);
                let lm = MU0 * 2000.0 * (g.n1 as f64).powi(2) * 97e-6 / 78e-3;
                assert!((a.lm - lm).abs() < 1e-12 * lm);
                let p = check(&s, l, &b, v.default_dmax());
                assert!(p.iter().all(|p| !matches!(p, Problem::Windings | Problem::CannotReach { .. } | Problem::DutyAboveMax { .. } | Problem::Core(mag::Problem::Saturation { .. } | mag::Problem::AboveBLimit { .. }))), "{v:?}/{sec:?}: {p:?}");
            }
        }
    }

    /// In CCM the volt-seconds per pulse are n·(Vout + Vf)·T/2 at any input, for every primary (the half bridge's pulse sees
    /// Vin/2 for twice the time).
    /// With losses fed back the pulse is longer than the ideal stage's, so turns sized on the ideal stage can leave the
    /// flux above the limit; `suggest_fed` adds turns until the fed stage's flux checks pass.
    #[test]
    fn fed_suggestion_adds_turns_when_the_losses_lengthen_the_pulse() {
        let flux = |p: &Problem| matches!(p, Problem::Core(mag::Problem::AboveBLimit { .. } | mag::Problem::Saturation { .. }));
        let mut worked = false;
        for v in Variant::ALL {
            let s = spec(v, Secondary::CenterTap);
            let l = br::suggest_l(&s);
            let b = build();
            let ideal = suggest(&s, l, &b);
            for share in [0.05, 0.10, 0.20, 0.30] {
                let w = share * s.vout * s.iout;
                let fed = br::Spec {
                    extra: Some(crate::flyback::ExtraPower { points: vec![], vins: vec![s.vin_min, s.vin_max], loads: vec![0.0, 1.0], p: vec![vec![w, w]; 2], input: None }),
                    ..s.clone()
                };
                let mut t = b.clone();
                ideal.apply_to(&mut t);
                let ideal_fails = check(&fed, l, &t, v.default_dmax()).iter().any(flux);
                let g = suggest_fed(&s, &fed, l, &b, v.default_dmax());
                let mut t = b.clone();
                g.apply_to(&mut t);
                let after = check(&fed, l, &t, v.default_dmax());
                if ideal_fails {
                    worked = true;
                    // Either the flux now passes, or the search gave up and returned the ideal suggestion unchanged.
                    assert!(!after.iter().any(flux) || g == ideal, "{v:?} {share}: {after:?}");
                    assert!(g.n1 >= ideal.n1, "{v:?} {share}");
                } else {
                    assert_eq!(g, ideal, "{v:?} {share}: no change when the ideal suggestion already passes");
                }
            }
        }
        assert!(worked, "no case where the ideal suggestion failed the fed flux check: the test is not testing");
    }

    #[test]
    fn volt_seconds_follow_the_output() {
        for v in Variant::ALL {
            let s = spec(v, Secondary::CenterTap);
            let l = br::suggest_l(&s);
            let want = s.n * (s.vout + s.vf) / (2.0 * s.fsw);
            assert!((volt_seconds(&s, l) - want).abs() < 1e-9 * want, "{v:?}: {} vs {want}", volt_seconds(&s, l));
        }
    }

    /// The windings are wound as pairs: turns of all the halves for the layers and DC resistance, the half's own current.
    #[test]
    fn halves_are_wound_as_pairs() {
        let s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = br::suggest_l(&s);
        let mut b = build();
        let g = suggest(&s, l, &b);
        apply(&mut b, &g);
        let w = wires(&s, &b);
        assert_eq!((w[0].turns, w[1].turns), (2 * g.n1, 2 * g.n2));
        let a = as_built(&s, &b);
        let p = br::operate(&a, l, 48.0, 1.0);
        let r = evaluate(&b, &a, &p);
        assert!(r.converged && r.windings.len() == 2);
        assert_eq!((r.windings[0].i_rms, r.windings[1].i_rms), (p.primary.rms, p.secondary.rms));
        assert!((r.p_total - r.p_core - r.windings.iter().map(|w| w.loss).sum::<f64>()).abs() < 1e-12);
        assert!((r.t - b.ambient - r.p_total * r.rth).abs() < 1e-5);
        // Bridge: one winding each.
        let s2 = spec(Variant::FullBridge, Secondary::CurrentDoubler);
        let w2 = wires(&s2, &b);
        assert_eq!((w2[0].turns, w2[1].turns), (g.n1, g.n2));
    }

    /// B peak adds the DC bias flux Lm·I_dc/(N1·Amin) to λ/(2·N1·Amin).
    #[test]
    fn bias_adds_to_the_peak() {
        let b0 = b_peak(100e-6, 500e-6, 0.0, 10, 90e-6);
        let b1 = b_peak(100e-6, 500e-6, 0.2, 10, 90e-6);
        assert!((b0 - 100e-6 / 2.0 / (10.0 * 90e-6)).abs() < 1e-15);
        assert!((b1 - b0 - 500e-6 * 0.2 / (10.0 * 90e-6)).abs() < 1e-15);
    }

    /// A pulse mismatch drives a DC bias through the ungapped push-pull (nothing blocks it) and adds flux; a blocking
    /// capacitor in the full bridge removes it.
    #[test]
    fn mismatch_bias_raises_the_peak() {
        let mut b = build();
        let mut s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = br::suggest_l(&s);
        let g = suggest(&s, l, &b);
        apply(&mut b, &g);
        let at = |s: &br::Spec| {
            let a = as_built(s, &b);
            evaluate(&b, &a, &br::operate(&a, l, 48.0, 1.0))
        };
        let clean = at(&s);
        s.vs_mismatch = 0.01;
        let biased = at(&s);
        assert!(biased.b_pk > clean.b_pk && (clean.b_pk - clean.b_pk_ac).abs() < 1e-15);
        let mut fb = spec(Variant::FullBridge, Secondary::CenterTap);
        fb.vs_mismatch = 0.01;
        fb.c_block = Some(4.7e-6);
        let a = as_built(&fb, &b);
        let r = evaluate(&b, &a, &br::operate(&a, br::suggest_l(&fb), 48.0, 1.0));
        assert!((r.b_pk - r.b_pk_ac).abs() < 1e-15);
    }

    /// The checks: too few turns exceed the flux limit, one secondary turn fewer exceeds the duty, a missing winding is reported.
    /// A solid wire at the end of the suggestion's scan is reported; litz is not.
    #[test]
    fn wire_at_scan_limit_is_reported() {
        let s = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = br::suggest_l(&s);
        let mut b = build();
        let g = suggest(&s, l, &b);
        apply(&mut b, &g);
        // The suggestion uses strands where a solid wire would end at the scan limit (finding 41): no problem reported.
        assert!(g.strands[1] > 1 && g.d[1] < WIRE_SCAN_MAX, "starter secondary: {} strands of {} mm", g.strands[1], g.d[1] * 1e3);
        assert!(!check(&s, l, &b, 0.49).iter().any(|p| matches!(p, Problem::WireAtScanLimit { .. })));
        // A solid wire typed at the limit is still reported.
        b.secondaries[0].strands = 1;
        b.secondaries[0].d = WIRE_SCAN_MAX;
        assert!(check(&s, l, &b, 0.49).contains(&Problem::WireAtScanLimit { winding: 1 }));
        b.secondaries[0].strands = 8;
        b.secondaries[0].d = 1.0e-3;
        assert!(!check(&s, l, &b, 0.49).iter().any(|p| matches!(p, Problem::WireAtScanLimit { .. })));
    }

    #[test]
    fn checks() {
        let s = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = br::suggest_l(&s);
        let mut b = build();
        let g = suggest(&s, l, &b);
        apply(&mut b, &g);
        let mut few = b.clone();
        few.primary.turns = 1;
        few.secondaries[0].turns = 1;
        let p = check(&s, l, &few, 0.45);
        assert!(p.iter().any(|p| matches!(p, Problem::Core(mag::Problem::Saturation { .. } | mag::Problem::AboveBLimit { .. }))), "{p:?}");
        let mut more = b.clone();
        more.secondaries[0].turns -= 1;
        assert!(check(&s, l, &more, 0.45).iter().any(|p| matches!(p, Problem::DutyAboveMax { .. } | Problem::CannotReach { .. })));
        let mut none = b.clone();
        none.secondaries.clear();
        assert_eq!(check(&s, l, &none, 0.45), vec![Problem::Windings]);
    }

    /// Leakage: grows with N1², falls with a split (sandwiched) primary by about four, is referred to one conducting half for the push-pull, and matches the textbook
    /// μ0·N²·MLT/b·(h_p + h_s)/3 + gap term for a one-layer-each winding.
    #[test]
    fn leakage_estimate() {
        let s = spec(Variant::FullBridge, Secondary::FullBridgeRect);
        let l = br::suggest_l(&s);
        let mut b = build();
        let g = suggest(&s, l, &b);
        apply(&mut b, &g);
        let l1 = leakage(&s, &b).expect("fits");
        assert!(l1 > 0.0 && l1 < 1e-3, "{l1}");
        // By hand: primary then secondary, each of its layers, the MMF running 0 → N1 → 0.
        let w = wires(&s, &b);
        let (n1, bw) = (w[0].turns as f64, b.breadth());
        let lay = |wr: &Wire| mag::layers_outer(wr.turns, wr.side_by_side(), wr.outer(), bw).unwrap() as f64 * wr.outer();
        let by_hand = mag::MU0 * b.core.lav / bw * (n1 * n1 * (lay(&w[0]) + lay(&w[1])) / 3.0 + b.insulation * n1 * n1);
        assert!((l1 / by_hand - 1.0).abs() < 1e-9, "{l1} vs {by_hand}");
        // Splitting the primary around the secondary: a quarter-ish.
        let mut sp = b.clone();
        sp.split = true;
        let l2 = leakage(&s, &sp).expect("fits");
        assert!(l2 < 0.5 * l1 && l2 > 0.15 * l1, "split {l2} vs {l1}");
        // Twice the primary turns (secondary following): about four times as much, within the layer rounding.
        let mut big = b.clone();
        big.primary.turns *= 2;
        big.secondaries[0].turns *= 2;
        let l4 = leakage(&s, &big).expect("fits");
        assert!(l4 > 2.5 * l1, "{l4} vs {l1}");
        // The push-pull's conducting half only: a bifilar pair has the field of half the turns.
        let pp = spec(Variant::PushPull, Secondary::CenterTap);
        let mut bp = build();
        let gp = suggest(&pp, br::suggest_l(&pp), &bp);
        apply(&mut bp, &gp);
        assert!(leakage(&pp, &bp).unwrap() > 0.0);
    }
}
