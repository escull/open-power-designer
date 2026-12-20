// SPDX-License-Identifier: GPL-3.0-or-later
//! Phase-shifted full bridge (slice 8): the full bridge of `bridge` with the phase-shift gating, the series (leakage) inductance Lk and the
//! zero-voltage transitions. Own derivation (`design/psfb_stage.md`), checked against an LTspice bench.
//!
//! The output side is the bridge family's buck unit at V_sec = V_in/n, so the secondary pulse t_eff follows from the output voltage. The primary
//! current reverses through Lk under the full input voltage at the start of each power interval (the commutation, t_c), which lengthens the
//! primary's power interval to t_pw = t_eff + t_c: the phase shift is T/2 − t_pw (the duty loss ΔD = 2·t_c/T). Per half period (t = 0 at the lagging
//! leg's transition) the primary current is: a linear reversal over t_c, then i_L/n + i_m while the secondary conducts, then i_L/n + I_m/2 in the
//! freewheel (one rectifier still carries the whole inductor current). Centre-tapped, full-bridge-rectifier and current-doubler secondaries.

use crate::bridge::{self, Secondary, Variant};
use crate::flyback::Current;
use crate::nonisolated::{rms_about, summary, Piece};

/// The stage: a full bridge (`bridge.variant == Variant::FullBridge`, centre tap or full-bridge rectifier) plus the phase-shift parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub bridge: bridge::Spec,
    /// Series inductance in the primary loop (H): the transformer's leakage plus any resonant inductor, referred to the primary.
    pub lk: f64,
    /// Effective output capacitance of one FET with its stray capacitance (F): the charge-equivalent value at V_in.
    pub c_eq: f64,
}

impl Spec {
    /// A starting 3 kW design (380-420 V bus to 12 V / 250 A, 100 kHz) with the suggested n, Lm and Lk.
    pub fn starter(secondary: Secondary) -> Spec {
        let mut b = bridge::Spec::starter(Variant::FullBridge, secondary);
        b.vin_min = 380.0;
        b.vin_max = 420.0;
        b.vout = 12.0;
        b.iout = 250.0;
        b.fsw = 100e3;
        b.vf = 0.1;
        b.dead_time = 150e-9;
        let mut s = Spec { bridge: b, lk: 5e-6, c_eq: 350e-12 };
        s.bridge.n = suggest_n(&s, 0.85, 0.0).unwrap_or(s.bridge.n);
        s.bridge.lm = bridge::suggest_lm(&s.bridge, 0.1);
        s.lk = suggest_lk(&s, 0.5, 1.0).unwrap_or(s.lk);
        s
    }

    fn half(&self) -> f64 {
        0.5 / self.bridge.fsw
    }

    /// The stage of a `Variant::PhaseShifted` bridge spec (`l_leak` = Lk, `c_node` = C_eq): the full-bridge machinery runs with the variant swapped.
    pub fn from_bridge(b: &bridge::Spec) -> Spec {
        let mut fb = b.clone();
        fb.variant = Variant::FullBridge;
        fb.c_block = None;
        Spec { lk: b.l_leak, c_eq: b.c_node, bridge: fb }
    }

    /// The bridge-family spec of this stage (`Variant::PhaseShifted`).
    pub fn into_bridge(self) -> bridge::Spec {
        let mut b = self.bridge;
        b.variant = Variant::PhaseShifted;
        b.l_leak = self.lk;
        b.c_node = self.c_eq;
        b
    }
}

/// The phase-shifted bridge as the bridge family's operating point (with the waveforms for the plots when asked): the full bridge's point with the
/// phase-shift model's currents, timing and the zero-voltage numbers in `ps`.
pub(crate) fn bridge_point(spec: &bridge::Spec, l: f64, vin: f64, load: f64, p_extra: f64, want_trace: bool) -> (bridge::Point, Option<bridge::Trace>) {
    let ps = Spec::from_bridge(spec);
    let pp = operate_with(&ps, l, vin, load, p_extra);
    let mut b = pp.b.clone();
    b.t_on = pp.t_pw;
    // An output the secondary cannot reach keeps the full bridge's duty of 0 (the bridge tab reports it).
    b.duty = if pp.b.duty > 0.0 { pp.t_pw / (2.0 * pp.half) } else { 0.0 };
    // The room left in the half period for the phase shift (negative: the output cannot be reached).
    b.dead_margin = pp.t_shift;
    // The magnetising current circulates in the shorted primary during the freewheel: the hard-switched bridge's limit on it does not apply.
    b.mag_ok = true;
    b.i_mag = pp.i_mag;
    b.i_mag_peak = 0.5 * pp.i_mag;
    b.v_dc = 0.0;
    b.i_dc = 0.0;
    b.v_block_dc = 0.0;
    b.v_block_ripple = 0.0;
    b.switch = pp.fet_lead;
    b.primary = pp.primary;
    b.secondary = pp.secondary;
    b.rectifier = pp.rectifier;
    b.i_source = pp.i_source;
    b.i_cin_rms = pp.i_cin_rms;
    b.p_in = pp.p_in;
    let w = pp.wave;
    let tr = want_trace.then(|| {
        let t = 2.0 * w.h;
        let mut tr = bridge::Trace::default();
        let eps = 1e-9 * t;
        let mut br: Vec<f64> = Vec::new();
        for half in 0..2 {
            for x in w.breaks() {
                br.push(half as f64 * w.h + x);
            }
        }
        br.push(w.h + w.t_c);
        br.sort_by(|a, b| a.total_cmp(b));
        br.dedup_by(|a, b| (*a - *b).abs() < 1e-15);
        for k in 0..2 {
            let t0 = k as f64 * t;
            for s in br.windows(2).filter(|s| s[1] - s[0] > 4.0 * eps) {
                for x in [s[0] + eps, s[1] - eps] {
                    let (sign, xf) = if x < w.h { (1.0, x) } else { (-1.0, x - w.h) };
                    tr.t.push(t0 + x);
                    let il = w.il_u(x - w.t_c);
                    tr.il1.push(il);
                    tr.il2.push(if w.doubler { w.il_u(x - w.t_c - w.h) } else { 0.0 });
                    tr.il_total.push(w.il_tot(x - w.t_c));
                    tr.ip.push(sign * w.ip(xf));
                    tr.diode.push(w.dev(x));
                }
            }
        }
        tr
    });
    b.ps = Some(Box::new(pp));
    (b, tr)
}

