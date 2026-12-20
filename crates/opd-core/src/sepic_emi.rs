// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the DC input filter of the SEPIC (slice 6, tab 8). Same circuit, filter model, standards, suggestions and
//! checks as the non-isolated family's tab 8 (`ni_emi`: line-side capacitor, DM inductance, the converter's input bank with an
//! optional R-C damping branch, CM choke, Y capacitors, two LISNs, CISPR 32 or CISPR 25); only the sources are the SEPIC's. Design
//! note `design/sepic_emi.md`. SI units.
//!
//! - DM source: the harmonics of the current the stage draws from its input: L1's current in the SEPIC and Ćuk (continuous, so a quiet source
//!   like the boost's): the AC part, from the tab 5 trace.
//! - CM source: the switch node's voltage harmonics into a parasitic capacitance to chassis: 0 during the on-time, V_in + V_o' during
//!   the off-time (the diode node's own swing, −V_in / V_o', is not counted as a second source), and in DCM V_in during the idle time.
//! - Edges: harmonics cut by min(1, 1/(π·f·t_edge)), t_edge the tab 4 switching time.

use std::f64::consts::PI;

use crate::capacitors::harmonics;
use crate::emi::Sources;
use crate::sepic::{Point, Spec, Variant};
use crate::sepic_capacitors::traces;
use crate::waveform::Trace;

/// The switch node's voltage over one period (ideal, no ringing).
pub fn switch_node(spec: &Spec, p: &Point) -> Trace {
    let t = 1.0 / spec.fsw;
    let v_off = p.vin + spec.vout + spec.vf + p.v_x;
    let (a, b) = (p.t_on, p.t_on + p.t_off);
    if spec.variant == Variant::Zeta {
        // The Zeta's node after the series switch: V_in while the switch conducts, −V_o' while the diode conducts, 0 while both are off (L1 holds).
        let vo = spec.vout + spec.vf + p.v_x;
        let mut tr = vec![[0.0, p.vin], [a, p.vin], [a, -vo], [b, -vo]];
        if p.t_zero > 0.0 {
            tr.extend([[b, 0.0], [t, 0.0]]);
        } else {
            tr.push([t, -vo]);
        }
        return tr;
    }
    let mut tr = vec![[0.0, 0.0], [a, 0.0], [a, v_off], [b, v_off]];
    if p.t_zero > 0.0 {
        tr.extend([[b, p.vin], [t, p.vin]]);
    } else {
        tr.push([t, v_off]);
    }
    tr
}

