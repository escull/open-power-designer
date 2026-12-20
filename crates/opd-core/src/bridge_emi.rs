// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the DC input filter of the bridge family (slice 5, tab 8): the buck family's filter, LISNs, standards,
//! suggestion and checks (`ni_emi`) with the bridge's own noise sources. Design note `design/bridge_emi.md` (assumptions J1-J6).
//!
//! - DM source: the harmonics of the current the stage draws from its input: the pulse current in both pulses (push-pull, full bridge)
//!   or in the upper switch's pulse (half bridge), i.e. tab 5's input trace. The input current is pulsed at twice the switching
//!   frequency, so the even harmonics dominate and the first (fsw) is small.
//! - CM source: one switching node into its parasitic capacitance to chassis: the push-pull's drain (0 V in its pulse, Vin in the
//!   zero-voltage intervals, 2·Vin in the other pulse), or a half-bridge or full-bridge leg's mid-point (Vin in its pulse, 0 in the
//!   other, Vin/2 while the primary floats in the zero-voltage intervals).
//! - Edges: harmonics cut by min(1, 1/(π·f·t_edge)), t_edge the tab 4 switching time (as the buck family's).

use std::f64::consts::PI;

use crate::bridge::{Point, Spec, Variant};
use crate::bridge_capacitors::traces;
use crate::capacitors::harmonics;
use crate::emi::Sources;
use crate::waveform::Trace;

/// The noise node's voltage over one period (J2). Pulse A from 0 to t_on, the zero-voltage interval to T/2, pulse B, the second zero
/// interval to T.
pub fn switch_node(spec: &Spec, p: &Point) -> Trace {
    let t = 1.0 / spec.fsw;
    let th = 0.5 * t;
    if spec.variant == Variant::PhaseShifted {
        // Either leg's mid-point is a 50 % square wave between the rails (the legs differ only in phase, which the spectrum does not see).
        return vec![[0.0, p.vin], [th, p.vin], [th, 0.0], [t, 0.0]];
    }
    let a = p.t_on.min(th);
    let vin = p.vin;
    // Levels in pulse A, the zero-voltage interval, pulse B.
    let (in_a, idle, in_b) = match spec.variant {
        Variant::PushPull => (0.0, vin, 2.0 * vin),
        Variant::HalfBridge | Variant::FullBridge | Variant::PhaseShifted => (vin, 0.5 * vin, 0.0),
    };
    vec![[0.0, in_a], [a, in_a], [a, idle], [th, idle], [th, in_b], [th + a, in_b], [th + a, idle], [t, idle]]
}

