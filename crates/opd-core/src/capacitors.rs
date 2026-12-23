// SPDX-License-Identifier: GPL-3.0-or-later
//! Capacitors (tab 5, design note `design/flyback_capacitors.md`): banks of parallel parts at the input and
//! at every output, with the current shared over all harmonics of the real waveform, ESR losses and voltage
//! ripple; and the bulk capacitor behind a rectified AC line.

use std::f64::consts::PI;

use crate::flyback::{OperatingPoint, Spec};
use crate::waveform::{waveforms, Trace};

/// A complex number (just what the impedance sums need).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cx {
    pub re: f64,
    pub im: f64,
}

impl Cx {
    pub const ONE: Cx = Cx { re: 1.0, im: 0.0 };
    pub fn abs2(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
    pub fn abs(self) -> f64 {
        self.abs2().sqrt()
    }
    pub fn add(self, o: Cx) -> Cx {
        Cx { re: self.re + o.re, im: self.im + o.im }
    }
    pub fn mul(self, o: Cx) -> Cx {
        Cx { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
    pub fn div(self, o: Cx) -> Cx {
        let d = o.abs2();
        Cx { re: (self.re * o.re + self.im * o.im) / d, im: (self.im * o.re - self.re * o.im) / d }
    }
    pub fn new(re: f64, im: f64) -> Cx {
        Cx { re, im }
    }
    pub fn scale(self, k: f64) -> Cx {
        Cx { re: self.re * k, im: self.im * k }
    }
    pub fn inv(self) -> Cx {
        Cx::ONE.div(self)
    }
    /// Phase angle (rad, −π..π].
    pub fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }
}

/// One capacitor type in a bank: `count` identical parts in parallel. Values per part.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CapPart {
    pub name: String,
    pub count: u32,
    pub c: f64,
    /// ESR at the switching frequency, and at twice the line frequency (bulk capacitors; 0 = the same).
    pub esr: f64,
    pub esr_lf: f64,
    pub esl: f64,
    /// How the capacitance falls with the DC voltage across the part (ceramics). `Off`: `c` is the value to use.
    #[cfg_attr(feature = "serde", serde(default))]
    pub bias: Bias,
    /// Ripple current rating per part (A RMS; 0 = not checked).
    pub i_rms_max: f64,
}

/// DC-bias behaviour of a part's capacitance (maintainer 2026-11-14: a choice per part).
///
/// `Off`: the capacitance box already is the working value (for example typed from the datasheet's DC-bias curve).
/// The curves are generic and GUESSES, not data for any part: with `r` = DC voltage / rated voltage the capacitance is
/// `c / (1 + k r^2)`, k = 1.5 for X7R (about 73 % left at half the rating, 40 % at the rating), 3 for X5R (57 % / 25 %),
/// and C0G / NP0 stays within 1 %. Real parts differ a lot with case size and voltage class: type the datasheet value
/// and leave this Off when it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Bias {
    #[default]
    Off,
    X7R,
    X5R,
    C0G,
}

impl Bias {
    pub const ALL: [Bias; 4] = [Bias::Off, Bias::X7R, Bias::X5R, Bias::C0G];

    pub fn name(self) -> &'static str {
        match self {
            Bias::Off => "Off (C as typed)",
            Bias::X7R => "X7R curve",
            Bias::X5R => "X5R curve",
            Bias::C0G => "C0G / NP0",
        }
    }

    /// The share of the nominal capacitance left at `v_dc` on a part rated `v_rated` (1 when either is unknown).
    pub fn retained(self, v_dc: f64, v_rated: f64) -> f64 {
        if self == Bias::Off || v_rated <= 0.0 || v_dc <= 0.0 {
            return 1.0;
        }
        let r = (v_dc / v_rated).min(1.5);
        match self {
            Bias::Off => 1.0,
            Bias::X7R => 1.0 / (1.0 + 1.5 * r * r),
            Bias::X5R => 1.0 / (1.0 + 3.0 * r * r),
            Bias::C0G => 1.0 - 0.01 * r.min(1.0),
        }
    }
}

