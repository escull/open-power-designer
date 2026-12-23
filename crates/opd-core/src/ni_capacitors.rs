// SPDX-License-Identifier: GPL-3.0-or-later
//! Capacitors of the non-isolated stages (slice 2, tab 5): one input and one output bank, each a set of parallel
//! parts with the current shared over the harmonics of the real waveform and the ripple from the bank's impedance
//! (the flyback's `capacitors::bank_currents` / `bank_voltage`), plus what the design needs (capacitance, ESR),
//! voltage ratings and the checks. Design note `design/ni_capacitors.md` (assumptions A1-A9 there). SI units.
//!
//! The capacitor currents come from the stage's ideal waveforms (`nonisolated::Point`): the input bank takes the
//! AC part of the current the switch side draws (A1: the source supplies only its average); the output bank takes
//! the AC part of the current the rectifier side delivers (A2: the load draws a constant current).

use crate::capacitors::{bank_currents, bank_voltage, peak_to_peak, BankResult, CapPart, Cx};
use crate::nonisolated::{operate, Point, Spec};
use crate::topology::Topology;
use crate::waveform::Trace;

/// Samples per period for the ripple (the checks and the tab use the same, so their numbers agree).
pub const RIPPLE_POINTS: usize = 400;

/// Standard capacitor voltage ratings (V), for the starting banks.
pub const STANDARD_RATINGS: [f64; 16] = [4.0, 6.3, 10.0, 16.0, 25.0, 35.0, 50.0, 63.0, 80.0, 100.0, 160.0, 200.0, 250.0, 400.0, 450.0, 630.0];

/// The smallest standard rating with `v` at most `derating` of it (the largest one when none is enough).
pub fn standard_rating(v: f64, derating: f64) -> f64 {
    STANDARD_RATINGS.iter().copied().find(|r| v <= derating * r).unwrap_or(STANDARD_RATINGS[STANDARD_RATINGS.len() - 1])
}

/// Parallel parts and the voltage rating of the lowest-rated one.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Bank {
    pub parts: Vec<CapPart>,
    /// Rated voltage (V; 0 = not checked).
    pub v_rated: f64,
}

impl Bank {
    pub fn capacitance(&self) -> f64 {
        self.parts.iter().map(|p| p.c * p.count as f64).sum()
    }

