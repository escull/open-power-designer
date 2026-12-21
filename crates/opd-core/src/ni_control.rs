// SPDX-License-Identifier: GPL-3.0-or-later
//! Control loop of the non-isolated stages (slice 2, tab 7): peak current mode or voltage mode, an op-amp or a
//! transconductance (gm) error amplifier, type II or type III compensation, Bode plots, margins and suggested parts.
//! Design note `design/ni_control.md` (assumptions C1-C12). SI units.
//!
//! Power stage (control → output), small-signal at one operating point:
//! - Voltage mode, CCM: the canonical averaged model (Erickson & Maksimović, ch. 7-8):
//!   G_vd = e(s)·M·Z_o / (Z_o + s·L_e + R_e), Z_o = R ∥ Z_C (the tab 5 output bank), divided by the ramp V_m.
//!   buck: e·M = Vin, L_e = L; boost: e·M = V/D'·(1 − s·L/(D'²R)), L_e = L/D'²; inverting: e·M = V/(D·D')·(1 −
//!   s·D·L/(D'²R)), L_e = L/D'². R_e = the stage's series loss resistance (referred like L).
//! - Peak current mode (CCM and DCM) and voltage mode in DCM: the stage as a current source g_m·v_c into the load,
//!   its own output conductance g_out and the output bank; g_m and g_out are derivatives of the steady-state
//!   output current (own derivation, below), with the RHP zero (boost, inverting, CCM) and, in current mode CCM,
//!   the sampling double pole at fsw/2 with Q = 1/(π·(m_c·D' − 0.5)) (Ridley).
//! - Compensator: Z_f = (R_c + 1/sC_c) ∥ 1/sC_hf. Op-amp: Z_f / Z_t; gm amplifier: g_m,ea·Z_f·R_b/(R_b + Z_t), with
//!   Z_t = R_t ∥ (R_ff + 1/sC_ff) (the feed-forward branch makes it type III; none when C_ff = 0).

use std::f64::consts::PI;

use crate::capacitors::{CapPart, Cx};
use crate::control::{divider, e_series, margins, sweep_range, BodePoint, Margins, Round, GM_MIN, PM_MIN, SETPOINT_ERROR_PCT};
use crate::nonisolated::{operate, Point, Spec};
use crate::topology::Topology;

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    PeakCurrent,
    Voltage,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::PeakCurrent, Mode::Voltage];
    pub fn name(self) -> &'static str {
        match self {
            Mode::PeakCurrent => "Peak current mode",
            Mode::Voltage => "Voltage mode",
        }
    }
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Amp {
    /// Transconductance amplifier, network from COMP to ground (most integrated controllers).
    #[default]
    Gm,
    /// Voltage-feedback op-amp, network from its output to its inverting input.
    OpAmp,
}

impl Amp {
    pub const ALL: [Amp; 2] = [Amp::Gm, Amp::OpAmp];
    pub fn name(self) -> &'static str {
        match self {
            Amp::Gm => "Transconductance (gm)",
            Amp::OpAmp => "Op-amp",
        }
    }
}

/// Everything the user chooses for the loop. [`suggest`] fills rs, se, the divider and the network.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub mode: Mode,
    pub amp: Amp,
    /// Current mode: sense resistor (Ω), gain from it to COMP (R_i = a_cs·R_s, COMP volts per inductor ampere),
    /// the current limit at the sense input (V) and the slope-compensation ramp at the sense input (V/s).
    pub rs: f64,
    pub a_cs: f64,
    pub v_cs_max: f64,
    pub se: f64,
    /// Voltage mode: PWM ramp amplitude (V).
    pub v_ramp: f64,
    /// Error amplifier: reference (V) and transconductance (S, gm amplifier only).
    pub v_ref: f64,
    pub gm_ea: f64,
    /// Divider from the output (Ω): top, bottom.
    pub r_fbt: f64,
    pub r_fbb: f64,
    /// Network: R_c + C_c with C_hf across; feed-forward R_ff + C_ff across R_fbt (C_ff = 0: none, type II).
    pub r_comp: f64,
    pub c_comp: f64,
    pub c_hf: f64,
    pub r_ff: f64,
    pub c_ff: f64,
    /// Controller limits (C13): largest duty cycle, shortest on-time and off-time of the switch (s). Tab 2 checks
    /// the duty against `d_max`, [`check`] the times; the LTspice controller uses `d_max`.
    #[cfg_attr(feature = "serde", serde(default = "default_d_max"))]
    pub d_max: f64,
    #[cfg_attr(feature = "serde", serde(default = "default_t_on_min"))]
    pub t_on_min: f64,
    #[cfg_attr(feature = "serde", serde(default = "default_t_off_min"))]
    pub t_off_min: f64,
}

/// Starting controller limits (C13, GUESS: typical integrated controllers at a few hundred kHz).
pub const D_MAX_DEFAULT: f64 = 0.9;
pub const T_ON_MIN_DEFAULT: f64 = 100e-9;
pub const T_OFF_MIN_DEFAULT: f64 = 200e-9;

#[cfg(feature = "serde")]
fn default_d_max() -> f64 {
    D_MAX_DEFAULT
}
#[cfg(feature = "serde")]
fn default_t_on_min() -> f64 {
    T_ON_MIN_DEFAULT
}
#[cfg(feature = "serde")]
fn default_t_off_min() -> f64 {
    T_OFF_MIN_DEFAULT
}

impl Build {
    /// Starting values (C11, GUESS: a typical integrated controller: 0.8 V reference, gm 1 mS, 1 V ramp, 0.2 V
    /// current limit); the suggestions fill in the parts.
    pub fn new(vout: f64) -> Self {
        let (r_fbb, r_fbt) = divider(vout, 0.8);
        Build {
            mode: Mode::PeakCurrent,
            amp: Amp::Gm,
            rs: 0.02,
            a_cs: 1.0,
            v_cs_max: 0.2,
            se: 0.0,
            v_ramp: 1.0,
            v_ref: 0.8,
            gm_ea: 1e-3,
            r_fbt,
            r_fbb,
            r_comp: 10e3,
            c_comp: 10e-9,
            c_hf: 100e-12,
            r_ff: 0.0,
            c_ff: 0.0,
            d_max: D_MAX_DEFAULT,
            t_on_min: T_ON_MIN_DEFAULT,
            t_off_min: T_OFF_MIN_DEFAULT,
        }
    }

