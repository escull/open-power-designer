// SPDX-License-Identifier: GPL-3.0-or-later
//! Flyback power stage with one or more secondaries (slice S1).
//!
//! Textbook single-output flyback equations, generalised as in `design/flyback_multi_output.md`: all secondaries
//! share one reflected voltage V_R = n_k·(Vout_k + Vf_k), and the single-output relations hold with Vo'·n → V_R
//! and Vo'·Iout → P_sec = Σ (Vout_k + Vf_k)·I_k. Each secondary current has the shape of the primary-referred
//! off-time current, scaled to its own average load (ideal coupling). No transition (quasi-resonant) mode.

use std::f64::consts::PI;

/// Design mode used for the turns-ratio and inductance suggestions.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Continuous conduction at full load and Vin_min, ripple target `ripple`.
    Ccm,
    /// Boundary conduction with D = 0.5 at the average input voltage.
    Boundary,
    /// Discontinuous conduction, peak current at Vin_min and Dmax.
    Dcm,
}

/// One secondary output.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub name: String,
    /// Output voltage (V).
    pub vout: f64,
    /// Full-load current (A).
    pub iout: f64,
    /// Rectifier forward drop (V).
    pub vf: f64,
}

impl Output {
    /// Output plus rectifier drop: the voltage across the winding during the off-time.
    pub fn v_winding(&self) -> f64 {
        self.vout + self.vf
    }
}

/// Requirements and design choices.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub vin_min: f64,
    pub vin_max: f64,
    /// Switching frequency (Hz).
    pub fsw: f64,
    /// Maximum duty cycle (0..1), used by the CCM and DCM suggestions.
    pub dmax: f64,
    /// Ripple target ΔI / I_avg for the CCM suggestion (fraction, e.g. 0.5).
    pub ripple: f64,
    pub mode: Mode,
    pub outputs: Vec<Output>,
    /// Index of the regulated (main) output.
    pub main: usize,
    /// The converter's losses fed back into the currents (`None`: ideal stage). Not saved: rebuilt from the
    /// parts (`budget::extra_power`).
    #[cfg_attr(feature = "serde", serde(skip))]
    pub extra: Option<ExtraPower>,
}

/// Power the stage processes on top of the outputs and the Vf·I_avg drops (W), by input voltage and load:
/// the losses that flow through the FET and the transformer, so the currents include them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExtraPower {
    /// Solved points `[vin, load, W]`, used exactly.
    pub points: Vec<[f64; 3]>,
    /// Grid for everything else (ascending), `p[i][j]` at `vins[i]`, `loads[j]`; bilinear, clamped at the edges.
    pub vins: Vec<f64>,
    pub loads: Vec<f64>,
    pub p: Vec<Vec<f64>>,
    /// Losses the source supplies besides the stage, on the same points and grid (W; the buck and forward
    /// families): core losses, C_oss, recovery, reset / clamp part, capacitor ESR. They raise the input current, not
    /// the duty (their average voltage across the power path is zero). `None`: none (the flyback: all its losses
    /// pass through the stored energy).
    pub input: Option<Box<ExtraPower>>,
}

impl ExtraPower {
    /// Replace the last exact point (the sliders') in both parts: carried `p`, drawn from the source `p_input`.
    pub fn set_last(&mut self, vin: f64, load: f64, p: f64, p_input: f64) {
        if let Some(q) = self.points.last_mut() {
            *q = [vin, load, p];
        }
        if let Some(q) = self.input.as_mut().and_then(|e| e.points.last_mut()) {
            *q = [vin, load, p_input];
        }
    }

    /// The input-side losses at `vin`, `load` (W; 0 without them).
    pub fn at_input(&self, vin: f64, load: f64) -> f64 {
        self.input.as_ref().map_or(0.0, |e| e.at(vin, load))
    }