/// Harmonics of the stage at `p` up to `f_max`: DM input current and node voltage (RMS), cut by the edge envelope.
pub fn sources(spec: &Spec, l: f64, p: &Point, t_edge: f64, f_max: f64) -> Sources {
    let period = 1.0 / spec.fsw;
    let n = (f_max / spec.fsw).floor().max(1.0) as usize;
    // Zero-voltage legs switch at the resonant transition time, much slower than the hard edge: the faster leg sets the spectrum.
    let t_edge = p.ps.as_ref().map_or(t_edge, |ps| [&ps.zvs_lead, &ps.zvs_lag].iter().map(|z| if z.ok { z.t_tr.unwrap_or(t_edge) } else { t_edge }).fold(f64::INFINITY, f64::min));
    let edge = |f: f64| if t_edge > 0.0 { (1.0 / (PI * f * t_edge)).min(1.0) } else { 1.0 };
    let f: Vec<f64> = (1..=n).map(|k| k as f64 * spec.fsw).collect();
    let rms = |c: Vec<crate::capacitors::Cx>| -> Vec<f64> { c.iter().zip(&f).map(|(c, &f)| 2f64.sqrt() * c.abs() * edge(f)).collect() };
    let (input, _, _) = traces(spec, l, p);
    Sources { i_dm: rms(harmonics(&input, period, n)), v_cm: rms(harmonics(&switch_node(spec, p), period, n)), f }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{operate, suggest_l, suggest_lm, suggest_n, Secondary};
    use crate::bridge_capacitors as bc;
    use crate::emi::Class;
    use crate::ni_emi::{check, suggest, Build, Problem, Standard};

    fn spec(v: Variant, sec: Secondary) -> Spec {
        let mut s = Spec::starter(v, sec);
        s.vs_mismatch = 0.0;
        s.n = suggest_n(&s, v.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    fn mean(tr: &Trace) -> f64 {
        tr.windows(2).map(|w| 0.5 * (w[0][1] + w[1][1]) * (w[1][0] - w[0][0])).sum::<f64>() / tr.last().unwrap()[0]
    }

    /// The push-pull's drain averages Vin (the winding carries no DC volt-seconds); a bridge leg's mid-point averages Vin/2.
    #[test]
    fn node_by_hand() {
        for v in Variant::ALL {
            let s = spec(v, Secondary::CenterTap);
            let p = operate(&s, suggest_l(&s), 48.0, 1.0);
            let want = if v == Variant::PushPull { 48.0 } else { 24.0 };
            assert!((mean(&switch_node(&s, &p)) / want - 1.0).abs() < 1e-12, "{v:?}");
        }
        // A square bridge leg: harmonic k of a ±Vin/2 swing at duty D: √2·Vin/(πk)·|sin(πkD')|-like; the first harmonic is non-zero.
        let s = spec(Variant::FullBridge, Secondary::CenterTap);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        let src = sources(&s, suggest_l(&s), &p, 0.0, 10.0 * s.fsw);
        assert!(src.v_cm[0] > 1.0);
    }

    /// Parseval: with ideal edges the DM harmonics hold the input current's AC power (= tab 5's input bank RMS², which is the stage's
    /// `i_cin_rms`); 2000 harmonics catch all but the steps' slow 1/k² tail. The input current is pulsed at 2·fsw (even harmonics).
    #[test]
    fn dm_holds_the_input_ripple() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let l = suggest_l(&s);
                let p = operate(&s, l, 48.0, 1.0);
                let src = sources(&s, l, &p, 0.0, 2000.0 * s.fsw);
                let sum: f64 = src.i_dm.iter().map(|x| x * x).sum();
                let r = sum.sqrt() / p.i_cin_rms;
                assert!(r < 1.0 && r > 0.995, "{v:?}/{sec:?}: {r}");
                if v != Variant::HalfBridge {
                    // Two equal pulses per period: the odd harmonics vanish.
                    assert!(src.i_dm[0] < 1e-6 * src.i_dm[1], "{v:?}: {} vs {}", src.i_dm[0], src.i_dm[1]);
                }
            }
        }
    }

    /// Every stage, both standards: the suggested filter meets the margin and passes the checks at both corners; no filter is far over.
    #[test]
    fn suggestion_meets_the_margin() {
        for v in Variant::ALL {
            let s = spec(v, Secondary::CenterTap);
            let l = suggest_l(&s);
            let bank = bc::Build::new(&s, l).input.parts;
            let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.9);
            for std in [Standard::Cispr32(Class::B), Standard::Cispr25(3)] {
                let b = Build { standard: std, ..Build::default() };
                let corners: Vec<(f64, Sources)> = [s.vin_min, s.vin_max].iter().map(|&x| (x, sources(&s, l, &operate(&s, l, x, 1.0), 10e-9, std.f_max()))).collect();
                let srcs: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
                let g = suggest(&srcs, &bank, &b, r_in);
                assert!(g.met, "{v:?} {std:?}: {g:?}");
                let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..b.clone() };
                assert!(check(&corners, &bank, &t, r_in).is_empty(), "{v:?} {std:?}: {:?} {g:?}", check(&corners, &bank, &t, r_in));
                let none = Build { filter: false, ..t.clone() };
                assert!(matches!(check(&corners, &bank, &none, r_in).first(), Some(Problem::Emission { .. })), "{v:?}");
            }
        }
    }

    /// Phase-shifted bridge: the node is a 50 % square wave, and zero-voltage edges are slower than hard ones, so the harmonics fall below the hard-switched bridge's.
    #[test]
    fn phase_shifted_edges_are_softer() {
        let s = crate::psfb::Spec::starter(Secondary::CenterTap).into_bridge();
        let l = suggest_l(&s);
        let p = operate(&s, l, s.vin_min, 1.0);
        assert!(p.ps.as_ref().unwrap().zvs_lead.ok);
        let node = switch_node(&s, &p);
        assert!((mean(&node) - 0.5 * p.vin).abs() < 1e-9);
        let t_hard = 10e-9;
        let soft = sources(&s, l, &p, t_hard, 30e6);
        let mut hard = p.clone();
        hard.ps = None;
        let h = sources(&s, l, &hard, t_hard, 30e6);
        let top = soft.v_cm.len() - 1;
        assert!(soft.v_cm[top] < h.v_cm[top], "{} against {}", soft.v_cm[top], h.v_cm[top]);
    }
}
