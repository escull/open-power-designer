// SPDX-License-Identifier: GPL-3.0-or-later
//! SEPIC power stage (slice 6): input inductor L1, series (coupling) capacitor C1, output-side inductor L2, one
//! switch to ground, one diode into the output capacitor. From the circuit equations, see `design/sepic_stage.md`.
//!
//! Ideal apart from the diode drop V_f. With V_o' = V_out + V_f (+ the fed-back loss drop v_x, below), a large C1
//! (V_C1 = V_in) and the usual sign conventions (i1 into the switch node from the source, i2 from ground up into the
//! diode node):
//!
//! | | on-time | off-time |
//! |---|---|---|
//! | L1 voltage | V_in | −V_o' |
//! | L2 voltage | V_in | −V_o' |
//! | switch current | i1 + i2 | 0 |
//! | diode current | 0 | i1 + i2 |
//! | C1 current (switch node → diode node) | −i2 | i1 |
//!
//! CCM: D = V_o'/(V_o' + V_in), Δi1 = V_in·t_on/l1, Δi2 = V_in·t_on/l2, average i1 = I_in = V_o'·I_o/V_in, average
//! i2 = I_o. DCM (the diode current reaches zero before the period ends): t_off = t_on·V_in/V_o', and during the
//! rest of the period (t_zero) both inductors hold their current with i1 = −i2 (KCL at the diode node), so the
//! currents at the start of the on-time are (I1p, −I1p). Charge balance on the output gives
//! t_on = √(2·I_o·l1‖l2·V_o'/f)/V_in. CCM or DCM is decided by t_on + t_off ≥ T, which is the same as the diode
//! current staying above zero: I_in + I_o ≥ (Δi1 + Δi2)/2 at the CCM duty (both give the same boundary).
//!
//! Coupled inductors: both windings on one core, equal self-inductance L_w, coupling coefficient k. Both windings see
//! the same voltage at every instant, so their ripples are equal and equal to V·t/(L_w·(1 + k)): the ripple
//! inductance of each winding is l = L_w·(1 + k) (k = 1: 2·L_w; k = 0: two
//! separate inductors). Single inductors: l1 and l2 as typed.
//!
//! Fed-back losses (tab 6 later): a drop v_x in series with the output current path, v_x·I_o = P_x, is added to
//! V_o'. Then V_in·I_in = V_out·I_o + V_f·I_o + P_x exactly, in CCM and DCM, with no iteration (I_o is given).
//! P_x may be negative.
//!
//! Modelling choices: no 1 ns placeholder zero time in CCM; the input capacitor
//! current is the source's average current minus i1 (taken from this calculation, not a previous pass); C1's current is built from the two inductor currents (both on-time forms agree), and
//! its ripple voltage is the integral of that current (peak to peak, also in DCM); the right-half-plane zero
//! is the smallest positive root of the averaged model's numerator (the simple textbook formula is its C1 → 0 limit); the series resonance of C1 uses the differential-mode inductance
//! l1 + l2 − 2·M (with coupled windings that is 2·(1 − k)·L_w).

use std::f64::consts::PI;

use crate::flyback::{Current, ExtraPower};
use crate::nonisolated::{rms_about, summary, Piece};

/// The three converters of this family: SEPIC, Ćuk (inverting) and Zeta. All have two inductors and a coupling capacitor C1, the same
/// inductor voltages (V_in while the switch conducts, −V_o' after) and so the same inductor currents, times and duty; they differ in where the
/// capacitors' currents flow, the polarity and DC value of C1 and the small-signal behaviour (`design/cuk_zeta_stage.md`).
///
/// | | SEPIC | Ćuk | Zeta |
/// |---|---|---|---|
/// | output polarity | + | − | + |
/// | switch | low side | low side | high side (series) |
/// | C1 average voltage | V_in | V_in + V_out (LTspice: 29.97 V for 18 V in, -12 V out) | V_out |
/// | output capacitor current | diode current − I_o | i2 − I_o | i2 − I_o |
/// | source current | i1 (continuous) | i1 (continuous) | switch current (pulsed) |
/// | C1 current (switch side → load side) | −i2 on, i1 off | −i2 on, i1 off | i2 on, −i1 off |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    #[default]
    Sepic,
    Cuk,
    Zeta,
}

impl Variant {
    pub const ALL: [Variant; 3] = [Variant::Sepic, Variant::Cuk, Variant::Zeta];

    pub fn name(self) -> &'static str {
        match self {
            Variant::Sepic => "SEPIC",
            Variant::Cuk => "Ćuk",
            Variant::Zeta => "Zeta",
        }
    }

    /// Whether the output is inverted (the output voltage entered as a magnitude everywhere in the model).
    pub fn inverting(self) -> bool {
        self == Variant::Cuk
    }

    /// Whether the switch is in series with the source (its current is the source current).
    pub fn high_side(self) -> bool {
        self == Variant::Zeta
    }
}

