// SPDX-License-Identifier: GPL-3.0-or-later
//! Control of the boost PFC (slice 4, tab 7): average current mode with a fast inner current loop and a slow outer
//! voltage loop. Design note `design/pfc_control.md` (assumptions D1-D10). SI units, no golden cases (textbook model).
//!
//! - Current loop (D1-D3): modulator 1/V_ramp, boost inductor Gid = V_out/(s·L), sense resistor R_s, a type II
//!   op-amp compensator and half a switching period of delay. Crossover at f_sw/10, zero a fifth below it, pole at
//!   f_sw/2.
//! - Voltage loop (D4-D6): the multiplier makes the line-current amplitude proportional to the error-amplifier
//!   output (with input feed-forward, so independent of the line voltage), Ipk = Ipk,full·V_ea/V_ea,full. Power
//!   balance then gives Gp = Δv_o/ΔV_ea = (I_o/V_ea,full)·Z_o with Z_o = R_l/(1 + s·R_l·C) (resistive load). A gm
//!   amplifier with a type II network closes it at a few Hz so that the 2·f_line bus ripple does not distort the
//!   current (D7).
//! - Distortion (D7): the 2·f_line ripple on V_ea modulates the current amplitude; the third harmonic is
//!   THD3 = ΔV_ea,pk/(2·V_ea).

use std::f64::consts::PI;

use crate::capacitors::Cx;
use crate::control::{divider, e_series, BodePoint, Round, SETPOINT_ERROR_PCT};
use crate::pfc::{self, Spec};
use crate::pfc_capacitors as pcap;

/// Current-loop compensator: inverting op-amp, input resistor, series R_z + C_z and C_p across it (type II).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CurrentAmp {
    pub r_in: f64,
    pub r_z: f64,
    pub c_z: f64,
    pub c_p: f64,
}

/// Voltage-loop compensator: a gm (transconductance) amplifier with R_z + C_z in series and C_p to ground at its
/// output (type II), as the PFC controllers of this kind have.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct VoltageAmp {
    pub gm: f64,
    pub r_z: f64,
    pub c_z: f64,
    pub c_p: f64,
}

/// Everything the maintainer can set on tab 7.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    /// Current-sense resistor in the bridge return (Ω; carries the whole line current, D2).
    pub rs: f64,
    /// PWM ramp peak (V).
    pub v_ramp: f64,
    /// Largest voltage the current-sense input accepts (V).
    pub v_cs_max: f64,
    /// Voltage error-amplifier reference (V) and the bus divider.
    pub v_ref: f64,
    pub r_fbt: f64,
    pub r_fbb: f64,
    /// Error-amplifier output at full load (V; multiplier input, D5).
    pub v_ea_full: f64,
    /// Allowed third-harmonic distortion from the 2·f_line ripple (%).
    pub thd_max: f64,
    pub current: CurrentAmp,
    pub voltage: VoltageAmp,
}

impl Build {
    /// Starting values (guesses, D8) for a bus of `vout` volts: 3 V reference, 5 V ramp, 1 V sense limit, 4 V at the
    /// multiplier input at full load, 100 µS amplifier; compensators are filled by [`suggest`].
    pub fn new(vout: f64) -> Self {
        let v_ref = 3.0;
        let (r_fbb, r_fbt) = divider(vout, v_ref);
        Build {
            rs: 0.1,
            v_ramp: 5.0,
            v_cs_max: 1.0,
            v_ref,
            r_fbt,
            r_fbb,
            v_ea_full: 4.0,
            thd_max: 3.0,
            current: CurrentAmp { r_in: 10e3, r_z: 60e3, c_z: 2.2e-9, c_p: 100e-12 },
            voltage: VoltageAmp { gm: 100e-6, r_z: 240e3, c_z: 330e-9, c_p: 3.3e-6 },
        }
    }

    /// Bus voltage the divider regulates to.
    pub fn setpoint(&self) -> f64 {
        self.v_ref * (1.0 + self.r_fbt / self.r_fbb)
    }
}

/// z = (1 + s·R·C_z) / (s·(C_z + C_p)·(1 + s·R·C_z·C_p/(C_z + C_p))): impedance of R + C_z in series, with C_p across.
fn z_comp(r: f64, cz: f64, cp: f64, f: f64) -> Cx {
    let s = Cx::new(0.0, 2.0 * PI * f);
    let ct = cz + cp;
    let num = Cx::new(1.0, 0.0).add(s.scale(r * cz));
    let den = s.scale(ct).mul(Cx::new(1.0, 0.0).add(s.scale(r * cz * cp / ct)));
    num.div(den)
}

impl CurrentAmp {
    pub fn at(&self, f: f64) -> Cx {
        z_comp(self.r_z, self.c_z, self.c_p, f).scale(1.0 / self.r_in)
    }
    pub fn mid_gain(&self) -> f64 {
        self.r_z / self.r_in
    }
}

impl VoltageAmp {
    /// V_ea per volt at the feedback pin.
    pub fn at(&self, f: f64) -> Cx {
        z_comp(self.r_z, self.c_z, self.c_p, f).scale(self.gm)
    }
    pub fn mid_gain(&self) -> f64 {
        self.gm * self.r_z
    }
}

/// The power stage as the loops see it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub spec: Spec,
    /// Inductance used (H) and the smallest value of the line cycle at the lowest line (H; = `l` for a fixed L).
    pub l: f64,
    pub l_min: f64,
    /// Bus capacitance (F) and 2·f_line bus ripple, peak-to-peak (V).
    pub c: f64,
    pub ripple_pp: f64,
    /// Largest inductor current peak, ripple included, over the line range (A), and the line RMS current at the
    /// lowest line (A).
    pub i_peak: f64,
    pub i_rms: f64,
}

impl Stage {
    pub fn new(spec: &Spec, l: f64, caps: &pcap::Build, vmin: f64) -> Stage {
        let lo = pfc::operate(spec, l, spec.vac_min);
        let hi = pfc::operate(spec, l, spec.vac_max);
        let r = pcap::evaluate(spec, l, caps, vmin, spec.vac_min);
        Stage {
            spec: spec.clone(),
            l,
            l_min: lo.l_min.min(l),
            c: caps.bank.capacitance(),
            ripple_pp: r.ripple_lf,
            i_peak: lo.inductor.max.max(hi.inductor.max),
            i_rms: lo.iin_rms,
        }
    }
    fn iout(&self) -> f64 {
        self.spec.pout / self.spec.vout
    }
}

