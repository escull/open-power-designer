// SPDX-License-Identifier: GPL-3.0-or-later
//! Output rectifiers: a diode or a synchronous rectifier (SR FET) on each output, their losses at an
//! operating point, a suggestion between the two and the voltage rating checks. Design note
//! `design/flyback_rectifiers.md`. SI units throughout.
//!
//! The rectifier current is the secondary current of the power stage (`flyback::SecondaryPoint`): it starts
//! at its peak when the main FET turns off and falls linearly over the off-time (to the CCM valley, or to
//! zero in DCM).

use crate::flyback::{Current, OperatingPoint, Output, SecondaryPoint};
use crate::switching::Fet;

/// Diode data: a fixed drop plus a slope resistance (V_F ≈ v_f + r_d·I) and its recovery charge.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Diode {
    pub name: String,
    pub vf: f64,
    pub rd: f64,
    /// Reverse recovery charge (C); 0 for a Schottky.
    pub qrr: f64,
    /// Repetitive reverse voltage rating V_RRM (V).
    pub v_rrm: f64,
}

/// Synchronous rectifier: a FET switched by an SR controller.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Sync {
    pub fet: Fet,
    /// Gate drive voltage of the SR controller.
    pub vgs: f64,
    /// R_DS(on) at the working temperature / at 25 °C.
    pub rds_hot_factor: f64,
    /// Body-diode conduction before the SR turns on and after it turns off (s).
    pub dead_on: f64,
    pub dead_off: f64,
    /// SR controller's own consumption (W).
    pub p_controller: f64,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Diode,
    Sync,
}

/// One output's rectifier: which kind is fitted, and both candidates (so they can be compared).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Rectifier {
    pub kind: Kind,
    pub diode: Diode,
    pub sync: Sync,
    /// Allowed fraction of the voltage rating at the peak reverse voltage (turn-off ringing is not modelled).
    pub derating: f64,
}

impl Rectifier {
    /// A diode with the output's drop (tab 1 Vf) and a made-up SR candidate (GUESS starting values).
    pub fn new(o: &Output) -> Self {
        Rectifier {
            kind: Kind::Diode,
            diode: Diode { name: "Schottky (made-up values)".into(), vf: o.vf, rd: 0.0, qrr: 0.0, v_rrm: 150.0 },
            sync: Sync { fet: example_sr_fet(), vgs: 10.0, rds_hot_factor: 1.4, dead_on: 50e-9, dead_off: 50e-9, p_controller: 0.05 },
            derating: 0.8,
        }
    }
}

/// A made-up 150 V SR FET so the comparison works without any data (not a real device).
pub fn example_sr_fet() -> Fet {
    Fet {
        name: "Example 150 V SR (made-up values)".into(),
        vds_max: 150.0,
        rds_on: 12e-3,
        qgs: 10e-9,
        qgd: 8e-9,
        qg_th: 6e-9,
        qg: 35e-9,
        coss: 350e-12,
        vgs_th: 2.8,
        v_miller: 4.5,
        vsd: 0.8,
        package: "TO-220".into(),
    }
}

/// Losses of one rectifier at one operating point.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Loss {
    /// Diode: V_F·I_avg + r_d·I_rms². SR: channel I²·R_DS(on) while the FET is on.
    pub conduction: f64,
    /// SR body diode in the dead times (0 for a diode).
    pub body_diode: f64,
    /// Diode reverse recovery (CCM only; 0 in DCM and for an SR, see the note).
    pub recovery: f64,
    /// SR output capacitance: ½·C_oss·V_block²·f, charged every cycle and dissipated in the rectifier (0 for a diode;
    /// a diode's junction capacitance is not modelled).
    pub coss: f64,
    /// SR gate drive and controller (dissipated in the controller, not in the FET).
    pub drive: f64,
}

