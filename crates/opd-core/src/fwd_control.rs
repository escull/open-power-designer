// SPDX-License-Identifier: GPL-3.0-or-later
//! Control loop of the forward family (slice 3, tab 7): the buck family's loop (`ni_control`: both modes, both
//! amplifiers, type II / III, Bode plots, margins) on the forward's output side, a buck at V' = Vin/n − Vf. Design
//! note `design/forward_control.md` (assumptions G1-G8).
//!
//! What the forward changes:
//! - The current is sensed in the main switch, on the primary: the secondary current / n plus the magnetising
//!   current. Referred to the output inductor current the sense resistor is R_s/n, and the magnetising current adds
//!   its own ramp R_s·Vin/Lm at the sense input: natural slope compensation (G2). The active clamp's magnetising
//!   current starts at −I_m/2, so the operating point sees half of that ramp, the sampling (m_c) all of it (G3).
//! - The sense resistor's loss is the main switch's RMS current squared × R_s (tab 6).
//! - The controller's largest duty is checked against the stage's duty at Vin min and max, full load (G6).
//! - No RHP zero (a buck on the output side).
//! - Active clamp (G9, G10, found with the LTspice export): current mode is flagged, its clamp dynamics are not in
//!   this model; the drain voltage the clamp reaches when a load step drives the duty to the controller's limit
//!   (with or without a volt-second clamp) is checked against the FETs' ratings.

use crate::capacitors::CapPart;
use crate::control::{divider, e_series, margins, sweep_range, BodePoint, Margins, Round, GM_MIN, PM_MIN, SETPOINT_ERROR_PCT};
use crate::forward::{self as fw, Point, Spec, Variant};
use crate::ni_control::{self as nctl, Build, Mode, Plant, Suggestion};
use std::f64::consts::PI;

/// Starting largest duty of the controller (G6, GUESS): 50 % for the single-switch and two-switch stages (a
/// 384x-type controller with a 50 % limit); for the active clamp 5 % above the design's max duty `d_design` (tab 1),
/// at most 90 %: a limit far above it lets a load step charge the clamp to Vin·D/(1 − D) (G10).
pub fn controller_d_max(v: Variant, d_design: f64) -> f64 {
    match v {
        Variant::ActiveClamp => ((d_design + 0.05) * 1000.0).round().min(900.0) / 1000.0,
        _ => 0.5,
    }
}

/// Starting control mode: voltage mode for the active clamp (its clamp dynamics enter a current-mode loop, which this
/// model leaves out: G9), peak current mode otherwise.
pub fn starting_mode(v: Variant) -> Mode {
    match v {
        Variant::ActiveClamp => Mode::Voltage,
        _ => Mode::PeakCurrent,
    }
}

/// Starting values: the buck family's (C11) with the controller's largest duty and the mode for this stage.
pub fn starting(spec: &Spec, d_design: f64) -> Build {
    Build { d_max: controller_d_max(spec.variant, d_design), mode: starting_mode(spec.variant), ..Build::new(spec.vout) }
}

/// The duty a load step can reach at `vin` (G10): the controller's limit, or with a volt-second clamp
/// (D·Vin ≤ d_max·Vin_min) the lower of the two.
pub fn duty_limit(spec: &Spec, ctl: &Build, vs_clamp: bool, vin: f64) -> f64 {
    if vs_clamp { ctl.d_max.min(ctl.d_max * spec.vin_min / vin) } else { ctl.d_max }
}

/// Drain (= clamp FET) voltage of the active clamp when the clamp has charged to the duty limit at `vin`:
/// Vin + V_c = Vin/(1 − D_lim) (G10; no resonant overshoot).
pub fn clamp_drain_at_limit(spec: &Spec, ctl: &Build, vs_clamp: bool, vin: f64) -> f64 {
    vin / (1.0 - duty_limit(spec, ctl, vs_clamp, vin)).max(1e-3)
}

/// Peak voltage at the current-sense input: R_s·I_sw,pk + the slope ramp at the end of the on-time (the switch peak
/// holds the reflected inductor peak and the magnetising current at its end).
pub fn v_cs_peak(ctl: &Build, p: &Point) -> f64 {
    ctl.rs * p.switch.max + ctl.se * p.t_on
}

/// Loss in the sense resistor in the main switch's path (W; the two-switch stage's low-side switch).
pub fn sense_loss(rs: f64, p: &Point) -> f64 {
    rs * p.switch.rms * p.switch.rms
}

/// The controller as the output side sees it at `vin`: the sense resistor referred to the output inductor current
/// (R_s/n) and `share` of the magnetising ramp R_s·Vin/Lm added to the slope ramp (G2, G3).
fn referred(spec: &Spec, ctl: &Build, vin: f64, share: f64) -> Build {
    Build { rs: ctl.rs / spec.n, se: ctl.se + share * ctl.rs * vin / spec.lm, ..ctl.clone() }
}

/// The active clamp's clamp parts for the loop (G11): its capacitance (F; 0 = none: the inner loop is left out), the
/// resistance in its path during the off-time (clamp FET hot + ESR, Ω), the primary winding's (Ω) and the core-loss
/// resistance across the primary (Ω; `None`: no core loss known). The core loss damps the resonance most.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clamp {
    pub c: f64,
    pub r: f64,
    pub r_pri: f64,
    pub r_core: Option<f64>,
    /// The input filter's output impedance at the bus (a stiff source behind it), when known: the voltage-mode
    /// loop then includes the filter's interaction with the clamp's resonance (G13).
    pub z_in: Option<nctl::ZSource>,
}

