// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the input filter (tab 8, design note `design/flyback_emi.md`). Every switching
//! harmonic up to 30 MHz, as a standard LISN (50 Ω ∥ 50 µH per line) would see it:
//!
//! - Differential mode (DM): the primary (FET) current's harmonics, shared between the bulk capacitor bank
//!   (with an optional R-C damping branch) and the line through the DM inductance and the X capacitor.
//! - Common mode (CM): the drain voltage's harmonics driving a parasitic capacitance to earth (heatsink,
//!   transformer); the current returns through the Y capacitors or through the CM choke and the LISN.
//! - Edges: the ideal waveforms have steps; the harmonics are cut by the switching time's envelope
//!   min(1, 1/(π·f·t_edge)) (an upper bound of the trapezoid's spectrum).
//!
//! Total per line = |DM| + |CM| (phases unknown: the worse case), against the CISPR 32 / EN 55032 limits.
//! Filter stability (Middlebrook): the filter's output impedance against the converter's negative input
//! resistance V²/P.

use std::f64::consts::PI;

use crate::capacitors::{harmonics, CapPart, Cx};
use crate::flyback::OperatingPoint;
use crate::waveform::waveforms;

/// LISN per line (CISPR 16 network above 150 kHz): 50 µH in parallel with the 50 Ω receiver.
pub const LISN_L: f64 = 50e-6;
pub const LISN_R: f64 = 50.0;
/// Conducted band (Hz).
pub const F_MIN: f64 = 150e3;
pub const F_MAX: f64 = 30e6;
/// Line frequency for the earth leakage (Hz, the higher mains frequency).
pub const F_LINE_LEAKAGE: f64 = 60.0;

/// Emission class (EN 55032 / CISPR 32, AC mains port).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Industrial / commercial.
    A,
    /// Residential (the stricter one).
    B,
}

/// Quasi-peak and average limits (dBµV) at `f`; `None` outside 150 kHz-30 MHz. Class B falls linearly with
/// log f from 150 to 500 kHz. (CONSISTENT: the published CISPR 32 table.)
pub fn limits(class: Class, f: f64) -> Option<(f64, f64)> {
    if !(F_MIN..=F_MAX).contains(&f) {
        return None;
    }
    Some(match class {
        Class::A if f < 500e3 => (79.0, 66.0),
        Class::A => (73.0, 60.0),
        Class::B if f < 500e3 => {
            let x = (f / F_MIN).log10() / (500e3 / F_MIN).log10();
            (66.0 - 10.0 * x, 56.0 - 10.0 * x)
        }
        Class::B if f <= 5e6 => (56.0, 46.0),
        Class::B => (60.0, 50.0),
    })
}

/// The input filter and the parasitics. Suggested by [`suggest`]: l_dm, l_cm, and the damping when needed.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub class: Class,
    /// Margin below the average limit the suggestions aim for (dB).
    pub margin: f64,
    /// X capacitor across the line (F) and its ESR (Ω); 0 = none.
    pub cx: f64,
    pub cx_esr: f64,
    /// DM inductance in the loop (H; both lines together, the CM choke's leakage included) and its resistance.
    pub l_dm: f64,
    pub l_dm_dcr: f64,
    /// CM choke inductance (H).
    pub l_cm: f64,
    /// Each Y capacitor, line to earth (F); two of them. 0 = none.
    pub cy: f64,
    /// Parasitic capacitance from the drain to earth (F): heatsink, transformer, layout.
    pub c_par: f64,
    /// Damping branch across the bulk capacitors: R (Ω) in series with C (F); 0 = none.
    pub rd: f64,
    pub cd: f64,
    /// Earth leakage limit (A), from the safety standard that applies.
    pub leakage_max: f64,
}

impl Default for Build {
    /// Starting values (GUESS: common parts; 10 pF from the drain to earth with the heatsink on the primary return).
    fn default() -> Self {
        Build {
            class: Class::B,
            margin: 6.0,
            cx: 220e-9,
            cx_esr: 0.02,
            l_dm: 0.0,
            l_dm_dcr: 0.05,
            l_cm: 0.0,
            cy: 2.2e-9,
            c_par: 10e-12,
            rd: 0.0,
            cd: 0.0,
            leakage_max: 0.25e-3,
        }
    }
}

