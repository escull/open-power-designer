// SPDX-License-Identifier: GPL-3.0-or-later
//! Single-phase boost PFC power stage in continuous conduction (slice 4, 2026-10-30). This
//! is a textbook model written from the boost relations (`design/pfc_stage.md`), checked by energy balance.
//!
//! Ideal average-current control: the inductor's low-frequency current follows the rectified line,
//! i_L(θ) = Ipk·|sin θ|, so the input current is a sine in phase with the line. The boost cell is solved
//! per switching period at each line angle with the rectified voltage v(θ) = max(0, √2·Vac·|sin θ| − Vbridge):
//!
//! * duty D = (Vout + Vf − v)/(Vout + Vf), ripple ΔI = v·D·T/L, CCM while i_L ≥ ΔI/2;
//! * below that the stage is in DCM (near the line zero crossings): peak Ip = √(2·i_L·T/(L·(1/v + 1/v_off))),
//!   v_off = Vout + Vf − v. The average inductor current is still taken as the ideal sine there (the control loop
//!   is assumed to keep it; real controllers distort it a little: GUESS, listed in the note).
//!
//! Sizing: the stage input power is Pout + P_loss + Vf·Iout (Iout = Pout/Vout; P_loss = losses fed back from tab 6),
//! and Ipk makes the cycle mean of v·i_L equal to it, so the diode's average current is exactly Iout. The line side
//! adds the bridge drop; the bridge blocks around the zero crossings (v < 0), so the line current has a short dead
//! zone there and the power factor is a little below 1 (more at low line).

use std::f64::consts::PI;

use crate::flyback::Current;
use crate::inductor_part::Swing;
use crate::nonisolated::{summary, Piece};

/// Requirements of the PFC stage (SI units; line voltages RMS).
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub vac_min: f64,
    pub vac_max: f64,
    pub f_line: f64,
    /// Regulated bus voltage (V).
    pub vout: f64,
    pub pout: f64,
    pub fsw: f64,
    /// Boost diode forward drop (V).
    pub vf: f64,
    /// Total bridge drop (two diodes in series, V).
    pub v_bridge: f64,
    /// Ripple target: peak-to-peak inductor ripple as a share of the peak line current.
    pub ripple: f64,
    /// Losses beyond the diode and bridge drops that the stage supplies (W; tab 6 feedback, 0 = ideal).
    pub p_loss: f64,
}

/// Number of line-angle steps over half a cycle (midpoint rule).
const STEPS: usize = 360;

impl Spec {
    fn iout(&self) -> f64 {
        self.pout / self.vout
    }

    /// Power the boost cell takes from the rectified line (W).
    pub fn p_stage(&self) -> f64 {
        self.pout + self.p_loss + self.vf * self.iout()
    }

    fn v_rect(&self, vac: f64, theta: f64) -> f64 {
        (2f64.sqrt() * vac * theta.sin().abs() - self.v_bridge).max(0.0)
    }

    /// Peak of the low-frequency inductor current at line voltage `vac`.
    pub fn ipk(&self, vac: f64) -> f64 {
        let m = (0..STEPS)
            .map(|k| {
                let th = (k as f64 + 0.5) * PI / STEPS as f64;
                self.v_rect(vac, th) * th.sin()
            })
            .sum::<f64>()
            / STEPS as f64;
        self.p_stage() / m
    }

    /// Why the requirements do not make a boost PFC (`None` when they do).
    pub fn problem(&self) -> Option<String> {
        let vpk = 2f64.sqrt() * self.vac_max;
        if self.vac_min <= 0.0 || self.vac_min > self.vac_max {
            Some("the line range is empty".into())
        } else if self.vout <= vpk + self.vf {
            Some(format!(
                "a boost PFC steps up: the bus ({} V) must stay above the line peak ({vpk:.0} V)",
                self.vout
            ))
        } else {
            None
        }
    }
}

/// The inductance (H) that holds the ripple at `spec.ripple` of the peak line current where it is largest, over the
/// line angle and the line range (ideal stage, no fed-back losses so the suggestion does not move with them).
pub fn suggest_l(spec: &Spec) -> f64 {
    suggest_l_at(spec, false)
}