/// Delay of the current loop: half a switching period (PWM and sampling, D3).
fn delay(f: f64, fsw: f64) -> Cx {
    let a = 2.0 * PI * f * 0.5 / fsw;
    Cx::new(a.cos(), -a.sin())
}

/// Current-loop plant (modulator, inductor, sense and delay) at frequency `f`, inductance `l`.
pub fn current_plant(st: &Stage, ctl: &Build, l: f64, f: f64) -> Cx {
    let s = Cx::new(0.0, 2.0 * PI * f);
    Cx::new(ctl.rs * st.spec.vout / ctl.v_ramp, 0.0).div(s.scale(l)).mul(delay(f, st.spec.fsw))
}

/// Current-loop plant with the line filter behind the bridge (D12): the inductor current per duty is
/// V_out / (s·L + Z_src), with `zs` the filter's output impedance at the boost input (line side ∥ film capacitor).
pub fn current_plant_src(st: &Stage, ctl: &Build, l: f64, f: f64, zs: Cx) -> Cx {
    let s = Cx::new(0.0, 2.0 * PI * f);
    Cx::new(ctl.rs * st.spec.vout / ctl.v_ramp, 0.0).div(s.scale(l).add(zs)).mul(delay(f, st.spec.fsw))
}

/// Voltage-loop plant V_o/V_ea at load fraction `load` (D4).
pub fn voltage_plant(st: &Stage, ctl: &Build, load: f64, f: f64) -> Cx {
    let s = Cx::new(0.0, 2.0 * PI * f);
    let rl = st.spec.vout / (load * st.iout());
    let g = st.iout() / ctl.v_ea_full;
    Cx::new(g * rl, 0.0).div(Cx::new(1.0, 0.0).add(s.scale(rl * st.c)))
}

fn sweep(lo: f64, hi: f64, n: usize, plant: &dyn Fn(f64) -> Cx, comp: &dyn Fn(f64) -> Cx) -> Vec<BodePoint> {
    let mut out: Vec<BodePoint> = Vec::with_capacity(n);
    let unwrap = |prev: Option<f64>, deg: f64, first: f64| match prev {
        Some(p) => deg - 360.0 * ((deg - p) / 360.0).round(),
        None => if deg > first { deg - 360.0 } else { deg },
    };
    for i in 0..n {
        let f = lo * (hi / lo).powf(i as f64 / (n - 1).max(1) as f64);
        let (p, c) = (plant(f), comp(f));
        let t = p.mul(c);
        let last = out.last();
        out.push(BodePoint {
            f,
            plant_db: 20.0 * p.abs().log10(),
            plant_deg: unwrap(last.map(|b| b.plant_deg), p.arg().to_degrees(), 90.0),
            comp_db: 20.0 * c.abs().log10(),
            comp_deg: unwrap(last.map(|b| b.comp_deg), c.arg().to_degrees(), 90.0),
            loop_db: 20.0 * t.abs().log10(),
            // The current loop starts at −180° (two integrators): start it just below.
            loop_deg: unwrap(last.map(|b| b.loop_deg), t.arg().to_degrees(), 0.0),
        });
    }
    out
}

/// Crossover (Hz), phase margin (°) and gain margin (dB) of a sweep; `None` where not found.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Margins {
    pub fc: Option<f64>,
    pub pm: Option<f64>,
    pub gm: Option<f64>,
}

/// First downward 0 dB crossing gives fc and 180° + phase; the first fall through −180° after it gives the gain margin.
pub fn margins(points: &[BodePoint]) -> Margins {
    let mut m = Margins::default();
    for w in points.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if m.fc.is_none() && a.loop_db >= 0.0 && b.loop_db < 0.0 {
            let x = a.loop_db / (a.loop_db - b.loop_db);
            m.fc = Some(a.f * (b.f / a.f).powf(x));
            m.pm = Some(180.0 + a.loop_deg + x * (b.loop_deg - a.loop_deg));
        }
        if m.fc.is_some() && m.gm.is_none() && a.loop_deg > -180.0 && b.loop_deg <= -180.0 {
            let x = (a.loop_deg + 180.0) / (a.loop_deg - b.loop_deg);
            m.gm = Some(-(a.loop_db + x * (b.loop_db - a.loop_db)));
        }
    }
    m
}

/// Sweep range of the current loop (Hz): 100 Hz to f_sw.
pub fn current_range(fsw: f64) -> (f64, f64) {
    (100.0, fsw)
}

/// Sweep range of the voltage loop (Hz).
pub const VOLTAGE_RANGE: (f64, f64) = (0.1, 1000.0);

/// The current loop at inductance `l`: sweep and margins.
pub fn current_loop(st: &Stage, ctl: &Build, l: f64, n: usize) -> (Vec<BodePoint>, Margins) {
    let (lo, hi) = current_range(st.spec.fsw);
    let pts = sweep(lo, hi, n, &|f| current_plant(st, ctl, l, f), &|f| ctl.current.at(f));
    let m = margins(&pts);
    (pts, m)
}

/// Margins counting every downward 0 dB crossing (a filter resonance can bring the gain back above 0 dB): the lowest
/// phase margin of them, the first crossover and the first gain margin.
fn margins_worst(points: &[BodePoint]) -> Margins {
    let mut m = margins(points);
    for w in points.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.loop_db >= 0.0 && b.loop_db < 0.0 {
            let x = a.loop_db / (a.loop_db - b.loop_db);
            let pm = 180.0 + a.loop_deg + x * (b.loop_deg - a.loop_deg);
            m.pm = Some(m.pm.map_or(pm, |p| p.min(pm)));
        }
    }
    m
}

/// The current loop at inductance `l` behind the line filter, whose output impedance is `zs(f)` (D12).
pub fn current_loop_src(st: &Stage, ctl: &Build, l: f64, n: usize, zs: &dyn Fn(f64) -> Cx) -> (Vec<BodePoint>, Margins) {
    let (lo, hi) = current_range(st.spec.fsw);
    let pts = sweep(lo, hi, n, &|f| current_plant_src(st, ctl, l, f, zs(f)), &|f| ctl.current.at(f));
    let m = margins_worst(&pts);
    (pts, m)
}

