// SPDX-License-Identifier: GPL-3.0-or-later
//! Capacitors of the SEPIC (slice 6, tab 5): the input bank, the coupling capacitor C1 and the output bank, each a set of parallel
//! parts with the current shared over the harmonics of the real waveform and the ripple from the bank's impedance (the flyback's
//! `capacitors::bank_currents` / `bank_voltage`, as the non-isolated family's `ni_capacitors`), with what the design needs
//! (capacitance, ESR), voltage ratings and the checks. Design note `design/sepic_capacitors.md`. SI units.
//!
//! The capacitor currents come from the stage's ideal waveforms (`sepic::Point`):
//! - input: the AC part of i1 (the source supplies only its average, as the other families);
//! - C1: the current from the switch node to the diode node, −i2 while the switch conducts and i1 while it is off (average 0);
//! - output: the AC part of the diode current i1 + i2 (the load draws a constant current).

use crate::capacitors::{bank_currents, bank_voltage, peak_to_peak, BankResult, CapPart};
use crate::ni_capacitors::{need, standard_rating, Bank, Need, RIPPLE_POINTS};
use crate::sepic::{operate, Parts, Point, Spec, Variant};
use crate::waveform::Trace;

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub input: Bank,
    pub c1: Bank,
    pub output: Bank,
    /// Allowed ripple, peak to peak: input as a share of Vin min, C1 as a share of Vin min, output as a share of Vout.
    pub ripple_in: f64,
    pub ripple_c1: f64,
    pub ripple_out: f64,
    /// Allowed share of the rated voltage at the highest DC voltage.
    pub derating: f64,
}

impl Build {
    /// Starting banks (GUESS typical parts; replace with datasheet values at the working DC bias): ceramics at the input and
    /// for C1 (together the tab 2 value `c1`), a polymer and a ceramic at the output.
    pub fn new(spec: &Spec, c1: f64) -> Self {
        let derating = 0.8;
        let ceramic = |c: f64, count: u32| CapPart { name: "Ceramic X7R".into(), count, c, esr: 0.003, esr_lf: 0.0, esl: 1e-9, bias: Default::default(), i_rms_max: 0.0 };
        let polymer = CapPart { name: "Polymer".into(), count: 1, c: 100e-6, esr: 0.015, esr_lf: 0.0, esl: 3e-9, bias: Default::default(), i_rms_max: 0.0 };
        Build {
            input: Bank { parts: vec![ceramic(4.7e-6, 2)], v_rated: standard_rating(spec.vin_max, derating) },
            c1: Bank { parts: vec![ceramic(c1 / 2.0, 2)], v_rated: standard_rating(spec.v_c1_nominal(spec.vin_max) * 1.05, derating) },
            output: Bank { parts: vec![polymer, ceramic(22e-6, 1)], v_rated: standard_rating(spec.vout, derating) },
            ripple_in: 0.02,
            ripple_c1: spec.c1_ripple,
            ripple_out: 0.01,
            derating,
        }
    }
}

