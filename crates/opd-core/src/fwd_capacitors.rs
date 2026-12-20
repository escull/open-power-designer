// SPDX-License-Identifier: GPL-3.0-or-later
//! Capacitors of the forward family (slice 3, tab 5): the input bank, the output bank and, in the active clamp, the
//! clamp capacitor. Each bank is a set of parallel parts with the current shared over the harmonics of the real
//! waveform and the ripple from the bank's impedance, as the buck family's (`ni_capacitors`, A1-A9 of
//! `design/ni_capacitors.md`). Design note `design/forward_capacitors.md` (assumptions K1-K8 there). SI units.
//!
//! The capacitor currents come from the stage's ideal waveforms (`forward::Point`):
//! - input: the AC part of the current the primary side draws from the source: the primary current during t_on and,
//!   in the single- and two-switch stages, the magnetising current returned by the reset (K1);
//! - output: the AC part of the output inductor current, as the buck's (K2);
//! - clamp (active clamp only): the magnetising current swinging from +I_m/2 to −I_m/2 over the off-time (K3).

use crate::capacitors::{bank_currents, bank_voltage, peak_to_peak, BankResult, CapPart};
use crate::forward::{operate, Point, Spec, Variant};
use crate::ni_capacitors::{self as nc, need, standard_rating, Bank, Need, RIPPLE_POINTS};
use crate::waveform::Trace;

/// The E6 series, for the starting clamp capacitor.
const E6: [f64; 6] = [1.0, 1.5, 2.2, 3.3, 4.7, 6.8];

/// The smallest E6 value at or above `x` (> 0).
pub fn e6_up(x: f64) -> f64 {
    if !(x > 0.0) || !x.is_finite() {
        return 0.0;
    }
    let decade = 10f64.powf(x.log10().floor());
    for m in E6.iter().chain(&[10.0]) {
        let v = m * decade;
        if v >= x * (1.0 - 1e-9) {
            return v;
        }
    }
    10.0 * decade
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub input: Bank,
    pub output: Bank,
    /// The active clamp's clamp capacitor (kept, but not used, by the other stages).
    pub clamp: Bank,
    /// Allowed ripple, peak-to-peak: input as a share of Vin min, output of Vout, clamp of the clamp voltage at the
    /// same point (K5).
    pub ripple_in: f64,
    pub ripple_out: f64,
    pub ripple_clamp: f64,
    /// Allowed share of the rated voltage at the highest DC voltage (all banks).
    pub derating: f64,
}

impl Build {
    /// Starting banks (K8, GUESS typical parts; replace with datasheet values at the working DC bias): ceramics at
    /// the input, a polymer and a ceramic at the output (the buck family's), and one ceramic clamp capacitor of the
    /// E6 value at or above twice what its ripple limit needs. Ratings the next standard value above the voltage.
    pub fn new(spec: &Spec, l: f64) -> Self {
        let derating = 0.8;
        let ni = nc::Build::new(&spec.output_stage());
        let ripple_clamp = 0.1;
        let mut b = Build {
            input: Bank { parts: ni.input.parts, v_rated: standard_rating(spec.vin_max, derating) },
            output: ni.output,
            clamp: Bank { parts: Vec::new(), v_rated: 0.0 },
            ripple_in: ni.ripple_in,
            ripple_out: ni.ripple_out,
            ripple_clamp,
            derating,
        };
        let c = e6_up(2.0 * needs(spec, l, &b)[2].c);
        let c = if c > 0.0 { c } else { 100e-9 };
        b.clamp = Bank {
            parts: vec![CapPart { name: "Ceramic X7R".into(), count: 1, c, esr: 0.01, esr_lf: 0.0, esl: 1e-9, bias: Default::default(), i_rms_max: 0.0 }],
            v_rated: standard_rating(clamp_dc(spec, l), derating),
        };
        b
    }

    /// The banks this stage uses, with their sides.
    pub fn banks(&self, v: Variant) -> Vec<(Side, &Bank)> {
        let mut x = vec![(Side::Input, &self.input), (Side::Output, &self.output)];
        if v == Variant::ActiveClamp {
            x.push((Side::Clamp, &self.clamp));
        }
        x
    }
}

/// Highest clamp capacitor voltage, Vin min or max at full load (0 for the stages without one). V_c = Vin·D/(1 − D)
/// falls as Vin rises, so it is Vin min's.
pub fn clamp_dc(spec: &Spec, l: f64) -> f64 {
    if spec.variant != Variant::ActiveClamp {
        return 0.0;
    }
    [spec.vin_min, spec.vin_max].iter().map(|&v| operate(spec, l, v, 1.0).v_clamp).fold(0.0, f64::max)
}

