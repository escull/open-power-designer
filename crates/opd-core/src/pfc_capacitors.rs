// SPDX-License-Identifier: GPL-3.0-or-later
//! Bus capacitor of the boost PFC (slice 4, tab 5): a bank of parallel electrolytics sized by the hold-up time and
//! the 2 × line-frequency ripple, with the ripple current shared between the parts. Design note
//! `design/pfc_capacitors.md`. SI units.
//!
//! - The bus carries a constant load current Iout; the boost diode delivers Iout plus a ripple at twice the line
//!   frequency (amplitude Iout, RMS Iout/√2) and the switching-frequency part (`pfc::Operation::c_hf_rms`).
//! - Each current divides over the part types by admittance (complex: ESR, ESL and C), at 2·f_line with the parts'
//!   low-frequency ESR and at f_sw with their ESR.
//! - Ripple (pp) at 2·f_line = 2·Iout·|Z_bank|; switching ripple ≈ 2√2·I_hf·|Z_bank(f_sw)| (GUESS, sine shape).
//! - Hold-up starts from the bus at its ripple valley, Vout − ripple/2, and ends at the minimum bus voltage:
//!   t = η·C·(V_start² − V_min²)/(2·P_out).

use std::f64::consts::PI;

use crate::capacitors::{CapPart, Cx};
use crate::ni_capacitors::{standard_rating, Bank};
use crate::pfc::{self, Spec};

/// The bank and what it is held to.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub bank: Bank,
    /// Allowed share of the rated voltage at the highest bus voltage (valley-to-peak ripple included).
    pub derating: f64,
    /// Allowed peak-to-peak ripple at 2 × line frequency (V).
    pub ripple_max: f64,
    /// Efficiency while the bus is held up (the energy comes from the capacitor but the stage after it loses
    /// some): the hold-up energy is Pout·t/η.
    pub eff_holdup: f64,
}

/// A made-up 450 V electrolytic (not a real device; ESR at 100 Hz and 100 kHz).
pub fn example_part(c: f64, count: u32) -> CapPart {
    CapPart { name: "Electrolytic 450 V (made-up values)".into(), c, count, esr: 0.35, esr_lf: 0.7, esl: 15e-9, bias: Default::default(), i_rms_max: 1.2 }
}

impl Build {
    /// A starting bank of `count` made-up 220 µF parts (see [`start_count`]).
    pub fn new(spec: &Spec, count: u32) -> Self {
        let derating = 0.95;
        Build {
            bank: Bank { parts: vec![example_part(220e-6, count.max(1))], v_rated: standard_rating(spec.vout, derating) },
            derating,
            ripple_max: 0.05 * spec.vout,
            eff_holdup: 0.95,
        }
    }
}

/// How many 220 µF parts the hold-up and ripple need as a start.
pub fn start_count(spec: &Spec, hold_time: f64, vmin: f64) -> u32 {
    let n = needs(spec, hold_time, vmin, 0.05 * spec.vout, 0.95);
    (n.c_holdup.max(n.c_ripple) / 220e-6).ceil().max(1.0) as u32
}

/// Capacitance each requirement asks for with an ideal capacitor (F).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Need {
    pub c_holdup: f64,
    pub c_ripple: f64,
}

pub fn needs(spec: &Spec, hold_time: f64, vmin: f64, ripple_max: f64, eff: f64) -> Need {
    let iout = spec.pout / spec.vout;
    // At the ripple limit the valley is Vout − ripple_max/2: the hold-up starts no higher than that.
    let c_ripple = pfc::bus_ripple_pp(iout, spec.f_line, ripple_max);
    let vs = spec.vout - ripple_max / 2.0;
    Need { c_holdup: pfc::holdup_capacitance(spec.pout, eff, hold_time, vs, vmin), c_ripple }
}

fn bank_z(parts: &[CapPart], f: f64, lf: bool) -> Cx {
    Cx::ONE.div(parts.iter().fold(Cx::new(0.0, 0.0), |a, p| a.add(p.z(f, lf).inv())))
}