impl Loss {
    /// What heats the rectifier itself (for its junction temperature).
    pub fn device(&self) -> f64 {
        self.conduction + self.body_diode + self.recovery + self.coss
    }
    pub fn total(&self) -> f64 {
        self.device() + self.drive
    }
}

/// Mean and mean square of a current falling linearly from `a` to `b`, taken over the window [t0, t1] of a
/// ramp of length `t`: (∫i dt, ∫i² dt).
fn ramp_window(a: f64, b: f64, t: f64, t0: f64, t1: f64) -> (f64, f64) {
    if t <= 0.0 || t1 <= t0 {
        return (0.0, 0.0);
    }
    let i = |x: f64| a + (b - a) * x / t;
    let (p, q) = (i(t0), i(t1));
    let d = t1 - t0;
    ((p + q) / 2.0 * d, (p * p + p * q + q * q) / 3.0 * d)
}

pub fn diode_loss(d: &Diode, s: &SecondaryPoint, op: &OperatingPoint, f: f64) -> Loss {
    diode_loss_at(d, &s.current, op.ccm, s.v_diode_reverse.abs(), f)
}

/// A diode carrying `c`, blocking `v_reverse` (V) when the main switch turns on; `ccm`: it still carries current then.
pub fn diode_loss_at(d: &Diode, c: &Current, ccm: bool, v_reverse: f64, f: f64) -> Loss {
    // Recovery only when the diode still carries current as the main FET turns on (CCM). GUESS: Qrr·V_R·f/2
    // in the diode; the rest shows up in the main FET's turn-on.
    let recovery = if ccm && c.min > 0.0 { 0.5 * d.qrr * v_reverse * f } else { 0.0 };
    Loss { conduction: d.vf * c.avg + d.rd * c.rms * c.rms, body_diode: 0.0, recovery, coss: 0.0, drive: 0.0 }
}

pub fn sync_loss(sr: &Sync, s: &SecondaryPoint, op: &OperatingPoint, f: f64) -> Loss {
    sync_loss_at(sr, &s.current, op.t_off, f, s.v_diode_reverse.abs())
}

/// An SR carrying `c` as a straight ramp from `c.max` to `c.min` over its conduction time `t` (s). The body diode
/// conducts in the dead times whichever way the current flows (a negative current at the end, as in a light-load
/// synchronous buck, flows in the other FET's body diode: the same loss). `v_block`: the voltage it blocks (V), for the
/// output capacitance's energy.
pub fn sync_loss_at(sr: &Sync, c: &Current, t: f64, f: f64, v_block: f64) -> Loss {
    let (a, b) = (c.max, c.min);
    let on0 = sr.dead_on.min(t);
    let on1 = (t - sr.dead_off).max(on0);
    let (q_on, _) = ramp_window(a, b, t, 0.0, on0);
    let (_, sq) = ramp_window(a, b, t, on0, on1);
    let (q_off, _) = ramp_window(a, b, t, on1, t);
    let fet = &sr.fet;
    Loss {
        conduction: sq * f * fet.rds_on * sr.rds_hot_factor,
        body_diode: fet.vsd * (q_on.abs() + q_off.abs()) * f,
        recovery: 0.0,
        coss: 0.5 * fet.coss * v_block * v_block * f,
        drive: fet.qg * sr.vgs * f + sr.p_controller,
    }
}

/// Losses of both candidates: (diode, SR).
pub fn both(r: &Rectifier, s: &SecondaryPoint, op: &OperatingPoint, f: f64) -> (Loss, Loss) {
    (diode_loss(&r.diode, s, op, f), sync_loss(&r.sync, s, op, f))
}

/// Losses of the fitted kind.
pub fn loss(r: &Rectifier, s: &SecondaryPoint, op: &OperatingPoint, f: f64) -> Loss {
    match r.kind {
        Kind::Diode => diode_loss(&r.diode, s, op, f),
        Kind::Sync => sync_loss(&r.sync, s, op, f),
    }
}

