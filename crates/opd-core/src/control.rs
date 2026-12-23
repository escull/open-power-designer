// SPDX-License-Identifier: GPL-3.0-or-later
//! Control loop (tab 7, design note `design/flyback_control.md`): peak current mode at a fixed frequency,
//! with the usual isolated feedback (a TL431 error amplifier driving an optocoupler, type II network) on the
//! main output. Small-signal model at the main output's winding (the other outputs referred by their turns):
//!
//! - Power stage as a current source into the load and the output capacitors. Its gain gm (secondary amperes
//!   per volt at COMP) and output conductance g_out come from the averaged steady-state equations (own
//!   derivation, `flyback_control.md` §2; checked against finite differences of `flyback::operate`). They
//!   give the DC gain and the low-frequency pole, slope compensation and current ripple included.
//! - On top, in CCM: the right-half-plane zero ω = (1 − D)·V_R / (D·Lp·I_m) and the sampling double pole at
//!   fsw/2 with Q = 1 / (π·(Mc·(1 − D) − 0.5)) (Ridley's current-mode model).
//! - Compensator, by [`Mode`]: TL431 with ideal gain, LED from a clamped supply (no fast lane) or from Vout
//!   (fast lane), optocoupler CTR with one pole, pull-up at COMP; or the controller's own error amplifier
//!   (ideal) with the same type II network, fed from a take-over winding on the primary 0 V or, with the
//!   controller on the secondary, from a secondary output.

use std::f64::consts::PI;

use crate::capacitors::{CapPart, Cx};
use crate::flyback::{operate, Design, OperatingPoint, Spec};

/// Minimum TL431 cathode-anode voltage (V) left for the regulator when the LED is fully on.
pub const TL431_VKA_MIN: f64 = 2.5;
/// TL431 reference (V), and the controller error amplifier's reference (GUESS: 2.5 V, typical of 384x-type
/// controllers; enter the datasheet value).
pub const TL431_VREF: f64 = 2.495;
pub const EA_VREF: f64 = 2.5;

/// How the regulated (main) output is fed back (maintainer's review 2026-10-24, item C1).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// TL431 on the secondary driving an optocoupler that pulls COMP down.
    #[default]
    Opto,
    /// Primary-side regulation from a take-over (auxiliary) winding that shares the primary 0 V: a divider into
    /// the controller's error amplifier. The other outputs follow by their turns (cross-regulation).
    TakeOver,
    /// Controller on the secondary side (gate drive across the barrier): a divider from the main output into its
    /// error amplifier.
    Secondary,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Opto, Mode::TakeOver, Mode::Secondary];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Opto => "Optocoupler + TL431",
            Mode::TakeOver => "Take-over winding (primary side)",
            Mode::Secondary => "Secondary-side controller",
        }
    }

    /// Fed back through the controller's error amplifier (no TL431, no optocoupler).
    pub fn error_amp(self) -> bool {
        self != Mode::Opto
    }

    /// The reference of the error amplifier this mode uses.
    pub fn v_ref(self) -> f64 {
        if self.error_amp() { EA_VREF } else { TL431_VREF }
    }
}
/// Phase margin and gain margin limits for the checks (degrees, dB).
pub const PM_MIN: f64 = 45.0;
pub const GM_MIN: f64 = 10.0;

/// Everything the user chooses for the loop. Suggested by [`suggest`]: rs, se, r_fbb, r_fbt, r_d, r_comp, c_comp, c_hf.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    /// Feedback path (older project files: the optocoupler).
    #[cfg_attr(feature = "serde", serde(default))]
    pub mode: Mode,
    /// Current-sense resistor (Ω) and the gain from it to COMP (a 384x-type controller divides COMP by 3,
    /// so Ri = a_cs·Rs is the COMP volts per primary ampere).
    pub rs: f64,
    pub a_cs: f64,
    /// Current-sense limit at the sense pin (V).
    pub v_cs_max: f64,
    /// Slope compensation ramp at the sense pin (V/s).
    pub se: f64,
    /// Optocoupler current transfer ratio, its pole (Hz), the pull-up at COMP (Ω) and the COMP range it must
    /// pull through (V).
    pub ctr: f64,
    pub f_opto: f64,
    pub r_pull: f64,
    pub v_comp: f64,
    /// Reference (V) of the TL431 or the error amplifier, and the divider from the main output (Ω).
    pub v_ref: f64,
    pub r_fbb: f64,
    pub r_fbt: f64,
    /// LED supplied from Vout through R_D (fast lane), else from a clamped supply `v_led_supply` (zener).
    pub fast_lane: bool,
    pub v_led_supply: f64,
    /// LED forward voltage (V).
    pub v_led: f64,
    /// LED resistor, and the network from the TL431 cathode (or error amplifier output) to its input (R_comp +
    /// C_comp, C_hf across).
    pub r_d: f64,
    pub r_comp: f64,
    pub c_comp: f64,
    pub c_hf: f64,
}

