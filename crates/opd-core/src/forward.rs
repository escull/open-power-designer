// SPDX-License-Identifier: GPL-3.0-or-later
//! Forward family power stages (slice 3, maintainer's choice 2026-10-25): single-switch with a reset winding, two-switch
//! and active clamp, one output. Textbook equations with the
//! differences listed below; design note `design/forward_stage.md` (assumptions F1-F10).
//!
//! The output side is a buck fed from the secondary: while the switch is on the output inductor sees
//! V' − Vout with V' = Vin/n − Vf (n = N1/N2, Vf the rectifier drop), while it is off Vout + Vf (freewheeling diode).
//! So the output inductor, rectifier (the buck's switch), freewheeling diode (the buck's diode), output capacitor,
//! CCM / DCM and the fed-back losses are the buck model's (`nonisolated`) at the input V'. The primary carries the
//! secondary current / n plus the magnetising current I_m = Vin·t_on/Lm during t_on, and the core is reset while
//! the switch is off:
//!
//! | | reset voltage on the primary | reset path | main switch blocks |
//! |---|---|---|---|
//! | single-switch | (Vin + Vf)·N1/N3 | reset winding N3 and its diode, back to the input | Vin + (Vin + Vf)·N1/N3 |
//! | two-switch | Vin + 2·Vf | two diodes, back to the input | Vin + Vf (each switch) |
//! | active clamp | V_c = Vin·D/(1 − D) | clamp switch and capacitor, all the off-time | Vin + V_c |
//!
//! The reset takes t_reset = Vin·t_on / V_reset (volt-seconds); the single-switch and two-switch stages need
//! t_on + t_reset ≤ T (else the core does not reset: `reset_ok` false). The active clamp's magnetising current
//! swings from −I_m/2 to +I_m/2.
//!
//! Modelling choices: the reset time from the volt-seconds with the diode drops (the
//! simple textbook form takes t_reset = t_on); a chosen reset ratio N3/N1 (usual choice: 1:1); the two-switch reset loss in
//! both diodes over t_reset (simple form: one diode over t_off); the input capacitor from the source current in
//! every phase, the magnetising current returned during the reset included.

use crate::flyback::{Current, ExtraPower};
use crate::nonisolated::{self as ni, rms_about, summary, Piece};
use crate::topology::Topology;

/// The three forward stages.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    #[default]
    SingleSwitch,
    TwoSwitch,
    ActiveClamp,
}

impl Variant {
    pub const ALL: [Variant; 3] = [Variant::SingleSwitch, Variant::TwoSwitch, Variant::ActiveClamp];

    pub fn name(self) -> &'static str {
        match self {
            Variant::SingleSwitch => "Single-switch forward",
            Variant::TwoSwitch => "Two-switch forward",
            Variant::ActiveClamp => "Active-clamp forward",
        }
    }

    /// Starting maximum duty for the turns-ratio suggestion (F7, GUESS: the usual recommendations, 40-45 %
    /// with a 1:1 reset, 65 % for the active clamp).
    pub fn default_dmax(self) -> f64 {
        match self {
            Variant::ActiveClamp => 0.65,
            _ => 0.45,
        }
    }
}

/// Requirements and the transformer's ratios (SI units).
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub variant: Variant,
    pub vin_min: f64,
    pub vin_max: f64,
    pub vout: f64,
    pub iout: f64,
    pub fsw: f64,
    /// Rectifier and freewheeling diode drop; also each reset diode's (V).
    pub vf: f64,
    /// Output inductor ripple target, peak-to-peak as a share of Iout.
    pub ripple: f64,
    /// Turns ratio N1/N2.
    pub n: f64,
    /// Magnetising inductance (H).
    pub lm: f64,
    /// Reset winding N3/N1 (single-switch only; 1 = the usual 1:1).
    pub n_reset: f64,
    /// Losses the stage carries besides the diode drops (fed back from the loss budget): `None` for the ideal stage.
    pub extra: Option<ExtraPower>,
}

impl Spec {
    /// The output side as a buck from the secondary (Vin/n − Vf); without the fed-back losses (they are passed per
    /// point: the budget is kept against the real input voltage).
    pub fn output_stage(&self) -> ni::Spec {
        ni::Spec {
            topology: Topology::Buck,
            vin_min: self.vin_min / self.n - self.vf,
            vin_max: self.vin_max / self.n - self.vf,
            vout: self.vout,
            iout: self.iout,
            fsw: self.fsw,
            vf: self.vf,
            ripple: self.ripple,
            extra: None,
        }
    }

    /// Reset voltage on the primary at `vin` (V; the active clamp's needs the duty: see [`operate`]).
    fn v_reset(&self, vin: f64) -> f64 {
        match self.variant {
            Variant::SingleSwitch => (vin + self.vf) / self.n_reset,
            Variant::TwoSwitch => vin + 2.0 * self.vf,
            Variant::ActiveClamp => f64::NAN,
        }
    }

