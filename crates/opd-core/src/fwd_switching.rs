// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching step of the forward family (slice 3, tab 4): the main switch (two of them in the two-switch stage) with
//! the gate-charge model (`switching::gate_times`); the reset part, the reset diode(s) or the active clamp's clamp
//! switch; and the two output rectifiers, the rectifier (in series with the secondary) and the freewheeling one, each a
//! diode or a synchronous FET (maintainer's choice 2026-10-25), with the output rectifiers' loss model
//! (`rectifier::diode_loss_at` / `sync_loss_at`). Design note `design/forward_switching.md` (assumptions W1-W12).
//! SI units.
//!
//! - Main switch conduction: I_sw,rms²·R_DS(on)·hot factor (each switch carries the full primary current).
//! - Turn-on: ½·V_on·I_on·t_rise·f, V_on the voltage the drain has settled at after the reset (Vin; Vin/2 for each
//!   of the two switches), I_on the primary current at turn-on (0 in DCM for the single- and two-switch stages).
//! - Turn-off: ½·V_off·I_off·t_fall·f, V_off the clamped off-state voltage of tab 2 (no leakage spike).
//! - C_oss: ½·C_oss·V_on²·f; the secondary FETs' capacitances are left out.
//! - Freewheeling diode recovery (CCM): Qrr·V·f/2 in the diode, and as much again in the main switch(es) at turn-on.
//! - The reset diodes carry the reset ramp, which ends before the switch turns on: no recovery.
//! - The clamp switch turns on with its body diode conducting (no turn-on loss) and turns off at −I_m/2.

use crate::flyback::Current;
use crate::forward::{operate, Point, Spec, Variant};
use crate::rectifier::{self, Diode, Kind, Loss, Rectifier, Sync, SR_MIN_SAVING, SR_MIN_WATTS};
use crate::switching::{gate_times, Fet, GateTimes};

/// A made-up 250 V main FET so the tab works without any data (not a real device).
pub fn example_fet() -> Fet {
    Fet {
        name: "Example 250 V (made-up values)".into(),
        vds_max: 250.0,
        rds_on: 30e-3,
        qgs: 8e-9,
        qgd: 6e-9,
        qg_th: 4e-9,
        qg: 30e-9,
        coss: 250e-12,
        vgs_th: 3.0,
        v_miller: 4.8,
        vsd: 0.8,
        package: "PQFN 5×6".into(),
    }
}

/// A made-up 150 V clamp FET (not a real device).
pub fn example_clamp_fet() -> Fet {
    Fet { name: "Example 150 V clamp (made-up values)".into(), vds_max: 150.0, rds_on: 150e-3, qg: 8e-9, qgs: 2e-9, qgd: 2e-9, qg_th: 1e-9, coss: 60e-12, ..example_fet() }
}

/// The main switch(es) with their drive, the reset part and the two output rectifiers.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    /// The main FET (each of the two in the two-switch stage).
    pub fet: Fet,
    /// Gate drive voltage, total gate resistance and the driver's peak current, for the main and the clamp FET.
    pub vgs: f64,
    pub rg: f64,
    pub i_drive_max: f64,
    /// R_DS(on) at the working temperature / at 25 °C.
    pub rds_hot_factor: f64,
    /// Allowed fraction of V_DS(max) at the off-state voltage (the leakage spike is not modelled).
    pub derating: f64,
    /// Reset diode (single-switch; each of the two in the two-switch stage).
    pub reset_diode: Diode,
    /// Clamp switch (active clamp): its FET, drive and hot factor; `dead_on` is its body diode's time before it turns
    /// on (`dead_off` and `p_controller` are not used).
    pub clamp: Sync,
    /// Allowed fraction of the reset diode's V_RRM or the clamp FET's V_DS(max).
    pub reset_derating: f64,
    /// The rectifier in series with the secondary, and the freewheeling one.
    pub rectifier: Rectifier,
    pub freewheel: Rectifier,
}