impl Build {
    /// Starting values (GUESS: a 384x-type controller, a common optocoupler and TL431); the suggestions fill
    /// in the rest.
    pub fn new(v_main: f64) -> Self {
        Build {
            mode: Mode::Opto,
            rs: 0.5,
            a_cs: 3.0,
            v_cs_max: 1.0,
            se: 0.0,
            ctr: 1.0,
            f_opto: 10e3,
            r_pull: 4.7e3,
            v_comp: 5.0,
            v_ref: TL431_VREF,
            r_fbb: 10e3,
            r_fbt: 10e3 * (v_main / TL431_VREF - 1.0).max(0.0),
            fast_lane: false,
            v_led_supply: (v_main - 2.0).max(0.0),
            v_led: 1.2,
            r_d: 1e3,
            r_comp: 10e3,
            c_comp: 10e-9,
            c_hf: 1e-9,
        }
    }

    /// The output voltage the divider regulates to: V_ref·(1 + R_FBT/R_FBB).
    pub fn setpoint(&self) -> f64 {
        self.v_ref * (1.0 + self.r_fbt / self.r_fbb)
    }

    /// COMP volts per primary ampere.
    pub fn ri(&self) -> f64 {
        self.a_cs * self.rs
    }

    /// Supply of the LED branch.
    pub fn v_led_branch(&self, v_main: f64) -> f64 {
        if self.fast_lane { v_main } else { self.v_led_supply }
    }

    /// Largest LED resistor that still lets the optocoupler pull COMP through its whole range.
    pub fn r_d_max(&self, v_main: f64) -> f64 {
        self.ctr * self.r_pull * (self.v_led_branch(v_main) - self.v_led - TL431_VKA_MIN) / self.v_comp
    }

    /// Compensator COMP / Vout (sign of the negative feedback left out). Optocoupler: CTR·R_pull/R_D·(Z_f/R_fbt
    /// [+ 1]) / (1 + s/ω_opto); error amplifier (ideal, inverting, network from its output to its input): Z_f/R_fbt.
    pub fn comp_at(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        let zc = Cx::new(self.r_comp, -1.0 / (w * self.c_comp));
        let zf = if self.c_hf > 0.0 {
            let zh = Cx::new(0.0, -1.0 / (w * self.c_hf));
            zc.mul(zh).div(zc.add(zh))
        } else {
            zc
        };
        let mut a = zf.scale(1.0 / self.r_fbt);
        if self.mode.error_amp() {
            return a;
        }
        if self.fast_lane {
            a = a.add(Cx::ONE);
        }
        a.scale(self.ctr * self.r_pull / self.r_d).div(Cx::new(1.0, f / self.f_opto))
    }
}

/// The power stage at one operating point, from COMP to the main output.
#[derive(Debug, Clone)]
pub struct Plant {
    pub ccm: bool,
    /// Secondary current (all outputs, referred to the main winding) per volt at COMP (A/V).
    pub gm: f64,
    /// Output conductance of that current source (S).
    pub g_out: f64,
    /// Small-signal load conductance, all outputs referred to the main winding (S).
    pub g_load: f64,
    /// CCM: right-half-plane zero (Hz), and Mc·(1 − D) − 0.5 (≤ 0: subharmonic oscillation).
    pub f_rhpz: Option<f64>,
    pub damping: f64,
    /// Slope compensation factor Mc = 1 + Se/Sn.
    pub mc: f64,
    pub fsw: f64,
    /// Output banks with their (turns ratio to the main winding)².
    pub banks: Vec<(f64, Vec<CapPart>)>,
}

