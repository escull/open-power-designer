// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the AC line filter of the boost PFC (slice 4, tab 8). The circuit and the transfer functions
//! are the flyback's (`emi.rs`, `design/flyback_emi.md`): X capacitor, CM choke + DM inductance, Y capacitors, two LISNs
//! (CISPR 32 / EN 55032 mains port, class A / B). Only the sources and the capacitor that shunts the ripple differ
//! (design note `design/pfc_emi.md`, assumptions M1-M8).
//!
//! - DM source: the harmonics of the boost inductor's current (a triangle at the switching frequency; the bridge
//!   passes it to the line), taken at every line angle of the half cycle; each harmonic keeps its largest value over
//!   the cycle (the receiver's peak hold; conservative for the average detector).
//! - The ripple current splits between the film capacitor across the bridge output (`c_hf`) and the line filter.
//!   The electrolytic bus bank is not in this path: the boost diode and the switch stand between it and the bridge.
//! - CM source: the switch node (drain) voltage, 0 / V_out + V_f (DCM idle at the rectified line), through the
//!   drain-to-chassis capacitance, at the same worst angle per harmonic.
//! - Edges: harmonics cut by min(1, 1/(π·f·t_edge)), t_edge the tab 4 switching time.

use std::f64::consts::PI;

use crate::capacitors::{harmonics, CapPart, Cx};
use crate::emi::{self, Sources};
use crate::pfc::{line_points, LinePoint, Spec};
use crate::waveform::Trace;

/// Line-angle steps over the half cycle for the spectra.
pub const ANGLES: usize = 48;

/// The line filter (the flyback's parts) and the film capacitor across the bridge output.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub emi: emi::Build,
    /// Film (HF) capacitor across the bridge output (F) and its ESR (Ω); 0 = none.
    pub c_hf: f64,
    pub c_hf_esr: f64,
    /// Optional second filter stage next to the converter (the first, in `emi`, faces the line).
    #[cfg_attr(feature = "serde", serde(default))]
    pub second: Option<Second>,
}

/// The second stage's parts: X capacitor (same ESR as the first), DM inductance and CM choke (same resistance per
/// stage as the first), Y capacitors (each, line to earth).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Second {
    pub cx: f64,
    pub l_dm: f64,
    pub l_cm: f64,
    pub cy: f64,
}

impl Default for Second {
    /// M9 (GUESS): an X capacitor like the first stage's and half of the Y capacitance (1.1 nF each; the tab halves
    /// stage 1's when the second stage is switched on, so the earth leakage stays the same). A choke with no Y
    /// capacitor after it resonates with the drain capacitance and makes the common-mode noise worse.
    fn default() -> Self {
        Second { cx: 470e-9, l_dm: 0.0, l_cm: 0.0, cy: 1.1e-9 }
    }
}

impl Default for Build {
    /// M7 (GUESS): class B, 6 dB margin, 470 nF X capacitor, 2.2 nF Y capacitors, 20 pF from the drain to chassis
    /// (a TO-247 on an insulated sink tied to the bus return), 470 nF film capacitor after the bridge.
    fn default() -> Self {
        Build { emi: emi::Build { cx: 470e-9, c_par: 20e-12, ..emi::Build::default() }, c_hf: 470e-9, c_hf_esr: 0.01, second: None }
    }
}

impl Build {
    /// The same filter with these inductances in every stage (the suggestion's choice: equal stages, M9).
    pub fn with_l(&self, l_dm: f64, l_cm: f64) -> Build {
        let mut b = self.clone();
        (b.emi.l_dm, b.emi.l_cm) = (l_dm, l_cm);
        if let Some(s) = b.second.as_mut() {
            (s.l_dm, s.l_cm) = (l_dm, l_cm);
        }
        b
    }

    /// The capacitor that shares the ripple with the filter, as the bank the shared transfer functions take. A part
    /// with 15 nH of lead and track inductance; with none fitted a 1 pF stub (the transfers need one part).
    pub fn bank(&self) -> Vec<CapPart> {
        vec![CapPart { name: "film".into(), count: 1, c: self.c_hf.max(1e-12), esr: self.c_hf_esr, esr_lf: 0.0, esl: 15e-9, bias: Default::default(), i_rms_max: 0.0 }]
    }
}