/// One zero-voltage transition of a leg.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zvs {
    /// The current driving the transition (A), the series inductance in the loop (H).
    pub i: f64,
    pub l: f64,
    /// Energy available ½·L·I² and needed ½·(2·C_eq)·V_in² (J).
    pub e_avail: f64,
    pub e_req: f64,
    /// Time the node needs for the full swing (s; `None` when the energy is not enough) and the swing it reaches in the dead time (V).
    pub t_tr: Option<f64>,
    pub v_swing: f64,
    /// ZVS: the swing completes within the dead time.
    pub ok: bool,
    /// Drain-source voltage left at the turn-on (V) when ZVS fails.
    pub v_ds_on: f64,
}

/// A transition of a node with `c_tot` (two Coss) through `l` from the current `i`, to the full `vin`, within `dead`.
fn transition(l: f64, c_tot: f64, i: f64, vin: f64, dead: f64) -> Zvs {
    let z0 = (l / c_tot).sqrt();
    let w = 1.0 / (l * c_tot).sqrt();
    let i = i.max(0.0);
    let e_avail = 0.5 * l * i * i;
    let e_req = 0.5 * c_tot * vin * vin;
    let t_tr = (i * z0 >= vin).then(|| (vin / (i * z0)).asin() / w);
    let v_swing = (i * z0 * (w * dead).sin()).min(vin).min(i * z0).max(0.0);
    let ok = t_tr.is_some_and(|t| t <= dead);
    Zvs { i, l, e_avail, e_req, t_tr, v_swing, ok, v_ds_on: if ok { 0.0 } else { (vin - v_swing).max(0.0) } }
}

/// One operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub vin: f64,
    pub load: f64,
    pub ccm: bool,
    /// The secondary pulse (the effective duty × T/2), the commutation, and the primary's power interval (s); half a period.
    pub t_eff: f64,
    pub t_c: f64,
    pub t_pw: f64,
    pub half: f64,
    /// Phase shift (s) = T/2 − t_pw (negative: the converter cannot reach the output: turns ratio too high or Lk too large).
    pub t_shift: f64,
    pub valid: bool,
    /// Effective duty, the duty of the power interval (phase-shift duty) and the duty loss.
    pub d_eff: f64,
    pub d_ps: f64,
    pub delta_d: f64,
    /// Magnetising current, peak to peak (A).
    pub i_mag: f64,
    /// Primary current (RMS; peak), each FET (all four have the same RMS; the average differs by leg), each rectifier diode (pair), the secondary winding.
    pub primary: Current,
    pub fet_lead: Current,
    pub fet_lag: Current,
    pub rectifier: Current,
    pub secondary: Current,
    /// Currents at the turn-offs (A): the leading leg at the end of the power interval, the lagging leg at the end of the freewheel.
    pub i_off_lead: f64,
    pub i_off_lag: f64,
    pub zvs_lead: Zvs,
    pub zvs_lag: Zvs,
    /// Source: average current and the input capacitor's RMS (A).
    pub i_source: f64,
    pub i_cin_rms: f64,
    pub i_cout_rms: f64,
    pub v_switch: f64,
    pub v_rectifier: f64,
    pub v_sec: f64,
    pub p_out: f64,
    pub p_rectifier: f64,
    pub p_extra: f64,
    pub p_in: f64,
    pub p_input: f64,
    /// The output side as the bridge model computed it (the buck unit): the inductor current, t_on = t_eff.
    pub b: bridge::Point,
    wave: Wave,
}

impl Point {
    pub fn add_input(&mut self, x: f64) {
        if x != 0.0 && self.vin > 0.0 {
            self.p_input += x;
            self.p_in += x;
            self.i_source += x / self.vin;
        }
    }
}