impl Plant {
    /// `spec`, `design`: the as-built stage (with the fed-back losses, if any); `banks`: one per output.
    pub fn new(spec: &Spec, design: &Design, op: &OperatingPoint, ctl: &Build, banks: &[Vec<CapPart>]) -> Plant {
        let v_w = spec.outputs[spec.main].v_winding();
        let n = design.v_r / v_w;
        let (vin, l, ts) = (op.vin, design.lp, 1.0 / spec.fsw);
        let ri = ctl.ri();
        let se_c = ctl.a_cs * ctl.se;
        let mc = 1.0 + se_c / (ri * vin / l);
        let ratio2 = |k: usize| (spec.outputs[k].v_winding() / v_w).powi(2);
        let g_load = spec.outputs.iter().zip(&op.secondaries).enumerate().map(|(k, (o, s))| ratio2(k) * s.iout / o.vout).sum();
        let banks = banks.iter().enumerate().take(spec.outputs.len()).map(|(k, b)| (ratio2(k), b.clone())).collect();
        if op.ccm {
            let d = op.duty;
            let im = (op.primary.max + op.primary.min) / 2.0;
            Plant {
                ccm: true,
                gm: n * (1.0 - d) / ri,
                g_out: n * n * (1.0 - d).powi(2) / vin * (im + (1.0 - d) * (se_c * ts / ri + vin * ts / (2.0 * l))),
                g_load,
                f_rhpz: Some((1.0 - d) * design.v_r / (d * l * im) / (2.0 * PI)),
                damping: mc * (1.0 - d) - 0.5,
                mc,
                fsw: spec.fsw,
                banks,
            }
        } else {
            let ipk = op.primary.max;
            let i_out = 0.5 * l * ipk * ipk * spec.fsw / v_w;
            Plant {
                ccm: false,
                gm: l * ipk * spec.fsw / v_w / (ri + se_c * l / vin),
                g_out: i_out / v_w,
                g_load,
                f_rhpz: None,
                damping: 1.0,
                mc,
                fsw: spec.fsw,
                banks,
            }
        }
    }

    /// Output capacitors' admittance at `f`, referred to the main winding.
    pub fn y_caps(&self, f: f64) -> Cx {
        self.banks.iter().flat_map(|(r2, parts)| parts.iter().map(move |p| p.z(f, false).inv().scale(*r2))).fold(Cx::new(0.0, 0.0), Cx::add)
    }

    /// Total output capacitance referred to the main winding (F).
    pub fn c_total(&self) -> f64 {
        self.banks.iter().map(|(r2, parts)| r2 * parts.iter().map(|p| p.c * p.count as f64).sum::<f64>()).sum()
    }

    /// Q of the sampling double pole at fsw/2 (CCM; `None` in DCM or when it is unstable).
    pub fn q_p(&self) -> Option<f64> {
        (self.ccm && self.damping > 0.0).then(|| 1.0 / (PI * self.damping))
    }

    /// DC gain (V/V) and low-frequency pole (Hz).
    pub fn dc_gain(&self) -> f64 {
        self.gm / (self.g_load + self.g_out)
    }
    pub fn f_pole(&self) -> f64 {
        (self.g_load + self.g_out) / (2.0 * PI * self.c_total())
    }

    /// ESR zero of the output capacitors (Hz), from their real part at fsw.
    pub fn f_esr(&self) -> f64 {
        let esr = self.y_caps(self.fsw).inv().re;
        1.0 / (2.0 * PI * esr.max(1e-12) * self.c_total())
    }

    /// Main output / COMP at `f`.
    pub fn at(&self, f: f64) -> Cx {
        let y = self.y_caps(f).add(Cx::new(self.g_load + self.g_out, 0.0));
        let mut g = Cx::new(self.gm, 0.0).div(y);
        if let Some(fz) = self.f_rhpz {
            g = g.mul(Cx::new(1.0, -f / fz));
            let fn_ = self.fsw / 2.0;
            let damping = if self.damping.abs() < 1e-6 { 1e-6f64.copysign(self.damping) } else { self.damping };
            g = g.div(Cx::new(1.0 - (f / fn_).powi(2), f / fn_ * PI * damping));
        }
        g
    }
}

/// One frequency of the Bode plot: gains in dB, phases in degrees (unwrapped along the sweep).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodePoint {
    pub f: f64,
    pub plant_db: f64,
    pub plant_deg: f64,
    pub comp_db: f64,
    pub comp_deg: f64,
    pub loop_db: f64,
    pub loop_deg: f64,
}

/// `n` log-spaced points from `f_lo` to `f_hi`.
pub fn bode(plant: &Plant, ctl: &Build, f_lo: f64, f_hi: f64, n: usize) -> Vec<BodePoint> {
    let mut out: Vec<BodePoint> = Vec::with_capacity(n);
    let unwrap = |prev: Option<f64>, deg: f64| match prev {
        Some(p) => deg - 360.0 * ((deg - p) / 360.0).round(),
        None => deg,
    };
    for i in 0..n {
        let f = f_lo * (f_hi / f_lo).powf(i as f64 / (n - 1).max(1) as f64);
        let (p, c) = (plant.at(f), ctl.comp_at(f));
        let t = p.mul(c);
        let last = out.last();
        out.push(BodePoint {
            f,
            plant_db: 20.0 * p.abs().log10(),
            plant_deg: unwrap(last.map(|b| b.plant_deg), p.arg().to_degrees()),
            comp_db: 20.0 * c.abs().log10(),
            comp_deg: unwrap(last.map(|b| b.comp_deg), c.arg().to_degrees()),
            loop_db: 20.0 * t.abs().log10(),
            loop_deg: unwrap(last.map(|b| b.loop_deg), t.arg().to_degrees()),
        });
    }
    out
}