/// The parts of a bank with the DC-bias loss applied: each part's `c` becomes its working capacitance at `v_dc` and its
/// `bias` is switched Off (so nothing is derated twice). Parts with `Bias::Off` are returned unchanged.
pub fn biased(parts: &[CapPart], v_dc: f64, v_rated: f64) -> Vec<CapPart> {
    parts.iter().map(|p| CapPart { c: p.c * p.bias.retained(v_dc, v_rated), bias: Bias::Off, ..p.clone() }).collect()
}

impl CapPart {
    /// Impedance of all `count` parts in parallel at `f`; `lf` selects the low-frequency ESR.
    pub fn z(&self, f: f64, lf: bool) -> Cx {
        let esr = if lf && self.esr_lf > 0.0 { self.esr_lf } else { self.esr };
        let w = 2.0 * PI * f;
        let n = self.count.max(1) as f64;
        Cx { re: esr / n, im: (w * self.esl - 1.0 / (w * self.c)) / n }
    }

    fn esr_at(&self, lf: bool) -> f64 {
        if lf && self.esr_lf > 0.0 { self.esr_lf } else { self.esr }
    }
}

/// Exact Fourier coefficients c_1..c_n (complex, two-sided) of a piecewise-linear periodic trace given
/// over one period from t = 0. Per linear piece y = y0 + s·(t − t0): ∫ y·e^(−jωt) dt = [e^(−jωt)·(j·y/ω + s/ω²)].
pub fn harmonics(tr: &Trace, period: f64, n: usize) -> Vec<Cx> {
    (1..=n)
        .map(|k| {
            let w = 2.0 * PI * k as f64 / period;
            let f = |t: f64, y: f64, s: f64| Cx { re: (w * t).cos(), im: -(w * t).sin() }.mul(Cx { re: s / (w * w), im: y / w });
            let mut sum = Cx { re: 0.0, im: 0.0 };
            for p in tr.windows(2) {
                let ([t0, y0], [t1, y1]) = (p[0], p[1]);
                // A step written as two points a rounding error apart is a step: a slope over so short a piece would drown the sum in cancellation.
                if t1 - t0 > 1e-12 * period {
                    let s = (y1 - y0) / (t1 - t0);
                    let d = f(t1, y1, s).add(Cx { re: -f(t0, y0, s).re, im: -f(t0, y0, s).im });
                    sum = sum.add(d);
                }
            }
            Cx { re: sum.re / period, im: sum.im / period }
        })
        .collect()
}

/// AC part of the mean square of a piecewise-linear trace over its span (exact).
pub fn ac_rms2(tr: &Trace) -> f64 {
    let span = tr.last().map_or(0.0, |p| p[0]) - tr.first().map_or(0.0, |p| p[0]);
    if span <= 0.0 {
        return 0.0;
    }
    let (mut m1, mut m2) = (0.0, 0.0);
    for p in tr.windows(2) {
        let ([t0, y0], [t1, y1]) = (p[0], p[1]);
        let dt = t1 - t0;
        m1 += dt * (y0 + y1) / 2.0;
        m2 += dt * (y0 * y0 + y0 * y1 + y1 * y1) / 3.0;
    }
    let mean = m1 / span;
    (m2 / span - mean * mean).max(0.0)
}

/// Harmonics used for sharing and ripple; the rest of the RMS (the tail) is shared like the last one.
pub const HARMONICS: usize = 200;

/// One part type's results (all `count` parts together unless said otherwise).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartResult {
    /// Switching-frequency (and harmonics) and line-frequency RMS current, total of the parts.
    pub i_hf: f64,
    pub i_lf: f64,
    /// RMS current per part (both parts of the spectrum).
    pub i_rms_each: f64,
    /// ESR loss of all the parts of this type.
    pub loss: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BankResult {
    pub parts: Vec<PartResult>,
    pub loss: f64,
}