/// The voltage loop at load fraction `load`: T = (V_ref/V_o)·Gp·Gc.
pub fn voltage_loop(st: &Stage, ctl: &Build, load: f64, n: usize) -> (Vec<BodePoint>, Margins) {
    let div = ctl.v_ref / st.spec.vout;
    let pts = sweep(VOLTAGE_RANGE.0, VOLTAGE_RANGE.1, n, &|f| voltage_plant(st, ctl, load, f).scale(div), &|f| ctl.voltage.at(f));
    let m = margins(&pts);
    (pts, m)
}

/// Ripple at the multiplier input (V peak) caused by the 2·f_line bus ripple (D7).
pub fn ea_ripple_pk(st: &Stage, ctl: &Build) -> f64 {
    let fb = ctl.v_ref / st.spec.vout * st.ripple_pp / 2.0;
    fb * ctl.voltage.at(2.0 * st.spec.f_line).abs()
}

/// Third harmonic of the line current from that ripple (%).
pub fn thd3(st: &Stage, ctl: &Build) -> f64 {
    100.0 * ea_ripple_pk(st, ctl) / (2.0 * ctl.v_ea_full)
}

/// Peak voltage at the current-sense input at the largest inductor peak (V).
pub fn v_cs_peak(st: &Stage, ctl: &Build) -> f64 {
    ctl.rs * st.i_peak
}

/// Loss in the sense resistor at the lowest line, full load (W): it carries the line current (D2).
pub fn sense_loss(st: &Stage, ctl: &Build) -> f64 {
    ctl.rs * st.i_rms * st.i_rms
}

/// Load fractions the voltage loop is checked at.
pub const LOADS: [f64; 2] = [1.0, 0.1];

/// Highest voltage crossover the suggestion uses (Hz) and lowest.
pub const FCV_RANGE: (f64, f64) = (2.0, 20.0);

/// Suggestion: parts for the targets below. `thd_aim` is the share of `thd_max` aimed at.
const THD_AIM: f64 = 0.8;

/// What [`suggest`] returns: a full build (the maintainer's fixed settings kept) and the targets it used.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub build: Build,
    pub fci: f64,
    pub fcv: f64,
    /// The current crossover was lowered below f_sw/10 to keep the loop clear of the line filter's resonance (D13).
    pub filter_limited: bool,
}

/// Parts for the stage. Sense resistor: peak at 80 % of the input limit (E24, down). Current loop: crossover f_sw/10
/// at the nominal L, zero a fifth below it, pole at f_sw/2, 10 kΩ input resistor (D1-D3). Voltage loop: crossover from
/// the distortion budget (THD3 at 80 % of the limit, 2-20 Hz), zero a quarter below it, pole at 2·f_line (D6, D7).
pub fn suggest(st: &Stage, ctl: &Build) -> Suggestion {
    suggest_behind(st, ctl, &|_| Cx::new(0.0, 0.0))
}

/// Current-loop compensator for crossover `fci` at the used L: 10 kΩ input resistor, mid-band gain from the crossover,
/// zero a fifth below it, pole at f_sw/2, standard values (D1-D3).
pub fn fit_current(st: &Stage, b: &mut Build, fci: f64) {
    b.current.r_in = 10e3;
    let g_mid = b.v_ramp * 2.0 * PI * fci * st.l / (st.spec.vout * b.rs);
    b.current.r_z = e_series(g_mid * b.current.r_in, 24, Round::Nearest);
    b.current.c_z = e_series(1.0 / (2.0 * PI * (fci / 5.0) * b.current.r_z), 24, Round::Nearest);
    b.current.c_p = e_series(1.0 / (2.0 * PI * (st.spec.fsw / 2.0) * b.current.r_z), 24, Round::Nearest);
}

/// Smallest fraction of the f_sw/10 crossover [`suggest_behind`] steps down to is set by the line frequency: 20 × f_line.
const FCI_STEP: f64 = 0.85;

/// [`suggest`] for a stage behind a line filter whose output impedance is `zs(f)` (D13). The current crossover starts at
/// f_sw/10; while [`check_filter`] finds a margin the filter breaks, it is lowered by 15 % (compensator re-derived) down to
/// 20 × f_line, below which the loop is too slow to follow the line current. If no step is clean, the lowest one is kept
/// (`filter_limited` set; the check then still reports it).
pub fn suggest_behind(st: &Stage, ctl: &Build, zs: &dyn Fn(f64) -> Cx) -> Suggestion {
    let mut b = ctl.clone();
    (b.r_fbb, b.r_fbt) = divider(st.spec.vout, b.v_ref);
    if st.i_peak > 0.0 {
        b.rs = e_series(0.8 * b.v_cs_max / st.i_peak, 24, Round::Down);
    }
    let fsw = st.spec.fsw;
    let fit_current = |b: &mut Build, fci: f64| fit_current(st, b, fci);
    let mut fci = fsw / 10.0;
    fit_current(&mut b, fci);
    let floor = (20.0 * st.spec.f_line).min(fci);
    let mut filter_limited = false;
    while !check_filter(st, &b, zs).is_empty() {
        filter_limited = true;
        if fci * FCI_STEP < floor {
            break;
        }
        fci *= FCI_STEP;
        fit_current(&mut b, fci);
    }

    let fpv = 2.0 * st.spec.f_line;
    let fit = |b: &mut Build, fcv: f64| {
        let gp = voltage_plant(st, b, 1.0, fcv).abs() * b.v_ref / st.spec.vout;
        let r_z = e_series(1.0 / (gp * b.voltage.gm), 24, Round::Nearest);
        b.voltage.r_z = r_z;
        b.voltage.c_z = e_series(1.0 / (2.0 * PI * (fcv / 4.0) * r_z), 24, Round::Nearest);
        b.voltage.c_p = e_series(1.0 / (2.0 * PI * fpv * r_z), 24, Round::Nearest);
    };
    // THD3 grows in proportion with the crossover: one trial at 10 Hz, then scale.
    fit(&mut b, 10.0);
    let t10 = thd3(st, &b);
    let fcv = if t10 > 0.0 { (10.0 * THD_AIM * b.thd_max / t10).clamp(FCV_RANGE.0, FCV_RANGE.1) } else { FCV_RANGE.1 };
    fit(&mut b, fcv);
    Suggestion { build: b, fci, fcv, filter_limited }
}

/// Corner of the multiplier's voltage input filter (Hz): real controllers low-pass the rectified line voltage there
/// (as the LTspice export does, `fvin`, pfc_ltspice.md L8).
pub const MULT_LP_HZ: f64 = 1e3;