    pub fn setpoint(&self) -> f64 {
        self.v_ref * (1.0 + self.r_fbt / self.r_fbb)
    }

    pub fn ri(&self) -> f64 {
        self.a_cs * self.rs
    }

    /// Compensator COMP / Vout (the negative sign of the feedback left out).
    pub fn comp_at(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        let par = |a: Cx, b: Cx| a.mul(b).div(a.add(b));
        let zc = Cx::new(self.r_comp, -1.0 / (w * self.c_comp));
        let zf = if self.c_hf > 0.0 { par(zc, Cx::new(0.0, -1.0 / (w * self.c_hf))) } else { zc };
        let rt = Cx::new(self.r_fbt, 0.0);
        let zt = if self.c_ff > 0.0 { par(rt, Cx::new(self.r_ff, -1.0 / (w * self.c_ff))) } else { rt };
        match self.amp {
            Amp::OpAmp => zf.div(zt),
            Amp::Gm => {
                let rb = Cx::new(self.r_fbb, 0.0);
                zf.scale(self.gm_ea).mul(rb.div(rb.add(zt)))
            }
        }
    }
}

/// Inductor voltages (on, off) of the stage at `vin`, output magnitude `vout`, with the fed-back loss drop `vx`
/// (`Point::v_x`, 0 for the ideal stage) on the inductor path in both phases, as `nonisolated::operate` has it.
fn volts(spec: &Spec, vin: f64, vout: f64, vx: f64) -> (f64, f64) {
    let vf = if spec.topology == Topology::SyncBuck { 0.0 } else { spec.vf };
    let (a, b) = match spec.topology {
        Topology::Buck | Topology::SyncBuck => (vin - vout, vout + vf),
        Topology::Boost => (vin, vout + vf - vin),
        _ => (vin, vout + vf),
    };
    (a - vx, b + vx)
}

/// Output current from a triangle of peak `ipk` lasting t_on + t_off in each period (DCM).
fn io_dcm(spec: &Spec, ipk: f64, t_on: f64, t_off: f64) -> f64 {
    let conducting = if matches!(spec.topology, Topology::Buck | Topology::SyncBuck) { t_on + t_off } else { t_off };
    0.5 * ipk * conducting * spec.fsw
}

/// Steady-state output current in peak current mode at COMP voltage `vc` (C3): CCM from the peak minus half the
/// ripple and the slope ramp; DCM from the triangle.
fn io_cm(spec: &Spec, l: f64, vin: f64, vout: f64, vx: f64, vc: f64, ri: f64, sec: f64, ccm: bool) -> f64 {
    let ts = 1.0 / spec.fsw;
    let (a, b) = volts(spec, vin, vout, vx);
    if ccm {
        let d = b / (a + b);
        let il = (vc - sec * d * ts) / ri - a * d * ts / (2.0 * l);
        if matches!(spec.topology, Topology::Buck | Topology::SyncBuck) { il } else { il * (1.0 - d) }
    } else {
        let t_on = vc / (ri * a / l + sec);
        let ipk = a * t_on / l;
        io_dcm(spec, ipk, t_on, ipk * l / b)
    }
}

/// Steady-state output current in voltage mode, DCM, at duty `d`.
fn io_vm_dcm(spec: &Spec, l: f64, vin: f64, vout: f64, vx: f64, d: f64) -> f64 {
    let (a, b) = volts(spec, vin, vout, vx);
    let t_on = d / spec.fsw;
    let ipk = a * t_on / l;
    io_dcm(spec, ipk, t_on, ipk * l / b)
}

/// The forward active clamp's inner loop in current mode (`design/forward_control.md` G9): the sensed current holds
/// the magnetising current, whose average moves with the duty through the Lm–C_clamp resonance,
/// î_m/d̂ = (Vin + V_c)·sC / (s²·Lm·C + s·r_m·C + (1 − D)²); it acts as an error R_i·n·î_m on COMP, and the duty follows
/// the output side, d̂ = ((sL + R)/Z_o + 1)·v̂_o / (Vin/n).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClampLoop {
    pub lm: f64,
    pub c: f64,
    /// Damping of the magnetising branch (Ω).
    pub r_m: f64,
    pub d: f64,
    /// Vin + V_c (V), R_i·n = a_cs·R_s (V/A on the primary), Vin/n (V).
    pub v_sum: f64,
    pub ri_n: f64,
    pub vg: f64,
}

/// The impedance at the converter's input node looking back into the input filter and the bulk bank (Ω, complex, a
/// function of frequency). Shared (cheap to clone); two are equal only if they are the same function.
#[derive(Clone)]
pub struct ZSource(pub std::sync::Arc<dyn Fn(f64) -> Cx + Send + Sync>);

impl ZSource {
    pub fn new(f: impl Fn(f64) -> Cx + Send + Sync + 'static) -> Self {
        ZSource(std::sync::Arc::new(f))
    }
    pub fn at(&self, f: f64) -> Cx {
        (self.0)(f)
    }
}

impl std::fmt::Debug for ZSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ZSource")
    }
}