/// Noise sources at one operating point: harmonic frequencies, DM current (A RMS) and drain voltage (V RMS),
/// edges included.
#[derive(Debug, Clone, PartialEq)]
pub struct Sources {
    pub f: Vec<f64>,
    pub i_dm: Vec<f64>,
    pub v_cm: Vec<f64>,
}

/// Harmonics of the operating point up to `f_max`; `t_edge`: switching transition time (s; 0 = ideal steps).
pub fn sources(op: &OperatingPoint, fsw: f64, t_edge: f64, f_max: f64) -> Sources {
    let period = 1.0 / fsw;
    let w = waveforms(op, 1);
    let n = (f_max / fsw).floor().max(1.0) as usize;
    let edge = |f: f64| if t_edge > 0.0 { (1.0 / (PI * f * t_edge)).min(1.0) } else { 1.0 };
    let f: Vec<f64> = (1..=n).map(|k| k as f64 * fsw).collect();
    // RMS of harmonic k = √2·|c_k| (two-sided coefficients).
    let rms = |c: Vec<Cx>| -> Vec<f64> { c.iter().zip(&f).map(|(c, &f)| 2f64.sqrt() * c.abs() * edge(f)).collect() };
    Sources { i_dm: rms(harmonics(&w.primary, period, n)), v_cm: rms(harmonics(&w.v_ds, period, n)), f }
}

fn jw(f: f64) -> f64 {
    2.0 * PI * f
}

/// LISN impedance per line.
pub fn z_lisn(f: f64) -> Cx {
    z_lisn_l(f, LISN_L)
}

/// LISN impedance per line with inductance `l` (50 µH CISPR 16 mains, 5 µH CISPR 25 automotive) ∥ 50 Ω.
pub fn z_lisn_l(f: f64, l: f64) -> Cx {
    let zl = Cx::new(0.0, jw(f) * l);
    zl.scale(LISN_R).div(zl.add(Cx::new(LISN_R, 0.0)))
}

fn par(a: Cx, b: Cx) -> Cx {
    a.mul(b).div(a.add(b))
}

fn cap(c: f64, esr: f64, f: f64) -> Cx {
    Cx::new(esr, -1.0 / (jw(f) * c))
}

/// ESR of a bulk part at `f`: the line-frequency value up to 120 Hz, the switching-frequency value from 10 kHz,
/// log-linear in between (electrolytic ESR falls smoothly with frequency).
fn esr_at(p: &CapPart, f: f64) -> f64 {
    if p.esr_lf <= 0.0 {
        return p.esr;
    }
    let x = ((f / 120.0).log10() / (10e3f64 / 120.0).log10()).clamp(0.0, 1.0);
    p.esr_lf * (p.esr / p.esr_lf).powf(x)
}

/// Bulk bank (with the damping branch) at `f`.
pub fn z_bulk(bulk: &[CapPart], b: &Build, f: f64) -> Cx {
    let y = bulk
        .iter()
        .map(|p| Cx::new(esr_at(p, f), jw(f) * p.esl - 1.0 / (jw(f) * p.c)).scale(1.0 / p.count.max(1) as f64).inv())
        .fold(Cx::new(0.0, 0.0), Cx::add);
    let y = if b.rd > 0.0 && b.cd > 0.0 { y.add(cap(b.cd, b.rd, f).inv()) } else { y };
    y.inv()
}

/// One harmonic at the receiver, per line (dBµV): DM, CM and the total |DM| + |CM|.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub f: f64,
    pub dm: f64,
    pub cm: f64,
    pub total: f64,
}

pub fn dbuv(v: f64) -> f64 {
    20.0 * (v.max(1e-12) / 1e-6).log10()
}

/// DM transfer: receiver volts (one line) per ampere of primary-current harmonic.
pub fn dm_transfer(bulk: &[CapPart], b: &Build, f: f64) -> Cx {
    dm_transfer_l(bulk, b, f, LISN_L)
}

