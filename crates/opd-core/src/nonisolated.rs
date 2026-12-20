// SPDX-License-Identifier: GPL-3.0-or-later
//! Buck, synchronous buck, boost and inverting buck-boost written as one model.
//!
//! The four differ only in the inductor voltages and in where the inductor current flows:
//!
//! | | on-time voltage a | off-time voltage b | source supplies I_L | output receives I_L |
//! |---|---|---|---|---|
//! | buck | Vin − Vout | Vout + Vf | on-time | always |
//! | boost | Vin | Vout + Vf − Vin | always | off-time |
//! | inverting | Vin | |Vout| + Vf | on-time | off-time |
//!
//! CCM: a·D = b·(1 − D), D = b/(a + b), ripple ΔI = a·D·T/L, average inductor current Io (buck) or Io/(1 − D).
//! DCM (charge balance on the output): t_on² = 2·Io·L·b/(a·(a + b)·f) (buck) or 2·Io·L·b/(a²·f), t_off = t_on·a/b.
//! The switch carries the inductor current during t_on, the rectifier (diode, or the low-side FET of the
//! synchronous buck, which is always continuous) during t_off. Ideal apart from the diode drop; the losses come
//! from the switching, capacitor and loss steps as for the flyback. Magnitudes throughout: the inverting
//! buck-boost's output is −Vout.
//!
//! Fed-back losses (tab 6, `design/ni_losses.md`): the losses the stage must carry, P_x, enter as an equivalent
//! drop v_x on the inductor current path in both phases (a += −v_x, b += v_x), with v_x·I_L,avg = P_x. Then
//! Vin·I_source = Pout + Vf·I_rect + v_x·I_L,avg exactly, in CCM and DCM (energy balance of the same circuit with
//! a series drop); v_x is found by fixed-point iteration (I_L,avg depends on it for the boost and the
//! inverting stage, and in DCM). P_x may be negative (a synchronous FET loses less than the tab 1 Vf·I).
//!
//! Modelling choices: no 1 ns placeholder zero time in CCM; the input capacitor
//! sees the source's average current minus its instantaneous current in both phases; the boost minimum inductance at Vin min uses the input current at Vin min.

use std::f64::consts::PI;

use crate::flyback::{Current, ExtraPower};
use crate::topology::Topology;

/// Requirements of a non-isolated stage (SI units; Vout and Iout as magnitudes).
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub topology: Topology,
    pub vin_min: f64,
    pub vin_max: f64,
    pub vout: f64,
    pub iout: f64,
    pub fsw: f64,
    /// Rectifier forward drop (V; ignored by the synchronous buck).
    pub vf: f64,
    /// Ripple target: peak-to-peak inductor ripple as a share of the average inductor current.
    pub ripple: f64,
    /// Losses the stage carries besides the rectifier drop (tab 6, fed back): `None` for the ideal stage.
    pub extra: Option<ExtraPower>,
}

impl Spec {
    fn vf(&self) -> f64 {
        if self.topology == Topology::SyncBuck { 0.0 } else { self.vf }
    }

    /// [`Spec::volts`] for the bridge stage's magnetising solution.
    pub(crate) fn volts_for(&self, vin: f64, vx: f64) -> (f64, f64) {
        self.volts(vin, vx)
    }

    /// Inductor voltages (on, off) at `vin`, with the loss drop `vx` on the inductor path.
    fn volts(&self, vin: f64, vx: f64) -> (f64, f64) {
        let vo = self.vout + self.vf();
        let (a, b) = match self.topology {
            Topology::Buck | Topology::SyncBuck => (vin - self.vout, vo),
            Topology::Boost => (vin, vo - vin),
            _ => (vin, vo),
        };
        (a - vx, b + vx)
    }

    /// The output takes the inductor current all the time (buck) or only during the off-time.
    fn output_always(&self) -> bool {
        matches!(self.topology, Topology::Buck | Topology::SyncBuck)
    }