/// One part type: current in the whole type, in each part, and its ESR loss.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartResult {
    pub i_lf: f64,
    pub i_hf: f64,
    pub i_each: f64,
    pub loss: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub vac: f64,
    pub parts: Vec<PartResult>,
    pub loss: f64,
    pub c: f64,
    /// Peak-to-peak ripple at 2 × line frequency, and the switching-frequency ripple (estimate).
    pub ripple_lf: f64,
    pub ripple_hf: f64,
    /// Highest bus voltage (nominal + half the 2f ripple + half the switching ripple).
    pub v_peak: f64,
    /// Hold-up time the bank gives from the ripple valley down to the minimum bus voltage.
    pub t_holdup: f64,
}

pub fn evaluate(spec: &Spec, l: f64, b: &Build, vmin: f64, vac: f64) -> Result {
    let b = &b.effective(spec.vout);
    let o = pfc::operate(spec, l, vac);
    let f_lf = 2.0 * spec.f_line;
    let parts = &b.bank.parts;
    let c = b.bank.capacitance();
    let empty = parts.is_empty();
    let (z_lf, z_hf) = if empty { (Cx::new(0.0, 0.0), Cx::new(0.0, 0.0)) } else { (bank_z(parts, f_lf, true), bank_z(parts, spec.fsw, false)) };
    let iout = spec.pout / spec.vout;
    let ripple_lf = 2.0 * iout * z_lf.abs();
    let ripple_hf = 2.0 * 2f64.sqrt() * o.c_hf_rms * z_hf.abs();
    let res: Vec<PartResult> = parts
        .iter()
        .map(|p| {
            let i_lf = o.c_lf_rms * z_lf.div(p.z(f_lf, true)).abs();
            let i_hf = o.c_hf_rms * z_hf.div(p.z(spec.fsw, false)).abs();
            let n = p.count.max(1) as f64;
            PartResult {
                i_lf,
                i_hf,
                i_each: (i_lf * i_lf + i_hf * i_hf).sqrt() / n,
                loss: i_lf * i_lf * p.z(f_lf, true).re + i_hf * i_hf * p.z(spec.fsw, false).re,
            }
        })
        .collect();
    let v_start = spec.vout - ripple_lf / 2.0;
    Result {
        vac,
        loss: res.iter().map(|r| r.loss).sum(),
        parts: res,
        c,
        ripple_lf,
        ripple_hf,
        v_peak: spec.vout + ripple_lf / 2.0 + ripple_hf / 2.0,
        t_holdup: b.eff_holdup * c * (v_start * v_start - vmin * vmin) / (2.0 * spec.pout),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    EmptyBank,
    HoldupShort { have: f64, need: f64 },
    Ripple { vac: f64, ripple: f64, limit: f64 },
    PartCurrent { part: String, vac: f64, i: f64, limit: f64 },
    Voltage { v: f64, limit: f64 },
}

/// Checks at the line range ends, full load.
pub fn check(spec: &Spec, l: f64, b: &Build, hold_time: f64, vmin: f64) -> Vec<Problem> {
    if b.bank.parts.is_empty() {
        return vec![Problem::EmptyBank];
    }
    let mut v = Vec::new();
    let mut worst_v = 0.0f64;
    for vac in [spec.vac_min, spec.vac_max] {
        let r = evaluate(spec, l, b, vmin, vac);
        if r.t_holdup < hold_time && !v.iter().any(|p| matches!(p, Problem::HoldupShort { .. })) {
            v.push(Problem::HoldupShort { have: r.t_holdup, need: hold_time });
        }
        if r.ripple_lf > b.ripple_max && !v.iter().any(|p| matches!(p, Problem::Ripple { .. })) {
            v.push(Problem::Ripple { vac, ripple: r.ripple_lf, limit: b.ripple_max });
        }
        worst_v = worst_v.max(r.v_peak);
        for (p, pr) in b.bank.parts.iter().zip(&r.parts) {
            if p.i_rms_max > 0.0 && pr.i_each > p.i_rms_max && !v.iter().any(|x| matches!(x, Problem::PartCurrent { part, i, .. } if *part == p.name && *i >= pr.i_each)) {
                v.retain(|x| !matches!(x, Problem::PartCurrent { part, .. } if *part == p.name));
                v.push(Problem::PartCurrent { part: p.name.clone(), vac, i: pr.i_each, limit: p.i_rms_max });
            }
        }
    }
    if b.bank.v_rated > 0.0 && worst_v > b.derating * b.bank.v_rated {
        v.push(Problem::Voltage { v: worst_v, limit: b.derating * b.bank.v_rated });
    }
    v
}

/// Bus voltage over half a line cycle at the 2 × line ripple, for the plot: a cosine around the bus voltage.
pub fn ripple_trace(spec: &Spec, r: &Result, points: usize) -> Vec<[f64; 2]> {
    let t_half = 0.5 / spec.f_line;
    (0..=points)
        .map(|k| {
            let t = t_half * k as f64 / points as f64;
            [t, spec.vout - 0.5 * r.ripple_lf * (2.0 * PI * 2.0 * spec.f_line * t).cos()]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    fn ideal(c: f64) -> Build {
        let part = CapPart { name: "ideal".into(), count: 1, c, esr: 1e-9, esr_lf: 1e-9, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 };
        Build { bank: Bank { parts: vec![part], v_rated: 450.0 }, derating: 0.95, ripple_max: 20.0, eff_holdup: 0.95 }
    }

    /// An ideal capacitor: ripple = Iout/(2π f C) and the hold-up time from the energy.
    #[test]
    fn ideal_capacitor() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let r = evaluate(&s, l, &ideal(470e-6), 300.0, 230.0);
        assert!((r.ripple_lf - pfc::bus_ripple_pp(0.75, 50.0, 470e-6)).abs() < 1e-6, "{}", r.ripple_lf);
        let vs = 400.0 - r.ripple_lf / 2.0;
        assert!((r.t_holdup - 0.95 * 470e-6 * (vs * vs - 90000.0) / 600.0).abs() < 1e-9);
        assert!((r.v_peak - 400.0 - r.ripple_lf / 2.0 - r.ripple_hf / 2.0).abs() < 1e-12);
    }

    /// The low-frequency current of one type is the bus's, and the loss is I²·ESR.
    #[test]
    fn current_sharing() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let r = evaluate(&s, l, &Build::new(&s, 2), 300.0, 85.0);
        let o = pfc::operate(&s, l, 85.0);
        assert!((r.parts[0].i_lf - o.c_lf_rms).abs() < 1e-9 * o.c_lf_rms);
        assert!((r.parts[0].i_hf - o.c_hf_rms).abs() < 1e-9 * o.c_hf_rms);
        assert!((r.parts[0].i_each - (o.c_lf_rms.powi(2) + o.c_hf_rms.powi(2)).sqrt() / 2.0).abs() < 1e-9);
        assert!(r.loss > 0.0);
    }

    /// The starting bank meets the hold-up and ripple limits; a small one does not.
    #[test]
    fn starting_bank_and_shortfall() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let b = Build::new(&s, start_count(&s, 20e-3, 300.0));
        let p = check(&s, l, &b, 20e-3, 300.0);
        assert!(p.iter().all(|x| matches!(x, Problem::PartCurrent { .. })), "{p:?}");
        let small = Build { bank: Bank { parts: vec![example_part(47e-6, 1)], ..b.bank.clone() }, ..b.clone() };
        let p = check(&s, l, &small, 20e-3, 300.0);
        assert!(p.iter().any(|x| matches!(x, Problem::HoldupShort { .. })));
        assert!(p.iter().any(|x| matches!(x, Problem::Ripple { .. })));
        let empty = Build { bank: Bank { parts: vec![], v_rated: 450.0 }, ..b };
        assert_eq!(check(&s, l, &empty, 20e-3, 300.0), vec![Problem::EmptyBank]);
    }

    /// A 400 V bus on a 400 V part is over the derated rating.
    #[test]
    fn voltage_rating() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let mut b = ideal(1e-3);
        b.bank.v_rated = 400.0;
        assert!(check(&s, l, &b, 20e-3, 300.0).iter().any(|x| matches!(x, Problem::Voltage { .. })));
    }
}