impl PartialEq for ZSource {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The active clamp in voltage mode with the input filter behind the bus (`design/forward_control.md` G13): the
/// duty moves the magnetising current through the Lm–C_clamp resonance (G11), that moves the input current, and the
/// filter's output impedance turns it into a bus voltage that the stage passes to the output (D·v̂_bus/n). Near the
/// resonance and the filter's own the loop gets a gain dip and a phase drop that the stage alone does not have.
#[derive(Debug, Clone, PartialEq)]
pub struct ClampSource {
    pub lm: f64,
    pub c: f64,
    pub r_m: f64,
    pub d: f64,
    /// Bus voltage Vin (V), clamp capacitor voltage V_c (V), turns ratio, output current (A).
    pub vb: f64,
    pub v_c: f64,
    pub n: f64,
    pub i_load: f64,
    pub z_in: ZSource,
}

impl ClampSource {
    /// The bus voltage's response to the duty at `f` (V per unit d̂): v̂_b = −Z_b·N / (1 + Z_b·K), with the
    /// magnetising current î_m = G_m·(Vin + V_c + D·v̂_b), G_m = sC/(s²Lm·C + s·r_m·C + (1 − D)²), the input current
    /// î_in = D·î_m + (D/n)·î_L + I_L/n·d̂, and î_L = (D·v̂_b + Vin·d̂)/(n·(Z_L + Z_o)); `z_lo` is Z_L + Z_o.
    pub fn bus_gain(&self, f: f64, z_lo: Cx) -> Cx {
        let s = Cx::new(0.0, 2.0 * PI * f);
        let (d, n) = (self.d, self.n);
        let g_m = s.scale(self.c).div(s.mul(s).scale(self.lm * self.c).add(s.scale(self.r_m * self.c)).add(Cx::new((1.0 - d).powi(2), 0.0)));
        let inv_lo = z_lo.inv().scale(1.0 / (n * n));
        let top = g_m.scale(d * (self.vb + self.v_c)).add(inv_lo.scale(d * self.vb)).add(Cx::new(self.i_load / n, 0.0));
        let k = g_m.scale(d * d).add(inv_lo.scale(d * d));
        let zb = self.z_in.at(f);
        zb.mul(top).scale(-1.0).div(Cx::ONE.add(zb.mul(k)))
    }
}

/// The power stage at one operating point, from COMP to the output (magnitude).
#[derive(Debug, Clone)]
pub struct Plant {
    pub topology: Topology,
    pub mode: Mode,
    pub ccm: bool,
    pub vin: f64,
    pub vout: f64,
    pub d: f64,
    pub l: f64,
    /// DC load resistance Vout / Io (Ω) and the series loss resistance of the stage (Ω, C5).
    pub r_load: f64,
    pub r_s: f64,
    pub fsw: f64,
    pub v_ramp: f64,
    /// Current-source model: output amperes per COMP volt and its output conductance (S).
    pub gm: f64,
    pub g_out: f64,
    pub f_rhpz: Option<f64>,
    /// Current mode CCM: m_c·D' − 0.5 (≤ 0: subharmonic oscillation) and m_c = 1 + S_e/S_n.
    pub damping: f64,
    pub mc: f64,
    pub caps: Vec<CapPart>,
    /// The forward active clamp's inner loop (current mode, CCM); `None` elsewhere.
    pub clamp: Option<ClampLoop>,
    /// The forward active clamp with its input filter, voltage mode CCM (G13); `None` elsewhere.
    pub source: Option<ClampSource>,
}

impl Plant {
    /// `p`: the stage at the operating point (with the fed-back losses); `l`: the inductance it runs at; `r_s`:
    /// series loss resistance for the voltage-mode damping.
    pub fn new(spec: &Spec, p: &Point, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64) -> Plant {
        let (vin, vout) = (p.vin, spec.vout);
        let io = p.iout.max(1e-6 * spec.iout.max(1e-3));
        let ri = ctl.ri();
        let sec = ctl.a_cs * ctl.se;
        let (a, _) = volts(spec, vin, vout, p.v_x);
        let mc = if ri > 0.0 { 1.0 + sec / (ri * a / l) } else { 1.0 };
        let d = p.duty;
        let h = 1e-6;
        let (gm, g_out) = match ctl.mode {
            Mode::PeakCurrent => {
                let vc = ri * p.inductor.max + sec * p.t_on;
                let f = |vc: f64, vo: f64| io_cm(spec, l, vin, vo, p.v_x, vc, ri, sec, p.ccm);
                let dv = h * vc.abs().max(1e-3);
                let dvo = h * vout;
                ((f(vc + dv, vout) - f(vc - dv, vout)) / (2.0 * dv), -(f(vc, vout + dvo) - f(vc, vout - dvo)) / (2.0 * dvo))
            }
            Mode::Voltage => {
                let f = |d: f64, vo: f64| io_vm_dcm(spec, l, vin, vo, p.v_x, d);
                let dvo = h * vout;
                ((f(d + h, vout) - f(d - h, vout)) / (2.0 * h) / ctl.v_ramp, -(f(d, vout + dvo) - f(d, vout - dvo)) / (2.0 * dvo))
            }
        };
        Plant {
            topology: spec.topology,
            mode: ctl.mode,
            ccm: p.ccm,
            vin,
            vout,
            d,
            l,
            r_load: vout / io,
            r_s,
            fsw: spec.fsw,
            v_ramp: ctl.v_ramp,
            gm,
            g_out,
            f_rhpz: p.f_rhpz,
            damping: mc * (1.0 - d) - 0.5,
            mc,
            caps: caps.to_vec(),
            clamp: None,
            source: None,
        }
    }

    pub fn y_caps(&self, f: f64) -> Cx {
        self.caps.iter().map(|p| p.z(f, false).inv()).fold(Cx::new(0.0, 0.0), Cx::add)
    }

    pub fn c_total(&self) -> f64 {
        self.caps.iter().map(|p| p.c * p.count as f64).sum()
    }

    /// ESR zero of the output bank (Hz), from its real part at fsw.
    pub fn f_esr(&self) -> f64 {
        let esr = self.y_caps(self.fsw).inv().re;
        1.0 / (2.0 * PI * esr.max(1e-12) * self.c_total())
    }

    /// Effective inductance of the canonical model (H): L (buck), L/D'² (boost, inverting).
    pub fn l_e(&self) -> f64 {
        match self.topology {
            Topology::Buck | Topology::SyncBuck => self.l,
            _ => self.l / (1.0 - self.d).powi(2),
        }
    }

    /// LC resonance of the voltage-mode CCM stage (Hz).
    pub fn f0(&self) -> f64 {
        1.0 / (2.0 * PI * (self.l_e() * self.c_total()).sqrt())
    }

    /// Low-frequency pole of the current-source model (Hz).
    pub fn f_pole(&self) -> f64 {
        (1.0 / self.r_load + self.g_out) / (2.0 * PI * self.c_total())
    }

    /// Q of the sampling double pole (current mode CCM; `None` otherwise or when unstable).
    pub fn q_p(&self) -> Option<f64> {
        (self.mode == Mode::PeakCurrent && self.ccm && self.damping > 0.0).then(|| 1.0 / (PI * self.damping))
    }

