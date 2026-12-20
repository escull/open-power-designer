// SPDX-License-Identifier: GPL-3.0-or-later
//! Conducted emissions and the DC input filter of the non-isolated stages (slice 2, tab 8). Same circuit and maths
//! as the flyback's tab 8 (`emi.rs`, design note `design/flyback_emi.md`): line-side capacitor, DM inductance, the
//! converter's input bank (tab 5) with an optional R-C damping branch, a CM choke and Y capacitors to chassis, two
//! LISNs; only the sources and the standards differ. Design note `design/ni_emi.md` (assumptions E1-E10).
//!
//! - DM source: the harmonics of the current the stage draws from its input (switch current for the buck and the
//!   inverting stage, inductor current for the boost), from the tab 5 trace.
//! - CM source: the switch node's voltage harmonics into a parasitic capacitance to chassis (heatsink, layout).
//! - Edges: harmonics cut by min(1, 1/(π·f·t_edge)), t_edge the tab 4 switching time.
//! - Standards: CISPR 32 (class A / B, 50 µH LISN, 150 kHz-30 MHz) or CISPR 25 (class 1-5, 5 µH LISN, its bands up
//!   to 108 MHz). Total per line |DM| + |CM| against the average limit.

use std::f64::consts::PI;

use crate::capacitors::{harmonics, CapPart};
use crate::emi::{self, dbuv, Class, Sources};
use crate::ni_capacitors::traces;
use crate::nonisolated::{Point, Spec};
use crate::topology::Topology;
use crate::waveform::Trace;

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standard {
    /// CISPR 32 / EN 55032 (multimedia equipment; the mains-port limits, used here for a DC-DC inside such
    /// equipment), class A or B.
    Cispr32(Class),
    /// CISPR 25 (vehicles), voltage method, class 1 (loosest) to 5 (strictest).
    Cispr25(u8),
}

impl Standard {
    pub fn name(self) -> String {
        match self {
            Standard::Cispr32(Class::A) => "CISPR 32 class A".into(),
            Standard::Cispr32(Class::B) => "CISPR 32 class B".into(),
            Standard::Cispr25(c) => format!("CISPR 25 class {c}"),
        }
    }

    /// LISN inductance (H): 50 µH (CISPR 16-1-2) or 5 µH (CISPR 25 artificial network).
    pub fn lisn_l(self) -> f64 {
        match self {
            Standard::Cispr32(_) => emi::LISN_L,
            Standard::Cispr25(_) => 5e-6,
        }
    }

    /// Highest frequency with a limit (Hz).
    pub fn f_max(self) -> f64 {
        match self {
            Standard::Cispr32(_) => emi::F_MAX,
            Standard::Cispr25(_) => 108e6,
        }
    }
}

/// CISPR 25 voltage-method bands: (f_lo, f_hi, quasi-peak and average limits of class 5 in dBµV, step per class).
/// Class c limit = class 5 + (5 − c)·step. E2: GUESS, written from memory of CISPR 25 (2016) table 5 for the
/// broadcast bands below 108 MHz; check against your copy of the standard.
pub const CISPR25_BANDS: [(f64, f64, f64, f64, f64); 7] = [
    (0.15e6, 0.30e6, 57.0, 50.0, 10.0),
    (0.53e6, 1.80e6, 41.0, 34.0, 8.0),
    (5.9e6, 6.2e6, 40.0, 33.0, 6.0),
    (26e6, 28e6, 31.0, 24.0, 6.0),
    (30e6, 54e6, 31.0, 24.0, 6.0),
    (68e6, 87e6, 25.0, 18.0, 6.0),
    (76e6, 108e6, 25.0, 18.0, 6.0),
];

