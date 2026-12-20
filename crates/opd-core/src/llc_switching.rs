// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching step of the LLC family (slice 9, tab 4): the main FETs (two in the half bridge, four in the full bridge, all the same part) with the gate-charge model
//! (`switching::gate_times`) and the secondary rectifiers, each a diode or a synchronous FET. Design note `design/llc_switching.md` (assumptions S1-S8). SI units.
//!
//! The stage is the tank as built (`llc_transformer::as_built`), at each point's own operating frequency. Per main FET, one turn-on and one turn-off per period:
//! - conduction: I_fet,rms²·R_DS(on)·hot factor (the tank's current for one half period);
//! - turn-off at the tank's current at the switching instant, the node capacitance 2·C_eq taking the current as the channel closes ([`turn_off_energy`]);
//! - turn-on: none while the node swings within the dead time; else ½·V_left·|I|·t_rise·f and ½·C_oss·V_left²·f at the voltage left on the drain;
//! - body diode: from the end of the node's swing to the end of the dead time, V_SD·I_off·(t_dead − t_tr)·f.
//!
//! The rectifier turns off by itself at zero current below the resonance, so a diode's recovery is charged only where the half period ends with it still conducting (above the
//! resonance). That recovery is not charged to the main FETs: they turn on softly, and the charge flows through the tank.

use crate::bridge_switching::{RectLosses, Suggestion};
use crate::llc::{operate, Point, Secondary, Spec, Variant};
use crate::rectifier::{diode_loss_at, example_sr_fet, Diode, Kind, Loss, Rectifier, Sync, SR_MIN_SAVING, SR_MIN_WATTS};
use crate::switching::{gate_times, turn_off_energy, Fet, GateTimes};

/// A rectifier current at the end of the half period below this share of the output current counts as zero (the rectifier turned off by itself).
const RECT_OFF_SHARE: f64 = 0.01;

/// The main FETs with their drive and the secondary rectifiers.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    /// The main FET (each of the two or four).
    pub fet: Fet,
    /// Gate drive voltage, total gate resistance and the driver's peak current.
    pub vgs: f64,
    pub rg: f64,
    pub i_drive_max: f64,
    /// R_DS(on) at the working temperature / at 25 °C.
    pub rds_hot_factor: f64,
    /// Allowed fraction of V_DS(max) at the off-state voltage.
    pub derating: f64,
    /// The rectifier devices (all the same part: two for the centre tap, four for the full-bridge rectifier).
    pub rectifier: Rectifier,
}

impl Build {
    /// Made-up example parts; the diodes at the tab 1 drop. GUESS starting values.
    pub fn new(spec: &Spec) -> Self {
        let schottky = Diode { name: "Schottky (made-up values)".into(), vf: spec.vf, rd: 0.0, qrr: 0.0, v_rrm: 100.0 };
        let sr = Sync { fet: example_sr_fet(), vgs: 10.0, rds_hot_factor: 1.4, dead_on: 50e-9, dead_off: 50e-9, p_controller: 0.05 };
        Build {
            fet: Fet::example(),
            vgs: 10.0,
            rg: 5.0,
            i_drive_max: 2.0,
            rds_hot_factor: 1.5,
            derating: 0.8,
            rectifier: Rectifier { kind: Kind::Diode, diode: schottky, sync: sr, derating: 0.8 },
        }
    }
}

/// Main FETs in the stage.
pub fn switch_count(v: Variant) -> usize {
    if v == Variant::Full { 4 } else { 2 }
}

/// Rectifier devices in the stage.
pub fn rectifier_count(s: Secondary) -> usize {
    if s == Secondary::FullBridgeRect { 4 } else { 2 }
}