    /// Whether the voltage-mode CCM (canonical LC) model applies.
    pub fn canonical(&self) -> bool {
        self.mode == Mode::Voltage && self.ccm
    }

    /// Output / COMP at `f`, with the active clamp's inner loop closed when there is one: P / (1 + T_in).
    pub fn at(&self, f: f64) -> Cx {
        let p = self.base_at(f);
        match self.inner_with(p, f) {
            Some(t) => p.div(Cx::ONE.add(t)),
            None => p,
        }
    }

    /// The active clamp's inner loop gain T_in at `f` (`None` without one).
    pub fn inner_at(&self, f: f64) -> Option<Cx> {
        self.inner_with(self.base_at(f), f)
    }

    fn inner_with(&self, p: Cx, f: f64) -> Option<Cx> {
        let c = self.clamp?;
        let s = Cx::new(0.0, 2.0 * PI * f);
        let g_md = s.scale(c.v_sum * c.c).div(s.mul(s).scale(c.lm * c.c).add(s.scale(c.r_m * c.c)).add(Cx::new((1.0 - c.d).powi(2), 0.0)));
        let zo = self.y_caps(f).add(Cx::new(1.0 / self.r_load, 0.0)).inv();
        let k = Cx::new(self.r_s, 2.0 * PI * f * self.l).div(zo).add(Cx::ONE).scale(1.0 / c.vg);
        Some(p.mul(g_md).mul(k).scale(c.ri_n))
    }

    /// The stage without the clamp's inner loop.
    fn base_at(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        if self.canonical() {
            let dp = 1.0 - self.d;
            let (em0, re) = match self.topology {
                Topology::Buck | Topology::SyncBuck => (self.vin, self.r_s),
                Topology::Boost => (self.vout / dp, self.r_s / (dp * dp)),
                _ => (self.vout / (self.d * dp), self.r_s / (dp * dp)),
            };
            let rhp = self.f_rhpz.map_or(Cx::ONE, |fz| Cx::new(1.0, -f / fz));
            let zo = self.y_caps(f).add(Cx::new(1.0 / self.r_load, 0.0)).inv();
            let zl = Cx::new(re, w * self.l_e());
            let em = match &self.source {
                Some(src) => Cx::new(em0, 0.0).add(src.bus_gain(f, zo.add(zl)).scale(src.d / src.n)),
                None => Cx::new(em0, 0.0),
            };
            return rhp.mul(em).scale(1.0 / self.v_ramp).mul(zo).div(zo.add(zl));
        }
        let y = self.y_caps(f).add(Cx::new(1.0 / self.r_load + self.g_out, 0.0));
        let mut g = Cx::new(self.gm, 0.0).div(y);
        if self.ccm {
            if let Some(fz) = self.f_rhpz {
                g = g.mul(Cx::new(1.0, -f / fz));
            }
            if self.mode == Mode::PeakCurrent {
                let fn_ = self.fsw / 2.0;
                let damping = if self.damping.abs() < 1e-6 { 1e-6f64.copysign(self.damping) } else { self.damping };
                g = g.div(Cx::new(1.0 - (f / fn_).powi(2), f / fn_ * PI * damping));
            }
        }
        g
    }
}

/// `n` log-spaced points from `f_lo` to `f_hi` (phases unwrapped along the sweep).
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

/// The loop at one operating point: plant, sweep and margins. `r_s`: series loss resistance (C5).
pub fn analyse(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64, vin: f64, load: f64, n: usize) -> (Plant, Vec<BodePoint>, Margins) {
    let p = operate(spec, l, vin, load);
    let plant = Plant::new(spec, &p, l, ctl, caps, r_s);
    let (lo, hi) = sweep_range(spec.fsw);
    let pts = bode(&plant, ctl, lo, hi, n);
    let m = margins(&pts);
    (plant, pts, m)
}

/// Peak voltage at the current-sense input: R_s·I_pk + the slope ramp at the end of the on-time.
pub fn v_cs_peak(ctl: &Build, p: &Point) -> f64 {
    ctl.rs * p.inductor.max + ctl.se * p.t_on
}

/// Loss in the sense resistor, in the switch path (W; C10).
pub fn sense_loss(rs: f64, p: &Point) -> f64 {
    rs * p.switch.rms * p.switch.rms
}

/// What [`suggest`] fills in, and the targets it used (at Vin min, full load).
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub rs: f64,
    pub se: f64,
    pub r_fbb: f64,
    pub r_fbt: f64,
    pub r_comp: f64,
    pub c_comp: f64,
    pub c_hf: f64,
    pub r_ff: f64,
    pub c_ff: f64,
    /// Crossover target; compensator zeros and poles (Hz; fz2 / fp1 only for type III).
    pub fc: f64,
    pub fz1: f64,
    pub fp2: f64,
    pub fz2: Option<f64>,
    pub fp1: Option<f64>,
    /// The input voltage the network was designed at (V; C14).
    pub vin: f64,
}

impl Suggestion {
    pub fn apply(&self, c: &mut Build) {
        (c.rs, c.se, c.r_fbb, c.r_fbt) = (self.rs, self.se, self.r_fbb, self.r_fbt);
        (c.r_comp, c.c_comp, c.c_hf, c.r_ff, c.c_ff) = (self.r_comp, self.c_comp, self.c_hf, self.r_ff, self.c_ff);
    }
}

/// Lowest RHP zero over the full-load corners (Hz; `None` for the buck or in DCM).
pub fn rhpz_min(spec: &Spec, l: f64) -> Option<f64> {
    [spec.vin_min, spec.vin_max].iter().filter_map(|&v| operate(spec, l, v, 1.0).f_rhpz).reduce(f64::min)
}