/// [`dm_transfer`] with LISN inductance `lisn_l`.
pub fn dm_transfer_l(bulk: &[CapPart], b: &Build, f: f64, lisn_l: f64) -> Cx {
    let zl = z_lisn_l(f, lisn_l);
    let za = z_bulk(bulk, b, f);
    let zind = Cx::new(b.l_dm_dcr, jw(f) * b.l_dm);
    let loop_lisn = zl.scale(2.0);
    let zb = if b.cx > 0.0 { par(cap(b.cx, b.cx_esr, f), loop_lisn) } else { loop_lisn };
    let i_branch = za.div(za.add(zind).add(zb));
    let i_lisn = if b.cx > 0.0 {
        let zc = cap(b.cx, b.cx_esr, f);
        i_branch.mul(zc).div(zc.add(loop_lisn))
    } else {
        i_branch
    };
    i_lisn.mul(zl)
}

/// CM transfer: receiver volts (one line) per volt of drain-voltage harmonic.
pub fn cm_transfer(b: &Build, f: f64) -> Cx {
    cm_transfer_l(b, f, LISN_L)
}

/// [`cm_transfer`] with LISN inductance `lisn_l`.
pub fn cm_transfer_l(b: &Build, f: f64, lisn_l: f64) -> Cx {
    if b.c_par <= 0.0 {
        return Cx::new(0.0, 0.0);
    }
    let zl2 = z_lisn_l(f, lisn_l).scale(0.5);
    let zp = cap(b.c_par, 0.0, f);
    let lisn_path = zl2.add(Cx::new(0.0, jw(f) * b.l_cm));
    let (zret, share) = if b.cy > 0.0 {
        let zy = cap(2.0 * b.cy, 0.0, f);
        (par(zy, lisn_path), zy.div(zy.add(lisn_path)))
    } else {
        (lisn_path, Cx::ONE)
    };
    // Current into earth, the LISN's share of it, half per line through 50 Ω ∥ 50 µH = that share × Z_LISN/2.
    Cx::ONE.div(zp.add(zret)).mul(share).mul(zl2)
}

pub fn spectrum(src: &Sources, bulk: &[CapPart], b: &Build) -> Vec<Line> {
    src.f
        .iter()
        .zip(src.i_dm.iter().zip(&src.v_cm))
        .map(|(&f, (&i, &v))| {
            let dm = i * dm_transfer(bulk, b, f).abs();
            let cm = v * cm_transfer(b, f).abs();
            Line { f, dm: dbuv(dm), cm: dbuv(cm), total: dbuv(dm + cm) }
        })
        .collect()
}