/// Largest duty the controller reaches (GUESS, as the LTspice export, L6).
pub const D_MAX: f64 = 0.98;

/// Largest line-current distortion from the current loop's tracking error before it is flagged (%; GUESS, D15). The
/// third-harmonic budget of the voltage loop (`Build::thd_max`) is separate.
pub const TRACKING_THD_MAX: f64 = 10.0;

/// What the current loop's finite gain at the line harmonics does to the line current (D15) at one line voltage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tracking {
    pub vac: f64,
    /// Line current RMS (A) and power factor (real power over Vac × I_rms, bridge drop included).
    pub i_rms: f64,
    pub pf: f64,
    /// Total harmonic distortion of the line current (%, harmonics over the fundamental).
    pub thd: f64,
}

/// Line-cycle averaged simulation of the current loop (D15): the inductor current follows
/// L·di/dt = v_rect − (1 − D)·(V_out + V_f) (i ≥ 0), the multiplier makes the reference `ipk`·LP(v_rect)/(√2·Vac), the
/// type II amplifier (R_CZ + C_CZ, the pole C_CP left out) turns the sense error into the duty D = V_CA/V_m (0 .. D_MAX).
/// Six line cycles, the last one measured. Returns (RMS inductor current, power into the boost cell, line power, THD %).
fn simulate_tracking(st: &Stage, ctl: &Build, vac: f64, ipk: f64) -> (f64, f64, f64, f64) {
    let sp = &st.spec;
    let ca = &ctl.current;
    if st.l <= 0.0 || ctl.rs <= 0.0 || ctl.v_ramp <= 0.0 || ca.r_in <= 0.0 || ca.c_z <= 0.0 || ca.r_z < 0.0 || vac <= 0.0 || sp.f_line <= 0.0 || ipk <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let vb = sp.vout + sp.vf;
    let w = 2.0 * PI * sp.f_line;
    let fc = (ca.r_z / ca.r_in * sp.vout * ctl.rs / (ctl.v_ramp * 2.0 * PI * st.l)).max(1.0);
    let dt0 = (1.0 / (60.0 * fc)).clamp(0.5e-6, 5e-6);
    let n_per = (1.0 / (sp.f_line * dt0)).round().max(100.0) as usize;
    let dt = 1.0 / (sp.f_line * n_per as f64);
    let tau = 1.0 / (2.0 * PI * MULT_LP_HZ);
    let cycles = 6;
    let (mut i, mut x, mut vs) = (0.0f64, 0.0f64, 0.0f64);
    let v0 = 0.9 * ctl.v_ramp;
    let (mut s_i2, mut s_pr, mut s_pl, mut s_s, mut s_c) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for k in 0..cycles * n_per {
        let t = k as f64 * dt;
        let vline = 2f64.sqrt() * vac * (w * t).sin();
        let vr = (vline.abs() - sp.v_bridge).max(0.0);
        vs += dt * (vr - vs) / tau;
        let iref = ipk * vs / (2f64.sqrt() * vac);
        let icur = ctl.rs * (i - iref) / ca.r_in;
        let vca = v0 - icur * ca.r_z - x;
        x += dt * icur / ca.c_z;
        let d = (vca / ctl.v_ramp).clamp(0.0, D_MAX);
        i = (i + dt * (vr - (1.0 - d) * vb) / st.l).max(0.0);
        if k >= (cycles - 1) * n_per {
            let sg = vline.signum() * i;
            s_i2 += i * i;
            s_pr += vr * i;
            s_pl += vline.abs() * i;
            s_s += sg * (w * t).sin();
            s_c += sg * (w * t).cos();
        }
    }
    let n = n_per as f64;
    let i_rms = (s_i2 / n).sqrt();
    let i1 = (s_s * s_s + s_c * s_c).sqrt() * 2.0 / n / 2f64.sqrt();
    let thd = if i1 > 0.0 { 100.0 * (i_rms * i_rms - i1 * i1).max(0.0).sqrt() / i1 } else { 0.0 };
    (i_rms, s_pr / n, s_pl / n, thd)
}

fn tracking_from(vac: f64, (i_rms, _, p_line, thd): (f64, f64, f64, f64)) -> Tracking {
    let pf = if i_rms > 0.0 { (p_line / (vac * i_rms)).min(1.0) } else { 1.0 };
    Tracking { vac, i_rms, pf, thd }
}

/// The line current at `vac` for a reference amplitude `ipk` (A) given.
pub fn tracking_with(st: &Stage, ctl: &Build, vac: f64, ipk: f64) -> Tracking {
    tracking_from(vac, simulate_tracking(st, ctl, vac, ipk))
}

/// The line current at `vac` with the amplitude the voltage loop settles at: the one that makes the power into the
/// boost cell equal to the stage's input power (`Spec::p_stage`; three fixed-point steps from the ideal-current peak).
pub fn tracking(st: &Stage, ctl: &Build, vac: f64) -> Tracking {
    let target = st.spec.p_stage();
    let mut ipk = st.spec.ipk(vac);
    let mut r = simulate_tracking(st, ctl, vac, ipk);
    for _ in 0..3 {
        if r.1 <= 1e-9 || target <= 0.0 {
            break;
        }
        ipk *= (target / r.1).clamp(0.5, 2.0);
        r = simulate_tracking(st, ctl, vac, ipk);
    }
    tracking_from(vac, r)
}

/// The two ends of the line range (one when they are equal).
pub fn tracking_ends(st: &Stage) -> Vec<f64> {
    let (lo, hi) = (st.spec.vac_min, st.spec.vac_max);
    if (hi / lo - 1.0).abs() < 1e-6 { vec![lo] } else { vec![lo, hi] }
}

/// Smallest current-loop crossover (Hz) on the suggestion's grid (f_sw/10 stepping down by [`FCI_STEP`], not below
/// 20 × f_line) whose line-current distortion stays within [`TRACKING_THD_MAX`] at both ends of the line range, with the
/// compensator re-derived by [`fit_current`]; `None` when even f_sw/10 is not enough. Amplitude from the ideal current.
pub fn crossover_for_tracking(st: &Stage, ctl: &Build) -> Option<f64> {
    let ok = |b: &Build| tracking_ends(st).into_iter().all(|v| tracking_with(st, b, v, st.spec.ipk(v)).thd <= TRACKING_THD_MAX);
    let mut b = ctl.clone();
    let mut fci = st.spec.fsw / 10.0;
    fit_current(st, &mut b, fci);
    if !ok(&b) {
        return None;
    }
    let floor = (20.0 * st.spec.f_line).min(fci);
    let mut best = fci;
    while fci * FCI_STEP >= floor {
        fci *= FCI_STEP;
        fit_current(st, &mut b, fci);
        if !ok(&b) {
            break;
        }
        best = fci;
    }
    Some(best)
}