/// Inductor-current trace of one switching period at a line point: valley → peak over the on-time, back over the
/// off-time, then (DCM) zero for the rest.
pub fn inductor_trace(p: &LinePoint, period: f64) -> Trace {
    let (a, b) = (p.t_on, p.t_on + p.t_off);
    vec![[0.0, p.il_min], [a, p.il_max], [b, p.il_min], [period, p.il_min]]
}

/// Switch-node voltage of one switching period: 0 while the FET is on, V_out + V_f while the diode conducts, the
/// rectified line voltage during the DCM idle time (M4).
pub fn switch_node(spec: &Spec, p: &LinePoint, period: f64) -> Trace {
    let vo = spec.vout + spec.vf;
    let (a, b) = (p.t_on, p.t_on + p.t_off);
    let mut tr = vec![[0.0, 0.0], [a, 0.0], [a, vo], [b, vo]];
    if p.ccm {
        tr.push([period, vo]);
    } else {
        tr.extend([[b, p.vin], [period, p.vin]]);
    }
    tr
}

/// Harmonics up to `f_max` at line voltage `vac` (inductance `l`, full load): DM current and switch-node voltage
/// (RMS), the largest over the line angles for each harmonic, cut by the edge envelope.
pub fn sources(spec: &Spec, l: f64, vac: f64, t_edge: f64, f_max: f64) -> Sources {
    let period = 1.0 / spec.fsw;
    let n = (f_max / spec.fsw).floor().max(1.0) as usize;
    let edge = |f: f64| if t_edge > 0.0 { (1.0 / (PI * f * t_edge)).min(1.0) } else { 1.0 };
    let f: Vec<f64> = (1..=n).map(|k| k as f64 * spec.fsw).collect();
    let (mut i_dm, mut v_cm) = (vec![0.0f64; n], vec![0.0f64; n]);
    for p in line_points(spec, l, vac, ANGLES).iter().filter(|p| p.t_on > 0.0 && p.il_max > 0.0) {
        for (acc, tr) in [(&mut i_dm, inductor_trace(p, period)), (&mut v_cm, switch_node(spec, p, period))] {
            for (a, c) in acc.iter_mut().zip(harmonics(&tr, period, n)) {
                *a = a.max(2f64.sqrt() * c.abs());
            }
        }
    }
    for (k, fk) in f.iter().enumerate() {
        i_dm[k] *= edge(*fk);
        v_cm[k] *= edge(*fk);
    }
    Sources { f, i_dm, v_cm }
}

fn jw(f: f64) -> f64 {
    2.0 * PI * f
}

fn cap(c: f64, esr: f64, f: f64) -> Cx {
    Cx::new(esr, -1.0 / (jw(f) * c))
}

/// A shunt branch `z` (None = absent) across a node that looks into `load`: the node's impedance and the share of the
/// current that goes on into `load`.
fn shunt(z: Option<Cx>, load: Cx) -> (Cx, Cx) {
    match z {
        Some(z) => (z.mul(load).div(z.add(load)), z.div(z.add(load))),
        None => (load, Cx::ONE),
    }
}

/// The line-side impedance seen from the film capacitor node, and the current shares of the two X nodes:
/// line → LISN loop → X1 → L1 → X2 → L2 → node.
fn dm_chain(b: &Build, f: f64) -> (Cx, Cx, Cx) {
    let e = &b.emi;
    let zl = emi::z_lisn_l(f, emi::LISN_L);
    let x = |c: f64| (c > 0.0).then(|| cap(c, e.cx_esr, f));
    let (z_a, f_a) = shunt(x(e.cx), zl.scale(2.0));
    let (z_b, f_b) = shunt(b.second.as_ref().and_then(|s| x(s.cx)), Cx::new(e.l_dm_dcr, jw(f) * e.l_dm).add(z_a));
    let z_c = match &b.second {
        Some(s) => Cx::new(e.l_dm_dcr, jw(f) * s.l_dm).add(z_b),
        None => z_b,
    };
    (z_c, f_b, f_a)
}

/// DM transfer, receiver volts (one line) per ampere of ripple current at the film capacitor node. With no second
/// stage this is `emi::dm_transfer`.
pub fn dm_transfer(b: &Build, f: f64) -> Cx {
    let (z_c, f_b, f_a) = dm_chain(b, f);
    let za = emi::z_bulk(&b.bank(), &b.emi, f);
    za.div(za.add(z_c)).mul(f_b).mul(f_a).mul(emi::z_lisn_l(f, emi::LISN_L))
}

