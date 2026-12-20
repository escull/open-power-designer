// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching step of the non-isolated stages (slice 2, tab 4): the main FET's losses with the flyback's gate-charge
//! model (`switching::gate_times`), and the rectifier, a diode or a synchronous FET, with the output rectifiers'
//! loss model (`rectifier::diode_loss_at` / `sync_loss_at`). Design note `design/ni_switching.md`. SI units.
//!
//! The main switch carries the inductor current during the on-time in all four stages (high side in the buck, sync
//! buck and inverting buck-boost, low side in the boost); the rectifier carries it during the off-time.
//!
//! - Conduction: I_sw,rms²·R_DS(on)·hot factor.
//! - Turn-on: ½·V_on·I_on·t_rise·f with I_on the inductor valley (0 in DCM); turn-off: ½·V_sw·I_peak·t_fall·f.
//! - C_oss: ½·C·V_on²·f, with C the main FET's C_oss plus the synchronous FET's (it is charged through the main
//!   FET; a diode's own capacitance is left out).
//! - Soft turn-on (synchronous rectifier only): a negative inductor current at turn-on swings the switch node in
//!   the dead time before the main FET turns on. The residue is the larger of √(V² − L·I²/C) (energy) and
//!   V − I·t_dead/C (time); the C_oss loss is ½·C·V_res²·f (0 when fully soft) and the turn-on loss follows V_res.
//! - Diode recovery (CCM): Qrr·V·f/2 in the diode (as for the flyback outputs) and the same again in the main FET.
//!   GUESS split; the synchronous FET's body-diode recovery is not modelled (no Qrr in the FET data).
//!
//! The synchronous rectifier of a buck, boost or inverting buck-boost is taken to run with diode emulation (it
//! stays in DCM at light load, as most controllers do); the synchronous buck is always continuous.

use crate::flyback::Current;
use crate::nonisolated::{operate, Point, Spec};
use crate::rectifier::{self, Diode, Kind, Loss, Sync, SR_MIN_SAVING, SR_MIN_WATTS};
use crate::switching::{gate_times, Fet, GateTimes};
use crate::topology::Topology;

/// Quality factor of the discontinuous-mode ring of the switch node (L with the node's C_oss): its envelope decays
/// with τ = 2·Q·√(L·C). GUESS (a lightly damped ring, a few cycles to settle).
pub const RING_Q: f64 = 5.0;

/// A made-up 100 V FET so the tab works without any data (not a real device).
pub fn example_fet() -> Fet {
    Fet {
        name: "Example 100 V (made-up values)".into(),
        vds_max: 100.0,
        rds_on: 8e-3,
        qgs: 8e-9,
        qgd: 5e-9,
        qg_th: 4e-9,
        qg: 30e-9,
        coss: 400e-12,
        vgs_th: 3.0,
        v_miller: 4.5,
        vsd: 0.8,
        package: "PQFN 5×6".into(),
    }
}

/// Main FET, its drive, and the rectifier.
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
    /// Allowed fraction of V_DS(max) at the peak (switch-node ringing is not modelled).
    pub derating: f64,
    /// The rectifier: kind, both candidates and its derating. The synchronous buck always uses the FET.
    pub rectifier: rectifier::Rectifier,
}

impl Build {
    /// Made-up example parts; the diode at the tab 1 drop. GUESS starting values for the drive and dead times.
    pub fn new(spec: &Spec) -> Self {
        Build {
            fet: example_fet(),
            vgs: 10.0,
            rg: 5.0,
            i_drive_max: 2.0,
            rds_hot_factor: 1.5,
            derating: 0.8,
            rectifier: rectifier::Rectifier {
                kind: if spec.topology == Topology::SyncBuck { Kind::Sync } else { Kind::Diode },
                diode: Diode { name: "Schottky (made-up values)".into(), vf: spec.vf, rd: 0.0, qrr: 0.0, v_rrm: 100.0 },
                sync: Sync { fet: example_fet(), vgs: 10.0, rds_hot_factor: 1.5, dead_on: 30e-9, dead_off: 30e-9, p_controller: 0.0 },
                derating: 0.8,
            },
        }
    }