    pub fn at(&self, vin: f64, load: f64) -> f64 {
        if let Some(q) = self.points.iter().find(|q| q[0] == vin && q[1] == load) {
            return q[2];
        }
        if self.vins.is_empty() || self.loads.is_empty() {
            return 0.0;
        }
        let (i, u) = locate(&self.vins, vin);
        let (j, w) = locate(&self.loads, load);
        let (i1, j1) = ((i + 1).min(self.vins.len() - 1), (j + 1).min(self.loads.len() - 1));
        let p = &self.p;
        (1.0 - u) * ((1.0 - w) * p[i][j] + w * p[i][j1]) + u * ((1.0 - w) * p[i1][j] + w * p[i1][j1])
    }
}

/// Interval index and fraction of `x` in the ascending `xs` (clamped to the ends).
fn locate(xs: &[f64], x: f64) -> (usize, f64) {
    if xs.len() < 2 {
        return (0, 0.0);
    }
    let k = xs.partition_point(|&v| v <= x).clamp(1, xs.len() - 1) - 1;
    (k, ((x - xs[k]) / (xs[k + 1] - xs[k])).clamp(0.0, 1.0))
}

impl Spec {
    /// Total secondary power including rectifier drops at full load (W).
    pub fn p_sec(&self) -> f64 {
        self.outputs.iter().map(|o| o.v_winding() * o.iout).sum()
    }
}

/// Magnetics choice: reflected voltage and magnetising inductance (primary side).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Design {
    /// Reflected voltage V_R = Np/Ns_k · (Vout_k + Vf_k) (V).
    pub v_r: f64,
    /// Magnetising inductance Lp (H).
    pub lp: f64,
}

impl Design {
    /// Turns ratio Np / Ns for each output.
    pub fn turns_ratios(&self, spec: &Spec) -> Vec<f64> {
        spec.outputs.iter().map(|o| self.v_r / o.v_winding()).collect()
    }
}

/// Suggested reflected voltage and magnetising inductance for the chosen mode.
pub fn suggest(spec: &Spec) -> Design {
    let p = spec.p_sec();
    let (vmin, vmax, f, dmax) = (spec.vin_min, spec.vin_max, spec.fsw, spec.dmax);
    match spec.mode {
        Mode::Ccm => {
            let v_r = vmin * dmax / (1.0 - dmax);
            let d_min = v_r / (v_r + vmax);
            let i_avg_on = p / vmax / d_min;
            let ripple_a = spec.ripple * i_avg_on;
            Design { v_r, lp: vmax * (d_min / f) / ripple_a }
        }
        Mode::Boundary => {
            let vin_avg = (vmin + vmax) / 2.0;
            Design { v_r: vin_avg, lp: vin_avg * vin_avg / (8.0 * p * f) }
        }
        Mode::Dcm => {
            let v_r = vmin * dmax / (1.0 - dmax);
            let i_pk = 2.0 * p / (vmin * dmax);
            Design { v_r, lp: dmax * vmin / (i_pk * f) }
        }
    }
}

/// Current waveform summary of one winding or component.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Current {
    pub min: f64,
    pub max: f64,
    pub avg: f64,
    pub rms: f64,
}

/// Per-output results.
#[derive(Debug, Clone, PartialEq)]
pub struct SecondaryPoint {
    pub turns_ratio: f64,
    /// Load current at this operating point (A).
    pub iout: f64,
    /// Winding = rectifier current.
    pub current: Current,
    /// Peak reverse voltage of the rectifier (V, negative).
    pub v_diode_reverse: f64,
    /// Output capacitor RMS current (A).
    pub i_cout_rms: f64,
    /// Rectifier conduction loss Vf·I_avg (W).
    pub p_diode: f64,
}

