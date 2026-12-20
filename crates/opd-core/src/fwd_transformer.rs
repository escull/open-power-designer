// SPDX-License-Identifier: GPL-3.0-or-later
//! Forward transformer (slice 3, step 3: tab 3, top section): primary N1, secondary N2 and (single-switch) reset
//! winding N3 on a library core, ungapped by default, built from the transformer model's parts (`magnetics`: core /
//! material library, core-loss fit with the eddy term, wires with layers and FR, insulation kinds, Rth, the
//! temperature loop). Design note `design/forward_transformer.md` (assumptions X1-X10).
//!
//! Unlike the flyback's, a forward transformer stores no energy: the flux is set by the volt-seconds on the primary,
//! λ = Vin·t_on (= n·(Vout + Vf)·T in CCM at any input), ΔB = λ/(N1·A). After the reset the single- and two-switch
//! cores sit at the remanence B_r (the reset only takes H back to zero), so the flux runs from B_r to B_r + ΔB; the
//! active clamp drives the magnetising current negative and the flux swings ±ΔB/2. The magnetising inductance comes
//! from the core: Lm = µ0·µe·N1²·Ae/le.
//!
//! The build is `magnetics::Build` with `primary` = N1 and `secondaries` = [secondary N2] or [secondary N2, reset N3]
//! (single-switch). The windings sit primary (or its two halves around the secondary when split), secondary, then the
//! reset winding outside; the reset winding carries current only while the others do not, so it sits in no field of
//! theirs (field ratio 1).

use crate::flyback::Current;
use crate::forward::{self as fw, Point, Variant};
use crate::inductor::core_loss;
use crate::magnetics::{self as mag, geometry, inductance, sections, share_wires, winding_at, BpkLimit, Build, WindingResult, Wire, BULGE};

/// Remanence the single- and two-switch cores start from after the reset (T, X3, GUESS: about what power ferrites
/// show at 80-100 °C; a small gap lowers it). The user can change it.
pub const DEFAULT_B_REM: f64 = 0.1;

/// How close (as a share) the whole-turns ratio N1/N2 should come to tab 2's n before the suggestion stops adding
/// primary turns (X6, GUESS).
pub const RATIO_TOLERANCE: f64 = 0.02;

/// The flux runs one way (from the remanence) rather than both ways (active clamp).
pub fn unipolar(v: Variant) -> bool {
    v != Variant::ActiveClamp
}

/// Whether the variant has a reset winding.
pub fn has_reset_winding(v: Variant) -> bool {
    v == Variant::SingleSwitch
}

/// Peak flux in Amin for volt-seconds `lambda` on N1 turns (T): B_r + λ/(N1·Amin), or λ/(2·N1·Amin) for the clamp.
pub fn b_peak(v: Variant, lambda: f64, n1: u32, amin: f64, b_rem: f64) -> f64 {
    let swing = lambda / (n1.max(1) as f64 * amin);
    if unipolar(v) { b_rem + swing } else { swing / 2.0 }
}

/// The stage as built: n = N1/N2, N3/N1 (single-switch) and Lm from the core, turns and gap.
pub fn as_built(spec: &fw::Spec, build: &Build) -> fw::Spec {
    let n1 = build.primary.turns.max(1);
    let mut s = spec.clone();
    if let Some(sec) = build.secondaries.first() {
        s.n = n1 as f64 / sec.turns.max(1) as f64;
    }
    if has_reset_winding(spec.variant) {
        if let Some(r) = build.secondaries.get(1) {
            s.n_reset = r.turns.max(1) as f64 / n1 as f64;
        }
    }
    s.lm = inductance(&build.core, build.material.mu_i, n1, build.gap);
    s
}