impl Clamp {
    /// Series damping of the magnetising branch at duty `d` (Ω): the clamp path during the off-time, the primary
    /// copper, and the core-loss resistance as its series equivalent at the resonance, (ω_r·Lm)²/R_core.
    pub fn r_m(&self, lm: f64, d: f64) -> f64 {
        let w_r = (1.0 - d) / (lm * self.c).sqrt();
        self.r * (1.0 - d) + self.r_pri + self.r_core.map_or(0.0, |r| (w_r * lm).powi(2) / r)
    }
}

/// The power stage at the forward point `p`, from COMP to the output: the buck family's plant on the output side.
/// `r_s`: series loss resistance for the voltage-mode damping (referred to the output inductor current, G5). The
/// active clamp in current mode (CCM) gets the clamp's inner loop (G11).
pub fn plant(spec: &Spec, p: &Point, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64, cl: &Clamp) -> Plant {
    let out = spec.output_stage();
    let mut pl = Plant::new(&out, &p.out, l, &referred(spec, ctl, p.vin, 1.0), caps, r_s);
    if ctl.mode == Mode::PeakCurrent && spec.variant == Variant::ActiveClamp {
        // The ramp starts at −I_m/2: the sensed peak holds half of it, the cycle-to-cycle slope all of it (G3).
        let dc = Plant::new(&out, &p.out, l, &referred(spec, ctl, p.vin, 0.5), caps, r_s);
        (pl.gm, pl.g_out) = (dc.gm, dc.g_out);
        if p.out.ccm && cl.c > 0.0 {
            pl.clamp = Some(nctl::ClampLoop {
                lm: spec.lm,
                c: cl.c,
                r_m: cl.r_m(spec.lm, p.duty),
                d: p.duty,
                v_sum: p.vin + p.v_clamp,
                ri_n: ctl.a_cs * ctl.rs,
                vg: p.vin / spec.n,
            });
        }
    }
    if ctl.mode == Mode::Voltage && spec.variant == Variant::ActiveClamp && p.out.ccm && cl.c > 0.0 {
        if let Some(z) = &cl.z_in {
            pl.source = Some(nctl::ClampSource {
                lm: spec.lm,
                c: cl.c,
                r_m: cl.r_m(spec.lm, p.duty),
                d: p.duty,
                vb: p.vin,
                v_c: p.v_clamp,
                n: spec.n,
                i_load: p.out.iout,
                z_in: z.clone(),
            });
        }
    }
    pl
}

/// Resonance of the clamp with the magnetising inductance in the averaged stage (Hz): (1 − D)/(2π·√(Lm·C)) (G11).
pub fn clamp_resonance(spec: &Spec, cl: &Clamp, d: f64) -> f64 {
    (1.0 - d) / (2.0 * PI * (spec.lm * cl.c).sqrt())
}

/// Margins of the active clamp's inner loop T_in (G11; `None` without one), over the same sweep.
pub fn inner_margins(pl: &Plant, fsw: f64, n: usize) -> Option<Margins> {
    pl.clamp?;
    let (lo, hi) = sweep_range(fsw);
    let mut pts: Vec<BodePoint> = Vec::with_capacity(n);
    for i in 0..n {
        let f = lo * (hi / lo).powf(i as f64 / (n - 1).max(1) as f64);
        let t = pl.inner_at(f)?;
        let deg = t.arg().to_degrees();
        let deg = pts.last().map_or(deg, |b| deg - 360.0 * ((deg - b.loop_deg) / 360.0).round());
        let db = 20.0 * t.abs().log10();
        pts.push(BodePoint { f, plant_db: db, plant_deg: deg, comp_db: 0.0, comp_deg: 0.0, loop_db: db, loop_deg: deg });
    }
    let mut m = margins(&pts);
    // T_in starts at −∞ dB (a zero at s = 0), so a peak above 0 dB crosses it upward first. That crossing is not
    // judged by 180° + phase: the 6.8 nF case crosses upward yet LTspice finds it stable (FRA 66.5°), so only the
    // downward crossing gives a margin. But still at or above 0 dB at the end of the sweep means no downward crossing
    // at all, which must not read as "no crossover, fine": report a zero margin there.
    if m.fc.is_none() {
        if let Some(b) = pts.last().filter(|b| b.loop_db >= 0.0) {
            m.fc = Some(b.f);
            m.pm = Some(0.0);
        }
    }
    Some(m)
}

/// The inner loop's crossover and phase margin wrapped into (−180°, 180°] (its phase can sit near 0° there: positive
/// feedback), the smallest over every 0 dB crossing; `None` without an inner loop or a crossover.
pub fn inner_pm(pl: &Plant, fsw: f64, n: usize) -> Option<(f64, f64)> {
    match inner_margins(pl, fsw, n)? {
        Margins { fc: Some(f), pm: Some(pm), .. } => Some((f, pm - 360.0 * (pm / 360.0).round())),
        _ => None,
    }
}

