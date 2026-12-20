// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the DC input filter of the forward family (slice 3, tab 8): the buck family's filter,
//! LISNs, standards, suggestion and checks (`ni_emi`) with the forward's own noise sources. Design note
//! `design/forward_emi.md` (assumptions H1-H6).
//!
//! - DM source: the harmonics of the current the stage draws from its input: the primary current during the
//!   on-time and the magnetising current returned during the reset (tab 5's input trace).
//! - CM source: the main switch's drain (the two-switch stage's low-side switch, whose tab is the drain) into a
//!   parasitic capacitance to chassis: 0 V while on, the reset or clamp voltage while the core resets, then Vin
//!   (single-switch) or Vin/2 (two-switch) until the next turn-on.
//! - Edges: harmonics cut by min(1, 1/(π·f·t_edge)), t_edge the tab 4 switching time (as the buck family's).

use std::f64::consts::PI;

use crate::capacitors::harmonics;
use crate::emi::Sources;
use crate::forward::{Point, Spec, Variant};
use crate::fwd_capacitors::traces;
use crate::waveform::Trace;

/// The main switch's drain over one period (H2): 0 during t_on; the switch's off-state voltage (Vin + reset voltage,
/// Vin + Vf, or Vin + V_c) while the core resets; then, once it has reset, Vin (single-switch: the drain rings down
/// to the input) or Vin/2 (two-switch: the winding floats, its two ends settle half-way). The active clamp resets
/// over the whole off-time.
pub fn switch_node(spec: &Spec, p: &Point) -> Trace {
    let t = 1.0 / spec.fsw;
    let a = p.t_on.min(t);
    let off = p.v_switch;
    let b = match spec.variant {
        Variant::ActiveClamp => t,
        _ => (a + p.t_reset).min(t),
    };
    let idle = match spec.variant {
        Variant::SingleSwitch => p.vin,
        Variant::TwoSwitch => p.vin / 2.0,
        Variant::ActiveClamp => off,
    };
    let mut tr = vec![[0.0, 0.0], [a, 0.0], [a, off], [b, off]];
    if b < t {
        tr.extend([[b, idle], [t, idle]]);
    }
    tr
}