/// Share the AC current `tr` (one switching period) and a line-frequency current `i_lf` at `f_lf` (bulk
/// ripple; 0 for none) between the parts of a bank. Each harmonic divides as Z_bank / Z_part.
pub fn bank_currents(parts: &[CapPart], tr: &Trace, period: f64, i_lf: f64, f_lf: f64) -> BankResult {
    let mut hf2 = vec![0.0; parts.len()];
    let c = harmonics(tr, period, HARMONICS);
    let shares = |f: f64, lf: bool| -> Vec<f64> {
        let y: Vec<Cx> = parts.iter().map(|p| Cx::ONE.div(p.z(f, lf))).collect();
        let total = y.iter().fold(Cx { re: 0.0, im: 0.0 }, |a, b| a.add(*b));
        y.iter().map(|yk| yk.div(total).abs2()).collect()
    };
    let mut covered = 0.0;
    for (k, ck) in c.iter().enumerate() {
        let i2 = 2.0 * ck.abs2();
        covered += i2;
        for (h, s) in hf2.iter_mut().zip(shares((k + 1) as f64 / period, false)) {
            *h += i2 * s;
        }
    }
    let tail = (ac_rms2(tr) - covered).max(0.0);
    for (h, s) in hf2.iter_mut().zip(shares((HARMONICS + 1) as f64 / period, false)) {
        *h += tail * s;
    }
    let lf_shares = if i_lf > 0.0 { shares(f_lf, true) } else { vec![0.0; parts.len()] };
    let results: Vec<PartResult> = parts
        .iter()
        .zip(&hf2)
        .zip(&lf_shares)
        .map(|((p, &h2), &s)| {
            let l2 = i_lf * i_lf * s;
            let n = p.count.max(1) as f64;
            PartResult {
                i_hf: h2.sqrt(),
                i_lf: l2.sqrt(),
                i_rms_each: ((h2 + l2) / (n * n)).sqrt(),
                // Each of the n parts carries 1/n of the current: n·(I/n)²·ESR = I²·ESR/n.
                loss: (h2 * p.esr_at(false) + l2 * p.esr_at(true)) / n,
            }
        })
        .collect();
    BankResult { loss: results.iter().map(|r| r.loss).sum(), parts: results }
}

/// The bank's ripple voltage over one switching period for the AC current `tr` (harmonics only, no DC),
/// sampled at `points` instants: v = Σ 2·Re(σ_n·c_n·Z_n·e^(jω_n t)). Without the ESL: the ideal current
/// steps would turn it into edge spikes that depend on the switching speed and layout (like a
/// bandwidth-limited ripple measurement). σ_n = Lanczos factors, so the ESR steps do not ring.
pub fn bank_voltage(parts: &[CapPart], tr: &Trace, period: f64, points: usize) -> Trace {
    let c = harmonics(tr, period, HARMONICS);
    let no_esl: Vec<CapPart> = parts.iter().map(|p| CapPart { esl: 0.0, ..p.clone() }).collect();
    let z: Vec<Cx> = (1..=HARMONICS)
        .map(|k| {
            let f = k as f64 / period;
            let y = no_esl.iter().fold(Cx { re: 0.0, im: 0.0 }, |a, p| a.add(Cx::ONE.div(p.z(f, false))));
            // No parts (or none conducting): no ripple voltage rather than NaN.
            if y.abs2() > 0.0 { Cx::ONE.div(y) } else { Cx { re: 0.0, im: 0.0 } }
        })
        .collect();
    let sigma = |k: usize| {
        let x = PI * k as f64 / (HARMONICS + 1) as f64;
        x.sin() / x
    };
    let cz: Vec<Cx> = c.iter().zip(&z).enumerate().map(|(k, (a, b))| {
        let v = a.mul(*b);
        let s = sigma(k + 1);
        Cx { re: v.re * s, im: v.im * s }
    }).collect();
    (0..=points)
        .map(|i| {
            let t = period * i as f64 / points as f64;
            // e^(jkθ) by repeated multiplication with e^(jθ): one sin / cos per instant, not per harmonic.
            let theta = 2.0 * PI * t / period;
            let step = Cx { re: theta.cos(), im: theta.sin() };
            let mut e = step;
            let mut v = 0.0;
            for a in &cz {
                v += 2.0 * (a.re * e.re - a.im * e.im);
                e = e.mul(step);
            }
            [t, v]
        })
        .collect()
}

/// Peak-to-peak of a sampled trace.
pub fn peak_to_peak(tr: &Trace) -> f64 {
    let (lo, hi) = tr.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
    if hi >= lo { hi - lo } else { 0.0 }
}

/// A rectified AC line in front of the converter.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AcInput {
    /// Lowest line voltage (V RMS) and frequency (Hz).
    pub vac_min: f64,
    pub f_line: f64,
    /// Bridge drop (two diodes, V).
    pub v_bridge: f64,
    /// Hold-up time from the line peak down to the converter's minimum input (s; 0 = none).
    pub hold_up: f64,
}