/// The harmonic closest to (or furthest over) the average limit: (line, total − limit).
pub fn worst(lines: &[Line], class: Class, sel: fn(&Line) -> f64) -> Option<(Line, f64)> {
    lines
        .iter()
        .filter_map(|l| limits(class, l.f).map(|(_, avg)| (*l, sel(l) - avg)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Filter output impedance seen by the converter at the bulk node: (L + X cap ∥ line) ∥ bulk bank.
pub fn z_filter_out(bulk: &[CapPart], b: &Build, f: f64) -> Cx {
    z_filter_out_l(bulk, b, f, LISN_L)
}

/// [`z_filter_out`] with LISN inductance `lisn_l`.
pub fn z_filter_out_l(bulk: &[CapPart], b: &Build, f: f64, lisn_l: f64) -> Cx {
    let loop_lisn = z_lisn_l(f, lisn_l).scale(2.0);
    let zb = if b.cx > 0.0 { par(cap(b.cx, b.cx_esr, f), loop_lisn) } else { loop_lisn };
    par(Cx::new(b.l_dm_dcr, jw(f) * b.l_dm).add(zb), z_bulk(bulk, b, f))
}

/// Converter input resistance magnitude V²/P (it is negative below the loop crossover).
pub fn r_in(v_in: f64, p_in: f64) -> f64 {
    v_in * v_in / p_in.max(1e-9)
}

/// Sweep for the stability check (Hz).
pub const Z_SWEEP: (f64, f64, usize) = (10.0, 1e6, 300);

/// Largest |Z_out| / R_in over the sweep and where (the check wants it below 1/2, 6 dB).
pub fn interaction(bulk: &[CapPart], b: &Build, r_in: f64) -> (f64, f64) {
    let (lo, hi, n) = Z_SWEEP;
    (0..n)
        .map(|i| lo * (hi / lo).powf(i as f64 / (n - 1) as f64))
        .map(|f| (z_filter_out(bulk, b, f).abs() / r_in, f))
        .fold((0.0, lo), |a, x| if x.0 > a.0 { x } else { a })
}

/// Earth leakage through one Y capacitor at the highest line voltage (A RMS).
pub fn leakage(b: &Build, vac_max: f64) -> f64 {
    vac_max * jw(F_LINE_LEAKAGE) * b.cy
}

/// 0 (no filter needed), then E12 from 1 µH to 100 mH.
fn ladder() -> Vec<f64> {
    let e12 = [1.0, 1.2, 1.5, 1.8, 2.2, 2.7, 3.3, 3.9, 4.7, 5.6, 6.8, 8.2];
    std::iter::once(0.0).chain((-6..-1).flat_map(|d| e12.iter().map(move |m| m * 10f64.powi(d)))).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub l_dm: f64,
    pub l_cm: f64,
    pub rd: f64,
    pub cd: f64,
    /// Whether the margin was reached within the ladder.
    pub met: bool,
}

/// The smallest DM and CM inductances (E12) that bring every harmonic's total `margin` dB below the average
/// limit at every corner (`corners`: the sources at Vin min and max, full load): step up whichever of DM and
/// CM is the larger part at the worst harmonic. Then, if the filter's output impedance comes within 6 dB of
/// the converter's input resistance `r_in`, an R-C damping branch across the bulk capacitors: C_d = the bulk
/// capacitance, R_d = 1.45·√(L/C) (Erickson's optimum for C_d = C).
pub fn suggest(corners: &[Sources], bulk: &[CapPart], b: &Build, r_in: f64) -> Suggestion {
    let lad = ladder();
    let (mut i_dm, mut i_cm) = (0usize, 0usize);
    let mut t = Build { rd: 0.0, cd: 0.0, ..b.clone() };
    let mut met = false;
    for _ in 0..(2 * lad.len()) {
        (t.l_dm, t.l_cm) = (lad[i_dm], lad[i_cm]);
        let worst_line = corners.iter().filter_map(|s| worst(&spectrum(s, bulk, &t), t.class, |l| l.total)).max_by(|a, b| a.1.total_cmp(&b.1));
        match worst_line {
            Some((l, over)) if over > -t.margin => {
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
    let c_bulk: f64 = bulk.iter().map(|p| p.c * p.count as f64).sum();
    let (mut rd, mut cd) = (0.0, 0.0);
    if interaction(bulk, &t, r_in).0 > 0.5 && c_bulk > 0.0 {
        cd = c_bulk;
        rd = 1.45 * (t.l_dm / c_bulk).sqrt();
    }
    Suggestion { l_dm: t.l_dm, l_cm: t.l_cm, rd, cd, met }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Total above the average limit at a corner (worst harmonic).
    Emission { vin: f64, f: f64, v: f64, limit: f64 },
    /// Filter output impedance within 6 dB of the converter's input resistance (oscillation risk).
    Interaction { f: f64, z_out: f64, r_in: f64 },
    EarthLeakage { i: f64, limit: f64 },
}

/// `corners`: (Vin, sources) at Vin min and max, full load; `r_in`: converter input resistance at Vin min,
/// full load; `vac_max`: highest line voltage (V RMS).
pub fn check(corners: &[(f64, Sources)], bulk: &[CapPart], b: &Build, r_in: f64, vac_max: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    for (vin, s) in corners {
        if let Some((l, over)) = worst(&spectrum(s, bulk, b), b.class, |l| l.total).filter(|w| w.1 > 0.0) {
            v.push(Problem::Emission { vin: *vin, f: l.f, v: l.total, limit: l.total - over });
        }
    }
    let (ratio, f) = interaction(bulk, b, r_in);
    if ratio > 0.5 {
        v.push(Problem::Interaction { f, z_out: ratio * r_in, r_in });
    }
    let i = leakage(b, vac_max);
    if i > b.leakage_max {
        v.push(Problem::EarthLeakage { i, limit: b.leakage_max });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{operate, suggest as stage_suggest, Mode, Output, Spec};

    fn spec() -> Spec {
        Spec {
            vin_min: 100.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }], main: 0, extra: None,
        }
    }

    fn bulk() -> Vec<CapPart> {
        vec![CapPart { name: "E".into(), count: 1, c: 100e-6, esr: 0.2, esr_lf: 0.8, esl: 20e-9, bias: Default::default(), i_rms_max: 0.0 }]
    }

    #[test]
    fn class_b_limits() {
        assert_eq!(limits(Class::B, 150e3), Some((66.0, 56.0)));
        let (qp, avg) = limits(Class::B, 500e3 - 1.0).unwrap();
        assert!((qp - 56.0).abs() < 1e-4 && (avg - 46.0).abs() < 1e-4);
        assert_eq!(limits(Class::B, 1e6), Some((56.0, 46.0)));
        assert_eq!(limits(Class::B, 10e6), Some((60.0, 50.0)));
        assert_eq!(limits(Class::A, 1e6), Some((73.0, 60.0)));
        assert!(limits(Class::B, 100e3).is_none() && limits(Class::B, 31e6).is_none());
    }

    #[test]
    fn harmonics_of_the_drain_voltage_square_wave() {
        // A square-ish drain voltage: harmonic k of a 0/V pulse of duty D has RMS √2·V·|sin(πkD)|/(πk).
        let s = spec();
        let d = stage_suggest(&s);
        let op = operate(&s, &d, 200.0, 1.0);
        let src = sources(&op, s.fsw, 0.0, 1e6);
        let v_off = op.v_fet_max;
        let duty_off = op.t_off / (op.t_on + op.t_off + op.t_zero);
        for (k, v) in src.v_cm.iter().enumerate().take(5) {
            let k = (k + 1) as f64;
            // In CCM the drain sits at V_off for the off-time (the rest at 0).
            let hand = 2f64.sqrt() * v_off * (PI * k * duty_off).sin().abs() / (PI * k);
            assert!((v - hand).abs() < 1e-9 * v_off, "k {k}: {v} vs {hand}");
        }
    }

    #[test]
    fn transfers_without_filter_by_hand() {
        let b = Build { cx: 0.0, l_dm: 0.0, l_dm_dcr: 0.0, l_cm: 0.0, cy: 0.0, ..Build::default() };
        // DM: the source current splits between the bulk and the LISN loop (2·Z_LISN); one line reads I·Z_LISN.
        let f = 1e6;
        let (za, zl) = (z_bulk(&bulk(), &b, f), z_lisn(f));
        let hand = za.div(za.add(zl.scale(2.0))).mul(zl);
        assert!((dm_transfer(&bulk(), &b, f).abs() - hand.abs()).abs() < 1e-12);
        // CM: all current through the LISN (two lines in parallel), half per line.
        let zp = Cx::new(0.0, -1.0 / (jw(f) * b.c_par));
        let hand = Cx::ONE.div(zp.add(zl.scale(0.5))).mul(zl.scale(0.5));
        assert!((cm_transfer(&b, f).abs() - hand.abs()).abs() < 1e-15);
        // A filter only lowers both.
        let fil = Build { l_dm: 100e-6, l_cm: 5e-3, ..Build::default() };
        assert!(dm_transfer(&bulk(), &fil, f).abs() < dm_transfer(&bulk(), &b, f).abs() / 100.0);
        assert!(cm_transfer(&fil, f).abs() < cm_transfer(&b, f).abs() / 100.0);
    }

    #[test]
    fn suggestion_meets_the_margin() {
        let s = spec();
        let d = stage_suggest(&s);
        let corners: Vec<Sources> = [s.vin_min, s.vin_max].iter().map(|&v| sources(&operate(&s, &d, v, 1.0), s.fsw, 30e-9, F_MAX)).collect();
        let b = Build::default();
        let r = r_in(s.vin_min, 55.0);
        let g = suggest(&corners, &bulk(), &b, r);
        assert!(g.met, "{g:?}");
        let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, rd: g.rd, cd: g.cd, ..b.clone() };
        for c in &corners {
            let (_, over) = worst(&spectrum(c, &bulk(), &t), t.class, |l| l.total).unwrap();
            assert!(over <= -t.margin, "{over}");
        }
        let with: Vec<(f64, Sources)> = [s.vin_min, s.vin_max].into_iter().zip(corners).collect();
        assert!(check(&with, &bulk(), &t, r, 265.0).is_empty(), "{:?}", check(&with, &bulk(), &t, r, 265.0));
        // Without any filter the total is far above the limit.
        let none = Build { cx: 0.0, cy: 0.0, ..b };
        assert!(matches!(check(&with, &bulk(), &none, r, 265.0).first(), Some(Problem::Emission { .. })));
    }
}