    /// The source supplies the inductor current all the time (boost) or only during the on-time.
    fn source_always(&self) -> bool {
        self.topology == Topology::Boost
    }

    /// CCM duty and average inductor current at `vin`, load current `io`, loss drop `vx`.
    fn ccm(&self, vin: f64, io: f64, vx: f64) -> (f64, f64) {
        let (a, b) = self.volts(vin, vx);
        // No conversion possible (buck with Vin <= Vout, boost with Vin >= Vout + Vf): duty 0, not outside 0..1.
        let d = if a > 0.0 && b > 0.0 { b / (a + b) } else { 0.0 };
        (d, if self.output_always() { io } else { io / (1.0 - d) })
    }
}

/// The inductance (H) that keeps the ripple at `spec.ripple` of the average inductor current where that share is
/// largest over the input range: Vin max for the buck and the inverting buck-boost, D = 1/3 (or the nearest end
/// of the range) for the boost. From the ideal stage (fed-back losses left out, so the suggestion does not move
/// with them).
pub fn suggest_l(spec: &Spec) -> f64 {
    let mut vins = vec![spec.vin_min, spec.vin_max];
    if spec.topology == Topology::Boost {
        let v33 = (spec.vout + spec.vf()) * 2.0 / 3.0;
        if v33 > spec.vin_min && v33 < spec.vin_max {
            vins.push(v33);
        }
    }
    vins.into_iter()
        .map(|vin| {
            let (a, _) = spec.volts(vin, 0.0);
            let (d, il) = spec.ccm(vin, spec.iout, 0.0);
            a * d / spec.fsw / (spec.ripple * il)
        })
        .fold(0.0, f64::max)
}

/// One straight piece of a current waveform: duration (s), start and end value (A).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Piece(pub f64, pub f64, pub f64);

/// Average, RMS, minimum and maximum over the period `t`.
pub(crate) fn summary(pieces: &[Piece], t: f64) -> Current {
    let avg = pieces.iter().map(|p| p.0 * (p.1 + p.2) / 2.0).sum::<f64>() / t;
    let ms = pieces.iter().map(|p| p.0 * (p.1 * p.1 + p.1 * p.2 + p.2 * p.2) / 3.0).sum::<f64>() / t;
    let min = pieces.iter().flat_map(|p| [p.1, p.2]).fold(f64::INFINITY, f64::min);
    let max = pieces.iter().flat_map(|p| [p.1, p.2]).fold(f64::NEG_INFINITY, f64::max);
    Current { min, max, avg, rms: ms.max(0.0).sqrt() }
}

/// RMS of `pieces` minus a constant `c` (a capacitor's current: the average taken away).
pub(crate) fn rms_about(pieces: &[Piece], t: f64, c: f64) -> f64 {
    let shifted: Vec<Piece> = pieces.iter().map(|p| Piece(p.0, p.1 - c, p.2 - c)).collect();
    summary(&shifted, t).rms
}

/// One operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub vin: f64,
    /// Load as a fraction of full load, and the load current (A).
    pub load: f64,
    pub iout: f64,
    pub ccm: bool,
    pub t_on: f64,
    pub t_off: f64,
    pub t_zero: f64,
    pub duty: f64,
    pub inductor: Current,
    /// The main switch, and the rectifier (diode, or the low-side FET of the synchronous buck).
    pub switch: Current,
    pub rectifier: Current,
    /// Average current from the source (A), the input and output capacitors' RMS currents (A).
    pub i_source: f64,
    pub i_cin_rms: f64,
    pub i_cout_rms: f64,
    /// Off-state voltage across the switch and reverse voltage across the rectifier (V).
    pub v_switch: f64,
    pub v_rectifier: f64,
    /// Output power, rectifier drop loss (Vf·I_avg), fed-back losses carried (v_x·I_L,avg) and input power (W).
    pub p_out: f64,
    pub p_rectifier: f64,
    pub p_extra: f64,
    pub p_in: f64,
    /// Fed-back losses the source supplies besides the stage (W; `ExtraPower::input`): in `p_in` and `i_source`,
    /// not in the duty or the AC currents.
    pub p_input: f64,
    /// Equivalent loss drop on the inductor path (V; 0 for the ideal stage).
    pub v_x: f64,
    /// Right-half-plane zero (Hz; boost and inverting buck-boost in CCM).
    pub f_rhpz: Option<f64>,
}