impl Build {
    /// Made-up example parts; the output diodes at the tab 1 drop. GUESS starting values (W12).
    pub fn new(spec: &Spec) -> Self {
        let schottky = Diode { name: "Schottky (made-up values)".into(), vf: spec.vf, rd: 0.0, qrr: 0.0, v_rrm: 100.0 };
        let sr = Sync { fet: rectifier::example_sr_fet(), vgs: 10.0, rds_hot_factor: 1.4, dead_on: 50e-9, dead_off: 50e-9, p_controller: 0.05 };
        let out = Rectifier { kind: Kind::Diode, diode: schottky, sync: sr, derating: 0.8 };
        Build {
            fet: example_fet(),
            vgs: 10.0,
            rg: 5.0,
            i_drive_max: 2.0,
            rds_hot_factor: 1.5,
            derating: 0.8,
            reset_diode: Diode { name: "Ultrafast 200 V (made-up values)".into(), vf: spec.vf, rd: 0.0, qrr: 15e-9, v_rrm: 200.0 },
            clamp: Sync { fet: example_clamp_fet(), vgs: 10.0, rds_hot_factor: 1.5, dead_on: 50e-9, dead_off: 0.0, p_controller: 0.0 },
            reset_derating: 0.8,
            rectifier: out.clone(),
            freewheel: out,
        }
    }
}

/// Main switches in the stage.
pub fn switch_count(v: Variant) -> usize {
    if v == Variant::TwoSwitch { 2 } else { 1 }
}

/// Losses of the reset part: the reset diode(s), or the clamp switch.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ResetLoss {
    /// Diodes: V_F·I_avg + r_d·I_rms² (both of the two-switch stage's); clamp FET: I_rms²·R_DS(on)·hot factor.
    pub conduction: f64,
    /// Clamp FET's body diode before it turns on.
    pub body_diode: f64,
    /// Clamp FET's turn-off at −I_m/2.
    pub switching: f64,
    /// Clamp FET's gate drive (in the driver).
    pub drive: f64,
}

impl ResetLoss {
    pub fn device(&self) -> f64 {
        self.conduction + self.body_diode + self.switching
    }
    pub fn total(&self) -> f64 {
        self.device() + self.drive
    }
}

/// The output rectifiers at one operating point: the fitted part's losses and both candidates'.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectLosses {
    pub fitted: Loss,
    pub diode: Loss,
    pub sync: Loss,
    /// Reverse voltage (V).
    pub v_reverse: f64,
}

/// Losses and stresses at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub times: Option<GateTimes>,
    /// Main switches in the stage (2: two-switch); the switch figures below are for each one.
    pub switches: usize,
    /// Primary current at turn-on (0 in DCM; negative: the active clamp's magnetising current) and turn-off.
    pub i_on: f64,
    pub i_off: f64,
    /// Drain voltage at turn-on (settled after the reset) and the off-state voltage.
    pub v_on: f64,
    pub v_off: f64,
    pub p_cond: f64,
    pub p_on: f64,
    pub p_off: f64,
    pub p_coss: f64,
    /// The freewheeling diode's recovery seen by the switch at turn-on.
    pub p_recovery: f64,
    /// Each main FET's total.
    pub p_fet: f64,
    /// Gate drive of all main FETs (in the driver).
    pub p_driver: f64,
    pub reset: ResetLoss,
    pub rect: RectLosses,
    pub free: RectLosses,
}

impl Result {
    /// Every switch, its drive, the reset part and both output rectifiers.
    pub fn total(&self) -> f64 {
        self.switches as f64 * self.p_fet + self.p_driver + self.reset.total() + self.rect.fitted.total() + self.free.fitted.total()
    }
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let f = spec.fsw;
    let (v, n) = (spec.variant, spec.n);
    let k = switch_count(v);
    let times = gate_times(&b.fet, b.vgs, b.rg);
    let o = &p.out;
    let (lo, hi) = if o.ccm { (o.inductor.min, o.inductor.max) } else { (0.0, o.inductor.max) };
    let (m0, m1) = if v == Variant::ActiveClamp { (-p.i_mag / 2.0, p.i_mag / 2.0) } else { (0.0, p.i_mag) };
    let i_on = lo / n + m0;
    let i_off = hi / n + m1;
    // After the reset the drain settles at Vin; the two switches in series share it (W3).
    let v_on = if v == Variant::TwoSwitch { p.vin / 2.0 } else { p.vin };
    let v_off = p.v_switch;
    let (p_on, p_off) = times.map_or((0.0, 0.0), |t| (0.5 * v_on * i_on.max(0.0) * t.t_rise * f, 0.5 * v_off * i_off * t.t_fall * f));
    let p_coss = 0.5 * b.fet.coss * v_on * v_on * f;
    let p_cond = p.switch.rms * p.switch.rms * b.fet.rds_on * b.rds_hot_factor;