    /// Largest duty the reset allows at `vin` (F3): t_on + t_reset ≤ T. The active clamp resets over whatever is
    /// left (1).
    pub fn reset_duty_max(&self, vin: f64) -> f64 {
        match self.variant {
            Variant::ActiveClamp => 1.0,
            _ => 1.0 / (1.0 + vin / self.v_reset(vin)),
        }
    }
}

/// Turns ratio N1/N2 that reaches `dmax` at Vin min (the usual suggestion, ideal stage).
pub fn suggest_n(spec: &Spec, dmax: f64) -> f64 {
    dmax * spec.vin_min / (spec.vout + spec.vf)
}

/// Magnetising inductance (H) whose magnetising current is `k_m` of the reflected load current Iout/n (the
/// reference's suggestion; in CCM Vin·t_on = n·(Vout + Vf)·T at any input, so it does not depend on Vin):
/// Lm = n²·(Vout + Vf) / (k_m·Iout·f).
pub fn suggest_lm(spec: &Spec, k_m: f64) -> f64 {
    spec.n * spec.n * (spec.vout + spec.vf) / (k_m * spec.iout * spec.fsw)
}

/// Output inductance (H) for the ripple target at Vin max (the buck rule at the secondary).
pub fn suggest_l(spec: &Spec) -> f64 {
    ni::suggest_l(&spec.output_stage())
}

/// One operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// The output side (buck at Vin/n − Vf): its `switch` is the rectifier diode (= secondary winding), its
    /// `rectifier` the freewheeling diode, its `inductor` the output inductor, `i_cout_rms` the output capacitor.
    pub out: ni::Point,
    pub vin: f64,
    pub load: f64,
    pub duty: f64,
    pub t_on: f64,
    /// Time the core takes to reset (s; the active clamp: the whole off-time).
    pub t_reset: f64,
    /// Whether the reset finishes within the period.
    pub reset_ok: bool,
    /// Magnetising current, peak to peak (A).
    pub i_mag: f64,
    /// Main switch (each of the two), primary winding, and the reset device: the reset diode (single-switch: the
    /// reset winding's), each of the two reset diodes, or the clamp switch (= clamp capacitor).
    pub switch: Current,
    pub primary: Current,
    pub reset: Current,
    pub i_source: f64,
    pub i_cin_rms: f64,
    /// Off-state voltage of the main switch, reverse voltage of the reset diode / off-state of the clamp switch,
    /// the clamp capacitor voltage (active clamp, else 0), reverse voltages of the rectifier and freewheeling diodes.
    pub v_switch: f64,
    pub v_reset: f64,
    pub v_clamp: f64,
    pub v_rectifier: f64,
    pub v_freewheel: f64,
    /// Output power, rectifier, freewheeling and reset diode drop losses, fed-back losses carried and input power.
    pub p_out: f64,
    pub p_rectifier: f64,
    pub p_freewheel: f64,
    pub p_reset: f64,
    pub p_extra: f64,
    pub p_in: f64,
    /// Fed-back losses the source supplies besides the stage (W; `ExtraPower::input`, E11): in `p_in` and
    /// `i_source`, not in the duty or the AC currents.
    pub p_input: f64,
}