/// Per winding (primary, secondary, reset): its sections as (turns, field ratio); and the number of sections.
fn layout(n1: u32, n2: u32, n3: Option<u32>, split: bool) -> (Vec<Vec<(u32, f64)>>, usize) {
    let secs = sections(n1, &[n2], &[1.0], split);
    let mut geo = geometry(&secs, 2);
    let mut count = secs.len();
    if let Some(n3) = n3 {
        geo.push(vec![(n3, 1.0)]);
        count += 1;
    }
    (geo, count)
}

/// The windings' currents at `p`: primary, secondary (= rectifier diode), reset winding (single-switch).
fn currents(v: Variant, p: &Point) -> Vec<Current> {
    let mut c = vec![p.primary, p.out.switch];
    if has_reset_winding(v) {
        c.push(p.reset);
    }
    c
}

impl Suggestion {
    /// Put the suggested turns and wire diameters (and no gap) into `b`.
    pub fn apply_to(&self, b: &mut Build) {
        b.gap = 0.0;
        (b.primary.turns, b.primary.d) = (self.n1, self.d[0]);
        if let Some(w) = b.secondaries.get_mut(0) {
            (w.turns, w.d) = (self.n2, self.d[1]);
        }
        if let (Some(n3), Some(w), Some(&d)) = (self.n3, b.secondaries.get_mut(1), self.d.get(2)) {
            (w.turns, w.d) = (n3, d);
        }
    }
}

/// The suggestion made good against the stage that carries the fed-back losses (`fed`). `suggest` sizes the turns from
/// the ideal stage's volt-seconds, but the losses lengthen the pulse (the duty rises to hold the output), so with a lossy
/// FET or rectifier the as-built flux can land above the limit (found in the two-switch walk-through, 2026-11-15: B peak
/// 252 mT against 251 mT). This adds primary turns, one at a time and with the ratio and wires re-chosen, until the flux
/// checks of the fed stage pass (at most 60 more turns, never more than three times the first count).
pub fn suggest_fed(spec: &fw::Spec, fed: &fw::Spec, l: f64, build: &Build, b_rem: f64, dmax: f64) -> Suggestion {
    let first = suggest(spec, l, build, b_rem);
    let flux_fails = |g: &Suggestion| {
        let mut trial = build.clone();
        g.apply_to(&mut trial);
        check(fed, l, &trial, b_rem, dmax).iter().any(|p| matches!(p, Problem::Core(mag::Problem::AboveBLimit { .. } | mag::Problem::Saturation { .. })))
    };
    if !flux_fails(&first) {
        return first;
    }
    let cap = first.n1.saturating_mul(3);
    let mut g = first.clone();
    for _ in 0..60 {
        let next = suggest_min(spec, l, build, b_rem, g.n1 + 1);
        if next.n1 > cap {
            break;
        }
        g = next;
        if !flux_fails(&g) {
            return g;
        }
    }
    // Not reached within the limits (the real fault is elsewhere: a core too small): the ideal suggestion, so the problem
    // line says what is wrong rather than a long winding hiding it.
    first
}

/// Largest volt-seconds over Vin min / max at full load (V·s).
fn volt_seconds(spec: &fw::Spec, l: f64) -> f64 {
    [spec.vin_min, spec.vin_max].iter().map(|&v| fw::operate(spec, l, v, 1.0)).map(|p| p.vin * p.t_on).fold(0.0, f64::max)
}

/// The peak-flux limits (as the inductor's, `inductor::bpk_limit`): 80 % of Bsat at ambient + allowed rise, and the
/// peak flux whose swing gives a core loss of the budget (the lower of `of_power` × the output power and half the
/// allowed loss rise / Rth): b_ac = ΔB/2 in Ae, peak in Amin from the remanence (or ±ΔB/2 for the clamp).
pub fn bpk_limit(spec: &fw::Spec, build: &Build, of_power: f64, b_rem: f64) -> BpkLimit {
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
        // ΔB in Amin = 2·b_ac·Ae/Amin.
        let swing = 2.0 * lo * build.core.ae / build.core.amin;
        if unipolar(spec.variant) { b_rem + swing } else { swing / 2.0 }
    });
    BpkLimit { saturation, budget, by_power, loss }
}

