// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching step of the SEPIC (slice 6, tab 4): the main FET's losses with the flyback's gate-charge model
//! (`switching::gate_times`) and the output diode with the rectifier loss model (`rectifier::diode_loss_at`). The build is the
//! non-isolated family's (`ni_switching::Build`): FET, drive, rectifier data; the SEPIC always uses the diode (no synchronous
//! rectifier: maintainer scope 2026-11-03). Design note `design/sepic_switching.md`. SI units.
//!
//! The switch carries i1 + i2 during the on-time, the diode the same sum during the off-time (`sepic::Point`).
//! - Conduction: I_sw,rms²·R_DS(on)·hot factor.
//! - Turn-on: ½·V_on·I_on·t_rise·f with I_on = i1 + i2 at the valley (0 in DCM); turn-off: ½·V_sw·I_peak·t_fall·f.
//! - V_on: the off-state peak in CCM (the node sits at V_in + V_o' when the switch turns on); in DCM the diode current has reached zero,
//!   i1 = −i2 circulates through the source, L1, C1 and L2, and the node settles at V_C1 = V_in.
//! - C_oss: ½·C·V_on²·f.
//! - Diode: V_F·I_avg + r_d·I_rms² and, in CCM, the recovery charge Q_rr·V_R·f/2 in the diode and the same again in the FET (GUESS split, as the other stages).

use crate::flyback::Current;
use crate::ni_switching::Build;
use crate::rectifier::{self, Loss};
use crate::sepic::{self, Parts, Point, Spec};
use crate::switching::{gate_times, GateTimes};

/// Starting parts: the non-isolated family's made-up FET and a diode at the requirements' drop.
pub fn new_build(spec: &Spec) -> Build {
    let s = crate::nonisolated::Spec {
        topology: crate::topology::Topology::Boost,
        vin_min: spec.vin_min,
        vin_max: spec.vin_max,
        vout: spec.vout,
        iout: spec.iout,
        fsw: spec.fsw,
        vf: spec.vf,
        ripple: spec.ripple1,
        extra: None,
    };
    Build::new(&s)
}

/// Losses and stresses at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub times: Option<GateTimes>,
    /// Main FET current at turn-on (the valley of i1 + i2; 0 in DCM) and turn-off (the peak).
    pub i_on: f64,
    pub i_off: f64,
    /// Voltage across the main FET at turn-on and while it is off.
    pub v_on: f64,
    pub v_off: f64,
    pub p_cond: f64,
    pub p_on: f64,
    pub p_off: f64,
    pub p_coss: f64,
    /// Diode recovery charge seen by the main FET at turn-on.
    pub p_recovery: f64,
    /// Main FET total (conduction + switching + C_oss + recovery).
    pub p_fet: f64,
    /// Main FET gate drive (in the driver and gate resistors).
    pub p_driver: f64,
    pub diode: Loss,
}