    /// The rectifier kind actually fitted (the synchronous buck has no diode option).
    pub fn kind(&self, topology: Topology) -> Kind {
        if topology == Topology::SyncBuck { Kind::Sync } else { self.rectifier.kind }
    }
}

/// Losses and stresses at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub times: Option<GateTimes>,
    /// Main FET current at turn-on (inductor valley; 0 in DCM, negative for a soft turn-on) and turn-off (peak).
    pub i_on: f64,
    pub i_off: f64,
    /// Voltage across the main FET at turn-on and while it is off.
    pub v_on: f64,
    /// Voltage still across it when it turns on: `v_on`, less what a negative valley current swings in the dead
    /// time (a synchronous buck); 0 for a full soft turn-on.
    pub v_res: f64,
    pub v_off: f64,
    /// Turn-on without loss (negative current swings the switch node completely first).
    pub soft: bool,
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
    /// The fitted rectifier, and both candidates to compare (diode, synchronous FET).
    pub rect: Loss,
    pub diode: Loss,
    pub sync: Loss,
}

impl Result {
    /// Main FET, its drive and the fitted rectifier.
    pub fn total(&self) -> f64 {
        self.p_fet + self.p_driver + self.rect.total()
    }
}

pub fn evaluate(spec: &Spec, l: f64, b: &Build, p: &Point) -> Result {
    let f = spec.fsw;
    let kind = b.kind(spec.topology);
    let times = gate_times(&b.fet, b.vgs, b.rg);
    let i_on = if p.ccm { p.inductor.min } else { 0.0 };
    let i_off = p.inductor.max;
    let c = b.fet.coss + if kind == Kind::Sync { b.rectifier.sync.fet.coss } else { 0.0 };
    // DCM: when the current reaches zero the node starts at its off-state voltage `p.v_switch` and rings with L and
    // the node capacitance towards the voltage it settles at (buck: Vout, so V_DS = Vin − Vout; boost and inverting:
    // V_DS = Vin). The ring's envelope decays with τ = 2·Q·√(L·C); the turn-on comes `t_zero` after the zero
    // crossing, so V_on = settled + (start − settled)·exp(−t_zero/τ): continuous with the CCM value at the boundary
    // (t_zero = 0) and the settled value deep in DCM. This is the envelope, the worst phase to turn on at.
    let v_settled = if matches!(spec.topology, Topology::Buck | Topology::SyncBuck) { p.vin - spec.vout } else { p.vin };
    let v_on = if p.ccm {
        p.v_switch
    } else {
        let tau = 2.0 * RING_Q * (l * c).sqrt();
        v_settled + (p.v_switch - v_settled) * (-p.t_zero / tau).exp()
    };
    let v_off = p.v_switch;
    // Voltage left on the switch node when the main FET turns on. A negative valley current swings the node
    // during the dead time before it: the swing is limited by the energy (½·L·I² against ½·C·V²) and by the time
    // (the current I charges C by I·t_dead/C, constant-current approximation); the larger residue stands.
    let v_res = if kind == Kind::Sync && i_on < 0.0 {
        let i = -i_on;
        let by_energy = (v_on * v_on - l * i * i / c).max(0.0).sqrt();
        let by_time = (v_on - i * b.rectifier.sync.dead_off / c).max(0.0);
        by_energy.max(by_time)
    } else {
        v_on
    };
    let soft = kind == Kind::Sync && i_on < 0.0 && v_res <= 1e-9;
    let (p_on, p_off) = times.map_or((0.0, 0.0), |t| {
        let on = if soft { 0.0 } else { 0.5 * v_res * i_on.max(0.0) * t.t_rise * f };
        (on, 0.5 * v_off * i_off * t.t_fall * f)
    });
    let p_coss = 0.5 * c * v_res * v_res * f;
    // While it conducts, the rectifier's current falls from the inductor peak to its valley (0 in DCM); the
    // summary's own minimum is the 0 A of the on-time.
    let r = &p.rectifier;
    let rc = Current { min: if p.ccm { p.inductor.min } else { 0.0 }, max: p.inductor.max, avg: r.avg, rms: r.rms };
    let diode = rectifier::diode_loss_at(&b.rectifier.diode, &rc, p.ccm, p.v_rectifier, f);
    // The synchronous FET's C_oss is already in the main FET's p_coss (charged through it): no second count here.
    let sync = rectifier::sync_loss_at(&b.rectifier.sync, &rc, p.t_off, f, 0.0);
    let (rect, p_recovery) = match kind {
        Kind::Diode => (diode, diode.recovery),
        Kind::Sync => (sync, 0.0),
    };
    let p_cond = p.switch.rms * p.switch.rms * b.fet.rds_on * b.rds_hot_factor;
    Result {
        times,
        i_on,
        i_off,
        v_on,
        v_res,
        v_off,
        soft,
        p_cond,
        p_on,
        p_off,
        p_coss,
        p_recovery,
        p_fet: p_cond + p_on + p_off + p_coss + p_recovery,
        p_driver: b.fet.qg * b.vgs * f,
        rect,
        diode,
        sync,
    }
}