/// Crossover (Hz), phase margin (degrees) and gain margin (dB); `None` where not found in the sweep.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Margins {
    pub fc: Option<f64>,
    pub pm: Option<f64>,
    pub gm: Option<f64>,
}

/// Sweep range for the margins and plots: 10 Hz to fsw (the model holds up to about fsw/2).
pub fn sweep_range(fsw: f64) -> (f64, f64) {
    (10.0, fsw)
}

pub fn margins(points: &[BodePoint]) -> Margins {
    let mut m = Margins::default();
    for w in points.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if m.fc.is_none() && a.loop_db >= 0.0 && b.loop_db < 0.0 {
            let x = a.loop_db / (a.loop_db - b.loop_db);
            m.fc = Some(a.f * (b.f / a.f).powf(x));
            m.pm = Some(180.0 + a.loop_deg + x * (b.loop_deg - a.loop_deg));
        }
        // The phase is unwrapped from the low-frequency integrator (−90°), so −180° is crossed going down.
        if m.gm.is_none() && a.loop_deg > -180.0 && b.loop_deg <= -180.0 {
            let x = (a.loop_deg + 180.0) / (a.loop_deg - b.loop_deg);
            m.gm = Some(-(a.loop_db + x * (b.loop_db - a.loop_db)));
        }
    }
    m
}

/// The loop at one operating point: plant, sweep and margins.
pub fn analyse(spec: &Spec, design: &Design, ctl: &Build, banks: &[Vec<CapPart>], vin: f64, load: f64, n: usize) -> (Plant, Vec<BodePoint>, Margins) {
    let op = operate(spec, design, vin, load);
    let plant = Plant::new(spec, design, &op, ctl, banks);
    let (lo, hi) = sweep_range(spec.fsw);
    let pts = bode(&plant, ctl, lo, hi, n);
    let m = margins(&pts);
    (plant, pts, m)
}

/// Peak voltage at the current-sense pin: Rs·I_pk + the slope ramp at the end of the on-time.
pub fn v_cs_peak(ctl: &Build, op: &OperatingPoint) -> f64 {
    ctl.rs * op.primary.max + ctl.se * op.t_on
}

/// Loss in the current-sense resistor (W).
pub fn sense_loss(rs: f64, op: &OperatingPoint) -> f64 {
    rs * op.primary.rms * op.primary.rms
}

/// Standard E24 values in one decade (E12 = every other one).
const E24: [f64; 24] = [
    1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.8, 2.0, 2.2, 2.4, 2.7, 3.0, 3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6, 6.2, 6.8, 7.5, 8.2, 9.1,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    Down,
    Nearest,
    Up,
}

/// `x` on the E-series (`series`: 12, 24 or 96 values per decade).
pub fn e_series(x: f64, series: usize, round: Round) -> f64 {
    if !(x > 0.0 && x.is_finite()) {
        return x;
    }
    let decade = 10f64.powf(x.log10().floor());
    let values: Vec<f64> = match series {
        12 => E24.iter().step_by(2).copied().collect(),
        96 => (0..96).map(|i| (10f64.powf(i as f64 / 96.0) * 100.0).round() / 100.0).collect(),
        _ => E24.to_vec(),
    };
    let cands: Vec<f64> = [0.1, 1.0, 10.0].iter().flat_map(|m| values.iter().map(move |v| v * m * decade)).collect();
    let pick = match round {
        Round::Down => cands.iter().copied().filter(|v| *v <= x * (1.0 + 1e-9)).fold(f64::NAN, f64::max),
        Round::Up => cands.iter().copied().filter(|v| *v >= x * (1.0 - 1e-9)).fold(f64::NAN, f64::min),
        Round::Nearest => cands.iter().copied().min_by(|a, b| (a / x).ln().abs().total_cmp(&(b / x).ln().abs())).unwrap_or(x),
    };
    if pick.is_nan() { x } else { pick }
}

/// Two significant figures, rounded up.
fn sig2_up(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let p = 10f64.powf(x.log10().floor() - 1.0);
    (x / p * (1.0 - 1e-12)).ceil() * p
}

/// R_FBB range for the divider suggestion and the nominal value ties go to (Ω).
const R_FBB_RANGE: (f64, f64) = (5e3, 20e3);
const R_FBB_NOMINAL: f64 = 10e3;