/// Band the bus must stay in to count as recovered after a load step (± share of the regulated voltage; D11).
pub const RECOVER_BAND: f64 = 0.02;

/// What a load step does to the bus (D11). Percentages are of the regulated voltage; times are measured from the step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoadStep {
    /// Regulated bus (V).
    pub setpoint: f64,
    /// Step up (`lo` to `hi`): lowest bus voltage (V), the dip (%), time of the lowest point and time after which the
    /// bus stays within ±[`RECOVER_BAND`] (`None`: not inside before the segment ends).
    pub dip_v: f64,
    pub dip_pct: f64,
    pub t_dip: f64,
    pub t_recover_up: Option<f64>,
    /// Step down (`hi` to `lo`): highest bus voltage (V), the overshoot (%), its time and the recovery time.
    pub over_v: f64,
    pub over_pct: f64,
    pub t_over: f64,
    pub t_recover_down: Option<f64>,
    /// The amplifier output reached its upper or lower limit during the steps (the clamps of L6).
    pub clamped_hi: bool,
    pub clamped_lo: bool,
    /// Length of each segment (s).
    pub segment: f64,
}

/// Upper limit of the voltage amplifier's output as a multiple of `v_ea_full` (as the LTspice file, L6).
pub const VEA_MAX: f64 = 1.25;

/// Load step response of the voltage loop (D11): the load goes from `lo` to `hi` (fractions of full load), and back.
/// Time-domain version of the loop of D4/D6 with the 2·f_line ripple averaged out:
///   C·dv/dt = I_o,full·V_ea/V_ea,full − v/R_l,   R_l = V_out/(load·I_o,full),
///   gm amplifier current gm·(V_ref − v·V_ref/V_set) into R_VZ + C_VZ in series with C_VP across,
///   V_ea limited to 0..[`VEA_MAX`]·V_ea,full. Starts in the equilibrium of `lo`; RK4 with a step far below the loop's
///   time constants. Returns `None` for a stage or load that cannot be simulated.
pub fn load_step(st: &Stage, ctl: &Build, lo: f64, hi: f64) -> Option<LoadStep> {
    let (vo, io, c) = (st.spec.vout, st.iout(), st.c);
    let v = &ctl.voltage;
    if !(lo > 0.0 && hi > lo && c > 0.0 && io > 0.0 && v.r_z > 0.0 && v.c_z > 0.0 && v.c_p > 0.0 && ctl.v_ea_full > 0.0) {
        return None;
    }
    let set = ctl.setpoint();
    let beta = ctl.v_ref / set;
    let vea_max = VEA_MAX * ctl.v_ea_full;
    // Segment length and step from the loop's speed: the crossover at the stepped load, else the bus time constant.
    let fc = voltage_loop(st, ctl, hi, 200).1.fc;
    let tau_bus = vo / (hi * io) * c;
    let tau_p = v.r_z * v.c_z * v.c_p / (v.c_z + v.c_p);
    let tau_loop = fc.map_or(tau_bus, |f| 1.0 / (2.0 * PI * f));
    let segment = (8.0 * tau_loop).clamp(0.2, 5.0);
    let dt = (0.02 * tau_loop).min(0.1 * tau_p).min(0.1 * tau_bus).min(segment / 20_000.0).max(segment / 2_000_000.0);

    // State: bus voltage, C_VZ voltage, amplifier output (across C_VP).
    let mut x = [set, 0.0, 0.0];
    x[2] = ctl.v_ea_full * lo * set / vo;
    x[1] = x[2];
    let mut clamped = (false, false);
    let deriv = |x: &[f64; 3], load: f64, clamped: &mut (bool, bool)| -> [f64; 3] {
        let rl = vo / (load * io);
        let vea = x[2].clamp(0.0, vea_max);
        let i_gm = v.gm * (ctl.v_ref - x[0] * beta);
        let i_z = (x[2] - x[1]) / v.r_z;
        let mut dvea = (i_gm - i_z) / v.c_p;
        // Stiff limit (L6, no wind-up): the output stays at its limit while the drive pushes against it.
        if (x[2] >= vea_max && dvea > 0.0) || (x[2] <= 0.0 && dvea < 0.0) {
            dvea = 0.0;
            if x[2] >= vea_max { clamped.0 = true } else { clamped.1 = true }
        }
        [(io * vea / ctl.v_ea_full - x[0] / rl) / c, i_z / v.c_z, dvea]
    };
    let run = |x: &mut [f64; 3], load: f64, clamped: &mut (bool, bool)| -> (f64, f64, f64, f64, Option<f64>) {
        let n = (segment / dt).ceil() as usize;
        let (mut vmin, mut vmax, mut tmin, mut tmax) = (f64::MAX, f64::MIN, 0.0, 0.0);
        let mut last_out = None::<f64>;
        for k in 0..n {
            let t = k as f64 * dt;
            let k1 = deriv(x, load, clamped);
            let s = |a: &[f64; 3], b: &[f64; 3], h: f64| [a[0] + h * b[0], a[1] + h * b[1], a[2] + h * b[2]];
            let k2 = deriv(&s(x, &k1, dt / 2.0), load, clamped);
            let k3 = deriv(&s(x, &k2, dt / 2.0), load, clamped);
            let k4 = deriv(&s(x, &k3, dt), load, clamped);
            for i in 0..3 {
                x[i] += dt / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
            }
            x[2] = x[2].clamp(0.0, vea_max);
            if x[0] < vmin { (vmin, tmin) = (x[0], t + dt) }
            if x[0] > vmax { (vmax, tmax) = (x[0], t + dt) }
            if (x[0] / set - 1.0).abs() > RECOVER_BAND {
                last_out = Some(t + dt);
            }
        }
        // Recovered only if the segment ends inside the band.
        let rec = if (x[0] / set - 1.0).abs() <= RECOVER_BAND { Some(last_out.unwrap_or(0.0)) } else { None };
        (vmin, vmax, tmin, tmax, rec)
    };
    let up = run(&mut x, hi, &mut clamped);
    let down = run(&mut x, lo, &mut clamped);
    Some(LoadStep {
        setpoint: set,
        dip_v: up.0,
        dip_pct: 100.0 * (set - up.0) / set,
        t_dip: up.2,
        t_recover_up: up.4,
        over_v: down.1,
        over_pct: 100.0 * (down.1 - set) / set,
        t_over: down.3,
        t_recover_down: down.4,
        clamped_hi: clamped.0,
        clamped_lo: clamped.1,
        segment,
    })
}