/// The input, output and clamp capacitor currents over one period from t = 0 (each bank only sees their AC part;
/// the clamp's is empty for the stages without one).
pub fn traces(spec: &Spec, p: &Point) -> (Trace, Trace, Trace) {
    let t = 1.0 / spec.fsw;
    let n = spec.n;
    let o = &p.out;
    let (lo, hi) = if o.ccm { (o.inductor.min, o.inductor.max) } else { (0.0, o.inductor.max) };
    let on = p.t_on;
    let clamp = spec.variant == Variant::ActiveClamp;
    let (m0, m1) = if clamp { (-p.i_mag / 2.0, p.i_mag / 2.0) } else { (0.0, p.i_mag) };
    let mut input = vec![[0.0, lo / n + m0], [on, hi / n + m1], [on, 0.0]];
    if !clamp {
        // The reset current flows back into the source, from its start value to 0 over t_reset.
        let end = (on + p.t_reset).min(t);
        input.extend([[on, -p.reset.max], [end, -p.reset.max * (1.0 - (end - on) / p.t_reset.max(1e-30))], [end, 0.0]]);
    }
    input.push([t, 0.0]);
    let (_, output) = nc::traces(&spec.output_stage(), o);
    let clamp_tr = if clamp { vec![[0.0, 0.0], [on, 0.0], [on, p.i_mag / 2.0], [t, -p.i_mag / 2.0]] } else { Vec::new() };
    (input, output, clamp_tr)
}