/// Divider (R_FBB, R_FBT), both E96, whose setpoint V_ref·(1 + R_FBT/R_FBB) is closest to `v_out` (maintainer's design
/// run 2026-10-24: R_FBB fixed at 10k and R_FBT rounded alone set 16 V to 15.90 V; E96 steps are about 2.4 %).
pub fn divider(v_out: f64, v_ref: f64) -> (f64, f64) {
    let ratio = (v_out / v_ref - 1.0).max(0.0);
    let mut best = (f64::INFINITY, R_FBB_NOMINAL, e_series(R_FBB_NOMINAL * ratio, 96, Round::Nearest));
    let decade = (0..96).map(|i| (10f64.powf(i as f64 / 96.0) * 100.0).round() / 100.0);
    for rb in decade.flat_map(|v| [v * 1e3, v * 1e4]) {
        if rb < R_FBB_RANGE.0 * (1.0 - 1e-9) || rb > R_FBB_RANGE.1 * (1.0 + 1e-9) {
            continue;
        }
        let rt = e_series(rb * ratio, 96, Round::Nearest);
        let err = (v_ref * (1.0 + rt / rb) - v_out).abs();
        // Ties (to 0.01 mV): the one nearest the nominal R_FBB.
        if err < best.0 - 1e-5 || ((err - best.0).abs() <= 1e-5 && (rb / R_FBB_NOMINAL).ln().abs() < (best.1 / R_FBB_NOMINAL).ln().abs()) {
            best = (err, rb, rt);
        }
    }
    (best.1, best.2)
}

/// Largest setpoint error (%) before it is flagged.
pub const SETPOINT_ERROR_PCT: f64 = 1.0;

/// What [`suggest`] fills in, and the targets it used.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub rs: f64,
    pub se: f64,
    pub r_fbb: f64,
    pub r_fbt: f64,
    pub r_d: f64,
    pub r_comp: f64,
    pub c_comp: f64,
    pub c_hf: f64,
    /// Crossover target, compensation zero and pole (Hz), at Vin min, full load.
    pub fc: f64,
    pub f_zero: f64,
    pub f_pole: f64,
}

impl Suggestion {
    pub fn apply(&self, ctl: &mut Build) {
        (ctl.rs, ctl.se, ctl.r_fbb, ctl.r_fbt, ctl.r_d) = (self.rs, self.se, self.r_fbb, self.r_fbt, self.r_d);
        (ctl.r_comp, ctl.c_comp, ctl.c_hf) = (self.r_comp, self.c_comp, self.c_hf);
    }

    /// The part values (what gets applied), for the settle guard.
    pub fn same_parts(&self, o: &Suggestion) -> bool {
        [self.rs, self.se, self.r_fbb, self.r_fbt, self.r_d, self.r_comp, self.c_comp, self.c_hf]
            == [o.rs, o.se, o.r_fbb, o.r_fbt, o.r_d, o.r_comp, o.c_comp, o.c_hf]
    }
}

/// Suggested parts, all on standard values, designed at Vin min, full load (largest duty, lowest RHP zero):
/// - Slope compensation for Q = 1 at the sampling pole: Mc = (0.5 + 1/π)/(1 − D) (none needed if Mc ≤ 1,
///   none in DCM). Rs so that the sense peak (with the ramp) is 80 % of the limit (E24, down).
/// - R_fbt for the main output (E96); R_D at 80 % of its headroom limit (E24, down).
/// - Crossover at the lowest of RHPZ/5, fsw/10 and f_opto/2 (optocoupler mode only); the zero R_comp·C_comp on the power stage
///   pole, the pole R_comp·C_hf on the lower of the ESR zero and the RHPZ (at most fsw/2); R_comp for unity
///   loop gain at the crossover (E24), then C_comp, C_hf (E12).
pub fn suggest(spec: &Spec, design: &Design, ctl: &Build, banks: &[Vec<CapPart>]) -> Suggestion {
    let v_main = spec.outputs[spec.main].vout;
    let op = operate(spec, design, spec.vin_min, 1.0);
    let (d, ipk) = (op.duty, op.primary.max);
    let ripple = if op.ccm { op.ripple } else { ipk };
    let mc = if op.ccm { ((0.5 + 1.0 / PI) / (1.0 - d)).max(1.0) } else { 1.0 };
    let rs = e_series(0.8 * ctl.v_cs_max / (ipk + (mc - 1.0) * ripple), 24, Round::Down);
    let se = sig2_up((mc - 1.0) * rs * op.vin / design.lp);
    let (r_fbb, r_fbt) = divider(v_main, ctl.v_ref);
    let r_d_max = ctl.r_d_max(v_main);
    let r_d = if r_d_max > 0.0 { e_series(0.8 * r_d_max, 24, Round::Down) } else { ctl.r_d };
    let mut c = Build { rs, se, r_fbb, r_fbt, r_d, ..ctl.clone() };
    let plant = Plant::new(spec, design, &op, &c, banks);
    let mut fc = spec.fsw / 10.0;
    if ctl.mode == Mode::Opto {
        fc = fc.min(ctl.f_opto / 2.0);
    }
    let mut f_pole = plant.f_esr().min(spec.fsw / 2.0);
    if let Some(fz) = plant.f_rhpz {
        fc = fc.min(fz / 5.0);
        f_pole = f_pole.min(fz);
    }
    let f_zero = plant.f_pole();
    let with_r = |c: &mut Build, r: f64| {
        c.r_comp = r;
        c.c_comp = 1.0 / (2.0 * PI * f_zero * r);
        c.c_hf = 1.0 / (2.0 * PI * f_pole * r);
    };
    // |T(fc)| grows with R_comp (the whole network scales with it): bisect on a log scale.
    let (mut lo, mut hi) = (10f64.ln(), 10e6f64.ln());
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        with_r(&mut c, mid.exp());
        if plant.at(fc).mul(c.comp_at(fc)).abs() > 1.0 { hi = mid } else { lo = mid }
    }
    let r_comp = e_series((0.5 * (lo + hi)).exp(), 24, Round::Nearest);
    Suggestion {
        rs,
        se,
        r_fbb,
        r_fbt,
        r_d,
        r_comp,
        c_comp: e_series(1.0 / (2.0 * PI * f_zero * r_comp), 12, Round::Nearest),
        c_hf: e_series(1.0 / (2.0 * PI * f_pole * r_comp), 12, Round::Nearest),
        fc,
        f_zero,
        f_pole,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NoCrossover { vin: f64, load: f64 },
    PhaseMargin { vin: f64, load: f64, pm: f64 },
    GainMargin { vin: f64, load: f64, gm: f64 },
    /// CCM with Mc·(1 − D) ≤ 0.5: subharmonic oscillation (more slope compensation).
    Subharmonic { vin: f64, load: f64 },
    /// The sense peak reaches the current limit at full load.
    CurrentLimit { vin: f64, v_cs: f64, limit: f64 },
    /// R_D too large for the optocoupler to pull COMP through its range (or no headroom at all).
    LedHeadroom { r_d: f64, r_d_max: f64 },
    /// The divider regulates the main output more than [`SETPOINT_ERROR_PCT`] away from its target.
    Setpoint { v: f64, target: f64 },
}