/// Requirements of a SEPIC / Ćuk / Zeta (SI units; the output voltage is a magnitude).
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub vin_min: f64,
    pub vin_max: f64,
    pub vout: f64,
    pub iout: f64,
    pub fsw: f64,
    /// Diode forward drop (V).
    pub vf: f64,
    /// Ripple targets: peak to peak, a share of the average input current (L1) and of the output current (L2).
    pub ripple1: f64,
    pub ripple2: f64,
    /// Target for C1's peak-to-peak ripple voltage, a share of the input voltage (at the lowest input).
    pub c1_ripple: f64,
    pub variant: Variant,
    /// Losses the stage carries besides the diode drop (fed back from the loss step): `None` for the ideal stage.
    pub extra: Option<ExtraPower>,
}

impl Spec {
    /// The average C1 voltage at input `vin` for the ideal stage (V): SEPIC V_in, Ćuk V_in + V_out, Zeta V_out (the diode drop is not in it: both forms agree).
    pub fn v_c1_nominal(&self, vin: f64) -> f64 {
        match self.variant {
            Variant::Sepic => vin,
            Variant::Cuk => vin + self.vout,
            Variant::Zeta => self.vout,
        }
    }
}

/// A damping branch across C1: a resistor in series with a capacitor (no DC current). It damps the L1-C1-L2 resonance that the
/// peak current loop can push into the right half plane (design/sepic_damper.md).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Damper {
    /// Series resistor (Ω).
    pub rd: f64,
    /// Series capacitor (F).
    pub cd: f64,
}

impl Damper {
    /// Current (A rms, fundamental) in the branch for a C1 ripple voltage of `v_pp` peak to peak at `fsw`: it sees the C1 voltage
    /// directly, taken as a triangle (fundamental amplitude 4·v_pp/π²).
    pub fn i_rms(&self, v_pp: f64, fsw: f64) -> f64 {
        let w = 2.0 * PI * fsw;
        let z = (self.rd * self.rd + 1.0 / (w * self.cd).powi(2)).sqrt();
        4.0 * v_pp / (PI * PI) / std::f64::consts::SQRT_2 / z
    }

    /// Power in the resistor (W) for that ripple.
    pub fn loss(&self, v_pp: f64, fsw: f64) -> f64 {
        self.i_rms(v_pp, fsw).powi(2) * self.rd
    }
}

/// The reactive parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Parts {
    /// Inductance of L1 (H); with coupled windings the self-inductance of each winding.
    pub l1: f64,
    /// Inductance of L2 (H); ignored with coupled windings (equal to `l1`).
    pub l2: f64,
    /// Coupling capacitor (F).
    pub c1: f64,
    /// Both windings on one core.
    pub coupled: bool,
    /// Coupling coefficient of the coupled windings (0..1).
    pub k: f64,
    /// Damping branch across C1, if any.
    pub damper: Option<Damper>,
}

impl Parts {
    /// Separate inductors.
    pub fn single(l1: f64, l2: f64, c1: f64) -> Parts {
        Parts { l1, l2, c1, coupled: false, k: 0.0, damper: None }
    }

    /// One coupled inductor with equal windings `lw` and coupling `k`.
    pub fn coupled(lw: f64, k: f64, c1: f64) -> Parts {
        Parts { l1: lw, l2: lw, c1, coupled: true, k, damper: None }
    }

    /// Self-inductance of winding 2.
    pub fn l2_self(&self) -> f64 {
        if self.coupled { self.l1 } else { self.l2 }
    }

    /// The inductance that sets each winding's current ripple (and its DCM behaviour).
    pub fn ripple_l(&self) -> (f64, f64) {
        if self.coupled {
            let l = self.l1 * (1.0 + self.k);
            (l, l)
        } else {
            (self.l1, self.l2)
        }
    }

    /// Mutual inductance (H): 0 for separate inductors.
    pub fn mutual(&self) -> f64 {
        if self.coupled { self.k * self.l1 } else { 0.0 }
    }

    /// Inductance seen by C1's series loop (differential mode): l1 + l2 − 2·M (H).
    pub fn l_loop(&self) -> f64 {
        self.l1 + self.l2_self() - 2.0 * self.mutual()
    }
}

/// Minimum inductances (H) that keep the ripple targets at the highest input, the worst case because the ripple of
/// a SEPIC grows with V_in. Separate inductors: (L1, L2). Coupled windings with coupling `k`: both entries the
/// winding inductance that meets the stricter of the two targets. From the ideal stage.
pub fn suggest_l(spec: &Spec, coupled: bool, k: f64) -> (f64, f64) {
    let vo = spec.vout + spec.vf;
    let d = vo / (vo + spec.vin_max);
    let iin = vo * spec.iout / spec.vin_max;
    let l1 = spec.vin_max * d / spec.fsw / (spec.ripple1 * iin);
    let l2 = spec.vin_max * d / spec.fsw / (spec.ripple2 * spec.iout);
    if coupled {
        let l = l1.max(l2) / (1.0 + k);
        (l, l)
    } else {
        (l1, l2)
    }
}

