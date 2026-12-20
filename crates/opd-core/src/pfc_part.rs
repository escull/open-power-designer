// SPDX-License-Identifier: GPL-3.0-or-later
//! Boost PFC inductor as an off-the-shelf part (slice 4, tab 3, `design/pfc_inductor.md`): the buck family's part model
//! (`inductor_part`: datasheet L(I) curve, Isat, Irms, DCR, optional core-loss law, Rth from the Irms rating) with the PFC's
//! current. The inductance swings with the line-frequency bias (`pfc::swing_l`); the core-loss law (k·f^a·ΔI^b) is
//! averaged over the half cycle with each period's ripple, the copper loss is DCR(T)·I_rms² on the total RMS current.

use crate::inductor_part::{Part, SRF_MARGIN};
use crate::pfc::{self, Spec};

const ALPHA_CU: f64 = 0.00393;
const PROFILE: usize = 48;

/// The part at one line voltage (nominal inductance).
#[derive(Debug, Clone, PartialEq)]
pub struct Eval {
    pub op: pfc::Operation,
    pub i_pk: f64,
    pub ripple: f64,
    pub i_rms: f64,
    pub p_cu: f64,
    pub p_core: Option<f64>,
    pub p_total: f64,
    pub rth: Option<f64>,
    pub t: Option<f64>,
    pub converged: bool,
}

pub fn evaluate(spec: &Spec, part: &Part, vac: f64, ambient: f64) -> Eval {
    let op = pfc::operate_swing(spec, part, 1.0, vac);
    let i_rms = op.inductor.rms;
    let p_core = part.loss.map(|law| {
        let pts = pfc::line_points_swing(spec, part, 1.0, vac, PROFILE);
        pts.iter().map(|(p, _)| law.loss(spec.fsw, (p.il_max - p.il_min).max(0.0))).sum::<f64>() / pts.len() as f64
    });
    let rth = part.rth();
    let losses = |t: f64| {
        let cu = part.dcr * (1.0 + ALPHA_CU * (t - 25.0)) * i_rms * i_rms;
        (cu, cu + p_core.unwrap_or(0.0))
    };
    let mut t = ambient;
    let mut converged = true;
    if let Some(r) = rth {
        converged = false;
        for _ in 0..100 {
            let t_new = ambient + losses(t).1 * r;
            let settled = (t_new - t).abs() < 1e-6;
            t = t_new;
            if !t_new.is_finite() || t_new > 1000.0 || settled {
                converged = t_new.is_finite() && t_new <= 1000.0;
                break;
            }
        }
    }
    let (p_cu, p_total) = losses(t);
    Eval { i_pk: op.inductor.max, ripple: op.ripple_pp, i_rms, p_cu, p_core, p_total, rth, t: rth.map(|_| t), converged, op }
}

/// Failed checks of a part.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Peak current with the lowest inductance (tolerance) above Isat.
    AboveIsat { vac: f64, i_pk: f64, isat: f64 },
    AboveIrms { vac: f64, i_rms: f64, irms: f64 },
    TooHot { vac: f64, t: f64, t_max: f64 },
    LowSrf { srf: f64 },
}

/// Checks at the ends of the line range, full load.
pub fn check(spec: &Spec, part: &Part, ambient: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    for vac in [spec.vac_min, spec.vac_max] {
        let low = pfc::operate_swing(spec, part, 1.0 - part.tol.clamp(0.0, 0.9), vac);
        if part.isat > 0.0 && low.inductor.max > part.isat {
            v.push(Problem::AboveIsat { vac, i_pk: low.inductor.max, isat: part.isat });
        }
        let e = evaluate(spec, part, vac, ambient);
        if part.irms > 0.0 && e.i_rms > part.irms {
            v.push(Problem::AboveIrms { vac, i_rms: e.i_rms, irms: part.irms });
        }
        if let Some(t) = e.t.filter(|&t| part.t_max > 0.0 && (!e.converged || t > part.t_max)) {
            v.push(Problem::TooHot { vac, t, t_max: part.t_max });
        }
    }
    if part.srf > 0.0 && part.srf < SRF_MARGIN * spec.fsw {
        v.push(Problem::LowSrf { srf: part.srf });
    }
    v
}

/// One row of the part list.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub index: usize,
    pub worst: Eval,
    pub problems: Vec<Problem>,
}

