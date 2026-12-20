// SPDX-License-Identifier: GPL-3.0-or-later
//! Boost PFC inductor on a powder toroid (slice 4, tab 3, `design/pfc_inductor.md`): the buck family's powder model
//! (`powder`: roll-off with the DC field, winding on the toroid, natural-convection rise) with the PFC's current.
//!
//! The inductance swings along the line cycle: at line angle θ the bias is the line-frequency current i(θ) and the
//! switching period sees the chord of the flux linkage over its own swing (`pfc::swing_l`). So the ripple changes
//! with the bias as well as with the voltage, and the tab 1 ripple target is judged on the largest ripple of the cycle
//! (a share of the peak line current), at both ends of the line range, instead of on a single inductance.
//! Core loss: the mean over the half cycle of Pv(ΔB(θ)/2)·Ve with ΔB from the flux-linkage difference of each period.
//! Copper: R_dc on the line-frequency current, FR·R_dc on the ripple (as `pfc_inductor`).

use std::f64::consts::PI;

use crate::flyback::Current;
use crate::inductor_part::Swing;
use crate::magnetics::rho_copper;
use crate::pfc::{self, Spec};
use crate::powder::{self, h_per_amp, rise, winding, Build, Material, Toroid, Winding};

/// Half-cycle points of the core-loss average.
const PROFILE: usize = 48;

/// The inductor at one line voltage.
#[derive(Debug, Clone, PartialEq)]
pub struct Eval {
    pub op: pfc::Operation,
    /// Inductance without bias, and the smallest of the cycle (at the peak current) (H).
    pub l0: f64,
    pub l_min: f64,
    /// Field at the peak current (A/m), µ/µi there, peak flux and the largest swing (T).
    pub h_pk: f64,
    pub mu_pk: f64,
    pub b_pk: f64,
    pub delta_b: f64,
    pub winding: Winding,
    pub p_core: f64,
    pub rdc: f64,
    pub fr: f64,
    pub p_cu: f64,
    pub p_total: f64,
    pub t: f64,
    pub converged: bool,
}

/// Ripple as a share of the peak line current, the larger of the two ends of the line range, with the inductance
/// scaled by `scale`.
pub fn ripple_share(spec: &Spec, b: &Build, scale: f64) -> f64 {
    [spec.vac_min, spec.vac_max]
        .iter()
        .map(|&v| {
            let o = pfc::operate_swing(spec, b, scale, v);
            o.ripple_pp / o.ipk
        })
        .fold(0.0, f64::max)
}

pub fn evaluate(spec: &Spec, b: &Build, vac: f64) -> Eval {
    let op = pfc::operate_swing(spec, b, 1.0, vac);
    let n = b.wire.turns.max(1) as f64;
    let pts = pfc::line_points_swing(spec, b, 1.0, vac, PROFILE);
    let k = pts.len() as f64;
    let mut delta_b = 0.0f64;
    let mut p_core = 0.0;
    for (p, _) in &pts {
        let lo = if p.ccm { p.il_min } else { 0.0 };
        let db = if p.il_avg > 0.0 { (b.flux(p.il_max) - b.flux(lo)) / (n * b.core.ae) } else { 0.0 };
        delta_b = delta_b.max(db);
        p_core += b.material.loss.pv(db / 2.0, spec.fsw) * b.core.ve / k;
    }
    let h_pk = h_per_amp(b) * op.inductor.max;
    let b_pk = b.flux(op.inductor.max) / (n * b.core.ae);
    let wd = winding(&b.core, &b.wire);
    let area_cu = b.wire.strands as f64 * PI * b.wire.d * b.wire.d / 4.0;
    let i_ac2 = (op.inductor.rms * op.inductor.rms - op.iin_rms * op.iin_rms).max(0.0);
    let copper = |t: f64| {
        let rdc = rho_copper(t) * wd.length / area_cu;
        let breadth = PI * (b.core.id - b.wire.outer()).max(b.wire.outer());
        let fr = powder::toroid_fr(&b.wire, n, wd.layers.unwrap_or(1), breadth, spec.fsw, t);
        (rdc, fr, rdc * op.iin_rms * op.iin_rms + fr * rdc * i_ac2)
    };
    let mut t = b.ambient;
    let mut converged = false;
    for _ in 0..200 {
        let t_new = b.ambient + rise(p_core + copper(t).2, wd.area);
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
    let (rdc, fr, p_cu) = copper(t);
    Eval {
        l0: b.l_at(0.0),
        l_min: op.l_min,
        h_pk,
        mu_pk: b.material.rolloff.fraction(h_pk),
        b_pk,
        delta_b,
        winding: wd,
        p_core,
        rdc,
        fr,
        p_cu,
        p_total: p_core + p_cu,
        t,
        converged,
        op,
    }
}

/// Failed checks of a build.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NoFit,
    Overfull { fill: f64, max: f64 },
    /// The largest ripple of the line cycle (share of the peak line current) above the target.
    RippleHigh { vac: f64, ripple: f64, target: f64 },
    /// µ/µi at the peak current with the AL at its tolerance minimum below the limit.
    LowPermeability { vac: f64, mu: f64, min: f64 },
    Saturation { vac: f64, b_pk: f64, bsat: f64 },
    NoThermalEquilibrium { vac: f64 },
    TooHot { vac: f64, rise: f64, max: f64 },
    AboveTmax { vac: f64, t: f64, t_max: f64 },
}