/// Feed-forward branch across R_fbt for a zero at `fz` and a pole at `fp` (fp > fz): (R_ff, C_ff). The pole/zero
/// ratio it can reach is limited by the divider for the gm amplifier ((R_t + R_b)/R_b), then R_ff = 0.
fn feed_forward(c: &Build, fz: f64, fp: f64) -> (f64, f64) {
    let rt = c.r_fbt;
    let rp = match c.amp {
        Amp::OpAmp => 0.0,
        Amp::Gm => rt * c.r_fbb / (rt + c.r_fbb),
    };
    let k = (fp / fz).max(1.0 + 1e-6);
    // k = (R_t + R_ff)/(R_ff + R_p) → R_ff = (R_t − k·R_p)/(k − 1), at least 0.
    let r_ff = ((rt - k * rp) / (k - 1.0)).max(0.0);
    // No divider (a 0 Ω top resistor, an output of a millivolt): nothing to put the branch across.
    if !(rt + r_ff > 0.0) || !fz.is_finite() || fz <= 0.0 {
        return (0.0, 0.0);
    }
    let c_ff = 1.0 / (2.0 * PI * fz * (rt + r_ff));
    (r_ff, c_ff)
}

/// Suggested parts, designed at Vin min, full load (C8):
/// - current mode: slope compensation for Q = 1 at the sampling pole, m_c = (0.5 + 1/π)/D' (none if ≤ 1, none in
///   DCM); R_s for a sense peak of 80 % of the limit (E24, down);
/// - divider for the output (E96 pair);
/// - crossover at the lower of fsw/10 and the lowest RHP zero / 5;
/// - current mode (type II): zero on the stage's low-frequency pole, pole on the lower of the ESR zero, the RHP
///   zero and fsw/2;
/// - voltage mode (type III): both zeros at the LC resonance (one at half of it), poles at the lower of the ESR
///   zero and the RHP zero, and at fsw/2;
/// - R_c for unity loop gain at the crossover (the network scales with it; E24), then the capacitors (E12).
pub fn suggest(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64) -> Suggestion {
    let p = operate(spec, l, spec.vin_min, 1.0);
    let (a, _) = volts(spec, p.vin, spec.vout, p.v_x);
    let mut c = ctl.clone();
    let (mut rs, mut se) = (ctl.rs, ctl.se);
    if ctl.mode == Mode::PeakCurrent {
        let ripple = if p.ccm { p.inductor.max - p.inductor.min } else { p.inductor.max };
        let mc = if p.ccm { ((0.5 + 1.0 / PI) / (1.0 - p.duty)).max(1.0) } else { 1.0 };
        rs = e_series(0.8 * ctl.v_cs_max / (p.inductor.max + (mc - 1.0) * ripple), 24, Round::Down);
        // Sense-pin slope of the on-time current: R_s·a/L.
        let s = (mc - 1.0) * rs * a / l;
        se = if s > 0.0 { e_series(s, 24, Round::Up) } else { 0.0 };
    }
    let (r_fbb, r_fbt) = divider(spec.vout, ctl.v_ref);
    (c.rs, c.se, c.r_fbb, c.r_fbt) = (rs, se, r_fbb, r_fbt);
    let rhpz = rhpz_min(spec, l);
    let mut plant = Plant::new(spec, &p, l, &c, caps, r_s);
    if plant.canonical() {
        // Voltage mode CCM (C14): the modulator gain changes with Vin (no input feed-forward), so the network is
        // designed at the input corner where the stage's (modulator) gain is highest: Vin max for the buck (gain ∝
        // Vin), Vin min for the boost and inverting stages (V/D', V/(D·D')). Elsewhere the crossover only falls.
        let other = Plant::new(spec, &operate(spec, l, spec.vin_max, 1.0), l, &c, caps, r_s);
        plant = higher_gain(plant, other);
    }
    let mut g = network(&plant, &c, rhpz);
    g.vin = plant.vin;
    g
}

/// The crossover the suggestion aims for: fsw/10, at most a fifth of the lowest RHP zero (C9).
pub fn crossover_target(fsw: f64, rhpz: Option<f64>) -> f64 {
    rhpz.map_or(fsw / 10.0, |fz| (fsw / 10.0).min(fz / 5.0))
}

/// Of two voltage-mode CCM plants, the one with the higher low-frequency (modulator) gain; `a` when `b` is not
/// canonical. (Not at the crossover: near the LC resonance its peak would decide.)
pub fn higher_gain(a: Plant, b: Plant) -> Plant {
    if b.canonical() && b.at(1e-3).abs() > a.at(1e-3).abs() { b } else { a }
}

/// The compensator for `plant` with the sense parts and the divider already in `ctl` (steps 3-6 of [`suggest`]):
/// crossover, zeros and poles, R_c for unity loop gain at the crossover, standard values. `rhpz`: the lowest RHP zero
/// of the full-load corners (`None`: none).
pub fn network(plant: &Plant, ctl: &Build, rhpz: Option<f64>) -> Suggestion {
    network_below(plant, ctl, rhpz, None, None)
}

/// [`network`] with the crossover kept at or below `fc_max` and the current-mode type II's high-frequency pole at or
/// below `fp_max` (Hz; `None`: the usual targets).
pub fn network_below(plant: &Plant, ctl: &Build, rhpz: Option<f64>, fc_max: Option<f64>, fp_max: Option<f64>) -> Suggestion {
    let mut c = ctl.clone();
    let fsw = plant.fsw;
    let fc = crossover_target(fsw, rhpz).min(fc_max.unwrap_or(f64::INFINITY));
    let hf = plant.f_esr().min(fsw / 2.0).min(rhpz.unwrap_or(f64::INFINITY)).min(fp_max.unwrap_or(f64::INFINITY));
    let (fz1, fp2, fz2, fp1) = if plant.canonical() {
        let f0 = plant.f0();
        // Type III's first pole on the ESR zero (at most fsw/2), not on the RHP zero: a pole there costs about 11° at
        // a crossover of a fifth of it, and the voltage-mode crossover is already squeezed between f0 and RHPZ/5.
        let fp1 = plant.f_esr().min(fsw / 2.0).max(1.5 * f0).min(fp_max.unwrap_or(f64::INFINITY));
        (0.5 * f0, (fsw / 2.0).min(fp_max.unwrap_or(f64::INFINITY)), Some(f0), Some(fp1))
    } else {
        (plant.f_pole(), hf, None, None)
    };
    (c.r_ff, c.c_ff) = match (fz2, fp1) {
        (Some(z), Some(pl)) => feed_forward(&c, z, pl),
        _ => (0.0, 0.0),
    };
    let with_r = |c: &mut Build, r: f64| {
        c.r_comp = r;
        c.c_comp = 1.0 / (2.0 * PI * fz1 * r);
        c.c_hf = 1.0 / (2.0 * PI * fp2 * r);
    };
    // |T(fc)| grows with R_c (Z_f scales with it at fixed time constants): bisect on a log scale.
    let (mut lo, mut hi) = (1f64.ln(), 100e6f64.ln());
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        with_r(&mut c, mid.exp());
        if plant.at(fc).mul(c.comp_at(fc)).abs() > 1.0 { hi = mid } else { lo = mid }
    }
    let r_comp = e_series((0.5 * (lo + hi)).exp(), 24, Round::Nearest);
    Suggestion {
        rs: c.rs,
        se: c.se,
        r_fbb: c.r_fbb,
        r_fbt: c.r_fbt,
        r_comp,
        c_comp: e_series(1.0 / (2.0 * PI * fz1 * r_comp), 12, Round::Nearest),
        c_hf: e_series(1.0 / (2.0 * PI * fp2 * r_comp), 12, Round::Nearest),
        r_ff: if c.r_ff > 0.0 { e_series(c.r_ff, 24, Round::Nearest) } else { 0.0 },
        c_ff: if c.c_ff > 0.0 { e_series(c.c_ff, 12, Round::Nearest) } else { 0.0 },
        fc,
        fz1,
        fp2,
        fz2,
        fp1,
        vin: plant.vin,
    }
}