/// Suggested turns and wires.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub n1: u32,
    pub n2: u32,
    /// Reset winding (single-switch).
    pub n3: Option<u32>,
    /// Bare diameters: primary, secondary, reset.
    pub d: Vec<f64>,
    /// The volt-seconds the turns are set for (V·s).
    pub volt_seconds: f64,
}

/// Turns and wires for `build`'s core, material, flux limit, strands and insulation, from the tab 2 design `spec`
/// with output inductance `l`. N1: the fewest turns with the peak flux at or below the limit, or a few more (up to
/// 1.5×) until the whole-turns ratio comes within [`RATIO_TOLERANCE`] of n; N2 = ⌈N1/n⌉ (the as-built ratio is then
/// at most n, so the duty at Vin min stays at or below the one n was chosen for); N3 = round(N1·N3/N1). Wires at the full-load corner with the largest primary RMS, the window shared by ampere-turns.
pub fn suggest(spec: &fw::Spec, l: f64, build: &Build, b_rem: f64) -> Suggestion {
    suggest_min(spec, l, build, b_rem, 0)
}

/// The suggested winding with the primary turns for the flux taken as at least `min_n1` (the whole-turn ratio search
/// and the wire sharing then follow from that count).
fn suggest_min(spec: &fw::Spec, l: f64, build: &Build, b_rem: f64, min_n1: u32) -> Suggestion {
    let lambda = volt_seconds(spec, l);
    let amin = build.core.amin;
    let swing = if unipolar(spec.variant) { build.bpk_max - b_rem } else { 2.0 * build.bpk_max };
    let n_flux = if swing > 0.0 { (lambda / (swing * amin) * (1.0 - 1e-12)).ceil().clamp(1.0, 10_000.0) as u32 } else { 10_000 };
    let n_flux = n_flux.max(min_n1);
    let n2_for = |n1: u32| ((n1 as f64 / spec.n) * (1.0 - 1e-9)).ceil().max(1.0) as u32;
    let ratio = |n1: u32| n1 as f64 / n2_for(n1) as f64;
    // Whole turns: the first count up to 1.5× the flux turns whose ratio is within RATIO_TOLERANCE of n, else the
    // closest (fewest turns on a tie). 8:7 for n = 1.296 would cut the duty at Vin min from 45 % to 40 %; 9:7 is 1 % off.
    let range = n_flux..=(n_flux + n_flux / 2).max(n_flux + 2);
    let n1 = range
        .clone()
        .find(|&n1| ratio(n1) >= spec.n * (1.0 - RATIO_TOLERANCE))
        .unwrap_or_else(|| range.fold(n_flux, |best, n1| if ratio(n1) > ratio(best) { n1 } else { best }));
    let n2 = n2_for(n1);
    let n3 = has_reset_winding(spec.variant).then(|| (n1 as f64 * spec.n_reset).round().max(1.0) as u32);
    let mut shape = build.clone();
    shape.gap = 0.0;
    shape.primary.turns = n1;
    if let Some(w) = shape.secondaries.get_mut(0) {
        w.turns = n2;
    }
    if let (Some(n3), Some(w)) = (n3, shape.secondaries.get_mut(1)) {
        w.turns = n3;
    }
    let s = as_built(spec, &shape);
    let worst = [s.vin_min, s.vin_max]
        .iter()
        .map(|&v| fw::operate(&s, l, v, 1.0))
        .max_by(|a, b| a.primary.rms.total_cmp(&b.primary.rms))
        .unwrap();
    let (geo, n_secs) = layout(n1, n2, n3, build.split);
    let mut wires = vec![shape.primary, Wire { turns: n2, ..shape.secondaries.first().copied().unwrap_or(Wire::new(n2, 0.0, 1)) }];
    if let Some(n3) = n3 {
        wires.push(Wire { turns: n3, ..shape.secondaries.get(1).copied().unwrap_or(Wire::new(n3, 0.0, 1)) });
    }
    let free = build.core.hw / BULGE - build.insulation * n_secs as f64;
    let d = share_wires(&wires, &currents(spec.variant, &worst), &geo, spec.fsw, build, free, build.ambient + build.rise_max);
    Suggestion { n1, n2, n3, d, volt_seconds: lambda }
}