/// One operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct OperatingPoint {
    pub vin: f64,
    /// Load as a fraction of full load applied to every output.
    pub load: f64,
    pub ccm: bool,
    /// On-time, off-time with current, off-time without current (s).
    pub t_on: f64,
    pub t_off: f64,
    pub t_zero: f64,
    pub duty: f64,
    /// Primary = FET current.
    pub primary: Current,
    /// Primary current ripple (A) and ripple as % of the average on-time current.
    pub ripple: f64,
    pub ripple_pct: f64,
    pub v_fet_max: f64,
    pub p_out: f64,
    /// Losses processed on top of the outputs and the Vf·I_avg drops (0 for the ideal stage).
    pub p_extra: f64,
    /// Power into the stage: outputs + Vf·I_avg + `p_extra`.
    pub p_in: f64,
    pub i_in: f64,
    pub i_cin_rms: f64,
    /// Right-half-plane zero (Hz); `None` at zero load.
    pub f_rhpz: Option<f64>,
    pub secondaries: Vec<SecondaryPoint>,
}

/// Validation result for a spec / design pair: every failed check is listed (none hidden).
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    InputRange,
    NoOutputs,
    MainOutputMissing,
    DutyAboveMax { duty: f64 },
    InductanceOutsideSuggestion { ratio: f64 },
    ReflectedVoltageOutsideSuggestion { ratio: f64 },
    NegativeOffTime,
    OnTimeLongerThanPeriod,
}

fn trapezoid_rms(a: f64, b: f64, t: f64, period: f64) -> f64 {
    (t / period * (a * b + (b - a) * (b - a) / 3.0)).sqrt()
}

/// Operating point at input voltage `vin` (V) and `load` (fraction of full load, 0..1], with the spec's fed-back
/// losses when it has them.
pub fn operate(spec: &Spec, design: &Design, vin: f64, load: f64) -> OperatingPoint {
    operate_with(spec, design, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)))
}

/// Operating point when the stage also processes `p_extra` (W) of losses: the primary and the transformer
/// carry output + drops + `p_extra`; each secondary still delivers its own load current on average (its
/// current keeps the shape of the off-time current, scaled to its load).
pub fn operate_with(spec: &Spec, design: &Design, vin: f64, load: f64, p_extra: f64) -> OperatingPoint {
    let f = spec.fsw;
    let period = 1.0 / f;
    let v_r = design.v_r;
    let lp = design.lp;
    let p_sec = spec.p_sec() * load + p_extra;
    let ns = design.turns_ratios(spec);

    // Conduction mode: ripple at the CCM duty vs twice the average primary-referred current.
    let d_ccm = v_r / (v_r + vin);
    let ripple_ccm = vin * d_ccm / (f * lp);
    let i_avg_ref = p_sec / v_r * (vin + v_r) / vin;
    let ccm = ripple_ccm < 2.0 * i_avg_ref;

    let (t_on, t_off, t_zero) = if ccm {
        let t_on = d_ccm / f;
        (t_on, period - t_on, 0.0)
    } else {
        let t_on = (2.0 * p_sec * lp / (f * vin * vin)).sqrt();
        let t_off = t_on * vin / v_r;
        (t_on, t_off, period - t_on - t_off)
    };
    let duty = t_on * f;
    let ripple = vin * t_on / lp;
    let (i_min, i_max) = if ccm {
        let i_min = (p_sec / (f * vin) - 0.5 * ripple * t_on) / t_on;
        (i_min, i_min + ripple)
    } else {
        (0.0, ripple)
    };
    let primary = Current {
        min: i_min,
        max: i_max,
        avg: (i_min + i_max) / 2.0 * t_on * f,
        rms: trapezoid_rms(i_min, i_max, t_on, period),
    };
    // Primary-referred off-time current s(t): i_max·(Np) shared by the secondaries; average over the
    // period = P_sec / V_R.
    let s_avg = (i_min + i_max) / 2.0 * t_off * f;
    let s_rms = trapezoid_rms(i_min, i_max, t_off, period);

    let mut p_diode = 0.0;
    let mut secondaries = Vec::new();
    for (o, &n) in spec.outputs.iter().zip(&ns) {
        let iout = o.iout * load;
        // Scale of this winding: c = I_k·V_R / P_sec (= n for a single output).
        let c = if p_sec > 0.0 { iout * v_r / p_sec } else { 0.0 };
        let current = Current { min: c * i_min, max: c * i_max, avg: c * s_avg, rms: c * s_rms };
        let (a, b) = (current.min - iout, current.max - iout);
        let i_cout_rms = ((t_on + t_zero) * f * iout * iout + t_off * f * (a * b + (b - a) * (b - a) / 3.0)).sqrt();
        let pd = o.vf * current.avg;
        p_diode += pd;
        secondaries.push(SecondaryPoint {
            turns_ratio: n,
            iout,
            current,
            v_diode_reverse: -o.vout - vin / n,
            i_cout_rms,
            p_diode: pd,
        });
    }
    let p_out: f64 = spec.outputs.iter().map(|o| o.vout * o.iout * load).sum();
    let p_in = p_out + p_diode + p_extra;
    let i_in = p_in / vin;
    let (a, b) = (i_in - i_max, i_in - i_min);
    let i_cin_rms = (t_on * f * (a * b + (b - a) * (b - a) / 3.0) + (t_off + t_zero) * f * i_in * i_in).sqrt();
    OperatingPoint {
        vin,
        load,
        ccm,
        t_on,
        t_off,
        t_zero,
        duty,
        primary,
        ripple,
        ripple_pct: if i_max + i_min > 0.0 { 100.0 * (i_max - i_min) / ((i_max + i_min) / 2.0) } else { 0.0 },
        v_fet_max: vin + v_r,
        p_out,
        p_extra,
        p_in,
        i_in,
        i_cin_rms,
        f_rhpz: (duty * p_sec > 0.0).then(|| (1.0 - duty) * (1.0 - duty) * v_r * v_r / (2.0 * PI * duty * lp * p_sec)),
        secondaries,
    }
}

