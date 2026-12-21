// SPDX-License-Identifier: GPL-3.0-or-later
//! Boost PFC inductor on a ferrite core (slice 4, tab 3): the same parts as the other inductors (`inductor`: turns, gap
//! with fringing, wire from the FR model, core-loss fit with the eddy term, Rth, temperature loop), with the loads the
//! PFC puts on them (`design/pfc_inductor.md`).
//!
//! * Current: a line-frequency sine (Ipk·|sin θ|) with the switching ripple on top (`pfc::line_points`). The peak flux
//!   is set by the largest peak, Ipk + ΔI/2, over the line range.
//! * Core loss: the flux swing changes along the line cycle (ΔB ∝ ΔI(θ), the largest where the ripple is), so the loss
//!   is the mean over the half cycle of the fit at b_ac(θ) = L·ΔI(θ)/(2·N·Ae); the worst end of the line range counts.
//!   The flux at line frequency is a minor loss and left out (GUESS).
//! * Copper: the line-frequency current sees R_dc, the switching ripple sees R_ac = FR·R_dc: loss = R_dc·I_lf² +
//!   R_ac·(I_rms² − I_lf²), which is `magnetics::winding_at` with I_avg = I_lf (the RMS of the line-frequency current).
//!   The skin effect at 50 / 60 Hz is not modelled.

use crate::flyback::Current;
use crate::inductor::{core_loss, Result, Suggestion};
use crate::magnetics::{self as mag, gap_for, inductance, primary_turns, suggest_wire_insulated, BpkLimit, Build, Problem};
use crate::pfc::{self, Spec};

/// Half-cycle points for the loss average.
const PROFILE: usize = 90;

/// Flux swing profile: (ΔI of each switching period, largest peak I_max) over the half cycle at `vac`.
fn profile(spec: &Spec, l: f64, vac: f64) -> (Vec<f64>, f64) {
    let pts = pfc::line_points(spec, l, vac, PROFILE);
    let di: Vec<f64> = pts.iter().map(|p| (p.il_max - p.il_min).max(0.0)).collect();
    let imax = pts.iter().map(|p| p.il_max).fold(0.0, f64::max);
    (di, imax)
}

/// Core loss (W) and its eddy part averaged over the line half cycle, with the AC flux b_ac = `scale`·ΔI (T per A).
fn mean_core_loss(build: &Build, f: f64, t_c: f64, di: &[f64], scale: f64) -> (f64, f64) {
    let n = di.len() as f64;
    let (mut tot, mut eddy) = (0.0, 0.0);
    for &d in di {
        let (p, e) = core_loss(build, f, scale * d, t_c);
        tot += p / n;
        eddy += e.unwrap_or(0.0) / n;
    }
    (tot, eddy)
}

/// The peak-flux limits for inductance `l`: 80 % of Bsat, and the B_pk whose line-cycle-mean core loss is the budget
/// (the lower of `of_power` × the output power and half the allowed loss), at ambient + allowed rise.
pub fn bpk_limit(spec: &Spec, l: f64, build: &Build, of_power: f64) -> BpkLimit {
    let saturation = mag::default_bpk_max(&build.material, build.ambient, build.rise_max);
    let (f, t) = (spec.fsw, build.ambient + build.rise_max);
    let thermal = mag::CORE_LOSS_SHARE * build.rise_max / mag::thermal_resistance(build.core.ve);
    let power = of_power * spec.pout;
    let (budget, by_power) = if power < thermal { (power, true) } else { (thermal, false) };
    let profiles: Vec<(Vec<f64>, f64)> = [spec.vac_min, spec.vac_max].iter().map(|&v| profile(spec, l, v)).collect();
    // b_ac(θ) = B_pk · (ΔI/I_max) · Amin / (2·Ae), the same for any turns.
    let loss_at = |bpk: f64| {
        profiles
            .iter()
            .filter(|(_, imax)| *imax > 0.0)
            .map(|(di, imax)| mean_core_loss(build, f, t, di, bpk * build.core.amin / (2.0 * build.core.ae * imax)).0)
            .fold(0.0, f64::max)
    };
    let loss = build.material.fit_for(f).filter(|_| budget > 0.0).map(|_| {
        let (mut lo, mut hi) = (0.0, 1.0);
        if loss_at(hi) <= budget {
            lo = hi;
        }
        for _ in 0..50 {
            let mid = 0.5 * (lo + hi);
            if loss_at(mid) > budget { hi = mid } else { lo = mid }
        }
        lo
    });
    BpkLimit { saturation, budget, by_power, loss }
}

/// The equivalent current for the copper loss: the line-frequency RMS as the "average", the total RMS.
fn copper_current(op: &pfc::Operation) -> Current {
    Current { min: 0.0, max: op.inductor.max, avg: op.iin_rms, rms: op.inductor.rms.max(op.iin_rms) }
}

/// The largest peak current of the line-range ends, and the end with the largest RMS current.
fn corners(spec: &Spec, l: f64) -> (f64, pfc::Operation) {
    let ops: Vec<pfc::Operation> = [spec.vac_min, spec.vac_max].iter().map(|&v| pfc::operate(spec, l, v)).collect();
    let i_pk = ops.iter().map(|o| o.inductor.max).fold(0.0, f64::max);
    let worst = ops.into_iter().max_by(|a, b| a.inductor.rms.total_cmp(&b.inductor.rms)).unwrap();
    (i_pk, worst)
}

