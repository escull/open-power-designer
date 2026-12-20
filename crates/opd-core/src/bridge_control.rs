// SPDX-License-Identifier: GPL-3.0-or-later
//! Control loop of the bridge family (slice 5, tab 7): the buck family's loop (`ni_control`: both modes, both amplifiers, type II / III,
//! Bode plots, margins) on the bridge's output side, a buck unit at V' = V_p/n − drops. Design note `design/bridge_control.md`
//! (assumptions H1-H8). Same method as the forward family's (`fwd_control`, G1-G8).
//!
//! What the bridge changes:
//! - The output unit runs at the frequency of its pulses: twice the switching frequency for the centre tap and the full-bridge
//!   rectifier (the sampling pole sits at fsw, i.e. half of that), once for the current doubler (H1).
//! - A current doubler has two interleaved inductors: the loop is that of one buck with L/2 at twice the frequency carrying the whole
//!   output current (H2).
//! - The current is sensed on the primary side: the reflected inductor current plus the magnetising current. Referred to the output
//!   inductor current the sense resistor is R_s/n; the magnetising current's ramp R_s·V_p/Lm is natural slope compensation. It starts
//!   at −I_m/2 every pulse, so the operating point sees half of it and the sampling all of it, as the forward's active clamp (H3).
//! - The controller's largest duty is per switch (below 50 % less the dead time) and is checked against the stage's duty at Vin min and
//!   max, full load (H5).
//! - No RHP zero (a buck on the output side).

use crate::bridge::{self as br, Point, Secondary, Spec, Variant};
use crate::capacitors::CapPart;
use crate::control::{divider, e_series, margins, sweep_range, BodePoint, Margins, Round, SETPOINT_ERROR_PCT};
use crate::ni_control::{self as nctl, Build, Mode, Plant, Suggestion};
use crate::nonisolated as ni;
use std::f64::consts::PI;

/// Starting largest duty of the controller per switch (H5, GUESS): 5 % above the design's max duty `d_design` (tab 1), at most 49 %
/// (a controller leaves the dead time out of the half period).
pub fn controller_d_max(d_design: f64) -> f64 {
    ((d_design + 0.05) * 1000.0).round().min(490.0) / 1000.0
}

/// Starting control mode (H4): peak current mode for every primary: it balances the push-pull's and the full bridge's volt-seconds
/// cycle by cycle and the magnetising ramp helps its slope compensation.
pub fn starting_mode(_v: Variant) -> Mode {
    Mode::PeakCurrent
}

/// The starting mode of this stage: [`starting_mode`], except the full bridge with a blocking capacitor, which starts in voltage mode
/// (H11: in peak current mode the capacitor's voltage runs away).
pub fn starting_mode_for(spec: &Spec) -> Mode {
    if spec.variant == Variant::FullBridge && spec.c_block.is_some() {
        Mode::Voltage
    } else {
        starting_mode(spec.variant)
    }
}

/// Starting values: the buck family's (C11) with the controller's largest duty and the mode for this stage.
pub fn starting(spec: &Spec, d_design: f64) -> Build {
    Build { d_max: controller_d_max(d_design), mode: starting_mode_for(spec), ..Build::new(spec.vout) }
}

/// Peak voltage at the current-sense input: R_s·I_sw,pk + the slope ramp at the end of the pulse.
pub fn v_cs_peak(ctl: &Build, p: &Point) -> f64 {
    ctl.rs * p.switch.max + ctl.se * p.t_on
}

/// Loss in the sense resistor in the bridge's common return (W): it carries the pulse current in every pulse, two per period in all
/// three variants (H8: the half bridge's shunt sees both pulses too, the controller senses both).
pub fn sense_loss(rs: f64, p: &Point) -> f64 {
    rs * 2.0 * p.switch.rms * p.switch.rms
}