/// Bulk capacitor requirement at the lowest line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bulk {
    pub v_pk: f64,
    /// The converter's minimum input = the lowest bulk voltage allowed.
    pub v_min: f64,
    pub t_discharge: f64,
    pub c_ripple: f64,
    pub c_hold_up: f64,
    pub c_required: f64,
}

/// Capacitance needed so the bulk voltage stays above `v_min` (energy balance over the discharge, as is usual
/// eq. 13) and, if asked, holds up for `hold_up`. `None` when the line peak is not above `v_min`.
pub fn bulk_required(ac: &AcInput, v_min: f64, p_in: f64) -> Option<Bulk> {
    let v_pk = 2f64.sqrt() * ac.vac_min - ac.v_bridge;
    if !(v_pk > v_min && v_min > 0.0 && ac.f_line > 0.0) {
        return None;
    }
    let f = ac.f_line;
    let t_discharge = 1.0 / (4.0 * f) + (v_min / v_pk).asin() / (2.0 * PI * f);
    let de = v_pk * v_pk - v_min * v_min;
    let c_ripple = 2.0 * p_in * t_discharge / de;
    let c_hold_up = 2.0 * p_in * ac.hold_up / de;
    Some(Bulk { v_pk, v_min, t_discharge, c_ripple, c_hold_up, c_required: c_ripple.max(c_hold_up) })
}

/// Line-frequency ripple of a bulk capacitance `c` with a constant-power load `p_in` behind an ideal bridge
/// (no line impedance): returns (capacitor RMS current, lowest bulk voltage). Discharge from the peak:
/// v² = V_pk² − 2·P·τ/C until it meets the next half-sine; then the capacitor current is C·dv/dt of the
/// sine up to the peak. Exact integrals: ∫(P/v)² dτ = (P·C/2)·ln(V_pk²/V_min²) and
/// ∫(C·V_pk·ω·sin ωτ)² dτ = (C·V_pk)²·ω·[x/2 − sin 2x/4].
pub fn bulk_ripple(ac: &AcInput, c: f64, p_in: f64) -> Option<(f64, f64)> {
    let v_pk = 2f64.sqrt() * ac.vac_min - ac.v_bridge;
    let w = 2.0 * PI * ac.f_line;
    if !(v_pk > 0.0 && c > 0.0 && p_in > 0.0 && w > 0.0) {
        return None;
    }
    let half = PI / w;
    let gap = |tau: f64| v_pk * (w * tau).cos().abs() - (v_pk * v_pk - 2.0 * p_in * tau / c).max(0.0).sqrt();
    // The rising half-sine meets the discharge curve between the zero crossing and the next peak.
    let (mut lo, mut hi) = (0.5 * half, half);
    if gap(lo) > 0.0 || gap(hi) < 0.0 {
        return None;
    }
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if gap(mid) < 0.0 { lo = mid } else { hi = mid }
    }
    let tau = 0.5 * (lo + hi);
    let v_min = v_pk * (w * tau).cos().abs();
    let prim = |x: f64| x / 2.0 - (2.0 * x).sin() / 4.0;
    let charge = (c * v_pk).powi(2) * w * (prim(PI) - prim(w * tau));
    let discharge = 0.5 * p_in * c * (v_pk * v_pk / (v_min * v_min)).ln();
    Some((((charge + discharge) / half).sqrt(), v_min))
}

/// Everything chosen on the capacitors tab.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    /// `None`: DC input (no bulk ripple).
    pub ac: Option<AcInput>,
    pub input: Vec<CapPart>,
    /// One bank per output, in output order.
    pub outputs: Vec<Vec<CapPart>>,
    /// Allowed output ripple, peak-to-peak, as a fraction of Vout.
    pub ripple_limit: f64,
}

impl Build {
    /// Starting parts (GUESS, typical values; replace with datasheet values).
    pub fn new(n_outputs: usize) -> Self {
        Build {
            ac: Some(AcInput { vac_min: 85.0, f_line: 47.0, v_bridge: 2.0, hold_up: 0.0 }),
            input: vec![CapPart { name: "Electrolytic 400 V".into(), count: 1, c: 220e-6, esr: 0.15, esr_lf: 0.6, esl: 20e-9, bias: Default::default(), i_rms_max: 0.0 }],
            outputs: vec![Self::output_bank(); n_outputs],
            ripple_limit: 0.01,
        }
    }

