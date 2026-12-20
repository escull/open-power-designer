// SPDX-License-Identifier: GPL-3.0-or-later
//! Capacitors of the LLC family (slice 9, tab 5): the input bank, the output bank and the resonant capacitor Cr. Each bank is a set of parallel parts with the current shared over the harmonics
//! of the real waveform and the ripple from the bank's impedance, as the other families' (`bridge_capacitors`, `ni_capacitors`). Design note `design/llc_capacitors.md` (assumptions K1-K8). SI units.
//!
//! The currents come from the exact tank (`llc::trace`), at each point's own operating frequency:
//! - input: the AC part of what the bridge draws from the source node: the resonant current during the upper switch's half period (half bridge), or during both half periods, rectified (full bridge);
//! - output: the AC part of the rectified output current (half-sine pulses at twice the operating frequency); the load draws a constant current;
//! - Cr: the resonant current. Its voltage is part of the tank, so it has no ripple limit: the checks are its capacitance against tab 2's, its peak voltage and its current.

use crate::capacitors::{ac_rms2, bank_currents, bank_voltage, peak_to_peak, BankResult, CapPart};
use crate::llc::{operate, trace, Point, Spec, Variant};
use crate::ni_capacitors::{need, standard_rating, Bank, Need, RIPPLE_POINTS};
use crate::waveform::Trace;

/// Samples per half period of the tank's waveforms.
const POINTS: usize = 200;

/// Cr may differ from tab 2's by this much before it is reported.
pub const CR_LIMIT: f64 = 0.05;

/// The E12 values of a decade.
const E12: [f64; 12] = [1.0, 1.2, 1.5, 1.8, 2.2, 2.7, 3.3, 3.9, 4.7, 5.6, 6.8, 8.2];

/// The E12 value nearest `x` (by ratio).
fn e12_near(x: f64) -> f64 {
    let decade = 10f64.powf(x.log10().floor());
    E12.iter().chain(&[10.0]).map(|m| m * decade).fold(decade, |best, v| if (v / x - 1.0).abs() < (best / x - 1.0).abs() { v } else { best })
}

/// `count` parallel parts of one E12 value for the capacitance `c`: the fewest within [`CR_LIMIT`] of it, else the closest of up to four.
pub fn e12_parallel(c: f64) -> (u32, f64) {
    let options: Vec<(u32, f64)> = (1..=4).map(|k| (k, e12_near(c / k as f64))).collect();
    let err = |o: &(u32, f64)| (o.0 as f64 * o.1 / c - 1.0).abs();
    options.iter().copied().find(|o| err(o) <= CR_LIMIT).unwrap_or_else(|| options.iter().copied().fold(options[0], |a, o| if err(&o) < err(&a) { o } else { a }))
}

/// A starting Cr bank for `spec`: film parts of E12 values, rated for the peak voltage. GUESS typical parts.
pub fn cr_bank(spec: &Spec, derating: f64) -> Bank {
    let (count, c) = e12_parallel(spec.cr);
    Bank { parts: vec![CapPart { name: "Film (polypropylene)".into(), count, c, esr: 0.02, esr_lf: 0.0, esl: 10e-9, bias: Default::default(), i_rms_max: 0.0 }], v_rated: standard_rating(cr_peak(spec), derating) }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub input: Bank,
    pub output: Bank,
    /// The resonant capacitor: its parallel parts are the tank's Cr.
    pub cr: Bank,
    /// Allowed ripple, peak-to-peak: input as a share of Vin min, output of Vout.
    pub ripple_in: f64,
    pub ripple_out: f64,
    /// Allowed share of the rated voltage at the highest voltage (all banks).
    pub derating: f64,
}