/// The output side as one equivalent buck at the stage's operating point `p`: its spec, its operating point and its inductance. A
/// centre tap or full-bridge rectifier: the unit as it is. A current doubler: two interleaved inductors into one capacitor behave as
/// one buck with L/2 at twice the frequency carrying the whole current (H2).
pub fn equivalent(spec: &Spec, l: f64, p: &Point) -> (ni::Spec, ni::Point, f64) {
    let unit = Spec { extra: None, ..spec.clone() }.unit_spec();
    if spec.secondary != Secondary::CurrentDoubler {
        return (unit, p.out.clone(), l);
    }
    // Two phases half a period apart sample the output twice per period: the equivalent buck runs at 2·f_sw with L/2, which keeps
    // one inductor's ripple and the duty D = t_on/T of each switch.
    let eq = ni::Spec { iout: spec.iout, fsw: 2.0 * unit.fsw, ..unit };
    let p_extra = spec.extra.as_ref().map_or(0.0, |e| e.at(p.vin, p.load));
    let pe = ni::operate_with(&eq, 0.5 * l, spec.unit_vin(p.vin), p.load, p_extra);
    (eq, pe, 0.5 * l)
}

/// The controller as the output side sees it at `vin`: the sense resistor referred to the output inductor current (R_s/n) and `share`
/// of the magnetising ramp R_s·V_p/Lm added to the slope ramp (H3); R_s/(2n) for the doubler (H2).
fn referred(spec: &Spec, ctl: &Build, vin: f64, share: f64) -> Build {
    // The sensed primary current follows ONE inductor's current; the equivalent buck's current is the sum of the doubler's two, so the
    // sense resistor referred to it is R_s/(2n) there (the ramps in V/s are the sense input's own: unchanged).
    let phases = if spec.secondary == Secondary::CurrentDoubler { 2.0 } else { 1.0 };
    Build { rs: ctl.rs / (phases * spec.n), se: ctl.se + share * ctl.rs * spec.variant.vp_share() * vin / spec.lm, ..ctl.clone() }
}

/// The power stage at the bridge point `p`, from COMP to the output. `r_s`: series loss resistance for the voltage-mode damping
/// (referred to the output inductor current, H6).
pub fn plant(spec: &Spec, p: &Point, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64) -> Plant {
    // Phase-shifted bridge: the commutation through Lk takes 4·Lk·f_sw·I_o/n² off the output, growing with the load current like a series
    // resistance (non-dissipative; design/psfb_stage.md section 7).
    let r_s = r_s + lk_resistance(spec);
    let (eq, pe, le) = equivalent(spec, l, p);
    let mut pl = Plant::new(&eq, &pe, le, &referred(spec, ctl, p.vin, 1.0), caps, r_s);
    if ctl.mode == Mode::PeakCurrent {
        // The ramp starts at −I_m/2: the sensed peak holds half of it, the cycle-to-cycle slope all of it (H3).
        let dc = Plant::new(&eq, &pe, le, &referred(spec, ctl, p.vin, 0.5), caps, r_s);
        (pl.gm, pl.g_out) = (dc.gm, dc.g_out);
    }
    pl
}

/// The series resistance (Ω, referred to the output) that the duty loss through Lk acts as: 4·Lk·f_sw/n² (Lk·f_sw/n² for the current doubler; 0 except for the phase-shifted bridge).
pub fn lk_resistance(spec: &Spec) -> f64 {
    if spec.variant != Variant::PhaseShifted {
        return 0.0;
    }
    // The current doubler's pulses are a whole period apart per inductor and n is half as large: Lk·f·I/n² there, four times that for the others.
    let k = if spec.secondary == Secondary::CurrentDoubler { 1.0 } else { 4.0 };
    k * spec.l_leak * spec.fsw / (spec.n * spec.n)
}

/// The loop at one operating point: plant, sweep and margins.
pub fn analyse(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64, vin: f64, load: f64, n: usize) -> (Plant, Vec<BodePoint>, Margins) {
    let p = br::operate_plain(spec, l, vin, load);
    let pl = plant(spec, &p, l, ctl, caps, r_s);
    let (lo, hi) = sweep_range(spec.fsw);
    let pts = nctl::bode(&pl, ctl, lo, hi, n);
    let m = margins(&pts);
    (pl, pts, m)
}

/// Explicit slope ramp of the half and full bridge in peak current mode, as a share of the falling slope of the sensed current (H10).
pub const BLOCKED_BRIDGE_RAMP_SHARE: f64 = 0.5;

fn o_ccm(p: &br::Point) -> bool {
    p.out.ccm
}