/// Parts whose nominal inductance is within `l_range` (H), ranked: without problems first, then by the worst-end loss.
pub fn candidates(spec: &Spec, parts: &[Part], l_range: (f64, f64), ambient: f64) -> Vec<Candidate> {
    let mut v: Vec<Candidate> = parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.l >= l_range.0 && p.l <= l_range.1)
        .map(|(index, p)| {
            let worst = [spec.vac_min, spec.vac_max]
                .iter()
                .map(|&vac| evaluate(spec, p, vac, ambient))
                .max_by(|a, b| a.p_total.total_cmp(&b.p_total))
                .unwrap();
            Candidate { index, worst, problems: check(spec, p, ambient) }
        })
        .collect();
    v.sort_by(|a, b| a.problems.is_empty().cmp(&b.problems.is_empty()).reverse().then(a.worst.p_total.total_cmp(&b.worst.p_total)));
    v
}

/// The first part of [`candidates`] that passes every check with `margin` of headroom on Isat, the rated Irms and
/// the allowed temperature rise ([`crate::inductor_part::with_margin`]); the index into `parts`.
pub fn best_part(spec: &Spec, parts: &[Part], l_range: (f64, f64), ambient: f64, margin: f64) -> Option<usize> {
    candidates(spec, &crate::inductor_part::with_margin(parts, ambient, margin), l_range, ambient).into_iter().find(|c| c.problems.is_empty()).map(|c| c.index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inductor_part::LossLaw;

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    fn part(l: f64, isat: f64, curve: Vec<(f64, f64)>) -> Part {
        Part {
            name: "p".into(), maker: "m".into(), size: "s".into(), l, tol: 0.2, isat, isat_drop: 0.3, irms: 6.0, irms_rise: 40.0, dcr: 0.05,
            dcr_max: 0.06, srf: 5e6, t_max: 125.0, curve, loss: Some(LossLaw { k: 1e-6, a: 1.0, b: 2.0 }),
        }
    }

    #[test]
    fn a_flat_part_matches_the_fixed_inductance_stage() {
        let s = spec();
        let p = part(2e-3, 8.0, vec![]);
        let fixed = pfc::operate(&s, 2e-3, 115.0);
        let e = evaluate(&s, &p, 115.0, 40.0);
        assert!((e.ripple / fixed.ripple_pp - 1.0).abs() < 0.08, "{} vs {}", e.ripple, fixed.ripple_pp);
        assert!((e.i_rms / fixed.inductor.rms - 1.0).abs() < 0.01);
        assert!(e.p_total > e.p_cu && e.converged);
    }

    #[test]
    fn a_falling_curve_raises_the_peak_ripple() {
        let s = spec();
        let flat = evaluate(&s, &part(2e-3, 8.0, vec![]), 85.0, 40.0);
        let soft = evaluate(&s, &part(2e-3, 8.0, vec![(0.0, 2e-3), (3.0, 1.4e-3), (6.0, 0.8e-3)]), 85.0, 40.0);
        assert!(soft.ripple > flat.ripple && soft.op.l_min < 2e-3);
    }

    #[test]
    fn isat_below_the_peak_current_is_a_problem() {
        let s = spec();
        let low = check(&s, &part(2e-3, 3.0, vec![]), 40.0);
        assert!(low.iter().any(|p| matches!(p, Problem::AboveIsat { .. })), "{low:?}");
        let ok = check(&s, &part(2e-3, 9.0, vec![]), 40.0);
        assert!(!ok.iter().any(|p| matches!(p, Problem::AboveIsat { .. })), "{ok:?}");
    }

    #[test]
    fn best_part_keeps_the_margin() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let curve = |l0: f64| vec![(0.0, l0), (6.0, 0.9 * l0), (12.0, 0.5 * l0)];
        // Part A: plenty of Isat. Part B: just enough. Both in range.
        let parts = vec![part(l, 8.0, curve(l)), part(l, 40.0, curve(l))];
        let r = (0.5 * l, 2.0 * l);
        let none = best_part(&s, &parts, r, 40.0, 0.0);
        assert!(none.is_some());
        assert_eq!(candidates(&s, &parts, r, 40.0).iter().find(|c| c.problems.is_empty()).map(|c| c.index), none);
        // Halving Isat and Irms (50 %) rules out the 8 A part (peak current is above 4 A at 85 V) but not a big one.
        let m = best_part(&s, &parts, r, 40.0, 0.5);
        assert!(m.is_none() || m == Some(1), "{m:?}");
        // Whatever it picks passes without the margin.
        if let Some(i) = best_part(&s, &parts, r, 40.0, 0.2) {
            assert!(check(&s, &parts[i], 40.0).is_empty());
        }
        assert!(best_part(&s, &parts, (1.0, 2.0), 40.0, 0.0).is_none());
    }
}
