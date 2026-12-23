// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching step of the bridge family (slice 5, tab 4): the main FETs (two in the push-pull and the half bridge, four in the
//! full bridge, all the same part) with the gate-charge model (`switching::gate_times`), the push-pull's leakage-spike clamp
//! (maintainer's choice 2026-11-01: an RC / RCD clamp part with its loss), and the secondary rectifier diodes, each a diode or a
//! synchronous FET (`rectifier::diode_loss_at` / `sync_loss_at`'s models). Design note `design/bridge_switching.md` (assumptions
//! Y1-Y11). SI units.
//!
//! The stage is tab 2's as built (`bridge_transformer::as_built`). Per main FET, one pulse per period T:
//! - conduction: I_sw,rms²·R_DS(on)·hot factor;
//! - turn-on: ½·Vin·I_on·t_rise·f, I_on = lo/n − I_m/2 + I_dc (negative: no overlap), hard switching at the rail voltage Vin;
//! - turn-off: ½·(Vin + spike)·I_off·t_fall·f, spike = the clamped or unclamped overshoot of tab 2 (B10);
//! - C_oss: ½·C_oss·Vin²·f;
//! - a diode rectifier's recovery: each diode turns off once per period with current (CCM): ½·Qrr·V_R·f in the diode, and as
//!   much again in the main FETs (shared).

use crate::bridge::{operate, Point, Spec, Variant};
use crate::rectifier::{Diode, Kind, Loss, Rectifier, Sync, SR_MIN_SAVING, SR_MIN_WATTS};
use crate::switching::{gate_times, turn_off_energy, Fet, GateTimes};

/// The main FETs with their drive, the clamp and the secondary rectifiers.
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
    /// Allowed fraction of V_DS(max) at the off-state voltage (spike included).
    pub derating: f64,
    /// Push-pull: a clamp across each switch (RC / RCD) holds the off-state voltage at the dc level plus `clamp_margin` of it,
    /// absorbing the leakage energy; without it the spike of tab 2 is on the switch.
    pub clamp_on: bool,
    pub clamp_margin: f64,
    /// The rectifier diodes (all the same part: two for the centre tap and the doubler, four for the full-bridge rectifier).
    pub rectifier: Rectifier,
}

impl Build {
    /// Made-up example parts; the diodes at the tab 1 drop. GUESS starting values (Y11).
    pub fn new(spec: &Spec) -> Self {
        let schottky = Diode { name: "Schottky (made-up values)".into(), vf: spec.vf, rd: 0.0, qrr: 0.0, v_rrm: 100.0 };
        let sr = Sync { fet: crate::rectifier::example_sr_fet(), vgs: 10.0, rds_hot_factor: 1.4, dead_on: 50e-9, dead_off: 50e-9, p_controller: 0.05 };
        Build {
            fet: crate::fwd_switching::example_fet(),
            vgs: 10.0,
            rg: 5.0,
            i_drive_max: 2.0,
            rds_hot_factor: 1.5,
            derating: 0.8,
            clamp_on: spec.variant == Variant::PushPull,
            clamp_margin: 0.5,
            rectifier: Rectifier { kind: Kind::Diode, diode: schottky, sync: sr, derating: 0.8 },
        }
    }
}

/// Main FETs in the stage.
pub fn switch_count(v: Variant) -> usize {
    if v.four_switches() { 4 } else { 2 }
}

/// The rectifier at one operating point: the fitted part's losses (each device) and both candidates'.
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
    /// Main FETs in the stage; the FET figures below are for each one.
    pub switches: usize,
    /// Primary current at turn-on (negative: no overlap) and at turn-off.
    pub i_on: f64,
    pub i_off: f64,
    /// Drain voltage at turn-on (the rail), at turn-off (rail + overshoot) and the peak off-state voltage (clamped).
    pub v_on: f64,
    pub v_off: f64,
    pub v_stress: f64,
    /// The unclamped off-state voltage of tab 2, and the clamp's voltage while it acts (0 = no clamp acts).
    pub v_unclamped: f64,
    pub v_clamp: f64,
    pub p_cond: f64,
    pub p_on: f64,
    pub p_off: f64,
    pub p_coss: f64,
    /// The rectifier diodes' recovery as seen by each main FET at turn-on.
    pub p_recovery: f64,
    /// Clamp loss per FET (push-pull).
    pub p_clamp: f64,
    /// Each main FET's total (the clamp excluded).
    pub p_fet: f64,
    /// Gate drive of all main FETs (in the driver).
    pub p_driver: f64,
    /// Rectifier devices in the stage and the figures for each.
    pub n_rect: usize,
    pub rect: RectLosses,
}