/// Losses and stresses at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub times: Option<GateTimes>,
    /// Main FETs in the stage; the FET figures below are for each one.
    pub switches: usize,
    /// Zero-voltage turn-on at this point.
    pub soft: bool,
    /// Current at turn-off (positive: inductive), and the size of the current in a hard turn-on (0 when soft).
    pub i_off: f64,
    pub i_on: f64,
    /// Drain voltage left at turn-on (0 when soft), at turn-off, and the peak off-state voltage (the rail plus the body-diode clamp).
    pub v_on: f64,
    pub v_off: f64,
    pub v_stress: f64,
    pub p_cond: f64,
    pub p_on: f64,
    pub p_off: f64,
    pub p_coss: f64,
    pub p_body: f64,
    /// Each main FET's total.
    pub p_fet: f64,
    /// Gate drive of all main FETs (in the driver).
    pub p_driver: f64,
    /// Rectifier devices in the stage and the figures for each.
    pub n_rect: usize,
    pub rect: RectLosses,
    /// The rectifier turned off by itself at zero current.
    pub rect_soft: bool,
}

impl Result {
    /// Every FET, its drive and every rectifier device.
    pub fn total(&self) -> f64 {
        self.switches as f64 * self.p_fet + self.p_driver + self.n_rect as f64 * self.rect.fitted.total()
    }
}

/// A synchronous FET's loss at `p`. The current is close to a half sine of peak I_pk over the conduction time: near its ends it rises at π·I_pk/t_cond, so the body diode carries little in the dead times;
/// above the resonance the half period ends with `i_rect_off` still flowing, which the turn-off dead time carries in full.
fn sync_loss(sr: &Sync, spec: &Spec, p: &Point) -> Loss {
    let c = &p.rect;
    let f = p.fs;
    let v_r = spec.rectifier_voltage();
    let t = p.t_cond.max(1e-12);
    let slope = std::f64::consts::PI * c.max / t;
    let (on, off) = (sr.dead_on.min(t), sr.dead_off.min(t));
    let charge = 0.5 * slope * on * on + 0.5 * slope * off * off + p.i_rect_off * off;
    Loss {
        conduction: c.rms * c.rms * sr.fet.rds_on * sr.rds_hot_factor,
        body_diode: sr.fet.vsd * charge * f,
        recovery: 0.0,
        coss: 0.5 * sr.fet.coss * v_r * v_r * f,
        drive: sr.fet.qg * sr.vgs * f + sr.p_controller,
    }
}

/// Losses and stresses at `p`, an operating point of the stage `spec`.
pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let f = p.fs;
    let k = switch_count(spec.variant);
    let times = gate_times(&b.fet, b.vgs, b.rg);
    let soft = p.zvs.ok;
    let (i_on, v_on) = if soft { (0.0, 0.0) } else { (p.i_off.abs(), p.zvs.v_ds_on) };
    let v_off = p.vin + b.fet.vsd;
    let (p_on, p_off) = times.map_or((0.0, 0.0), |t| (0.5 * v_on * i_on * t.t_rise * f, turn_off_energy(p.i_off, t.t_fall, 2.0 * spec.c_eq, v_off) * f));
    let p_coss = 0.5 * b.fet.coss * v_on * v_on * f;
    let p_body = if soft { b.fet.vsd * p.i_off * (spec.dead_time - p.zvs.t_tr).max(0.0) * f } else { 0.0 };
    let p_cond = p.fet.rms * p.fet.rms * b.fet.rds_on * b.rds_hot_factor;
    let rect_soft = p.i_rect_off <= RECT_OFF_SHARE * p.iout.abs();
    let v_r = spec.rectifier_voltage();
    let mut diode = diode_loss_at(&b.rectifier.diode, &p.rect, false, v_r, f);
    if !rect_soft {
        diode.recovery = 0.5 * b.rectifier.diode.qrr * v_r * f;
    }
    let sync = sync_loss(&b.rectifier.sync, spec, p);
    let fitted = if b.rectifier.kind == Kind::Diode { diode } else { sync };
    Result {
        times,
        switches: k,
        soft,
        i_off: p.i_off,
        i_on,
        v_on,
        v_off,
        v_stress: v_off,
        p_cond,
        p_on,
        p_off,
        p_coss,
        p_body,
        p_fet: p_cond + p_on + p_off + p_coss + p_body,
        p_driver: k as f64 * b.fet.qg * b.vgs * f,
        n_rect: rectifier_count(spec.secondary),
        rect: RectLosses { fitted, diode, sync, v_reverse: v_r },
        rect_soft,
    }
}