/// The stage with output inductance `l` at `vin` and `load`, carrying the spec's fed-back losses there.
pub fn operate(spec: &Spec, l: f64, vin: f64, load: f64) -> Point {
    let mut p = operate_with(spec, l, vin, load, spec.bridge.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(spec.bridge.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

fn pieces(f: &dyn Fn(f64) -> f64, breaks: &[f64]) -> Vec<Piece> {
    let eps = 1e-12;
    breaks
        .windows(2)
        .filter(|w| w[1] - w[0] > 4.0 * eps)
        .map(|w| {
            let (a, b) = (f(w[0] + eps), f(w[1] - eps));
            let slope = (b - a) / (w[1] - w[0] - 2.0 * eps);
            Piece(w[1] - w[0], a - slope * eps, b + slope * eps)
        })
        .collect()
}

/// The current the stage draws from the source over one period: the primary current from the start of the commutation to the end of the power interval in
/// each half (the commutation part is negative at first), zero in the freewheel.
pub(crate) fn input_trace(pp: &Point) -> Vec<[f64; 2]> {
    let w = &pp.wave;
    let mut v = Vec::new();
    for half in 0..2 {
        let t0 = half as f64 * w.h;
        v.push([t0, w.ip(0.0)]);
        if w.t_c > 0.0 {
            v.push([t0 + w.t_c, w.ip(w.t_c)]);
        }
        let end = w.t_pw.min(w.h);
        v.push([t0 + end, w.ip(end - 1e-12)]);
        v.push([t0 + end, 0.0]);
        v.push([t0 + w.h, 0.0]);
    }
    v
}

/// The shape of one half period (frame: t = 0 at the lagging leg's transition) shared by the currents and the plots.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wave {
    n: f64,
    h: f64,
    t_eff: f64,
    t_c: f64,
    t_pw: f64,
    t_fall: f64,
    valley: f64,
    peak: f64,
    slope: f64,
    i_mag: f64,
    ccm: bool,
    /// Period of the output inductor current (h for a centre tap or full-bridge rectifier, T for the current doubler, whose two inductors are half a period apart).
    period: f64,
    doubler: bool,
    /// Time constant of the circulating current in the freewheel with synchronous rectifiers (Lk over the loop resistance; `None`: diode rectifiers).
    tau: Option<f64>,
}

impl Wave {
    /// The current of the inductor that charges in this half at time τ of its period (rising from the valley for t_eff, falling after): the winding current.
    fn il_u(&self, tau: f64) -> f64 {
        let tau = tau.rem_euclid(self.period);
        if tau < self.t_eff {
            self.valley + (self.peak - self.valley) * tau / self.t_eff.max(1e-30)
        } else if tau < self.t_eff + self.t_fall {
            self.peak - self.slope * (tau - self.t_eff)
        } else {
            0.0
        }
    }

    /// The total output current at τ: the one inductor of a centre tap or full-bridge rectifier, the sum of the doubler's two (the second half a period behind).
    fn il_tot(&self, tau: f64) -> f64 {
        if self.doubler { self.il_u(tau) + self.il_u(tau - self.h) } else { self.il_u(tau) }
    }

    /// Secondary winding current in the half period's polarity: the primary current less the magnetising current, times n.
    fn iw(&self, x: f64) -> f64 {
        self.n * (self.ip(x) - self.im(x))
    }

    fn im(&self, x: f64) -> f64 {
        if x < self.t_c {
            -0.5 * self.i_mag
        } else if x < self.t_pw {
            -0.5 * self.i_mag + self.i_mag * (x - self.t_c) / self.t_eff.max(1e-30)
        } else {
            0.5 * self.i_mag
        }
    }

    /// The winding current (secondary referred, n·(i_p − i_m)) at x in the half period's polarity, after the commutation: the charging inductor's current while the secondary
    /// conducts; in the freewheel it follows the inductor behind a diode rectifier, but decays exponentially (the circulating current through Lk and the loop resistance) when
    /// synchronous rectifiers keep both devices on.
    fn g(&self, x: f64) -> f64 {
        match self.tau {
            Some(tau) if x > self.t_pw => self.il_u(self.t_eff) * (-(x - self.t_pw) / tau).exp(),
            _ => self.il_u(x - self.t_c),
        }
    }

    /// Primary current in the half period's polarity.
    fn ip(&self, x: f64) -> f64 {
        if x < self.t_c {
            let i_start = -(self.g(self.h) / self.n + 0.5 * self.i_mag);
            let i_valley = self.il_u(0.0) / self.n - 0.5 * self.i_mag;
            if self.t_c > 0.0 { i_start + (i_valley - i_start) * x / self.t_c } else { i_valley }
        } else {
            self.g(x) / self.n + self.im(x)
        }
    }

    /// Corners of the half period (the freewheel cut into steps where the synchronous rectifiers' decay is not straight).
    fn breaks(&self) -> Vec<f64> {
        let mut b = vec![0.0, self.t_c, self.t_pw.min(self.h), self.h];
        if !self.ccm {
            b.push((self.t_pw + self.t_fall).min(self.h));
        }
        if self.tau.is_some() && self.t_pw < self.h {
            const STEPS: usize = 24;
            b.extend((1..STEPS).map(|k| self.t_pw + (self.h - self.t_pw) * k as f64 / STEPS as f64));
        }
        b.sort_by(|a, b| a.total_cmp(b));
        b.dedup_by(|a, b| (*a - *b).abs() < 1e-15);
        b
    }

    /// In the freewheel, the currents of the rectifier that carried the power interval (P) and of the other one (O): a centre tap or full-bridge rectifier splits the inductor
    /// current by the winding current, (i_L ± g)/2; the doubler's P carries the other inductor plus g, its O the charging inductor less g.
    fn share(&self, x: f64) -> (f64, f64) {
        let tot = self.il_tot(x - self.t_c);
        let g = self.g(x);
        if self.doubler {
            let chg = self.il_u(x - self.t_c);
            (tot - chg + g, chg - g)
        } else {
            (0.5 * (tot + g), 0.5 * (tot - g))
        }
    }

    /// The current of one rectifier device (pair) over a period [0, 2h) from the start of the commutation of the half in which it carries the power interval: it comes up from its
    /// share in the other half's freewheel over t_c, carries the inductor current, shares in the freewheel, then falls to zero over the next commutation.
    fn dev(&self, x: f64) -> f64 {
        let (tc, h) = (self.t_c, self.h);
        if x < tc {
            let o = self.share(h).1;
            o + (self.il_tot(0.0) - o) * x / tc.max(1e-30)
        } else if x < self.t_pw {
            self.il_tot(x - tc)
        } else if x < h {
            self.share(x).0
        } else if x < h + tc {
            self.share(h).0 * (1.0 - (x - h) / tc.max(1e-30))
        } else if x < h + self.t_pw {
            0.0
        } else {
            self.share(x - h).1
        }
    }
}

pub fn operate_with(spec: &Spec, l: f64, vin: f64, load: f64, p_extra: f64) -> Point {
    let n = spec.bridge.n;
    // P11: Lk and Lm divide the primary voltage, and Lk‖Lm sits in series with the output inductor, referred to the secondary. The rectifier's reverse voltage keeps the undivided input.
    let k = spec.bridge.lm / (spec.bridge.lm + spec.lk);
    let l_series = k * spec.lk / (n * n);
    let mut b = bridge::operate_with_plain(&bridge::Spec { n: n / k, ..spec.bridge.clone() }, l + l_series, vin, load, p_extra);
    b.v_rectifier = match spec.bridge.secondary {
        Secondary::CenterTap => 2.0 * spec.bridge.v_sec(vin) - spec.bridge.vf,
        _ => spec.bridge.v_sec(vin),
    };
    let h = spec.half();
    let t = 2.0 * h;
    let unit = &b.out;
    let t_eff = unit.t_on.min(h);
    let ccm = unit.ccm;
    let (valley, peak) = if ccm { (unit.inductor.min, unit.inductor.max) } else { (0.0, unit.inductor.max) };
    let t_fall = unit.t_off.max(1e-30);
    let slope = (peak - valley) / t_fall;
    // The commutation: Lk·Δi = V_in·t_c with Δi = (valley + g(h))/n, g(h) the winding current at the end of the freewheel (the charging inductor's, falling during the commutation
    // for diode rectifiers, so the equation is solved by iteration; decayed for synchronous ones).
    let doubler = spec.bridge.secondary == Secondary::CurrentDoubler;
    let tau = spec.bridge.r_fw.map(|r| if r > 0.0 { spec.lk / r } else { f64::INFINITY });
    let i_mag = k * vin * t_eff / spec.bridge.lm;
    let mk = |t_c: f64| Wave { n, h, t_eff, t_c, t_pw: t_eff + t_c, t_fall, valley, peak, slope, i_mag, ccm, period: if doubler { t } else { h }, doubler, tau };
    let (mut t_c, mut comm_ok) = (0.0, true);
    if valley > 0.0 {
        for _ in 0..60 {
            let next = spec.lk * (valley + mk(t_c).g(h)) / (n * vin);
            let done = (next - t_c).abs() <= 1e-12 * next.abs().max(1e-12);
            t_c = next;
            if t_c > h {
                (t_c, comm_ok) = (h, false);
                break;
            }
            if done {
                break;
            }
        }
    }
    let t_pw = t_eff + t_c;
    let t_shift = h - t_pw;
    let valid = comm_ok && t_shift >= 0.0;

    let w = mk(t_c);
    let il_u = |tau: f64| w.il_u(tau);
    let ip_pieces = pieces(&|x| w.ip(x), &w.breaks());
    // Primary: AC, equal in both halves.
    let half_sum = summary(&ip_pieces, h);
    let amp = half_sum.max.max(-half_sum.min);
    let primary = Current { min: -amp, max: amp, avg: 0.0, rms: half_sum.rms };
    // FETs: each conducts one half period of the primary current; the leading leg's window starts in the previous freewheel (reverse conduction).
    let mut acc = 0.0;
    let mut acc_pw = 0.0;
    let mut t0 = 0.0;
    for p in &ip_pieces {
        let area = p.0 * (p.1 + p.2) / 2.0;
        acc += area;
        if t0 + p.0 <= t_pw + 1e-15 {
            acc_pw += area;
        }
        t0 += p.0;
    }
    let frac = 0.5; // each FET's window is half a period
    let fet_rms = (frac * half_sum.rms * half_sum.rms).sqrt();
    let fet_lag = Current { min: half_sum.min, max: half_sum.max, avg: acc / t, rms: fet_rms };
    let fet_lead = Current { min: half_sum.min.min(-half_sum.max.max(0.0)), max: half_sum.max, avg: (acc_pw - (acc - acc_pw)) / t, rms: fet_rms };
    let i_off_lead = il_u(t_eff) / n + 0.5 * i_mag;
    let i_off_lag = w.g(h) / n + 0.5 * i_mag;
    // ZVS (design note section 2).
    let c_tot = 2.0 * spec.c_eq;
    let zvs_lead = transition(spec.lk + n * n * l, c_tot, i_off_lead, vin, spec.bridge.dead_time);
    let zvs_lag = transition(spec.lk, c_tot, i_off_lag, vin, spec.bridge.dead_time);
    // The source supplies the primary current from the start of the commutation to the end of the power interval.
    let src: Vec<Piece> = ip_pieces
        .iter()
        .scan(0.0, |acc, p| {
            let start = *acc;
            *acc += p.0;
            Some((start, *p))
        })
        .map(|(start, p)| if start + p.0 <= t_pw + 1e-15 { p } else { Piece(p.0, 0.0, 0.0) })
        .collect();
    let i_source = summary(&src, h).avg;
    let i_cin_rms = rms_about(&src, h, i_source);
    // One rectifier device (pair) over the whole period: comes up over the commutation, carries the inductor current, shares the freewheel, falls over the next commutation.
    let mut db = w.breaks();
    db.extend(w.breaks().iter().map(|x| x + h));
    db.push(h + t_c);
    db.sort_by(|a, b| a.total_cmp(b));
    db.dedup_by(|a, b| (*a - *b).abs() < 1e-15);
    let rect = summary(&pieces(&|x| w.dev(x), &db), t);
    // A device that never conducts backwards: the ramps' rounding must not show as a picoampere below zero.
    let rect = Current { min: if rect.min.abs() < 1e-9 * rect.max.abs().max(1e-30) { 0.0 } else { rect.min }, ..rect };
    let drops = if spec.bridge.secondary == Secondary::FullBridgeRect { 2.0 } else { 1.0 };
    let secondary = match spec.bridge.secondary {
        Secondary::CenterTap => rect,
        Secondary::FullBridgeRect => Current { rms: rect.rms * std::f64::consts::SQRT_2, ..rect },
        // The doubler's one winding carries the charging inductor's current, alternating: the same in both halves.
        Secondary::CurrentDoubler => {
            let s = summary(&pieces(&|x| w.iw(x), &w.breaks()), h);
            let amp = s.max.max(-s.min);
            Current { min: -amp, max: amp, avg: 0.0, rms: s.rms }
        }
    };
    let io = b.out.iout * if doubler { 2.0 } else { 1.0 };
    let p_rectifier = spec.bridge.vf * drops * io;
    let p_out = spec.bridge.vout * io;
    let p_extra = b.p_extra;
    Point {
        vin,
        load,
        ccm,
        t_eff,
        t_c,
        t_pw,
        half: h,
        t_shift,
        valid,
        d_eff: t_eff / h,
        d_ps: t_pw / h,
        delta_d: t_c / h,
        i_mag,
        primary,
        fet_lead,
        fet_lag,
        rectifier: rect,
        secondary,
        i_off_lead,
        i_off_lag,
        zvs_lead,
        zvs_lag,
        i_source,
        i_cin_rms,
        i_cout_rms: b.i_cout_rms,
        v_switch: b.v_switch,
        v_rectifier: b.v_rectifier,
        v_sec: b.v_sec,
        p_out,
        p_rectifier,
        p_extra,
        p_in: p_out + p_rectifier + p_extra,
        p_input: 0.0,
        b,
        wave: w,
    }
}

/// Largest turns ratio for which the phase-shift duty (t_pw / (T/2)) stays at or below `d_ps_max` at Vin min and full load, with output inductance
/// `l` (0: the suggested one for each n). `None` if even the smallest n cannot.
pub fn suggest_n(spec: &Spec, d_ps_max: f64, l: f64) -> Option<f64> {
    let mut s = spec.clone();
    let d_at = |s: &mut Spec, n: f64| -> f64 {
        s.bridge.n = n;
        let lv = if l > 0.0 { l } else { bridge::suggest_l(&s.bridge) };
        operate_with(s, lv, s.bridge.vin_min, 1.0, 0.0).d_ps
    };
    let hi0 = spec.bridge.vin_min / (spec.bridge.vout + spec.bridge.vf).max(1e-9);
    let (mut lo, mut hi) = (0.3 * hi0, hi0);
    if d_at(&mut s, lo) > d_ps_max {
        return None;
    }
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if d_at(&mut s, mid) <= d_ps_max { lo = mid } else { hi = mid }
    }
    Some(lo)
}

/// Smallest series inductance Lk (H) for which the lagging leg's energy ½·Lk·I² reaches the needed ½·2C_eq·V_in² at `load` (fraction of full load) at the
/// highest input; `margin` ≥ 1 multiplies the energy. Its current is the lagging-leg turn-off current at that point (which itself depends on Lk through t_c,
/// iterated). `None` if no Lk reaches it (no current).
pub fn suggest_lk(spec: &Spec, load: f64, margin: f64) -> Option<f64> {
    let mut s = spec.clone();
    let l = bridge::suggest_l(&s.bridge);
    let mut lk = s.lk.max(1e-7);
    for _ in 0..40 {
        s.lk = lk;
        let p = operate_with(&s, l, s.bridge.vin_max, load, 0.0);
        if p.i_off_lag <= 0.0 {
            return None;
        }
        let want = margin * s.c_eq * s.bridge.vin_max * s.bridge.vin_max * 2.0 / (p.i_off_lag * p.i_off_lag);
        if (want / lk - 1.0).abs() < 1e-6 {
            return Some(want);
        }
        lk = 0.5 * (lk + want);
    }
    Some(lk)
}

/// [`suggest_lk`] limited so that the duty loss (share of the half period spent reversing the primary current) stays at or below `dd_max` at Vin min and full load.
pub fn suggest_lk_capped(spec: &Spec, load: f64, margin: f64, dd_max: f64) -> Option<f64> {
    let want = suggest_lk(spec, load, margin)?;
    let l = bridge::suggest_l(&spec.bridge);
    let mut s = spec.clone();
    s.lk = want;
    if operate_with(&s, l, spec.bridge.vin_min, 1.0, 0.0).delta_d <= dd_max {
        return Some(want);
    }
    // The duty loss grows with Lk: bisect.
    let (mut lo, mut hi) = (1e-9, want);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        s.lk = mid;
        if operate_with(&s, l, spec.bridge.vin_min, 1.0, 0.0).delta_d <= dd_max { lo = mid } else { hi = mid }
    }
    Some(lo)
}