    pub fn output_bank() -> Vec<CapPart> {
        vec![
            CapPart { name: "Polymer".into(), count: 2, c: 470e-6, esr: 0.008, esr_lf: 0.0, esl: 5e-9, bias: Default::default(), i_rms_max: 0.0 },
            CapPart { name: "Ceramic".into(), count: 1, c: 10e-6, esr: 0.003, esr_lf: 0.0, esl: 2e-9, bias: Default::default(), i_rms_max: 0.0 },
        ]
    }

    pub fn input_capacitance(&self) -> f64 {
        self.input.iter().map(|p| p.c * p.count as f64).sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub bulk: Option<Bulk>,
    /// Bulk RMS current and lowest bulk voltage with the input bank's capacitance.
    pub bulk_ripple: Option<(f64, f64)>,
    pub input: BankResult,
    pub outputs: Vec<BankResult>,
    pub loss: f64,
}

/// The capacitor currents and losses at operating point `op`; `p_in` is the converter's input power
/// (for the bulk capacitor: output plus losses).
pub fn evaluate(spec: &Spec, build: &Build, op: &OperatingPoint, p_in: f64) -> Result {
    let period = 1.0 / spec.fsw;
    let w = waveforms(op, 1);
    let bulk = build.ac.as_ref().and_then(|ac| bulk_required(ac, spec.vin_min, p_in));
    let bulk_ripple = build.ac.as_ref().and_then(|ac| bulk_ripple(ac, build.input_capacitance(), p_in));
    let (i_lf, f_lf) = match (&build.ac, bulk_ripple) {
        (Some(ac), Some((i, _))) => (i, 2.0 * ac.f_line),
        _ => (0.0, 0.0),
    };
    let input = bank_currents(&build.input, &w.primary, period, i_lf, f_lf);
    let outputs: Vec<BankResult> =
        build.outputs.iter().zip(&w.secondaries).map(|(parts, tr)| bank_currents(parts, tr, period, 0.0, 0.0)).collect();
    let loss = input.loss + outputs.iter().map(|b| b.loss).sum::<f64>();
    Result { bulk, bulk_ripple, input, outputs, loss }
}

/// Samples per period for the output ripple (the checks and the tab use the same, so their numbers agree).
pub const RIPPLE_POINTS: usize = 400;

/// Output ripple (peak-to-peak) of every output at `op`, from `points` samples of the period.
pub fn output_ripple(spec: &Spec, build: &Build, op: &OperatingPoint, points: usize) -> Vec<f64> {
    let period = 1.0 / spec.fsw;
    let w = waveforms(op, 1);
    build.outputs.iter().zip(&w.secondaries).map(|(parts, tr)| peak_to_peak(&bank_voltage(parts, tr, period, points))).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Input bank (`output` = None) or an output bank.
    PartCurrent { output: Option<usize>, part: String, i: f64, limit: f64 },
    OutputRipple { output: usize, vin: f64, ripple: f64, limit: f64 },
    BulkTooSmall { have: f64, need: f64 },
    /// The line peak is not above the converter's minimum input.
    LineTooLow { v_pk: f64 },
    EmptyBank { output: Option<usize> },
}

/// Checks at Vin min and max, full load (`p_in` at full load for the bulk capacitor).
pub fn check(spec: &Spec, design: &crate::flyback::Design, build: &Build, p_in: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if build.input.is_empty() {
        v.push(Problem::EmptyBank { output: None });
    }
    for (k, b) in build.outputs.iter().enumerate() {
        if b.is_empty() {
            v.push(Problem::EmptyBank { output: Some(k) });
        }
    }
    if !v.is_empty() {
        return v;
    }
    if let Some(ac) = &build.ac {
        match bulk_required(ac, spec.vin_min, p_in) {
            Some(b) if build.input_capacitance() < b.c_required => v.push(Problem::BulkTooSmall { have: build.input_capacitance(), need: b.c_required }),
            None => v.push(Problem::LineTooLow { v_pk: 2f64.sqrt() * ac.vac_min - ac.v_bridge }),
            _ => {}
        }
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let op = crate::flyback::operate(spec, design, vin, 1.0);
        let r = evaluate(spec, build, &op, p_in);
        let banks = std::iter::once((None, &build.input, &r.input)).chain(build.outputs.iter().zip(&r.outputs).enumerate().map(|(k, (p, b))| (Some(k), p, b)));
        for (output, parts, res) in banks {
            for (p, pr) in parts.iter().zip(&res.parts) {
                if p.i_rms_max > 0.0 && pr.i_rms_each > p.i_rms_max {
                    v.push(Problem::PartCurrent { output, part: p.name.clone(), i: pr.i_rms_each, limit: p.i_rms_max });
                }
            }
        }
        for (k, ripple) in output_ripple(spec, build, &op, RIPPLE_POINTS).into_iter().enumerate() {
            let limit = build.ripple_limit * spec.outputs[k].vout;
            if ripple > limit {
                v.push(Problem::OutputRipple { output: k, vin, ripple, limit });
            }
        }
    }
    v.dedup_by(|a, b| matches!((a, b), (Problem::PartCurrent { output: x, part: p, .. }, Problem::PartCurrent { output: y, part: q, .. }) if x == y && p == q));
    v
}

#[cfg(test)]
mod tests {
    /// A bank without parts has no ripple voltage (not NaN).
    #[test]
    fn empty_bank_has_no_ripple_voltage() {
        let tr: Vec<[f64; 2]> = vec![[0.0, 1.0], [0.5e-5, -1.0], [1e-5, 1.0]];
        let v = bank_voltage(&[], &tr, 1e-5, 16);
        assert!(v.iter().all(|p| p[0].is_finite() && p[1] == 0.0), "{v:?}");
    }
    use super::*;