/// Diode or synchronous FET, from the larger saving of Vin min and max at full load (thresholds as for the flyback outputs).
pub fn suggest(spec: &Spec, b: &Build) -> Suggestion {
    let with = |kind: Kind| {
        let mut x = b.clone();
        x.rectifier.kind = kind;
        x
    };
    let (d, s) = (with(Kind::Diode), with(Kind::Sync));
    let (saving, vin) = [spec.vin_min, spec.vin_max]
        .into_iter()
        .map(|vin| {
            let p = operate(spec, vin, 1.0);
            (evaluate(spec, &d, &p).total() - evaluate(spec, &s, &p).total(), vin)
        })
        .fold((f64::NEG_INFINITY, 0.0), |a, x| if x.0 > a.0 { x } else { a });
    let p_out = spec.vout * spec.iout;
    let share = if p_out > 0.0 { saving / p_out } else { 0.0 };
    let kind = if share >= SR_MIN_SAVING && saving >= SR_MIN_WATTS { Kind::Sync } else { Kind::Diode };
    Suggestion { kind, saving, share, vin }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// VGS ≤ Vmiller or Vmiller ≤ VGS(th) or R_g ≤ 0 (main FET).
    DriveCannotSwitch,
    GateCurrent { i: f64, limit: f64 },
    /// The gate takes longer to turn the FET off than the dead time lasts: the other FET of the leg turns on into it.
    DeadTimeShort { t_fall: f64, dead: f64 },
    /// The off-state voltage above the derated rating.
    VdsOverRating { vin: f64, v: f64, limit: f64 },
    /// The rectifier's reverse voltage (diode) or V_DS (FET) above its derated rating.
    RectifierOverRating { v: f64, limit: f64 },
    /// A synchronous FET's drive not above its Miller plateau.
    SyncDrive,
    /// The chosen FET's output capacitance is larger than the C_eq tab 2 sizes the zero-voltage transitions for (which includes the stray capacitance).
    CossAboveCeq { fet: f64, c_eq: f64 },
}