    /// Effective series resistance of the whole bank at `f`: the real part of the parallel impedance (A4). Not the
    /// parallel of the parts' ESRs: a part whose reactance is large at `f` takes little current and adds little.
    pub fn esr_at(&self, f: f64) -> Option<f64> {
        if self.parts.is_empty() || f <= 0.0 {
            return None;
        }
        let y = self.parts.iter().fold(Cx::new(0.0, 0.0), |a, p| a.add(Cx::ONE.div(p.z(f, false))));
        Some(Cx::ONE.div(y).re)
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub input: Bank,
    pub output: Bank,
    /// Allowed ripple, peak-to-peak: output as a share of Vout, input as a share of Vin min.
    pub ripple_out: f64,
    pub ripple_in: f64,
    /// Allowed share of the rated voltage at the highest DC voltage.
    pub derating: f64,
}

impl Build {
    /// Starting banks (A8, GUESS typical parts; replace with datasheet values at the working DC bias): ceramics
    /// at the input, a polymer and a ceramic at the output, ratings the next standard value above the voltage.
    pub fn new(spec: &Spec) -> Self {
        let derating = 0.8;
        let ceramic = |c: f64| CapPart { name: "Ceramic X7R".into(), count: 2, c, esr: 0.003, esr_lf: 0.0, esl: 1e-9, bias: Default::default(), i_rms_max: 0.0 };
        let polymer = CapPart { name: "Polymer".into(), count: 1, c: 100e-6, esr: 0.015, esr_lf: 0.0, esl: 3e-9, bias: Default::default(), i_rms_max: 0.0 };
        let (v_in, v_out) = (spec.vin_max, spec.vout);
        Build {
            input: Bank { parts: vec![ceramic(4.7e-6)], v_rated: standard_rating(v_in, derating) },
            output: Bank { parts: vec![polymer, CapPart { count: 1, ..ceramic(22e-6) }], v_rated: standard_rating(v_out, derating) },
            ripple_out: 0.01,
            ripple_in: 0.02,
            derating,
        }
    }
}

/// The input and output capacitor currents over one period from t = 0 (the bank only sees their AC part).
pub fn traces(spec: &Spec, p: &Point) -> (Trace, Trace) {
    let t = 1.0 / spec.fsw;
    let (on, off) = (p.t_on, p.t_on + p.t_off);
    let lo = if p.ccm { p.inductor.min } else { 0.0 };
    let hi = p.inductor.max;
    let inductor = vec![[0.0, lo], [on, hi], [off, lo], [t, lo]];
    let on_only = vec![[0.0, lo], [on, hi], [on, 0.0], [t, 0.0]];
    let off_only = vec![[0.0, 0.0], [on, 0.0], [on, hi], [off, lo], [off, 0.0], [t, 0.0]];
    match spec.topology {
        Topology::Buck | Topology::SyncBuck => (on_only, inductor),
        Topology::Boost => (inductor, off_only),
        _ => (on_only, off_only),
    }
}

/// Peak-to-peak swing of the charge ∫(i − ī)dt of a piecewise-linear current over one period (exact: the extremes
/// of the integral are at the trace's corners or where the current crosses its average). A bank of pure
/// capacitance C ripples by this / C.
pub fn charge_swing(tr: &Trace) -> f64 {
    let span = tr.last().map_or(0.0, |p| p[0]) - tr.first().map_or(0.0, |p| p[0]);
    if span <= 0.0 {
        return 0.0;
    }
    let avg = tr.windows(2).map(|w| (w[1][0] - w[0][0]) * (w[0][1] + w[1][1]) / 2.0).sum::<f64>() / span;
    let (mut q, mut lo, mut hi) = (0.0f64, 0.0f64, 0.0f64);
    for w in tr.windows(2) {
        let ([t0, y0], [t1, y1]) = (w[0], w[1]);
        let dt = t1 - t0;
        if dt <= 0.0 {
            continue;
        }
        let (a, b) = (y0 - avg, y1 - avg);
        // Crossing inside the piece: the integral turns there.
        if a * b < 0.0 {
            let x = dt * a / (a - b);
            let qx = q + a * x / 2.0;
            lo = lo.min(qx);
            hi = hi.max(qx);
        }
        q += dt * (a + b) / 2.0;
        lo = lo.min(q);
        hi = hi.max(q);
    }
    hi - lo
}

/// Peak-to-peak of a current trace.
fn current_pp(tr: &Trace) -> f64 {
    let (lo, hi) = tr.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
    if hi >= lo { hi - lo } else { 0.0 }
}

/// What a bank needs for its ripple limit `dv` (V p-p): capacitance alone (no ESR) and ESR alone (no capacitive
/// ripple). A real bank needs both with margin (A6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Need {
    pub c: f64,
    pub esr: f64,
    /// Peak-to-peak capacitor current and charge swing it was worked out from.
    pub i_pp: f64,
    pub q_pp: f64,
}

pub fn need(tr: &Trace, dv: f64) -> Need {
    let (q_pp, i_pp) = (charge_swing(tr), current_pp(tr));
    Need { c: q_pp / dv, esr: if i_pp > 0.0 { dv / i_pp } else { f64::INFINITY }, i_pp, q_pp }
}