impl Result {
    /// Every FET, its drive and clamp, and every rectifier device.
    pub fn total(&self) -> f64 {
        self.switches as f64 * (self.p_fet + self.p_clamp) + self.p_driver + self.n_rect as f64 * self.rect.fitted.total()
    }
}

/// The unclamped off-state voltage of tab 2 and the clamp voltage above which this build's clamp acts (push-pull only).
fn clamp_level(spec: &Spec, b: &Build, p: &Point) -> Option<f64> {
    (spec.variant == Variant::PushPull && b.clamp_on).then(|| p.v_switch_dc * (1.0 + b.clamp_margin.max(0.0)))
}

pub fn evaluate(spec: &Spec, b: &Build, p: &Point) -> Result {
    let f = spec.fsw;
    let k = switch_count(spec.variant);
    let times = gate_times(&b.fet, b.vgs, b.rg);
    let o = &p.out;
    let (lo, hi) = if o.ccm { (o.inductor.min, o.inductor.max) } else { (0.0, o.inductor.max) };
    let mut i_on = lo / spec.n - 0.5 * p.i_mag + p.i_dc;
    let mut i_off = hi / spec.n + p.i_mag_peak;
    let mut v_on = p.vin;
    let v_unclamped = p.v_switch;
    let (v_stress, v_clamp) = match clamp_level(spec, b, p) {
        Some(c) if v_unclamped > c => (c, c),
        _ => (v_unclamped, 0.0),
    };
    let v_off = p.vin + (v_stress - p.v_switch_dc).max(0.0);
    let (mut p_on, mut p_off) = times.map_or((0.0, 0.0), |t| (0.5 * v_on * i_on.max(0.0) * t.t_rise * f, 0.5 * v_off * i_off.max(0.0) * t.t_fall * f));
    let mut p_coss = 0.5 * b.fet.coss * v_on * v_on * f;
    if let Some(ps) = p.ps.as_ref() {
        // Phase-shifted bridge (design/psfb_stage.md): each leg turns off at its own current; a leg with zero-voltage switching turns on lossless and
        // returns the Coss energy, one without discharges what is left of the drain voltage in the channel (overlap + Coss, GUESS: the transition current).
        let legs = [(&ps.zvs_lead, ps.i_off_lead), (&ps.zvs_lag, ps.i_off_lag)];
        let mean = |g: &dyn Fn(&crate::psfb::Zvs, f64) -> f64| legs.iter().map(|(z, i)| g(z, *i)).sum::<f64>() / 2.0;
        i_off = mean(&|_, i| i);
        i_on = mean(&|z, i| if z.ok { 0.0 } else { i });
        v_on = mean(&|z, _| z.v_ds_on);
        // The node capacitance takes the current as the channel closes: a small overlap, not the hard-switched ½·V·I·t_fall.
        p_off = times.map_or(0.0, |t| mean(&|_, i| turn_off_energy(i, t.t_fall, 2.0 * spec.c_node, v_off) * f));
        p_on = times.map_or(0.0, |t| mean(&|z, i| 0.5 * z.v_ds_on * i.max(0.0) * t.t_rise * f));
        p_coss = mean(&|z, _| 0.5 * b.fet.coss * z.v_ds_on * z.v_ds_on * f);
    }
    let p_cond = p.switch.rms * p.switch.rms * b.fet.rds_on * b.rds_hot_factor;
    // Leakage energy ½·L·I² per turn-off absorbed by the clamp: it conducts while the drain is above its voltage, a time
    // L·I/(V_c − V_dc), taking V_c·I/2 meanwhile (the RCD clamp formula with the dc off-state level as the opposing voltage).
    let p_clamp = if v_clamp > 0.0 { 0.5 * spec.l_leak * i_off.max(0.0).powi(2) * f * v_clamp / (v_clamp - p.v_switch_dc).max(1e-9) } else { 0.0 };

    // Rectifier devices: each carries `p.rectifier` once per period and blocks `v_rectifier`.
    let n_rect = spec.secondary.diodes() as usize;
    let c = &p.rectifier;
    let mut diode = crate::rectifier::diode_loss_at(&b.rectifier.diode, c, false, p.v_rectifier, f);
    if o.ccm {
        diode.recovery = 0.5 * b.rectifier.diode.qrr * p.v_rectifier * f;
    }
    // A synchronous FET carries the same current: channel I²R; the body diode takes the dead times at the diode's mean
    // conducting current, taken as its RMS (Y6).
    let sr = &b.rectifier.sync;
    let sync = Loss {
        conduction: c.rms * c.rms * sr.fet.rds_on * sr.rds_hot_factor,
        body_diode: sr.fet.vsd * c.rms * (sr.dead_on + sr.dead_off) * f,
        recovery: 0.0,
        coss: 0.5 * sr.fet.coss * p.v_rectifier * p.v_rectifier * f,
        drive: sr.fet.qg * sr.vgs * f + sr.p_controller,
    };
    let is_diode = b.rectifier.kind == Kind::Diode;
    let rect = RectLosses { fitted: if is_diode { diode } else { sync }, diode, sync, v_reverse: p.v_rectifier };
    let p_recovery = if is_diode { n_rect as f64 * diode.recovery / k as f64 } else { 0.0 };
    Result {
        times,
        switches: k,
        i_on,
        i_off,
        v_on,
        v_off,
        v_stress,
        v_unclamped,
        v_clamp,
        p_cond,
        p_on,
        p_off,
        p_coss,
        p_recovery,
        p_clamp,
        p_fet: p_cond + p_on + p_off + p_coss + p_recovery,
        p_driver: k as f64 * b.fet.qg * b.vgs * f,
        n_rect,
        rect,
    }
}