/// C1 (F) that keeps its peak-to-peak ripple at `spec.c1_ripple` of the lowest input voltage at full load: the ripple
/// I_in·(1 − D)/(C1·f) = V_o'·I_o/((V_o' + V_in)·C1·f) is largest at the lowest input.
pub fn suggest_c1(spec: &Spec) -> f64 {
    let vo = spec.vout + spec.vf;
    vo * spec.iout / ((vo + spec.vin_min) * spec.fsw * spec.c1_ripple * spec.vin_min)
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
    /// Ripple inductances used (H).
    pub l1_ripple: f64,
    pub l2_ripple: f64,
    /// Inductor currents (A, positive into the diode node for L2; see the module note).
    pub l1: Current,
    pub l2: Current,
    /// Peak to peak ripple of each (A).
    pub ripple1: f64,
    pub ripple2: f64,
    pub switch: Current,
    pub diode: Current,
    /// Coupling capacitor: current (average 0, switch side to load side, see [`Variant`]), peak-to-peak ripple voltage (V) and average voltage
    /// `v_c1` (V; SEPIC V_in, Ćuk V_in + V_out, Zeta V_out).
    pub c1: Current,
    pub v_c1_ripple: f64,
    pub v_c1: f64,
    /// Average input current from the source (A) and the capacitors' RMS currents (A).
    pub i_source: f64,
    pub i_cin_rms: f64,
    pub i_cout_rms: f64,
    /// Off-state switch voltage and reverse diode voltage, peak (V, with half of C1's ripple).
    pub v_switch: f64,
    pub v_diode: f64,
    /// Powers (W): output, diode drop, fed-back losses carried, input; and the losses drawn from the source besides.
    pub p_out: f64,
    pub p_diode: f64,
    pub p_extra: f64,
    pub p_in: f64,
    pub p_input: f64,
    /// Loss drop in series with the output current path (V; 0 for the ideal stage).
    pub v_x: f64,
    /// Smallest right-half-plane zero (Hz) of the control-to-output transfer, CCM only.
    pub f_rhpz: Option<f64>,
    /// Series resonance of C1 with the differential-mode inductance (Hz; `None` when that inductance is zero).
    pub f_c1: Option<f64>,
}

impl Point {
    /// Losses `x` (W) drawn from the source besides the stage: a DC input current x/Vin on top.
    pub fn add_input(&mut self, x: f64) {
        if x != 0.0 && self.vin > 0.0 {
            self.p_input += x;
            self.p_in += x;
            self.i_source += x / self.vin;
        }
    }
}