    /// A step written as two points a rounding error apart is still a step: the coefficients match the same trace with the two points exactly together.
    #[test]
    fn harmonics_take_a_rounding_gap_as_a_step() {
        let t = 1e-6;
        let at = |gap: f64| -> Trace { vec![[0.0, -1.0], [0.25 * t, 0.5], [0.5 * t, 1.0], [0.5 * t + gap, 0.0], [t, 0.0]] };
        let (a, b) = (harmonics(&at(0.0), t, 5), harmonics(&at(4e-22), t, 5));
        for k in 0..5 {
            assert!((a[k].re - b[k].re).abs() < 1e-12 && (a[k].im - b[k].im).abs() < 1e-12, "k {}: {:?} vs {:?}", k + 1, a[k], b[k]);
        }
    }
    use crate::flyback::{operate, suggest, Mode, Output};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs()
    }

    #[test]
    fn square_wave_harmonics() {
        // ±1 square wave: c_n = 2/(jπn) for odd n, 0 for even; the sum of 2|c_n|² tends to the RMS² = 1.
        let tr = vec![[0.0, 1.0], [0.5, 1.0], [0.5, -1.0], [1.0, -1.0]];
        let c = harmonics(&tr, 1.0, 9);
        assert!((c[0].abs() - 2.0 / PI).abs() < 1e-12 && c[1].abs() < 1e-12 && (c[2].abs() - 2.0 / (3.0 * PI)).abs() < 1e-12);
        assert!((ac_rms2(&tr) - 1.0).abs() < 1e-15);
        let big = harmonics(&tr, 1.0, 2000);
        let s: f64 = big.iter().map(|x| 2.0 * x.abs2()).sum();
        assert!((s - 1.0).abs() < 2e-3, "{s}");
    }

    #[test]
    fn sharing_at_one_frequency_follows_the_impedances() {
        // A pure sine at f: the sharing must equal |Z_total / Z_n|.
        let f = 100e3;
        let tr: Trace = (0..=2000).map(|i| {
            let t = i as f64 / 2000.0 / f;
            [t, (2.0 * PI * f * t).sin() * 2f64.sqrt()]
        }).collect();
        let parts = Build::output_bank();
        let r = bank_currents(&parts, &tr, 1.0 / f, 0.0, 0.0);
        let y: Vec<Cx> = parts.iter().map(|p| Cx::ONE.div(p.z(f, false))).collect();
        let zt = Cx::ONE.div(y[0].add(y[1]));
        for (p, pr) in parts.iter().zip(&r.parts) {
            assert!(rel(pr.i_hf, zt.abs() / p.z(f, false).abs()) < 1e-3, "{} vs {}", pr.i_hf, zt.abs() / p.z(f, false).abs());
        }
    }