/// Checks at the ends of the line range, full load, against the ripple target `ripple` (share of the peak line current).
pub fn check(spec: &Spec, b: &Build, ripple: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    let wd = winding(&b.core, &b.wire);
    if wd.layers.is_none() {
        v.push(Problem::NoFit);
    } else if wd.fill > b.max_fill * (1.0 + 1e-9) {
        v.push(Problem::Overfull { fill: wd.fill, max: b.max_fill });
    }
    for vac in [spec.vac_min, spec.vac_max] {
        let e = evaluate(spec, b, vac);
        let share = e.op.ripple_pp / e.op.ipk;
        if share > ripple * (1.0 + 1e-3) {
            v.push(Problem::RippleHigh { vac, ripple: share, target: ripple });
        }
        let low = pfc::operate_swing(spec, b, 1.0 - b.material.tol.clamp(0.0, 0.9), vac);
        let mu = b.material.rolloff.fraction(h_per_amp(b) * low.inductor.max);
        if mu < b.min_mu {
            v.push(Problem::LowPermeability { vac, mu, min: b.min_mu });
        }
        if b.material.bsat > 0.0 && e.b_pk > b.material.bsat {
            v.push(Problem::Saturation { vac, b_pk: e.b_pk, bsat: b.material.bsat });
        }
        if !e.converged {
            v.push(Problem::NoThermalEquilibrium { vac });
        } else {
            if e.t - b.ambient > b.rise_max {
                v.push(Problem::TooHot { vac, rise: e.t - b.ambient, max: b.rise_max });
            }
            if b.material.t_max > 0.0 && e.t > b.material.t_max {
                v.push(Problem::AboveTmax { vac, t: e.t, t_max: b.material.t_max });
            }
        }
    }
    v
}

/// Largest turn count tried.
const N_MAX: u32 = 2000;

/// The fewest turns whose ripple share (nominal AL, both line ends) reaches `ripple`, starting from the turns that
/// give `l_target` without bias; `None` if the roll-off never lets it.
pub fn suggest_turns(spec: &Spec, b: &Build, l_target: f64, ripple: f64) -> Option<u32> {
    let al = b.core.al(&b.material);
    if !(al > 0.0 && l_target > 0.0 && ripple > 0.0) {
        return None;
    }
    let share = |n: u32| {
        let mut x = b.clone();
        x.wire.turns = n;
        ripple_share(spec, &x, 1.0)
    };
    // Ripple falls about as 1/N²: scale the guess by the miss, a few times.
    let mut n = ((l_target / al).sqrt().ceil() as u32).clamp(1, N_MAX);
    let mut best: Option<u32> = None;
    for _ in 0..6 {
        let s = share(n);
        if s <= ripple {
            best = Some(n);
            break;
        }
        // (max then min: `clamp(n + 1, N_MAX)` panics once n is N_MAX)
        let next = ((n as f64 * (s / ripple).sqrt()).ceil() as u32).max(n + 1).min(N_MAX);
        if next == n {
            return None;
        }
        n = next;
    }
    let mut hi = best?;
    // Step down while the target still holds (the guess may overshoot).
    while hi > 1 && share(hi - 1) <= ripple {
        hi -= 1;
    }
    Some(hi)
}