/// The loop at one operating point: plant, sweep and margins.
pub fn analyse(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64, cl: &Clamp, vin: f64, load: f64, n: usize) -> (Plant, Vec<BodePoint>, Margins) {
    let p = fw::operate(spec, l, vin, load);
    let pl = plant(spec, &p, l, ctl, caps, r_s, cl);
    let (lo, hi) = sweep_range(spec.fsw);
    let pts = nctl::bode(&pl, ctl, lo, hi, n);
    let m = margins(&pts);
    (pl, pts, m)
}

/// Phase margin kept above [`PM_MIN`] on the ideal stage, for what the fed-back losses take (degrees).
pub const PM_RESERVE: f64 = 3.0;

/// Suggested parts at Vin min, full load (ideal stage, C8):
/// - current mode: slope for Q = 1 at the sampling pole, m_c = (0.5 + 1/π)/D' (none in DCM); the magnetising current
///   supplies its ramp first, the slope ramp the rest (G4); R_s for a sense peak of 80 % of the limit (E24, down);
/// - divider, crossover (fsw/10, no RHP zero), zeros, poles and R_c as the buck family's (`ni_control::network`);
///   voltage mode in CCM designed at Vin max, full load, where its gain (∝ Vin) is highest (G7).
pub fn suggest(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64, cl: &Clamp) -> Suggestion {
    let p = fw::operate(spec, l, spec.vin_min, 1.0);
    let mut c = ctl.clone();
    if ctl.mode == Mode::PeakCurrent {
        let o = &p.out;
        let ripple = if o.ccm { o.inductor.max - o.inductor.min } else { o.inductor.max };
        let mc = if o.ccm { ((0.5 + 1.0 / PI) / (1.0 - p.duty)).max(1.0) } else { 1.0 };
        // Ramp over the on-time in primary amperes: (m_c − 1)·ΔI_L/n in all, of which the magnetising current gives
        // I_m (the active clamp's too: its slope is the same, only its start is lower).
        let ramp = ((mc - 1.0) * ripple / spec.n - p.i_mag).max(0.0);
        c.rs = e_series(0.8 * ctl.v_cs_max / (p.switch.max + ramp), 24, Round::Down);
        let s = ramp * c.rs / p.t_on;
        c.se = if s > 0.0 { e_series(s, 24, Round::Up) } else { 0.0 };
    }
    (c.r_fbb, c.r_fbt) = divider(spec.vout, ctl.v_ref);
    let mut pl = plant(spec, &p, l, &c, caps, r_s, cl);
    let mut vin = spec.vin_min;
    if pl.canonical() {
        // The modulator gain grows with Vin (no input feed-forward): designed at Vin min, the crossover would double
        // at Vin max on a 2:1 input and lose about 10° of phase margin (G7, the buck family's C14).
        let hi = plant(spec, &fw::operate(spec, l, spec.vin_max, 1.0), l, &c, caps, r_s, cl);
        if hi.canonical() && hi.at(1e-3).abs() > pl.at(1e-3).abs() {
            (pl, vin) = (hi, spec.vin_max);
        }
    }
    let mut g = nctl::network(&pl, &c, None);
    // Active clamp in current mode (G9, G11), or in voltage mode behind an input filter (G13): the clamp's resonance puts a phase drop and a gain peak into the loop
    // above a few kHz, so a crossover of fsw/10 can sit on it (PM −80°). Lower the target by steps of 0.8 until the
    // suggestion passes the loop checks at every corner (the final suggestion is safe by construction).
    if (ctl.mode == Mode::PeakCurrent || cl.z_in.is_some()) && spec.variant == Variant::ActiveClamp && cl.c > 0.0 {
        // A candidate is judged by the loop checks at every corner. The full-load (CCM) margins and the clamp's inner
        // loop are the ones that must pass; the light-load (DCM) margins are the buck family's and are not always
        // reachable, so a candidate that passes them too is preferred.
        let judge = |g: &Suggestion| {
            let mut t = c.clone();
            g.apply(&mut t);
            let (mut full, mut light) = (false, false);
            for p in check(spec, l, &t, caps, r_s, cl) {
                match p {
                    Problem::ClampInnerLoop { .. } => full = true,
                    Problem::Loop(nctl::Problem::PhaseMargin { load, .. } | nctl::Problem::GainMargin { load, .. } | nctl::Problem::NoCrossover { load, .. }) => {
                        if load >= 1.0 {
                            full = true
                        } else {
                            light = true
                        }
                    }
                    _ => {}
                }
            }
            (full, light)
        };
        if judge(&g) != (false, false) {
            // The achieved margins are not monotonic in the target (the plant has the clamp's and the filter's
            // resonances in the band): scan it finely, take the first candidate with no problem, else the first
            // with a safe full load.
            // Without any, the one with the largest full-load margin shortfall's opposite (least bad).
            let score = |g: &Suggestion| {
                let mut t = c.clone();
                g.apply(&mut t);
                [spec.vin_min, spec.vin_max]
                    .iter()
                    .map(|&v| {
                        let m = analyse(spec, l, &t, caps, r_s, cl, v, 1.0, nctl::CHECK_POINTS).2;
                        (m.pm.unwrap_or(180.0) - PM_MIN).min(m.gm.unwrap_or(99.0) - GM_MIN)
                    })
                    .fold(f64::INFINITY, f64::min)
            };
            let mut least_bad = (score(&g), g.clone());
            let mut safe_full: Option<Suggestion> = None;
            let mut best: Option<Suggestion> = None;
            let mut fc = g.fc;
            for _ in 0..60 {
                fc *= 0.93;
                let cand = nctl::network_below(&pl, &c, None, Some(fc), None);
                match judge(&cand) {
                    (false, false) => {
                        best = Some(cand);
                        break;
                    }
                    (false, true) if safe_full.is_none() => safe_full = Some(cand),
                    (true, _) => {
                        let sc = score(&cand);
                        if sc > least_bad.0 {
                            least_bad = (sc, cand);
                        }
                    }
                    _ => {}
                }
            }
            g = best.or(safe_full).unwrap_or(least_bad.1);
        }
    }
    // The suggestion is made on the ideal stage and judged on the stage with its losses fed back, which has a little
    // less margin (1.5° at Vin min, 10 % load on the review's active clamp: 44.97° against the 45° limit). Keep
    // [`PM_RESERVE`] degrees at every corner when a lower crossover gets there without new problems.
    let ideal_pm = |g: &Suggestion| {
        let mut t = c.clone();
        g.apply(&mut t);
        let margin = [spec.vin_min, spec.vin_max]
            .iter()
            .flat_map(|&v| nctl::CHECK_LOADS.iter().map(move |&load| (v, load)))
            .filter_map(|(v, load)| analyse(spec, l, &t, caps, r_s, cl, v, load, nctl::CHECK_POINTS).2.pm)
            .fold(f64::INFINITY, f64::min);
        (margin - PM_MIN, check(spec, l, &t, caps, r_s, cl).len())
    };
    let (margin, problems) = ideal_pm(&g);
    if margin < PM_RESERVE {
        let mut best = (margin, g.clone());
        let mut fc = g.fc;
        for _ in 0..10 {
            fc *= 0.93;
            let cand = nctl::network_below(&pl, &c, None, Some(fc), None);
            let (m, n) = ideal_pm(&cand);
            if n <= problems && m > best.0 {
                best = (m, cand);
                if m >= PM_RESERVE {
                    break;
                }
            }
        }
        g = best.1;
    }
    // The plant's input is the output side's (Vin/n − Vf): report the converter's.
    g.vin = vin;
    g
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The buck family's loop and controller checks.
    Loop(nctl::Problem),
    /// The stage's duty above the controller's largest (G6).
    MaxDuty { vin: f64, duty: f64, limit: f64 },
    /// Active clamp in peak current mode: not modelled (G9).
    ClampCurrentMode,
    /// Active clamp in current mode: the clamp's inner loop (G11) unstable or with little phase margin.
    ClampInnerLoop { vin: f64, load: f64, pm: f64, f: f64 },
    /// Active clamp: at the duty limit a load step can reach, the drain (and the clamp FET) above `part`'s derated
    /// rating (G10).
    ClampAtDutyLimit { vin: f64, duty: f64, v: f64, limit: f64, clamp_fet: bool },
}