/// The largest magnetising inductance (H, not above the spec's) at which the lagging leg's energy ½·Lk·I² reaches `margin` times what the transition needs at `load`
/// (fraction of full load) at the highest input: the magnetising current adds to the lagging leg's turn-off current. `None` if even a hundredth of it is not enough.
pub fn suggest_lm_for_zvs(spec: &Spec, load: f64, margin: f64) -> Option<f64> {
    let l = bridge::suggest_l(&spec.bridge);
    let s = spec.clone();
    let enough = |s: &Spec, lm: f64| -> bool {
        let mut t = s.clone();
        t.bridge.lm = lm;
        let p = operate_with(&t, l, t.bridge.vin_max, load, 0.0);
        p.valid && p.zvs_lag.e_avail >= margin * p.zvs_lag.e_req
    };
    let top = spec.bridge.lm;
    if enough(&s, top) {
        return Some(top);
    }
    // Downwards from the top: at the far end Lm takes so much of the primary voltage (P11) that the output is out of reach, so that end says nothing.
    let (mut lo, mut hi) = (top, top);
    loop {
        hi = lo;
        lo *= 0.8;
        if lo < top / 100.0 {
            return None;
        }
        if enough(&s, lo) {
            break;
        }
    }
    for _ in 0..50 {
        let mid = (lo * hi).sqrt();
        if enough(&s, mid) { lo = mid } else { hi = mid }
    }
    Some(lo)
}

