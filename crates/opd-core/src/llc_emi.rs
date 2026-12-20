// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the DC input filter of the LLC family (slice 9, tab 8): the shared filter, LISNs, standards, suggestion and checks (`ni_emi`) with the LLC's own noise sources, harmonics of each point's
//! own operating frequency. Design note `design/llc_emi.md` (assumptions M1-M6).
//!
//! - DM source: the harmonics of the current the stage draws from its input (tab 5's input trace, from the exact tank).
//! - CM source: one leg's mid-point into its parasitic capacitance to chassis: a 50 % square wave between the rails.
//! - Edges: harmonics cut by min(1, 1/(π·f·t_edge)), t_edge the node's swing time while the turn-on is at zero voltage, else tab 4's hard switching time.

use std::f64::consts::PI;

use crate::capacitors::{harmonics, CapPart, Cx};
use crate::emi::Sources;
use crate::llc::{Point, Spec};
use crate::llc_capacitors::traces;
use crate::llc_control::{Build as Control, Plant};
use crate::ni_emi as ne;
use crate::waveform::Trace;

/// The noise node's voltage over one period: a leg's mid-point.
pub fn switch_node(p: &Point) -> Trace {
    let t = 1.0 / p.fs;
    vec![[0.0, p.vin], [0.5 * t, p.vin], [0.5 * t, 0.0], [t, 0.0]]
}

/// The edge time at `p` (s): the node's own swing where it reaches the other rail within the dead time, else the gate's `t_hard`.
pub fn edge_time(p: &Point, t_hard: f64) -> f64 {
    if p.zvs.ok { p.zvs.t_tr } else { t_hard }
}

/// Harmonics of the stage at `p` up to `f_max`: DM input current and node voltage (RMS), cut by the edge envelope.
pub fn sources(spec: &Spec, p: &Point, t_hard: f64, f_max: f64) -> Sources {
    let period = 1.0 / p.fs;
    let n = (f_max / p.fs).floor().max(1.0) as usize;
    let t_edge = edge_time(p, t_hard);
    let edge = |f: f64| if t_edge > 0.0 { (1.0 / (PI * f * t_edge)).min(1.0) } else { 1.0 };
    let f: Vec<f64> = (1..=n).map(|k| k as f64 * p.fs).collect();
    let rms = |c: Vec<Cx>| -> Vec<f64> { c.iter().zip(&f).map(|(c, &f)| 2f64.sqrt() * c.abs() * edge(f)).collect() };
    let (input, _, _) = traces(spec, p);
    Sources { i_dm: rms(harmonics(&input, period, n)), v_cm: rms(harmonics(&switch_node(p), period, n)), f }
}

/// The filter against the stage at one operating point: the loop gain T = Z_out·Y_in of the filter's output impedance and the stage's closed-loop input admittance. Both are stable on their own, so the two together
/// are stable when 1 + T does not encircle the origin (Nyquist).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterLoop {
    /// The smallest |1 + T| over the sweep and where (Hz): how near T comes to −1.
    pub margin: f64,
    pub f: f64,
    /// 1 + T does not wind round the origin.
    pub stable: bool,
}

/// The smallest |1 + T| the filter should keep: 0.5 is 6 dB of gain margin and at least 29° of phase margin.
pub const FILTER_MARGIN: f64 = 0.5;

/// Points of the sweep.
const LOOP_POINTS: usize = 800;

/// [`FilterLoop`] for the impedance `z` and admittance `y`, from `lo` to `hi` (Hz).
pub fn filter_loop(z: &dyn Fn(f64) -> Cx, y: &dyn Fn(f64) -> Cx, lo: f64, hi: f64) -> FilterLoop {
    let (mut margin, mut at) = (f64::INFINITY, lo);
    let (mut winding, mut prev) = (0.0, None::<f64>);
    for i in 0..LOOP_POINTS {
        let f = lo * (hi / lo).powf(i as f64 / (LOOP_POINTS - 1) as f64);
        let d = Cx::ONE.add(z(f).mul(y(f)));
        if d.abs() < margin {
            (margin, at) = (d.abs(), f);
        }
        let a = d.arg();
        if let Some(p) = prev {
            let mut step = a - p;
            if step > PI {
                step -= 2.0 * PI;
            } else if step < -PI {
                step += 2.0 * PI;
            }
            winding += step;
        }
        prev = Some(a);
    }
    FilterLoop { margin, f: at, stable: winding.abs() < PI }
}