/// The transformer at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    /// Magnetising inductance as built (H).
    pub lm: f64,
    /// Volt-seconds on the primary (V·s); flux swing in Ae and peak flux in Amin (T).
    pub volt_seconds: f64,
    pub delta_b: f64,
    pub b_pk: f64,
    /// Temperature (°C) and the saturation flux there (T).
    pub t: f64,
    pub bsat: f64,
    pub converged: bool,
    pub p_core: f64,
    pub p_eddy: Option<f64>,
    /// Primary, secondary, reset winding.
    pub windings: Vec<WindingResult>,
    pub p_copper: f64,
    pub p_total: f64,
    pub rth: f64,
    /// Build height including insulation and bulge (m).
    pub height: f64,
}

/// Losses and temperature at `p`, an operating point of the as-built stage (`as_built`). T = Ta + P(T)·Rth by
/// fixed-point iteration (as the flyback transformer's).
pub fn evaluate(build: &Build, spec: &fw::Spec, p: &Point, b_rem: f64) -> Result {
    let core = &build.core;
    let n1 = build.primary.turns.max(1);
    let lambda = p.vin * p.t_on;
    let delta_b = lambda / (n1 as f64 * core.ae);
    let b_pk = b_peak(spec.variant, lambda, n1, core.amin, b_rem);
    let rth = mag::thermal_resistance(core.ve);
    let f = spec.fsw;
    let wires: Vec<Wire> = std::iter::once(build.primary).chain(build.secondaries.iter().copied()).collect();
    let n3 = has_reset_winding(spec.variant).then(|| wires.get(2).map_or(1, |w| w.turns));
    let (geo, n_secs) = layout(n1, wires.get(1).map_or(1, |w| w.turns), n3, build.split);
    let cur = currents(spec.variant, p);
    let at = |t: f64| {
        let (pc, eddy) = core_loss(build, f, delta_b / 2.0, t);
        let w: Vec<WindingResult> = wires.iter().zip(&cur).zip(&geo).map(|((w, c), g)| winding_at(w, c, f, build, t, g)).collect();
        (pc, eddy, w)
    };
    let mut t = build.ambient + build.rise_max / 2.0;
    let mut converged = false;
    for _ in 0..200 {
        let (pc, _, w) = at(t);
        let t_new = build.ambient + (pc + w.iter().map(|w| w.loss).sum::<f64>()) * rth;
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
    Result {
        lm: spec.lm,
        volt_seconds: lambda,
        delta_b,
        b_pk,
        t,
        bsat: build.material.bsat(t),
        converged,
        p_core,
        p_eddy,
        windings,
        p_copper,
        p_total: p_core + p_copper,
        rth,
        height,
    }
}

/// A failed check of the forward transformer.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The transformer's own checks (loss fit, wire, window, flux, temperature); windings 0 primary, 1 secondary,
    /// 2 reset.
    Core(mag::Problem),
    /// The build does not have the windings the variant needs.
    Windings,
    /// As built, the secondary cannot reach the output at `vin`.
    CannotReach { vin: f64 },
    /// As built, the core does not reset at `vin`.
    NotReset { vin: f64, duty: f64, limit: f64 },
    /// As built, the duty at `vin` is above the requirements' maximum.
    DutyAboveMax { vin: f64, duty: f64, max: f64 },
}