/// Harmonics of the stage at `p` up to `f_max`: DM input current and drain voltage (RMS), cut by the edge envelope.
pub fn sources(spec: &Spec, p: &Point, t_edge: f64, f_max: f64) -> Sources {
    let period = 1.0 / spec.fsw;
    let n = (f_max / spec.fsw).floor().max(1.0) as usize;
    let edge = |f: f64| if t_edge > 0.0 { (1.0 / (PI * f * t_edge)).min(1.0) } else { 1.0 };
    let f: Vec<f64> = (1..=n).map(|k| k as f64 * spec.fsw).collect();
    let rms = |c: Vec<crate::capacitors::Cx>| -> Vec<f64> { c.iter().zip(&f).map(|(c, &f)| 2f64.sqrt() * c.abs() * edge(f)).collect() };
    let (input, _, _) = traces(spec, p);
    Sources { i_dm: rms(harmonics(&input, period, n)), v_cm: rms(harmonics(&switch_node(spec, p), period, n)), f }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emi::Class;
    use crate::forward::{operate, suggest_l, suggest_lm, suggest_n};
    use crate::fwd_capacitors as fc;
    use crate::ni_emi::{check, spectrum, suggest, Build, Problem, Standard};

    fn spec(variant: Variant) -> Spec {
        let mut s = Spec {
            variant,
            vin_min: 36.0,
            vin_max: 75.0,
            vout: 12.0,
            iout: 4.0,
            fsw: 200e3,
            vf: 0.5,
            ripple: 0.3,
            n: 0.0,
            lm: 0.0,
            n_reset: 1.0,
            extra: None,
        };
        s.n = suggest_n(&s, variant.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    fn mean(tr: &Trace) -> f64 {
        tr.windows(2).map(|w| 0.5 * (w[0][1] + w[1][1]) * (w[1][0] - w[0][0])).sum::<f64>() / tr.last().unwrap()[0]
    }

    /// The drain averages Vin in the single-switch and active-clamp stages (the primary winding carries no DC
    /// volt-seconds: Vin·t_on = V_reset·t_reset, with the reset diode drop); the active clamp's drain is a pulse of
    /// Vin/(1 − D), harmonic k RMS = √2·Vin/(1 − D)·|sin(πkD)|/(πk).
    #[test]
    fn drain_by_hand() {
        for v in [Variant::SingleSwitch, Variant::ActiveClamp] {
            let s = spec(v);
            let p = operate(&s, suggest_l(&s), 48.0, 1.0);
            assert!((mean(&switch_node(&s, &p)) / 48.0 - 1.0).abs() < 1e-12, "{v:?}");
        }
        let s = spec(Variant::ActiveClamp);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        let src = sources(&s, &p, 0.0, 2e6);
        let vpk = 48.0 / (1.0 - p.duty);
        for (k, x) in src.v_cm.iter().enumerate().take(6) {
            let k = (k + 1) as f64;
            let hand = 2f64.sqrt() * vpk * (PI * k * p.duty).sin().abs() / (PI * k);
            assert!((x - hand).abs() < 1e-9 * vpk, "k {k}: {x} vs {hand}");
        }
        // Two-switch: 0, Vin + Vf while resetting, then Vin/2.
        let s = spec(Variant::TwoSwitch);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        let tr = switch_node(&s, &p);
        assert_eq!(tr[2][1], 48.5);
        assert_eq!(tr.last().unwrap()[1], 24.0);
    }

    /// Parseval: with ideal edges the DM harmonics hold the input current's AC power (= tab 5's input bank RMS²);
    /// 2000 harmonics catch all but the steps' slow 1/k² tail.
    #[test]
    fn dm_holds_the_input_ripple() {
        for v in Variant::ALL {
            let s = spec(v);
            let p = operate(&s, suggest_l(&s), 48.0, 1.0);
            let src = sources(&s, &p, 0.0, 2000.0 * s.fsw);
            let sum: f64 = src.i_dm.iter().map(|x| x * x).sum();
            let r = sum.sqrt() / p.i_cin_rms;
            assert!(r < 1.0 && r > 0.995, "{v:?}: {r}");
        }
    }

    /// Every stage, both standards: the suggested filter meets the margin and passes the checks at both corners; no
    /// filter is far over (the forward's pulsed input current, as the buck's).
    #[test]
    fn suggestion_meets_the_margin() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let bank = fc::Build::new(&s, l).input.parts;
            let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.9);
            for std in [Standard::Cispr32(Class::B), Standard::Cispr25(3)] {
                let b = Build { standard: std, ..Build::default() };
                let corners: Vec<(f64, Sources)> = [s.vin_min, s.vin_max].iter().map(|&x| (x, sources(&s, &operate(&s, l, x, 1.0), 10e-9, std.f_max()))).collect();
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

    #[test]
    #[ignore]
    fn print_numbers() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let bank = fc::Build::new(&s, l).input.parts;
            let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.9);
            for std in [Standard::Cispr32(Class::B), Standard::Cispr25(3)] {
                let b = Build { standard: std, ..Build::default() };
                let srcs: Vec<Sources> = [s.vin_min, s.vin_max].iter().map(|&x| sources(&s, &operate(&s, l, x, 1.0), 10e-9, std.f_max())).collect();
                let g = suggest(&srcs, &bank, &b, r_in);
                let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..b.clone() };
                let none = Build { filter: false, ..b.clone() };
                let w0 = crate::ni_emi::worst(&spectrum(&srcs[1], &bank, &none), std, |l| l.total).unwrap();
                let w = [0, 1].map(|i| crate::ni_emi::worst(&spectrum(&srcs[i], &bank, &t), std, |l| l.total).unwrap());
                println!("{v:?} {std:?}: {g:?}");
                println!("   no filter at 75 V: {:.1} dBuV at {} ({:+.1}); dm1 {:.4} A cm1 {:.2} V", w0.0.total, w0.0.f, w0.1, srcs[1].i_dm[0], srcs[1].v_cm[0]);
                println!("   filtered: 36 V {:.1} at {} ({:+.1}); 75 V {:.1} at {} ({:+.1})", w[0].0.total, w[0].0.f, w[0].1, w[1].0.total, w[1].0.f, w[1].1);
            }
        }
    }
}