    // Rectifier: the secondary current rises from lo to hi over t_on; `sync_loss_at` takes the ramp from `max` to
    // `min`, so the ends are swapped. A diode recovers as the switch turns off, with current still flowing (W7).
    let c = &o.switch;
    let rising = Current { max: lo, min: hi, ..*c };
    let mut rect_diode = rectifier::diode_loss_at(&b.rectifier.diode, c, false, p.v_rectifier, f);
    if hi > 0.0 {
        rect_diode.recovery = 0.5 * b.rectifier.diode.qrr * p.v_rectifier * f;
    }
    let rect_sync = rectifier::sync_loss_at(&b.rectifier.sync, &rising, p.t_on, f, p.v_rectifier);
    let rect = RectLosses { fitted: if b.rectifier.kind == Kind::Sync { rect_sync } else { rect_diode }, diode: rect_diode, sync: rect_sync, v_reverse: p.v_rectifier };
    // Freewheel: the inductor current falls from hi to lo (0 in DCM) over the buck's off-time, as the buck's diode.
    let r = &o.rectifier;
    let fc = Current { min: lo, max: hi, avg: r.avg, rms: r.rms };
    let free_diode = rectifier::diode_loss_at(&b.freewheel.diode, &fc, o.ccm, p.v_freewheel, f);
    let free_sync = rectifier::sync_loss_at(&b.freewheel.sync, &fc, o.t_off, f, p.v_freewheel);
    let free_is_diode = b.freewheel.kind == Kind::Diode;
    let free = RectLosses { fitted: if free_is_diode { free_diode } else { free_sync }, diode: free_diode, sync: free_sync, v_reverse: p.v_freewheel };
    let p_recovery = if free_is_diode { free_diode.recovery / k as f64 } else { 0.0 };

    let reset = match v {
        Variant::ActiveClamp => {
            let c = &b.clamp;
            let t_fall = gate_times(&c.fet, c.vgs, b.rg).map_or(0.0, |t| t.t_fall);
            let half = p.i_mag / 2.0;
            ResetLoss {
                conduction: p.reset.rms * p.reset.rms * c.fet.rds_on * c.rds_hot_factor,
                body_diode: c.fet.vsd * half * c.dead_on.min(p.t_reset) * f,
                switching: 0.5 * p.v_reset * half * t_fall * f,
                drive: c.fet.qg * c.vgs * f,
            }
        }
        _ => {
            let d = rectifier::diode_loss_at(&b.reset_diode, &p.reset, false, p.v_reset, f);
            ResetLoss { conduction: k as f64 * d.conduction, ..Default::default() }
        }
    };
    Result {
        times,
        switches: k,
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
        p_driver: k as f64 * b.fet.qg * b.vgs * f,
        reset,
        rect,
        free,
    }
}

/// Which output rectifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Rectifier,
    Freewheel,
}

impl Position {
    pub fn name(self) -> &'static str {
        match self {
            Position::Rectifier => "Rectifier",
            Position::Freewheel => "Freewheeling rectifier",
        }
    }
}

/// Diode or synchronous FET at one position, from the larger saving of Vin min and max at full load (thresholds as
/// for the flyback outputs: `rectifier::SR_MIN_SAVING`, `SR_MIN_WATTS`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    /// Stage total with the diode − with the FET there (W; the main switch's share of the recovery included), its
    /// share of the output power, and the input it is largest at.
    pub saving: f64,
    pub share: f64,
    pub vin: f64,
}