/// The stage with `parts` at input `vin` and `load` (fraction of full load), carrying the spec's fed-back losses there.
pub fn operate(spec: &Spec, parts: &Parts, vin: f64, load: f64) -> Point {
    let mut p = operate_with(spec, parts, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

/// The stage carrying `p_extra` (W) of losses besides the diode drop (`spec.extra` ignored).
pub fn operate_with(spec: &Spec, parts: &Parts, vin: f64, load: f64, p_extra: f64) -> Point {
    let t = 1.0 / spec.fsw;
    let io = spec.iout * load;
    let (l1, l2) = parts.ripple_l();
    let vx = if io > 0.0 { p_extra / io } else { 0.0 };
    let vo = spec.vout + spec.vf + vx;
    // DCM times from the charge balance of the output; CCM when they do not fit in the period.
    let lp = l1 * l2 / (l1 + l2);
    let t_on_dcm = (2.0 * io * lp * vo / spec.fsw).sqrt() / vin;
    let t_off_dcm = t_on_dcm * vin / vo;
    let ccm = !(t - t_on_dcm - t_off_dcm > 0.0);
    let (t_on, t_off, t_zero) = if ccm {
        let t_on = vo / (vo + vin) * t;
        (t_on, t - t_on, 0.0)
    } else {
        (t_on_dcm, t_off_dcm, t - t_on_dcm - t_off_dcm)
    };
    let duty = t_on / t;
    let i_in = vo * io / vin;
    let d1 = vin * t_on / l1;
    let d2 = vin * t_on / l2;
    // Lowest values: the average minus half the ripple weighted by the time the current ramps (all of it in CCM).
    let ramp = (t_on + t_off) / t;
    let lo1 = i_in - d1 * ramp / 2.0;
    let lo2 = io - d2 * ramp / 2.0;
    let (hi1, hi2) = (lo1 + d1, lo2 + d2);
    let zero = |a: f64| if t_zero > 0.0 { Some(Piece(t_zero, a, a)) } else { None };
    let with_zero = |mut v: Vec<Piece>, a: f64| {
        v.extend(zero(a));
        v
    };

    let on1 = Piece(t_on, lo1, hi1);
    let off1 = Piece(t_off, hi1, lo1);
    let on2 = Piece(t_on, lo2, hi2);
    let off2 = Piece(t_off, hi2, lo2);
    let l1_pieces = with_zero(vec![on1, off1], lo1);
    let l2_pieces = with_zero(vec![on2, off2], lo2);
    let sw_on = Piece(t_on, lo1 + lo2, hi1 + hi2);
    let di_off = Piece(t_off, hi1 + hi2, lo1 + lo2);
    let switch_pieces = with_zero(vec![sw_on, Piece(t_off, 0.0, 0.0)], 0.0);
    let diode_pieces = with_zero(vec![Piece(t_on, 0.0, 0.0), di_off], 0.0);
    // C1, switch side -> load side: SEPIC and Ćuk: -i2 while the switch conducts, i1 otherwise; Zeta (reversed): i2, then -i1.
    let zeta = spec.variant == Variant::Zeta;
    let c1_pieces = if zeta {
        with_zero(vec![Piece(t_on, lo2, hi2), Piece(t_off, -hi1, -lo1)], -lo1)
    } else {
        with_zero(vec![Piece(t_on, -lo2, -hi2), off1], lo1)
    };
    // What flows into the output capacitor node: the diode current (SEPIC), the continuous L2 current (Ćuk, Zeta).
    let output_pieces: Vec<Piece> = if spec.variant == Variant::Sepic { diode_pieces.clone() } else { l2_pieces.clone() };

    let l1c = summary(&l1_pieces, t);
    let l2c = summary(&l2_pieces, t);
    let c1c = summary(&c1_pieces, t);
    let swc = summary(&switch_pieces, t);
    let v_c1_ripple = peak_to_peak_integral(&c1_pieces) / parts.c1;
    let v_c1 = match spec.variant {
        Variant::Sepic => vin,
        Variant::Cuk => vin + spec.vout,
        Variant::Zeta => spec.vout,
    };
    let p_out = spec.vout * io;
    let p_diode = spec.vf * summary(&diode_pieces, t).avg;
    let r_load = if io > 0.0 { spec.vout / io } else { f64::INFINITY };
    let f_rhpz = if ccm { rhpz_numeric(spec.variant, parts, vin, duty, vo, i_in, io, r_load, l1, l2) } else { None };
    let f_c1 = resonance(parts);
    // The source current: L1's (continuous) except in the Zeta, whose series switch carries it pulsed.
    let (i_source, i_cin_rms) = if zeta { (swc.avg, rms_about(&switch_pieces, t, swc.avg)) } else { (l1c.avg, rms_about(&l1_pieces, t, l1c.avg)) };
    Point {
        vin,
        load,
        iout: io,
        ccm,
        t_on,
        t_off,
        t_zero,
        duty,
        l1_ripple: l1,
        l2_ripple: l2,
        l1: l1c,
        l2: l2c,
        ripple1: d1,
        ripple2: d2,
        switch: swc,
        diode: summary(&diode_pieces, t),
        c1: Current { rms: rms_about(&c1_pieces, t, c1c.avg), ..c1c },
        v_c1_ripple,
        v_c1,
        i_source,
        i_cin_rms,
        i_cout_rms: rms_about(&output_pieces, t, io),
        v_switch: vin + spec.vout + spec.vf + v_c1_ripple / 2.0,
        v_diode: vin + spec.vout + v_c1_ripple / 2.0,
        p_out,
        p_diode,
        p_extra: vx * io,
        p_in: p_out + p_diode + vx * io,
        p_input: 0.0,
        v_x: vx,
        f_rhpz,
        f_c1,
    }
}

/// Peak-to-peak value of the running integral of a piecewise-linear waveform over one period (the AC part of a
/// capacitor's voltage times its capacitance). Extremes sit at piece ends or where the current crosses zero.
fn peak_to_peak_integral(pieces: &[Piece]) -> f64 {
    let mut q = 0.0;
    let (mut lo, mut hi) = (0.0f64, 0.0f64);
    for &Piece(dt, a, b) in pieces {
        if (a < 0.0) != (b < 0.0) && a != b {
            // Zero crossing inside the piece: the integral peaks there.
            let tc = dt * a / (a - b);
            let qc = q + a * tc / 2.0;
            lo = lo.min(qc);
            hi = hi.max(qc);
        }
        q += dt * (a + b) / 2.0;
        lo = lo.min(q);
        hi = hi.max(q);
    }
    hi - lo
}

/// Series resonance of C1 with the differential-mode inductance (Hz).
fn resonance(parts: &Parts) -> Option<f64> {
    let l = parts.l_loop();
    if l > 0.0 && parts.c1 > 0.0 { Some(1.0 / (2.0 * PI * (parts.c1 * l).sqrt())) } else { None }
}

/// The right-half-plane zero of the control-to-output transfer, in Hz, for any of the three converters. The SEPIC uses the closed form
/// below; the others the averaged model's numerator (D1): with the output node held at zero the three remaining states and the output node's
/// current balance give a 4×4 linear system in (i1, i2, v_C1, d̂) whose determinant is the numerator (the output capacitor drops out).
/// `vo`: V_o' (V; the duty column carries V_in + V_o' in all three); `i1`: the average current of L1 (A); `r`: the load resistance V_out/I_o; `l1`, `l2`: the ripple inductances.
#[allow(clippy::too_many_arguments)]
fn rhpz_numeric(variant: Variant, parts: &Parts, vin: f64, d: f64, vo: f64, i1: f64, io: f64, r: f64, l1: f64, l2: f64) -> Option<f64> {
    if variant == Variant::Sepic {
        return rhpz(parts, r, d, l1, l2);
    }
    rhpz_state_space(variant, parts.c1, vin, d, vo, i1, io, l1, l2)
}

/// The determinant method of [`rhpz_numeric`] for every variant (the SEPIC's result equals its closed form: a test).
#[allow(clippy::too_many_arguments)]
fn rhpz_state_space(variant: Variant, c1: f64, vin: f64, d: f64, vo: f64, i1: f64, io: f64, l1: f64, l2: f64) -> Option<f64> {
    if !(d > 0.0 && d < 1.0 && c1 > 0.0 && io > 0.0) {
        return None;
    }
    let dp = 1.0 - d;
    let isum = i1 + io;
    // (∂f1/∂u, g1, ∂f2/∂u, g2, ∂fu/∂i1, ∂fu/∂i2, gu, ∂fo/∂i1, ∂fo/∂i2, go): the winding equations L·di/dt = f(…) + g·d̂, the C1 equation
    // C1·du/dt, and the output node's current balance (u = the C1 voltage with the sign that makes it positive).
    let (f1u, g1, f2u, g2, fu1, fu2, gu, fo1, fo2, go) = match variant {
        Variant::Sepic => (-dp, vin + vo, d, vin + vo, dp, -d, -isum, dp, dp, -isum),
        Variant::Cuk => (-dp, vin + vo, d, vin + vo, dp, -d, -isum, 0.0, 1.0, 0.0),
        Variant::Zeta => (-dp, vin + vo, d, vin + vo, dp, -d, -isum, 0.0, 1.0, 0.0),
    };
    let det = |s: f64| -> f64 {
        let m = [
            [s * l1, 0.0, -f1u, -g1],
            [0.0, s * l2, -f2u, -g2],
            [-fu1, -fu2, s * c1, -gu],
            [fo1, fo2, 0.0, go],
        ];
        det4_real(m)
    };
    if variant != Variant::Sepic {
        // The output node's balance has no s: the determinant is a quadratic a2·s² + a1·s + a0 (D1). Its right-half-plane roots are a real
        // zero or a complex pair; the zero's frequency is the magnitude of the lowest one (the Ćuk "RHPZ" is such a pair, ω² = (1 − D)/(L1·C1)).
        let (d0, dp1, dm1) = (det(0.0), det(1.0), det(-1.0));
        let (a0, a2, a1) = (d0, 0.5 * (dp1 + dm1) - d0, 0.5 * (dp1 - dm1));
        if a2 == 0.0 {
            return None;
        }
        let disc = a1 * a1 - 4.0 * a2 * a0;
        let mut best: Option<f64> = None;
        if disc >= 0.0 {
            let q = -0.5 * (a1 + a1.signum() * disc.sqrt());
            let roots = [q / a2, if q != 0.0 { a0 / q } else { f64::NAN }];
            for r in roots {
                if r > 0.0 {
                    best = Some(best.map_or(r, |b| b.min(r)));
                }
            }
        } else if -a1 / (2.0 * a2) > 0.0 {
            best = Some((a0 / a2).sqrt());
        }
        return best.map(|w| w / (2.0 * PI));
    }
    // Scan up from 1 rad/s for the first sign change, then bisect.
    let mut lo = 1.0f64;
    let mut flo = det(lo);
    for _ in 0..6000 {
        let hi = lo * 1.004;
        let fhi = det(hi);
        if (flo < 0.0) != (fhi < 0.0) && flo != 0.0 {
            let (mut a, mut b) = (lo, hi);
            for _ in 0..200 {
                let mid = 0.5 * (a + b);
                if (det(mid) < 0.0) == (flo < 0.0) { a = mid } else { b = mid }
            }
            return Some(0.5 * (a + b) / (2.0 * PI));
        }
        lo = hi;
        flo = fhi;
    }
    None
}

fn det4_real(m: [[f64; 4]; 4]) -> f64 {
    let mut a = m;
    let mut det = 1.0;
    for col in 0..4 {
        let piv = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs())).unwrap();
        if a[piv][col] == 0.0 {
            return 0.0;
        }
        if piv != col {
            a.swap(piv, col);
            det = -det;
        }
        det *= a[col][col];
        for row in col + 1..4 {
            let k = a[row][col] / a[col][col];
            for c in col..4 {
                a[row][c] -= k * a[col][c];
            }
        }
    }
    det
}

