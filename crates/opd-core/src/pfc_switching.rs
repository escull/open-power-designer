// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching step of the boost PFC (slice 4, tab 4): the boost FET with its drive, the boost diode and the input
//! bridge, with their losses averaged over the line cycle. Design note `design/pfc_switching.md`. SI units.
//!
//! The FET and diode losses use the same per-period model as the buck / boost family (`ni_switching`): every
//! switching period of the half line cycle is solved by `pfc::line_points` (ripple valley and peak, on-time, CCM or
//! DCM) and its losses are added up, so the losses follow the changing duty and current over the cycle.
//!
//! - Conduction: I_sw,rms²·R_DS(on)·hot factor, with the on-time ramp valley → peak.
//! - Turn-on (CCM): ½·V·I_valley·t_rise·f; turn-off: ½·V·I_peak·t_fall·f, V = bus + diode drop. In DCM the turn-on
//!   current is 0 and the FET turns on at the switch-node valley, taken as the rectified line voltage.
//! - C_oss: ½·C·V_on²·f.
//! - Diode: V_F·I_avg + r_d·I_rms²; recovery (CCM) Qrr·V·f/2 in the diode and the same again in the FET's turn-on
//!   (`rectifier::diode_loss_at`; for a SiC Schottky Qrr is its capacitive charge). GUESS split, as in the other
//!   families.
//! - Bridge: the total drop of tab 1 times the mean rectified current, shared by four diodes (rating check only).
//!
//! The boost diode is always a diode: a synchronous boost rectifier is not used in a CCM PFC (it would shoot
//! through at the zero crossings without a bidirectional control; tab 3's assumptions).

use crate::flyback::Current;
use crate::pfc::{self, LinePoint, Spec};
use crate::rectifier::{self, Diode, Loss};
use crate::switching::{gate_times, Fet, GateTimes};

/// Line-angle steps over the half cycle (as `pfc::operate`).
const STEPS: usize = 360;

/// A made-up 650 V FET so the tab works without any data (not a real device).
pub fn example_fet() -> Fet {
    Fet {
        name: "Example 650 V PFC FET (made-up values)".into(),
        vds_max: 650.0,
        rds_on: 0.12,
        qgs: 8e-9,
        qgd: 12e-9,
        qg_th: 4e-9,
        qg: 40e-9,
        coss: 90e-12,
        vgs_th: 3.5,
        v_miller: 5.5,
        vsd: 0.9,
        package: "TO-247".into(),
    }
}

/// FET with its drive, boost diode and bridge.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub fet: Fet,
    /// Gate drive voltage and total gate resistance (driver + external + FET internal).
    pub vgs: f64,
    pub rg: f64,
    /// Peak gate current the driver can deliver (A).
    pub i_drive_max: f64,
    /// R_DS(on) at the working temperature / at 25 °C.
    pub rds_hot_factor: f64,
    /// Allowed fraction of the voltage ratings at the peak (switch-node ringing is not modelled).
    pub derating: f64,
    pub diode: Diode,
    /// Bridge diodes' reverse voltage rating (V).
    pub bridge_vrrm: f64,
}

impl Build {
    /// Made-up example parts; the diode at the tab 1 drop. GUESS starting values for the drive.
    pub fn new(spec: &Spec) -> Self {
        Build {
            fet: example_fet(),
            vgs: 12.0,
            rg: 10.0,
            i_drive_max: 2.0,
            rds_hot_factor: 1.7,
            derating: 0.8,
            diode: Diode { name: "SiC Schottky (made-up values)".into(), vf: spec.vf, rd: 0.0, qrr: 20e-9, v_rrm: 650.0 },
            bridge_vrrm: 600.0,
        }
    }
}

/// Losses of one switching period (W, as if every period were like this one).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PeriodLoss {
    pub cond: f64,
    pub on: f64,
    pub off: f64,
    pub coss: f64,
    /// Diode recovery seen by the FET at turn-on.
    pub recovery: f64,
    pub diode: Loss,
}

impl PeriodLoss {
    pub fn fet(&self) -> f64 {
        self.cond + self.on + self.off + self.coss + self.recovery
    }
}