    #[test]
    fn bulk_capacitance_and_exact_rms() {
        // Worked example: 100 W, V_bulk,min 85 V, ΔV 20 % (V_pk 106.25 V), 47 Hz → 416.29 µF.
        let ac = AcInput { vac_min: 106.25 / 2f64.sqrt(), f_line: 47.0, v_bridge: 0.0, hold_up: 0.0 };
        let b = bulk_required(&ac, 85.0, 100.0).unwrap();
        assert!((b.c_ripple * 1e6 - 416.29).abs() < 0.01, "{}", b.c_ripple * 1e6);
        // With exactly that capacitance the valley lands on 85 V.
        let (i, v_min) = bulk_ripple(&ac, b.c_ripple, 100.0).unwrap();
        assert!((v_min - 85.0).abs() < 1e-6, "{v_min}");
        // Our RMS (ideal bridge, exact integrals) vs a brute-force simulation of the same circuit.
        let w = 2.0 * PI * 47.0;
        let (c, p, vpk) = (b.c_ripple, 100.0, 106.25);
        let steps = 400_000;
        let dt = (PI / w) / steps as f64;
        let mut v: f64 = vpk;
        let mut sum = 0.0;
        // Start at a peak; one half-period.
        for k in 0..steps {
            let t = k as f64 * dt;
            let line = vpk * (w * t).cos().abs();
            let ic = if line >= v - 1e-9 && t > 0.25 * PI / w {
                let next = vpk * (w * (t + dt)).cos().abs();
                let i = c * (next - line) / dt;
                v = next;
                i
            } else {
                let i = -p / v;
                v += i / c * dt;
                i
            };
            sum += ic * ic * dt;
        }
        let sim = (sum / (PI / w)).sqrt();
        assert!(rel(i, sim) < 2e-3, "{i} vs {sim}");
        assert!(i > 2.0 && i < 2.49, "{i}");
        // Hold-up: 10 ms from the peak to 85 V.
        let h = bulk_required(&AcInput { hold_up: 10e-3, ..ac }, 85.0, 100.0).unwrap();
        assert!((h.c_hold_up - 2.0 * 100.0 * 10e-3 / (vpk * vpk - 85.0 * 85.0)).abs() < 1e-15);
    }

    #[test]
    fn flyback_banks_add_up() {
        let spec = Spec {
            vin_min: 100.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }], main: 0, extra: None,
        };
        let d = suggest(&spec);
        let op = operate(&spec, &d, 100.0, 1.0);
        let mut b = Build::new(1);
        b.ac = None;
        b.outputs[0][0] = CapPart { name: "Electrolytic".into(), count: 1, c: 1000e-6, esr: 0.03, esr_lf: 0.0, esl: 10e-9, bias: Default::default(), i_rms_max: 0.0 };
        let r = evaluate(&spec, &b, &op, 60.0);
        // The bank's parts together carry the output capacitor RMS of the power stage (orthogonal harmonics:
        // squares of the totals add up only per harmonic, so compare the single-part bank).
        b.outputs[0].truncate(1);
        let one = evaluate(&spec, &b, &op, 60.0);
        assert!(rel(one.outputs[0].parts[0].i_hf, op.secondaries[0].i_cout_rms) < 1e-9, "{} vs {}", one.outputs[0].parts[0].i_hf, op.secondaries[0].i_cout_rms);
        // Input: the switching part of the input capacitor current = the power stage's C_in RMS.
        assert!(rel(r.input.parts[0].i_hf, op.i_cin_rms) < 1e-9, "{} vs {}", r.input.parts[0].i_hf, op.i_cin_rms);
        // The ceramic takes more than its capacitance share (it carries the high harmonics).
        let two = &r.outputs[0].parts;
        assert!(two[1].i_hf > 0.05 * two[0].i_hf);
        // Ripple ≈ ESR·I_peak + Iout·t_on/C for 1000 µF / 30 mΩ (single part), within the Lanczos smoothing.
        let ripple = output_ripple(&spec, &b, &op, 400)[0];
        let hand = 0.03 * op.secondaries[0].current.max + 4.0 * op.t_on / 1000e-6;
        assert!(rel(ripple, hand) < 0.1, "{ripple} vs {hand}");
    }
}