/// Diode or synchronous FET, from the larger saving of Vin min and max at full load (thresholds as for the flyback outputs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    /// Stage total with the diodes − with the FETs (W; the main FETs' share of the recovery included), its share of the output
    /// power, and the input it is largest at.
    pub saving: f64,
    pub share: f64,
    pub vin: f64,
}

pub fn suggest(spec: &Spec, l: f64, b: &Build) -> Suggestion {
    let with = |kind: Kind| {
        let mut x = b.clone();
        x.rectifier.kind = kind;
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
    /// The off-state voltage (spike or clamp included) above the derated rating.
    VdsOverRating { vin: f64, v: f64, limit: f64 },
    /// The rectifier's reverse voltage (diode) or V_DS (FET) above its derated rating.
    RectifierOverRating { vin: f64, v: f64, limit: f64 },
    /// A synchronous FET's drive not above its Miller plateau.
    SyncDrive,
    /// Phase-shifted bridge: the chosen FET's output capacitance is larger than the C_eq tab 2 sizes the zero-voltage transitions for (which includes the stray capacitance).
    CossAboveCeq { fet: f64, c_eq: f64 },
}

/// Checks at Vin min and max, full load (the worst corner for each rating).
pub fn check(spec: &Spec, l: f64, b: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&b.fet, b.vgs, b.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) if t.i_gate_peak > b.i_drive_max => v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: b.i_drive_max }),
        _ => {}
    }
    if spec.variant == Variant::PhaseShifted && b.fet.coss > spec.c_node {
        v.push(Problem::CossAboveCeq { fet: b.fet.coss, c_eq: spec.c_node });
    }
    if b.rectifier.kind == Kind::Sync && b.rectifier.sync.vgs <= b.rectifier.sync.fet.v_miller {
        v.push(Problem::SyncDrive);
    }
    let worst = |volt: &dyn Fn(&Point) -> f64, limit: f64| -> Option<(f64, f64)> {
        [spec.vin_min, spec.vin_max]
            .into_iter()
            .map(|vin| {
                let p = operate(spec, l, vin, 1.0);
                (vin, volt(&p), p)
            })
            .filter(|x| x.1 > limit)
            .fold(None, |a: Option<(f64, f64)>, x| if a.is_none_or(|a| x.1 > a.1) { Some((x.0, x.1)) } else { a })
    };
    let limit = b.derating * b.fet.vds_max;
    if let Some((vin, x)) = worst(&|p| evaluate(spec, b, p).v_stress, limit) {
        v.push(Problem::VdsOverRating { vin, v: x, limit });
    }
    let r_limit = b.rectifier.derating * b.rectifier.v_rating();
    if let Some((vin, x)) = worst(&|p| p.v_rectifier, r_limit) {
        v.push(Problem::RectifierOverRating { vin, v: x, limit: r_limit });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{suggest_l, suggest_lm, suggest_n, Secondary};

    fn spec(v: Variant, sec: Secondary) -> Spec {
        let mut s = Spec::starter(v, sec);
        s.vs_mismatch = 0.0;
        s.n = suggest_n(&s, v.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * b.abs().max(1e-12)
    }

    /// Full bridge, centre tap, 48 V full load: every term by hand from the operating point.
    #[test]
    fn full_bridge_by_hand() {
        let s = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = suggest_l(&s);
        let b = Build::new(&s);
        let p = operate(&s, l, 48.0, 1.0);
        let r = evaluate(&s, &b, &p);
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        assert_eq!(r.switches, 4);
        assert!(near(r.v_on, 48.0) && near(r.v_stress, 48.0 + s.v_body));
        let (lo, hi) = (p.out.inductor.min, p.out.inductor.max);
        assert!(near(r.i_on, lo / s.n - 0.5 * p.i_mag) && near(r.i_off, hi / s.n + 0.5 * p.i_mag));
        assert!(near(r.p_cond, p.switch.rms.powi(2) * b.fet.rds_on * b.rds_hot_factor));
        assert!(near(r.p_on, 0.5 * 48.0 * r.i_on.max(0.0) * t.t_rise * s.fsw));
        assert!(near(r.p_off, 0.5 * (48.0 + s.v_body) * r.i_off * t.t_fall * s.fsw));
        assert!(near(r.p_coss, 0.5 * b.fet.coss * 48.0 * 48.0 * s.fsw));
        assert_eq!(r.p_clamp, 0.0);
        // Diode conduction = the stage's drop loss: V_F · Σ avg.
        assert!((r.n_rect as f64 * r.rect.diode.conduction - p.p_rectifier).abs() < 1e-9);
        assert!(near(r.total(), 4.0 * r.p_fet + r.p_driver + 2.0 * r.rect.fitted.total()));
    }

    /// The push-pull clamp: with none the spike of tab 2 is on the switch; with one the voltage holds at the clamp level and
    /// the leakage energy is dissipated (it grows as the clamp is tightened).
    #[test]
    fn push_pull_clamp() {
        let s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = suggest_l(&s);
        let p = operate(&s, l, 48.0, 1.0);
        let mut b = Build::new(&s);
        b.clamp_on = false;
        let free = evaluate(&s, &b, &p);
        assert!(near(free.v_stress, p.v_switch) && free.p_clamp == 0.0 && free.v_clamp == 0.0);
        b.clamp_on = true;
        let loose = evaluate(&s, &b, &p);
        assert!(loose.v_clamp > 0.0 && near(loose.v_stress, 2.0 * 48.0 * 1.5) && loose.v_stress < free.v_stress);
        let e = 0.5 * s.l_leak * loose.i_off.powi(2) * s.fsw;
        assert!(loose.p_clamp > e);
        assert!(near(loose.p_clamp, e * loose.v_clamp / (loose.v_clamp - 96.0)));
        b.clamp_margin = 0.25;
        let tight = evaluate(&s, &b, &p);
        assert!(tight.v_stress < loose.v_stress && tight.p_clamp > loose.p_clamp);
        // A clamp above the unclamped spike does nothing.
        b.clamp_margin = 10.0;
        let none = evaluate(&s, &b, &p);
        assert!(none.v_clamp == 0.0 && none.p_clamp == 0.0 && near(none.v_stress, free.v_stress));
    }

    /// Every pairing: the diodes' conduction is the stage's drop loss, the recovery is shared by the main FETs, the total adds up.
    #[test]
    fn all_pairings() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let mut s = spec(v, sec);
                s.vin_min = 36.0;
                let l = suggest_l(&s);
                let mut b = Build::new(&s);
                b.rectifier.diode.qrr = 20e-9;
                let p = operate(&s, l, 48.0, 1.0);
                let r = evaluate(&s, &b, &p);
                assert!((r.n_rect as f64 * r.rect.diode.conduction - p.p_rectifier).abs() < 1e-9 * p.p_rectifier.max(1.0), "{v:?}/{sec:?}");
                assert!(near(r.p_recovery * r.switches as f64, r.n_rect as f64 * r.rect.diode.recovery), "{v:?}/{sec:?}");
                assert!(r.rect.diode.recovery > 0.0, "{v:?}/{sec:?}");
                let sum = r.switches as f64 * (r.p_fet + r.p_clamp) + r.p_driver + r.n_rect as f64 * r.rect.fitted.total();
                assert!(near(r.total(), sum));
            }
        }
    }

    /// Made-up parts pass at the starter; a 60 V FET is flagged at the push-pull's 2·Vin, a 40 V diode at the centre tap.
    #[test]
    fn checks() {
        let s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        assert!(check(&s, l, &b).is_empty(), "{:?}", check(&s, l, &b));
        b.fet.vds_max = 120.0;
        let p = check(&s, l, &b);
        assert!(p.iter().any(|x| matches!(x, Problem::VdsOverRating { vin, .. } if *vin == s.vin_max)), "{p:?}");
        b.fet.vds_max = 250.0;
        b.rectifier.diode.v_rrm = 40.0;
        assert!(check(&s, l, &b).iter().any(|x| matches!(x, Problem::RectifierOverRating { .. })));
        b.rectifier.diode.v_rrm = 100.0;
        b.rg = 0.0;
        assert!(check(&s, l, &b).contains(&Problem::DriveCannotSwitch));
    }

    /// 12 V / 20 A: synchronous FETs save more than 1 % and 0.2 W; at 0.3 A they do not.
    #[test]
    fn suggestion() {
        let mut s = spec(Variant::FullBridge, Secondary::FullBridgeRect);
        let l = suggest_l(&s);
        let b = Build::new(&s);
        assert_eq!(suggest(&s, l, &b).kind, Kind::Sync);
        s.iout = 0.3;
        s.n = suggest_n(&s, 0.45);
        s.lm = suggest_lm(&s, 0.1);
        let l = suggest_l(&s);
        assert_eq!(suggest(&s, l, &b).kind, Kind::Diode);
    }

    /// Phase-shifted bridge: zero-voltage legs turn on without loss; a leg that loses it pays overlap and Coss at what is left of the drain voltage.
    #[test]
    fn phase_shifted_turn_on_losses() {
        let s = crate::psfb::Spec::starter(Secondary::CenterTap).into_bridge();
        let l = suggest_l(&s);
        let b = Build::new(&s);
        let full = evaluate(&s, &b, &operate(&s, l, s.vin_min, 1.0));
        assert_eq!(full.switches, 4);
        assert!(full.p_on == 0.0 && full.p_coss == 0.0 && full.v_on == 0.0, "full load: soft turn-on, p_on {} p_coss {}", full.p_on, full.p_coss);
        assert!(full.p_off > 0.0);
        // The node capacitance takes the current as the channel closes: far below the hard-switched overlap.
        let t = gate_times(&b.fet, b.vgs, b.rg).unwrap();
        let hard = 0.5 * full.v_off * full.i_off * t.t_fall * s.fsw;
        assert!(full.p_off < 0.5 * hard, "{} against the hard-switched {hard}", full.p_off);
        let light = operate(&s, l, s.vin_max, 0.1);
        let ps = light.ps.as_ref().unwrap();
        assert!(!ps.zvs_lag.ok, "the lagging leg loses ZVS at 10 % load");
        let r = evaluate(&s, &b, &light);
        let want_coss = 0.5 * b.fet.coss * ps.zvs_lag.v_ds_on.powi(2) * s.fsw / 2.0 + 0.5 * b.fet.coss * ps.zvs_lead.v_ds_on.powi(2) * s.fsw / 2.0;
        assert!(near(r.p_coss, want_coss), "{} against {}", r.p_coss, want_coss);
        assert!(r.p_on > 0.0 && r.v_on > 0.0 && r.i_on > 0.0);
    }

    /// Phase-shifted bridge: a FET whose Coss is above the C_eq of the transitions is flagged.
    #[test]
    fn phase_shifted_coss_check() {
        let s = crate::psfb::Spec::starter(Secondary::CenterTap).into_bridge();
        let l = suggest_l(&s);
        let mut b = Build::new(&s);
        assert!(!check(&s, l, &b).iter().any(|p| matches!(p, Problem::CossAboveCeq { .. })));
        b.fet.coss = 2.0 * s.c_node;
        assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::CossAboveCeq { .. })));
    }
}