/// Diode or synchronous FET, from the larger saving of Vin min and max at full load (thresholds as for the
/// flyback outputs: `rectifier::SR_MIN_SAVING`, `SR_MIN_WATTS`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    /// Diode stage total − synchronous stage total (W; the C_oss and recovery differences included) and its share
    /// of the output power, at `vin`.
    pub saving: f64,
    pub share: f64,
    pub vin: f64,
}

pub fn suggest(spec: &Spec, l: f64, b: &Build) -> Suggestion {
    let with = |kind: Kind| Build { rectifier: rectifier::Rectifier { kind, ..b.rectifier.clone() }, ..b.clone() };
    let (d, s) = (with(Kind::Diode), with(Kind::Sync));
    let at = |vin: f64| {
        let p = operate(spec, l, vin, 1.0);
        let saving = evaluate(spec, l, &d, &p).total() - evaluate(spec, l, &s, &p).total();
        (saving, vin)
    };
    let (saving, vin) = [at(spec.vin_min), at(spec.vin_max)].into_iter().fold((f64::NEG_INFINITY, 0.0), |a, x| if x.0 > a.0 { x } else { a });
    let p_out = spec.vout * spec.iout;
    let share = if p_out > 0.0 { saving / p_out } else { 0.0 };
    let kind = if spec.topology == Topology::SyncBuck || (share >= SR_MIN_SAVING && saving >= SR_MIN_WATTS) { Kind::Sync } else { Kind::Diode };
    Suggestion { kind, saving, share, vin }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// VGS ≤ Vmiller or Vmiller ≤ VGS(th) or R_g ≤ 0.
    DriveCannotSwitch,
    GateCurrent { i: f64, limit: f64 },
    VdsOverRating { vin: f64, v: f64, limit: f64 },
    /// Rectifier reverse voltage (diode) or V_DS (synchronous FET) above its derated rating.
    RectifierOverRating { vin: f64, v: f64, limit: f64 },
    /// Synchronous FET drive not above its Miller plateau.
    SyncDrive,
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &Spec, l: f64, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&b.fet, b.vgs, b.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) if t.i_gate_peak > b.i_drive_max => v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: b.i_drive_max }),
        _ => {}
    }
    let kind = b.kind(spec.topology);
    if kind == Kind::Sync && b.rectifier.sync.vgs <= b.rectifier.sync.fet.v_miller {
        v.push(Problem::SyncDrive);
    }
    let limit = b.derating * b.fet.vds_max;
    let r = &b.rectifier;
    let r_limit = r.derating * if kind == Kind::Sync { r.sync.fet.vds_max } else { r.diode.v_rrm };
    for vin in [spec.vin_min, spec.vin_max] {
        let p = operate(spec, l, vin, 1.0);
        if p.v_switch > limit && !v.iter().any(|x| matches!(x, Problem::VdsOverRating { v, .. } if *v >= p.v_switch)) {
            v.retain(|x| !matches!(x, Problem::VdsOverRating { .. }));
            v.push(Problem::VdsOverRating { vin, v: p.v_switch, limit });
        }
        if p.v_rectifier > r_limit && !v.iter().any(|x| matches!(x, Problem::RectifierOverRating { v, .. } if *v >= p.v_rectifier)) {
            v.retain(|x| !matches!(x, Problem::RectifierOverRating { .. }));
            v.push(Problem::RectifierOverRating { vin, v: p.v_rectifier, limit: r_limit });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nonisolated::suggest_l;

    fn spec(topology: Topology, vin: (f64, f64), vout: f64, iout: f64) -> Spec {
        Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    /// Buck 48 → 12 V, 5 A in CCM: every loss term by hand from the operating point.
    #[test]
    fn buck_by_hand() {
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        b.rectifier.diode.qrr = 20e-9;
        let p = operate(&s, l, 48.0, 1.0);
        assert!(p.ccm);
        let r = evaluate(&s, l, &b, &p);
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        let f = s.fsw;
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs().max(1e-12);
        assert!(near(r.v_on, 48.5) && near(r.v_off, 48.5));
        assert!(near(r.p_cond, p.switch.rms.powi(2) * 8e-3 * 1.5));
        assert!(near(r.p_on, 0.5 * 48.5 * p.inductor.min * t.t_rise * f));
        assert!(near(r.p_off, 0.5 * 48.5 * p.inductor.max * t.t_fall * f));
        assert!(near(r.p_coss, 0.5 * 400e-12 * 48.5 * 48.5 * f));
        assert!(near(r.p_recovery, 0.5 * 20e-9 * 48.0 * f) && near(r.rect.recovery, r.p_recovery));
        // Without slope resistance the diode's conduction loss is the power stage's drop loss.
        assert!(near(r.rect.conduction, p.p_rectifier));
        assert!(near(r.p_driver, 30e-9 * 10.0 * f));
        assert!(near(r.total(), r.p_cond + r.p_on + r.p_off + r.p_coss + 2.0 * r.p_recovery + r.p_driver + r.rect.conduction));
    }

    /// DCM: no turn-on loss, C_oss at the node voltage left at turn-on: between the settled voltage (buck Vin − Vout,
    /// boost Vin) and the off-state voltage, closer to the settled one the longer the idle time.
    #[test]
    fn dcm_turn_on() {
        for (s, v) in [(spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0), 48.0), (spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0), 24.0)] {
            let l = suggest_l(&s);
            let b = Build::new(&s);
            let p = operate(&s, l, s.vin_max, 0.05);
            assert!(!p.ccm, "{:?}", s.topology);
            let r = evaluate(&s, l, &b, &p);
            assert_eq!(r.p_on, 0.0);
            assert!(r.v_on >= v - 1e-12 && r.v_on <= p.v_switch + 1e-12, "{:?}: {}", s.topology, r.v_on);
            assert!((r.p_coss - 0.5 * 400e-12 * r.v_on * r.v_on * s.fsw).abs() < 1e-15);
            // Deeper in DCM (a longer idle time) the node is closer to the settled value.
            let deeper = evaluate(&s, l, &b, &operate(&s, l, s.vin_max, 0.02));
            assert!(deeper.v_on <= r.v_on + 1e-12 && deeper.v_on >= v - 1e-12, "{:?}", s.topology);
        }
    }

    /// No step in the main FET loss where the converter leaves continuous conduction (it used to drop by ½·C·(V_off² −
    /// V_settled²)·f at once, e.g. 31 mW at 25 % load for a 9-15 V / 24 V / 1.5 A boost): the loss changes by at most
    /// a few percent between neighbouring loads, for the diode versions of all four stages.
    #[test]
    fn no_step_at_the_dcm_boundary() {
        for s in [
            spec(Topology::Buck, (36.0, 60.0), 12.0, 4.0),
            spec(Topology::Boost, (9.0, 15.0), 24.0, 1.5),
            spec(Topology::InvertingBuckBoost, (18.0, 36.0), 12.0, 1.5),
        ] {
            let l = suggest_l(&s);
            let b = Build::new(&s);
            for vin in [s.vin_min, s.vin_max] {
                let full = evaluate(&s, l, &b, &operate(&s, l, vin, 1.0));
                let mut prev = full.p_fet;
                let mut jumped = false;
                for k in (1..=200).rev() {
                    let p = operate(&s, l, vin, k as f64 / 200.0);
                    let r = evaluate(&s, l, &b, &p);
                    if (r.p_fet - prev).abs() > 0.06 * full.p_fet {
                        jumped = true;
                    }
                    assert!(!jumped, "{:?} at {vin} V, load {} %: {} after {}", s.topology, k as f64 / 2.0, r.p_fet, prev);
                    prev = r.p_fet;
                }
            }
        }
    }

    /// Synchronous buck: hard switched at full load, soft at light load when the negative current is large
    /// enough; both FETs' C_oss counted when hard.
    #[test]
    fn sync_buck_soft_turn_on() {
        let s = spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0);
        let l = suggest_l(&s);
        let b = Build::new(&s);
        let full = evaluate(&s, l, &b, &operate(&s, l, 48.0, 1.0));
        assert!(!full.soft && full.p_on > 0.0);
        assert!((full.p_coss - 0.5 * 800e-12 * 48.0 * 48.0 * s.fsw).abs() < 1e-15);
        assert_eq!(full.rect, full.sync);
        let light_p = operate(&s, l, 48.0, 0.02);
        // The 30 ns dead time of the starting parts is too short to swing 800 pF through 48 V with about 1 A:
        // the node is only partly swung (a residue is left, so part of the C_oss loss stays).
        let slow = evaluate(&s, l, &b, &light_p);
        assert!(light_p.inductor.min < 0.0 && !slow.soft && slow.v_res > 0.0 && slow.v_res < slow.v_on);
        assert!(slow.p_coss > 0.0 && slow.p_coss < full.p_coss);
        // A longer dead time gets the full soft turn-on.
        let mut b = b;
        b.rectifier.sync.dead_off = 100e-9;
        let light = evaluate(&s, l, &b, &light_p);
        assert!(light.soft && light.v_res == 0.0 && light.p_on == 0.0 && light.p_coss == 0.0);
        // No step in the C_oss loss as the load falls (it used to drop all at once where the energy sufficed).
        let mut prev = full.p_coss;
        for k in (0..=200).rev() {
            let r = evaluate(&s, l, &Build::new(&s), &operate(&s, l, 48.0, k as f64 / 200.0));
            assert!((r.p_coss - prev).abs() < 0.1 * full.p_coss, "load {} %: {} after {}", k as f64 / 2.0, r.p_coss, prev);
            prev = r.p_coss;
        }
        // A diode can never be fitted.
        let mut d = b.clone();
        d.rectifier.kind = Kind::Diode;
        assert_eq!(evaluate(&s, l, &d, &light_p), light);
        assert_eq!(suggest(&s, l, &d).kind, Kind::Sync);
    }

    /// Low output voltage at high current: the synchronous FET is suggested; a 48 V boost at 0.3 A keeps the diode.
    #[test]
    fn suggestion() {
        let s = spec(Topology::Buck, (10.0, 14.0), 1.8, 10.0);
        let g = suggest(&s, suggest_l(&s), &Build::new(&s));
        assert_eq!(g.kind, Kind::Sync, "{g:?}");
        let s = spec(Topology::Boost, (12.0, 24.0), 48.0, 0.3);
        let mut b = Build::new(&s);
        b.rectifier.sync.fet.coss = 2e-9;
        assert_eq!(suggest(&s, suggest_l(&s), &b).kind, Kind::Diode);
    }

    /// Ratings at the corners: the boost switch sees Vout + Vf, the inverting stage Vin + |Vout| + Vf.
    #[test]
    fn ratings() {
        let s = spec(Topology::Boost, (12.0, 24.0), 90.0, 0.5);
        let l = suggest_l(&s);
        let b = Build::new(&s);
        let v = check(&s, l, &b);
        assert!(v.contains(&Problem::VdsOverRating { vin: 12.0, v: 90.5, limit: 80.0 }), "{v:?}");
        assert!(v.iter().any(|p| matches!(p, Problem::RectifierOverRating { v, .. } if *v == 90.0)), "{v:?}");
        let s = spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7);
        assert!(check(&s, suggest_l(&s), &Build::new(&s)).is_empty());
        let mut b = Build::new(&s);
        b.vgs = 4.0;
        b.rectifier.kind = Kind::Sync;
        b.rectifier.sync.vgs = 4.0;
        let v = check(&s, suggest_l(&s), &b);
        assert!(v.contains(&Problem::DriveCannotSwitch) && v.contains(&Problem::SyncDrive), "{v:?}");
    }
}