/// Loads at which the loop is checked (full and 10 %), at Vin min and max.
pub const CHECK_LOADS: [f64; 2] = [1.0, 0.1];
/// Sweep points for the checks.
pub const CHECK_POINTS: usize = 400;

pub fn check(spec: &Spec, design: &Design, ctl: &Build, banks: &[Vec<CapPart>]) -> Vec<Problem> {
    let mut v = Vec::new();
    let v_main = spec.outputs[spec.main].vout;
    let r_d_max = ctl.r_d_max(v_main);
    if ctl.mode == Mode::Opto && ctl.r_d > r_d_max {
        v.push(Problem::LedHeadroom { r_d: ctl.r_d, r_d_max });
    }
    if (ctl.setpoint() / v_main - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Setpoint { v: ctl.setpoint(), target: v_main });
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let op = operate(spec, design, vin, 1.0);
        let v_cs = v_cs_peak(ctl, &op);
        if v_cs > ctl.v_cs_max {
            v.push(Problem::CurrentLimit { vin, v_cs, limit: ctl.v_cs_max });
        }
        for load in CHECK_LOADS {
            let (plant, _, m) = analyse(spec, design, ctl, banks, vin, load, CHECK_POINTS);
            if plant.ccm && plant.damping <= 0.0 {
                v.push(Problem::Subharmonic { vin, load });
            }
            match (m.fc, m.pm) {
                (Some(_), Some(pm)) if pm < PM_MIN => v.push(Problem::PhaseMargin { vin, load, pm }),
                (None, _) => v.push(Problem::NoCrossover { vin, load }),
                _ => {}
            }
            if let Some(gm) = m.gm.filter(|g| *g < GM_MIN) {
                v.push(Problem::GainMargin { vin, load, gm });
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{suggest as stage_suggest, Mode, Output};

    fn spec(vf: f64) -> Spec {
        Spec {
            vin_min: 100.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf }],
            main: 0, extra: None,
        }
    }

    fn banks() -> Vec<Vec<CapPart>> {
        let p = CapPart { name: "C".into(), count: 1, c: 1000e-6, esr: 0.02, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 };
        vec![vec![p.clone()], vec![p]]
    }

    /// COMP voltage for an operating point: Ri·I_pk + Se_c·t_on (the peak-current law the model linearises).
    fn vc(ctl: &Build, op: &OperatingPoint) -> f64 {
        ctl.ri() * op.primary.max + ctl.a_cs * ctl.se * op.t_on
    }

    #[test]
    fn textbook_limit_of_the_ccm_dc_gain_and_pole() {
        // No slope compensation, Lp → ∞ (no ripple), Vf = 0: G0 = R·n·(1 − D) / (Ri·(1 + D)), pole (1 + D)/(R·C).
        let s = spec(0.0);
        let d = Design { lp: 100.0, ..stage_suggest(&s) };
        let mut ctl = Build::new(12.0);
        ctl.se = 0.0;
        let op = operate(&s, &d, 150.0, 1.0);
        let p = Plant::new(&s, &d, &op, &ctl, &banks());
        let n = d.v_r / 12.0;
        // Both outputs referred to the 12 V winding: R = 12² / 58 W.
        let r = 12.0 * 12.0 / 58.0;
        let dd = op.duty;
        let g0 = r * n * (1.0 - dd) / (ctl.ri() * (1.0 + dd));
        assert!((p.dc_gain() / g0 - 1.0).abs() < 1e-5, "{} vs {g0}", p.dc_gain());
        assert!(((p.g_load + p.g_out) * r / (1.0 + dd) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn ccm_partials_match_the_large_signal_model() {
        // gm = ∂i_out/∂vc and g_out/gm = ∂vc/∂V from finite differences of `operate` (independent of the
        // small-signal algebra): load step at fixed voltage, voltage step at fixed load currents.
        let s = spec(0.0);
        let d = stage_suggest(&s);
        let mut ctl = Build::new(12.0);
        ctl.se = 0.2e6;
        let (vin, eps) = (150.0, 1e-6);
        let op = operate(&s, &d, vin, 1.0);
        assert!(op.ccm);
        let p = Plant::new(&s, &d, &op, &ctl, &banks());
        let i_out = |load: f64| 4.0 * load + 2.0 * 5.0 / 12.0 * load; // referred to the 12 V winding
        let op2 = operate(&s, &d, vin, 1.0 + eps);
        let gm = (i_out(1.0 + eps) - i_out(1.0)) / (vc(&ctl, &op2) - vc(&ctl, &op));
        assert!((gm / p.gm - 1.0).abs() < 1e-4, "gm {gm} vs {}", p.gm);
        let mut s3 = s.clone();
        for o in &mut s3.outputs {
            o.vout *= 1.0 + eps;
        }
        let d3 = Design { v_r: d.v_r * (1.0 + eps), ..d };
        let op3 = operate(&s3, &d3, vin, 1.0);
        let dvc_dv = (vc(&ctl, &op3) - vc(&ctl, &op)) / (12.0 * eps);
        assert!((dvc_dv / (p.g_out / p.gm) - 1.0).abs() < 1e-4, "{dvc_dv} vs {}", p.g_out / p.gm);
    }

    #[test]
    fn dcm_partials_and_pole() {
        let s = spec(0.0);
        let d = Design { lp: stage_suggest(&s).lp / 20.0, ..stage_suggest(&s) };
        let mut ctl = Build::new(12.0);
        ctl.se = 0.1e6;
        let (vin, eps) = (300.0, 1e-6);
        let op = operate(&s, &d, vin, 0.5);
        assert!(!op.ccm);
        let p = Plant::new(&s, &d, &op, &ctl, &banks());
        let i_out = |load: f64| (4.0 + 2.0 * 5.0 / 12.0) * load;
        let op2 = operate(&s, &d, vin, 0.5 + eps);
        let gm = (i_out(0.5 + eps) - i_out(0.5)) / (vc(&ctl, &op2) - vc(&ctl, &op));
        assert!((gm / p.gm - 1.0).abs() < 1e-4, "gm {gm} vs {}", p.gm);
        // Resistive load, constant power from the source: g_out = g_load, so the pole is 2/(R·C).
        assert!((p.g_out / p.g_load - 1.0).abs() < 1e-9);
        assert!(p.f_rhpz.is_none() && p.q_p().is_none());
    }

    #[test]
    fn compensator_asymptotes() {
        let mut c = Build::new(12.0);
        (c.r_d, c.r_comp, c.c_comp, c.c_hf, c.f_opto) = (1e3, 20e3, 100e-9, 100e-12, 1e9);
        let k = c.ctr * c.r_pull / c.r_d / c.r_fbt;
        // Low frequency: integrator with C_comp + C_hf; mid band (zero 80 Hz, pole 80 kHz): R_comp.
        let f = 1.0;
        let integ = k / (2.0 * PI * f * (c.c_comp + c.c_hf));
        assert!((c.comp_at(f).abs() / integ - 1.0).abs() < 1e-3);
        assert!((c.comp_at(3e3).abs() / (k * c.r_comp) - 1.0).abs() < 2e-3);
        // The fast lane adds CTR·R_pull/R_D in parallel (in phase) to the mid band.
        c.fast_lane = true;
        let fast = c.ctr * c.r_pull / c.r_d;
        assert!((c.comp_at(3e3).abs() / (k * c.r_comp + fast) - 1.0).abs() < 2e-3);
    }

    #[test]
    fn e_series_rounding() {
        assert_eq!(e_series(0.42, 24, Round::Down), 0.39);
        assert_eq!(e_series(4.65e3, 24, Round::Nearest), 4.7e3);
        assert_eq!(e_series(38.1e3, 96, Round::Nearest), 38.3e3);
        assert!((e_series(2.6e-9, 12, Round::Nearest) - 2.7e-9).abs() < 1e-21);
        assert!((e_series(1.04, 24, Round::Up) - 1.1).abs() < 1e-12);
    }

    #[test]
    fn suggestion_crosses_near_the_target_with_margin() {
        let s = spec(0.5);
        let d = stage_suggest(&s);
        let ctl = Build::new(12.0);
        let g = suggest(&s, &d, &ctl, &banks());
        let mut c = ctl.clone();
        g.apply(&mut c);
        let (plant, _, m) = analyse(&s, &d, &c, &banks(), s.vin_min, 1.0, CHECK_POINTS);
        let fc = m.fc.unwrap();
        // Standard values move the crossover a little.
        assert!((fc / g.fc).ln().abs() < 0.35, "fc {fc} vs target {}", g.fc);
        assert!(plant.q_p().unwrap() < 1.05, "Q {:?}", plant.q_p());
        assert!(m.pm.unwrap() > PM_MIN, "{m:?}");
        assert!(check(&s, &d, &c, &banks()).is_empty(), "{:?}", check(&s, &d, &c, &banks()));
    }

    /// The E96 pair beats rounding R_FBT alone (maintainer's 16 V rail: 53.6k / 10k gave 15.90 V).
    #[test]
    fn divider_pair_is_close() {
        for (v, vr) in [(16.0, EA_VREF), (12.0, TL431_VREF), (5.0, TL431_VREF), (24.0, EA_VREF), (3.3, TL431_VREF)] {
            let (rb, rt) = divider(v, vr);
            let set = vr * (1.0 + rt / rb);
            assert!((set / v - 1.0).abs() < 0.004, "{v} V: {rt} / {rb} -> {set}");
            assert!((rb / 1e3 * 100.0).round() == rb / 1e3 * 100.0 || (rb / 1e4 * 100.0).round() == rb / 1e4 * 100.0, "{rb} on the E96 grid");
            assert!((R_FBB_RANGE.0..=R_FBB_RANGE.1).contains(&rb), "{rb}");
            assert_eq!(e_series(rt, 96, Round::Nearest), rt);
        }
        let (rb, rt) = divider(16.0, EA_VREF);
        // Maintainer's rail: 57.6k / 10.7k, 15.958 V (was 53.6k / 10k, 15.90 V).
        assert_eq!((rb, rt), (10.7e3, 57.6e3));
    }

    /// Error-amplifier modes: the compensator is Z_f/R_fbt alone (no CTR, pull-up, LED or optocoupler pole).
    #[test]
    fn error_amplifier_compensator() {
        let mut c = Build::new(12.0);
        (c.r_comp, c.c_comp, c.c_hf, c.r_d) = (20e3, 100e-9, 100e-12, 1e6);
        let opto = c.comp_at(3e3);
        c.mode = super::Mode::TakeOver;
        let ea = c.comp_at(3e3);
        assert!((ea.abs() / (c.r_comp / c.r_fbt) - 1.0).abs() < 2e-3, "{}", ea.abs());
        assert!((opto.abs() / ea.abs() - c.ctr * c.r_pull / c.r_d).abs() < 0.01);
        // An LED resistor far above the headroom limit is no problem without an optocoupler.
        assert!(c.r_d > c.r_d_max(12.0));
        assert_eq!(super::Mode::Secondary.v_ref(), EA_VREF);
    }

    /// The suggestions work in both error-amplifier modes: the crossover target is not held below half the
    /// optocoupler pole, and the checks pass.
    #[test]
    fn error_amplifier_suggestion_passes_the_checks() {
        let s = spec(0.5);
        let d = stage_suggest(&s);
        for mode in [super::Mode::TakeOver, super::Mode::Secondary] {
            let mut ctl = Build::new(12.0);
            (ctl.mode, ctl.v_ref, ctl.f_opto) = (mode, mode.v_ref(), 1e3);
            let g = suggest(&s, &d, &ctl, &banks());
            assert!(g.fc > ctl.f_opto / 2.0, "{mode:?}: fc {}", g.fc);
            let mut c = ctl.clone();
            g.apply(&mut c);
            assert!((c.setpoint() / 12.0 - 1.0).abs() < 0.004, "{}", c.setpoint());
            assert!(check(&s, &d, &c, &banks()).is_empty(), "{mode:?}: {:?}", check(&s, &d, &c, &banks()));
        }
    }
}