/// The lowest load (fraction of full load) down to which the leading and lagging legs keep ZVS at `vin`: (leading, lagging); 1.0 when even full load
/// does not, 0.0 when the whole range does.
pub fn min_zvs_load(spec: &Spec, l: f64, vin: f64) -> (f64, f64) {
    let mut res = (0.0, 0.0);
    for (k, leg) in [|p: &Point| p.zvs_lead.ok, |p: &Point| p.zvs_lag.ok].iter().enumerate() {
        let mut lo = 1.0;
        let mut load = 1.0;
        let mut ok_all = true;
        while load >= 0.02 {
            let p = operate_with(spec, l, vin, load, 0.0);
            if !leg(&p) {
                ok_all = false;
                break;
            }
            lo = load;
            load *= 0.97;
        }
        let v = if ok_all { 0.0 } else if lo == 1.0 { 1.0 } else { lo };
        if k == 0 { res.0 = v } else { res.1 = v }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(sec: Secondary) -> Spec {
        Spec::starter(sec)
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
    }

    /// The commutation: Lk·Δi = V_in·t_c with Δi the reversal of the primary current, and ΔD = 2·t_c/T near the textbook 4·Lk·I_o/(n·V_in·T).
    #[test]
    fn commutation_time() {
        let s = spec(Secondary::CenterTap);
        let l = bridge::suggest_l(&s.bridge);
        let p = operate(&s, l, s.bridge.vin_min, 1.0);
        assert!(p.valid && p.ccm);
        // Reversal from the model's primary waveform: first piece of the half period.
        let n = s.bridge.n;
        let valley = p.b.out.inductor.min;
        let slope = (p.b.out.inductor.max - valley) / p.b.out.t_off;
        let di = (2.0 * valley + slope * p.t_c) / n;
        assert!(close(s.lk * di, p.vin * p.t_c, 1e-9), "{} vs {}", s.lk * di, p.vin * p.t_c);
        let textbook = 4.0 * s.lk * s.bridge.iout / (n * p.vin) * s.bridge.fsw;
        assert!(close(p.delta_d, textbook, 0.08), "{} vs textbook {textbook}", p.delta_d);
        assert!(close(p.t_pw, p.t_eff + p.t_c, 1e-12));
        assert!(p.t_shift > 0.0 && p.d_ps < 1.0);
    }

    /// Energy balance: the source delivers the output plus the rectifier drops (the energy in Lk and Lm returns each period), CCM, several points, both rectifiers.
    /// Within 1 %: the unit takes the freewheel as a zero-voltage fall of the inductor, while the leakage energy released then raises the secondary voltage a little
    /// (L_k·s/n² of a few tenths of a volt), which the model leaves out (design note, P2).
    #[test]
    fn energy_balance() {
        for sec in [Secondary::CenterTap, Secondary::FullBridgeRect, Secondary::CurrentDoubler] {
            let s = spec(sec);
            let l = bridge::suggest_l(&s.bridge);
            for vin in [s.bridge.vin_min, s.bridge.vin_max] {
                for load in [1.0, 0.7, 0.4] {
                    let p = operate(&s, l, vin, load);
                    assert!(p.valid && p.ccm, "{sec:?} {vin} {load}");
                    let pin = vin * p.i_source;
                    assert!((pin / p.p_in - 1.0).abs() < 1e-2, "{sec:?} {vin} V {load}: source {pin} vs {}", p.p_in);
                }
            }
        }
    }

    /// The two rectifier halves carry the load; the primary current has no DC; each FET carries a half period (RMS² = half the half-period mean).
    #[test]
    fn currents() {
        let s = spec(Secondary::CenterTap);
        let l = bridge::suggest_l(&s.bridge);
        let p = operate(&s, l, s.bridge.vin_min, 1.0);
        assert!(close(2.0 * p.rectifier.avg, s.bridge.iout, 1e-6), "{}", 2.0 * p.rectifier.avg);
        assert_eq!(p.primary.avg, 0.0);
        assert!(close(p.fet_lead.rms, p.fet_lag.rms, 1e-12));
        assert!(close(p.fet_lead.rms * 2f64.sqrt(), p.primary.rms, 1e-9));
        // The primary peak is the reflected inductor peak plus half the magnetising current.
        let want = p.b.out.inductor.max / s.bridge.n + 0.5 * p.i_mag;
        assert!(p.primary.max >= want * 0.999, "{} vs {want}", p.primary.max);
    }

    /// The lagging leg is the one that loses ZVS at light load; the leading leg keeps it much lower; a bigger Lk buys range at the cost of duty.
    #[test]
    fn zvs_ranges() {
        let s = spec(Secondary::CenterTap);
        let l = bridge::suggest_l(&s.bridge);
        let (lead, lag) = min_zvs_load(&s, l, s.bridge.vin_max);
        assert!(lead <= lag, "lead {lead} lag {lag}");
        let full = operate(&s, l, s.bridge.vin_max, 1.0);
        assert!(full.zvs_lead.ok && full.zvs_lag.ok, "{:?}", full.zvs_lag);
        let weak = Spec { lk: s.lk * 0.1, ..s.clone() };
        let (_, lag_weak) = min_zvs_load(&weak, l, s.bridge.vin_max);
        assert!(lag_weak > lag, "{lag_weak} vs {lag}");
        let strong = Spec { lk: s.lk * 3.0, ..s.clone() };
        let (_, lag_strong) = min_zvs_load(&strong, l, s.bridge.vin_max);
        assert!(lag_strong < lag, "{lag_strong} vs {lag}");
        assert!(operate(&strong, l, s.bridge.vin_min, 1.0).delta_d > full.delta_d);
    }

    /// The suggestions: the largest n that keeps the phase-shift duty at the limit, and the Lk that gives the lagging leg its energy at the chosen load.
    #[test]
    fn suggestions() {
        let mut s = spec(Secondary::CenterTap);
        let n = suggest_n(&s, 0.9, 0.0).unwrap();
        s.bridge.n = n;
        let l = bridge::suggest_l(&s.bridge);
        let p = operate(&s, l, s.bridge.vin_min, 1.0);
        assert!((p.d_ps - 0.9).abs() < 1e-6, "{}", p.d_ps);
        let lk = suggest_lk(&s, 0.5, 1.0).unwrap();
        s.lk = lk;
        let q = operate(&s, l, s.bridge.vin_max, 0.5);
        assert!(close(q.zvs_lag.e_avail, q.zvs_lag.e_req, 1e-3), "{} vs {}", q.zvs_lag.e_avail, q.zvs_lag.e_req);
    }


    /// Current doubler: the two inductors carry the load between them, each diode (pair) carries the sum of both for a half period, the winding carries one inductor's current
    /// alternating; the primary current equals the centre-tapped stage's at the same output (the doubler's turns ratio is half) and the commutation is similar.
    #[test]
    fn current_doubler() {
        let mut d = spec(Secondary::CurrentDoubler);
        let c = spec(Secondary::CenterTap);
        d.lk = c.lk;
        let ld = bridge::suggest_l(&d.bridge);
        let lc = bridge::suggest_l(&c.bridge);
        let pd = operate(&d, ld, d.bridge.vin_min, 1.0);
        let pc = operate(&c, lc, c.bridge.vin_min, 1.0);
        assert!(pd.valid && pd.ccm);
        assert!(close(2.0 * pd.rectifier.avg, d.bridge.iout, 2e-3), "{}", 2.0 * pd.rectifier.avg);
        assert!(close(pd.secondary.max, pd.b.out.inductor.max, 1e-6), "winding peak is the charging inductor's: {} {}", pd.secondary.max, pd.b.out.inductor.max);
        assert!((d.bridge.n / c.bridge.n - 0.5).abs() < 0.02, "n {} vs {}", d.bridge.n, c.bridge.n);
        assert!((pd.primary.rms / pc.primary.rms - 1.0).abs() < 0.05, "primary rms {} vs {}", pd.primary.rms, pc.primary.rms);
        assert!((pd.t_c / pc.t_c - 1.0).abs() < 0.15, "commutation {} vs {}", pd.t_c, pc.t_c);
        // Both legs: the lagging leg with Lk only, the leading with Lk + n²·L of ONE inductor.
        assert!(close(pd.zvs_lead.l, d.lk + d.bridge.n * d.bridge.n * ld, 1e-12));
        assert!(close(pd.zvs_lag.l, d.lk, 1e-12));
    }

    /// Synchronous rectifiers keep both devices on in the freewheel: the winding current decays through the loop resistance, so the primary current falls below the
    /// diode stage's, the other device takes a share, and the load still splits evenly (centre tap, doubler); a loop resistance of 0 holds the winding current.
    #[test]
    fn synchronous_rectifiers_share_the_freewheel() {
        for sec in [Secondary::CenterTap, Secondary::FullBridgeRect, Secondary::CurrentDoubler] {
            let diode = spec(sec);
            let l = bridge::suggest_l(&diode.bridge);
            let pd = operate(&diode, l, diode.bridge.vin_min, 1.0);
            let mut sync = diode.clone();
            // A decay time constant of half the freewheel (Lk/R), faster than the inductor current falls.
            sync.bridge.r_fw = Some(diode.lk / (0.5 * (pd.half - pd.t_pw)));
            let ps = operate(&sync, l, sync.bridge.vin_min, 1.0);
            assert!(ps.valid && ps.ccm, "{sec:?}");
            assert!(ps.primary.rms < pd.primary.rms, "{sec:?}: {} vs {}", ps.primary.rms, pd.primary.rms);
            assert!(ps.rectifier.rms <= pd.rectifier.rms + 1e-9, "{sec:?}");
            assert!(close(2.0 * ps.rectifier.avg, sync.bridge.iout, 2e-3), "{sec:?}: avg {}", ps.rectifier.avg);
            // The leading leg's turn-off current is the power interval's end: unchanged; the lagging leg's falls with the decayed winding current.
            assert!(close(ps.i_off_lead, pd.i_off_lead, 1e-9), "{sec:?}");
            assert!(ps.i_off_lag < pd.i_off_lag, "{sec:?}: {} vs {}", ps.i_off_lag, pd.i_off_lag);
            // No loop resistance: the winding current holds, the primary current is not below the diode stage's decaying one.
            let mut hold = diode.clone();
            hold.bridge.r_fw = Some(0.0);
            let phd = operate(&hold, l, hold.bridge.vin_min, 1.0);
            assert!(phd.primary.rms >= pd.primary.rms - 1e-9, "{sec:?}");
        }
    }

    /// P11: with a magnetising inductance only nine times Lk the secondary sees nine tenths of V_in/n, and Lk‖Lm referred to the secondary adds to the output inductor. By hand,
    /// from the inductor's volt-seconds, in CCM and DCM. (LTspice on such a design: 43.7 V against 48 V without this, 47.9 V with it: `design/hardening.md`.)
    #[test]
    fn lk_and_lm_divide_the_primary_voltage() {
        let mut s = spec(Secondary::CenterTap);
        let l = bridge::suggest_l(&s.bridge);
        s.bridge.n *= 0.8;
        s.bridge.lm = 9.0 * s.lk;
        let (n, vin, vo, vf) = (s.bridge.n, s.bridge.vin_max, s.bridge.vout, s.bridge.vf);
        let l_s = 0.9 * s.lk / (n * n);
        let (a, b) = (0.9 * vin / n - vf - vo, vo + vf);
        let p = operate(&s, l, vin, 1.0);
        assert!(p.valid && p.ccm);
        let o = &p.b.out;
        assert!(close(a * o.t_on, b * o.t_off, 1e-6), "{} {}", a * o.t_on, b * o.t_off);
        assert!(close(o.inductor.max - o.inductor.min, a * o.t_on / (l + l_s), 1e-6));
        // Light load, DCM: the peak still rises at a/(L + L_s), and the charge is the load's.
        let d = operate(&s, l, vin, 0.01);
        assert!(!d.ccm);
        assert!(close(d.b.out.inductor.max, a * d.t_eff / (l + l_s), 1e-6));
        // The rectifier's rating keeps the undivided voltage; the bridge-family helpers agree with the model's divided one.
        assert!(close(p.v_rectifier, 2.0 * vin / n - vf, 1e-9));
        let fam = s.clone().into_bridge();
        assert!(close(fam.unit_vin(vin), 0.9 * vin / n - vf, 1e-9));
        assert!(close(fam.vin_for_unit(fam.unit_vin(vin)), vin, 1e-9));
    }

    /// Bridge-family spec and stage agree on the point, and the Lm search finds its answer though the far end of its range cannot reach the output.
    #[test]
    fn lm_for_zvs_walks_down_from_the_top() {
        let mut s = spec(Secondary::CenterTap);
        s.bridge.lm *= 3.0;
        s.lk *= 0.5;
        let lm = suggest_lm_for_zvs(&s, 0.4, 1.3).expect("an Lm that gives the energy");
        assert!(lm < s.bridge.lm);
        let l = bridge::suggest_l(&s.bridge);
        s.bridge.lm = lm;
        let p = operate(&s, l, s.bridge.vin_max, 0.4);
        assert!(p.valid && p.zvs_lag.e_avail >= 1.3 * p.zvs_lag.e_req * (1.0 - 1e-6));
    }
}