/// A phase margin for a message: whole degrees, one decimal when it rounds to the limit while below it
/// (44.97° read "45° (at least 45°)").
pub fn pm_text(pm: f64) -> String {
    if pm < PM_MIN && pm.round() >= PM_MIN {
        format!("{pm:.1}")
    } else {
        format!("{pm:.0}")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NoCrossover { vin: f64, load: f64 },
    PhaseMargin { vin: f64, load: f64, pm: f64 },
    GainMargin { vin: f64, load: f64, gm: f64 },
    /// Current mode CCM with m_c·D' ≤ 0.5.
    Subharmonic { vin: f64, load: f64 },
    CurrentLimit { vin: f64, v_cs: f64, limit: f64 },
    /// Crossover above a third of the RHP zero (C9).
    NearRhpz { vin: f64, load: f64, fc: f64, f_rhpz: f64 },
    Setpoint { v: f64, target: f64 },
    /// The switch's on-time or off-time below the controller's minimum (C13).
    MinOnTime { vin: f64, load: f64, t_on: f64, limit: f64 },
    MinOffTime { vin: f64, load: f64, t_off: f64, limit: f64 },
    /// SEPIC, peak current mode: a complex pole of the stage with the current loop closed (the C1 resonance) with a damping ratio below the
    /// minimum (< 0: growing oscillation) that the loop gain does not show; `esr`: the C1 series resistance that would damp it (Ω).
    ResonanceUnstable { vin: f64, load: f64, f: f64, zeta: f64, esr: Option<f64>, damper: Option<crate::sepic::Damper> },
}

/// Loads at which the loop is checked (full and 10 %), at Vin min and max; sweep points for the checks.
pub const CHECK_LOADS: [f64; 2] = [1.0, 0.1];
pub const CHECK_POINTS: usize = 400;
/// Largest crossover / RHP zero ratio before it is flagged.
pub const RHPZ_RATIO_MAX: f64 = 1.0 / 3.0;

pub fn check(spec: &Spec, l: f64, ctl: &Build, caps: &[CapPart], r_s: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if (ctl.setpoint() / spec.vout - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Setpoint { v: ctl.setpoint(), target: spec.vout });
    }
    for vin in [spec.vin_min, spec.vin_max] {
        if ctl.mode == Mode::PeakCurrent {
            let p = operate(spec, l, vin, 1.0);
            let v_cs = v_cs_peak(ctl, &p);
            if v_cs > ctl.v_cs_max {
                v.push(Problem::CurrentLimit { vin, v_cs, limit: ctl.v_cs_max });
            }
        }
        for load in CHECK_LOADS {
            // Controller timing (C13): the switch's off-time is the whole period after the on-time (DCM included).
            let p = operate(spec, l, vin, load);
            if p.t_on.is_finite() && p.t_on < ctl.t_on_min {
                v.push(Problem::MinOnTime { vin, load, t_on: p.t_on, limit: ctl.t_on_min });
            }
            let t_off = 1.0 / spec.fsw - p.t_on;
            if t_off.is_finite() && t_off < ctl.t_off_min {
                v.push(Problem::MinOffTime { vin, load, t_off, limit: ctl.t_off_min });
            }
            let (plant, _, m) = analyse(spec, l, ctl, caps, r_s, vin, load, CHECK_POINTS);
            v.extend(loop_problems(&plant, &m, vin, load));
        }
    }
    v
}