/// The larger capacitance and the smaller ESR of Vin min and max at full load: (input, output).
pub fn needs(spec: &Spec, l: f64, b: &Build) -> (Need, Need) {
    let worst = |a: Need, x: Need| Need { c: a.c.max(x.c), esr: a.esr.min(x.esr), i_pp: a.i_pp.max(x.i_pp), q_pp: a.q_pp.max(x.q_pp) };
    let zero = Need { c: 0.0, esr: f64::INFINITY, i_pp: 0.0, q_pp: 0.0 };
    [spec.vin_min, spec.vin_max].iter().fold((zero, zero), |(ni, no), &vin| {
        let (ti, to) = traces(spec, &operate(spec, l, vin, 1.0));
        (worst(ni, need(&ti, b.ripple_in * spec.vin_min)), worst(no, need(&to, b.ripple_out * spec.vout)))
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub input: BankResult,
    pub output: BankResult,
    /// Ripple voltage over one period (V; ESR and C, no ESL edge spikes) and its peak-to-peak.
    pub v_in: Trace,
    pub v_out: Trace,
    pub ripple_in: f64,
    pub ripple_out: f64,
    /// ESR losses of both banks.
    pub loss: f64,
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let b = &b.effective(p.vin, spec.vout);
    let period = 1.0 / spec.fsw;
    let (ti, to) = traces(spec, p);
    let input = bank_currents(&b.input.parts, &ti, period, 0.0, 0.0);
    let output = bank_currents(&b.output.parts, &to, period, 0.0, 0.0);
    let v_in = if b.input.parts.is_empty() { Vec::new() } else { bank_voltage(&b.input.parts, &ti, period, RIPPLE_POINTS) };
    let v_out = if b.output.parts.is_empty() { Vec::new() } else { bank_voltage(&b.output.parts, &to, period, RIPPLE_POINTS) };
    let loss = input.loss + output.loss;
    Result { ripple_in: peak_to_peak(&v_in), ripple_out: peak_to_peak(&v_out), input, output, v_in, v_out, loss }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Input,
    Output,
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
    let mut v = Vec::new();
    for (side, bank) in [(Side::Input, &b.input), (Side::Output, &b.output)] {
        if bank.parts.is_empty() {
            v.push(Problem::EmptyBank { side });
        }
    }
    if !v.is_empty() {
        return v;
    }
    for (side, bank, dc) in [(Side::Input, &b.input, spec.vin_max), (Side::Output, &b.output, spec.vout)] {
        if bank.v_rated > 0.0 && dc > b.derating * bank.v_rated {
            v.push(Problem::Voltage { side, v: dc, limit: b.derating * bank.v_rated });
        }
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let r = evaluate(spec, b, &operate(spec, l, vin, 1.0));
        for (side, bank, res) in [(Side::Input, &b.input, &r.input), (Side::Output, &b.output, &r.output)] {
            for (p, pr) in bank.parts.iter().zip(&res.parts) {
                if p.i_rms_max > 0.0 && pr.i_rms_each > p.i_rms_max && !v.iter().any(|x| matches!(x, Problem::PartCurrent { part, side: s, i, .. } if *s == side && *part == p.name && *i >= pr.i_rms_each)) {
                    v.retain(|x| !matches!(x, Problem::PartCurrent { part, side: s, .. } if *s == side && *part == p.name));
                    v.push(Problem::PartCurrent { side, part: p.name.clone(), i: pr.i_rms_each, limit: p.i_rms_max });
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
    use crate::capacitors::ac_rms2;
    use crate::nonisolated::suggest_l;

    fn spec(topology: Topology, vin: (f64, f64), vout: f64, iout: f64) -> Spec {
        Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    fn all() -> Vec<Spec> {
        vec![
            spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0),
            spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7),
        ]
    }

    /// The traces' AC RMS is the power stage's capacitor RMS current, in CCM and DCM.
    #[test]
    fn traces_match_the_stage() {
        for s in all() {
            let l = suggest_l(&s);
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.05)] {
                let p = operate(&s, l, vin, load);
                let (ti, to) = traces(&s, &p);
                assert!((ac_rms2(&ti).sqrt() / p.i_cin_rms - 1.0).abs() < 1e-9, "{:?} in {vin} {load}", s.topology);
                assert!((ac_rms2(&to).sqrt() / p.i_cout_rms - 1.0).abs() < 1e-9, "{:?} out {vin} {load}", s.topology);
            }
        }
    }

    /// A ceramic on the X7R curve keeps less capacitance at its DC voltage, so the input ripple grows by about that
    /// factor; with the choice Off nothing changes (maintainer 2026-11-14).
    #[test]
    fn dc_bias_raises_the_ripple() {
        use crate::capacitors::Bias;
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let l = suggest_l(&s);
        let p = operate(&s, l, 60.0, 1.0);
        let off = Build::new(&s);
        let mut x7r = off.clone();
        for part in &mut x7r.input.parts {
            part.bias = Bias::X7R;
        }
        let (a, b) = (evaluate(&s, &off, &p), evaluate(&s, &x7r, &p));
        assert!(b.ripple_in > 1.3 * a.ripple_in, "{} {}", a.ripple_in, b.ripple_in);
        assert!((b.ripple_out / a.ripple_out - 1.0).abs() < 1e-12, "the output bank was left alone");
        // The bank's working capacitance at 60 V DC on its rating.
        let c_off = off.input.capacitance();
        let r = 60.0 / off.input.v_rated;
        let c_x7r = crate::capacitors::biased(&x7r.input.parts, 60.0, x7r.input.v_rated).iter().map(|q| q.c * q.count as f64).sum::<f64>();
        assert!((c_x7r / c_off - 1.0 / (1.0 + 1.5 * r * r)).abs() < 1e-12);
    }

    /// The charge swing gives the textbook capacitances: buck output ΔI/(8f), boost output Io·D/f.
    #[test]
    fn charge_swing_by_hand() {
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        let (_, to) = traces(&s, &p);
        let di = p.inductor.max - p.inductor.min;
        assert!((charge_swing(&to) / (di / (8.0 * s.fsw)) - 1.0).abs() < 1e-9);
        let s = spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0);
        let p = operate(&s, suggest_l(&s), 12.0, 1.0);
        assert!(p.ccm);
        let (_, to) = traces(&s, &p);
        // The textbook Io·D/f (load fed by the capacitor alone during t_on) is the lower bound: the off-time ramp
        // above Io keeps charging it a little longer, so the exact swing is slightly larger.
        let q = charge_swing(&to);
        assert!(q >= 2.0 * p.t_on * (1.0 - 1e-12) && q < 2.0 * p.t_on * 1.1, "{q} vs {}", 2.0 * p.t_on);
    }

    /// A bank of pure capacitance meets its "needed" capacitance exactly at the limit.
    #[test]
    fn need_is_exact_for_pure_capacitance() {
        let s = spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        let (_, no) = needs(&s, l, &b);
        b.output.parts = vec![CapPart { name: "ideal".into(), count: 1, c: no.c, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        let worst = [s.vin_min, s.vin_max].iter().map(|&v| evaluate(&s, &b, &operate(&s, l, v, 1.0)).ripple_out).fold(0.0, f64::max);
        // Sampled at 400 points with Lanczos-smoothed harmonics: within 2 % of the limit.
        assert!((worst / (b.ripple_out * s.vout) - 1.0).abs() < 0.02, "{worst}");
    }

    #[test]
    fn checks() {
        for s in all() {
            let l = suggest_l(&s);
            let mut b = Build::new(&s);
            assert!(!check(&s, l, &b).iter().any(|p| matches!(p, Problem::Voltage { .. })), "{:?}", s.topology);
            b.output.v_rated = s.vout;
            b.input.parts.clear();
            assert_eq!(check(&s, l, &b), vec![Problem::EmptyBank { side: Side::Input }]);
            b.input = Build::new(&s).input;
            assert!(check(&s, l, &b).contains(&Problem::Voltage { side: Side::Output, v: s.vout, limit: 0.8 * s.vout }));
            b.output.parts[0].i_rms_max = 1e-3;
            assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::PartCurrent { side: Side::Output, .. })));
        }
        assert_eq!(standard_rating(12.0, 0.8), 16.0);
        // Bank ESR at f: one part type is its ESR / count; polymer ∥ ceramic is above the parallel of the ESRs.
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let b = Build::new(&s);
        assert!((b.input.esr_at(300e3).unwrap() - 0.0015).abs() < 1e-12);
        let e = b.output.esr_at(300e3).unwrap();
        assert!(e > 0.015 * 0.003 / 0.018 && e < 0.015, "{e}");
        assert_eq!(standard_rating(60.0, 0.8), 80.0);
    }
}