/// The losses of the period `p` (zero where the bridge blocks).
pub fn period_loss(spec: &Spec, b: &Build, times: Option<GateTimes>, p: &LinePoint) -> PeriodLoss {
    if p.il_avg <= 0.0 || p.t_on + p.t_off <= 0.0 {
        return PeriodLoss::default();
    }
    let f = spec.fsw;
    let (lo, hi) = (p.il_min, p.il_max);
    let sq = lo * lo + lo * hi + hi * hi;
    let v_off = spec.vout + spec.vf;
    let v_on = if p.ccm { v_off } else { p.vin };
    let i_on = if p.ccm { lo } else { 0.0 };
    let (on, off) = times.map_or((0.0, 0.0), |t| (0.5 * v_on * i_on * t.t_rise * f, 0.5 * v_off * hi * t.t_fall * f));
    let rms_sw_sq = f * p.t_on * sq / 3.0;
    let c = Current { min: lo, max: hi, avg: f * p.t_off * (lo + hi) / 2.0, rms: (f * p.t_off * sq / 3.0).sqrt() };
    let diode = rectifier::diode_loss_at(&b.diode, &c, p.ccm, v_off, f);
    PeriodLoss {
        cond: rms_sw_sq * b.fet.rds_on * b.rds_hot_factor,
        on,
        off,
        coss: 0.5 * b.fet.coss * v_on * v_on * f,
        recovery: diode.recovery,
        diode,
    }
}

/// Losses at one line voltage, full load, averaged over the line cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub vac: f64,
    pub times: Option<GateTimes>,
    pub p_cond: f64,
    pub p_on: f64,
    pub p_off: f64,
    pub p_coss: f64,
    pub p_recovery: f64,
    /// FET total (conduction + switching + C_oss + recovery) and its gate drive (dissipated in the driver).
    pub p_fet: f64,
    pub p_driver: f64,
    pub diode: Loss,
    pub p_bridge: f64,
    /// Highest FET current (ripple peak) over the cycle, and the stresses.
    pub i_peak: f64,
    pub v_switch: f64,
    pub v_bridge_rev: f64,
}

impl Result {
    /// FET, its drive, diode and bridge.
    pub fn total(&self) -> f64 {
        self.p_fet + self.p_driver + self.diode.total() + self.p_bridge
    }
}

pub fn evaluate(spec: &Spec, l: f64, b: &Build, vac: f64) -> Result {
    let times = gate_times(&b.fet, b.vgs, b.rg);
    let pts = pfc::line_points(spec, l, vac, STEPS);
    let n = pts.len() as f64;
    let mut acc = PeriodLoss::default();
    let mut i_peak = 0.0f64;
    for p in &pts {
        let q = period_loss(spec, b, times, p);
        acc.cond += q.cond / n;
        acc.on += q.on / n;
        acc.off += q.off / n;
        acc.coss += q.coss / n;
        acc.recovery += q.recovery / n;
        for (a, x) in [
            (&mut acc.diode.conduction, q.diode.conduction),
            (&mut acc.diode.body_diode, q.diode.body_diode),
            (&mut acc.diode.recovery, q.diode.recovery),
        ] {
            *a += x / n;
        }
        i_peak = i_peak.max(p.il_max);
    }
    let o = pfc::operate(spec, l, vac);
    Result {
        vac,
        times,
        p_cond: acc.cond,
        p_on: acc.on,
        p_off: acc.off,
        p_coss: acc.coss,
        p_recovery: acc.recovery,
        p_fet: acc.fet(),
        p_driver: b.fet.qg * b.vgs * spec.fsw,
        diode: acc.diode,
        // Four bridge diodes, each carrying the mean rectified current of its half cycle.
        p_bridge: 2.0 * spec.v_bridge * o.bridge.avg,
        i_peak,
        v_switch: o.v_switch,
        v_bridge_rev: 2f64.sqrt() * vac,
    }
}