/// `template` on `core` in `material` with the suggested turns and wire (fill, capped by [`powder::MIN_CURRENT_DENSITY`]
/// for the larger full-load RMS current).
pub fn suggest(spec: &Spec, template: &Build, core: &Toroid, material: &Material, l_target: f64, ripple: f64) -> Option<Build> {
    let mut b = Build { core: core.clone(), material: material.clone(), ..template.clone() };
    b.wire.turns = suggest_turns(spec, &b, l_target, ripple)?;
    let d_fill = powder::suggest_wire(core, &b.wire, b.max_fill)?;
    let i_rms = [spec.vac_min, spec.vac_max].iter().map(|&v| pfc::operate_swing(spec, &b, 1.0, v).inductor.rms).fold(0.0, f64::max);
    let d_j = (4.0 * i_rms / (PI * powder::MIN_CURRENT_DENSITY * b.wire.strands.max(1) as f64)).sqrt();
    b.wire.d = d_fill.min(((d_j * 1e5).ceil() / 1e5).max(0.05e-3));
    Some(b)
}

/// One row of the core list.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub build: Build,
    pub worst: Eval,
    pub problems: Vec<Problem>,
}

/// Every core × material the library allows, with the suggested turns and wire: without problems first, then the
/// smallest core, then the lower worst-end loss.
pub fn candidates(spec: &Spec, template: &Build, cores: &[Toroid], materials: &[Material], l_target: f64, ripple: f64) -> Vec<Candidate> {
    let mut v: Vec<Candidate> = Vec::new();
    for c in cores {
        for m in materials.iter().filter(|m| c.takes(m)) {
            let Some(b) = suggest(spec, template, c, m, l_target, ripple) else { continue };
            let worst = [spec.vac_min, spec.vac_max]
                .iter()
                .map(|&vac| evaluate(spec, &b, vac))
                .max_by(|x, y| x.p_total.total_cmp(&y.p_total))
                .unwrap();
            let problems = check(spec, &b, ripple);
            v.push(Candidate { build: b, worst, problems });
        }
    }
    v.sort_by(|a, b| {
        a.problems.is_empty().cmp(&b.problems.is_empty()).reverse().then(a.build.core.ve.total_cmp(&b.build.core.ve)).then(a.worst.p_total.total_cmp(&b.worst.p_total))
    });
    v
}

/// The smallest toroid whose suggested turns and wire pass [`check`], as [`powder::smallest`] (same margin and strands
/// rules); the loss that picks between materials is the larger of the two line ends at full load.
pub fn smallest(spec: &Spec, template: &Build, cores: &[Toroid], materials: &[Material], l_target: f64, ripple: f64, margin: f64, max_strands: u32) -> Option<powder::Fit> {
    powder::search(
        template,
        cores,
        materials,
        margin,
        max_strands,
        |t, c, m| suggest(spec, t, c, m, l_target, ripple),
        |b| check(spec, b, ripple).is_empty(),
        |b| [spec.vac_min, spec.vac_max].iter().map(|&v| evaluate(spec, b, v).p_total).fold(0.0, f64::max),
    )
}