/// The stage with inductance `l` at input `vin` and `load` (fraction of full load), carrying the spec's fed-back
/// losses there.
pub fn operate(spec: &Spec, l: f64, vin: f64, load: f64) -> Point {
    let mut p = operate_with(spec, l, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

impl Point {
    /// Losses `x` (W) drawn from the source besides the stage: a DC input current x/Vin on top (L11).
    pub fn add_input(&mut self, x: f64) {
        if x != 0.0 && self.vin > 0.0 {
            self.p_input += x;
            self.p_in += x;
            self.i_source += x / self.vin;
        }
    }
}

/// The stage carrying `p_extra` (W) of losses besides the rectifier drop (`spec.extra` ignored).
pub fn operate_with(spec: &Spec, l: f64, vin: f64, load: f64, p_extra: f64) -> Point {
    if p_extra == 0.0 {
        return operate_vx(spec, l, vin, load, 0.0);
    }
    let mut vx = 0.0;
    let mut p = operate_vx(spec, l, vin, load, vx);
    // L12: the synchronous buck stays in CCM, so at light load its current is ripple around a small mean. The series drop follows the RMS current there, not P/I_avg, which would
    // stretch the duty by a quarter at 1 % load (LTspice, `design/hardening.md`); the rest of the power still comes from the source.
    let sync = spec.topology == Topology::SyncBuck;
    for _ in 0..60 {
        let il = if sync { p.inductor.rms } else { p.inductor.avg };
        if !(il.is_finite() && il > 0.0) {
            break;
        }
        let next = p_extra / il;
        // The drop may not eat the whole on-time voltage (no solution: the stage cannot carry that loss).
        let (a, _) = spec.volts(vin, next);
        if !(next.is_finite() && a > 0.0) {
            break;
        }
        let done = (next - vx).abs() <= 1e-12 * (1.0 + vx.abs());
        vx = next;
        p = operate_vx(spec, l, vin, load, vx);
        if done {
            break;
        }
    }
    if sync {
        let rest = p_extra - p.p_extra;
        p.p_extra += rest;
        p.p_in += rest;
        p.i_source += rest / vin;
    }
    p
}

fn operate_vx(spec: &Spec, l: f64, vin: f64, load: f64, vx: f64) -> Point {
    let t = 1.0 / spec.fsw;
    let io = spec.iout * load;
    let (a, b) = spec.volts(vin, vx);
    let (d_ccm, il_ccm) = spec.ccm(vin, io, vx);
    let ripple = a.max(0.0) * d_ccm * t / l;
    let ccm = spec.topology == Topology::SyncBuck || ripple <= 2.0 * il_ccm;
    let (t_on, t_off, lo, hi) = if ccm {
        (d_ccm * t, (1.0 - d_ccm) * t, il_ccm - ripple / 2.0, il_ccm + ripple / 2.0)
    } else {
        let t_on = if spec.output_always() { (2.0 * io * l * b / (a * (a + b) * spec.fsw)).sqrt() } else { (2.0 * io * l * b / (a * a * spec.fsw)).sqrt() };
        (t_on, t_on * a / b, 0.0, a * t_on / l)
    };
    // Exactly 0 in CCM (a rounding remainder would add a zero-current piece and a false minimum of 0 A).
    let t_zero = if ccm { 0.0 } else { (t - t_on - t_off).max(0.0) };
    let on = Piece(t_on, lo, hi);
    let off = Piece(t_off, hi, lo);
    let idle = |pieces: &mut Vec<Piece>| {
        if t_zero > 0.0 {
            pieces.push(Piece(t_zero, 0.0, 0.0));
        }
    };
    let with_idle = |mut v: Vec<Piece>| {
        idle(&mut v);
        v
    };
    let inductor = summary(&with_idle(vec![on, off]), t);
    let switch = summary(&[on, Piece(t_off + t_zero, 0.0, 0.0)], t);
    let rectifier = summary(&with_idle(vec![Piece(t_on, 0.0, 0.0), off]), t);
    let source: Vec<Piece> = if spec.source_always() { with_idle(vec![on, off]) } else { vec![on, Piece(t_off + t_zero, 0.0, 0.0)] };
    let output: Vec<Piece> = if spec.output_always() { with_idle(vec![on, off]) } else { with_idle(vec![Piece(t_on, 0.0, 0.0), off]) };
    let i_source = summary(&source, t).avg;
    let vf = spec.vf();
    let (v_switch, v_rectifier) = match spec.topology {
        Topology::Buck => (vin + vf, vin),
        Topology::SyncBuck => (vin, vin),
        Topology::Boost => (spec.vout + vf, spec.vout),
        _ => (vin + spec.vout + vf, vin + spec.vout),
    };
    let p_out = spec.vout * io;
    let p_rectifier = vf * rectifier.avg;
    let p_extra = vx * inductor.avg;
    let duty = t_on / t;
    let f_rhpz = match spec.topology {
        Topology::Boost if ccm => Some((1.0 - duty) * (1.0 - duty) * spec.vout / (2.0 * PI * l * io)),
        Topology::InvertingBuckBoost if ccm => Some((1.0 - duty) * (1.0 - duty) * spec.vout / (2.0 * PI * duty * l * io)),
        _ => None,
    };
    Point {
        vin,
        load,
        iout: io,
        ccm,
        t_on,
        t_off,
        t_zero,
        duty,
        inductor,
        switch,
        rectifier,
        i_source,
        i_cin_rms: rms_about(&source, t, i_source),
        i_cout_rms: rms_about(&output, t, io),
        v_switch,
        v_rectifier,
        p_out,
        p_rectifier,
        p_extra,
        p_in: p_out + p_rectifier + p_extra,
        p_input: 0.0,
        v_x: vx,
        f_rhpz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(topology: Topology, vin: (f64, f64), vout: f64, iout: f64) -> Spec {
        Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    /// L12: at 1 % load the synchronous buck's fed-back losses barely move the duty, however large against the output (P/I_avg would be 3 V here), and the source still pays for them.
    #[test]
    fn sync_buck_light_load_duty() {
        let s = spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 10.0);
        let l = suggest_l(&s);
        let p = operate_with(&s, l, 60.0, 0.01, 0.3);
        assert!(p.ccm && (p.duty - 0.2).abs() < 0.01, "duty {}", p.duty);
        assert!((p.p_extra - 0.3).abs() < 1e-9 && (60.0 * p.i_source / p.p_in - 1.0).abs() < 1e-9);
        // Near full load the ripple is small: much the same drop as P/I_avg.
        let f = operate_with(&s, l, 60.0, 1.0, 5.0);
        assert!((f.v_x - 0.5).abs() < 0.01, "{}", f.v_x);
    }

    /// Energy and charge balance: the source delivers the output plus the rectifier drop; the inductor's average
    /// current is what the output side needs; the capacitors' averages are zero by construction.
    #[test]
    fn balances() {
        for s in [
            spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0),
            spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7),
        ] {
            let l = suggest_l(&s);
            for vin in [s.vin_min, s.vin_max] {
                for load in [1.0, 0.05] {
                    let p = operate(&s, l, vin, load);
                    assert!((vin * p.i_source / p.p_in - 1.0).abs() < 1e-9, "{:?} {vin} {load}: {} vs {}", s.topology, vin * p.i_source, p.p_in);
                    assert!((p.t_on + p.t_off + p.t_zero) * s.fsw <= 1.0 + 1e-9);
                    // At the suggested L the ripple is at most the target share at full load.
                    if load == 1.0 && p.ccm {
                        assert!((p.inductor.max - p.inductor.min) / p.inductor.avg <= s.ripple * (1.0 + 1e-9), "{:?} {vin}: ripple {} avg {} L {l}", s.topology, p.inductor.max - p.inductor.min, p.inductor.avg);
                    }
                }
            }
        }
        // The synchronous buck stays continuous: negative inductor current at light load.
        let s = spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0);
        let p = operate(&s, suggest_l(&s), 60.0, 0.05);
        assert!(p.ccm && p.inductor.min < 0.0);
    }

    /// Fed-back losses: the stage carries exactly the asked extra power (v_x·I_L,avg), the input power balances,
    /// in CCM and DCM, for a loss (positive) and a correction (negative, e.g. a synchronous FET below Vf·I).
    #[test]
    fn carries_fed_back_losses() {
        for s in [
            spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0),
            spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7),
        ] {
            let l = suggest_l(&s);
            for vin in [s.vin_min, s.vin_max] {
                for load in [1.0, 0.05] {
                    let ideal = operate(&s, l, vin, load);
                    for px in [0.05 * ideal.p_out, -0.002 * ideal.p_out] {
                        let p = operate_with(&s, l, vin, load, px);
                        assert!((p.p_extra - px).abs() < 1e-9 * ideal.p_out, "{:?} {vin} {load}: {} vs {px}", s.topology, p.p_extra);
                        assert!((vin * p.i_source / p.p_in - 1.0).abs() < 1e-9, "{:?} {vin} {load}", s.topology);
                        // More loss: longer on-time.
                        assert!((px > 0.0) == (p.t_on > ideal.t_on), "{:?} {vin} {load} {px}", s.topology);
                    }
                }
            }
        }
    }

    /// Heavy fed-back losses on the step-up stages (the fixed point v_x = P/I_L is the least well behaved there):
    /// the iteration settles on the asked power.
    #[test]
    fn heavy_fed_back_losses_settle() {
        for s in [spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0), spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7)] {
            let l = suggest_l(&s);
            for vin in [s.vin_min, s.vin_max] {
                for load in [1.0, 0.3] {
                    let ideal = operate(&s, l, vin, load);
                    for share in [0.1, 0.2, 0.4] {
                        let px = share * ideal.p_out;
                        let p = operate_with(&s, l, vin, load, px);
                        assert!((p.p_extra - px).abs() < 1e-6 * ideal.p_out, "{:?} {vin} {load} {share}: {} vs {px}", s.topology, p.p_extra);
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod clamp_tests {
    use super::*;

    /// A stage that cannot convert (buck with Vin <= Vout, boost with Vin >= Vout + Vf) has duty 0 and no negative
    /// times.
    #[test]
    fn impossible_ratio_has_no_negative_times() {
        let mk = |topology, vin, vout| Spec { topology, vin_min: vin, vin_max: vin, vout, iout: 2.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        for s in [mk(Topology::Buck, 10.0, 12.0), mk(Topology::Buck, 12.0, 12.0), mk(Topology::Boost, 60.0, 48.0)] {
            let p = operate(&s, 10e-6, s.vin_min, 1.0);
            assert!(p.t_on >= 0.0 && p.t_off >= 0.0 && p.t_zero >= 0.0, "{:?}: {} {} {}", s.topology, p.t_on, p.t_off, p.t_zero);
            assert!(p.duty >= 0.0 && p.duty <= 1.0, "{:?}: {}", s.topology, p.duty);
        }
    }
}