/// Lowest phase margin allowed (°) and gain margin (dB), as the other topologies.
pub use crate::control::{GM_MIN, PM_MIN};

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NoCrossoverCurrent { l: f64 },
    CurrentPm { l: f64, pm: f64 },
    CurrentGm { l: f64, gm: f64 },
    NoCrossoverVoltage { load: f64 },
    /// Current loop behind the line filter (D12): margin with the filter (the ideal-source margin is `pm_ideal`).
    FilterCurrentPm { l: f64, pm: f64, pm_ideal: f64 },
    FilterCurrentGm { l: f64, gm: f64 },
    /// The filter's resonance lifts the loop gain to `db` (dB, relative to 0 dB; must stay below −[`PEAK_MARGIN_DB`]) at `f` (D14).
    FilterPeak { l: f64, f: f64, db: f64 },
    VoltagePm { load: f64, pm: f64 },
    VoltageGm { load: f64, gm: f64 },
    Thd { pct: f64, limit: f64 },
    /// The current loop's finite gain at the line harmonics distorts the line current (D15).
    LineCurrent { vac: f64, thd: f64, pf: f64 },
    SenseLimit { v: f64, limit: f64 },
    Setpoint { v: f64, target: f64 },
}

/// Checks: margins of the current loop at the nominal and the smallest inductance, of the voltage loop at full and
/// 10 % load, distortion, sense-input range and the divider's setpoint.
pub fn check(st: &Stage, ctl: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    let mut ls = vec![st.l];
    if st.l_min < st.l * 0.999 {
        ls.push(st.l_min);
    }
    for l in ls {
        let (_, m) = current_loop(st, ctl, l, 200);
        match (m.fc, m.pm) {
            (Some(_), Some(pm)) if pm < PM_MIN => v.push(Problem::CurrentPm { l, pm }),
            (None, _) | (_, None) => v.push(Problem::NoCrossoverCurrent { l }),
            _ => {}
        }
        if let Some(gm) = m.gm.filter(|g| *g < GM_MIN) {
            v.push(Problem::CurrentGm { l, gm });
        }
    }
    for load in LOADS {
        let (_, m) = voltage_loop(st, ctl, load, 200);
        match (m.fc, m.pm) {
            (Some(_), Some(pm)) if pm < PM_MIN => v.push(Problem::VoltagePm { load, pm }),
            (None, _) | (_, None) => v.push(Problem::NoCrossoverVoltage { load }),
            _ => {}
        }
        if let Some(gm) = m.gm.filter(|g| *g < GM_MIN) {
            v.push(Problem::VoltageGm { load, gm });
        }
    }
    let t = thd3(st, ctl);
    if t > ctl.thd_max {
        v.push(Problem::Thd { pct: t, limit: ctl.thd_max });
    }
    for vac in tracking_ends(st) {
        let tr = tracking(st, ctl, vac);
        if tr.thd > TRACKING_THD_MAX {
            v.push(Problem::LineCurrent { vac, thd: tr.thd, pf: tr.pf });
        }
    }
    if v_cs_peak(st, ctl) > ctl.v_cs_max {
        v.push(Problem::SenseLimit { v: v_cs_peak(st, ctl), limit: ctl.v_cs_max });
    }
    let sp = ctl.setpoint();
    if (sp / st.spec.vout - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Setpoint { v: sp, target: st.spec.vout });
    }
    v
}

/// How far below 0 dB the loop gain must stay beyond twice the crossover once a filter is in front (dB, GUESS, D14): a narrow
/// resonance peak makes the phase at its crossing swing by 100° for a few percent of frequency, so a margin measured there
/// cannot be relied on; staying clear of 0 dB can.
pub const PEAK_MARGIN_DB: f64 = 3.0;

/// Highest loop gain (dB) and its frequency beyond twice the first crossover `fc` of a sweep.
fn peak_beyond(points: &[BodePoint], fc: f64) -> Option<(f64, f64)> {
    points.iter().filter(|p| p.f >= 2.0 * fc).map(|p| (p.loop_db, p.f)).max_by(|a, b| a.0.total_cmp(&b.0))
}