/// The push-pull's smallest sampling factor m_c = 1 + (total ramp) / (up-slope) in peak current mode, at Vin min and Vin max (H9).
pub const PUSH_PULL_MC_MIN: f64 = 2.5;

/// Suggested parts at Vin min, full load (ideal stage):
/// - current mode: slope for Q = 1 at the sampling pole, m_c = (0.5 + 1/π)/D' (none in DCM); the magnetising current supplies its ramp
///   first, the slope ramp the rest; R_s for a sense peak of 80 % of the limit (E24, down);
/// - divider, crossover (fsw/10, no RHP zero), zeros, poles and R_c as the buck family's (`ni_control::network`); voltage mode in CCM
///   designed at Vin max, full load, where its gain (∝ Vin) is highest.
pub fn suggest(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64) -> Suggestion {
    let p = br::operate(spec, l, spec.vin_min, 1.0);
    let mut c = ctl.clone();
    if ctl.mode == Mode::PeakCurrent {
        // Corners the ramp is designed at. The push-pull's flux balance also needs a ramp at Vin max (H9: LTspice 2026-11-19..21,
        // ten runs: the output wanders at low frequency when the total ramp, magnetising + slope, is under about 1.4 x the
        // up-slope of the sensed current at Vin max, i.e. m_c under about 2.4): m_c is at least PUSH_PULL_MC_MIN at both ends.
        let pushpull = spec.variant == Variant::PushPull && spec.secondary != Secondary::CurrentDoubler;
        let corners: Vec<f64> = if pushpull { vec![spec.vin_min, spec.vin_max] } else { vec![spec.vin_min] };
        // (switch peak + ramp, ramp, on-time) per corner.
        let rows: Vec<(f64, f64, f64)> = corners
            .iter()
            .map(|&vin| {
                let pv = br::operate(spec, l, vin, 1.0);
                let o = &pv.out;
                let ripple = if o.ccm { o.inductor.max - o.inductor.min } else { o.inductor.max };
                // The unit's duty D' = t_on/T_unit: a doubler's is per period T, the others' per T/2.
                let mc_std = if o.ccm { ((0.5 + 1.0 / PI) / (1.0 - o.duty)).max(1.0) } else { 1.0 };
                let mc = if pushpull && o.ccm { mc_std.max(PUSH_PULL_MC_MIN) } else { mc_std };
                let mut ramp = ((mc - 1.0) * ripple / spec.n - pv.i_mag).max(0.0);
                // The half and full bridge: the magnetising current does not stand in for the slope ramp (LTspice 2026-11-21: the half
                // bridge at Vin min, duty 45 % per switch, with m_c 8.6 from the magnetising ramp alone, oscillated at 28 kHz, 88 mV p-p;
                // 30 mV of ramp per half period, 0.34 x the falling slope, cleared it, 5 mV p-p): at least 0.5 x the falling slope as an explicit ramp, H10.
                if matches!(spec.variant, Variant::HalfBridge | Variant::FullBridge) && o_ccm(&pv) {
                    // 0.5 x the falling slope of the sensed current (the textbook Se >= Sf/2 for duty above 50 %): Sf = (Vout + Vf)/(L n).
                    let sf = (spec.vout + spec.vf_unit()) / (l * spec.n);
                    ramp = ramp.max(BLOCKED_BRIDGE_RAMP_SHARE * sf * pv.t_on);
                }
                (pv.switch.max + ramp, ramp, pv.t_on)
            })
            .collect();
        c.rs = e_series(rows.iter().map(|r| 0.8 * ctl.v_cs_max / r.0).fold(f64::INFINITY, f64::min), 24, Round::Down);
        let s = rows.iter().map(|r| r.1 * c.rs / r.2).fold(0.0, f64::max);
        c.se = if s > 0.0 { e_series(s, 24, Round::Up) } else { 0.0 };
    }
    (c.r_fbb, c.r_fbt) = divider(spec.vout, ctl.v_ref);
    let mut pl = plant(spec, &p, l, &c, caps, r_s);
    let mut vin = spec.vin_min;
    if pl.canonical() {
        // The modulator gain grows with Vin (no input feed-forward): designed at Vin min the crossover would rise at Vin max.
        let hi = plant(spec, &br::operate(spec, l, spec.vin_max, 1.0), l, &c, caps, r_s);
        if hi.canonical() && hi.at(1e-3).abs() > pl.at(1e-3).abs() {
            (pl, vin) = (hi, spec.vin_max);
        }
    }
    let mut g = nctl::network(&pl, &c, None);
    g.vin = vin;
    g
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The buck family's loop and controller checks.
    Loop(nctl::Problem),
    /// The stage's duty per switch above the controller's largest (H5).
    MaxDuty { vin: f64, duty: f64, limit: f64 },
    /// The full bridge's blocking capacitor in peak current mode: its voltage is not held (H11).
    BlockedCurrentMode,
}