pub fn suggest(spec: &Spec, l: f64, b: &Build, at: Position) -> Suggestion {
    let with = |kind: Kind| {
        let mut x = b.clone();
        match at {
            Position::Rectifier => x.rectifier.kind = kind,
            Position::Freewheel => x.freewheel.kind = kind,
        }
        x
    };
    let (d, s) = (with(Kind::Diode), with(Kind::Sync));
    let (saving, vin) = [spec.vin_min, spec.vin_max]
        .into_iter()
        .map(|vin| {
            let p = operate(spec, l, vin, 1.0);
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
    VdsOverRating { vin: f64, v: f64, limit: f64 },
    /// Reset diode reverse voltage or clamp FET V_DS above its derated rating.
    ResetOverRating { vin: f64, v: f64, limit: f64 },
    /// The clamp FET's drive cannot switch it.
    ClampDrive,
    /// An output rectifier's reverse voltage (diode) or V_DS (FET) above its derated rating.
    RectifierOverRating { at: Position, vin: f64, v: f64, limit: f64 },
    /// A synchronous FET's drive not above its Miller plateau.
    SyncDrive { at: Position },
}

/// Checks at Vin min and max, full load (the worst corner for each rating).
pub fn check(spec: &Spec, l: f64, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&b.fet, b.vgs, b.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) if t.i_gate_peak > b.i_drive_max => v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: b.i_drive_max }),
        _ => {}
    }
    let clamp = spec.variant == Variant::ActiveClamp;
    if clamp && gate_times(&b.clamp.fet, b.clamp.vgs, b.rg).is_none() {
        v.push(Problem::ClampDrive);
    }
    let outs = [(Position::Rectifier, &b.rectifier), (Position::Freewheel, &b.freewheel)];
    for (at, r) in outs {
        if r.kind == Kind::Sync && r.sync.vgs <= r.sync.fet.v_miller {
            v.push(Problem::SyncDrive { at });
        }
    }
    let corners: Vec<Point> = [spec.vin_min, spec.vin_max].into_iter().map(|vin| operate(spec, l, vin, 1.0)).collect();
    // The corner with the highest voltage, when it is above the limit.
    let worst = |volt: &dyn Fn(&Point) -> f64, limit: f64| -> Option<(f64, f64)> {
        corners.iter().map(|p| (p.vin, volt(p))).filter(|x| x.1 > limit).fold(None, |a: Option<(f64, f64)>, x| if a.is_none_or(|a| x.1 > a.1) { Some(x) } else { a })
    };
    let limit = b.derating * b.fet.vds_max;
    if let Some((vin, x)) = worst(&|p| p.v_switch, limit) {
        v.push(Problem::VdsOverRating { vin, v: x, limit });
    }
    let r_limit = b.reset_derating * if clamp { b.clamp.fet.vds_max } else { b.reset_diode.v_rrm };
    if let Some((vin, x)) = worst(&|p| p.v_reset, r_limit) {
        v.push(Problem::ResetOverRating { vin, v: x, limit: r_limit });
    }
    for (at, r) in outs {
        let limit = r.derating * r.v_rating();
        let volt = |p: &Point| if at == Position::Rectifier { p.v_rectifier } else { p.v_freewheel };
        if let Some((vin, x)) = worst(&volt, limit) {
            v.push(Problem::RectifierOverRating { at, vin, v: x, limit });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forward::{suggest_l, suggest_lm, suggest_n};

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

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * b.abs().max(1e-12)
    }

    /// Single-switch at 48 V, full load (CCM): every term by hand from the operating point.
    #[test]
    fn single_switch_by_hand() {
        let s = spec(Variant::SingleSwitch);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        b.freewheel.diode.qrr = 20e-9;
        b.rectifier.diode.qrr = 10e-9;
        let p = operate(&s, l, 48.0, 1.0);
        assert!(p.out.ccm);
        let r = evaluate(&s, &b, &p);
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        let f = s.fsw;
        let (lo, hi) = (p.out.inductor.min, p.out.inductor.max);
        assert_eq!(r.switches, 1);
        assert!(near(r.i_on, lo / s.n) && near(r.i_off, hi / s.n + p.i_mag) && near(r.i_off, p.switch.max));
        assert!(near(r.v_on, 48.0) && near(r.v_off, 96.5));
        assert!(near(r.p_cond, p.switch.rms.powi(2) * 30e-3 * 1.5));
        assert!(near(r.p_on, 0.5 * 48.0 * lo / s.n * t.t_rise * f));
        assert!(near(r.p_off, 0.5 * 96.5 * r.i_off * t.t_fall * f));
        assert!(near(r.p_coss, 0.5 * 250e-12 * 48.0 * 48.0 * f));
        // Freewheel recovery at V' = Vin/n − Vf, in the diode and again in the switch; the rectifier's at its own
        // reverse voltage, in the diode only.
        let v_free = 48.0 / s.n - 0.5;
        assert!(near(r.free.fitted.recovery, 0.5 * 20e-9 * v_free * f) && near(r.p_recovery, r.free.fitted.recovery));
        assert!(near(r.rect.fitted.recovery, 0.5 * 10e-9 * p.v_rectifier * f));
        // Without slope resistance the diodes' conduction losses are the stage's drop losses.
        assert!(near(r.rect.fitted.conduction, p.p_rectifier) && near(r.free.fitted.conduction, p.p_freewheel));
        assert!(near(r.reset.conduction, p.p_reset) && r.reset.drive == 0.0);
        assert!(near(r.p_driver, 30e-9 * 10.0 * f));
        let sum = r.p_cond + r.p_on + r.p_off + r.p_coss + r.p_driver + 2.0 * r.p_recovery + r.reset.conduction + r.rect.fitted.total() + r.free.fitted.conduction;
        assert!(near(r.total(), sum), "{} vs {sum}", r.total());
    }

    /// Two switches: each at Vin/2 at turn-on and Vin + Vf off, both counted; both reset diodes; the recovery shared.
    #[test]
    fn two_switch() {
        let s = spec(Variant::TwoSwitch);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        b.freewheel.diode.qrr = 20e-9;
        let p = operate(&s, l, 48.0, 1.0);
        let r = evaluate(&s, &b, &p);
        assert_eq!(r.switches, 2);
        assert!(near(r.v_on, 24.0) && near(r.v_off, 48.5));
        assert!(near(r.p_coss, 0.5 * 250e-12 * 24.0 * 24.0 * s.fsw));
        assert!(near(r.p_recovery, r.free.fitted.recovery / 2.0));
        assert!(near(r.reset.conduction, p.p_reset));
        assert!(near(r.p_driver, 2.0 * 30e-9 * 10.0 * s.fsw));
        assert!(near(r.total() - 2.0 * r.p_fet - r.p_driver, r.reset.total() + r.rect.fitted.total() + r.free.fitted.total()));
    }

    /// Active clamp: the main switch turns on at the reflected valley less I_m/2, the clamp FET carries the
    /// magnetising swing (conduction by hand), turns on through its body diode and off at I_m/2.
    #[test]
    fn active_clamp() {
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let b = Build::new(&s);
        let p = operate(&s, l, 48.0, 1.0);
        let r = evaluate(&s, &b, &p);
        let f = s.fsw;
        assert!(near(r.i_on, p.out.inductor.min / s.n - p.i_mag / 2.0));
        assert!(near(r.v_off, 48.0 / (1.0 - p.duty)));
        let c = &b.clamp;
        let t = gate_times(&c.fet, c.vgs, b.rg).unwrap();
        let t_off = 1.0 / f - p.t_on;
        // A ramp from +I_m/2 to −I_m/2 over t_off: RMS² = (I_m/2)²/3 · t_off·f.
        let rms2 = (p.i_mag / 2.0).powi(2) / 3.0 * t_off * f;
        assert!((r.reset.conduction / (rms2 * c.fet.rds_on * c.rds_hot_factor) - 1.0).abs() < 1e-9);
        assert!(near(r.reset.body_diode, 0.8 * p.i_mag / 2.0 * 50e-9 * f));
        assert!(near(r.reset.switching, 0.5 * p.v_reset * p.i_mag / 2.0 * t.t_fall * f));
        assert!(near(r.reset.drive, 8e-9 * 10.0 * f));
    }

    /// A synchronous rectifier with no dead times: channel loss I_rms²·R, no body diode; the rising ramp's dead times
    /// take the right ends (low current first).
    #[test]
    fn sync_rectifier() {
        let s = spec(Variant::SingleSwitch);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        b.rectifier.kind = Kind::Sync;
        b.rectifier.sync.dead_on = 0.0;
        b.rectifier.sync.dead_off = 0.0;
        let p = operate(&s, l, 48.0, 1.0);
        let r = evaluate(&s, &b, &p);
        let rds = b.rectifier.sync.fet.rds_on * b.rectifier.sync.rds_hot_factor;
        assert!((r.rect.fitted.conduction / (p.out.switch.rms.powi(2) * rds) - 1.0).abs() < 1e-9);
        assert_eq!(r.rect.fitted.body_diode, 0.0);
        let sr = &b.rectifier.sync.fet;
        assert!(near(r.rect.fitted.coss, 0.5 * sr.coss * p.v_rectifier * p.v_rectifier * s.fsw) && r.rect.fitted.coss > 0.0);
        assert!(near(r.free.sync.coss, 0.5 * b.freewheel.sync.fet.coss * p.v_freewheel * p.v_freewheel * s.fsw));
        assert_eq!(r.rect.diode.coss, 0.0);
        b.rectifier.sync.dead_on = 100e-9;
        let r = evaluate(&s, &b, &p);
        let (lo, hi) = (p.out.inductor.min, p.out.inductor.max);
        let at = lo + (hi - lo) * 100e-9 / p.t_on;
        assert!(near(r.rect.fitted.body_diode, 0.8 * (lo + at) / 2.0 * 100e-9 * s.fsw));
    }

    /// 12 V / 4 A with a 0.5 V diode: both FETs save well over 1 % (suggested); at 0.3 A the diodes stay.
    #[test]
    fn suggestion() {
        let s = spec(Variant::SingleSwitch);
        let (l, b) = (suggest_l(&s), Build::new(&s));
        for at in [Position::Rectifier, Position::Freewheel] {
            assert_eq!(suggest(&s, l, &b, at).kind, Kind::Sync, "{at:?}");
        }
        let mut s = s;
        s.iout = 0.3;
        for at in [Position::Rectifier, Position::Freewheel] {
            assert_eq!(suggest(&s, suggest_l(&s), &b, at).kind, Kind::Diode, "{at:?}");
        }
    }

    /// The made-up parts pass every variant's checks; each rating is flagged at its worst corner.
    #[test]
    fn checks() {
        for v in Variant::ALL {
            let s = spec(v);
            assert!(check(&s, suggest_l(&s), &Build::new(&s)).is_empty(), "{v:?}: {:?}", check(&s, suggest_l(&s), &Build::new(&s)));
        }
        let s = spec(Variant::SingleSwitch);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        b.fet.vds_max = 150.0;
        b.reset_diode.v_rrm = 150.0;
        b.freewheel.diode.v_rrm = 60.0;
        b.rectifier.kind = Kind::Sync;
        b.rectifier.sync.vgs = 4.0;
        let p = check(&s, l, &b);
        assert!(p.contains(&Problem::VdsOverRating { vin: 75.0, v: 150.5, limit: 120.0 }), "{p:?}");
        assert!(p.contains(&Problem::ResetOverRating { vin: 75.0, v: 150.0, limit: 120.0 }), "{p:?}");
        assert!(p.iter().any(|x| matches!(x, Problem::RectifierOverRating { at: Position::Freewheel, vin, .. } if *vin == 75.0)), "{p:?}");
        assert!(p.contains(&Problem::SyncDrive { at: Position::Rectifier }), "{p:?}");
        // The active clamp's switch voltage Vin/(1 − D) = Vin²/(Vin − n·(Vout + Vf)) is lowest at Vin = 2·n·(Vout + Vf)
        // (46.8 V here) and rises towards both corners: 102.9 V at 36 V, 109.0 V at 75 V.
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        b.fet.vds_max = 100.0;
        b.clamp.vgs = 4.0;
        let p = check(&s, l, &b);
        let (v_lo, v_hi) = (operate(&s, l, 36.0, 1.0).v_switch, operate(&s, l, 75.0, 1.0).v_switch);
        assert!(v_lo > operate(&s, l, 46.8, 1.0).v_switch && v_hi > v_lo, "{v_lo} {v_hi}");
        assert!(p.contains(&Problem::VdsOverRating { vin: 75.0, v: v_hi, limit: 80.0 }) && p.contains(&Problem::ClampDrive), "{p:?}");
    }
}