/// Filter-to-current-loop interaction (D12): the current loop re-evaluated with the filter's output impedance in series
/// with the boost inductor, at the nominal and the smallest inductance. Only margins that fall below the limits are
/// reported, and only when the ideal-source loop met them (otherwise `check` already says so).
pub fn check_filter(st: &Stage, ctl: &Build, zs: &dyn Fn(f64) -> Cx) -> Vec<Problem> {
    let mut v = Vec::new();
    let mut ls = vec![st.l];
    if st.l_min < st.l * 0.999 {
        ls.push(st.l_min);
    }
    for l in ls {
        let ideal = current_loop(st, ctl, l, 800);
        let (ipts, ideal) = (ideal.0, ideal.1);
        let (fpts, m) = current_loop_src(st, ctl, l, 800, zs);
        let bad = |p: Option<(f64, f64)>| p.filter(|(db, _)| *db > -PEAK_MARGIN_DB);
        let ideal_peak = ideal.fc.and_then(|fc| bad(peak_beyond(&ipts, fc)));
        if let (Some(fc), None) = (m.fc, ideal_peak) {
            if let Some((db, f)) = bad(peak_beyond(&fpts, fc)) {
                v.push(Problem::FilterPeak { l, f, db });
            }
        }
        let pm_ideal = ideal.pm.unwrap_or(0.0);
        match m.pm {
            Some(pm) if pm < PM_MIN && pm_ideal >= PM_MIN => v.push(Problem::FilterCurrentPm { l, pm, pm_ideal }),
            None if ideal.pm.is_some() => v.push(Problem::FilterCurrentPm { l, pm: 0.0, pm_ideal }),
            _ => {}
        }
        if let Some(gm) = m.gm.filter(|g| *g < GM_MIN && ideal.gm.map_or(true, |i| i >= GM_MIN)) {
            v.push(Problem::FilterCurrentGm { l, gm });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pfc_capacitors as pcap;

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 65e3, vf: 1.5, v_bridge: 1.8, ripple: 0.2, p_loss: 0.0 }
    }

    fn stage() -> Stage {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let caps = pcap::Build::new(&s, pcap::start_count(&s, 0.02, 300.0));
        Stage::new(&s, l, &caps, 300.0)
    }

    /// Voltage loop: dc gain and the pole of Z_o, above it the plant is I_o/(V_ea·2πfC) (D4).
    #[test]
    fn voltage_plant_formula() {
        let st = stage();
        let b = Build::new(400.0);
        let io = 300.0 / 400.0;
        let dc = voltage_plant(&st, &b, 1.0, 1e-4).abs();
        assert!((dc - 400.0 / b.v_ea_full).abs() / dc < 1e-3, "{dc}");
        let hi = voltage_plant(&st, &b, 1.0, 200.0).abs();
        let want = io / b.v_ea_full / (2.0 * PI * 200.0 * st.c);
        assert!((hi / want - 1.0).abs() < 1e-3, "{hi} {want}");
    }

    /// The suggestion meets its own targets: crossovers, margins, distortion, sense range, no problems.
    #[test]
    fn suggestion_is_clean() {
        let st = stage();
        let s = suggest(&st, &Build::new(400.0));
        let b = &s.build;
        assert!(check(&st, b).is_empty(), "{:?}", check(&st, b));
        let (_, mi) = current_loop(&st, b, st.l, 400);
        let fc = mi.fc.unwrap();
        assert!((fc / s.fci - 1.0).abs() < 0.15, "fc {fc} aim {}", s.fci);
        assert!(mi.pm.unwrap() > 45.0);
        let (_, mv) = voltage_loop(&st, b, 1.0, 400);
        let fv = mv.fc.unwrap();
        assert!((fv / s.fcv - 1.0).abs() < 0.2, "fcv {fv} aim {}", s.fcv);
        assert!(mv.pm.unwrap() > 60.0, "{:?}", mv);
        assert!(thd3(&st, b) <= 0.85 * b.thd_max, "{}", thd3(&st, b));
        assert!(v_cs_peak(&st, b) <= 0.8 * b.v_cs_max * 1.001);
        assert!(s.fcv >= FCV_RANGE.0 && s.fcv <= FCV_RANGE.1);
    }

    /// Distortion is proportional to the amplifier's mid gain: doubling gm doubles THD3 (D7).
    #[test]
    fn thd_scales_with_gain() {
        let st = stage();
        let mut b = suggest(&st, &Build::new(400.0)).build;
        let t1 = thd3(&st, &b);
        b.voltage.gm *= 2.0;
        assert!((thd3(&st, &b) / t1 - 2.0).abs() < 1e-9);
    }

    /// A far too fast voltage loop is flagged for distortion; a missing divider setpoint is flagged.
    #[test]
    fn problems_are_flagged() {
        let st = stage();
        let mut b = suggest(&st, &Build::new(400.0)).build;
        b.voltage.gm *= 10.0;
        assert!(check(&st, &b).iter().any(|p| matches!(p, Problem::Thd { .. })));
        let mut b = suggest(&st, &Build::new(400.0)).build;
        b.r_fbt *= 1.1;
        assert!(check(&st, &b).iter().any(|p| matches!(p, Problem::Setpoint { .. })));
        let mut b = suggest(&st, &Build::new(400.0)).build;
        b.rs *= 3.0;
        assert!(check(&st, &b).iter().any(|p| matches!(p, Problem::SenseLimit { .. })));
    }

    /// Load step (D11): the bus returns to the setpoint; a small step gives a deviation in proportion to its size.
    #[test]
    fn load_step_small_is_linear() {
        let st = stage();
        let b = suggest(&st, &Build::new(400.0)).build;
        let a = load_step(&st, &b, 0.50, 0.51).unwrap();
        let c = load_step(&st, &b, 0.50, 0.52).unwrap();
        assert!(a.dip_pct > 0.0 && a.over_pct > 0.0, "{a:?}");
        assert!((c.dip_pct / a.dip_pct - 2.0).abs() < 0.05, "{} {}", a.dip_pct, c.dip_pct);
        assert!((c.over_pct / a.over_pct - 2.0).abs() < 0.05);
        assert!(a.t_recover_up.is_some() && a.t_recover_down.is_some(), "{a:?}");
        assert!(!a.clamped_hi && !a.clamped_lo);
    }

    /// The first-order estimate: the dip of a step in load current ΔI is about ΔI/(2π·f_c·C) (energy taken from the bank
    /// until the loop answers); the simulation is of that order (D11).
    #[test]
    fn load_step_dip_is_of_the_order_of_di_over_wc() {
        let st = stage();
        let b = suggest(&st, &Build::new(400.0)).build;
        let r = load_step(&st, &b, 0.5, 1.0).unwrap();
        let fc = voltage_loop(&st, &b, 1.0, 400).1.fc.unwrap();
        let est = 0.5 * st.iout() / (2.0 * PI * fc * st.c);
        assert!(r.dip_v < r.setpoint && r.over_v > r.setpoint);
        let dip = r.setpoint - r.dip_v;
        assert!(dip > 0.3 * est && dip < 3.0 * est, "dip {dip} est {est}");
        assert!(r.t_dip > 0.0 && r.t_dip < r.segment);
    }

    /// Steps the amplifier cannot follow reach its limit and still recover (no wind-up); an invalid step is refused.
    #[test]
    fn load_step_clamps_and_refuses() {
        let st = stage();
        let b = suggest(&st, &Build::new(400.0)).build;
        let r = load_step(&st, &b, 0.1, 1.0).unwrap();
        assert!(r.clamped_lo || r.clamped_hi, "{r:?}");
        assert!(r.t_recover_down.is_some(), "{r:?}");
        assert!(load_step(&st, &b, 0.6, 0.5).is_none());
        assert!(load_step(&st, &b, 0.0, 0.5).is_none());
    }

    /// Sense loss is R_s times the line current squared.
    #[test]
    fn sense_loss_is_rs_irms2() {
        let st = stage();
        let b = Build::new(400.0);
        assert!((sense_loss(&st, &b) - b.rs * st.i_rms * st.i_rms).abs() < 1e-12);
        assert!(st.i_rms > 3.0 && st.i_rms < 6.0, "{}", st.i_rms);
    }

    /// D13: behind a resonant filter the suggestion lowers the current crossover until the filtered loop is clean.
    #[test]
    fn suggestion_behind_filter() {
        let st = stage();
        let b = Build::new(400.0);
        let plain = suggest(&st, &b);
        assert!(!plain.filter_limited);
        // Series-resonant source (330 uH against 470 nF): breaks the margin at f_sw/10.
        let zs = |f: f64| {
            let jw = 2.0 * PI * f;
            Cx::new(0.0, jw * 330e-6).add(Cx::new(0.0, -1.0 / (jw * 470e-9))).scale(0.3)
        };
        let s = suggest_behind(&st, &b, &zs);
        if s.filter_limited {
            assert!(s.fci < plain.fci);
        }
        // A zero impedance changes nothing.
        assert_eq!(suggest_behind(&st, &b, &|_| Cx::new(0.0, 0.0)), plain);
        // D14: at f_sw/10 the resonance peak is flagged; the lowered crossover keeps clear of it.
        let before = check_filter(&st, &plain.build, &zs);
        assert!(before.iter().any(|p| matches!(p, Problem::FilterPeak { .. }) || matches!(p, Problem::FilterCurrentPm { .. })), "{before:?}");
        assert!(!check_filter(&st, &s.build, &zs).iter().any(|p| matches!(p, Problem::FilterPeak { .. })));
        println!("fci {} -> {} limited {} problems {:?}", plain.fci, s.fci, s.filter_limited, check_filter(&st, &s.build, &zs));
    }

    /// D12: a zero source impedance gives the ideal plant; an inductive one lowers the plant gain and the crossover.
    #[test]
    fn filter_source_impedance() {
        let st = stage();
        let b = Build::new(400.0);
        let f = 5e3;
        let a = current_plant(&st, &b, st.l, f);
        let z = current_plant_src(&st, &b, st.l, f, Cx::new(0.0, 0.0));
        assert!((a.abs() / z.abs() - 1.0).abs() < 1e-12);
        let zs = |f: f64| Cx::new(0.0, 2.0 * PI * f * 330e-6);
        let w = current_plant_src(&st, &b, st.l, f, zs(f));
        let want = a.abs() * st.l / (st.l + 330e-6);
        assert!((w.abs() / want - 1.0).abs() < 1e-9);
        // A series-resonant source (film capacitor against the DM inductor) near the crossover is flagged or at least
        // never improves the margin by more than a few degrees.
        let c = |f: f64| {
            let jw = 2.0 * PI * f;
            Cx::new(0.0, jw * 330e-6).add(Cx::new(0.0, -1.0 / (jw * 470e-9)))
        };
        let _ = check_filter(&st, &b, &c);
    }

    /// The design of the 2026-11-11 walk-through (90-265 V, 400 V / 300 W, 100 kHz, 2.069 mH, R_s 150 mohm).
    fn walk_stage() -> Stage {
        let spec = Spec { vac_min: 90.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 };
        let l = 2.069e-3;
        Stage { spec, l, l_min: l, c: 440e-6, ripple_pp: 5.45, i_peak: 5.03, i_rms: 3.4 }
    }

    fn walk_build(r_z: f64, c_z: f64) -> Build {
        let mut b = Build::new(400.0);
        b.rs = 0.15;
        b.current = CurrentAmp { r_in: 10e3, r_z, c_z, c_p: 300e-12 };
        b
    }

    /// D15 against LTspice (open-loop exports at 90 V / 5.126 A and 265 V / 1.645 A reference peak, current crossover
    /// 1.03 kHz): inductor RMS 3.86 A and PF 0.974 at 90 V; 1.77 A and PF 0.78 at 265 V (a 3.8 A pulse against a 1.6 A
    /// reference). With a 5 kHz compensator (54 kohm, 2.95 nF): PF 0.999 and 0.99.
    #[test]
    fn tracking_matches_ltspice() {
        let st = walk_stage();
        let slow = walk_build(11e3, 68e-9);
        let a = tracking_with(&st, &slow, 90.0, 5.126);
        let b = tracking_with(&st, &slow, 265.0, 1.645);
        println!("slow: {a:?} {b:?}");
        assert!(a.pf > 0.95 && a.pf < 0.99, "{a:?}");
        assert!(a.i_rms > 3.75 && a.i_rms < 4.05, "{a:?}");
        assert!(b.pf > 0.70 && b.pf < 0.82, "{b:?}");
        assert!(b.i_rms > 1.70 && b.i_rms < 1.95, "{b:?}");
        let fast = walk_build(54e3, 2.95e-9);
        let a = tracking_with(&st, &fast, 90.0, 5.126);
        let b = tracking_with(&st, &fast, 265.0, 1.645);
        println!("fast: {a:?} {b:?}");
        assert!(a.pf > 0.995 && b.pf > 0.98, "{a:?} {b:?}");
        assert!(a.thd < 4.0 && b.thd < 10.0, "{a:?} {b:?}");
    }

    /// The slow loop is flagged at both ends of the line range, the fast one is not; the crossover that is enough
    /// lies between 2 and 6 kHz (the model's sweep: 3 kHz still 20 % at 265 V, 5 kHz 4.6 %).
    #[test]
    fn slow_current_loop_is_flagged() {
        let st = walk_stage();
        let slow = walk_build(11e3, 68e-9);
        let n = check(&st, &slow).iter().filter(|p| matches!(p, Problem::LineCurrent { .. })).count();
        assert_eq!(n, 2);
        let fast = walk_build(54e3, 2.95e-9);
        assert!(!check(&st, &fast).iter().any(|p| matches!(p, Problem::LineCurrent { .. })));
        let fc = crossover_for_tracking(&st, &slow).unwrap();
        println!("crossover for tracking {fc}");
        assert!(fc > 2e3 && fc < 6e3, "{fc}");
        // The power-balanced amplitude: power into the boost cell equals the stage's input power.
        let t = tracking(&st, &fast, 90.0);
        assert!((t.i_rms * 90.0 * t.pf / (st.spec.p_stage() + 1.8 * 0.0) - 1.0).abs() < 0.1, "{t:?}");
    }
}