/// Checks of the parts against the stage's ratings (the top of the input range sets the voltage).
pub fn check(spec: &Spec, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&b.fet, b.vgs, b.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) => {
            if t.i_gate_peak > b.i_drive_max {
                v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: b.i_drive_max });
            }
            if t.t_fall > spec.dead_time {
                v.push(Problem::DeadTimeShort { t_fall: t.t_fall, dead: spec.dead_time });
            }
        }
    }
    if b.fet.coss > spec.c_eq {
        v.push(Problem::CossAboveCeq { fet: b.fet.coss, c_eq: spec.c_eq });
    }
    if b.rectifier.kind == Kind::Sync && b.rectifier.sync.vgs <= b.rectifier.sync.fet.v_miller {
        v.push(Problem::SyncDrive);
    }
    let (limit, stress) = (b.derating * b.fet.vds_max, spec.vin_max + b.fet.vsd);
    if stress > limit {
        v.push(Problem::VdsOverRating { vin: spec.vin_max, v: stress, limit });
    }
    let (r_limit, v_r) = (b.rectifier.derating * b.rectifier.v_rating(), spec.rectifier_voltage());
    if v_r > r_limit {
        v.push(Problem::RectifierOverRating { v: v_r, limit: r_limit });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * b.abs().max(1e-12)
    }

    fn spec(v: Variant, sec: Secondary) -> Spec {
        Spec { dead_time: 250e-9, ..Spec::starter(v, sec) }
    }

    /// Half bridge at full load, soft: every term by hand from the operating point.
    #[test]
    fn half_bridge_by_hand() {
        let s = spec(Variant::Half, Secondary::CenterTap);
        let b = Build::new(&s);
        let p = operate(&s, s.vin_max, 1.0);
        let r = evaluate(&s, &b, &p);
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        assert!(r.soft && r.switches == 2 && r.n_rect == 2);
        assert_eq!((r.i_on, r.v_on, r.p_on, r.p_coss), (0.0, 0.0, 0.0, 0.0));
        assert!(near(r.p_cond, p.fet.rms.powi(2) * b.fet.rds_on * b.rds_hot_factor));
        assert!(near(r.p_off, turn_off_energy(p.i_off, t.t_fall, 2.0 * s.c_eq, s.vin_max + b.fet.vsd) * p.fs));
        assert!(r.p_off < 0.1 * 0.5 * s.vin_max * p.i_off * t.t_fall * p.fs, "the capacitance keeps the overlap small: {}", r.p_off);
        assert!(near(r.p_body, b.fet.vsd * p.i_off * (s.dead_time - p.zvs.t_tr) * p.fs));
        assert!(near(r.p_driver, 2.0 * b.fet.qg * b.vgs * p.fs));
        assert!(near(r.total(), 2.0 * r.p_fet + r.p_driver + 2.0 * r.rect.fitted.total()));
    }

    /// The turn-off energy against a numerical integration of v·i_channel, with the rail reached and not; the hard-switched limit as the capacitance goes to zero.
    #[test]
    fn turn_off_energy_by_integration() {
        let integrate = |i: f64, tf: f64, c: f64, v_max: f64| {
            let n = 200_000;
            (0..n)
                .map(|k| {
                    let t = tf * (k as f64 + 0.5) / n as f64;
                    let v = (i * t * t / (2.0 * c * tf)).min(v_max);
                    v * i * (1.0 - t / tf) * tf / n as f64
                })
                .sum::<f64>()
        };
        for (i, tf, c, v) in [(2.3, 14e-9, 500e-12, 420.0), (10.0, 50e-9, 100e-12, 400.0), (30.0, 100e-9, 50e-12, 400.0)] {
            let e = turn_off_energy(i, tf, c, v);
            let want = integrate(i, tf, c, v);
            assert!((e / want - 1.0).abs() < 1e-5, "{i} A: {e} vs {want}");
        }
        let hard = 0.5 * 400.0 * 5.0 * 30e-9;
        assert!((turn_off_energy(5.0, 30e-9, 1e-18, 400.0) / hard - 1.0).abs() < 1e-3);
        assert_eq!(turn_off_energy(5.0, 30e-9, 0.0, 400.0), hard);
        assert_eq!(turn_off_energy(-1.0, 30e-9, 100e-12, 400.0), 0.0);
    }

    /// Losing the zero-voltage swing charges the overlap and the C_oss at what is left of the drain voltage, and no body-diode time.
    #[test]
    fn hard_turn_on_is_charged() {
        let mut s = spec(Variant::Half, Secondary::CenterTap);
        s.dead_time = 10e-9;
        let b = Build::new(&s);
        let p = operate(&s, s.vin_max, 1.0);
        assert!(!p.zvs.ok);
        let r = evaluate(&s, &b, &p);
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        assert!(!r.soft && r.v_on > 0.0 && near(r.v_on, p.zvs.v_ds_on));
        assert!(near(r.p_on, 0.5 * r.v_on * p.i_off.abs() * t.t_rise * p.fs));
        assert!(near(r.p_coss, 0.5 * b.fet.coss * r.v_on * r.v_on * p.fs));
        assert_eq!(r.p_body, 0.0);
    }

    /// Every pairing: the diodes' conduction is the stage's drop loss, and the devices are counted right.
    #[test]
    fn all_pairings() {
        for v in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let b = Build::new(&s);
                let p = operate(&s, s.vin_min, 1.0);
                let r = evaluate(&s, &b, &p);
                assert_eq!(r.switches, if v == Variant::Full { 4 } else { 2 });
                assert_eq!(r.n_rect, if sec == Secondary::FullBridgeRect { 4 } else { 2 });
                assert!((r.n_rect as f64 * r.rect.diode.conduction / p.p_rect - 1.0).abs() < 1e-3, "{v:?}/{sec:?}: {} vs {}", r.n_rect as f64 * r.rect.diode.conduction, p.p_rect);
            }
        }
    }

    /// Recovery only where the half period ends with the rectifier conducting: below the resonance it turns off by itself.
    #[test]
    fn recovery_only_above_the_resonance() {
        let s = spec(Variant::Half, Secondary::CenterTap);
        let mut b = Build::new(&s);
        b.rectifier.diode.qrr = 50e-9;
        let below = operate(&s, s.vin_min, 1.0);
        let above = operate(&s, s.vin_max, 1.0);
        assert!(below.fn_ < 1.0 && above.fn_ > 1.0, "{} {}", below.fn_, above.fn_);
        let (rb, ra) = (evaluate(&s, &b, &below), evaluate(&s, &b, &above));
        assert!(rb.rect_soft && rb.rect.diode.recovery == 0.0);
        assert!(!ra.rect_soft && near(ra.rect.diode.recovery, 0.5 * 50e-9 * s.rectifier_voltage() * above.fs));
    }

    /// A synchronous FET: the channel's I²R and, below the resonance, a small body-diode charge from the half sine's slow start and end.
    #[test]
    fn synchronous_fet_by_hand() {
        let s = spec(Variant::Half, Secondary::CenterTap);
        let b = Build::new(&s);
        let p = operate(&s, s.vin_min, 1.0);
        let l = evaluate(&s, &b, &p).rect.sync;
        let sr = &b.rectifier.sync;
        assert!(near(l.conduction, p.rect.rms.powi(2) * sr.fet.rds_on * sr.rds_hot_factor));
        let slope = std::f64::consts::PI * p.rect.max / p.t_cond;
        let q = 0.5 * slope * (sr.dead_on.powi(2) + sr.dead_off.powi(2)) + p.i_rect_off * sr.dead_off;
        assert!(near(l.body_diode, sr.fet.vsd * q * p.fs));
        // Far below what the mean current would give.
        assert!(l.body_diode < 0.5 * sr.fet.vsd * p.rect.rms * (sr.dead_on + sr.dead_off) * p.fs);
        assert!(near(l.coss, 0.5 * sr.fet.coss * s.rectifier_voltage().powi(2) * p.fs));
    }

    /// The made-up parts pass; a low-voltage FET and diode, a slow gate, a dead drive and a large C_oss are flagged.
    #[test]
    fn checks() {
        let s = spec(Variant::Half, Secondary::CenterTap);
        let mut b = Build::new(&s);
        assert!(check(&s, &b).is_empty(), "{:?}", check(&s, &b));
        b.fet.vds_max = 500.0;
        assert!(check(&s, &b).iter().any(|x| matches!(x, Problem::VdsOverRating { vin, .. } if *vin == s.vin_max)));
        b.fet.vds_max = 650.0;
        b.rectifier.diode.v_rrm = 40.0;
        assert!(check(&s, &b).iter().any(|x| matches!(x, Problem::RectifierOverRating { .. })));
        b.rectifier.diode.v_rrm = 100.0;
        b.fet.coss = 2.0 * s.c_eq;
        assert!(check(&s, &b).iter().any(|x| matches!(x, Problem::CossAboveCeq { .. })));
        b.fet.coss = 50e-12;
        b.rg = 200.0;
        assert!(check(&s, &b).iter().any(|x| matches!(x, Problem::DeadTimeShort { .. })));
        b.rg = 0.0;
        assert!(check(&s, &b).contains(&Problem::DriveCannotSwitch));
    }

    /// 24 V / 12.5 A with a 5 mΩ FET: synchronous FETs save more than 1 % and 0.2 W; with the 12 mΩ example they fall just short of 1 %, at 0.3 A far short.
    #[test]
    fn suggestion() {
        let mut s = spec(Variant::Half, Secondary::CenterTap);
        let mut b = Build::new(&s);
        assert_eq!(suggest(&s, &b).kind, Kind::Diode, "{:?}", suggest(&s, &b));
        b.rectifier.sync.fet.rds_on = 5e-3;
        assert_eq!(suggest(&s, &b).kind, Kind::Sync);
        s.iout = 0.3;
        assert_eq!(suggest(&s, &b).kind, Kind::Diode);
    }
}