/// [`filter_loop`] for the filter `b` on `bank` and the stage's plant with its loop closed through `ctl`.
pub fn stage_filter_loop(plant: &Plant, ctl: &Control, bank: &[CapPart], b: &ne::Build) -> FilterLoop {
    let fitted = b.fitted();
    let z = |f: f64| ne::z_out_cx(bank, &fitted, f);
    let y = |f: f64| plant.y_in(ctl, f);
    filter_loop(&z, &y, 30.0, 0.25 * plant.ss.fs)
}

/// Whether the filter keeps its margin against every plant.
pub fn filter_loops_pass(plants: &[Plant], ctl: &Control, bank: &[CapPart], b: &ne::Build) -> bool {
    plants.iter().filter(|p| !p.point.no_solution).all(|p| {
        let l = stage_filter_loop(p, ctl, bank, b);
        l.stable && l.margin >= FILTER_MARGIN
    })
}

/// The damping branch (R_d, C_d) that makes the filter keep its margin against every plant: the smallest n = C_d/C of 1 to 64 at Erickson's optimum R_d, as the shared suggestion. `None`: none does: a larger input bank
/// or a smaller inductor is the answer.
pub fn damping_for_loop(plants: &[Plant], ctl: &Control, bank: &[CapPart], b: &ne::Build) -> Option<(f64, f64)> {
    let c: f64 = bank.iter().map(|p| p.c * p.count as f64).sum();
    if !(c > 0.0) || !(b.l_dm > 0.0) {
        return None;
    }
    let r0 = ((b.l_dm + 2.0 * b.standard.lisn_l()) / c).sqrt();
    [1.0f64, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0].into_iter().find_map(|n| {
        let (rd, cd) = (r0 * ((2.0 + n) * (4.0 + 3.0 * n) / (2.0 * n * n * (4.0 + n))).sqrt(), n * c);
        filter_loops_pass(plants, ctl, bank, &ne::Build { rd, cd, ..b.clone() }).then_some((rd, cd))
    })
}

#[cfg(test)]
mod tests {
    use super::{damping_for_loop, edge_time, filter_loop, filter_loops_pass, sources, CapPart, Cx, Sources, Spec, PI};
    use crate::emi::Class;
    use crate::llc::{operate, Secondary, Variant};
    use crate::llc_capacitors as lc;
    use crate::llc_control as lctl;
    use crate::ni_emi::{check, suggest, Problem, Standard};
    use crate::ni_emi::Build;

    fn spec(v: Variant) -> Spec {
        Spec { dead_time: 250e-9, ..Spec::starter(v, Secondary::CenterTap) }
    }

    /// The node averages Vin/2 and its first harmonic is that of a square wave, √2·Vin/π RMS; the harmonics fall on the operating frequency's multiples.
    #[test]
    fn node_by_hand() {
        let s = spec(Variant::Half);
        let p = operate(&s, s.vin_min, 1.0);
        let src = sources(&s, &p, 0.0, 10.0 * p.fs);
        let want = 2f64.sqrt() * p.vin / PI;
        let e = (1.0 / (PI * p.fs * p.zvs.t_tr)).min(1.0);
        assert!((src.v_cm[0] / (want * e) - 1.0).abs() < 1e-6, "{} vs {}", src.v_cm[0], want * e);
        assert!(src.v_cm[1] < 1e-6 * src.v_cm[0], "a 50 % square wave has no even harmonics: {}", src.v_cm[1]);
        assert!((src.f[0] / p.fs - 1.0).abs() < 1e-12 && (src.f[2] / (3.0 * p.fs) - 1.0).abs() < 1e-12);
    }