/// As [`suggest_l`]; with `low_line_only` the ripple target is held at the lowest line voltage alone (P5b): a smaller
/// inductance, with more ripple (and a longer DCM stretch near the zero crossings) at the high end of the range.
pub fn suggest_l_at(spec: &Spec, low_line_only: bool) -> f64 {
    let ideal = Spec { p_loss: 0.0, ..spec.clone() };
    let vo = spec.vout + spec.vf;
    let ends = if low_line_only { vec![spec.vac_min] } else { vec![spec.vac_min, spec.vac_max] };
    ends.into_iter()
        .map(|vac| {
            let ipk = ideal.ipk(vac);
            (0..STEPS)
                .map(|k| {
                    let th = (k as f64 + 0.5) * PI / STEPS as f64;
                    let v = ideal.v_rect(vac, th);
                    v * (vo - v) / vo / (spec.fsw * spec.ripple * ipk)
                })
                .fold(0.0, f64::max)
        })
        .fold(0.0, f64::max)
}

/// One switching period at one line angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinePoint {
    pub theta: f64,
    /// Rectified input voltage (V).
    pub vin: f64,
    pub duty: f64,
    pub ccm: bool,
    /// Low-frequency inductor current, and the minimum and maximum within the period (A).
    pub il_avg: f64,
    pub il_min: f64,
    pub il_max: f64,
    pub t_on: f64,
    pub t_off: f64,
}

/// Switching-period pieces of the inductor current: on-time (the switch), off-time (the diode).
fn period(spec: &Spec, l: f64, vin: f64, il: f64) -> (LinePoint, [Piece; 2]) {
    let t = 1.0 / spec.fsw;
    let vo = spec.vout + spec.vf;
    let empty = LinePoint { theta: 0.0, vin, duty: 0.0, ccm: false, il_avg: 0.0, il_min: 0.0, il_max: 0.0, t_on: 0.0, t_off: 0.0 };
    if vin < 1e-6 || il <= 0.0 {
        return (empty, [Piece(0.0, 0.0, 0.0), Piece(0.0, 0.0, 0.0)]);
    }
    let voff = vo - vin;
    let d = voff / vo;
    let di = vin * d * t / l;
    if il >= di / 2.0 {
        let (lo, hi) = (il - di / 2.0, il + di / 2.0);
        let p = LinePoint { duty: d, ccm: true, il_avg: il, il_min: lo, il_max: hi, t_on: d * t, t_off: (1.0 - d) * t, ..empty };
        (p, [Piece(d * t, lo, hi), Piece((1.0 - d) * t, hi, lo)])
    } else {
        let ip = (2.0 * il * t / (l * (1.0 / vin + 1.0 / voff))).sqrt();
        let (ton, toff) = (ip * l / vin, ip * l / voff);
        let p = LinePoint { duty: ton / t, ccm: false, il_avg: il, il_min: 0.0, il_max: ip, t_on: ton, t_off: toff, ..empty };
        (p, [Piece(ton, 0.0, ip), Piece(toff, ip, 0.0)])
    }
}

/// One line voltage: currents over the whole line cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    pub vac: f64,
    /// Peak of the low-frequency inductor current = peak of the line current (A).
    pub ipk: f64,
    pub iin_rms: f64,
    /// Line-side real power (W) and power factor (bridge drop only).
    pub p_in: f64,
    pub pf: f64,
    /// Share of the line cycle in which the stage is in CCM.
    pub ccm_fraction: f64,
    pub duty_min: f64,
    pub duty_max: f64,
    /// Whole-cycle summaries (average, RMS, extremes) of the inductor, switch and diode currents.
    pub inductor: Current,
    pub switch: Current,
    pub diode: Current,
    /// One bridge diode (line-frequency current only).
    pub bridge: Current,
    /// Bus capacitor: current at twice the line frequency, and the switching-frequency part (RMS).
    pub c_lf_rms: f64,
    pub c_hf_rms: f64,
    /// Highest peak-to-peak ripple in the cycle (A).
    pub ripple_pp: f64,
    /// Smallest inductance of the line cycle (H; a swinging inductor's at the peak current).
    pub l_min: f64,
    /// Switch voltage (bus + diode drop, ideal; V).
    pub v_switch: f64,
}