/// The active clamp's own checks (G9, G10): current mode, and the drain voltage at the duty limit against the main
/// FET's and the clamp FET's derated ratings (V). Empty for the other stages.
pub fn clamp_problems(spec: &Spec, ctl: &Build, vs_clamp: bool, main_limit: f64, clamp_limit: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if spec.variant != Variant::ActiveClamp {
        return v;
    }
    // Vin/(1 − D_lim) is largest at a corner (with the volt-second clamp Vin²/(Vin − k) has its minimum inside).
    let (vin, worst) = [spec.vin_min, spec.vin_max].iter().map(|&x| (x, clamp_drain_at_limit(spec, ctl, vs_clamp, x))).fold((0.0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
    let duty = duty_limit(spec, ctl, vs_clamp, vin);
    for (limit, clamp_fet) in [(main_limit, false), (clamp_limit, true)] {
        if limit > 0.0 && worst > limit {
            v.push(Problem::ClampAtDutyLimit { vin, duty, v: worst, limit, clamp_fet });
        }
    }
    v
}

/// Checks at Vin min and max, full and 10 % load (with the spec's fed-back losses), as the buck family's, plus the
/// controller's largest duty at full load.
pub fn check(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64, cl: &Clamp) -> Vec<Problem> {
    let mut v = Vec::new();
    if (ctl.setpoint() / spec.vout - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Loop(nctl::Problem::Setpoint { v: ctl.setpoint(), target: spec.vout }));
    }
    if spec.variant == Variant::ActiveClamp && ctl.mode == Mode::PeakCurrent && cl.c <= 0.0 {
        // Without the clamp's parts its inner loop cannot be checked (G9, G11).
        v.push(Problem::ClampCurrentMode);
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let p = fw::operate(spec, l, vin, 1.0);
        if ctl.mode == Mode::PeakCurrent {
            let v_cs = v_cs_peak(ctl, &p);
            if v_cs > ctl.v_cs_max {
                v.push(Problem::Loop(nctl::Problem::CurrentLimit { vin, v_cs, limit: ctl.v_cs_max }));
            }
        }
        for load in nctl::CHECK_LOADS {
            let p = fw::operate(spec, l, vin, load);
            if p.t_on.is_finite() && p.t_on < ctl.t_on_min {
                v.push(Problem::Loop(nctl::Problem::MinOnTime { vin, load, t_on: p.t_on, limit: ctl.t_on_min }));
            }
            let t_off = 1.0 / spec.fsw - p.t_on;
            if t_off.is_finite() && t_off < ctl.t_off_min {
                v.push(Problem::Loop(nctl::Problem::MinOffTime { vin, load, t_off, limit: ctl.t_off_min }));
            }
            let (pl, _, m) = analyse(spec, l, ctl, caps, r_s, cl, vin, load, nctl::CHECK_POINTS);
            v.extend(nctl::loop_problems(&pl, &m, vin, load).into_iter().map(Problem::Loop));
            if let Some((f, pm)) = inner_pm(&pl, spec.fsw, nctl::CHECK_POINTS) {
                if pm < crate::control::PM_MIN {
                    v.push(Problem::ClampInnerLoop { vin, load, pm, f });
                }
            }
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
    use crate::control::PM_MIN;
    use crate::forward::{suggest_l, suggest_lm, suggest_n};
    use crate::fwd_capacitors as fc;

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

    fn caps(s: &Spec) -> Vec<CapPart> {
        fc::Build::new(s, suggest_l(s)).output.parts
    }

    /// Current mode CCM by hand on the output side (buck at V' with the diode drop Vf): g_m = n/(a_cs·R_s);
    /// g_out = S_e,c·T/(R_i·(V' + Vf)) + T·(V' − 2·Vout − Vf)/(2L·(V' + Vf)), with R_i = a_cs·R_s/n and the slope
    /// S_e,c = a_cs·(S_e + k·R_s·Vin/Lm): k = 1 (single-switch) or ½ (active clamp; m_c with the whole ramp).
    #[test]
    fn referred_by_hand() {
        for v in [Variant::SingleSwitch, Variant::ActiveClamp] {
            let s = spec(v);
            let l = suggest_l(&s);
            let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, v.default_dmax()) };
            (c.rs, c.a_cs, c.se) = (0.1, 2.0, 40e3);
            let vin = 48.0;
            let p = fw::operate(&s, l, vin, 1.0);
            assert!(p.out.ccm);
            let pl = plant(&s, &p, l, &c, &[], 0.0, &Clamp::default());
            let ri = c.a_cs * c.rs / s.n;
            assert!((pl.gm * ri - 1.0).abs() < 1e-6, "{v:?}: {}", pl.gm);
            let k = if v == Variant::ActiveClamp { 0.5 } else { 1.0 };
            let ramp = c.rs * vin / s.lm;
            let sec = c.a_cs * (c.se + k * ramp);
            let (t, vp, vo) = (1.0 / s.fsw, vin / s.n - s.vf, s.vout);
            let g = sec * t / (ri * (vp + s.vf)) + t * (vp - 2.0 * vo - s.vf) / (2.0 * l * (vp + s.vf));
            assert!((pl.g_out / g - 1.0).abs() < 1e-5, "{v:?}: {} vs {g}", pl.g_out);
            let mc = 1.0 + c.a_cs * (c.se + ramp) / (ri * (vp - vo) / l);
            assert!((pl.mc / mc - 1.0).abs() < 1e-12, "{v:?}: {} vs {mc}", pl.mc);
        }
    }

    /// The sense peak is R_s × the switch's peak (reflected inductor peak + magnetising current at the end of the
    /// on-time: I_m, or I_m/2 for the active clamp) + the slope ramp; the suggestion puts it at 80 % of the limit or
    /// just under (E24 down).
    #[test]
    fn sense_peak() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, v.default_dmax()) };
            suggest(&s, l, &c, &caps(&s), 0.03, &Clamp::default()).apply(&mut c);
            let p = fw::operate(&s, l, s.vin_min, 1.0);
            let m_end = if v == Variant::ActiveClamp { p.i_mag / 2.0 } else { p.i_mag };
            assert!((p.switch.max - (p.out.inductor.max / s.n + m_end)).abs() < 1e-12);
            let x = v_cs_peak(&c, &p) / c.v_cs_max;
            assert!(x <= 0.8 + 1e-9 && x > 0.8 / 1.15, "{v:?}: {x}");
        }
    }

    /// The suggestion meets its target at its design point (Vin min; voltage mode Vin max), full load, with the margins, every stage × mode × amplifier; the
    /// starting values with the suggestion pass every check.
    #[test]
    fn suggestion_meets_the_margins() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let caps = caps(&s);
            for mode in Mode::ALL {
                for amp in nctl::Amp::ALL {
                    let mut c = Build { mode, amp, ..starting(&s, v.default_dmax()) };
                    let g = suggest(&s, l, &c, &caps, 0.03, &Clamp::default());
                    g.apply(&mut c);
                    // Voltage mode in CCM is designed at Vin max (G7).
                    assert_eq!(g.vin, if mode == Mode::Voltage { s.vin_max } else { s.vin_min }, "{v:?} {mode:?}");
                    let (_, _, m) = analyse(&s, l, &c, &caps, 0.03, &Clamp::default(), g.vin, 1.0, nctl::CHECK_POINTS);
                    let fc = m.fc.unwrap_or(0.0);
                    assert!((fc / g.fc - 1.0).abs() < 0.35, "{v:?} {mode:?} {amp:?}: fc {fc} target {}", g.fc);
                    assert!(m.pm.unwrap_or(0.0) >= PM_MIN, "{v:?} {mode:?} {amp:?}: pm {:?}", m.pm);
                    // The active clamp in current mode without the clamp's parts: flagged (G9), nothing else.
                    let expect = if v == Variant::ActiveClamp && mode == Mode::PeakCurrent { vec![Problem::ClampCurrentMode] } else { vec![] };
                    assert_eq!(check(&s, l, &c, &caps, 0.03, &Clamp::default()), expect, "{v:?} {mode:?} {amp:?}");
                }
            }
        }
    }

    /// The magnetising ramp is slope compensation: with a small Lm the single-switch stage needs no ramp of its own;
    /// the active clamp at 65 % duty without a ramp and with a large Lm oscillates (subharmonic). The controller's
    /// largest duty is checked.
    #[test]
    fn magnetising_ramp_and_duty() {
        let mut s = spec(Variant::SingleSwitch);
        let l = suggest_l(&s);
        let c = starting(&s, 0.45);
        let g = suggest(&s, l, &c, &caps(&s), 0.03, &Clamp::default());
        assert!(g.se > 0.0);
        s.lm = suggest_lm(&s, 0.3);
        let g = suggest(&s, l, &c, &caps(&s), 0.03, &Clamp::default());
        assert_eq!(g.se, 0.0);
        // Active clamp, 65 % duty: m_c·D' > 0.5 needs m_c > 1.43; a magnetising current of 2 % of Iout/n gives far
        // less (subharmonic), 60 % plenty.
        let mut s = spec(Variant::ActiveClamp);
        s.lm = suggest_lm(&s, 0.02);
        let l = suggest_l(&s);
        let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, 0.65) };
        suggest(&s, l, &c, &caps(&s), 0.03, &Clamp::default()).apply(&mut c);
        c.se = 0.0;
        let p = check(&s, l, &c, &caps(&s), 0.03, &Clamp::default());
        assert!(p.iter().any(|x| matches!(x, Problem::Loop(nctl::Problem::Subharmonic { .. }))), "{p:?}");
        let mut s2 = s.clone();
        s2.lm = suggest_lm(&s, 0.6);
        let p = check(&s2, l, &c, &caps(&s), 0.03, &Clamp::default());
        assert!(!p.iter().any(|x| matches!(x, Problem::Loop(nctl::Problem::Subharmonic { .. }))), "{p:?}");
        c.d_max = 0.6;
        let p = check(&s, l, &c, &caps(&s), 0.03, &Clamp::default());
        assert!(p.iter().any(|x| matches!(x, Problem::MaxDuty { vin, .. } if *vin == 36.0)), "{p:?}");
    }

    /// G9, G10: the active clamp starts in voltage mode with the duty limit 5 % above the design's; current mode is
    /// flagged; the drain at the duty limit by hand (48 V start: 36 V at 70 % → 120 V; a volt-second clamp keeps the
    /// 75 V corner at 33.6 % → 112.9 V; without it 75 V at 70 % → 250 V).
    #[test]
    fn active_clamp_guards() {
        let s = spec(Variant::ActiveClamp);
        let c = starting(&s, 0.65);
        assert_eq!((c.mode, c.d_max), (Mode::Voltage, 0.7));
        assert_eq!(starting(&spec(Variant::TwoSwitch), 0.45).mode, Mode::PeakCurrent);
        assert!((clamp_drain_at_limit(&s, &c, true, 36.0) - 120.0).abs() < 1e-9);
        assert!((duty_limit(&s, &c, true, 75.0) - 0.7 * 36.0 / 75.0).abs() < 1e-12);
        assert!((clamp_drain_at_limit(&s, &c, true, 75.0) - 75.0 / (1.0 - 0.336)).abs() < 1e-9);
        assert!((clamp_drain_at_limit(&s, &c, false, 75.0) - 250.0).abs() < 1e-9);
        assert_eq!(clamp_problems(&s, &c, true, 200.0, 125.0), vec![]);
        let p = clamp_problems(&s, &c, false, 200.0, 120.0);
        assert!(matches!(p.as_slice(), [Problem::ClampAtDutyLimit { vin, clamp_fet: false, .. }, Problem::ClampAtDutyLimit { clamp_fet: true, .. }] if *vin == 75.0), "{p:?}");
        let cm = Build { mode: Mode::PeakCurrent, ..c.clone() };
        assert_eq!(clamp_problems(&spec(Variant::SingleSwitch), &cm, false, 1.0, 1.0), vec![]);
        // Current mode without the clamp's parts: flagged (G9); with them the inner loop is checked instead (G11).
        let l = suggest_l(&s);
        assert!(check(&s, l, &cm, &caps(&s), 0.03, &Clamp::default()).contains(&Problem::ClampCurrentMode));
        let cl = Clamp { c: 6.8e-9, r: 0.21, r_pri: 0.05, r_core: Some(10e3), z_in: None };
        assert!(!check(&s, l, &cm, &caps(&s), 0.03, &cl).contains(&Problem::ClampCurrentMode));
    }

    /// G11 against LTspice (`design/forward_ltspice.md` §4.1): the test design at 48 V, current mode, gm amplifier,
    /// with the LTspice files' clamp FET, ESR, primary copper and core loss: 6.8 nF stable (LTspice: FRA 66.5° at
    /// 20.7 kHz), 68 nF and 680 nF unstable (LTspice: oscillate); at 36 V all three unstable. The model's verdicts
    /// match; its phase above about 25 kHz does not (G11).
    #[test]
    fn clamp_loop_matches_ltspice_verdicts() {
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let caps = caps(&s);
        let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, 0.65) };
        suggest(&s, l, &c, &caps, 0.03, &Clamp::default()).apply(&mut c);
        for (cc, stable) in [(6.8e-9, true), (68e-9, false), (680e-9, false)] {
            let cl = Clamp { c: cc, r: 0.21, r_pri: 0.05, r_core: Some(10e3), z_in: None };
            let (pl, _, m) = analyse(&s, l, &c, &caps, 0.03, &cl, 48.0, 1.0, nctl::CHECK_POINTS);
            let inner_ok = inner_pm(&pl, s.fsw, nctl::CHECK_POINTS).is_none_or(|(_, pm)| pm > 0.0);
            assert_eq!(m.pm.unwrap_or(-1.0) > 0.0 && inner_ok, stable, "{cc:e}: {m:?}");
            // At Vin min (36 V, D = 0.65) the resonance falls to about 29 kHz: even 6.8 nF is unstable there, predicted
            // by the model before the LTspice run showed it (V_c swinging 5-158 V). So the corner checks flag all three.
            let p = check(&s, l, &c, &caps, 0.03, &cl);
            assert!(p.iter().any(|x| matches!(x, Problem::Loop(nctl::Problem::PhaseMargin { vin, .. }) if *vin == 36.0)), "{cc:e}: {p:?}");
        }
    }

    /// An inner loop still at or above 0 dB at the end of the sweep has no downward crossing: zero margin, not 180°.
    #[test]
    fn inner_loop_above_zero_db_at_sweep_end_has_no_margin() {
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let caps = caps(&s);
        let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, 0.65) };
        suggest(&s, l, &c, &caps, 0.03, &Clamp::default()).apply(&mut c);
        let cl = Clamp { c: 6.8e-9, r: 0.21, r_pri: 0.05, r_core: Some(10e3), z_in: None };
        let (mut pl, _, _) = analyse(&s, l, &c, &caps, 0.03, &cl, 48.0, 1.0, nctl::CHECK_POINTS);
        let end = pl.inner_at(s.fsw).unwrap().abs();
        // Raise the inner loop's gain until the sweep's end is above 0 dB.
        if let Some(k) = pl.clamp.as_mut() {
            k.ri_n *= 2.0 / end.max(1e-9);
        }
        let end = pl.inner_at(s.fsw).unwrap().abs();
        assert!(end >= 1.0, "end gain {end}");
        let m = inner_margins(&pl, s.fsw, nctl::CHECK_POINTS).unwrap();
        assert_eq!(m.pm, Some(0.0), "{m:?}");
    }

    /// The clamp's inner loop against the LTspice runs (`design/forward_ltspice.md` §4.1): test design, 48 V, current
    /// mode, gm amplifier, suggested network, 68 nF (LTspice: oscillates), 680 nF (oscillates), 6.8 nF (stable).
    #[test]
    #[ignore]
    fn clamp_loop_numbers() {
        let s = spec(Variant::ActiveClamp);
        let l = suggest_l(&s);
        let caps = caps(&s);
        let mut c = Build { mode: Mode::PeakCurrent, ..starting(&s, 0.65) };
        suggest(&s, l, &c, &caps, 0.03, &Clamp::default()).apply(&mut c);
        for cc in [6.8e-9, 68e-9, 680e-9] {
            // As the LTspice test files: clamp FET 0.2 Ω hot + 10 mΩ ESR, primary 50 mΩ, core loss 10 kΩ.
            let cl = Clamp { c: cc, r: 0.21, r_pri: 0.05, r_core: Some(10e3), z_in: None };
            for load in [0.5, 1.0] {
                let (pl, _, m) = analyse(&s, l, &c, &caps, 0.03, &cl, 48.0, load, nctl::CHECK_POINTS);
                let mi = inner_margins(&pl, s.fsw, nctl::CHECK_POINTS).unwrap();
                println!("C {cc:e} load {load}: f_r {:.0} Hz; inner fc {:?} pm {:?} gm {:?}; outer fc {:?} pm {:?} gm {:?}", clamp_resonance(&s, &cl, pl.d), mi.fc, mi.pm, mi.gm, m.fc, m.pm, m.gm);
                if load == 1.0 && cc == 6.8e-9 {
                    // LTspice's FRA (gain = −T in our convention): 2.449k 0.782−0.691j, 4.898k 1.503−0.253j, 9.796k 1.617+0.038j,
                    // 19.59k 1.499+0.404j, 27.71k 1.077+0.310j, 39.18k 0.879+0.435j.
                    for f in [2449.0, 4898.0, 9796.0, 19592.0, 27707.0, 39184.0] {
                        let t = pl.at(f).mul(c.comp_at(f)).scale(-1.0);
                        let tb = { let mut q = pl.clone(); q.clamp = None; q.at(f).mul(c.comp_at(f)).scale(-1.0) };
                        let ti = pl.inner_at(f).unwrap();
                        println!("   f {f:7.0}: model -T {:.3}{:+.3}j (|{:.3}| {:.1}°)  without clamp |{:.3}| {:.1}°  T_in |{:.3}| {:.1}°", t.re, t.im, t.abs(), t.arg().to_degrees(), tb.abs(), tb.arg().to_degrees(), ti.abs(), ti.arg().to_degrees());
                    }
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn print_numbers() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let caps = caps(&s);
            for mode in Mode::ALL {
                let mut c = Build { mode, ..starting(&s, v.default_dmax()) };
                let g = suggest(&s, l, &c, &caps, 0.03, &Clamp::default());
                g.apply(&mut c);
                println!("{v:?} {mode:?}: rs {} se {} rc {} cc {} chf {} rff {} cff {} fc {} fz1 {} fp2 {}", c.rs, c.se, c.r_comp, c.c_comp, c.c_hf, c.r_ff, c.c_ff, g.fc, g.fz1, g.fp2);
                for vin in [36.0, 48.0, 75.0] {
                    for load in [1.0, 0.1] {
                        let (pl, _, m) = analyse(&s, l, &c, &caps, 0.03, &Clamp::default(), vin, load, nctl::CHECK_POINTS);
                        println!(
                            "   {vin} {load}: ccm {} dc {:.2} dB mc {:.3} q {:?} fc {:?} pm {:?} gm {:?} vcs {:.3}",
                            pl.ccm,
                            20.0 * pl.at(1e-3).abs().log10(),
                            pl.mc,
                            pl.q_p(),
                            m.fc,
                            m.pm,
                            m.gm,
                            v_cs_peak(&c, &fw::operate(&s, l, vin, load))
                        );
                    }
                }
            }
        }
    }

    /// The 36-60 V example (LTspice, 15 Dec): the active clamp's 220 nF at 5.0 kHz against the input filter's 82 µH /
    /// 9.4 µF with a damper (resonance 5.7 kHz) put a dip and a phase drop into the loop at 36 V. The compensator the
    /// stage alone suggested (crossover 6.7 kHz, 32 dB gain margin on paper) oscillated at 4.35 kHz in LTspice; with
    /// the filter in the model the loop shows it, and the suggestion that comes out passes the checks.
    #[test]
    fn clamp_with_the_input_filter_sees_the_oscillation() {
        let mut s = spec(Variant::ActiveClamp);
        (s.vin_max, s.fsw, s.n, s.lm) = (60.0, 100e3, 1.8333, 587.4e-6);
        let l = 38.34e-6;
        let part = |c: f64, esr: f64, esl: f64| CapPart { name: "C".into(), count: 1, c, esr, esr_lf: 0.0, esl, bias: Default::default(), i_rms_max: 0.0 };
        let out = vec![part(100e-6, 15e-3, 3e-9), part(22e-6, 3e-3, 1e-9)];
        let z = nctl::ZSource::new(|f| {
            use crate::capacitors::Cx;
            let w = Cx::new(0.0, 2.0 * PI * f);
            let z_src = Cx::new(0.02, 0.0).add(w.scale(82e-6));
            let z_c = Cx::new(1.5e-3, 0.0).add(w.scale(500e-12)).add(w.scale(9.4e-6).inv());
            let z_d = Cx::new(6.376, 0.0).add(w.scale(9.4e-6).inv());
            z_src.inv().add(z_c.inv()).add(z_d.inv()).inv()
        });
        let stiff = Clamp { c: 220e-9, r: 0.235, r_pri: 0.03, r_core: Some(3306.0), z_in: None };
        let with_filter = Clamp { z_in: Some(z), ..stiff.clone() };
        // The compensator of the oscillating run.
        let mut old = starting(&s, Variant::ActiveClamp.default_dmax());
        (old.r_comp, old.c_comp, old.c_hf, old.r_fbt, old.r_fbb, old.r_ff, old.c_ff) = (2000.0, 68e-9, 1.5e-9, 140e3, 10e3, 0.0, 470e-12);
        let loop_problem = |cl: &Clamp, c: &Build| check(&s, l, c, &out, 0.0157, cl).iter().any(|p| matches!(p, Problem::Loop(nctl::Problem::GainMargin { load, .. } | nctl::Problem::PhaseMargin { load, .. }) if *load >= 1.0));
        assert!(!loop_problem(&stiff, &old), "the stage alone: stable on paper: {:?}", check(&s, l, &old, &out, 0.0157, &stiff));
        assert!(loop_problem(&with_filter, &old), "with the filter: the oscillation shows");
        // And the suggestion with the filter has no full-load problem.
        let mut c = starting(&s, Variant::ActiveClamp.default_dmax());
        suggest(&s, l, &c, &out, 0.0157, &with_filter).apply(&mut c);
        assert!(!loop_problem(&with_filter, &c), "{:?}", check(&s, l, &c, &out, 0.0157, &with_filter));
    }
}