/// The checks of the loop at one point: subharmonic oscillation, no crossover, the margins, a crossover near the RHP
/// zero.
pub fn loop_problems(plant: &Plant, m: &Margins, vin: f64, load: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if plant.mode == Mode::PeakCurrent && plant.ccm && plant.damping <= 0.0 {
        v.push(Problem::Subharmonic { vin, load });
    }
    match (m.fc, m.pm) {
        (None, _) => v.push(Problem::NoCrossover { vin, load }),
        (Some(fc), Some(pm)) => {
            if pm < PM_MIN {
                v.push(Problem::PhaseMargin { vin, load, pm });
            }
            if let Some(fz) = plant.f_rhpz.filter(|_| plant.ccm) {
                if fc > RHPZ_RATIO_MAX * fz {
                    v.push(Problem::NearRhpz { vin, load, fc, f_rhpz: fz });
                }
            }
        }
        _ => {}
    }
    if let Some(g) = m.gm {
        if g < GM_MIN {
            v.push(Problem::GainMargin { vin, load, gm: g });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn pm_text_shows_a_decimal_only_next_to_the_limit() {
        assert_eq!(pm_text(44.97), "45.0");
        assert_eq!(pm_text(44.2), "44");
        assert_eq!(pm_text(45.0), "45");
        assert_eq!(pm_text(60.4), "60");
    }

    use super::*;
    use crate::ni_capacitors;
    use crate::nonisolated::suggest_l;

    fn spec(topology: Topology, vin: (f64, f64), vout: f64, iout: f64) -> Spec {
        Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    fn all() -> Vec<Spec> {
        vec![
            spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0),
            spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7),
        ]
    }

    /// Controller limits (C13): 60 V → 1.2 V at 2 MHz is a 14 ns on-time (< 100 ns); 5 V → 48 V at 1 MHz leaves
    /// about 100 ns off-time (< 200 ns). The usual fixtures are clear of both.
    #[test]
    fn controller_timing_limits() {
        let check_of = |s: &Spec| {
            let caps = ni_capacitors::Build::new(s).output.parts;
            check(s, suggest_l(s), &Build::new(s.vout), &caps, 0.0)
        };
        let mut s = spec(Topology::Buck, (36.0, 60.0), 1.2, 5.0);
        s.fsw = 2e6;
        let p = check_of(&s);
        assert!(p.iter().any(|x| matches!(x, Problem::MinOnTime { vin, t_on, .. } if *vin == 60.0 && *t_on < 20e-9)), "{p:?}");
        let mut s = spec(Topology::Boost, (5.0, 12.0), 48.0, 1.0);
        s.fsw = 1e6;
        let p = check_of(&s);
        assert!(p.iter().any(|x| matches!(x, Problem::MinOffTime { vin, .. } if *vin == 5.0)), "{p:?}");
        for s in all() {
            let p = check_of(&s);
            assert!(!p.iter().any(|x| matches!(x, Problem::MinOnTime { .. } | Problem::MinOffTime { .. })), "{s:?}: {p:?}");
        }
    }

    /// Current mode, sync buck CCM: g_m = 1/R_i and g_out = S_e,c·Ts/(R_i·Vin) + Ts·(1 − 2D)/(2L) by hand.
    #[test]
    fn current_source_by_hand() {
        let s = spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0);
        let l = suggest_l(&s);
        let mut c = Build::new(s.vout);
        c.rs = 0.01;
        c.a_cs = 10.0;
        c.se = 50e3;
        let p = operate(&s, l, 48.0, 1.0);
        let pl = Plant::new(&s, &p, l, &c, &[], 0.0);
        let (ri, sec, ts, d) = (0.1, 10.0 * 50e3, 1.0 / s.fsw, 12.0 / 48.0);
        assert!((pl.gm * ri - 1.0).abs() < 1e-6, "{}", pl.gm);
        let g = sec * ts / (ri * 48.0) + ts * (1.0 - 2.0 * d) / (2.0 * l);
        assert!((pl.g_out / g - 1.0).abs() < 1e-5, "{} vs {g}", pl.g_out);
    }

    /// With fed-back losses the slopes are taken at the solved operating point: the steady-state output current
    /// at the point's own COMP voltage is the point's output current (the drop v_x is in both inductor voltages).
    #[test]
    fn current_source_is_taken_at_the_fed_back_point() {
        use crate::nonisolated::operate_with;
        for (topology, vin, vout, iout) in [(Topology::Boost, (12.0, 24.0), 48.0, 2.0), (Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7)] {
            let s = spec(topology, vin, vout, iout);
            let l = suggest_l(&s);
            let (ri, sec) = (0.1, 10.0 * 50e3);
            let ideal = operate(&s, l, vin.0, 1.0);
            let p = operate_with(&s, l, vin.0, 1.0, 0.15 * ideal.p_out);
            assert!(p.v_x > 0.0 && p.ccm);
            let vc = ri * p.inductor.max + sec * p.t_on;
            let io = io_cm(&s, l, p.vin, s.vout, p.v_x, vc, ri, sec, p.ccm);
            assert!((io / p.iout - 1.0).abs() < 1e-6, "{topology:?}: {io} vs {}", p.iout);
            // Without v_x the same COMP voltage would give another current.
            let wrong = io_cm(&s, l, p.vin, s.vout, 0.0, vc, ri, sec, p.ccm);
            assert!((wrong / p.iout - 1.0).abs() > 1e-4, "{topology:?}");
        }
    }

    /// Voltage mode CCM buck: DC gain Vin/V_m·R/(R + R_s); boost: V/(D'·V_m) at DC and the RHP zero's phase.
    #[test]
    fn canonical_by_hand() {
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let l = suggest_l(&s);
        let mut c = Build::new(s.vout);
        c.mode = Mode::Voltage;
        let caps = ni_capacitors::Build::new(&s).output.parts;
        let p = operate(&s, l, 48.0, 1.0);
        let pl = Plant::new(&s, &p, l, &c, &caps, 0.05);
        let r = 12.0 / 5.0;
        assert!((pl.at(1e-3).abs() / (48.0 * r / (r + 0.05)) - 1.0).abs() < 1e-6);
        let s = spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0);
        let l = suggest_l(&s);
        let p = operate(&s, l, 12.0, 1.0);
        assert!(p.ccm);
        let pl = Plant::new(&s, &p, l, &c, &caps, 0.0);
        assert!((pl.at(1e-3).abs() / (48.0 / (1.0 - p.duty)) - 1.0).abs() < 1e-6);
        // A right-half-plane zero adds phase lag (a left-half-plane zero would add lead): over two decades around
        // it the plant's phase falls further.
        let fz = p.f_rhpz.unwrap();
        let (lo, hi) = (pl.at(fz / 10.0).arg(), pl.at(fz * 10.0).arg());
        assert!(hi.to_degrees() - lo.to_degrees() < -60.0 || (hi - lo).to_degrees() > 200.0, "{} {}", lo.to_degrees(), hi.to_degrees());
    }

    /// The suggestion meets its target at Vin min, full load, with the margins, for every topology × mode × amplifier.
    #[test]
    fn suggestion_meets_the_margins() {
        for s in all() {
            let l = suggest_l(&s);
            let caps = ni_capacitors::Build::new(&s).output.parts;
            for mode in Mode::ALL {
                for amp in Amp::ALL {
                    let mut c = Build { mode, amp, ..Build::new(s.vout) };
                    let g = suggest(&s, l, &c, &caps, 0.03);
                    g.apply(&mut c);
                    // Designed at Vin min, or (voltage mode, C14) where the stage's gain is highest.
                    let (_, _, m) = analyse(&s, l, &c, &caps, 0.03, g.vin, 1.0, CHECK_POINTS);
                    let fc = m.fc.unwrap_or(0.0);
                    assert!((fc / g.fc - 1.0).abs() < 0.35, "{:?} {mode:?} {amp:?}: fc {fc} target {}", s.topology, g.fc);
                    assert!(m.pm.unwrap_or(0.0) >= PM_MIN, "{:?} {mode:?} {amp:?}: pm {:?}", s.topology, m.pm);
                    assert!((c.setpoint() / s.vout - 1.0).abs() < 0.01);
                }
            }
        }
    }

    /// Voltage mode (C14): a buck on a wide input (18-60 V) designed at Vin min crosses far higher at Vin max and
    /// loses its phase margin there; designed at the highest-gain corner (Vin max for the buck) every corner passes.
    /// The boost and inverting stages keep Vin min (their gain V/D' is highest there).
    #[test]
    fn voltage_mode_designed_at_the_highest_gain() {
        let s = spec(Topology::Buck, (18.0, 60.0), 12.0, 4.0);
        let l = suggest_l(&s);
        let caps = ni_capacitors::Build::new(&s).output.parts;
        let mut c = Build { mode: Mode::Voltage, ..Build::new(s.vout) };
        let g = suggest(&s, l, &c, &caps, 0.03);
        assert_eq!(g.vin, s.vin_max);
        g.apply(&mut c);
        assert_eq!(check(&s, l, &c, &caps, 0.03), vec![]);
        // The old design point: the network for the Vin min plant.
        let mut old = c.clone();
        let lo = Plant::new(&s, &operate(&s, l, s.vin_min, 1.0), l, &old, &caps, 0.03);
        network(&lo, &old, None).apply(&mut old);
        let (_, _, m) = analyse(&s, l, &old, &caps, 0.03, s.vin_max, 1.0, CHECK_POINTS);
        assert!(m.pm.unwrap() < PM_MIN, "{m:?}");
        for (name, x) in [("Vin min design", &old), ("highest-gain design", &c)] {
            for v in [s.vin_min, s.vin_max] {
                let (_, _, m) = analyse(&s, l, x, &caps, 0.03, v, 1.0, CHECK_POINTS);
                println!("{name} at {v} V: fc {:?} pm {:?} gm {:?}", m.fc, m.pm, m.gm);
            }
        }
        for t in all().into_iter().filter(|t| t.topology != Topology::Buck && t.topology != Topology::SyncBuck) {
            let l = suggest_l(&t);
            let caps = ni_capacitors::Build::new(&t).output.parts;
            let c = Build { mode: Mode::Voltage, ..Build::new(t.vout) };
            assert_eq!(suggest(&t, l, &c, &caps, 0.03).vin, t.vin_min, "{:?}", t.topology);
        }
    }

    /// No slope compensation above 50 % duty in current mode: subharmonic oscillation is flagged; the RHP zero is
    /// respected by the suggested crossover.
    #[test]
    fn checks() {
        let s = spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0);
        let l = suggest_l(&s);
        let caps = ni_capacitors::Build::new(&s).output.parts;
        let mut c = Build::new(s.vout);
        suggest(&s, l, &c, &caps, 0.03).apply(&mut c);
        c.se = 0.0;
        assert!(check(&s, l, &c, &caps, 0.03).iter().any(|p| matches!(p, Problem::Subharmonic { .. })));
        let g = suggest(&s, l, &c, &caps, 0.03);
        assert!(g.fc <= rhpz_min(&s, l).unwrap() / 5.0 * (1.0 + 1e-12));
    }

    /// The bus voltage's response to the duty (G13) against an independent solve of the averaged circuit's linear
    /// system (five unknowns: î_m, v̂_c, î_L, v̂_o, v̂_b), checked in Python on the 36 V active-clamp example and against
    /// LTspice's loop gain (FRA, 220 nF clamp, 82 µH / 9.4 µF damped filter: the dip and the phase drop at 5.3 kHz).
    #[test]
    fn clamp_bus_gain_matches_the_linear_system() {
        let (vb, d) = (36.0, 0.6421);
        let src = ClampSource {
            lm: 587.4e-6,
            c: 220e-9,
            r_m: 0.2178,
            d,
            vb,
            v_c: d * vb / (1.0 - d),
            n: 1.8333,
            i_load: 4.0,
            z_in: ZSource::new(|f| {
                let s = Cx::new(0.0, 2.0 * PI * f);
                let z_src = Cx::new(0.02, 0.0).add(s.scale(82e-6));
                let z_c = Cx::new(1.5e-3, 0.0).add(s.scale(500e-12)).add(s.scale(9.4e-6).inv());
                let z_d = Cx::new(6.376, 0.0).add(s.scale(9.4e-6).inv());
                z_src.inv().add(z_c.inv()).add(z_d.inv()).inv()
            }),
        };
        let z_lo = |f: f64| {
            let s = Cx::new(0.0, 2.0 * PI * f);
            let y = [(100e-6, 15e-3, 3e-9), (22e-6, 3e-3, 1e-9)]
                .iter()
                .map(|&(c, esr, esl)| Cx::new(esr, 0.0).add(s.scale(esl)).add(s.scale(c).inv()).inv())
                .fold(Cx::new(1.0 / 6.0, 0.0), Cx::add);
            Cx::new(0.0157, 0.0).add(s.scale(38.34e-6)).add(y.inv())
        };
        // From the Python model (`design/forward_control.md` G13).
        for (f, re, im) in [(1000.0, 3.9226193080978287, -2.6620473582059407), (2358.0, -44.78937763855947, -15.182792999548564), (5000.0, -149.5408950608659, -11.450095267315447), (8000.0, 19.181310968913902, 27.4487766878063)] {
            let u = src.bus_gain(f, z_lo(f));
            assert!((u.re - re).abs() < 2e-3 * u.abs() && (u.im - im).abs() < 2e-3 * u.abs(), "{f} Hz: {u:?} vs {re} {im}");
        }
    }
}