impl Build {
    /// The starting banks grown until they pass the checks of this stage (finding 45, 2026-11-22: the fixed starting banks left
    /// the default Zeta with three red lines and the SEPIC with one): more ceramic parts in the input and output banks while a
    /// ripple limit is exceeded (at most 12 in all), and the C1 rating raised to the next standard rating that carries its DC
    /// voltage. Parts the user typed are never touched: this is only used for the banks nobody has edited yet.
    pub fn fitted(mut self, spec: &Spec, parts: &Parts) -> Self {
        let dc = dc_voltages(spec, parts);
        self.c1.v_rated = self.c1.v_rated.max(crate::ni_capacitors::standard_rating(dc[1].1, self.derating));
        for _ in 0..12 {
            let ripple: Vec<Problem> = check(spec, parts, &self).into_iter().filter(|p| matches!(p, Problem::Ripple { .. })).collect();
            if ripple.is_empty() {
                break;
            }
            let mut grew = false;
            for side in [Side::Input, Side::Output] {
                if ripple.iter().any(|p| matches!(p, Problem::Ripple { side: s, .. } if *s == side)) {
                    let bank = if side == Side::Input { &mut self.input } else { &mut self.output };
                    if let Some(ceramic) = bank.parts.iter_mut().rev().find(|c| c.name.starts_with("Ceramic")) {
                        ceramic.count += 1;
                        grew = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        self
    }
}

/// The input, C1 and output capacitor currents over one period from t = 0 (a bank only sees the AC part).
pub fn traces(spec: &Spec, p: &Point) -> (Trace, Trace, Trace) {
    let t = 1.0 / spec.fsw;
    let (on, off) = (p.t_on, p.t_on + p.t_off);
    let (lo1, hi1, lo2, hi2) = (p.l1.min, p.l1.max, p.l2.min, p.l2.max);
    let (lo, hi) = (lo1 + lo2, hi1 + hi2);
    match spec.variant {
        Variant::Sepic => {
            let input = vec![[0.0, lo1], [on, hi1], [off, lo1], [t, lo1]];
            let c1 = vec![[0.0, -lo2], [on, -hi2], [on, hi1], [off, lo1], [t, lo1]];
            let output = vec![[0.0, 0.0], [on, 0.0], [on, hi], [off, if p.ccm { lo } else { 0.0 }], [off, 0.0], [t, 0.0]];
            (input, c1, output)
        }
        Variant::Cuk => {
            // Continuous input and output currents: the banks carry the two inductor ripples.
            let input = vec![[0.0, lo1], [on, hi1], [off, lo1], [t, lo1]];
            let c1 = vec![[0.0, -lo2], [on, -hi2], [on, hi1], [off, lo1], [t, lo1]];
            let output = vec![[0.0, lo2], [on, hi2], [off, lo2], [t, lo2]];
            (input, c1, output)
        }
        Variant::Zeta => {
            // The series switch carries the source current, pulsed: the input bank sees the switch current. C1 is reversed: i2 on, −i1 off.
            let input = vec![[0.0, lo], [on, hi], [on, 0.0], [off, 0.0], [t, 0.0]];
            let c1 = vec![[0.0, lo2], [on, hi2], [on, -hi1], [off, -lo1], [t, -lo1]];
            let output = vec![[0.0, lo2], [on, hi2], [off, lo2], [t, lo2]];
            (input, c1, output)
        }
    }
}

/// The larger capacitance and the smaller ESR of Vin min and max at full load: (input, C1, output).
pub fn needs(spec: &Spec, parts: &Parts, b: &Build) -> (Need, Need, Need) {
    let worst = |a: Need, x: Need| Need { c: a.c.max(x.c), esr: a.esr.min(x.esr), i_pp: a.i_pp.max(x.i_pp), q_pp: a.q_pp.max(x.q_pp) };
    let zero = Need { c: 0.0, esr: f64::INFINITY, i_pp: 0.0, q_pp: 0.0 };
    [spec.vin_min, spec.vin_max].iter().fold((zero, zero, zero), |(ni, nc, no), &vin| {
        let (ti, tc, to) = traces(spec, &operate(spec, parts, vin, 1.0));
        (
            worst(ni, need(&ti, b.ripple_in * spec.vin_min)),
            worst(nc, need(&tc, b.ripple_c1 * spec.vin_min)),
            worst(no, need(&to, b.ripple_out * spec.vout)),
        )
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub input: BankResult,
    pub c1: BankResult,
    pub output: BankResult,
    /// Ripple voltage over one period (V; ESR and C, no ESL edge spikes) and its peak to peak.
    pub v_in: Trace,
    pub v_c1: Trace,
    pub v_out: Trace,
    pub ripple_in: f64,
    pub ripple_c1: f64,
    pub ripple_out: f64,
    /// ESR losses of the three banks.
    pub loss: f64,
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let b = &b.effective(p.vin, spec.v_c1_nominal(p.vin), spec.vout);
    let period = 1.0 / spec.fsw;
    let (ti, tc, to) = traces(spec, p);
    let side = |bank: &Bank, tr: &Trace| (bank_currents(&bank.parts, tr, period, 0.0, 0.0), if bank.parts.is_empty() { Vec::new() } else { bank_voltage(&bank.parts, tr, period, RIPPLE_POINTS) });
    let ((input, v_in), (c1, v_c1), (output, v_out)) = (side(&b.input, &ti), side(&b.c1, &tc), side(&b.output, &to));
    let loss = input.loss + c1.loss + output.loss;
    Result { ripple_in: peak_to_peak(&v_in), ripple_c1: peak_to_peak(&v_c1), ripple_out: peak_to_peak(&v_out), input, c1, output, v_in, v_c1, v_out, loss }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Input,
    Coupling,
    Output,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    EmptyBank { side: Side },
    PartCurrent { side: Side, part: String, i: f64, limit: f64 },
    Ripple { side: Side, vin: f64, ripple: f64, limit: f64 },
    /// DC voltage above `derating` of the bank's rating.
    Voltage { side: Side, v: f64, limit: f64 },
    /// The C1 bank's capacitance is more than 10 % away from the value tab 2 (the stage model) uses.
    C1Differs { bank: f64, stage: f64 },
}

/// The DC voltage of each bank at the worst input: the input, C1 (Vin plus half its ripple) and the output.
fn dc_voltages(spec: &Spec, parts: &Parts) -> [(Side, f64); 3] {
    let p = operate(spec, parts, spec.vin_max, 1.0);
    [(Side::Input, spec.vin_max), (Side::Coupling, p.v_c1 + p.v_c1_ripple / 2.0), (Side::Output, spec.vout)]
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &Spec, parts: &Parts, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    let banks = |b: &Build| [(Side::Input, b.input.clone()), (Side::Coupling, b.c1.clone()), (Side::Output, b.output.clone())];
    for (side, bank) in banks(b) {
        if bank.parts.is_empty() {
            v.push(Problem::EmptyBank { side });
        }
    }
    if !v.is_empty() {
        return v;
    }
    let c1 = b.c1.capacitance();
    if (c1 / parts.c1 - 1.0).abs() > 0.1 {
        v.push(Problem::C1Differs { bank: c1, stage: parts.c1 });
    }
    for ((side, bank), (_, dc)) in banks(b).iter().zip(dc_voltages(spec, parts)) {
        if bank.v_rated > 0.0 && dc > b.derating * bank.v_rated {
            v.push(Problem::Voltage { side: *side, v: dc, limit: b.derating * bank.v_rated });
        }
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let r = evaluate(spec, b, &operate(spec, parts, vin, 1.0));
        for ((side, bank), res) in banks(b).iter().zip([&r.input, &r.c1, &r.output]) {
            for (p, pr) in bank.parts.iter().zip(&res.parts) {
                if p.i_rms_max > 0.0 && pr.i_rms_each > p.i_rms_max && !v.iter().any(|x| matches!(x, Problem::PartCurrent { part, side: s, i, .. } if s == side && *part == p.name && *i >= pr.i_rms_each)) {
                    v.retain(|x| !matches!(x, Problem::PartCurrent { part, side: s, .. } if s == side && *part == p.name));
                    v.push(Problem::PartCurrent { side: *side, part: p.name.clone(), i: pr.i_rms_each, limit: p.i_rms_max });
                }
            }
        }
        for (side, ripple, limit) in [
            (Side::Input, r.ripple_in, b.ripple_in * spec.vin_min),
            (Side::Coupling, r.ripple_c1, b.ripple_c1 * spec.vin_min),
            (Side::Output, r.ripple_out, b.ripple_out * spec.vout),
        ] {
            if ripple > limit {
                v.push(Problem::Ripple { side, vin, ripple, limit });
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capacitors::ac_rms2;
    use crate::sepic::{suggest_c1, suggest_l};

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None }
    }

    fn parts(s: &Spec) -> Parts {
        let (l1, l2) = suggest_l(s, false, 0.0);
        Parts::single(l1, l2, suggest_c1(s))
    }

    /// The traces' AC RMS is the power stage's capacitor RMS current, in CCM and DCM; C1's average is zero.
    #[test]
    fn traces_match_the_stage() {
        for variant in crate::sepic::Variant::ALL {
        let s = Spec { variant, ..spec() };
        for pa in [parts(&s), Parts::single(20e-6, 20e-6, 10e-6), Parts::coupled(30e-6, 0.95, 10e-6)] {
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.1)] {
                let p = operate(&s, &pa, vin, load);
                let (ti, tc, to) = traces(&s, &p);
                assert!((ac_rms2(&ti).sqrt() / p.i_cin_rms - 1.0).abs() < 1e-9, "in {vin} {load}");
                assert!((ac_rms2(&to).sqrt() / p.i_cout_rms - 1.0).abs() < 1e-9, "out {vin} {load}");
                assert!((ac_rms2(&tc).sqrt() / p.c1.rms - 1.0).abs() < 1e-9, "c1 {vin} {load}");
                let avg = tc.windows(2).map(|w| (w[1][0] - w[0][0]) * (w[0][1] + w[1][1]) / 2.0).sum::<f64>() * s.fsw;
                assert!(avg.abs() < 1e-9 * p.l1.max, "C1 average {avg}");
            }
        }
        }
    }

    /// A bank of pure capacitance as C1 ripples by the stage model's C1 ripple: the same charge integral.
    #[test]
    fn c1_pure_capacitance_matches_the_stage() {
        let s = spec();
        let pa = parts(&s);
        let mut b = Build::new(&s, pa.c1);
        b.c1.parts = vec![CapPart { name: "ideal".into(), count: 1, c: pa.c1, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        let p = operate(&s, &pa, s.vin_min, 1.0);
        let r = evaluate(&s, &b, &p);
        // Sampled at 400 points with smoothed harmonics: within 3 %.
        assert!((r.ripple_c1 / p.v_c1_ripple - 1.0).abs() < 0.03, "{} vs {}", r.ripple_c1, p.v_c1_ripple);
    }

    /// A bank of pure capacitance meets its needed capacitance at the limit.
    #[test]
    fn need_is_exact_for_pure_capacitance() {
        let s = spec();
        let pa = parts(&s);
        let mut b = Build::new(&s, pa.c1);
        let (_, nc, no) = needs(&s, &pa, &b);
        b.output.parts = vec![CapPart { name: "ideal".into(), count: 1, c: no.c, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        b.c1.parts = vec![CapPart { name: "ideal".into(), count: 1, c: nc.c, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        let worst = |f: &dyn Fn(&Result) -> f64| [s.vin_min, s.vin_max].iter().map(|&v| f(&evaluate(&s, &b, &operate(&s, &pa, v, 1.0)))).fold(0.0, f64::max);
        assert!((worst(&|r| r.ripple_out) / (b.ripple_out * s.vout) - 1.0).abs() < 0.03);
        assert!((worst(&|r| r.ripple_c1) / (b.ripple_c1 * s.vin_min) - 1.0).abs() < 0.03);
    }

    #[test]
    fn checks() {
        let s = spec();
        let pa = parts(&s);
        let mut b = Build::new(&s, pa.c1);
        assert!(!check(&s, &pa, &b).iter().any(|p| matches!(p, Problem::Voltage { .. } | Problem::C1Differs { .. })), "{:?}", check(&s, &pa, &b));
        b.c1.parts.clear();
        assert_eq!(check(&s, &pa, &b), vec![Problem::EmptyBank { side: Side::Coupling }]);
        b.c1 = Build::new(&s, pa.c1).c1;
        b.c1.parts[0].c *= 2.0;
        assert!(check(&s, &pa, &b).iter().any(|p| matches!(p, Problem::C1Differs { .. })));
        b.c1 = Build::new(&s, pa.c1).c1;
        b.c1.v_rated = 16.0;
        assert!(check(&s, &pa, &b).iter().any(|p| matches!(p, Problem::Voltage { side: Side::Coupling, .. })));
        b.c1 = Build::new(&s, pa.c1).c1;
        b.output.parts[0].i_rms_max = 1e-3;
        assert!(check(&s, &pa, &b).iter().any(|p| matches!(p, Problem::PartCurrent { side: Side::Output, .. })));
    }
}