/// The stage at line voltage `vac` with inductance `l`.
pub fn operate(spec: &Spec, l: f64, vac: f64) -> Operation {
    operate_by(spec, vac, STEPS, &|_, _| l)
}

/// Line-angle steps over the half cycle when the inductance swings with the current (each step iterates).
const SWING_STEPS: usize = 60;

/// The inductance a swinging inductor (powder core, part with an L(I) curve) presents in one switching period at the
/// rectified voltage `vin` and line-frequency current `il`: the chord of its flux linkage over the period's current
/// swing, by damped fixed-point iteration (as `inductor_part::operate_swing`), times `scale`.
pub fn swing_l(spec: &Spec, sw: &dyn Swing, scale: f64, vin: f64, il: f64) -> f64 {
    let mut l = sw.l_at(il) * scale;
    for _ in 0..40 {
        let (p, _) = period(spec, l, vin, il);
        if p.il_avg <= 0.0 {
            break;
        }
        let l_new = scale * sw.chord(if p.ccm { p.il_min } else { 0.0 }, p.il_max);
        if !(l_new.is_finite() && l_new > 0.0) {
            break;
        }
        let done = (l_new - l).abs() <= 1e-7 * l;
        l = 0.5 * (l + l_new);
        if done {
            break;
        }
    }
    l
}

/// [`operate`] with a swinging inductance (`scale` 1 = nominal, 1 − tol = lowest).
pub fn operate_swing(spec: &Spec, sw: &dyn Swing, scale: f64, vac: f64) -> Operation {
    operate_by(spec, vac, SWING_STEPS, &|vin, il| swing_l(spec, sw, scale, vin, il))
}

/// The line points with a swinging inductance, each with the inductance of its period.
pub fn line_points_swing(spec: &Spec, sw: &dyn Swing, scale: f64, vac: f64, steps: usize) -> Vec<(LinePoint, f64)> {
    let ipk = spec.ipk(vac);
    (0..steps)
        .map(|k| {
            let th = (k as f64 + 0.5) * PI / steps as f64;
            let (v, il) = (spec.v_rect(vac, th), ipk * th.sin());
            let l = swing_l(spec, sw, scale, v, il);
            let (p, _) = period(spec, l, v, il);
            (LinePoint { theta: th, ..p }, l)
        })
        .collect()
}