/// The line-frequency current used for the copper loss, for display.
pub fn lf_current(e: &Eval) -> Current {
    Current { min: 0.0, max: e.op.inductor.max, avg: e.op.iin_rms, rms: e.op.inductor.rms }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magnetics::Wire;

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    fn template(core: &Toroid, m: &Material) -> Build {
        Build { core: core.clone(), material: m.clone(), wire: Wire::new(1, 0.5e-3, 1), ambient: 40.0, rise_max: 60.0, min_mu: 0.3, max_fill: powder::DEFAULT_MAX_FILL }
    }

    /// A made-up large toroid (about 60 mm), as the library would hold one.
    fn big() -> Toroid {
        Toroid::from_dimensions("big", "example", 63e-3, 38e-3, 25e-3)
    }

    #[test]
    fn suggested_turns_meet_the_ripple_target() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let m = powder::example_materials().remove(1);
        let b = suggest(&s, &template(&big(), &m), &big(), &m, l, s.ripple).expect("a core that reaches it");
        let share = ripple_share(&s, &b, 1.0);
        assert!(share <= s.ripple * (1.0 + 1e-9), "{share}");
        // One turn fewer misses (the fewest turns).
        let mut x = b.clone();
        x.wire.turns -= 1;
        assert!(ripple_share(&s, &x, 1.0) > s.ripple, "turns {}", b.wire.turns);
    }

    #[test]
    fn rolloff_makes_the_inductance_fall_at_the_peak() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let m = powder::example_materials().remove(1);
        let b = suggest(&s, &template(&big(), &m), &big(), &m, l, s.ripple).unwrap();
        let e = evaluate(&s, &b, 85.0);
        assert!(e.l_min < e.l0 && e.mu_pk < 1.0, "{} vs {}", e.l_min, e.l0);
        assert!(e.p_core > 0.0 && e.p_cu > 0.0 && e.converged);
        assert!(!check(&s, &b, s.ripple).iter().any(|p| matches!(p, Problem::RippleHigh { .. })));
    }

    #[test]
    fn a_flat_inductor_matches_the_fixed_inductance_stage() {
        // Material without roll-off: the swing model must give the fixed-L stage of the same inductance.
        let s = spec();
        let mut m = powder::example_materials().remove(1);
        m.rolloff = powder::Rolloff { a: 1.0, b: 0.0, c: 1.0 };
        let b = Build { wire: Wire::new(60, 0.8e-3, 1), ..template(&big(), &m) };
        let l = b.l_at(0.0);
        let fixed = pfc::operate(&s, l, 115.0);
        let swing = pfc::operate_swing(&s, &b, 1.0, 115.0);
        assert!((swing.ripple_pp / fixed.ripple_pp - 1.0).abs() < 0.08, "{} vs {}", swing.ripple_pp, fixed.ripple_pp);
        assert!((swing.inductor.rms / fixed.inductor.rms - 1.0).abs() < 0.01);
        assert!((swing.l_min / l - 1.0).abs() < 1e-6);
    }

    #[test]
    fn smallest_toroid_passes_and_margin_moves_it_up() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let cores = vec![
            Toroid::from_dimensions("small", "example", 27e-3, 15e-3, 11e-3),
            Toroid::from_dimensions("mid", "example", 40e-3, 24e-3, 15e-3),
            Toroid::from_dimensions("big", "example", 63e-3, 38e-3, 25e-3),
        ];
        let mats = powder::example_materials();
        let t = template(&cores[0], &mats[1]);
        let f = smallest(&s, &t, &cores, &mats, l, s.ripple, 0.0, 1).expect("a toroid passes");
        // The small one has no clean build in any material; the pick passes at the normal limits.
        assert_eq!(f.build.core.name, "mid");
        assert_eq!(f.tried, 2);
        assert!(candidates(&s, &t, &cores[..1], &mats, l, s.ripple).iter().all(|c| !c.problems.is_empty()));
        assert!(check(&s, &f.build, s.ripple).is_empty());
        // Headroom asks for a larger toroid, which also passes at the normal limits.
        let m = smallest(&s, &t, &cores, &mats, l, s.ripple, 0.3, 1).unwrap();
        assert!(m.build.core.ve > f.build.core.ve && check(&s, &m.build, s.ripple).is_empty());
        // Nothing is found when the library only has the toroid that is too small (or none).
        assert!(smallest(&s, &t, &cores[..1], &mats, l, s.ripple, 0.0, 1).is_none());
        assert!(smallest(&s, &t, &[], &mats, l, s.ripple, 0.0, 1).is_none());
    }
}