/// CM transfer, receiver volts (one line) per volt of switch-node harmonic: C_par, Y2, L_CM2, Y1, L_CM1, LISN (each Y
/// after its choke, as the flyback's single stage). With no second stage this is `emi::cm_transfer`.
pub fn cm_transfer(b: &Build, f: f64) -> Cx {
    let e = &b.emi;
    if e.c_par <= 0.0 {
        return Cx::new(0.0, 0.0);
    }
    let zl2 = emi::z_lisn_l(f, emi::LISN_L).scale(0.5);
    let y = |c: f64| (c > 0.0).then(|| cap(2.0 * c, 0.0, f));
    let (z1, f1) = shunt(y(e.cy), Cx::new(0.0, jw(f) * e.l_cm).add(zl2));
    let (l2, cy2) = b.second.as_ref().map_or((0.0, 0.0), |s| (s.l_cm, s.cy));
    let (z2, f2) = shunt(y(cy2), Cx::new(0.0, jw(f) * l2).add(z1));
    Cx::ONE.div(cap(e.c_par, 0.0, f).add(z2)).mul(f2).mul(f1).mul(zl2)
}

/// One harmonic at the receiver, per line (dBµV).
pub fn spectrum(src: &Sources, b: &Build) -> Vec<emi::Line> {
    src.f
        .iter()
        .zip(src.i_dm.iter().zip(&src.v_cm))
        .map(|(&f, (&i, &v))| {
            let dm = i * dm_transfer(b, f).abs();
            let cm = v * cm_transfer(b, f).abs();
            emi::Line { f, dm: emi::dbuv(dm), cm: emi::dbuv(cm), total: emi::dbuv(dm + cm) }
        })
        .collect()
}

/// Filter output impedance at the film capacitor node (the line side in parallel with the film capacitor), for the
/// reference plot.
pub fn z_out(b: &Build, f: f64) -> Cx {
    let z_c = dm_chain(b, f).0;
    let za = emi::z_bulk(&b.bank(), &b.emi, f);
    za.mul(z_c).div(za.add(z_c))
}

/// 0, then E12 from 1 µH to 100 mH.
fn ladder() -> Vec<f64> {
    let e12 = [1.0, 1.2, 1.5, 1.8, 2.2, 2.7, 3.3, 3.9, 4.7, 5.6, 6.8, 8.2];
    std::iter::once(0.0).chain((-6..-1).flat_map(|d| e12.iter().map(move |m| m * 10f64.powi(d)))).collect()
}

/// The largest total over the average limit among the corners: (line, dB over the limit).
fn worst_of(corners: &[Sources], b: &Build) -> Option<(emi::Line, f64)> {
    corners.iter().filter_map(|s| emi::worst(&spectrum(s, b), b.emi.class, |l| l.total)).max_by(|a, b| a.1.total_cmp(&b.1))
}

/// The suggestion: the smallest E12 DM and CM inductances (equal in every stage, M9) that put every harmonic's total the
/// margin below the average limit at every corner (sources at Vac min and max, full load), stepping up whichever of DM
/// and CM is larger at the worst harmonic. No damping branch: the PFC presents a resistor, not a negative resistance,
/// to its filter (M5).
pub fn suggest(corners: &[Sources], b: &Build) -> emi::Suggestion {
    let lad = ladder();
    let (mut i_dm, mut i_cm) = (0usize, 0usize);
    let mut met = false;
    for _ in 0..(2 * lad.len()) {
        let t = b.with_l(lad[i_dm], lad[i_cm]);
        match worst_of(corners, &t) {
            Some((l, over)) if over > -t.emi.margin => {
                if l.dm >= l.cm && i_dm + 1 < lad.len() {
                    i_dm += 1;
                } else if i_cm + 1 < lad.len() {
                    i_cm += 1;
                } else if i_dm + 1 < lad.len() {
                    i_dm += 1;
                } else {
                    break;
                }
            }
            _ => {
                met = true;
                break;
            }
        }
    }
    emi::Suggestion { l_dm: lad[i_dm], l_cm: lad[i_cm], rd: 0.0, cd: 0.0, met }
}

/// Earth leakage through one Y capacitor of each stage (A RMS) at `vac`.
pub fn leakage(b: &Build, vac: f64) -> f64 {
    vac * jw(emi::F_LINE_LEAKAGE) * (b.emi.cy + b.second.as_ref().map_or(0.0, |s| s.cy))
}