/// Effective forward drop (device loss / average current): what to use as Vf in the turns ratio.
pub fn effective_drop(l: &Loss, s: &SecondaryPoint) -> f64 {
    if s.current.avg > 0.0 { l.device() / s.current.avg } else { 0.0 }
}

/// An SR is suggested when it saves at least this share of the output's own power and at least
/// `SR_MIN_WATTS` (GUESS: below that the controller, the extra part and the timing risk are not worth it).
pub const SR_MIN_SAVING: f64 = 0.01;
pub const SR_MIN_WATTS: f64 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    /// Diode loss − SR loss (W, totals incl. drive).
    pub saving: f64,
    /// Saving / output power.
    pub share: f64,
}

pub fn suggest(r: &Rectifier, s: &SecondaryPoint, op: &OperatingPoint, f: f64, vout: f64) -> Suggestion {
    let (d, sr) = both(r, s, op, f);
    let saving = d.total() - sr.total();
    let p = vout * s.iout;
    let share = if p > 0.0 { saving / p } else { 0.0 };
    Suggestion { kind: if share >= SR_MIN_SAVING && saving >= SR_MIN_WATTS { Kind::Sync } else { Kind::Diode }, saving, share }
}

impl Rectifier {
    /// Voltage rating of the fitted part.
    pub fn v_rating(&self) -> f64 {
        match self.kind {
            Kind::Diode => self.diode.v_rrm,
            Kind::Sync => self.sync.fet.vds_max,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Peak reverse voltage above the derated rating of the fitted part.
    ReverseVoltage { output: usize, vin: f64, v: f64, limit: f64 },
    /// SR gate drive below the FET's Miller plateau: it would not turn fully on.
    SrDrive { output: usize },
}

/// Checks at Vin max (the highest reverse voltage) for every output.
pub fn check(rects: &[Rectifier], op_vin_max: &OperatingPoint) -> Vec<Problem> {
    let mut v = Vec::new();
    for (output, (r, s)) in rects.iter().zip(&op_vin_max.secondaries).enumerate() {
        let rev = s.v_diode_reverse.abs();
        let limit = r.derating * r.v_rating();
        if rev > limit {
            v.push(Problem::ReverseVoltage { output, vin: op_vin_max.vin, v: rev, limit });
        }
        if r.kind == Kind::Sync && r.sync.vgs <= r.sync.fet.v_miller {
            v.push(Problem::SrDrive { output });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{operate, suggest as suggest_design, Mode, Spec};

    fn spec(mode: Mode) -> Spec {
        Spec {
            vin_min: 85.0,
            vin_max: 375.0,
            fsw: 100e3,
            dmax: 0.45,
            ripple: 0.5,
            mode,
            outputs: vec![
                Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 },
                Output { name: "5 V".into(), vout: 5.0, iout: 0.3, vf: 0.4 },
            ],
            main: 0,
            extra: None,
        }
    }

    /// An SR's output capacitance costs ½·C_oss·V_block²·f as device loss; a diode has none.
    #[test]
    fn sync_coss_loss() {
        let s = spec(Mode::Ccm);
        let o = &s.outputs[0];
        let r = Rectifier::new(o);
        let c = Current { min: 1.0, max: 3.0, avg: 2.0, rms: 2.1 };
        let f = 100e3;
        let l = sync_loss_at(&r.sync, &c, 5e-6, f, 80.0);
        assert!((l.coss - 0.5 * r.sync.fet.coss * 80.0 * 80.0 * f).abs() < 1e-12);
        assert!((l.device() - (l.conduction + l.body_diode + l.coss)).abs() < 1e-12);
        assert_eq!(sync_loss_at(&r.sync, &c, 5e-6, f, 0.0).coss, 0.0);
        assert_eq!(diode_loss_at(&r.diode, &c, true, 80.0, f).coss, 0.0);
    }

    #[test]
    fn diode_default_equals_the_power_stage() {
        let s = spec(Mode::Ccm);
        let op = operate(&s, &suggest_design(&s), 85.0, 1.0);
        for (o, sec) in s.outputs.iter().zip(&op.secondaries) {
            let l = loss(&Rectifier::new(o), sec, &op, s.fsw);
            assert!((l.total() - sec.p_diode).abs() < 1e-12);
            assert!((effective_drop(&l, sec) - o.vf).abs() < 1e-12);
        }
    }

    #[test]
    fn sr_loss_by_hand() {
        for mode in [Mode::Ccm, Mode::Dcm] {
            let s = spec(mode);
            let op = operate(&s, &suggest_design(&s), 85.0, 1.0);
            let sec = &op.secondaries[0];
            let mut r = Rectifier::new(&s.outputs[0]);
            // No dead times: channel loss = I_rms²·R, no body diode.
            r.sync.dead_on = 0.0;
            r.sync.dead_off = 0.0;
            let l = sync_loss(&r.sync, sec, &op, s.fsw);
            let rds = r.sync.fet.rds_on * r.sync.rds_hot_factor;
            assert!((l.conduction - sec.current.rms.powi(2) * rds).abs() < 1e-12 * l.conduction);
            assert_eq!(l.body_diode, 0.0);
            // Dead times: the body diode carries the ramp's ends; channel + body-diode charge = all of it.
            r.sync.dead_on = 100e-9;
            r.sync.dead_off = 200e-9;
            let l2 = sync_loss(&r.sync, sec, &op, s.fsw);
            let c = &sec.current;
            let t = op.t_off;
            let at = |x: f64| c.max + (c.min - c.max) * x / t;
            let q = (c.max + at(100e-9)) / 2.0 * 100e-9 + (at(t - 200e-9) + c.min) / 2.0 * 200e-9;
            assert!((l2.body_diode - r.sync.fet.vsd * q * s.fsw).abs() < 1e-9 * l2.body_diode, "{mode:?}");
            assert!(l2.conduction < l.conduction);
            assert!((l2.drive - (35e-9 * 10.0 * 100e3 + 0.05)).abs() < 1e-12);
        }
    }

    #[test]
    fn suggestion_follows_the_rule_of_thumb() {
        let s = spec(Mode::Ccm);
        let op = operate(&s, &suggest_design(&s), 85.0, 1.0);
        let pick = |k: usize| suggest(&Rectifier::new(&s.outputs[k]), &op.secondaries[k], &op, s.fsw, s.outputs[k].vout);
        // 12 V / 4 A: a 0.5 V diode loses 2 W (4 % of 48 W); the SR far less.
        let a = pick(0);
        assert_eq!(a.kind, Kind::Sync, "{a:?}");
        assert!(a.saving > 1.0);
        // 5 V / 0.3 A: the diode loses ≈ 0.12 W; the SR saves a few tens of mW, below the 0.2 W floor.
        let b = pick(1);
        assert_eq!(b.kind, Kind::Diode, "{b:?}");
    }

    #[test]
    fn rating_check() {
        let s = spec(Mode::Ccm);
        let d = suggest_design(&s);
        let op = operate(&s, &d, 375.0, 1.0);
        let mut rects: Vec<_> = s.outputs.iter().map(Rectifier::new).collect();
        let rev = op.secondaries[0].v_diode_reverse.abs();
        rects[0].diode.v_rrm = rev / 0.8 * 0.99;
        let p = check(&rects, &op);
        assert!(matches!(p.as_slice(), [Problem::ReverseVoltage { output: 0, .. }]), "{p:?}");
        rects[0].diode.v_rrm = 200.0;
        rects[1].kind = Kind::Sync;
        rects[1].sync.vgs = 4.0;
        assert!(matches!(check(&rects, &op).as_slice(), [Problem::SrDrive { output: 1 }]));
    }
}