/// Quasi-peak and average limits (dBµV) at `f`; `None` where the standard sets none.
pub fn limits(std: Standard, f: f64) -> Option<(f64, f64)> {
    match std {
        Standard::Cispr32(c) => emi::limits(c, f),
        Standard::Cispr25(class) => {
            let k = 5.0 - (class.clamp(1, 5) as f64);
            CISPR25_BANDS
                .iter()
                .filter(|b| f >= b.0 && f <= b.1)
                .map(|b| (b.2 + k * b.4, b.3 + k * b.4))
                .reduce(|a, b| if b.1 < a.1 { b } else { a })
        }
    }
}

/// The DC input filter and the parasitics. Suggested by [`suggest`]: l_dm, l_cm and the damping branch.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub standard: Standard,
    /// Margin below the average limit the suggestions aim for (dB).
    pub margin: f64,
    /// Line-side filter capacitor (F) and its ESR (Ω); 0 = none.
    pub c_line: f64,
    pub c_line_esr: f64,
    /// DM inductance (H; both lines together) and its resistance (Ω).
    pub l_dm: f64,
    pub l_dm_dcr: f64,
    /// CM choke (H) and each Y capacitor, line to chassis (F); 0 = none.
    pub l_cm: f64,
    pub cy: f64,
    /// Parasitic capacitance from the switch node to chassis (F).
    pub c_par: f64,
    /// Damping branch across the input bank: R (Ω) in series with C (F); 0 = none.
    pub rd: f64,
    pub cd: f64,
    /// Whether the filter above is fitted (E11): false = the input bank alone (some designs need no filter); the
    /// values are kept for when it is switched back on.
    #[cfg_attr(feature = "serde", serde(default = "fitted_default"))]
    pub filter: bool,
}

#[cfg(feature = "serde")]
fn fitted_default() -> bool {
    true
}

impl Default for Build {
    /// E8 (GUESS): CISPR 32 class B, 6 dB margin, a 1 µF ceramic on the line side, no inductors yet, 5 pF from the
    /// switch node to chassis, no Y capacitors.
    fn default() -> Self {
        Build {
            standard: Standard::Cispr32(Class::B),
            margin: 6.0,
            c_line: 1e-6,
            c_line_esr: 0.01,
            l_dm: 0.0,
            l_dm_dcr: 0.02,
            l_cm: 0.0,
            cy: 0.0,
            c_par: 5e-12,
            rd: 0.0,
            cd: 0.0,
            filter: true,
        }
    }
}

impl Build {
    /// The filter as fitted: without one (E11) every filter part is 0 (the switch node's capacitance stays: it is a
    /// parasitic, not a part).
    pub fn fitted(&self) -> Build {
        if self.filter {
            self.clone()
        } else {
            Build { c_line: 0.0, l_dm: 0.0, l_cm: 0.0, cy: 0.0, rd: 0.0, cd: 0.0, ..self.clone() }
        }
    }

    /// The same filter (as fitted) in the flyback model's terms (its transfer functions are shared).
    fn as_emi(&self) -> emi::Build {
        let f = self.fitted();
        let s = &f;
        emi::Build {
            class: Class::B,
            margin: s.margin,
            cx: s.c_line,
            cx_esr: s.c_line_esr,
            l_dm: s.l_dm,
            l_dm_dcr: s.l_dm_dcr,
            l_cm: s.l_cm,
            cy: s.cy,
            c_par: s.c_par,
            rd: s.rd,
            cd: s.cd,
            leakage_max: 0.0,
        }
    }
}

/// The switch node's voltage over one period (E4): buck Vin / −Vf / Vout (DCM idle), boost 0 / Vout + Vf / Vin,
/// inverting Vin / −(Vout + Vf) / 0. (The synchronous buck's low-side FET: 0 instead of −Vf.)
pub fn switch_node(spec: &Spec, p: &Point) -> Trace {
    let t = 1.0 / spec.fsw;
    let vf = if spec.topology == Topology::SyncBuck { 0.0 } else { spec.vf };
    let (on, off, idle) = match spec.topology {
        Topology::Buck | Topology::SyncBuck => (p.vin, -vf, spec.vout),
        Topology::Boost => (0.0, spec.vout + vf, p.vin),
        _ => (p.vin, -(spec.vout + vf), 0.0),
    };
    let (a, b) = (p.t_on, p.t_on + p.t_off);
    let mut tr = vec![[0.0, on], [a, on], [a, off], [b, off]];
    if p.t_zero > 0.0 {
        tr.extend([[b, idle], [t, idle]]);
    } else {
        tr.push([t, off]);
    }
    tr
}