/// The stage with output inductance `l` at `vin` and `load` (fraction of full load), carrying the spec's fed-back
/// losses there.
pub fn operate(spec: &Spec, l: f64, vin: f64, load: f64) -> Point {
    let mut p = operate_with(spec, l, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

impl Point {
    /// Losses `x` (W) drawn from the source besides the stage: a DC input current x/Vin on top (E11).
    pub fn add_input(&mut self, x: f64) {
        if x != 0.0 && self.vin > 0.0 {
            self.p_input += x;
            self.p_in += x;
            self.i_source += x / self.vin;
        }
    }
}

/// The stage carrying `p_extra` (W) of losses besides the diode drops (`spec.extra` ignored).
pub fn operate_with(spec: &Spec, l: f64, vin: f64, load: f64, p_extra: f64) -> Point {
    let t = 1.0 / spec.fsw;
    let (n, vf) = (spec.n, spec.vf);
    let out = ni::operate_with(&spec.output_stage(), l, vin / n - vf, load, p_extra);
    let t_on = out.t_on;
    let duty = t_on / t;
    let i_m = vin * t_on / spec.lm;
    // Secondary current while on (the output inductor's; from 0 in DCM).
    let (lo, hi) = if out.ccm { (out.inductor.min, out.inductor.max) } else { (0.0, out.inductor.max) };
    let clamp = spec.variant == Variant::ActiveClamp;
    let (m0, m1) = if clamp { (-i_m / 2.0, i_m / 2.0) } else { (0.0, i_m) };
    let on = Piece(t_on, lo / n + m0, hi / n + m1);
    let rest = |used: f64| Piece((t - used).max(0.0), 0.0, 0.0);
    let switch = summary(&[on, rest(t_on)], t);
    let (t_reset, v_clamp, reset, primary, source) = match spec.variant {
        Variant::ActiveClamp => {
            // No off-time left (duty >= 1): the clamp voltage saturates high instead of going infinite or negative.
            let t_off = t - t_on;
            let v_clamp = vin * duty / (1.0 - duty).max(1e-6);
            let swing = Piece(t_off.max(0.0), i_m / 2.0, -i_m / 2.0);
            (t_off, v_clamp, summary(&[Piece(t_on, 0.0, 0.0), swing], t), summary(&[on, swing], t), vec![on, rest(t_on)])
        }
        v => {
            let t_reset = vin * t_on / spec.v_reset(vin);
            // Reset current at its start: the magnetising ampere-turns moved to the reset winding (N1/N3·I_m), or the
            // primary's own I_m through the two diodes.
            let i_r = if v == Variant::SingleSwitch { i_m / spec.n_reset } else { i_m };
            // A reset that does not fit in the period is cut at the period's end (as the tab 5 traces do): the ramp
            // has only come part of the way down; `reset_ok` flags it.
            let used = t_reset.min((t - t_on).max(0.0));
            let left = 1.0 - used / t_reset.max(1e-30);
            let ramp = Piece(used, i_r, i_r * left);
            let reset = summary(&[Piece(t_on, 0.0, 0.0), ramp, rest(t_on + used)], t);
            let primary = if v == Variant::SingleSwitch { switch } else { summary(&[on, Piece(used, i_m, i_m * left), rest(t_on + used)], t) };
            // The reset current flows back into the source.
            let back = Piece(used, -i_r, -i_r * left);
            (t_reset, 0.0, reset, primary, vec![on, back, rest(t_on + used)])
        }
    };
    let i_source = summary(&source, t).avg;
    let reset_ok = t_on + t_reset <= t * (1.0 + 1e-12) && !(spec.variant == Variant::ActiveClamp && duty >= 1.0);
    // Negative secondary voltage while the core resets; the rectifier also sees the inductor node (−Vf while the
    // freewheeling diode conducts, Vout when the output inductor current has stopped).
    let v_sec_neg = match spec.variant {
        Variant::ActiveClamp => v_clamp,
        _ => spec.v_reset(vin),
    } / n;
    let v_switch = match spec.variant {
        Variant::SingleSwitch => vin + spec.v_reset(vin),
        Variant::TwoSwitch => vin + vf,
        Variant::ActiveClamp => vin + v_clamp,
    };
    let v_reset = match spec.variant {
        Variant::SingleSwitch => vin * (1.0 + spec.n_reset),
        Variant::TwoSwitch => vin,
        Variant::ActiveClamp => vin + v_clamp,
    };
    let p_reset = match spec.variant {
        Variant::SingleSwitch => vf * reset.avg,
        Variant::TwoSwitch => 2.0 * vf * reset.avg,
        Variant::ActiveClamp => 0.0,
    };
    let p_rectifier = vf * out.switch.avg;
    Point {
        vin,
        load,
        duty,
        t_on,
        t_reset,
        reset_ok,
        i_mag: i_m,
        switch,
        primary,
        reset,
        i_source,
        i_cin_rms: rms_about(&source, t, i_source),
        v_switch,
        v_reset,
        v_clamp,
        v_rectifier: v_sec_neg + if out.ccm { -vf } else { spec.vout },
        v_freewheel: vin / n - vf,
        p_out: out.p_out,
        p_rectifier,
        p_freewheel: out.p_rectifier,
        p_reset,
        p_extra: out.p_extra,
        p_in: out.p_out + p_rectifier + out.p_rectifier + p_reset + out.p_extra,
        p_input: 0.0,
        out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Energy balance: the source delivers the output plus every diode drop and the carried losses (the
    /// magnetising energy comes back, less the reset diodes' share); CCM and DCM, with and without fed-back losses.
    #[test]
    fn balances() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            for vin in [s.vin_min, s.vin_max] {
                for load in [1.0, 0.05] {
                    let ideal = operate(&s, l, vin, load);
                    for px in [0.0, 0.05 * ideal.p_out] {
                        let p = operate_with(&s, l, vin, load, px);
                        assert!(p.reset_ok, "{v:?} {vin} {load}");
                        assert!((vin * p.i_source / p.p_in - 1.0).abs() < 1e-9, "{v:?} {vin} {load} {px}: {} vs {}", vin * p.i_source, p.p_in);
                        assert!((p.p_extra - px).abs() < 1e-9, "{v:?}");
                        if v != Variant::ActiveClamp {
                            assert!(p.reset.avg > 0.0 && p.p_reset > 0.0);
                        }
                    }
                }
                // Full load at Vin min is CCM with the suggested L, at the duty the turns ratio was chosen for.
                let p = operate(&s, l, s.vin_min, 1.0);
                assert!(p.out.ccm && (p.duty - v.default_dmax()).abs() < 1e-9, "{v:?}: {}", p.duty);
            }
        }
    }

    /// The reset ratio: a reset winding with half the primary's turns resets at twice the voltage, so the switch
    /// blocks Vin + 2·(Vin + Vf) and the duty may reach 1/(1 + Vin/(2·(Vin + Vf))); too much duty leaves the core
    /// unreset.
    #[test]
    fn reset_ratio() {
        let mut s = spec(Variant::SingleSwitch);
        let l = suggest_l(&s);
        let p1 = operate(&s, l, 48.0, 1.0);
        assert!((p1.v_switch - (2.0 * 48.0 + 0.5)).abs() < 1e-12);
        assert!((s.reset_duty_max(48.0) - 1.0 / (1.0 + 48.0 / 48.5)).abs() < 1e-12);
        s.n_reset = 0.5;
        let p = operate(&s, l, 48.0, 1.0);
        assert!((p.v_switch - (48.0 + 2.0 * 48.5)).abs() < 1e-12);
        assert!((p.t_reset / p1.t_reset - 0.5).abs() < 1e-12 && (p.reset.max / p1.reset.max - 2.0).abs() < 1e-12);
        assert!((s.reset_duty_max(48.0) - 1.0 / (1.0 + 48.0 / 97.0)).abs() < 1e-12);
        // A 1:1 reset at 60 % duty does not finish.
        let mut s = spec(Variant::SingleSwitch);
        s.n = suggest_n(&s, 0.6);
        assert!(!operate(&s, suggest_l(&s), s.vin_min, 1.0).reset_ok);
        // The two-switch stage resets at Vin + 2·Vf; the active clamp at D/(1 − D)·Vin.
        let s = spec(Variant::TwoSwitch);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        assert!((p.t_reset - p.t_on * 48.0 / 49.0).abs() < 1e-15 && (p.v_switch - 48.5).abs() < 1e-12);
        let s = spec(Variant::ActiveClamp);
        let p = operate(&s, suggest_l(&s), 48.0, 1.0);
        assert!((p.v_clamp - 48.0 * p.duty / (1.0 - p.duty)).abs() < 1e-12 && (p.v_switch - 48.0 / (1.0 - p.duty)).abs() < 1e-9);
        assert!(p.reset.avg.abs() < 1e-12 && p.reset.max == p.i_mag / 2.0);
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    fn spec(variant: Variant, n: f64) -> Spec {
        let mut s = Spec { variant, vin_min: 36.0, vin_max: 75.0, vout: 12.0, iout: 4.0, fsw: 200e3, vf: 0.5, ripple: 0.3, n, lm: 0.0, n_reset: 1.0, extra: None };
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    /// A reset that does not fit is cut at the period's end: flagged, and the currents stay inside one period.
    #[test]
    fn unreset_core_is_truncated() {
        let mut s = spec(Variant::SingleSwitch, 1.0);
        s.n = suggest_n(&s, 0.6);
        let p = operate(&s, ni::suggest_l(&s.output_stage()), s.vin_min, 1.0);
        assert!(!p.reset_ok && p.t_on + p.t_reset > 1.0 / s.fsw);
        // Reset ramp: area to the period's end only.
        let t = 1.0 / s.fsw;
        let used = t - p.t_on;
        let i_r = p.i_mag / s.n_reset;
        let expect = (i_r * (1.0 + (1.0 - used / p.t_reset)) / 2.0) * used / t;
        assert!((p.reset.avg - expect).abs() < 1e-12, "{} vs {expect}", p.reset.avg);
    }

    /// Active clamp near and past the duty limit: the clamp voltage stays finite and positive (never infinite or
    /// negative), and a stage that cannot convert has duty 0.
    #[test]
    fn active_clamp_voltage_stays_finite() {
        for n in [2.8, 2.85, 20.0] {
            let s = spec(Variant::ActiveClamp, n);
            let p = operate(&s, 1e-6, 36.0, 1.0);
            assert!(p.v_clamp.is_finite() && p.v_clamp >= 0.0 && p.v_switch >= p.vin, "n {n}: {} {}", p.duty, p.v_clamp);
            assert!(p.reset_ok == (p.duty < 1.0), "n {n}");
        }
    }
}