/// Turns, gap and wire for `build`'s core, material, limits and wire kind, for inductance `l`.
pub fn suggest(spec: &Spec, l: f64, build: &Build) -> Suggestion {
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
    let d = suggest_wire_insulated(n, w.strands, w.insulation, w.coat, &copper_current(&worst), spec.fsw, build, free, build.ambient + build.rise_max, &[(n, 1.0)]);
    Suggestion { n, gap, d, i_pk }
}

/// Losses and temperature at line voltage `vac`, full load, with the as-built inductance.
pub fn evaluate(build: &Build, spec: &Spec, vac: f64) -> Result {
    let core = &build.core;
    let n = build.primary.turns.max(1) as f64;
    let l = inductance(core, build.material.mu_i, build.primary.turns, build.gap);
    let op = pfc::operate(spec, l, vac);
    let (di, _) = profile(spec, l, vac);
    let scale = l / (2.0 * n * core.ae);
    let b_pk = l * op.inductor.max / (n * core.amin);
    let delta_b = l * op.ripple_pp / (n * core.ae);
    let rth = mag::thermal_resistance(core.ve);
    let cur = copper_current(&op);
    let at = |t: f64| {
        let (pc, eddy) = mean_core_loss(build, spec.fsw, t, &di, scale);
        let w = mag::winding_at(&build.primary, &cur, spec.fsw, build, t, &[(build.primary.turns, 1.0)]);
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
    let (p_core, eddy, winding) = at(t);
    let height = mag::BULGE * winding.height;
    let p_eddy = build.material.rho(spec.fsw, t).map(|_| eddy);
    Result { l, b_pk, delta_b, t, bsat: build.material.bsat(t), converged, p_core, p_eddy, p_total: p_core + winding.loss, winding, rth, height }
}

/// Problems of the build for inductance `l`, at the ends of the line range, full load (`vin` of a problem is the line voltage).
pub fn check(spec: &Spec, l: f64, build: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    if build.material.fits.is_empty() {
        v.push(Problem::NoLossFit);
    } else if !build.material.fit_covers(spec.fsw) {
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
    for vac in [spec.vac_min, spec.vac_max] {
        let r = evaluate(build, spec, vac);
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
            v.push(Problem::Saturation { vin: vac, b_pk: r.b_pk, bsat: r.bsat });
        } else if r.b_pk > build.bpk_max * crate::magnetics::B_LIMIT_OVER {
            v.push(Problem::AboveBLimit { vin: vac, b_pk: r.b_pk, limit: build.bpk_max });
        }
        if !r.converged {
            v.push(Problem::NoThermalEquilibrium { vin: vac });
        } else if r.t - build.ambient > build.rise_max {
            v.push(Problem::TooHot { vin: vac, rise: r.t - build.ambient });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magnetics::{Core, LossFit, Material, RhoBand, Wire};

    /// Made-up large core (about an ETD59 / PQ50 size) and a ferrite-like material (no vendor data in this crate).
    fn build() -> Build {
        let core = Core {
            family: "X".into(), size: "X59".into(), le: 139e-3, ae: 368e-6, amin: 368e-6, ve: 51.1e-6, lleg: 44e-3,
            bcf: 22e-3, hw: 10.0e-3, lav: 96e-3, materials: vec!["M".into()],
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

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    #[test]
    fn suggestion_meets_the_flux_limit_and_l() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let mut b = build();
        b.bpk_max = bpk_limit(&s, l, &b, 0.02).value();
        let g = suggest(&s, l, &b);
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap();
        let r = evaluate(&b, &s, 85.0);
        assert!((r.l / l - 1.0).abs() < 1e-9, "{} vs {l}", r.l);
        assert!(r.b_pk <= b.bpk_max * (1.0 + 1e-9), "{} > {}", r.b_pk, b.bpk_max);
        let bad: Vec<_> = check(&s, l, &b)
            .into_iter()
            .filter(|p| matches!(p, Problem::Saturation { .. } | Problem::AboveBLimit { .. } | Problem::LpNotReachable { .. } | Problem::NoLossFit))
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
        assert!(r.converged && r.p_total > 0.0);
    }

    /// The line-cycle mean of the core loss is below the loss at the largest ripple held for the whole cycle.
    #[test]
    fn mean_core_loss_is_below_the_worst_point() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let mut b = build();
        let g = suggest(&s, l, &b);
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap_or(0.0);
        let (di, _) = profile(&s, l, 85.0);
        let n = b.primary.turns as f64;
        let scale = l / (2.0 * n * b.core.ae);
        let mean = mean_core_loss(&b, s.fsw, 80.0, &di, scale).0;
        let worst = core_loss(&b, s.fsw, scale * di.iter().cloned().fold(0.0, f64::max), 80.0).0;
        assert!(mean > 0.0 && mean < worst, "{mean} vs {worst}");
    }

    #[test]
    fn copper_loss_is_between_the_dc_floor_and_all_ac() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let mut b = build();
        let g = suggest(&s, l, &b);
        b.primary = Wire::new(g.n, g.d, 1);
        b.gap = g.gap.unwrap_or(0.0);
        let r = evaluate(&b, &s, 85.0);
        let w = &r.winding;
        assert!(w.loss >= w.rdc * w.i_avg * w.i_avg && w.loss <= w.rac * w.i_rms * w.i_rms * (1.0 + 1e-12));
    }
}