/// The stage over the line half cycle in `steps` steps, with the inductance `l_for(vin, il)` of each period.
fn operate_by(spec: &Spec, vac: f64, steps: usize, l_for: &dyn Fn(f64, f64) -> f64) -> Operation {
    let ipk = spec.ipk(vac);
    let n = steps as f64;
    let mut l_min = f64::INFINITY;
    // Line current: the sine where the bridge conducts, zero in the dead zone around the zero crossings.
    let (mut i_abs, mut i_sq) = (0.0, 0.0);
    let (mut ccm_n, mut dmin, mut dmax, mut rpp) = (0.0, f64::INFINITY, 0.0f64, 0.0f64);
    // (average, mean square) accumulators for inductor, switch, diode; extremes.
    let mut acc = [[0.0f64; 2]; 3];
    let mut ext = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for k in 0..steps {
        let th = (k as f64 + 0.5) * PI / n;
        let v = spec.v_rect(vac, th);
        let il = ipk * th.sin();
        let l = if v < 1e-6 || il <= 0.0 { 1.0 } else { l_for(v, il) };
        let (p, pieces) = period(spec, l, v, il);
        if p.il_avg > 0.0 {
            l_min = l_min.min(l);
            i_abs += p.il_avg / n;
            i_sq += p.il_avg * p.il_avg / n;
            if p.ccm {
                ccm_n += 1.0;
            }
            dmin = dmin.min(p.duty);
            dmax = dmax.max(p.duty);
            if p.ccm {
                rpp = rpp.max(p.il_max - p.il_min);
            }
        }
        let t = 1.0 / spec.fsw;
        let sets: [&[Piece]; 3] = [&pieces, &pieces[..1], &pieces[1..]];
        for (i, s) in sets.iter().enumerate() {
            let c = summary(s, t);
            acc[i][0] += c.avg / n;
            acc[i][1] += c.rms * c.rms / n;
            if !s.iter().all(|q| q.0 == 0.0) {
                ext[i] = (ext[i].0.min(c.min), ext[i].1.max(c.max));
            }
        }
    }
    let cur = |i: usize| Current {
        min: if ext[i].0.is_finite() { ext[i].0 } else { 0.0 },
        max: if ext[i].1.is_finite() { ext[i].1 } else { 0.0 },
        avg: acc[i][0],
        rms: acc[i][1].sqrt(),
    };
    let (inductor, switch, diode) = (cur(0), cur(1), cur(2));
    let iout = spec.iout();
    let iin_rms = i_sq.sqrt();
    let p_in = spec.p_stage() + spec.v_bridge * i_abs;
    Operation {
        vac,
        ipk,
        iin_rms,
        p_in,
        pf: p_in / (vac * iin_rms),
        ccm_fraction: ccm_n / n,
        duty_min: if dmin.is_finite() { dmin } else { 0.0 },
        duty_max: dmax,
        inductor,
        switch,
        diode,
        bridge: Current { min: 0.0, max: ipk, avg: i_abs / 2.0, rms: iin_rms / 2f64.sqrt() },
        c_lf_rms: iout / 2f64.sqrt(),
        c_hf_rms: (diode.rms * diode.rms - 1.5 * iout * iout).max(0.0).sqrt(),
        ripple_pp: rpp,
        l_min: if l_min.is_finite() { l_min } else { 0.0 },
        v_switch: spec.vout + spec.vf,
    }
}

/// The inductor and switch currents over the line cycle for the plots: one point per `steps`-th of a half cycle.
pub fn line_points(spec: &Spec, l: f64, vac: f64, steps: usize) -> Vec<LinePoint> {
    let ipk = spec.ipk(vac);
    (0..steps)
        .map(|k| {
            let th = (k as f64 + 0.5) * PI / steps as f64;
            let (p, _) = period(spec, l, spec.v_rect(vac, th), ipk * th.sin());
            LinePoint { theta: th, ..p }
        })
        .collect()
}

/// Bus capacitance (F) that holds the bus above `vmin` for `t_hold` at full load, with the stage efficiency `eff`
/// (energy ½C(Vout² − Vmin²) = Pout·t/eff).
pub fn holdup_capacitance(pout: f64, eff: f64, t_hold: f64, vout: f64, vmin: f64) -> f64 {
    2.0 * pout * t_hold / eff / (vout * vout - vmin * vmin)
}