/// Harmonics of the stage at `p` up to the standard's top frequency: DM input current and switch-node voltage
/// (RMS), cut by the edge envelope.
pub fn sources(spec: &Spec, p: &Point, t_edge: f64, f_max: f64) -> Sources {
    let period = 1.0 / spec.fsw;
    let n = (f_max / spec.fsw).floor().max(1.0) as usize;
    let edge = |f: f64| if t_edge > 0.0 { (1.0 / (PI * f * t_edge)).min(1.0) } else { 1.0 };
    let f: Vec<f64> = (1..=n).map(|k| k as f64 * spec.fsw).collect();
    let rms = |c: Vec<crate::capacitors::Cx>| -> Vec<f64> { c.iter().zip(&f).map(|(c, &f)| 2f64.sqrt() * c.abs() * edge(f)).collect() };
    let (input, _) = traces(spec, p);
    Sources { i_dm: rms(harmonics(&input, period, n)), v_cm: rms(harmonics(&switch_node(spec, p), period, n)), f }
}

/// One harmonic at the receiver (dBµV per line).
pub use crate::emi::Line;

pub fn spectrum(src: &Sources, bank: &[CapPart], b: &Build) -> Vec<Line> {
    let (e, l) = (b.as_emi(), b.standard.lisn_l());
    src.f
        .iter()
        .zip(src.i_dm.iter().zip(&src.v_cm))
        .map(|(&f, (&i, &v))| {
            let dm = i * emi::dm_transfer_l(bank, &e, f, l).abs();
            let cm = v * emi::cm_transfer_l(&e, f, l).abs();
            Line { f, dm: dbuv(dm), cm: dbuv(cm), total: dbuv(dm + cm) }
        })
        .collect()
}