/// Emission over the average limit at a corner, and the earth leakage (no interaction check, M5).
pub fn check(corners: &[(f64, Sources)], b: &Build, vac_max: f64) -> Vec<emi::Problem> {
    let mut v = Vec::new();
    for (vin, s) in corners {
        if let Some((l, over)) = emi::worst(&spectrum(s, b), b.emi.class, |l| l.total).filter(|w| w.1 > 0.0) {
            v.push(emi::Problem::Emission { vin: *vin, f: l.f, v: l.total, limit: l.total - over });
        }
    }
    let i = leakage(b, vac_max);
    if i > b.emi.leakage_max {
        v.push(emi::Problem::EarthLeakage { i, limit: b.emi.leakage_max });
    }
    v
}

/// Resistance the PFC presents to the filter below its current-loop crossover: V_ac²/P_in (M5), at line voltage `vac`
/// with the stage's input power from the operation there.
pub fn r_emulated(spec: &Spec, l: f64, vac: f64) -> f64 {
    emi::r_in(vac, crate::pfc::operate(spec, l, vac).p_in)
}

/// Reactive current the filter capacitors (X, film, Y) draw from the line at `vac` (A RMS, the Y capacitors counted
/// between the lines in series: negligible); compare with the line current at light load: it lowers the power factor.
pub fn reactive_current(b: &Build, vac: f64, f_line: f64) -> f64 {
    vac * 2.0 * PI * f_line * (b.emi.cx + b.c_hf + b.second.as_ref().map_or(0.0, |s| s.cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emi::{limits, worst, Class};
    use crate::pfc::suggest_l;

    fn spec() -> Spec {
        Spec { vac_min: 90.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 600.0, fsw: 65e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    /// A symmetric triangle of amplitude A (peak-to-peak 2A): the two-sided Fourier coefficient of odd harmonic k is
    /// 4A/(π²k²), the even ones vanish.
    #[test]
    fn inductor_harmonic_by_hand() {
        let t = 1.0 / 65e3;
        let p = LinePoint { theta: 0.0, vin: 100.0, duty: 0.5, ccm: true, il_avg: 5.0, il_min: 4.0, il_max: 6.0, t_on: 0.5 * t, t_off: 0.5 * t };
        let c = harmonics(&inductor_trace(&p, t), t, 3);
        let a = 1.0;
        assert!((c[0].abs() - 4.0 * a / (PI * PI)).abs() < 1e-9, "{}", c[0].abs());
        assert!(c[1].abs() < 1e-9);
        assert!((c[2].abs() - 4.0 * a / (9.0 * PI * PI)).abs() < 1e-9);
    }

    /// The switch node is a 0 / V_out pulse: harmonic k RMS = √2·V·|sin(πkD_off)|/(πk) at a CCM point.
    #[test]
    fn switch_node_harmonics_by_hand() {
        let s = spec();
        let l = suggest_l(&s);
        let p = *line_points(&s, l, 230.0, 90).iter().find(|p| p.ccm && p.duty > 0.1).unwrap();
        let t = 1.0 / s.fsw;
        let c = harmonics(&switch_node(&s, &p, t), t, 4);
        let off = 1.0 - p.duty;
        for (k, c) in c.iter().enumerate() {
            let k = (k + 1) as f64;
            let hand = (s.vout + s.vf) * (PI * k * off).sin().abs() / (PI * k);
            assert!((c.abs() - hand).abs() < 1e-9 * 400.0, "k {k}: {} vs {hand}", c.abs());
        }
    }

    /// Low line carries more current, hence larger DM harmonics; the worst-angle value is not below any single angle.
    #[test]
    fn low_line_is_the_dm_corner() {
        let s = spec();
        let l = suggest_l(&s);
        let lo = sources(&s, l, s.vac_min, 0.0, 1e6);
        let hi = sources(&s, l, s.vac_max, 0.0, 1e6);
        assert!(lo.i_dm[2] > hi.i_dm[2], "{} vs {}", lo.i_dm[2], hi.i_dm[2]);
        assert!(lo.v_cm.iter().all(|v| v.is_finite()));
    }

    /// The emulated resistance is V²/P of the line side, and the filter capacitors' reactive current is V·ω·C.
    #[test]
    fn emulated_resistance_and_reactive_current() {
        let s = spec();
        let l = suggest_l(&s);
        let o = crate::pfc::operate(&s, l, 90.0);
        assert!((r_emulated(&s, l, 90.0) - 90.0 * 90.0 / o.p_in).abs() < 1e-9);
        let b = Build::default();
        assert!((reactive_current(&b, 230.0, 50.0) - 230.0 * 2.0 * PI * 50.0 * 940e-9).abs() < 1e-9);
    }

    /// Without a second stage the cascade is the flyback's single-stage transfer; with one, the emissions fall and the
    /// suggestion needs far less common-mode inductance.
    #[test]
    fn two_stages() {
        let s = spec();
        let l = suggest_l(&s);
        let b = Build { emi: emi::Build { l_dm: 330e-6, l_cm: 10e-3, ..Build::default().emi }, ..Build::default() };
        for f in [195e3, 1.3e6, 12e6] {
            let one = emi::dm_transfer(&b.bank(), &b.emi, f).abs();
            assert!((dm_transfer(&b, f).abs() - one).abs() < 1e-12 * one, "dm {f}");
            let one = emi::cm_transfer(&b.emi, f).abs();
            assert!((cm_transfer(&b, f).abs() - one).abs() < 1e-12 * one, "cm {f}");
        }
        let two = Build { emi: emi::Build { cy: 1.1e-9, ..b.emi.clone() }, second: Some(Second { l_dm: 330e-6, l_cm: 10e-3, ..Second::default() }), ..b.clone() };
        for f in [195e3, 1.3e6, 12e6] {
            assert!(dm_transfer(&two, f).abs() < dm_transfer(&b, f).abs() / 3.0, "dm {f}");
            assert!(cm_transfer(&two, f).abs() < cm_transfer(&b, f).abs(), "cm {f}");
        }
        let srcs: Vec<Sources> = [s.vac_min, s.vac_max].iter().map(|&v| sources(&s, l, v, 20e-9, emi::F_MAX)).collect();
        let g1 = suggest(&srcs, &Build::default());
        let half = Build { emi: emi::Build { cy: 1.1e-9, ..Build::default().emi }, second: Some(Second::default()), ..Build::default() };
        let g2 = suggest(&srcs, &half);
        assert!(g1.met && g2.met);
        assert!(g2.l_cm < g1.l_cm / 3.0 && g2.l_dm <= g1.l_dm, "{g1:?} {g2:?}");
        assert!((leakage(&half, 265.0) - leakage(&Build::default(), 265.0)).abs() < 1e-12, "same leakage");
        // A second stage without Y capacitors resonates its choke with the drain capacitance: worse than one stage.
        let bare = Build { second: Some(Second { cy: 0.0, ..Second::default() }), ..Build::default() }.with_l(330e-6, 10e-3);
        assert!(cm_transfer(&bare, 195e3).abs() > cm_transfer(&Build::default().with_l(330e-6, 10e-3), 195e3).abs());
        // The Y capacitors of both stages add to the leakage.
        let y2 = Build { second: Some(Second { cy: 1e-9, ..Second::default() }), ..Build::default() };
        assert!((leakage(&y2, 230.0) - 230.0 * 2.0 * PI * 60.0 * 3.2e-9).abs() < 1e-12);
    }

    #[test]
    fn limits_are_the_mains_port() {
        assert_eq!(limits(Class::B, 1e6), Some((56.0, 46.0)));
    }

    /// The suggested filter meets the margin at both corners; no filter does not.
    #[test]
    fn suggestion_meets_the_margin() {
        let s = spec();
        let l = suggest_l(&s);
        let b = Build::default();
        let corners: Vec<(f64, Sources)> = [s.vac_min, s.vac_max].iter().map(|&v| (v, sources(&s, l, v, 20e-9, emi::F_MAX))).collect();
        let srcs: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
        let g = suggest(&srcs, &b);
        assert!(g.met, "{g:?}");
        let t = b.with_l(g.l_dm, g.l_cm);
        for c in &srcs {
            let (_, over) = worst(&spectrum(c, &t), t.emi.class, |l| l.total).unwrap();
            assert!(over <= -t.emi.margin + 1e-9, "{over}");
        }
        assert!(check(&corners, &t, s.vac_max).is_empty(), "{:?}", check(&corners, &t, s.vac_max));
        let none = Build { emi: emi::Build { cx: 0.0, cy: 0.0, ..b.emi.clone() }, c_hf: 0.0, ..b };
        assert!(matches!(check(&corners, &none, s.vac_max).first(), Some(emi::Problem::Emission { .. })));
    }
}