/// Peak-to-peak bus ripple at twice the line frequency (V) for the load current `iout` and capacitance `c`
/// (sinusoidal charge exchange, ESR left out).
pub fn bus_ripple_pp(iout: f64, f_line: f64, c: f64) -> f64 {
    iout / (2.0 * PI * f_line * c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            vac_min: 85.0,
            vac_max: 265.0,
            f_line: 50.0,
            vout: 400.0,
            pout: 300.0,
            fsw: 100e3,
            vf: 1.5,
            v_bridge: 1.8,
            ripple: 0.3,
            p_loss: 0.0,
        }
    }

    #[test]
    fn diode_average_is_the_output_current() {
        let s = spec();
        let l = suggest_l(&s);
        for vac in [85.0, 115.0, 230.0, 265.0] {
            let op = operate(&s, l, vac);
            assert!((op.diode.avg - s.pout / s.vout).abs() < 1e-3 * s.pout / s.vout, "{vac}: {}", op.diode.avg);
        }
    }

    #[test]
    fn power_balance_and_power_factor() {
        let s = Spec { p_loss: 12.0, ..spec() };
        let l = suggest_l(&s);
        let op = operate(&s, l, 230.0);
        // Line power = Pout + losses + diode drop + bridge drop.
        let expect = s.pout + 12.0 + 1.5 * 0.75 + 1.8 * 2.0 * op.ipk / PI;
        assert!((op.p_in - expect).abs() < 0.01 * (op.p_in - s.pout - 12.0), "{} vs {expect}", op.p_in);
        assert!(op.pf > 0.995 && op.pf <= 1.0, "{}", op.pf);
        // Input current rms is about Pin/Vac.
        assert!((op.iin_rms - op.p_in / 230.0).abs() < 0.01 * op.iin_rms);
    }

    #[test]
    fn low_line_sizing_is_smaller_and_meets_the_target_there() {
        let s = spec();
        let (all, low) = (suggest_l(&s), suggest_l_at(&s, true));
        eprintln!("whole range {all:e} H, low line {low:e} H");
        assert!(low < all);
        assert_eq!(suggest_l_at(&s, false), all);
        let op = operate(&s, low, s.vac_min);
        assert!((op.ripple_pp / (s.ripple * op.ipk) - 1.0).abs() < 0.01, "{}", op.ripple_pp / (s.ripple * op.ipk));
        let hi = operate(&s, low, s.vac_max);
        eprintln!("ripple at high line {:.0} % of target", 100.0 * hi.ripple_pp / (s.ripple * hi.ipk));
    }

    #[test]
    fn suggested_l_meets_the_ripple_target() {
        let s = spec();
        let l = suggest_l(&s);
        for vac in [s.vac_min, s.vac_max] {
            let op = operate(&s, l, vac);
            assert!(op.ripple_pp <= s.ripple * op.ipk * 1.001, "{vac}: {} vs {}", op.ripple_pp, s.ripple * op.ipk);
        }
        // One end of the line range sets the inductance: the ripple is met with equality there.
        let worst = [s.vac_min, s.vac_max]
            .into_iter()
            .map(|v| {
                let op = operate(&s, l, v);
                op.ripple_pp / (s.ripple * op.ipk)
            })
            .fold(0.0, f64::max);
        assert!((worst - 1.0).abs() < 0.02, "{worst}");
    }

    #[test]
    fn ccm_most_of_the_cycle_at_full_load() {
        let s = spec();
        let op = operate(&s, suggest_l(&s), 115.0);
        assert!(op.ccm_fraction > 0.85 && op.ccm_fraction < 1.0, "{}", op.ccm_fraction);
        // Switch and diode currents add up to the inductor current (mean squares too).
        let ms = |c: &Current| c.rms * c.rms;
        assert!((ms(&op.switch) + ms(&op.diode) - ms(&op.inductor)).abs() < 1e-9 * ms(&op.inductor));
        assert!((op.switch.avg + op.diode.avg - op.inductor.avg).abs() < 1e-12);
    }

    #[test]
    fn inductor_rms_about_the_line_value_plus_ripple() {
        let s = spec();
        let op = operate(&s, suggest_l(&s), 230.0);
        assert!(op.inductor.rms > op.ipk / 2f64.sqrt());
        assert!(op.inductor.rms < op.ipk / 2f64.sqrt() * 1.02);
        assert_eq!(op.v_switch, 401.5);
    }

    #[test]
    fn holdup_and_ripple() {
        let c = holdup_capacitance(300.0, 0.95, 0.02, 400.0, 300.0);
        assert!((c - 2.0 * 300.0 * 0.02 / 0.95 / 70000.0).abs() < 1e-12);
        assert!((bus_ripple_pp(0.75, 50.0, 100e-6) - 0.75 / (2.0 * PI * 50.0 * 100e-6)).abs() < 1e-9);
    }

    #[test]
    fn rejects_a_bus_below_the_line_peak() {
        let s = Spec { vout: 350.0, ..spec() };
        assert!(s.problem().is_some());
        assert!(spec().problem().is_none());
    }
}