/// What each bank needs at Vin min and max, full load (the larger capacitance, the smaller ESR): input, output,
/// clamp (zero need for the stages without one).
pub fn needs(spec: &Spec, l: f64, b: &Build) -> [Need; 3] {
    let worst = |a: Need, x: Need| Need { c: a.c.max(x.c), esr: a.esr.min(x.esr), i_pp: a.i_pp.max(x.i_pp), q_pp: a.q_pp.max(x.q_pp) };
    let zero = Need { c: 0.0, esr: f64::INFINITY, i_pp: 0.0, q_pp: 0.0 };
    [spec.vin_min, spec.vin_max].iter().fold([zero; 3], |[ni, no, nk], &vin| {
        let p = operate(spec, l, vin, 1.0);
        let (ti, to, tk) = traces(spec, &p);
        let nk = if tk.is_empty() { nk } else { worst(nk, need(&tk, b.ripple_clamp * p.v_clamp)) };
        [worst(ni, need(&ti, b.ripple_in * spec.vin_min)), worst(no, need(&to, b.ripple_out * spec.vout)), nk]
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub input: BankResult,
    pub output: BankResult,
    /// The clamp capacitor's (active clamp only).
    pub clamp: Option<BankResult>,
    /// Ripple voltage over one period (V; ESR and C, no ESL edge spikes) and its peak-to-peak.
    pub v_in: Trace,
    pub v_out: Trace,
    pub v_clamp: Trace,
    pub ripple_in: f64,
    pub ripple_out: f64,
    pub ripple_clamp: f64,
    /// RMS currents of the banks (A; the AC part of their traces).
    pub i_in: f64,
    pub i_out: f64,
    pub i_clamp: f64,
    /// ESR losses of all the banks.
    pub loss: f64,
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let b = &b.effective(p.vin, spec.vout, p.v_clamp);
    let period = 1.0 / spec.fsw;
    let (ti, to, tk) = traces(spec, p);
    let ripple = |parts: &[CapPart], tr: &Trace| if parts.is_empty() || tr.is_empty() { Vec::new() } else { bank_voltage(parts, tr, period, RIPPLE_POINTS) };
    let input = bank_currents(&b.input.parts, &ti, period, 0.0, 0.0);
    let output = bank_currents(&b.output.parts, &to, period, 0.0, 0.0);
    let clamp = (!tk.is_empty()).then(|| bank_currents(&b.clamp.parts, &tk, period, 0.0, 0.0));
    let (v_in, v_out, v_clamp) = (ripple(&b.input.parts, &ti), ripple(&b.output.parts, &to), ripple(&b.clamp.parts, &tk));
    let rms = |tr: &Trace| if tr.is_empty() { 0.0 } else { crate::capacitors::ac_rms2(tr).sqrt() };
    let loss = input.loss + output.loss + clamp.as_ref().map_or(0.0, |c| c.loss);
    Result {
        ripple_in: peak_to_peak(&v_in),
        ripple_out: peak_to_peak(&v_out),
        ripple_clamp: peak_to_peak(&v_clamp),
        i_in: rms(&ti),
        i_out: rms(&to),
        i_clamp: rms(&tk),
        input,
        output,
        clamp,
        v_in,
        v_out,
        v_clamp,
        loss,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Input,
    Output,
    Clamp,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Input => "Input",
            Side::Output => "Output",
            Side::Clamp => "Clamp",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    EmptyBank { side: Side },
    PartCurrent { side: Side, part: String, i: f64, limit: f64 },
    Ripple { side: Side, vin: f64, ripple: f64, limit: f64 },
    /// DC voltage above `derating` of the bank's rating.
    Voltage { side: Side, v: f64, limit: f64 },
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &Spec, l: f64, b: &Build) -> Vec<Problem> {
    let banks = b.banks(spec.variant);
    let mut v: Vec<Problem> = banks.iter().filter(|(_, k)| k.parts.is_empty()).map(|(side, _)| Problem::EmptyBank { side: *side }).collect();
    if !v.is_empty() {
        return v;
    }
    for (side, bank) in &banks {
        let dc = match side {
            Side::Input => spec.vin_max,
            Side::Output => spec.vout,
            Side::Clamp => clamp_dc(spec, l),
        };
        if bank.v_rated > 0.0 && dc > b.derating * bank.v_rated {
            v.push(Problem::Voltage { side: *side, v: dc, limit: b.derating * bank.v_rated });
        }
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let p = operate(spec, l, vin, 1.0);
        let r = evaluate(spec, b, &p);
        let results = [(Side::Input, &r.input), (Side::Output, &r.output)].into_iter().chain(r.clamp.as_ref().map(|c| (Side::Clamp, c)));
        for ((side, bank), (_, res)) in banks.iter().zip(results) {
            for (part, pr) in bank.parts.iter().zip(&res.parts) {
                if part.i_rms_max > 0.0 && pr.i_rms_each > part.i_rms_max && !v.iter().any(|x| matches!(x, Problem::PartCurrent { part: n, side: s, i, .. } if s == side && *n == part.name && *i >= pr.i_rms_each)) {
                    v.retain(|x| !matches!(x, Problem::PartCurrent { part: n, side: s, .. } if s == side && *n == part.name));
                    v.push(Problem::PartCurrent { side: *side, part: part.name.clone(), i: pr.i_rms_each, limit: part.i_rms_max });
                }
            }
        }
        let mut ripples = vec![(Side::Input, r.ripple_in, b.ripple_in * spec.vin_min), (Side::Output, r.ripple_out, b.ripple_out * spec.vout)];
        if r.clamp.is_some() {
            ripples.push((Side::Clamp, r.ripple_clamp, b.ripple_clamp * p.v_clamp));
        }
        for (side, ripple, limit) in ripples {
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
    use crate::forward::{suggest_l, suggest_lm, suggest_n};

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

    /// The input trace's AC RMS is the stage's input capacitor current (the reset current returned included); the
    /// output trace is the buck's; the clamp's is the clamp switch current. CCM and DCM, every variant.
    #[test]
    fn traces_match_the_stage() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.05)] {
                let p = operate(&s, l, vin, load);
                let (ti, to, tk) = traces(&s, &p);
                assert!((ac_rms2(&ti).sqrt() / p.i_cin_rms - 1.0).abs() < 1e-9, "{v:?} in {vin} {load}");
                assert!((ac_rms2(&to).sqrt() / p.out.i_cout_rms - 1.0).abs() < 1e-9, "{v:?} out {vin} {load}");
                if v == Variant::ActiveClamp {
                    assert!((ac_rms2(&tk).sqrt() / p.reset.rms - 1.0).abs() < 1e-9, "{v:?} clamp {vin} {load}");
                } else {
                    assert!(tk.is_empty());
                }
            }
        }
    }

    /// The clamp capacitor's charge swing is I_m·t_off/8 (a triangle through zero), so a pure capacitance ripples by
    /// I_m·t_off/(8·C); with V_c = Vin·D/(1 − D) and I_m = Vin·t_on/Lm that is t_off²/(8·Lm·C) of V_c (K4).
    #[test]
    fn clamp_by_hand() {
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let p = operate(&s, l, 48.0, 1.0);
        let t_off = 1.0 / s.fsw - p.t_on;
        let (_, _, tk) = traces(&s, &p);
        assert!((nc::charge_swing(&tk) / (p.i_mag * t_off / 8.0) - 1.0).abs() < 1e-9);
        let c = 1e-6;
        let share = nc::charge_swing(&tk) / c / p.v_clamp;
        assert!((share / (t_off * t_off / (8.0 * s.lm * c)) - 1.0).abs() < 1e-9, "{share}");
        // Its DC voltage is highest at Vin min.
        let (lo, hi) = (operate(&s, l, s.vin_min, 1.0).v_clamp, operate(&s, l, s.vin_max, 1.0).v_clamp);
        assert!(lo > hi && clamp_dc(&s, l) == lo, "{lo} {hi}");
    }

    /// A clamp bank of pure capacitance meets its "needed" capacitance at the limit (within the sampling).
    #[test]
    fn clamp_need_is_exact_for_pure_capacitance() {
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let mut b = Build::new(&s, l);
        let nk = needs(&s, l, &b)[2];
        b.clamp.parts = vec![CapPart { name: "ideal".into(), count: 1, c: nk.c, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        let worst = [s.vin_min, s.vin_max]
            .iter()
            .map(|&v| {
                let p = operate(&s, l, v, 1.0);
                evaluate(&s, &b, &p).ripple_clamp / (b.ripple_clamp * p.v_clamp)
            })
            .fold(0.0, f64::max);
        assert!((worst - 1.0).abs() < 0.02, "{worst}");
    }

    #[test]
    #[ignore]
    fn print_numbers() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let b = Build::new(&s, l);
            let n = needs(&s, l, &b);
            println!("{v:?}: clamp C {:?} rated {} dc {}", b.clamp.parts[0].c, b.clamp.v_rated, clamp_dc(&s, l));
            for (i, x) in n.iter().enumerate() {
                println!("  need {i}: C {:.4e} ESR {:.4e} ipp {:.4} qpp {:.4e}", x.c, x.esr, x.i_pp, x.q_pp);
            }
            for vin in [36.0, 48.0, 75.0] {
                let p = operate(&s, l, vin, 1.0);
                let r = evaluate(&s, &b, &p);
                println!("  {vin}: Iin {:.4} (stage {:.4}) Iout {:.4} Ik {:.4} rip in {:.4e} out {:.4e} k {:.4e} (Vc {:.3}) loss {:.4e} D {:.4} Im {:.4} treset {:.3e} ton {:.3e}",
                    r.i_in, p.i_cin_rms, r.i_out, r.i_clamp, r.ripple_in, r.ripple_out, r.ripple_clamp, p.v_clamp, r.loss, p.duty, p.i_mag, p.t_reset, p.t_on);
            }
        }
    }

    #[test]
    fn checks() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let mut b = Build::new(&s, l);
            assert_eq!(check(&s, l, &b), vec![], "{v:?}");
            assert_eq!(b.input.v_rated, 100.0);
            b.input.parts.clear();
            assert_eq!(check(&s, l, &b), vec![Problem::EmptyBank { side: Side::Input }]);
            b.input = Build::new(&s, l).input;
            b.input.v_rated = 80.0;
            assert!(check(&s, l, &b).contains(&Problem::Voltage { side: Side::Input, v: 75.0, limit: 64.0 }));
            b.input.v_rated = 100.0;
            b.output.parts[0].i_rms_max = 1e-3;
            assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::PartCurrent { side: Side::Output, .. })));
            b.output.parts[0].i_rms_max = 0.0;
            // The clamp bank counts only in the active clamp.
            b.clamp.parts.clear();
            let empty = check(&s, l, &b).contains(&Problem::EmptyBank { side: Side::Clamp });
            assert_eq!(empty, v == Variant::ActiveClamp, "{v:?}");
            if v == Variant::ActiveClamp {
                b.clamp = Build::new(&s, l).clamp;
                b.clamp.parts[0].c /= 10.0;
                assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::Ripple { side: Side::Clamp, .. })));
            }
        }
        for (x, e) in [(0.12e-6, 0.15e-6), (4.7e-9, 4.7e-9), (7.0e-6, 10e-6), (1.0e-6, 1.0e-6)] {
            assert!((e6_up(x) / e - 1.0).abs() < 1e-12, "{x}: {}", e6_up(x));
        }
    }
}