/// Checks at Vin min and max, full and 10 % load (with the spec's fed-back losses), as the buck family's, plus the controller's largest
/// duty at full load.
pub fn check(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if (ctl.setpoint() / spec.vout - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Loop(nctl::Problem::Setpoint { v: ctl.setpoint(), target: spec.vout }));
    }
    if spec.variant == Variant::FullBridge && spec.c_block.is_some() && ctl.mode == Mode::PeakCurrent {
        v.push(Problem::BlockedCurrentMode);
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let p = br::operate(spec, l, vin, 1.0);
        if ctl.mode == Mode::PeakCurrent {
            let v_cs = v_cs_peak(ctl, &p);
            if v_cs > ctl.v_cs_max {
                v.push(Problem::Loop(nctl::Problem::CurrentLimit { vin, v_cs, limit: ctl.v_cs_max }));
            }
        }
        for load in nctl::CHECK_LOADS {
            let p = br::operate(spec, l, vin, load);
            if p.t_on.is_finite() && p.t_on < ctl.t_on_min {
                v.push(Problem::Loop(nctl::Problem::MinOnTime { vin, load, t_on: p.t_on, limit: ctl.t_on_min }));
            }
            // The zero-voltage interval after the pulse is the controller's off-time.
            let t_off = 0.5 / spec.fsw - p.t_on;
            if t_off.is_finite() && t_off < ctl.t_off_min {
                v.push(Problem::Loop(nctl::Problem::MinOffTime { vin, load, t_off, limit: ctl.t_off_min }));
            }
            let (pl, _, m) = analyse(spec, l, ctl, caps, r_s, vin, load, nctl::CHECK_POINTS);
            v.extend(nctl::loop_problems(&pl, &m, vin, load).into_iter().map(Problem::Loop));
        }
        if p.duty.is_finite() && p.duty > ctl.d_max {
            v.push(Problem::MaxDuty { vin, duty: p.duty, limit: ctl.d_max });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{suggest_l, suggest_lm, suggest_n};
    use crate::bridge_capacitors as bc;
    use crate::control::PM_MIN;

    fn spec(v: Variant, sec: Secondary) -> Spec {
        let mut s = Spec::starter(v, sec);
        s.vs_mismatch = 0.0;
        s.n = suggest_n(&s, v.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    fn caps(s: &Spec) -> Vec<CapPart> {
        bc::Build::new(s, suggest_l(s)).output.parts
    }

    /// Finding 55: where the magnetising current shortens the pulse at light load, the loop is modelled on the plain
    /// unit, whose duty and voltages agree (d·v_in = v_out).
    #[test]
    fn light_load_loop_model_keeps_duty_and_voltages_consistent() {
        let mut s = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = suggest_l(&s);
        // A magnetising inductance small enough for the merged loops at 10 % load.
        s.lm = suggest_lm(&s, 0.3);
        let vin = s.vin_min;
        assert!(!br::operate(&s, l, vin, 0.1).mag_ok, "the case must be in the merged-loop region");
        let ctl = starting(&s, s.variant.default_dmax());
        let (pl, _, _) = analyse(&s, l, &ctl, &caps(&s), 0.05, vin, 0.1, 100);
        assert!(!pl.ccm || (pl.d * pl.vin / pl.vout - 1.0).abs() < 0.02, "d {} vin {} vout {}", pl.d, pl.vin, pl.vout);
    }

    /// The current doubler's equivalent buck: L/2 carrying the whole current at the same output voltage; the others' unit as it is.
    #[test]
    fn equivalent_stage() {
        let s = spec(Variant::FullBridge, Secondary::CurrentDoubler);
        let l = suggest_l(&s);
        let p = br::operate(&s, l, 48.0, 1.0);
        let (eq, pe, le) = equivalent(&s, l, &p);
        assert_eq!((le, eq.iout, eq.vout), (0.5 * l, s.iout, s.vout));
        assert!((eq.fsw / (2.0 * s.fsw) - 1.0).abs() < 1e-12);
        // The same duty as the unit's (the pulse over its period) and the average inductor current is the whole load.
        assert!((pe.duty - p.out.duty).abs() < 1e-9, "{} vs {}", pe.duty, p.out.duty);
        assert!((pe.inductor.avg / s.iout - 1.0).abs() < 1e-9);
        let c = spec(Variant::FullBridge, Secondary::CenterTap);
        let lc = suggest_l(&c);
        let pc = br::operate(&c, lc, 48.0, 1.0);
        let (ec, pec, lec) = equivalent(&c, lc, &pc);
        assert_eq!(lec, lc);
        assert!((ec.fsw / (2.0 * c.fsw) - 1.0).abs() < 1e-12);
        assert_eq!(pec, pc.out);
    }

    /// Current mode CCM by hand on the output side: g_m = n/(a_cs·R_s) for the sense referred as R_s/n, and the magnetising ramp
    /// adds to the slope as R_s·V_p/Lm (half of it at the operating point, all of it for the sampling).
    #[test]
    fn referred_by_hand() {
        for v in Variant::ALL {
            let s = spec(v, Secondary::CenterTap);
            let l = suggest_l(&s);
            let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, v.default_dmax()) };
            (c.rs, c.a_cs, c.se) = (0.1, 2.0, 40e3);
            let p = br::operate(&s, l, 48.0, 1.0);
            assert!(p.out.ccm);
            let pl = plant(&s, &p, l, &c, &[], 0.0);
            let ri = c.a_cs * c.rs / s.n;
            assert!((pl.gm * ri - 1.0).abs() < 1e-6, "{v:?}: {}", pl.gm);
            // The sampling slope has the full magnetising ramp.
            let full = referred(&s, &c, 48.0, 1.0);
            assert!((full.se - (c.se + c.rs * v.vp_share() * 48.0 / s.lm)).abs() < 1e-6);
        }
    }

    /// The suggestions give a stable loop at every corner in both modes and both amplifiers, in every pairing with a starting bank.
    #[test]
    fn suggestions_are_stable() {
        let mut bad = Vec::new();
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let l = suggest_l(&s);
                let cp = caps(&s);
                for mode in Mode::ALL {
                    let mut c = Build { mode, ..starting(&s, v.default_dmax()) };
                    let g = suggest(&s, l, &c, &cp, 0.01);
                    g.apply(&mut c);
                    let p = check(&s, l, &c, &cp, 0.01);
                    let loops: Vec<_> = p.iter().filter(|x| matches!(x, Problem::Loop(nctl::Problem::PhaseMargin { .. } | nctl::Problem::GainMargin { .. } | nctl::Problem::NoCrossover { .. } | nctl::Problem::Subharmonic { .. }))).collect();
                    if !loops.is_empty() {
                        bad.push(format!("{v:?}/{sec:?} {mode:?}: {loops:?}"));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "PM min {PM_MIN}:
{}", bad.join("
"));
    }

    /// H9: the push-pull's current-mode ramp covers Vin max: the total ramp at the sense input (R_s·Vin/Lm of the
    /// magnetising current plus the slope ramp) is at least 1.4 times the up-slope of the sensed current there (LTspice
    /// 2026-11-19..21: wander below that), and the sense peak stays under the limit at both ends.
    #[test]
    fn push_pull_ramp_covers_vin_max() {
        let s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = suggest_l(&s);
        let cp = caps(&s);
        let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, 0.45) };
        suggest(&s, l, &c, &cp, 0.01).apply(&mut c);
        for vin in [s.vin_min, s.vin_max] {
            let p = br::operate(&s, l, vin, 1.0);
            let ripple = p.out.inductor.max - p.out.inductor.min;
            let sn = c.rs * ripple / (s.n * p.t_on);
            let total = c.rs * vin / s.lm + c.se;
            assert!(total >= 1.4 * sn * 0.97, "Vin {vin}: ramp {total:.0} V/s against 1.4 x {sn:.0}");
            assert!(v_cs_peak(&c, &p) <= c.v_cs_max, "Vin {vin}: sense peak");
        }
    }

    /// The duty and sense checks fire: a low controller limit, a high sense resistor.
    #[test]
    fn checks() {
        let s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = suggest_l(&s);
        let cp = caps(&s);
        let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, 0.45) };
        suggest(&s, l, &c, &cp, 0.01).apply(&mut c);
        c.d_max = 0.2;
        assert!(check(&s, l, &c, &cp, 0.01).iter().any(|p| matches!(p, Problem::MaxDuty { .. })));
        c.d_max = 0.49;
        c.rs *= 100.0;
        assert!(check(&s, l, &c, &cp, 0.01).iter().any(|p| matches!(p, Problem::Loop(nctl::Problem::CurrentLimit { .. }))));
        assert_eq!(controller_d_max(0.45), 0.49);
        assert_eq!(controller_d_max(0.30), 0.35);
    }

    /// The sense resistor's loss: two pulses per period through it, in every variant.
    #[test]
    fn sense_resistor_loss() {
        let s = spec(Variant::FullBridge, Secondary::CenterTap);
        let p = br::operate(&s, suggest_l(&s), 48.0, 1.0);
        assert!((sense_loss(0.01, &p) - 0.01 * 2.0 * p.switch.rms.powi(2)).abs() < 1e-15);
        let h = spec(Variant::HalfBridge, Secondary::CenterTap);
        let ph = br::operate(&h, suggest_l(&h), 48.0, 1.0);
        assert!((sense_loss(0.01, &ph) - 0.01 * 2.0 * ph.switch.rms.powi(2)).abs() < 1e-15);
    }

    /// Phase-shifted bridge: the duty loss through Lk acts as a series resistance 4·Lk·f/n²; in voltage mode a larger Lk lowers the low-frequency gain.
    #[test]
    fn phase_shifted_lk_resistance() {
        let s = crate::psfb::Spec::starter(Secondary::CenterTap).into_bridge();
        assert!((lk_resistance(&s) - 4.0 * s.l_leak * s.fsw / (s.n * s.n)).abs() < 1e-18);
        let hard = spec(Variant::FullBridge, Secondary::CenterTap);
        assert_eq!(lk_resistance(&hard), 0.0);
        let l = suggest_l(&s);
        let parts = caps(&s);
        let ctl = Build { mode: Mode::Voltage, ..starting(&s, s.variant.default_dmax()) };
        let gain = |lk: f64| {
            let mut t = s.clone();
            t.l_leak = lk;
            let p = br::operate(&t, l, t.vin_min, 1.0);
            plant(&t, &p, l, &ctl, &parts, 0.0).at(1e-3).abs()
        };
        assert!(gain(10.0 * s.l_leak) < gain(s.l_leak), "{} against {}", gain(10.0 * s.l_leak), gain(s.l_leak));
    }

    /// Finding 57: the full bridge with a blocking capacitor starts in voltage mode (in peak current mode the capacitor's voltage
    /// grew without bound in LTspice), and peak current mode there is a problem; without the capacitor it is the starting mode
    /// and no problem. Other stages are unaffected.
    #[test]
    fn blocked_full_bridge_starts_in_voltage_mode() {
        let mut s = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = suggest_l(&s);
        let cp = caps(&s);
        s.c_block = None;
        assert_eq!(starting_mode_for(&s), Mode::PeakCurrent);
        let c = starting(&s, 0.45);
        assert!(!check(&s, l, &c, &cp, 0.01).contains(&Problem::BlockedCurrentMode));
        s.c_block = Some(10e-6);
        assert_eq!(starting_mode_for(&s), Mode::Voltage);
        let c = starting(&s, 0.45);
        assert!(!check(&s, l, &c, &cp, 0.01).contains(&Problem::BlockedCurrentMode));
        let cm = Build { mode: Mode::PeakCurrent, ..c };
        assert!(check(&s, l, &cm, &cp, 0.01).contains(&Problem::BlockedCurrentMode));
        let mut h = spec(Variant::HalfBridge, Secondary::CenterTap);
        h.c_block = Some(10e-6);
        assert_eq!(starting_mode_for(&h), Mode::PeakCurrent);
    }
}