/// The harmonic closest to (or furthest over) the average limit: (line, value − limit).
pub fn worst(lines: &[Line], std: Standard, sel: fn(&Line) -> f64) -> Option<(Line, f64)> {
    lines.iter().filter_map(|l| limits(std, l.f).map(|(_, avg)| (*l, sel(l) - avg))).max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Largest |Z_out| / R_in of the filter seen from the converter over 10 Hz-1 MHz, and where (Middlebrook: below
/// 1/2, 6 dB).
pub fn interaction(bank: &[CapPart], b: &Build, r_in: f64) -> (f64, f64) {
    let (e, l) = (b.as_emi(), b.standard.lisn_l());
    let (lo, hi, n) = emi::Z_SWEEP;
    (0..n)
        .map(|i| lo * (hi / lo).powf(i as f64 / (n - 1) as f64))
        .map(|f| (emi::z_filter_out_l(bank, &e, f, l).abs() / r_in, f))
        .fold((0.0, lo), |a, x| if x.0 > a.0 { x } else { a })
}

/// Filter output impedance magnitude at `f` (Ω), for the plot.
pub fn z_out(bank: &[CapPart], b: &Build, f: f64) -> f64 {
    emi::z_filter_out_l(bank, &b.as_emi(), f, b.standard.lisn_l()).abs()
}

/// Filter output impedance at `f` (Ω, complex): the loop check against a stage's input admittance.
pub fn z_out_cx(bank: &[CapPart], b: &Build, f: f64) -> crate::capacitors::Cx {
    emi::z_filter_out_l(bank, &b.as_emi(), f, b.standard.lisn_l())
}

/// The inductance of the source behind the filter in the loop models (H): a stiff source, as the closed-loop LTspice
/// files have it (10 nH per line). The CISPR LISN's 50 µH is the emission test's, not a supply's.
pub const LOOP_SOURCE_L: f64 = 10e-9;

/// The impedance the converter's input bus sees looking back into the filter and the bulk bank, with a stiff source
/// behind the filter (Ω, complex): the loop models' source impedance (`design/forward_control.md` G13).
pub fn z_bus(bank: &[CapPart], b: &Build, f: f64) -> crate::capacitors::Cx {
    emi::z_filter_out_l(bank, &b.as_emi(), f, LOOP_SOURCE_L)
}

/// 0, then E12 from 100 nH to 8.2 mH.
fn ladder() -> Vec<f64> {
    let e12 = [1.0, 1.2, 1.5, 1.8, 2.2, 2.7, 3.3, 3.9, 4.7, 5.6, 6.8, 8.2];
    std::iter::once(0.0).chain((-7..-2).flat_map(|d| e12.iter().map(move |m| m * 10f64.powi(d)))).collect()
}

/// Y capacitor the suggestion fits (each, line to chassis) when common mode needs one (E9, GUESS: a common value).
pub const CY_SUGGEST: f64 = 4.7e-9;

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub l_dm: f64,
    pub l_cm: f64,
    pub cy: f64,
    pub rd: f64,
    pub cd: f64,
    /// Whether the margin was reached within the ladder, and the damping ratio n = C_d / C used.
    pub met: bool,
    pub n: Option<f64>,
    /// False when even the largest damping branch (n = 32) leaves the filter within 6 dB of R_in: the suggestion
    /// is then the best it can do, not a fix (found in the Boost walk-through 2026-11-10: 9 V in, 36 W, R_in 2.2 ohm,
    /// 5.7 dB with the maximum branch, while the tab said "suggestion").
    pub damped: bool,
}

/// The smallest DM and CM inductances (0 or E12) that bring every harmonic's total `margin` dB below the average
/// limit at every corner, stepping up whichever of DM and CM is larger at the worst harmonic (as the flyback).
/// Common mode first gets Y capacitors ([`CY_SUGGEST`]) if there are none: a choke alone resonates with the
/// switch-node capacitance (only the LISN damps it) and makes the peak worse (E9).
/// Then, if the filter comes within 6 dB of R_in, an R-C damping branch across the input bank with the smallest n
/// = C_d/C of 1, 2, 4, 8, 16, 32 that clears it, at Erickson's optimum R_d = R0·√((2 + n)(4 + 3n)/(2n²(4 + n))),
/// R0 = √(L/C) (Fundamentals of Power Electronics, §10.4). Always for a fitted filter: without one (E11) it shows
/// what one would need.
pub fn suggest(corners: &[Sources], bank: &[CapPart], b: &Build, r_in: f64) -> Suggestion {
    let lad = ladder();
    let (mut i_dm, mut i_cm) = (0usize, 0usize);
    let mut t = Build { rd: 0.0, cd: 0.0, filter: true, ..b.clone() };
    let mut met = false;
    for _ in 0..(2 * lad.len()) {
        (t.l_dm, t.l_cm) = (lad[i_dm], lad[i_cm]);
        let w = corners.iter().filter_map(|s| worst(&spectrum(s, bank, &t), t.standard, |l| l.total)).max_by(|a, b| a.1.total_cmp(&b.1));
        match w {
            Some((l, over)) if over > -t.margin => {
                if (l.dm >= l.cm || t.c_par <= 0.0) && i_dm + 1 < lad.len() {
                    i_dm += 1;
                } else if t.cy <= 0.0 && t.c_par > 0.0 {
                    t.cy = CY_SUGGEST;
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
    let c: f64 = bank.iter().map(|p| p.c * p.count as f64).sum();
    let (mut rd, mut cd, mut used) = (0.0, 0.0, None);
    let mut damped = true;
    if t.l_dm > 0.0 && c > 0.0 && interaction(bank, &t, r_in).0 > 0.5 {
        damped = false;
        // The inductance in series with the bank is the DM inductor plus the two LISN inductors (the interaction check sees them, E12).
        let r0 = ((t.l_dm + 2.0 * t.standard.lisn_l()) / c).sqrt();
        for n in [1.0, 2.0, 4.0, 8.0, 16.0, 32.0] {
            let trial = Build { cd: n * c, rd: r0 * ((2.0 + n) * (4.0 + 3.0 * n) / (2.0 * n * n * (4.0 + n))).sqrt(), ..t.clone() };
            (rd, cd, used) = (trial.rd, trial.cd, Some(n));
            if interaction(bank, &trial, r_in).0 <= 0.5 {
                damped = true;
                break;
            }
        }
    }
    Suggestion { l_dm: t.l_dm, l_cm: t.l_cm, cy: t.cy, rd, cd, met, n: used, damped }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    Emission { vin: f64, f: f64, v: f64, limit: f64 },
    /// Filter output impedance within 6 dB of the converter's input resistance (oscillation risk).
    Interaction { f: f64, z_out: f64, r_in: f64 },
}

/// `corners`: (Vin, sources) at Vin min and max, full load; `r_in`: V²/P at Vin min, full load.
pub fn check(corners: &[(f64, Sources)], bank: &[CapPart], b: &Build, r_in: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    for (vin, s) in corners {
        if let Some((l, over)) = worst(&spectrum(s, bank, b), b.standard, |l| l.total).filter(|w| w.1 > 0.0) {
            v.push(Problem::Emission { vin: *vin, f: l.f, v: l.total, limit: l.total - over });
        }
    }
    let (ratio, f) = interaction(bank, b, r_in);
    if ratio > 0.5 {
        v.push(Problem::Interaction { f, z_out: ratio * r_in, r_in });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ni_capacitors;
    use crate::nonisolated::{operate, suggest_l};

    fn spec(topology: Topology, vin: (f64, f64), vout: f64, iout: f64) -> Spec {
        Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    /// Buck CCM switch node: a pulse from −Vf to Vin of duty D; harmonic k RMS = √2·(Vin + Vf)·|sin(πkD)|/(πk).
    #[test]
    fn switch_node_harmonics_by_hand() {
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        let src = sources(&s, &p, 0.0, 2e6);
        for (k, v) in src.v_cm.iter().enumerate().take(5) {
            let k = (k + 1) as f64;
            let hand = 2f64.sqrt() * 48.5 * (PI * k * p.duty).sin().abs() / (PI * k);
            assert!((v - hand).abs() < 1e-9 * 48.5, "k {k}: {v} vs {hand}");
        }
    }

    /// The boost draws a triangle from its input: far smaller DM harmonics than a buck's pulses at the same power.
    #[test]
    fn boost_input_is_quiet() {
        let b = spec(Topology::Buck, (36.0, 60.0), 24.0, 2.0);
        let bo = spec(Topology::Boost, (12.0, 20.0), 48.0, 1.0);
        let hb = sources(&b, &operate(&b, suggest_l(&b), 48.0, 1.0), 0.0, 1e6).i_dm[0];
        let hbo = sources(&bo, &operate(&bo, suggest_l(&bo), 16.0, 1.0), 0.0, 1e6).i_dm[0];
        assert!(hbo < hb / 3.0, "{hbo} vs {hb}");
    }

    #[test]
    fn cispr25_limits() {
        assert_eq!(limits(Standard::Cispr25(5), 0.2e6), Some((57.0, 50.0)));
        assert_eq!(limits(Standard::Cispr25(3), 1e6), Some((57.0, 50.0)));
        assert_eq!(limits(Standard::Cispr25(1), 100e6), Some((49.0, 42.0)));
        assert!(limits(Standard::Cispr25(5), 0.4e6).is_none() && limits(Standard::Cispr25(5), 3e6).is_none());
        // Overlapping bands take the stricter.
        assert_eq!(limits(Standard::Cispr25(5), 80e6), Some((25.0, 18.0)));
        assert_eq!(limits(Standard::Cispr32(Class::B), 1e6), Some((56.0, 46.0)));
    }

    /// For a buck, both standards: the suggested filter meets the margin and the Middlebrook check at both corners.
    #[test]
    fn suggestion_meets_the_margin() {
        let s = spec(Topology::Buck, (18.0, 36.0), 12.0, 4.0);
        let l = suggest_l(&s);
        let bank = ni_capacitors::Build::new(&s).input.parts;
        let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.9);
        for std in [Standard::Cispr32(Class::B), Standard::Cispr25(3)] {
            let b = Build { standard: std, ..Build::default() };
            let corners: Vec<(f64, Sources)> =
                [s.vin_min, s.vin_max].iter().map(|&v| (v, sources(&s, &operate(&s, l, v, 1.0), 10e-9, std.f_max()))).collect();
            let srcs: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
            let g = suggest(&srcs, &bank, &b, r_in);
            assert!(g.met, "{std:?}: {g:?}");
            let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..b.clone() };
            assert!(check(&corners, &bank, &t, r_in).is_empty(), "{std:?}: {:?} {g:?}", check(&corners, &bank, &t, r_in));
            // Without a filter (E11) the buck's pulsed input current is far over the limit: switching the fitted filter
            // off is the same as zeroing its parts, and the suggestion is still the filter's.
            let none = Build { filter: false, ..t.clone() };
            assert!(matches!(check(&corners, &bank, &none, r_in).first(), Some(Problem::Emission { .. })));
            let zeroed = Build { c_line: 0.0, l_dm: 0.0, l_cm: 0.0, cy: 0.0, rd: 0.0, cd: 0.0, ..t.clone() };
            assert_eq!(spectrum(&srcs[0], &bank, &none), spectrum(&srcs[0], &bank, &zeroed));
            assert_eq!(none.fitted(), Build { filter: false, ..zeroed });
            assert_eq!(suggest(&srcs, &bank, &none, r_in), g);
        }
    }

    /// A low input voltage (a converter input resistance near 2 Ω, as the SEPIC start design at 6 V): the damper is sized with the
    /// DM inductor plus the two LISN inductors in series with the bank, and the ladder goes to 32 × the bank, so the check passes.
    #[test]
    fn low_input_resistance_is_damped() {
        let s = spec(Topology::Boost, (6.0, 15.0), 20.0, 0.9);
        let l = suggest_l(&s);
        let bank = ni_capacitors::Build::new(&s).input.parts;
        let std = Standard::Cispr32(Class::B);
        let b = Build { standard: std, ..Build::default() };
        let corners: Vec<(f64, Sources)> = [s.vin_min, s.vin_max].iter().map(|&v| (v, sources(&s, &operate(&s, l, v, 1.0), 10e-9, std.f_max()))).collect();
        let srcs: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
        let r_in = s.vin_min * s.vin_min / (s.vout * s.iout / 0.9);
        let g = suggest(&srcs, &bank, &b, r_in);
        let n = g.n.expect("a damper is asked for");
        assert!(n > 8.0, "needs more than the old ladder's top: n {n}");
        let t = Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..b };
        assert!(!check(&corners, &bank, &t, r_in).iter().any(|p| matches!(p, Problem::Interaction { .. })), "{g:?}");
        // The optimum resistor uses the series inductance the check sees (LISN included).
        let c: f64 = bank.iter().map(|p| p.c * p.count as f64).sum();
        let r0 = ((g.l_dm + 2.0 * std.lisn_l()) / c).sqrt();
        let hand = r0 * ((2.0 + n) * (4.0 + 3.0 * n) / (2.0 * n * n * (4.0 + n))).sqrt();
        assert!((g.rd / hand - 1.0).abs() < 1e-9, "{} vs {hand}", g.rd);
        assert!(g.damped);
        // A source resistance far below what any branch of up to 32 x the bank can damp: the largest is kept but flagged.
        let g = suggest(&srcs, &bank, &b, r_in / 20.0);
        assert!(!g.damped && g.n == Some(32.0), "{g:?}");
    }
}