impl Build {
    /// Starting banks (GUESS typical parts; replace with datasheet values): film parts at the input and for Cr, polymers and a ceramic at the output, each sized to twice what the ripple limits need.
    /// Ratings the next standard value above the voltage.
    pub fn new(spec: &Spec) -> Self {
        let derating = 0.8;
        let mut b = Build {
            input: Bank { parts: Vec::new(), v_rated: standard_rating(spec.vin_max, derating) },
            output: Bank { parts: Vec::new(), v_rated: standard_rating(spec.vout, derating) },
            cr: cr_bank(spec, derating),
            ripple_in: 0.02,
            ripple_out: 0.01,
            derating,
        };
        let [ni, no] = needs(spec, &b);
        let count = |x: f64| (x.ceil() as u32).max(1);
        b.input.parts = vec![CapPart { name: "Film".into(), count: count(2.0 * ni.c / 1e-6), c: 1e-6, esr: 0.01, esr_lf: 0.0, esl: 10e-9, bias: Default::default(), i_rms_max: 0.0 }];
        let (esr, c) = (0.015, 100e-6);
        b.output.parts = vec![
            CapPart { name: "Polymer".into(), count: count((2.0 * no.c / c).max(2.0 * esr / no.esr)), c, esr, esr_lf: 0.0, esl: 3e-9, bias: Default::default(), i_rms_max: 0.0 },
            CapPart { name: "Ceramic X7R".into(), count: 1, c: 22e-6, esr: 0.003, esr_lf: 0.0, esl: 1e-9, bias: Default::default(), i_rms_max: 0.0 },
        ];
        b
    }

    /// The banks with their sides.
    pub fn banks(&self) -> [(Side, &Bank); 3] {
        [(Side::Input, &self.input), (Side::Output, &self.output), (Side::Cr, &self.cr)]
    }
}

/// Peak voltage on Cr (V), the DC level of a half bridge included, at Vin min and max, full load.
pub fn cr_peak(spec: &Spec) -> f64 {
    [spec.vin_min, spec.vin_max].iter().map(|&v| operate(spec, v, 1.0).vcr_pk).fold(0.0, f64::max)
}

/// The stage's currents over one period from t = 0 (each bank only sees their AC part): input node, rectified output, Cr.
pub fn traces(spec: &Spec, p: &Point) -> (Trace, Trace, Trace) {
    let tr = trace(spec, p, POINTS);
    let period = 2 * (POINTS + 1);
    let half = POINTS + 1;
    let th = 0.5 / p.fs;
    let cr: Trace = tr.t.iter().zip(&tr.ir).take(period).map(|(t, i)| [*t, *i]).collect();
    let output: Trace = tr.t.iter().zip(&tr.io).take(period).map(|(t, i)| [*t, *i]).collect();
    let mut input: Trace = cr[..half].to_vec();
    match spec.variant {
        Variant::Half => input.extend([[th, 0.0], [2.0 * th, 0.0]]),
        // The bridge rectifies the tank's current: the second half period repeats the first.
        Variant::Full => input.extend(cr[..half].iter().map(|q| [q[0] + th, q[1]])),
    }
    (input, output, cr)
}