/// All failed checks for this spec / design (all of them, not only the first).
pub fn check(spec: &Spec, design: &Design) -> Vec<Problem> {
    let mut v = Vec::new();
    if !(spec.vin_min > 0.0 && spec.vin_min <= spec.vin_max && spec.fsw > 0.0) {
        v.push(Problem::InputRange);
    }
    if spec.outputs.is_empty() {
        v.push(Problem::NoOutputs);
        return v;
    }
    if spec.main >= spec.outputs.len() {
        v.push(Problem::MainOutputMissing);
    }
    let s = suggest(spec);
    let ratio = design.lp / s.lp;
    if !(ratio > 0.5 && ratio <= 1.5) {
        v.push(Problem::InductanceOutsideSuggestion { ratio });
    }
    let ratio = design.v_r / s.v_r;
    if !(ratio > 0.5 * 0.99 && ratio <= 1.01) {
        v.push(Problem::ReflectedVoltageOutsideSuggestion { ratio });
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let op = operate(spec, design, vin, 1.0);
        if op.duty * 0.99 > spec.dmax && spec.mode != Mode::Boundary {
            v.push(Problem::DutyAboveMax { duty: op.duty });
        }
        if op.t_off < 0.0 || op.t_zero < -1e-15 {
            v.push(Problem::NegativeOffTime);
        }
        if op.t_on > 1.0 / spec.fsw {
            v.push(Problem::OnTimeLongerThanPeriod);
        }
    }
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zero load: no NaN or infinity anywhere, the RHP zero is absent.
    #[test]
    fn zero_load_is_finite() {
        let spec = Spec {
            vin_min: 85.0,
            vin_max: 265.0,
            fsw: 100e3,
            dmax: 0.45,
            ripple: 0.5,
            mode: Mode::Ccm,
            outputs: vec![Output { name: "out".into(), vout: 12.0, iout: 2.0, vf: 0.5 }],
            main: 0,
            extra: None,
        };
        let design = suggest(&spec);
        for vin in [spec.vin_min, spec.vin_max] {
            let op = operate(&spec, &design, vin, 0.0);
            assert!(op.f_rhpz.is_none());
            assert_eq!(op.ripple_pct, 0.0);
            for x in [op.duty, op.ripple, op.p_in, op.i_in, op.i_cin_rms, op.primary.rms] {
                assert!(x.is_finite(), "{x}");
            }
        }
    }
}