/// FET and boost-diode loss of each switching period over the half cycle, for the plot: (angle, FET W, diode W).
pub fn profile(spec: &Spec, l: f64, b: &Build, vac: f64, steps: usize) -> Vec<(f64, f64, f64)> {
    let times = gate_times(&b.fet, b.vgs, b.rg);
    pfc::line_points(spec, l, vac, steps)
        .iter()
        .map(|p| {
            let q = period_loss(spec, b, times, p);
            (p.theta, q.fet(), q.diode.total())
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// VGS ≤ Vmiller or Vmiller ≤ VGS(th) or R_g ≤ 0.
    DriveCannotSwitch,
    GateCurrent { i: f64, limit: f64 },
    VdsOverRating { v: f64, limit: f64 },
    DiodeOverRating { v: f64, limit: f64 },
    BridgeOverRating { vac: f64, v: f64, limit: f64 },
    /// The diode's V_F differs from the drop of tab 1 that the stage's power balance uses.
    DropMismatch { vf: f64, tab1: f64 },
}

/// Checks at the line range ends, full load.
pub fn check(spec: &Spec, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&b.fet, b.vgs, b.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) if t.i_gate_peak > b.i_drive_max => v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: b.i_drive_max }),
        _ => {}
    }
    let v_off = spec.vout + spec.vf;
    if v_off > b.derating * b.fet.vds_max {
        v.push(Problem::VdsOverRating { v: v_off, limit: b.derating * b.fet.vds_max });
    }
    if v_off > b.derating * b.diode.v_rrm {
        v.push(Problem::DiodeOverRating { v: v_off, limit: b.derating * b.diode.v_rrm });
    }
    let vpk = 2f64.sqrt() * spec.vac_max;
    if vpk > b.derating * b.bridge_vrrm {
        v.push(Problem::BridgeOverRating { vac: spec.vac_max, v: vpk, limit: b.derating * b.bridge_vrrm });
    }
    if (b.diode.vf - spec.vf).abs() > 0.05 {
        v.push(Problem::DropMismatch { vf: b.diode.vf, tab1: spec.vf });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    fn near(a: f64, b: f64, rel: f64) -> bool {
        (a - b).abs() <= rel * b.abs().max(1e-12)
    }

    /// One CCM period by hand.
    #[test]
    fn one_ccm_period_by_hand() {
        let s = spec();
        let b = Build::new(&s);
        let t = gate_times(&b.fet, b.vgs, b.rg);
        let p = LinePoint { theta: 1.0, vin: 100.0, duty: 0.75, ccm: true, il_avg: 3.0, il_min: 2.5, il_max: 3.5, t_on: 7.5e-6, t_off: 2.5e-6 };
        let q = period_loss(&s, &b, t, &p);
        let f = s.fsw;
        let tt = t.unwrap();
        let sq = 2.5f64 * 2.5 + 2.5 * 3.5 + 3.5 * 3.5;
        assert!(near(q.cond, f * 7.5e-6 * sq / 3.0 * 0.12 * 1.7, 1e-12));
        assert!(near(q.on, 0.5 * 401.5 * 2.5 * tt.t_rise * f, 1e-12));
        assert!(near(q.off, 0.5 * 401.5 * 3.5 * tt.t_fall * f, 1e-12));
        assert!(near(q.coss, 0.5 * 90e-12 * 401.5 * 401.5 * f, 1e-12));
        assert!(near(q.diode.conduction, 1.5 * f * 2.5e-6 * 3.0, 1e-12));
        assert!(near(q.recovery, 0.5 * 20e-9 * 401.5 * f, 1e-12));
    }

    /// DCM: no turn-on loss, C_oss at the line voltage, no recovery.
    #[test]
    fn dcm_period() {
        let s = spec();
        let b = Build::new(&s);
        let p = LinePoint { theta: 0.01, vin: 5.0, duty: 0.01, ccm: false, il_avg: 0.1, il_min: 0.0, il_max: 1.0, t_on: 0.1e-6, t_off: 9e-6 };
        let q = period_loss(&s, &b, gate_times(&b.fet, b.vgs, b.rg), &p);
        assert_eq!(q.on, 0.0);
        assert_eq!(q.recovery, 0.0);
        assert!(near(q.coss, 0.5 * 90e-12 * 25.0 * s.fsw, 1e-12));
    }

    /// Over the cycle: the diode's conduction loss is V_F times the output current (its mean current is Iout), the
    /// bridge loss is the line side's extra power, and the total grows with the FET's R_DS(on).
    #[test]
    fn cycle_balances() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let b = Build::new(&s);
        for vac in [85.0, 230.0, 265.0] {
            let r = evaluate(&s, l, &b, vac);
            let o = pfc::operate(&s, l, vac);
            assert!(near(r.diode.conduction, s.vf * s.pout / s.vout, 0.01), "{vac}: {}", r.diode.conduction);
            assert!(near(r.p_bridge, o.p_in - s.p_stage(), 1e-9));
            assert!(r.p_fet > 0.0 && r.total() > r.p_fet);
            let hot = Build { fet: Fet { rds_on: 0.24, ..b.fet.clone() }, ..b.clone() };
            assert!(evaluate(&s, l, &hot, vac).p_cond > 1.99 * r.p_cond);
        }
        // Low line carries more current: more FET conduction loss.
        assert!(evaluate(&s, l, &b, 85.0).p_cond > evaluate(&s, l, &b, 230.0).p_cond);
    }

    #[test]
    fn checks() {
        let s = spec();
        let mut b = Build::new(&s);
        assert!(check(&s, &b).is_empty(), "{:?}", check(&s, &b));
        b.fet.vds_max = 450.0;
        b.diode.vf = 1.2;
        b.vgs = 5.0;
        let v = check(&s, &b);
        assert!(v.contains(&Problem::DriveCannotSwitch));
        assert!(v.iter().any(|p| matches!(p, Problem::VdsOverRating { .. })));
        assert!(v.iter().any(|p| matches!(p, Problem::DropMismatch { .. })));
        b.bridge_vrrm = 400.0;
        assert!(check(&s, &b).iter().any(|p| matches!(p, Problem::BridgeOverRating { .. })));
    }

    #[test]
    fn profile_covers_the_half_cycle() {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let pr = profile(&s, l, &Build::new(&s), 230.0, 100);
        assert_eq!(pr.len(), 100);
        assert!(pr.iter().all(|x| x.1 >= 0.0 && x.2 >= 0.0));
    }
}