impl Result {
    /// Main FET, its drive and the diode.
    pub fn total(&self) -> f64 {
        self.p_fet + self.p_driver + self.diode.total()
    }
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let f = spec.fsw;
    let times = gate_times(&b.fet, b.vgs, b.rg);
    // The summary's own minimum of the switch current is the 0 A of the off-time: the valley is that of i1 + i2.
    let valley = p.l1.min + p.l2.min;
    let i_on = if p.ccm { valley } else { 0.0 };
    let i_off = p.switch.max;
    let v_on = if p.ccm { p.v_switch } else { p.vin };
    let v_off = p.v_switch;
    let (p_on, p_off) = times.map_or((0.0, 0.0), |t| (0.5 * v_on * i_on.max(0.0) * t.t_rise * f, 0.5 * v_off * i_off * t.t_fall * f));
    let p_coss = 0.5 * b.fet.coss * v_on * v_on * f;
    // The diode's current falls from the peak to the valley of i1 + i2 over the off-time (the valley is 0 in DCM).
    let rc = Current { min: if p.ccm { valley } else { 0.0 }, max: p.diode.max, avg: p.diode.avg, rms: p.diode.rms };
    let diode = rectifier::diode_loss_at(&b.rectifier.diode, &rc, p.ccm, p.v_diode, f);
    let p_cond = p.switch.rms * p.switch.rms * b.fet.rds_on * b.rds_hot_factor;
    let p_recovery = diode.recovery;
    Result {
        times,
        i_on,
        i_off,
        v_on,
        v_off,
        p_cond,
        p_on,
        p_off,
        p_coss,
        p_recovery,
        p_fet: p_cond + p_on + p_off + p_coss + p_recovery,
        p_driver: b.fet.qg * b.vgs * f,
        diode,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// VGS ≤ Vmiller or Vmiller ≤ VGS(th) or R_g ≤ 0.
    DriveCannotSwitch,
    GateCurrent { i: f64, limit: f64 },
    VdsOverRating { vin: f64, v: f64, limit: f64 },
    DiodeOverRating { vin: f64, v: f64, limit: f64 },
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &Spec, parts: &Parts, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&b.fet, b.vgs, b.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) if t.i_gate_peak > b.i_drive_max => v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: b.i_drive_max }),
        _ => {}
    }
    let limit = b.derating * b.fet.vds_max;
    let d_limit = b.rectifier.derating * b.rectifier.diode.v_rrm;
    let (mut worst_v, mut worst_d) = (None::<(f64, f64)>, None::<(f64, f64)>);
    for vin in [spec.vin_min, spec.vin_max] {
        let p = sepic::operate(spec, parts, vin, 1.0);
        if p.v_switch > limit && worst_v.is_none_or(|(_, x)| p.v_switch > x) {
            worst_v = Some((vin, p.v_switch));
        }
        if p.v_diode > d_limit && worst_d.is_none_or(|(_, x)| p.v_diode > x) {
            worst_d = Some((vin, p.v_diode));
        }
    }
    if let Some((vin, x)) = worst_v {
        v.push(Problem::VdsOverRating { vin, v: x, limit });
    }
    if let Some((vin, x)) = worst_d {
        v.push(Problem::DiodeOverRating { vin, v: x, limit: d_limit });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None }
    }

    /// CCM, every term by hand from the operating point.
    #[test]
    fn ccm_by_hand() {
        let s = spec();
        let (l1, l2) = sepic::suggest_l(&s, false, 0.0);
        let parts = Parts::single(l1, l2, sepic::suggest_c1(&s));
        let mut b = new_build(&s);
        b.rectifier.diode.qrr = 20e-9;
        b.rectifier.diode.rd = 0.01;
        let p = sepic::operate(&s, &parts, 6.0, 1.0);
        assert!(p.ccm);
        let r = evaluate(&s, &b, &p);
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        let f = s.fsw;
        assert_eq!(r.i_on, p.l1.min + p.l2.min);
        assert_eq!(r.i_off, p.l1.max + p.l2.max);
        assert!((r.p_cond - p.switch.rms.powi(2) * b.fet.rds_on * b.rds_hot_factor).abs() < 1e-15);
        assert!((r.p_on - 0.5 * p.v_switch * r.i_on * t.t_rise * f).abs() < 1e-12);
        assert!((r.p_off - 0.5 * p.v_switch * r.i_off * t.t_fall * f).abs() < 1e-12);
        assert!((r.p_coss - 0.5 * b.fet.coss * p.v_switch.powi(2) * f).abs() < 1e-15);
        assert!((r.diode.conduction - (b.rectifier.diode.vf * p.diode.avg + 0.01 * p.diode.rms.powi(2))).abs() < 1e-12);
        assert!((r.diode.recovery - 0.5 * 20e-9 * p.v_diode * f).abs() < 1e-12);
        assert!((r.p_recovery - r.diode.recovery).abs() < 1e-18);
        assert!((r.total() - (r.p_fet + r.p_driver + r.diode.total())).abs() < 1e-15);
    }

    /// DCM: no turn-on loss (the current is zero) and no recovery; the node has settled at V_in.
    #[test]
    fn dcm_turns_on_at_zero_current() {
        let s = spec();
        let parts = Parts::single(20e-6, 20e-6, 10e-6);
        let mut b = new_build(&s);
        b.rectifier.diode.qrr = 20e-9;
        let p = sepic::operate(&s, &parts, 15.0, 0.1);
        assert!(!p.ccm);
        let r = evaluate(&s, &b, &p);
        assert_eq!((r.i_on, r.p_on, r.diode.recovery), (0.0, 0.0, 0.0));
        assert_eq!(r.v_on, 15.0);
    }

    #[test]
    fn checks_flag_ratings_and_drive() {
        let s = spec();
        let parts = Parts::single(60e-6, 50e-6, 5.6e-6);
        let mut b = new_build(&s);
        assert!(check(&s, &parts, &b).is_empty(), "{:?}", check(&s, &parts, &b));
        b.fet.vds_max = 20.0;
        b.rectifier.diode.v_rrm = 20.0;
        b.vgs = 1.0;
        let v = check(&s, &parts, &b);
        assert!(v.iter().any(|p| matches!(p, Problem::VdsOverRating { vin, .. } if *vin == 15.0)));
        assert!(v.iter().any(|p| matches!(p, Problem::DiodeOverRating { .. })));
        assert!(v.contains(&Problem::DriveCannotSwitch));
    }
}