    /// Parseval: with ideal edges the DM harmonics hold the input current's AC power (the stage's `i_cin_rms`). The full bridge rectifies the tank's current, so its odd harmonics vanish; the half bridge keeps the fundamental.
    #[test]
    fn dm_holds_the_input_ripple() {
        for v in [Variant::Half, Variant::Full] {
            let s = spec(v);
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.3)] {
                let mut p = operate(&s, vin, load);
                p.zvs.ok = false;
                let src = sources(&s, &p, 0.0, 2000.0 * p.fs);
                let r = src.i_dm.iter().map(|x| x * x).sum::<f64>().sqrt() / p.i_cin_rms;
                assert!((r - 1.0).abs() < 5e-3, "{v:?} {vin} {load}: {r}");
                if v == Variant::Full {
                    assert!(src.i_dm[0] < 1e-6 * src.i_dm[1], "{vin} {load}: {} vs {}", src.i_dm[0], src.i_dm[1]);
                } else {
                    assert!(src.i_dm[0] > src.i_dm[1], "{vin} {load}: {} vs {}", src.i_dm[0], src.i_dm[1]);
                }
            }
        }
    }

    /// Soft edges: the node's own swing is far slower than a hard edge, and the top harmonics fall with it.
    #[test]
    fn zero_voltage_edges_are_softer() {
        let s = spec(Variant::Half);
        let mut p = operate(&s, s.vin_max, 1.0);
        assert!(p.zvs.ok);
        let t_hard = 10e-9;
        assert!(edge_time(&p, t_hard) > t_hard);
        let soft = sources(&s, &p, t_hard, 30e6);
        p.zvs.ok = false;
        let hard = sources(&s, &p, t_hard, 30e6);
        let top = soft.v_cm.len() - 1;
        assert!(soft.v_cm[top] < hard.v_cm[top], "{} vs {}", soft.v_cm[top], hard.v_cm[top]);
    }

    /// A filter whose peak impedance is above a negative resistance is unstable; far below it, stable with the margin; a positive resistance is stable however high the peak.
    #[test]
    fn filter_loop_by_hand() {
        let (l, c) = (1e-3, 1e-6);
        let z = |f: f64| {
            let w = 2.0 * PI * f;
            let (zl, yc) = (Cx::new(0.1, w * l), Cx::new(0.0, w * c));
            Cx::ONE.div(Cx::ONE.div(zl).add(yc))
        };
        let peak = (l / c) / 0.1;
        let at = |r: f64| filter_loop(&z, &|_| Cx::new(1.0 / r, 0.0), 30.0, 1e6);
        let bad = at(-0.2 * peak);
        assert!(!bad.stable, "{bad:?}");
        let fine = at(-20.0 * peak);
        assert!(fine.stable && fine.margin > 0.9, "{fine:?}");
        let passive = at(0.2 * peak);
        assert!(passive.stable, "{passive:?}");
    }

    /// The suggested damping clears the loop check on a design the plain suggestion leaves ringing, and a bank of real capacitance needs less.
    #[test]
    fn damping_clears_the_loop() {
        let s = spec(Variant::Half);
        let parts = lc::Build::new(&s).output.parts;
        let mut ctl = lctl::Build::new(s.vout);
        let cs: Vec<lctl::Corner> = vec![(s.vin_min, 1.0, 1.0), (s.vin_max, 1.0, 1.0), (s.vin_min, 0.2, 1.0), (s.vin_max, 0.2, 1.0)];
        lctl::suggest(&s, &ctl, &parts, &cs).apply(&mut ctl);
        let plants: Vec<lctl::Plant> = cs.iter().map(|&(v, x, r)| lctl::Plant::new(&s, &ctl, &parts, r, v, x)).collect();
        let bank = vec![CapPart { name: "film".into(), count: 1, c: 1e-6, esr: 0.01, esr_lf: 0.0, esl: 10e-9, bias: Default::default(), i_rms_max: 0.0 }];
        let b = Build { l_dm: 5.6e-3, l_cm: 8.2e-3, cy: 4.7e-9, ..Build::default() };
        let (rd, cd) = damping_for_loop(&plants, &ctl, &bank, &b).expect("damping found");
        let t = Build { rd, cd, ..b.clone() };
        assert!(filter_loops_pass(&plants, &ctl, &bank, &t));
        // Without a filter inductor there is no resonance to damp.
        let none = Build { filter: false, ..b.clone() };
        assert!(filter_loops_pass(&plants, &ctl, &bank, &none));
    }

    /// Both bridges, both standards: the suggested filter meets the margin and passes the checks at both corners; no filter is far over.
    #[test]
    fn suggestion_meets_the_margin() {
        for v in [Variant::Half, Variant::Full] {
            let s = spec(v);
            let bank = lc::Build::new(&s).input.parts;
            let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.95);
            for std in [Standard::Cispr32(Class::B), Standard::Cispr25(3)] {
                let b = Build { standard: std, ..Build::default() };
                let corners: Vec<(f64, Sources)> = [s.vin_min, s.vin_max].iter().map(|&x| (x, sources(&s, &operate(&s, x, 1.0), 10e-9, std.f_max()))).collect();
                let srcs: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
                let g = suggest(&srcs, &bank, &b, r_in);
                assert!(g.met, "{v:?} {std:?}: {g:?}");
                let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..b.clone() };
                assert!(check(&corners, &bank, &t, r_in).is_empty(), "{v:?} {std:?}: {:?} {g:?}", check(&corners, &bank, &t, r_in));
                let none = Build { filter: false, ..t.clone() };
                assert!(matches!(check(&corners, &bank, &none, r_in).first(), Some(Problem::Emission { .. })), "{v:?} {std:?}");
            }
        }
    }
}