/// Harmonics of the stage at `p` up to `f_max`: the DM input current and the switch-node voltage (RMS), cut by the edge envelope.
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
    use crate::ni_capacitors::standard_rating;
    use crate::ni_emi::{check, suggest, Build, Standard};
    use crate::sepic::{operate, suggest_c1, suggest_l, Parts};
    use crate::sepic_capacitors::Build as Caps;

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None }
    }

    fn parts(s: &Spec) -> Parts {
        let (l1, l2) = suggest_l(s, false, 0.0);
        Parts::single(l1, l2, suggest_c1(s))
    }

    /// CCM switch node: a pulse of height V_in + V_o' and duty 1 − D; harmonic k RMS = √2·V·|sin(πk(1−D))|/(πk).
    #[test]
    fn switch_node_harmonics_by_hand() {
        let s = spec();
        let p = operate(&s, &parts(&s), 9.0, 1.0);
        assert!(p.ccm);
        let src = sources(&s, &p, 0.0, 2e6);
        let v = 9.0 + 12.5;
        for (k, h) in src.v_cm.iter().enumerate().take(5) {
            let k = (k + 1) as f64;
            let hand = 2f64.sqrt() * v * (PI * k * (1.0 - p.duty)).sin().abs() / (PI * k);
            assert!((h - hand).abs() < 1e-9 * v, "k {k}: {h} vs {hand}");
        }
    }

    /// DCM: after the diode stops the node idles at V_in, not at the off-state level.
    #[test]
    fn dcm_idles_at_vin() {
        let s = spec();
        let p = operate(&s, &Parts::single(20e-6, 20e-6, 10e-6), 15.0, 0.1);
        assert!(!p.ccm);
        let tr = switch_node(&s, &p);
        assert_eq!(tr.last().unwrap()[1], 15.0);
        assert_eq!(tr.first().unwrap()[1], 0.0);
    }

    /// The input current is continuous (L1): far smaller DM harmonics than a pulsed (buck-like) input at the same power.
    #[test]
    fn input_is_quiet() {
        let s = spec();
        let p = operate(&s, &parts(&s), 9.0, 1.0);
        let h1 = sources(&s, &p, 0.0, 1e6).i_dm[0];
        // The AC of a pulsed current of the same average and duty-like swing would be of the order of the average itself.
        assert!(h1 < 0.3 * p.i_source, "{h1} vs {}", p.i_source);
    }

    /// Both standards: the suggested filter meets the margin and the Middlebrook check at both corners.
    #[test]
    fn suggestion_meets_the_margin() {
        // A 24-48 V input (input resistance of tens of ohms): the Middlebrook check is reachable. At 6 V and 3 A (about 2 Ω) the
        // suggestion's damping (n up to 8) cannot bring the filter's output impedance below half of it, and the tab shows that.
        let s = Spec { vin_min: 24.0, vin_max: 48.0, ..spec() };
        let pa = parts(&s);
        let bank = Caps::new(&s, pa.c1).input.parts;
        let _ = standard_rating(1.0, 0.8);
        let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.9);
        for std in [Standard::Cispr32(Class::B), Standard::Cispr25(3)] {
            let b = Build { standard: std, ..Build::default() };
            let corners: Vec<(f64, Sources)> = [s.vin_min, s.vin_max].iter().map(|&v| (v, sources(&s, &operate(&s, &pa, v, 1.0), 10e-9, std.f_max()))).collect();
            let srcs: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
            let g = suggest(&srcs, &bank, &b, r_in);
            assert!(g.met, "{std:?}: {g:?}");
            let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..b };
            assert!(check(&corners, &bank, &t, r_in).is_empty(), "{std:?}: {:?} {g:?}", check(&corners, &bank, &t, r_in));
        }
    }

    /// The Zeta's series switch makes the input current pulsed: a first DM harmonic of the order of the average input current, against the SEPIC's and
    /// Ćuk's quiet one; its node swings between V_in and −V_o' (the same peak to peak as the others) and idles at 0 in DCM.
    #[test]
    fn zeta_input_is_noisy_and_its_node_swings_both_ways() {
        let s = Spec { variant: Variant::Zeta, ..spec() };
        let p = operate(&s, &parts(&s), 9.0, 1.0);
        let h1 = sources(&s, &p, 0.0, 1e6).i_dm[0];
        assert!(h1 > 0.5 * p.i_source, "{h1} vs {}", p.i_source);
        let tr = switch_node(&s, &p);
        let (hi, lo) = tr.iter().fold((f64::MIN, f64::MAX), |(h, l), q| (h.max(q[1]), l.min(q[1])));
        assert!((hi - 9.0).abs() < 1e-12 && (lo + 12.5).abs() < 1e-12, "{hi} {lo}");
        let dcm = operate(&s, &Parts::single(20e-6, 20e-6, 10e-6), 15.0, 0.1);
        assert!(!dcm.ccm);
        assert_eq!(switch_node(&s, &dcm).last().unwrap()[1], 0.0);
        // The same peak-to-peak step as the SEPIC's node: the CM harmonics agree in CCM.
        let sepic = Spec { variant: Variant::Sepic, ..spec() };
        let ps = operate(&sepic, &parts(&sepic), 9.0, 1.0);
        let (a, b) = (sources(&s, &p, 0.0, 1e6).v_cm[0], sources(&sepic, &ps, 0.0, 1e6).v_cm[0]);
        assert!((a / b - 1.0).abs() < 1e-9, "{a} {b}");
    }
}