/// Every failed check at Vin min and max, full load, for the tab 2 design `spec`, output inductance `l` and the
/// requirements' maximum duty `dmax`.
/// The larger of the total transformer losses (W) at Vin min and max, full load, for ranking windings that pass.
pub fn worst_loss(spec: &fw::Spec, l: f64, build: &Build, b_rem: f64) -> f64 {
    let s = as_built(spec, build);
    [s.vin_min, s.vin_max].iter().map(|&vin| evaluate(build, &s, &fw::operate(&s, l, vin, 1.0), b_rem).p_total).filter(|x| x.is_finite()).fold(0.0, f64::max)
}

pub fn check(spec: &fw::Spec, l: f64, build: &Build, b_rem: f64, dmax: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    let need = 1 + has_reset_winding(spec.variant) as usize;
    if build.secondaries.len() != need {
        v.push(Problem::Windings);
        return v;
    }
    if build.material.fits.is_empty() {
        v.push(Problem::Core(mag::Problem::NoLossFit));
    } else if !build.material.fit_covers(spec.fsw) {
        v.push(Problem::Core(mag::Problem::FrequencyOutsideFit));
    }
    let s = as_built(spec, build);
    let mut first = true;
    for vin in [s.vin_min, s.vin_max] {
        let p = fw::operate(&s, l, vin, 1.0);
        if !(p.duty.is_finite() && p.duty < 1.0) {
            v.push(Problem::CannotReach { vin });
            continue;
        }
        if !p.reset_ok {
            v.push(Problem::NotReset { vin, duty: p.duty, limit: s.reset_duty_max(vin) });
        }
        if p.duty > dmax * (1.0 + 1e-9) {
            v.push(Problem::DutyAboveMax { vin, duty: p.duty, max: dmax });
        }
        let r = evaluate(build, &s, &p, b_rem);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magnetics::{Core, LossFit, Material, RhoBand, MU0};

    // Made-up core (about an ETD29 size) and a ferrite-like material (no vendor data in this crate).
    fn build(v: Variant) -> Build {
        let core = Core {
            family: "X".into(), size: "X29".into(), le: 72e-3, ae: 76e-6, amin: 71e-6, ve: 5.5e-6, lleg: 22e-3,
            bcf: 19.6e-3, hw: 4.5e-3, lav: 53e-3, materials: vec!["M".into()],
        };
        let fit = LossFit { cm: 2e-3, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = Material {
            name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 400e3,
            resistivity: vec![RhoBand { f_max: 400e3, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        };
        let n_sec = 1 + has_reset_winding(v) as usize;
        Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.25,
            gap: 0.0, min_gap: 0.0, primary: Wire::new(1, 0.3e-3, 1), secondaries: vec![Wire::new(1, 0.3e-3, 1); n_sec],
            split: false,
        }
    }

    fn spec(v: Variant) -> fw::Spec {
        let mut s = fw::Spec {
            variant: v, vin_min: 36.0, vin_max: 75.0, vout: 12.0, iout: 4.0, fsw: 200e3, vf: 0.5, ripple: 0.3,
            n: 0.0, lm: 0.0, n_reset: 1.0, extra: None,
        };
        s.n = fw::suggest_n(&s, v.default_dmax());
        s.lm = fw::suggest_lm(&s, 0.1);
        s
    }

    fn apply(b: &mut Build, g: &Suggestion) {
        b.primary = Wire { turns: g.n1, d: g.d[0], ..b.primary };
        b.secondaries[0] = Wire { turns: g.n2, d: g.d[1], ..b.secondaries[0] };
        if let Some(n3) = g.n3 {
            b.secondaries[1] = Wire { turns: n3, d: g.d[2], ..b.secondaries[1] };
        }
    }

    /// The suggested turns are the fewest that keep the peak flux at the limit; N2 rounds up so the as-built ratio
    /// is at most the tab 2 one; Lm = µ0·µi·N1²·Ae/le without a gap; the hand check of the design note (§7).
    #[test]
    fn suggestion_meets_the_limit() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = fw::suggest_l(&s);
            let mut b = build(v);
            let g = suggest(&s, l, &b, DEFAULT_B_REM);
            // CCM at both corners: λ = n·(Vout + Vf)·T.
            assert!((g.volt_seconds - s.n * 12.5 / 200e3).abs() < 1e-12, "{v:?}");
            let bp = |n1| b_peak(v, g.volt_seconds, n1, b.core.amin, DEFAULT_B_REM);
            let n_flux = (1..).find(|&n1| bp(n1) <= b.bpk_max * (1.0 + 1e-12)).unwrap();
            assert!(g.n1 >= n_flux && g.n1 <= n_flux + (n_flux / 2).max(2), "{v:?}: {} from {n_flux}", g.n1);
            let close = |n1: u32| n1 as f64 / (n1 as f64 / s.n * (1.0 - 1e-9)).ceil() >= 0.98 * s.n;
            assert!((n_flux..g.n1).all(|n1| !close(n1)), "{v:?}: an earlier count is close enough");
            assert!(g.n1 as f64 / g.n2 as f64 <= s.n && g.n1 as f64 / (g.n2 - 1) as f64 > s.n);
            assert_eq!(g.n3, has_reset_winding(v).then_some(g.n1));
            apply(&mut b, &g);
            let a = as_built(&s, &b);
            let lm = MU0 * 2000.0 * (g.n1 as f64).powi(2) * 76e-6 / 72e-3;
            assert!((a.lm - lm).abs() < 1e-12 * lm);
            let p = check(&s, l, &b, DEFAULT_B_REM, v.default_dmax());
            assert!(p.is_empty(), "{v:?}: {p:?}");
        }
        // Hand check (single-switch): n = 1.296, λ = 1.296·12.5 V·5 µs = 81.0 µV·s; limit 250 mT from 100 mT:
        // N1 = ⌈81.0e-6 / (0.15·71e-6)⌉ = ⌈7.606⌉ = 8, N2 = ⌈8/1.296⌉ = 7 gives n 1.143 (11.8 % low); 9:7 gives 1.286
        // (0.8 % low): N1 = 9, N2 = 7, N3 = 9.
        let s = spec(Variant::SingleSwitch);
        let g = suggest(&s, fw::suggest_l(&s), &build(Variant::SingleSwitch), DEFAULT_B_REM);
        assert_eq!((g.n1, g.n2, g.n3), (9, 7, Some(9)));
    }

    /// With losses fed back the pulse is longer than the ideal stage's, so turns sized on the ideal stage can leave the
    /// flux above the limit; `suggest_fed` adds turns until the fed stage's flux checks pass.
    #[test]
    fn fed_suggestion_adds_turns_when_the_losses_lengthen_the_pulse() {
        let flux = |p: &Problem| matches!(p, Problem::Core(mag::Problem::AboveBLimit { .. } | mag::Problem::Saturation { .. }));
        let mut worked = false;
        for v in [Variant::TwoSwitch, Variant::SingleSwitch] {
            let s = spec(v);
            let l = fw::suggest_l(&s);
            let b = build(v);
            let ideal = suggest(&s, l, &b, DEFAULT_B_REM);
            // A lossy stage: a few watts carried (the 48 W output).
            for share in [0.05, 0.10, 0.15, 0.25] {
                let w = share * 12.0 * 4.0;
                let fed = fw::Spec {
                    extra: Some(crate::flyback::ExtraPower { points: vec![], vins: vec![s.vin_min, s.vin_max], loads: vec![0.0, 1.0], p: vec![vec![w, w]; 2], input: None }),
                    ..s.clone()
                };
                let mut t = b.clone();
                ideal.apply_to(&mut t);
                let ideal_fails = check(&fed, l, &t, DEFAULT_B_REM, v.default_dmax()).iter().any(flux);
                let g = suggest_fed(&s, &fed, l, &b, DEFAULT_B_REM, v.default_dmax());
                let mut t = b.clone();
                g.apply_to(&mut t);
                let after = check(&fed, l, &t, DEFAULT_B_REM, v.default_dmax());
                assert!(!after.iter().any(flux), "{v:?} {share}: {after:?}");
                if ideal_fails {
                    assert!(g.n1 > ideal.n1, "{v:?} {share}: {} vs {}", g.n1, ideal.n1);
                    worked = true;
                } else {
                    assert_eq!(g, ideal, "no change when the ideal suggestion already passes");
                }
            }
        }
        assert!(worked, "no case where the ideal suggestion failed the fed flux check: the test is not testing");
    }

    /// The active clamp's flux swings both ways: for the same volt-seconds and no remanence it needs half the turns.
    #[test]
    fn clamp_swings_both_ways() {
        let lambda = 100e-6;
        let (n_one, n_both) = (10, 5);
        let one = b_peak(Variant::TwoSwitch, lambda, n_one, 70e-6, 0.0);
        let both = b_peak(Variant::ActiveClamp, lambda, n_both, 70e-6, 0.0);
        assert!((one - both).abs() < 1e-15);
        assert!((b_peak(Variant::SingleSwitch, lambda, n_one, 70e-6, 0.1) - one - 0.1).abs() < 1e-15);
    }

    /// The windings carry the stage's currents (primary, secondary = rectifier, reset), the losses add up, and the
    /// temperature settles.
    #[test]
    fn evaluate_uses_the_stage_currents() {
        let v = Variant::SingleSwitch;
        let s = spec(v);
        let l = fw::suggest_l(&s);
        let mut b = build(v);
        let g = suggest(&s, l, &b, DEFAULT_B_REM);
    apply(&mut b, &g);
        let a = as_built(&s, &b);
        let p = fw::operate(&a, l, 48.0, 1.0);
        let r = evaluate(&b, &a, &p, DEFAULT_B_REM);
        assert!(r.converged && r.windings.len() == 3);
        assert_eq!((r.windings[0].i_rms, r.windings[1].i_rms, r.windings[2].i_avg), (p.primary.rms, p.out.switch.rms, p.reset.avg));
        assert!((r.p_total - r.p_core - r.windings.iter().map(|w| w.loss).sum::<f64>()).abs() < 1e-12);
        assert!((r.t - b.ambient - r.p_total * r.rth).abs() < 1e-5);
        assert!((r.delta_b - p.vin * p.t_on / (b.primary.turns as f64 * b.core.ae)).abs() < 1e-12);
    }

    /// The checks: a reset winding with twice the primary's turns cannot reset at 45 % duty; too few turns saturate;
    /// a missing reset winding is reported.
    #[test]
    fn checks() {
        let v = Variant::SingleSwitch;
        let s = spec(v);
        let l = fw::suggest_l(&s);
        let mut b = build(v);
        let g = suggest(&s, l, &b, DEFAULT_B_REM);
    apply(&mut b, &g);
        let mut slow = b.clone();
        slow.secondaries[1].turns = 2 * b.primary.turns;
        assert!(check(&s, l, &slow, DEFAULT_B_REM, 0.45).iter().any(|p| matches!(p, Problem::NotReset { .. })));
        let mut few = b.clone();
        few.primary.turns = 2;
        few.secondaries[0].turns = 2;
        few.secondaries[1].turns = 2;
        let p = check(&s, l, &few, DEFAULT_B_REM, 0.45);
        assert!(p.iter().any(|p| matches!(p, Problem::Core(mag::Problem::Saturation { .. }))), "{p:?}");
        // Fewer secondary turns: a larger ratio, more duty than the requirements allow.
        let mut more = b.clone();
        more.secondaries[0].turns -= 1;
        assert!(check(&s, l, &more, DEFAULT_B_REM, 0.45).iter().any(|p| matches!(p, Problem::DutyAboveMax { .. })));
        let mut two = b.clone();
        two.secondaries.pop();
        assert_eq!(check(&s, l, &two, DEFAULT_B_REM, 0.45), vec![Problem::Windings]);
    }
}