/// What the input and output banks need at Vin min and max, full load (the larger capacitance, the smaller ESR).
pub fn needs(spec: &Spec, b: &Build) -> [Need; 2] {
    let worst = |a: Need, x: Need| Need { c: a.c.max(x.c), esr: a.esr.min(x.esr), i_pp: a.i_pp.max(x.i_pp), q_pp: a.q_pp.max(x.q_pp) };
    let zero = Need { c: 0.0, esr: f64::INFINITY, i_pp: 0.0, q_pp: 0.0 };
    [spec.vin_min, spec.vin_max].iter().fold([zero; 2], |[ni, no], &vin| {
        let p = operate(spec, vin, 1.0);
        let (ti, to, _) = traces(spec, &p);
        [worst(ni, need(&ti, b.ripple_in * spec.vin_min)), worst(no, need(&to, b.ripple_out * spec.vout))]
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub input: BankResult,
    pub output: BankResult,
    pub cr: BankResult,
    /// Ripple voltage over one period (V; ESR and C, no ESL edge spikes) and its peak-to-peak.
    pub v_in: Trace,
    pub v_out: Trace,
    pub ripple_in: f64,
    pub ripple_out: f64,
    /// RMS currents of the banks (A; the AC part of their traces).
    pub i_in: f64,
    pub i_out: f64,
    pub i_cr: f64,
    /// Cr's total voltage over one period (V), its peak and its AC RMS (the DC level left out).
    pub v_cr: Trace,
    pub v_cr_pk: f64,
    pub v_cr_ac: f64,
    /// ESR losses of all the banks.
    pub loss: f64,
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let b = &b.effective(p.vin, spec.vout, p.vin / 2.0);
    let period = 1.0 / p.fs;
    let (ti, to, tc) = traces(spec, p);
    let ripple = |parts: &[CapPart], tr: &Trace| if parts.is_empty() { Vec::new() } else { bank_voltage(parts, tr, period, RIPPLE_POINTS) };
    let input = bank_currents(&b.input.parts, &ti, period, 0.0, 0.0);
    let output = bank_currents(&b.output.parts, &to, period, 0.0, 0.0);
    let cr = bank_currents(&b.cr.parts, &tc, period, 0.0, 0.0);
    let (v_in, v_out) = (ripple(&b.input.parts, &ti), ripple(&b.output.parts, &to));
    let tr = trace(spec, p, POINTS);
    let v_cr: Trace = tr.t.iter().zip(&tr.vcr).take(2 * (POINTS + 1)).map(|(t, v)| [*t, *v]).collect();
    let loss = input.loss + output.loss + cr.loss;
    Result {
        ripple_in: peak_to_peak(&v_in),
        ripple_out: peak_to_peak(&v_out),
        i_in: ac_rms2(&ti).sqrt(),
        i_out: ac_rms2(&to).sqrt(),
        i_cr: ac_rms2(&tc).sqrt(),
        v_cr_pk: p.vcr_pk,
        v_cr_ac: ac_rms2(&v_cr).sqrt(),
        v_cr,
        input,
        output,
        cr,
        v_in,
        v_out,
        loss,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Input,
    Output,
    Cr,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Input => "Input",
            Side::Output => "Output",
            Side::Cr => "Resonant capacitor",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    EmptyBank { side: Side },
    PartCurrent { side: Side, part: String, i: f64, limit: f64 },
    Ripple { side: Side, vin: f64, ripple: f64, limit: f64 },
    /// Voltage above `derating` of the bank's rating.
    Voltage { side: Side, v: f64, limit: f64 },
    /// The Cr bank's capacitance is further from tab 2's than [`CR_LIMIT`].
    CrOff { built: f64, target: f64 },
}

/// Checks at Vin min and max, full load, on the stage as built `spec`; `target` is tab 2's Cr.
pub fn check(spec: &Spec, b: &Build, target: f64) -> Vec<Problem> {
    let banks = b.banks();
    let mut v: Vec<Problem> = banks.iter().filter(|(_, k)| k.parts.is_empty()).map(|(side, _)| Problem::EmptyBank { side: *side }).collect();
    if !v.is_empty() {
        return v;
    }
    let built = b.cr.capacitance();
    if target > 0.0 && (built / target - 1.0).abs() > CR_LIMIT {
        v.push(Problem::CrOff { built, target });
    }
    for (side, bank) in &banks {
        let dc = match side {
            Side::Input => spec.vin_max,
            Side::Output => spec.vout,
            Side::Cr => cr_peak(spec),
        };
        if bank.v_rated > 0.0 && dc > b.derating * bank.v_rated {
            v.push(Problem::Voltage { side: *side, v: dc, limit: b.derating * bank.v_rated });
        }
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let p = operate(spec, vin, 1.0);
        let r = evaluate(spec, b, &p);
        for ((side, bank), res) in banks.iter().zip([&r.input, &r.output, &r.cr]) {
            for (part, pr) in bank.parts.iter().zip(&res.parts) {
                if part.i_rms_max > 0.0 && pr.i_rms_each > part.i_rms_max && !v.iter().any(|x| matches!(x, Problem::PartCurrent { part: n, side: s, i, .. } if s == side && *n == part.name && *i >= pr.i_rms_each)) {
                    v.retain(|x| !matches!(x, Problem::PartCurrent { part: n, side: s, .. } if s == side && *n == part.name));
                    v.push(Problem::PartCurrent { side: *side, part: part.name.clone(), i: pr.i_rms_each, limit: part.i_rms_max });
                }
            }
        }
        for (side, ripple, limit) in [(Side::Input, r.ripple_in, b.ripple_in * spec.vin_min), (Side::Output, r.ripple_out, b.ripple_out * spec.vout)] {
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
    use crate::llc::Secondary;

    fn designs() -> Vec<Spec> {
        let mut v = Vec::new();
        for var in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                v.push(Spec::starter(var, sec));
            }
        }
        v
    }

    /// The traces' AC RMS are the stage's capacitor currents and the resonant current; the input's mean is the source current; the output's the load current.
    #[test]
    fn traces_match_the_stage() {
        let mean = |tr: &Trace| tr.windows(2).map(|w| 0.5 * (w[0][1] + w[1][1]) * (w[1][0] - w[0][0])).sum::<f64>() / (tr.last().unwrap()[0] - tr[0][0]);
        for s in designs() {
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.3)] {
                let p = operate(&s, vin, load);
                let (ti, to, tc) = traces(&s, &p);
                let id = format!("{:?}/{:?} {vin} {load}", s.variant, s.secondary);
                assert!((ti.last().unwrap()[0] * p.fs - 1.0).abs() < 1e-9 && (tc.last().unwrap()[0] * p.fs - 1.0).abs() < 1e-9, "{id}: one period");
                assert!((ac_rms2(&ti).sqrt() / p.i_cin_rms - 1.0).abs() < 2e-3, "{id}: in {} vs {}", ac_rms2(&ti).sqrt(), p.i_cin_rms);
                assert!((ac_rms2(&to).sqrt() / p.i_cout_rms - 1.0).abs() < 2e-3, "{id}: out {} vs {}", ac_rms2(&to).sqrt(), p.i_cout_rms);
                assert!((ac_rms2(&tc).sqrt() / p.ir.rms - 1.0).abs() < 2e-3, "{id}: cr {} vs {}", ac_rms2(&tc).sqrt(), p.ir.rms);
                assert!((mean(&ti) / p.i_source - 1.0).abs() < 2e-3, "{id}: mean in {} vs {}", mean(&ti), p.i_source);
                assert!((mean(&to) / p.iout - 1.0).abs() < 2e-3, "{id}: mean out {} vs {}", mean(&to), p.iout);
            }
        }
    }

    /// The voltage on Cr.
    /// Cr's AC voltage is the resonant current's integral: the current's fundamental over ω·C, within the waveform's distortion; the half bridge's capacitor holds Vin/2 under it.
    #[test]
    fn cr_voltage_is_the_integral_of_the_current() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let b = Build::new(&s);
        let p = operate(&s, s.vin_max, 1.0);
        let r = evaluate(&s, &b, &p);
        let by_current = p.ir.rms / (2.0 * std::f64::consts::PI * p.fs * s.cr);
        assert!((r.v_cr_ac / by_current - 1.0).abs() < 0.1, "{} vs {by_current}", r.v_cr_ac);
        let mean = r.v_cr.windows(2).map(|w| 0.5 * (w[0][1] + w[1][1]) * (w[1][0] - w[0][0])).sum::<f64>() * p.fs;
        assert!((mean / (0.5 * s.vin_max) - 1.0).abs() < 1e-3, "mean {mean}");
        assert!((r.v_cr_pk - p.vcr_pk).abs() < 1e-12 && r.v_cr_pk > 0.5 * s.vin_max);
        let f = Spec::starter(Variant::Full, Secondary::CenterTap);
        let pf = operate(&f, f.vin_max, 1.0);
        let rf = evaluate(&f, &Build::new(&f), &pf);
        let mean = rf.v_cr.windows(2).map(|w| 0.5 * (w[0][1] + w[1][1]) * (w[1][0] - w[0][0])).sum::<f64>() * pf.fs;
        assert!(mean.abs() < 1e-3 * rf.v_cr_pk, "full bridge: no DC on Cr, mean {mean}");
    }

    /// E12 values in parallel: the fewest parts within the limit; exact values stay single parts.
    #[test]
    fn cr_parts() {
        assert_eq!(e12_parallel(22e-9).0, 1);
        assert!((e12_parallel(22e-9).1 / 22e-9 - 1.0).abs() < 1e-9);
        for c in [19.1e-9, 10.3e-9, 33e-9, 47e-9, 1.3e-9, 150e-9] {
            let (k, v) = e12_parallel(c);
            assert!((k as f64 * v / c - 1.0).abs() <= CR_LIMIT, "{c}: {k} x {v}");
        }
    }

    /// The starting banks pass every check; the Cr bank is within the limit of the tank's.
    #[test]
    fn starting_banks_pass() {
        for s in designs() {
            let b = Build::new(&s);
            assert_eq!(check(&s, &b, s.cr), vec![], "{:?}/{:?}", s.variant, s.secondary);
            assert!((b.cr.capacitance() / s.cr - 1.0).abs() <= CR_LIMIT);
        }
    }

    #[test]
    fn checks() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let mut b = Build::new(&s);
        b.input.v_rated = 250.0;
        assert!(check(&s, &b, s.cr).iter().any(|p| matches!(p, Problem::Voltage { side: Side::Input, .. })));
        b.input.v_rated = 630.0;
        b.cr.v_rated = 250.0;
        assert!(check(&s, &b, s.cr).iter().any(|p| matches!(p, Problem::Voltage { side: Side::Cr, .. })));
        b.cr = Build::new(&s).cr;
        b.cr.parts[0].c *= 1.5;
        assert!(check(&s, &b, s.cr).iter().any(|p| matches!(p, Problem::CrOff { .. })));
        b.cr = Build::new(&s).cr;
        b.cr.parts[0].i_rms_max = 0.1;
        assert!(check(&s, &b, s.cr).iter().any(|p| matches!(p, Problem::PartCurrent { side: Side::Cr, .. })));
        b.cr = Build::new(&s).cr;
        b.output.parts[0].count = 1;
        b.output.parts[0].esr = 0.5;
        b.output.parts.truncate(1);
        assert!(check(&s, &b, s.cr).iter().any(|p| matches!(p, Problem::Ripple { side: Side::Output, .. })));
        b.cr.parts.clear();
        assert_eq!(check(&s, &b, s.cr), vec![Problem::EmptyBank { side: Side::Cr }]);
    }

    /// A bank of pure capacitance meets its "needed" capacitance at the ripple limit (within the sampling).
    #[test]
    fn need_is_exact_for_pure_capacitance() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let mut b = Build::new(&s);
        let [ni, no] = needs(&s, &b);
        let ideal = |c: f64| vec![CapPart { name: "ideal".into(), count: 1, c, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        b.input.parts = ideal(ni.c);
        b.output.parts = ideal(no.c);
        let (mut wi, mut wo) = (0.0f64, 0.0f64);
        for vin in [s.vin_min, s.vin_max] {
            let r = evaluate(&s, &b, &operate(&s, vin, 1.0));
            wi = wi.max(r.ripple_in / (b.ripple_in * s.vin_min));
            wo = wo.max(r.ripple_out / (b.ripple_out * s.vout));
        }
        assert!((wi - 1.0).abs() < 0.03, "input {wi}");
        assert!((wo - 1.0).abs() < 0.03, "output {wo}");
    }
}