/// The smallest positive real root of the numerator of the averaged control-to-output transfer (the right-half-plane
/// zero), in Hz. Averaged model of the ideal stage with load R = V_out/I_o, state variables i1, i2, v_C1, v_out:
/// setting v_out = 0 gives  C1·s³ − Rr·(a + b)·C1·s² + D·b·s − Rr·a·b = 0  with a = 1/l1, b = 1/l2 and
/// Rr = R·(1 − D)²/D, R = V_out/I_o. For C1 → 0 the smallest root is Rr·a/D = R·(1 − D)²/(D²·l1), the simple textbook formula; for C1 → ∞ it is
/// Rr·(a + b) = R·(1 − D)²/(D·(l1 ∥ l2)), the inverting buck-boost's zero with the two inductors in parallel.
fn rhpz(parts: &Parts, r: f64, d: f64, l1: f64, l2: f64) -> Option<f64> {
    if !(r.is_finite() && r > 0.0 && d > 0.0 && d < 1.0 && parts.c1 > 0.0) {
        return None;
    }
    let (a, b) = (1.0 / l1, 1.0 / l2);
    let rr = r * (1.0 - d) * (1.0 - d) / d;
    let c = parts.c1;
    let f = |s: f64| c * s * s * s - rr * (a + b) * c * s * s + d * b * s - rr * a * b;
    // Scan up from well below the C1 → 0 estimate for the first sign change, then bisect.
    let s0 = rr * a / d;
    let mut lo = s0 * 1e-4;
    let mut flo = f(lo);
    if flo >= 0.0 {
        return None;
    }
    let mut hi = lo;
    for _ in 0..4000 {
        hi = lo * 1.0035;
        let fhi = f(hi);
        if fhi >= 0.0 {
            for _ in 0..200 {
                let mid = 0.5 * (lo + hi);
                if f(mid) < 0.0 { lo = mid } else { hi = mid }
            }
            return Some(0.5 * (lo + hi) / (2.0 * PI));
        }
        lo = hi;
        flo = fhi;
    }
    let _ = (flo, hi);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 16.0, vout: 12.0, iout: 2.0, fsw: 300e3, vf: 0.7, ripple1: 0.35, ripple2: 0.35, c1_ripple: 0.1, variant: Variant::Sepic, extra: None }
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
    }

    /// Currents balance in both modes, for separate and coupled inductors: the inductor averages are I_in and I_o, C1's
    /// average current is zero, the diode carries the output current, V_in·I_in = P_out + P_diode.
    #[test]
    fn balances() {
        let s = spec();
        for parts in [Parts::single(22e-6, 22e-6, 10e-6), Parts::single(10e-6, 47e-6, 4.7e-6), Parts::coupled(11e-6, 1.0, 10e-6), Parts::coupled(6e-6, 0.9, 10e-6)] {
            for vin in [6.0, 10.0, 16.0] {
                for load in [1.0, 0.3, 0.05] {
                    let p = operate(&s, &parts, vin, load);
                    let what = format!("{parts:?} {vin} V {load}");
                    assert!(close(p.l1.avg, p.i_source, 1e-12), "{what}");
                    assert!(close(p.l2.avg, p.iout, 1e-9), "{what}: L2 avg {}", p.l2.avg);
                    assert!(close(p.diode.avg, p.iout, 1e-9), "{what}: diode avg {} vs {}", p.diode.avg, p.iout);
                    assert!(p.c1.avg.abs() < 1e-9 * (1.0 + p.l1.max), "{what}: C1 avg {}", p.c1.avg);
                    assert!(close(vin * p.i_source, p.p_in, 1e-9), "{what}: {} vs {}", vin * p.i_source, p.p_in);
                    assert!((p.t_on + p.t_off + p.t_zero) * s.fsw <= 1.0 + 1e-9, "{what}");
                    if p.ccm {
                        assert_eq!(p.t_zero, 0.0);
                        // The diode current stays non-negative in CCM.
                        assert!(p.diode.min >= -1e-9 * p.diode.max, "{what}: diode min {}", p.diode.min);
                    } else {
                        // DCM: the two currents at the start of the on-time are (I1p, -I1p): the circulating current.
                        let (lo1, lo2) = (p.l1.min, p.l2.min);
                        assert!(close(lo1, -lo2, 1e-9), "{what}: {lo1} vs {lo2}");
                        assert!(p.diode.min.abs() < 1e-12 + 1e-9 * p.diode.max, "{what}");
                    }
                }
            }
        }
    }

    /// The CCM/DCM boundary agrees with the physical test (diode current reaching zero at the end of the off-time).
    #[test]
    fn boundary_is_the_zero_diode_current() {
        let s = spec();
        let parts = Parts::single(22e-6, 22e-6, 10e-6);
        for vin in [6.0, 11.0, 16.0] {
            let mut flipped = 0;
            let mut last = None;
            for step in 1..=400 {
                let load = step as f64 / 400.0;
                let p = operate(&s, &parts, vin, load);
                // Diode current at the end of the off-time in the CCM waveform.
                let vo = s.vout + s.vf;
                let (l1, l2) = parts.ripple_l();
                let d = vo / (vo + vin);
                let t = 1.0 / s.fsw;
                let end = vo * s.iout * load / vin + s.iout * load - (vin * d * t / l1 + vin * d * t / l2) / 2.0;
                assert_eq!(p.ccm, end >= 0.0 || (end.abs() < 1e-12), "{vin} V load {load}: end {end}");
                if let Some(prev) = last {
                    if prev != p.ccm {
                        flipped += 1;
                    }
                }
                last = Some(p.ccm);
            }
            assert!(flipped <= 1, "{vin} V: mode flips {flipped} times");
        }
    }

    /// The ripple inductance of coupled windings is L_w·(1 + k); k = 0 is two separate inductors.
    #[test]
    fn coupling_sets_the_ripple_inductance() {
        let s = spec();
        let single = operate(&s, &Parts::single(22e-6, 22e-6, 10e-6), 12.0, 1.0);
        let coupled = operate(&s, &Parts::coupled(11e-6, 1.0, 10e-6), 12.0, 1.0);
        assert!(close(single.ripple1, coupled.ripple1, 1e-12) && close(single.ripple2, coupled.ripple2, 1e-12));
        let k0 = operate(&s, &Parts::coupled(22e-6, 0.0, 10e-6), 12.0, 1.0);
        assert!(close(single.l1.rms, k0.l1.rms, 1e-12));
        // No differential-mode resonance for ideal coupling.
        assert!(coupled.f_c1.is_none());
        assert!(single.f_c1.is_some());
    }

    /// Suggested inductances meet the ripple targets at the highest input; suggested C1 meets its ripple target.
    #[test]
    fn suggestions_meet_targets() {
        let s = spec();
        let c1 = suggest_c1(&s);
        for (coupled, k) in [(false, 0.0), (true, 1.0), (true, 0.8)] {
            let (l1, l2) = suggest_l(&s, coupled, k);
            let parts = if coupled { Parts::coupled(l1, k, c1) } else { Parts::single(l1, l2, c1) };
            let p = operate(&s, &parts, s.vin_max, 1.0);
            assert!(p.ccm);
            assert!(p.ripple1 <= s.ripple1 * p.i_source * (1.0 + 1e-9), "{coupled} {k}: {} vs {}", p.ripple1, s.ripple1 * p.i_source);
            assert!(p.ripple2 <= s.ripple2 * p.iout * (1.0 + 1e-9), "{coupled} {k}");
            let low = operate(&s, &parts, s.vin_min, 1.0);
            assert!(low.v_c1_ripple <= s.c1_ripple * s.vin_min * (1.0 + 1e-9), "{} vs {}", low.v_c1_ripple, s.c1_ripple * s.vin_min);
            // The target is tight at the lowest input.
            assert!(close(low.v_c1_ripple, s.c1_ripple * s.vin_min, 1e-9));
        }
    }

    /// Fed-back losses: the stage carries exactly the asked power, in CCM and DCM, positive and negative.
    #[test]
    fn carries_fed_back_losses() {
        let s = spec();
        let parts = Parts::single(22e-6, 22e-6, 10e-6);
        for vin in [6.0, 16.0] {
            for load in [1.0, 0.05] {
                let ideal = operate(&s, &parts, vin, load);
                for px in [0.05 * ideal.p_out, -0.002 * ideal.p_out] {
                    let p = operate_with(&s, &parts, vin, load, px);
                    assert!(close(p.p_extra, px, 1e-12));
                    assert!(close(vin * p.i_source, p.p_in, 1e-9), "{vin} {load}");
                    assert!((px > 0.0) == (p.t_on > ideal.t_on), "{vin} {load} {px}");
                }
            }
        }
    }

    /// The zero is the inverting buck-boost's with L1 ∥ L2 when C1 is huge, the simple formula (L1 alone, D²)
    /// when C1 is tiny, and in between for a real C1.
    #[test]
    fn rhpz_limits() {
        let s = spec();
        let rhpz_of = |c1: f64| operate(&s, &Parts::single(22e-6, 22e-6, c1), 6.0, 1.0);
        let big = rhpz_of(10e-3);
        let tiny = rhpz_of(1e-9);
        assert!(big.ccm && tiny.ccm);
        let d = big.duty;
        let r = s.vout / s.iout;
        let par = (1.0 - d) * (1.0 - d) * r / (2.0 * PI * d * (22e-6 / 2.0));
        let reference = (1.0 - d) * (1.0 - d) * r / (2.0 * PI * d * d * 22e-6);
        assert!((big.f_rhpz.unwrap() / par - 1.0).abs() < 0.01, "{} vs {par}", big.f_rhpz.unwrap());
        assert!((tiny.f_rhpz.unwrap() / reference - 1.0).abs() < 0.01, "{} vs {reference}", tiny.f_rhpz.unwrap());
        let real = rhpz_of(10e-6).f_rhpz.unwrap();
        assert!(real > reference.min(par) * 0.5 && real < par.max(reference) * 1.5, "{real}");
    }

    /// Peak to peak of an integral with a zero crossing.
    #[test]
    fn integral_extremes() {
        // +1 A for 1 s, then -1 A for 3 s: the integral rises to 1 then falls to -2.
        let pp = peak_to_peak_integral(&[Piece(1.0, 1.0, 1.0), Piece(3.0, -1.0, -1.0)]);
        assert!(close(pp, 3.0, 1e-12));
        // A ramp from +1 to -1 over 2 s: the integral peaks at 1 s (0.5) and returns to 0: 0.5 peak to peak.
        let pp = peak_to_peak_integral(&[Piece(2.0, 1.0, -1.0)]);
        assert!(close(pp, 0.5, 1e-12));
    }

    /// The determinant method gives the SEPIC's closed-form zero (separate inductors).
    #[test]
    fn state_space_matches_the_sepic_cubic() {
        let s = Spec { vf: 0.0, ..spec() }; // the closed form ignores the diode drop
        for (l1, l2, c1) in [(22e-6, 22e-6, 10e-6), (10e-6, 47e-6, 4.7e-6), (47e-6, 10e-6, 22e-6)] {
            for vin in [6.0, 10.0, 16.0] {
                let p = operate(&s, &Parts::single(l1, l2, c1), vin, 1.0);
                assert!(p.ccm);
                let vo = s.vout + s.vf;
                let ss = rhpz_state_space(Variant::Sepic, c1, vin, p.duty, vo, p.l1.avg, p.iout, l1, l2).unwrap();
                assert!(close(ss, p.f_rhpz.unwrap(), 1e-5), "{ss} vs {:?}", p.f_rhpz);
            }
        }
    }

    /// Ćuk: the zero is a complex pair at ω² = (1 − D)/(L1·C1), the textbook formula (an independent derivation of the determinant).
    #[test]
    fn cuk_rhpz_is_the_complex_pair() {
        let s = Spec { variant: Variant::Cuk, vout: 35.0, iout: 0.75, vin_min: 6.0, vin_max: 36.0, fsw: 430e3, vf: 0.7, ..spec() };
        for (l1, l2, c1) in [(36e-6, 36e-6, 4.7e-6), (10e-6, 33e-6, 2.2e-6), (22e-6, 22e-6, 1e-6)] {
            for vin in [6.0, 12.0, 30.0] {
                let p = operate(&s, &Parts::single(l1, l2, c1), vin, 1.0);
                if !p.ccm {
                    continue;
                }
                let hand = (1.0 / (2.0 * PI)) * ((1.0 - p.duty) / (l1 * c1)).sqrt();
                assert!(close(p.f_rhpz.unwrap(), hand, 1e-6), "{:?} vs {hand}", p.f_rhpz);
            }
        }
    }

    /// Zeta: the same quadratic as the Ćuk's, (L1·C1·g/D)·s² − I_sum·L1·s + (1 − D)·g/D = 0 with g = V_in + V_o' (an independent derivation: the C1
    /// equation has the SEPIC's sign, u' = ((1 − D)·i1 − D·i2)/C1 with u the voltage of the load-side plate). Its lowest right-half-plane root, a
    /// complex pair at ω² = (1 − D)/(L1·C1) or, with a big C1, two real roots.
    #[test]
    fn zeta_rhpz_is_the_quadratic_root() {
        let s = Spec { variant: Variant::Zeta, vout: 13.2, iout: 3.0, vin_min: 6.0, vin_max: 16.0, fsw: 150e3, vf: 0.05, ripple1: 0.9, ripple2: 0.9, ..spec() };
        let mut pairs = 0;
        for (l1, l2, c1) in [(22e-6, 22e-6, 100e-6), (33e-6, 10e-6, 47e-6), (22e-6, 22e-6, 4.7e-6)] {
            for vin in [6.0, 9.0, 16.0] {
                let p = operate(&s, &Parts::single(l1, l2, c1), vin, 1.0);
                assert!(p.ccm, "{vin}");
                let (d, dp) = (p.duty, 1.0 - p.duty);
                let g = vin + s.vout + s.vf;
                let (a2, a1, a0) = (l1 * c1 * g / d, -(p.l1.avg + p.iout) * l1, dp * g / d);
                let disc = a1 * a1 - 4.0 * a2 * a0;
                let w = if disc < 0.0 {
                    pairs += 1;
                    assert!(close((a0 / a2).sqrt(), (dp / (l1 * c1)).sqrt(), 1e-9));
                    (a0 / a2).sqrt()
                } else {
                    (-a1 - disc.sqrt()) / (2.0 * a2)
                };
                assert!(close(p.f_rhpz.unwrap(), w / (2.0 * PI), 1e-6), "{:?} vs {}", p.f_rhpz, w / (2.0 * PI));
            }
        }
        assert!(pairs > 0, "no complex pair exercised");
    }
}
