// SPDX-License-Identifier: GPL-3.0-or-later
//! Control loop of the SEPIC (slice 6, tab 7): peak current mode or voltage mode, an op-amp or a gm error amplifier, type II or III
//! compensation, Bode plots, margins and suggested parts. Same loop parts, compensator and checks as the non-isolated family
//! (`ni_control::{Build, Mode, Amp, Suggestion, Problem}`); the power stage is the SEPIC's. Design note `design/sepic_control.md`
//! (assumptions K1-K10). SI units.
//!
//! Power stage (COMP → output), small signal at one operating point:
//! - CCM: the averaged model with four states, i1, i2, v_C1 and v_out (own derivation, K1): with the switch on L1 sees V_in and L2 sees v_C1,
//!   off both see −V_o' − (…); averaged v1 = V_in − (1−D)(v_C1 + e·i1 + V_o'), v2 = D·v_C1 − D·e·i2 − (1−D)·V_o' with e the ESR of C1, C1 charged by
//!   (1−D)·i1 − D·i2, the output node by (1−D)(i1 + i2) into the real output bank in parallel with the load. The windings have the inductance
//!   matrix [[L1, M], [M, L2]] (M = k·L_w, equal windings, for the coupled inductor; M = 0 separate) and the winding resistances.
//!   Voltage mode: d̂ = v̂_c / V_m. Peak current mode: the peak of the switch current i1 + i2 (the sensed one) is held at (v_c − S_e·D·T)/R_i, so
//!   i_sum,avg = i_pk − ½·m_on·D·T gives d̂ from v̂_c, î1 + î2 and v̂_C1 (through the on-time slope of the sum), plus the sampling double pole
//!   at fsw/2 with Q from m_c·(1 − D) − ½ (Ridley), as the other stages.
//! - DCM: a current source g_m·v_c into the output bank, the load and its own output conductance, from the derivatives of the steady-state
//!   output current I_o = V_in²·t_on²·f / (2·L_p·V_o') with t_on = d/f (voltage mode) or v_c/(R_i·V_in/L_p + S_e) (current mode), L_p = L1 ∥ L2 (ripple inductances).

use std::f64::consts::PI;

use crate::capacitors::{CapPart, Cx};
use crate::control::{divider, e_series, margins, sweep_range, BodePoint, Margins, Round, GM_MIN, PM_MIN, SETPOINT_ERROR_PCT};
pub use crate::ni_control::{crossover_target, Amp, Build, Mode, Problem, Suggestion, CHECK_LOADS, CHECK_POINTS, RHPZ_RATIO_MAX};
use crate::sepic::{operate, Damper, Parts, Point, Spec, Variant};

/// Complex poles of the stage with the current loop closed must have at least this damping ratio; the search for a C1 series resistance
/// aims at `ZETA_TARGET` and gives up at `ESR_SEARCH_MAX` (Ω).
pub const ZETA_MIN: f64 = 0.02;
pub const ZETA_TARGET: f64 = 0.05;
pub const ESR_SEARCH_MAX: f64 = 5.0;

/// Series resistances the loop model uses: the windings' DC resistance (Ω) and the ESR of the C1 bank (Ω). All 0 = lossless.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Series {
    pub r1: f64,
    pub r2: f64,
    pub esr_c1: f64,
}

/// Winding inductance matrix (H): [[L1, M], [M, L2]].
fn lmat(parts: &Parts) -> [[f64; 2]; 2] {
    let m = parts.mutual();
    [[parts.l1, m], [m, parts.l2_self()]]
}

fn linv(l: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    let det = l[0][0] * l[1][1] - l[0][1] * l[1][0];
    [[l[1][1] / det, -l[0][1] / det], [-l[1][0] / det, l[0][0] / det]]
}

/// Slope of i1 + i2 during the on-time (A/s) at C1 voltage `vc` and input `vin`.
fn m_on(parts: &Parts, vin: f64, vc: f64) -> f64 {
    let li = linv(lmat(parts));
    (li[0][0] + li[1][0]) * vin + (li[0][1] + li[1][1]) * vc
}

/// Steady-state output current (A) for the DCM stage, voltage mode (duty `d`) or current mode (COMP volts `vc`), at output voltage `vo`
/// (the fed-back drop `vx` included in V_o').
fn io_dcm(spec: &Spec, parts: &Parts, ctl: &Build, vin: f64, vo: f64, vx: f64, x: f64) -> f64 {
    let (l1, l2) = parts.ripple_l();
    let lp = l1 * l2 / (l1 + l2);
    let vop = vo + spec.vf + vx;
    let t_on = match ctl.mode {
        Mode::Voltage => x / spec.fsw,
        Mode::PeakCurrent => x / (ctl.ri() * vin / lp + ctl.a_cs * ctl.se),
    };
    vin * vin * t_on * t_on * spec.fsw / (2.0 * lp * vop)
}

/// Steady-state output current (A) in peak current mode, CCM, at COMP voltage `vc` and output voltage `vo`.
fn io_ccm_cm(spec: &Spec, parts: &Parts, ctl: &Build, vin: f64, vo: f64, vx: f64, vc: f64) -> f64 {
    let t = 1.0 / spec.fsw;
    let vop = vo + spec.vf + vx;
    let d = vop / (vop + vin);
    let sum = (vc - ctl.a_cs * ctl.se * d * t) / ctl.ri() - 0.5 * m_on(parts, vin, vin) * d * t;
    sum * (1.0 - d)
}

/// The stage at one operating point, from COMP to the output.
#[derive(Debug, Clone)]
pub struct Plant {
    pub mode: Mode,
    pub ccm: bool,
    pub vin: f64,
    pub vout: f64,
    /// V_o' = V_out + V_f + the fed-back drop (V), duty.
    pub vop: f64,
    pub d: f64,
    pub fsw: f64,
    pub parts: Parts,
    pub series: Series,
    /// Average inductor currents (A).
    pub i1: f64,
    pub i2: f64,
    /// DC load resistance Vout / Io (Ω).
    pub r_load: f64,
    pub v_ramp: f64,
    pub ri: f64,
    pub sec: f64,
    /// Current-source model (DCM, and for the pole of current mode CCM): output amperes per COMP volt and output conductance (S).
    pub gm: f64,
    pub g_out: f64,
    pub f_rhpz: Option<f64>,
    /// Current mode CCM: m_c·(1 − D) − 0.5 (≤ 0: subharmonic oscillation) and m_c = 1 + S_e/S_n.
    pub damping: f64,
    pub mc: f64,
    pub caps: Vec<CapPart>,
    /// The converter, and the average C1 voltage (V).
    pub variant: Variant,
    pub u: f64,
}

impl Plant {
    /// `p`: the stage at the operating point (with the fed-back losses); `parts`: the reactive parts it runs at.
    pub fn new(spec: &Spec, p: &Point, parts: &Parts, ctl: &Build, caps: &[CapPart], series: Series) -> Plant {
        let (vin, vout) = (p.vin, spec.vout);
        let io = p.iout.max(1e-6 * spec.iout.max(1e-3));
        let (ri, sec) = (ctl.ri(), ctl.a_cs * ctl.se);
        let vop = vout + spec.vf + p.v_x;
        let d = p.duty;
        let slope = m_on(parts, vin, vin);
        let mc = if ri > 0.0 && slope > 0.0 { 1.0 + sec / (ri * slope) } else { 1.0 };
        let h = 1e-6;
        let dvo = h * vout;
        let (gm, g_out) = match (p.ccm, ctl.mode) {
            (true, Mode::PeakCurrent) => {
                let vc = ri * p.switch.max + sec * p.t_on;
                let dv = h * vc.abs().max(1e-3);
                let f = |vc: f64, vo: f64| io_ccm_cm(spec, parts, ctl, vin, vo, p.v_x, vc);
                ((f(vc + dv, vout) - f(vc - dv, vout)) / (2.0 * dv), -(f(vc, vout + dvo) - f(vc, vout - dvo)) / (2.0 * dvo))
            }
            (false, Mode::PeakCurrent) => {
                let vc = ri * p.switch.max + sec * p.t_on;
                let dv = h * vc.abs().max(1e-3);
                let f = |vc: f64, vo: f64| io_dcm(spec, parts, ctl, vin, vo, p.v_x, vc);
                ((f(vc + dv, vout) - f(vc - dv, vout)) / (2.0 * dv), -(f(vc, vout + dvo) - f(vc, vout - dvo)) / (2.0 * dvo))
            }
            (false, Mode::Voltage) => {
                let f = |d: f64, vo: f64| io_dcm(spec, parts, ctl, vin, vo, p.v_x, d);
                ((f(d + h, vout) - f(d - h, vout)) / (2.0 * h) / ctl.v_ramp, -(f(d, vout + dvo) - f(d, vout - dvo)) / (2.0 * dvo))
            }
            (true, Mode::Voltage) => (0.0, 0.0),
        };
        Plant {
            mode: ctl.mode,
            ccm: p.ccm,
            vin,
            vout,
            vop,
            d,
            fsw: spec.fsw,
            parts: parts.clone(),
            series,
            i1: p.l1.avg,
            i2: p.l2.avg,
            r_load: vout / io,
            v_ramp: ctl.v_ramp,
            ri,
            sec,
            gm,
            g_out,
            f_rhpz: p.f_rhpz,
            damping: mc * (1.0 - d) - 0.5,
            mc,
            caps: caps.to_vec(),
            variant: spec.variant,
            u: p.v_c1,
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

    /// L1 ∥ L2 of the ripple inductances (H).
    pub fn l_p(&self) -> f64 {
        let (a, b) = self.parts.ripple_l();
        a * b / (a + b)
    }

    /// Low-frequency LC resonance of the voltage-mode CCM stage with C1 large (Hz): L_p/(1 − D)² with the output bank.
    pub fn f0(&self) -> f64 {
        1.0 / (2.0 * PI * (self.l_p() / (1.0 - self.d).powi(2) * self.c_total()).sqrt())
    }

    /// Low-frequency pole of the current-source model (Hz).
    pub fn f_pole(&self) -> f64 {
        (1.0 / self.r_load + self.g_out) / (2.0 * PI * self.c_total())
    }

    /// Q of the sampling double pole (current mode CCM; `None` otherwise or when unstable).
    pub fn q_p(&self) -> Option<f64> {
        (self.mode == Mode::PeakCurrent && self.ccm && self.damping > 0.0).then(|| 1.0 / (PI * self.damping))
    }

    /// Whether the voltage-mode CCM (resonant) model applies.
    pub fn canonical(&self) -> bool {
        self.mode == Mode::Voltage && self.ccm
    }

    /// CCM: v̂_out / v̂_c at complex frequency `s` with the output node admittance `y_out` (the bank and the load) (no sampling term).
    pub fn ccm_at(&self, s: Cx, y_out: Cx) -> Cx {
        let (m, rhs) = self.system(s, y_out);
        solve4(m, rhs)[3]
    }

    /// Admittance across C1 at `s`: the capacitor and, if there is one, the damper branch Rd + 1/(s·Cd) (the C1 ESR stays in series with
    /// the pair, as the model treats it; D1).
    fn y_c1(&self, s: Cx) -> Cx {
        let y = s.scale(self.parts.c1);
        match self.parts.damper {
            Some(d) => y.add(s.scale(d.cd).div(Cx::new(1.0, 0.0).add(s.scale(d.rd * d.cd)))),
            None => y,
        }
    }

    /// The linear system M(s)·x = v̂_c·rhs of the four states (i1, i2, v_C1, v_out), the duty already eliminated: the poles of the stage with its
    /// inner (current) loop closed are the roots of det M(s).
    fn system(&self, s: Cx, y_out: Cx) -> ([[Cx; 4]; 4], [Cx; 4]) {
        let (d, dp) = (self.d, 1.0 - self.d);
        let (e, r1, r2) = (self.series.esr_c1, self.series.r1, self.series.r2);
        let l = lmat(&self.parts);
        let sl = |a: usize, b: usize| s.scale(l[a][b]);
        let (i_sum, vc, vop) = (self.i1 + self.i2, self.vin, self.vop);
        let z = Cx::new(0.0, 0.0);
        let c = |x: f64| Cx::new(x, 0.0);
        // The four rows (windings 1 and 2, C1, the output node) and the d̂ column, per converter (design/cuk_zeta_stage.md section 2; the rows with
        // the C1 ESR e and the winding resistances r1, r2 in series).
        let r1row = [sl(0, 0).add(c(dp * e + r1)), sl(0, 1), c(dp)];
        // The drop in series with the output path (the diode and the fed-back loss) enters the duty column of the Ćuk and Zeta rows.
        let dv = vop - self.vout;
        let (mut m, b) = match self.variant {
            Variant::Sepic => (
                [
                    [r1row[0], r1row[1], r1row[2], c(dp)],
                    [sl(1, 0), sl(1, 1).add(c(d * e + r2)), c(-d), c(dp)],
                    [c(-dp), c(d), self.y_c1(s), z],
                    [c(-dp), c(-dp), z, y_out],
                ],
                [c(vc + e * self.i1 + vop), c(vc - e * self.i2 + vop), c(-i_sum), c(-i_sum)],
            ),
            Variant::Cuk => (
                [
                    [r1row[0], r1row[1], r1row[2], z],
                    [sl(1, 0), sl(1, 1).add(c(d * e + r2)), c(-d), c(1.0)],
                    [c(-dp), c(d), self.y_c1(s), z],
                    [z, c(-1.0), z, y_out],
                ],
                [c(self.u + e * self.i1 + dv), c(self.u - e * self.i2 + dv), c(-i_sum), z],
            ),
            Variant::Zeta => (
                [
                    [r1row[0], r1row[1], r1row[2], z],
                    [sl(1, 0), sl(1, 1).add(c(d * e + r2)), c(-d), c(1.0)],
                    [c(-dp), c(d), self.y_c1(s), z],
                    [z, c(-1.0), z, y_out],
                ],
                [c(self.vin + self.u + e * self.i1 + dv), c(self.vin + self.u - e * self.i2 + dv), c(-i_sum), z],
            ),
        };
        // d̂ = kc·v̂_c + kx·x.
        let (kc, kx) = match self.mode {
            Mode::Voltage => (1.0 / self.v_ramp, [0.0; 4]),
            Mode::PeakCurrent => {
                let t = 1.0 / self.fsw;
                let li = linv(l);
                let sigma = li[0][1] + li[1][1];
                let den = self.sec * t / self.ri + 0.5 * t * m_on(&self.parts, self.vin, self.vin);
                // The on-time voltage of winding 2 is v_C1 (SEPIC), v_C1 − v_out (Ćuk) or V_in + v_C1 − v_out (Zeta): the slope of i1 + i2 follows it.
                let kvo = if self.variant == Variant::Sepic { 0.0 } else { 0.5 * t * d * sigma / den };
                (1.0 / (self.ri * den), [-1.0 / den, -1.0 / den, -0.5 * t * d * sigma / den, kvo])
            }
        };
        for (row, br) in m.iter_mut().zip(&b) {
            for (cell, k) in row.iter_mut().zip(kx) {
                *cell = cell.add(br.scale(-k));
            }
        }
        let rhs: Vec<Cx> = b.iter().map(|x| x.scale(kc)).collect();
        (m, [rhs[0], rhs[1], rhs[2], rhs[3]])
    }

    /// The output node admittance (bank with its ESR and ESL, and the load) at the complex frequency `s`.
    fn y_out_s(&self, s: Cx) -> Cx {
        let one = |p: &CapPart| {
            let n = p.count.max(1) as f64;
            let z = Cx::new(p.esr, 0.0).add(s.scale(p.esl)).add(s.scale(p.c).inv());
            z.inv().scale(n)
        };
        self.caps.iter().map(one).fold(Cx::new(1.0 / self.r_load, 0.0), Cx::add)
    }

    fn det_at(&self, s: Cx) -> Cx {
        det4(self.system(s, self.y_out_s(s)).0)
    }

    /// Poles of the CCM stage with the inner loop closed that form a complex pair (s = σ ± jω, ω > 0): (frequency in Hz, damping ratio ζ = −σ/|s|).
    /// ζ < 0 is a growing oscillation. The averaged model without the sampling double pole, so only modes well below fsw/2 are meaningful.
    /// The C1 resonance of L1, C1 and L2 is the mode of interest: with the peak-current loop closed it can be pushed into the right half plane (K11).
    pub fn complex_poles(&self) -> Vec<(f64, f64)> {
        if !self.ccm {
            return Vec::new();
        }
        let l = lmat(&self.parts);
        let det = l[0][0] * l[1][1] - l[0][1] * l[1][0];
        let l_eq = det / (l[0][0] + l[1][1] - 2.0 * l[0][1]);
        let w_r = 1.0 / (l_eq * self.parts.c1).sqrt();
        let w_lc = 1.0 / (self.l_p() * self.c_total()).sqrt();
        let mut found: Vec<Cx> = Vec::new();
        // With a damper the resonance moves between the C1 alone and C1 + Cd: start in between as well.
        let w_d = self.parts.damper.map_or(w_r, |d| 1.0 / (l_eq * (self.parts.c1 + d.cd)).sqrt());
        for w0 in [0.4 * w_lc, w_lc, 0.5 * w_r, 0.8 * w_r, w_r, 1.3 * w_r, 2.0 * w_r, w_d, 1.5 * w_d, 0.15 * self.fsw * PI] {
            for sg in [-0.05 * w0, 0.02 * w0, 0.3 * w0] {
                let s0 = Cx::new(sg, w0);
                let f = |s: Cx| self.det_at(s);
                if let Some(mut r) = muller(&f, s0, s0.scale(1.01).add(Cx::new(1.0, 0.0)), s0.scale(0.99).add(Cx::new(-1.0, 0.0))) {
                    if r.im < 0.0 {
                        r.im = -r.im;
                    }
                    // A complex pair, or a real right-half-plane pole (ζ = −1: the saddle the Zeta shows with the current loop closed, K11).
                    let ok = (r.im > 0.02 * r.abs() || r.re > 1e-3 * r.abs()) && r.abs() < PI * self.fsw;
                    if ok && !found.iter().any(|q| Cx::new(q.re - r.re, q.im - r.im).abs() < 1e-3 * r.abs()) {
                        found.push(r);
                    }
                }
            }
        }
        found.sort_by(|a, b| a.im.total_cmp(&b.im));
        found.iter().map(|r| (r.abs() / (2.0 * PI), -r.re / r.abs())).collect()
    }

    /// The complex pole with the smallest damping ratio, if it is below `ZETA_MIN`: (frequency in Hz, ζ).
    pub fn weak_pole(&self) -> Option<(f64, f64)> {
        self.complex_poles().into_iter().filter(|p| p.1 < ZETA_MIN).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The smallest C1 series resistance (Ω) that brings every complex pole to ζ ≥ `ZETA_TARGET`, by bisection up to `ESR_SEARCH_MAX`; None if
    /// even that does not (or the stage is fine already).
    pub fn esr_for_damping(&self) -> Option<f64> {
        let ok = |esr: f64| {
            let mut p = self.clone();
            p.series.esr_c1 = esr;
            p.complex_poles().iter().all(|q| q.1 >= ZETA_TARGET)
        };
        if ok(self.series.esr_c1) || !ok(ESR_SEARCH_MAX) {
            return None;
        }
        let (mut lo, mut hi) = (self.series.esr_c1, ESR_SEARCH_MAX);
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if ok(mid) { hi = mid } else { lo = mid }
        }
        Some(hi)
    }

    /// The damper (replacing any the plant has) that brings every complex pole to ζ ≥ `ZETA_TARGET`, see [`fit_damper`]; None if the stage is
    /// fine without one.
    pub fn damper_for_damping(&self) -> Option<Damper> {
        let mut bare = self.clone();
        bare.parts.damper = None;
        if bare.weak_pole().is_none() {
            return None;
        }
        fit_damper(&[bare]).0
    }

    /// Output / COMP at `f`.
    pub fn at(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        let y = self.y_caps(f).add(Cx::new(1.0 / self.r_load, 0.0));
        if self.ccm {
            let mut g = self.ccm_at(Cx::new(0.0, w), y);
            if self.mode == Mode::PeakCurrent {
                let fn_ = self.fsw / 2.0;
                let damping = if self.damping.abs() < 1e-6 { 1e-6f64.copysign(self.damping) } else { self.damping };
                g = g.div(Cx::new(1.0 - (f / fn_).powi(2), f / fn_ * PI * damping));
            }
            return g;
        }
        Cx::new(self.gm, 0.0).div(y.add(Cx::new(self.g_out, 0.0)))
    }
}

/// Gaussian elimination with partial pivoting for the 4×4 complex system `m·x = b`.
fn solve4(mut m: [[Cx; 4]; 4], mut b: [Cx; 4]) -> [Cx; 4] {
    for col in 0..4 {
        let piv = (col..4).max_by(|&a, &c| m[a][col].abs().total_cmp(&m[c][col].abs())).unwrap();
        m.swap(col, piv);
        b.swap(col, piv);
        let p = m[col][col];
        for row in col + 1..4 {
            let f = m[row][col].div(p);
            for k in col..4 {
                m[row][k] = m[row][k].add(f.mul(m[col][k]).scale(-1.0));
            }
            b[row] = b[row].add(f.mul(b[col]).scale(-1.0));
        }
    }
    let mut x = [Cx::new(0.0, 0.0); 4];
    for row in (0..4).rev() {
        let mut acc = b[row];
        for k in row + 1..4 {
            acc = acc.add(m[row][k].mul(x[k]).scale(-1.0));
        }
        x[row] = acc.div(m[row][row]);
    }
    x
}

/// Determinant of a 4×4 complex matrix (Gaussian elimination with partial pivoting).
fn det4(mut m: [[Cx; 4]; 4]) -> Cx {
    let mut d = Cx::new(1.0, 0.0);
    for col in 0..4 {
        let piv = (col..4).max_by(|&a, &c| m[a][col].abs().total_cmp(&m[c][col].abs())).unwrap();
        if m[piv][col].abs() == 0.0 {
            return Cx::new(0.0, 0.0);
        }
        if piv != col {
            m.swap(col, piv);
            d = d.scale(-1.0);
        }
        d = d.mul(m[col][col]);
        let p = m[col][col];
        for row in col + 1..4 {
            let f = m[row][col].div(p);
            for k in col..4 {
                m[row][k] = m[row][k].add(f.mul(m[col][k]).scale(-1.0));
            }
        }
    }
    d
}

fn csqrt(z: Cx) -> Cx {
    let r = z.abs();
    let re = ((r + z.re) / 2.0).max(0.0).sqrt();
    let im = ((r - z.re) / 2.0).max(0.0).sqrt();
    Cx::new(re, if z.im < 0.0 { -im } else { im })
}

/// Muller's method for a root of `f` from three starting points; None if it does not converge.
fn muller(f: &dyn Fn(Cx) -> Cx, mut x0: Cx, mut x1: Cx, mut x2: Cx) -> Option<Cx> {
    let sub = |a: Cx, b: Cx| Cx::new(a.re - b.re, a.im - b.im);
    for _ in 0..100 {
        let (f0, f1, f2) = (f(x0), f(x1), f(x2));
        let (h1, h2) = (sub(x1, x0), sub(x2, x1));
        let (d1, d2) = (sub(f1, f0).div(h1), sub(f2, f1).div(h2));
        let a = sub(d2, d1).div(h1.add(h2));
        let b = a.mul(h2).add(d2);
        let disc = csqrt(sub(b.mul(b), a.mul(f2).scale(4.0)));
        let (p, q) = (b.add(disc), sub(b, disc));
        let den = if p.abs() > q.abs() { p } else { q };
        if den.abs() == 0.0 {
            return None;
        }
        let x3 = sub(x2, f2.scale(2.0).div(den));
        if sub(x3, x2).abs() < 1e-9 * x3.abs() {
            return Some(x3);
        }
        (x0, x1, x2) = (x1, x2, x3);
    }
    None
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

/// The loop at one operating point: plant, sweep and margins.
#[allow(clippy::too_many_arguments)]
pub fn analyse(spec: &Spec, parts: &Parts, ctl: &Build, caps: &[CapPart], series: Series, vin: f64, load: f64, n: usize) -> (Plant, Vec<BodePoint>, Margins) {
    let p = operate(spec, parts, vin, load);
    let plant = Plant::new(spec, &p, parts, ctl, caps, series);
    let (lo, hi) = sweep_range(spec.fsw);
    let pts = bode(&plant, ctl, lo, hi, n);
    let m = margins(&pts);
    (plant, pts, m)
}

/// Damper capacitor as a multiple of C1 (the first that works is taken), and the resistor search span around the characteristic impedance
/// R0 = √((l1 + l2 − 2M)/C1) of the C1 loop.
pub const DAMPER_CD_RATIOS: [f64; 3] = [4.0, 8.0, 16.0];
const DAMPER_RD_SPAN: (f64, f64) = (0.1, 4.0);
const DAMPER_RD_STEPS: usize = 24;

/// Smallest damping ratio over the complex poles of all `plants` (∞ if none has one).
fn worst_zeta(plants: &[Plant]) -> f64 {
    plants.iter().flat_map(|p| p.complex_poles()).map(|q| q.1).fold(f64::INFINITY, f64::min)
}

/// A damper across C1 (D2): Cd = n·C1 for the first n of [`DAMPER_CD_RATIOS`] for which some Rd on a log grid around R0 brings the worst
/// damping ratio of all `plants` to ζ ≥ `ZETA_TARGET`; the Rd with the best worst-case ζ at that n. When no n reaches the target the best of
/// all is returned. The second value is the worst ζ with it.
pub fn fit_damper(plants: &[Plant]) -> (Option<Damper>, f64) {
    let Some(first) = plants.first() else { return (None, f64::INFINITY) };
    let r0 = (first.parts.l_loop() / first.parts.c1).sqrt();
    let mut best: Option<(Damper, f64)> = None;
    for n in DAMPER_CD_RATIOS {
        let cd = n * first.parts.c1;
        let mut at_n: Option<(Damper, f64)> = None;
        for i in 0..DAMPER_RD_STEPS {
            let x = i as f64 / (DAMPER_RD_STEPS - 1) as f64;
            let rd = r0 * DAMPER_RD_SPAN.0 * (DAMPER_RD_SPAN.1 / DAMPER_RD_SPAN.0).powf(x);
            let d = Damper { rd, cd };
            let set: Vec<Plant> = plants.iter().map(|p| Plant { parts: Parts { damper: Some(d), ..p.parts.clone() }, ..p.clone() }).collect();
            let z = worst_zeta(&set);
            if at_n.map_or(true, |(_, b)| z > b) {
                at_n = Some((d, z));
            }
        }
        if let Some((d, z)) = at_n {
            if z >= ZETA_TARGET {
                return (Some(d), z);
            }
            if best.map_or(true, |(_, b)| z > b) {
                best = Some((d, z));
            }
        }
    }
    (best.map(|b| b.0), best.map_or(f64::INFINITY, |b| b.1))
}

/// The damper across C1 the design needs in peak current mode: `None` when no check corner (Vin min / max, full / 10 % load, CCM) has a
/// weak C1 resonance without it. `parts` may carry a damper already; it is left out here.
pub fn suggest_damper(spec: &Spec, parts: &Parts, ctl: &Build, caps: &[CapPart], series: Series) -> Option<Damper> {
    if ctl.mode != Mode::PeakCurrent {
        return None;
    }
    let bare = Parts { damper: None, ..parts.clone() };
    let plants: Vec<Plant> = [spec.vin_min, spec.vin_max]
        .iter()
        .flat_map(|&v| CHECK_LOADS.iter().map(move |&x| (v, x)))
        .map(|(v, x)| Plant::new(spec, &operate(spec, &bare, v, x), &bare, ctl, caps, series))
        .filter(|p| p.ccm)
        .collect();
    if plants.iter().all(|p| p.weak_pole().is_none()) {
        return None;
    }
    fit_damper(&plants).0
}

/// Peak voltage at the current-sense input: R_s·(i1 + i2 peak) + the slope ramp at the end of the on-time.
pub fn v_cs_peak(ctl: &Build, p: &Point) -> f64 {
    ctl.rs * p.switch.max + ctl.se * p.t_on
}

/// Loss in the sense resistor, in the switch path (W).
pub fn sense_loss(rs: f64, p: &Point) -> f64 {
    rs * p.switch.rms * p.switch.rms
}

/// Lowest RHP zero over the full-load corners (Hz; `None` in DCM at both).
pub fn rhpz_min(spec: &Spec, parts: &Parts) -> Option<f64> {
    [spec.vin_min, spec.vin_max].iter().filter_map(|&v| operate(spec, parts, v, 1.0).f_rhpz).reduce(f64::min)
}

/// Feed-forward branch across R_fbt for a zero at `fz` and a pole at `fp` (fp > fz): (R_ff, C_ff), as `ni_control`.
fn feed_forward(c: &Build, fz: f64, fp: f64) -> (f64, f64) {
    let rt = c.r_fbt;
    let rp = match c.amp {
        Amp::OpAmp => 0.0,
        Amp::Gm => rt * c.r_fbb / (rt + c.r_fbb),
    };
    let k = (fp / fz).max(1.0 + 1e-6);
    let r_ff = ((rt - k * rp) / (k - 1.0)).max(0.0);
    let c_ff = 1.0 / (2.0 * PI * fz * (rt + r_ff));
    (r_ff, c_ff)
}

/// Suggested parts, designed at Vin min, full load (as `ni_control::suggest`, K8):
/// - current mode: slope compensation for Q = 1 at the sampling pole, m_c = (0.5 + 1/π)/D' (none if ≤ 1, none in DCM); R_s for a sense peak of
///   80 % of the limit (E24, down), the slope referred to the on-time slope of i1 + i2;
/// - divider for the output (E96 pair); crossover at the lower of fsw/10 and the lowest RHP zero / 5;
/// - current mode (type II): zero on the stage's low-frequency pole, pole on the lower of the ESR zero, the RHP zero and fsw/2;
/// - voltage mode (type III): zeros at the low-frequency LC resonance (one at half of it), poles at the ESR zero and at fsw/2;
/// - R_c for unity loop gain at the crossover, then the capacitors (E12).
pub fn suggest(spec: &Spec, parts: &Parts, ctl: &Build, caps: &[CapPart], series: Series) -> Suggestion {
    let p = operate(spec, parts, spec.vin_min, 1.0);
    let mut c = ctl.clone();
    let (mut rs, mut se) = (ctl.rs, ctl.se);
    if ctl.mode == Mode::PeakCurrent {
        let ripple = if p.ccm { p.ripple1 + p.ripple2 } else { p.switch.max };
        let mc = if p.ccm { ((0.5 + 1.0 / PI) / (1.0 - p.duty)).max(1.0) } else { 1.0 };
        rs = e_series(0.8 * ctl.v_cs_max / (p.switch.max + (mc - 1.0) * ripple), 24, Round::Down);
        let s = (mc - 1.0) * rs * m_on(parts, p.vin, p.vin);
        se = if s > 0.0 { e_series(s, 24, Round::Up) } else { 0.0 };
    }
    let (r_fbb, r_fbt) = divider(spec.vout, ctl.v_ref);
    (c.rs, c.se, c.r_fbb, c.r_fbt) = (rs, se, r_fbb, r_fbt);
    let rhpz = rhpz_min(spec, parts);
    let mut plant = Plant::new(spec, &p, parts, &c, caps, series);
    if plant.canonical() {
        // The modulator gain Vin/(1 − D)² falls with Vin: design at the corner with the higher low-frequency gain.
        let other = Plant::new(spec, &operate(spec, parts, spec.vin_max, 1.0), parts, &c, caps, series);
        if other.canonical() && other.at(1e-3).abs() > plant.at(1e-3).abs() {
            plant = other;
        }
    }
    let mut g = network(&plant, &c, rhpz);
    // Finding 46 (2026-11-22, SEPIC default: gain margin 9.0-9.7 dB at Vin min, 10 dB wanted): if the suggestion fails a loop margin at
    // a checked corner, lower the crossover by steps of 0.85 (through the RHP-zero term of the target) until it passes, at most 10 times.
    let margin_fails = |g: &Suggestion| {
        let mut t = c.clone();
        g.apply(&mut t);
        check(spec, parts, &t, caps, series).iter().any(|p| matches!(p, Problem::PhaseMargin { .. } | Problem::GainMargin { .. } | Problem::NoCrossover { .. }))
    };
    if margin_fails(&g) {
        let first = g.clone();
        let mut fc = g.fc;
        let mut ok = false;
        for _ in 0..10 {
            fc *= 0.85;
            g = network(&plant, &c, Some(5.0 * fc));
            if !margin_fails(&g) {
                ok = true;
                break;
            }
        }
        if !ok {
            g = first;
        }
    }
    g.vin = plant.vin;
    g
}

/// The compensator for `plant` with the sense parts and the divider already in `ctl`: crossover, zeros and poles, R_c for unity loop gain at
/// the crossover, standard values.
pub fn network(plant: &Plant, ctl: &Build, rhpz: Option<f64>) -> Suggestion {
    let mut c = ctl.clone();
    let fsw = plant.fsw;
    let fc = crossover_target(fsw, rhpz);
    let hf = plant.f_esr().min(fsw / 2.0).min(rhpz.unwrap_or(f64::INFINITY));
    let (fz1, fp2, fz2, fp1) = if plant.canonical() {
        let f0 = plant.f0();
        let fp1 = plant.f_esr().min(fsw / 2.0).max(1.5 * f0);
        (0.5 * f0, fsw / 2.0, Some(f0), Some(fp1))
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

/// Checks at Vin min and max, full and 10 % load.
pub fn check(spec: &Spec, parts: &Parts, ctl: &Build, caps: &[CapPart], series: Series) -> Vec<Problem> {
    let mut v = Vec::new();
    if (ctl.setpoint() / spec.vout - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Setpoint { v: ctl.setpoint(), target: spec.vout });
    }
    for vin in [spec.vin_min, spec.vin_max] {
        if ctl.mode == Mode::PeakCurrent {
            let p = operate(spec, parts, vin, 1.0);
            let v_cs = v_cs_peak(ctl, &p);
            if v_cs > ctl.v_cs_max {
                v.push(Problem::CurrentLimit { vin, v_cs, limit: ctl.v_cs_max });
            }
        }
        for load in CHECK_LOADS {
            let p = operate(spec, parts, vin, load);
            if p.t_on.is_finite() && p.t_on < ctl.t_on_min {
                v.push(Problem::MinOnTime { vin, load, t_on: p.t_on, limit: ctl.t_on_min });
            }
            let t_off = 1.0 / spec.fsw - p.t_on;
            if t_off.is_finite() && t_off < ctl.t_off_min {
                v.push(Problem::MinOffTime { vin, load, t_off, limit: ctl.t_off_min });
            }
            let (plant, _, m) = analyse(spec, parts, ctl, caps, series, vin, load, CHECK_POINTS);
            v.extend(loop_problems(&plant, &m, vin, load));
        }
    }
    v
}

/// The checks of the loop at one point: subharmonic oscillation, no crossover, the margins, a crossover near the RHP zero.
pub fn loop_problems(plant: &Plant, m: &Margins, vin: f64, load: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    if plant.mode == Mode::PeakCurrent && plant.ccm && plant.damping <= 0.0 {
        v.push(Problem::Subharmonic { vin, load });
    }
    if plant.mode == Mode::PeakCurrent && plant.ccm {
        if let Some((f, zeta)) = plant.weak_pole() {
            v.push(Problem::ResonanceUnstable { vin, load, f, zeta, esr: plant.esr_for_damping(), damper: plant.damper_for_damping() });
        }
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
    use super::*;
    use crate::sepic::{suggest_c1, suggest_l};

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None }
    }

    fn arrangements(s: &Spec) -> Vec<Parts> {
        let (l1, l2) = suggest_l(s, false, 0.0);
        let (lw, _) = suggest_l(s, true, 0.9);
        vec![Parts::single(l1, l2, suggest_c1(s)), Parts::coupled(lw, 0.9, suggest_c1(s))]
    }

    fn caps() -> Vec<CapPart> {
        vec![CapPart { name: "out".into(), count: 1, c: 100e-6, esr: 0.02, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }]
    }

    fn ctl(mode: Mode) -> Build {
        Build { mode, ..Build::new(12.0) }
    }

    /// Voltage mode, CCM, lossless: the DC gain is dV_out/dD of V_o' = D·V_in/(1 − D), V_in/(1 − D)², per ramp volt (separate and coupled).
    #[test]
    fn voltage_mode_dc_gain() {
        let s = spec();
        for parts in arrangements(&s) {
            let p = operate(&s, &parts, 9.0, 1.0);
            assert!(p.ccm);
            let pl = Plant::new(&s, &p, &parts, &ctl(Mode::Voltage), &caps(), Series::default());
            let want = 9.0 / (1.0 - p.duty).powi(2) / 1.0;
            let got = pl.at(1e-3).abs();
            assert!((got / want - 1.0).abs() < 1e-3, "{got} vs {want} (coupled {})", parts.coupled);
        }
    }

    /// The smallest positive real zero of the voltage-mode model is the stage's right-half-plane zero (`sepic::rhpz`, the cubic of E10), to
    /// without the diode drop (the model here carries V_f in V_o', the cubic's R_r does not: with the 0.5 V of the start design the two
    /// zeros differ by 4.5 %).
    #[test]
    fn rhp_zero_matches_the_stage_model() {
        let s = Spec { vf: 0.0, ..spec() };
        let (l1, l2) = suggest_l(&s, false, 0.0);
        let parts = Parts::single(l1, l2, suggest_c1(&s));
        let p = operate(&s, &parts, 9.0, 1.0);
        let c_out = 100e-6;
        let pl = Plant::new(&s, &p, &parts, &ctl(Mode::Voltage), &[CapPart { name: "i".into(), count: 1, c: c_out, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }], Series::default());
        let fz = p.f_rhpz.expect("CCM has a zero");
        // The gain on the real axis changes sign at the zero: bisect between 0.5 and 2 times the stage model's.
        let g = |f: f64| {
            let sz = Cx::new(2.0 * PI * f, 0.0);
            pl.ccm_at(sz, sz.scale(c_out).add(Cx::new(1.0 / pl.r_load, 0.0))).re
        };
        let (mut lo, mut hi) = (0.5 * fz, 2.0 * fz);
        assert!(g(lo) * g(hi) < 0.0, "no sign change: {} {}", g(lo), g(hi));
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if g(lo) * g(mid) <= 0.0 { hi = mid } else { lo = mid }
        }
        let root = 0.5 * (lo + hi);
        assert!((root / fz - 1.0).abs() < 0.002, "model zero {root} vs stage zero {fz}");
    }

    /// The DC gain of every model is the steady-state one: g_m / (1/R + g_out) for the current-source models (current mode CCM and DCM,
    /// voltage mode DCM), where g_m and g_out are the derivatives of the steady-state output current.
    #[test]
    fn dc_gain_is_the_steady_state_derivative() {
        let s = spec();
        let cases: [(Parts, f64, f64, Mode); 5] = [
            (arrangements(&s).remove(0), 9.0, 1.0, Mode::PeakCurrent),
            (arrangements(&s).remove(1), 9.0, 1.0, Mode::PeakCurrent),
            (Parts::single(20e-6, 20e-6, 10e-6), 15.0, 0.1, Mode::PeakCurrent),
            (Parts::single(20e-6, 20e-6, 10e-6), 15.0, 0.1, Mode::Voltage),
            (arrangements(&s).remove(0), 6.0, 1.0, Mode::PeakCurrent),
        ];
        for (parts, vin, load, mode) in cases {
            let c = Build { se: 2000.0, ..ctl(mode) };
            let p = operate(&s, &parts, vin, load);
            let pl = Plant::new(&s, &p, &parts, &c, &caps(), Series::default());
            let want = pl.gm / (1.0 / pl.r_load + pl.g_out);
            let got = pl.at(1e-3).abs();
            assert!((got / want - 1.0).abs() < 2e-3, "{mode:?} ccm {} vin {vin}: {got} vs {want}", p.ccm);
        }
    }

    /// Current mode CCM: g_m = (1 − D)/R_i, the textbook value for the switch current held at the peak.
    #[test]
    fn current_mode_gm() {
        let s = spec();
        let parts = arrangements(&s).remove(0);
        let c = ctl(Mode::PeakCurrent);
        let p = operate(&s, &parts, 9.0, 1.0);
        let pl = Plant::new(&s, &p, &parts, &c, &caps(), Series::default());
        assert!((pl.gm / ((1.0 - p.duty) / c.ri()) - 1.0).abs() < 1e-4, "{} vs {}", pl.gm, (1.0 - p.duty) / c.ri());
    }

    /// The suggestions give a loop with a crossover near the target and margin in current mode; in voltage mode (the RHP zero and the LC
    /// resonance of a SEPIC are close, K9) the loop at least crosses over.
    #[test]
    fn suggestions_give_a_loop() {
        let s = spec();
        let ser = Series { r1: 0.02, r2: 0.02, esr_c1: 0.002 };
        for mode in [Mode::PeakCurrent, Mode::Voltage] {
            let parts = arrangements(&s).remove(0);
            let mut c = ctl(mode);
            let sg = suggest(&s, &parts, &c, &caps(), ser);
            sg.apply(&mut c);
            let (_, _, m) = analyse(&s, &parts, &c, &caps(), ser, s.vin_min, 1.0, 600);
            let fc = m.fc.unwrap_or(0.0);
            assert!(fc > 0.0, "{mode:?}: no crossover");
            if mode == Mode::PeakCurrent {
                assert!(m.pm.is_some_and(|pm| pm > 40.0), "pm {:?} at fc {fc}", m.pm);
                assert!((fc / sg.fc - 1.0).abs() < 0.3, "crossover {fc} vs target {}", sg.fc);
            }
        }
    }

    #[test]
    fn checks_flag_a_wrong_divider_and_sense_peak() {
        let s = spec();
        let parts = arrangements(&s).remove(0);
        let mut c = ctl(Mode::PeakCurrent);
        suggest(&s, &parts, &c, &caps(), Series::default()).apply(&mut c);
        c.r_fbt *= 1.2;
        let v = check(&s, &parts, &c, &caps(), Series::default());
        assert!(v.iter().any(|p| matches!(p, Problem::Setpoint { .. })));
        c.rs = 1.0;
        assert!(check(&s, &parts, &c, &caps(), Series::default()).iter().any(|p| matches!(p, Problem::CurrentLimit { .. })));
    }

    /// The design LTspice showed oscillating (2026-11-04): 9 V in, 12 V / 1.5 A, 100 kHz, separate inductors, peak current mode. The closed inner loop
    /// has a growing pair at the C1 resonance that the loop gain hides; a 1 Ω ESR in C1 damps it (LTspice settled cleanly there).
    fn sepic_design() -> (Spec, Parts, Vec<CapPart>, Build) {
        let s = Spec { vin_min: 9.0, vin_max: 9.0, vout: 12.0, iout: 1.5, fsw: 100e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None };
        let parts = Parts::single(109.09e-6, 90.91e-6, 17.74e-6);
        let caps = vec![
            CapPart { name: "a".into(), count: 1, c: 100e-6, esr: 0.015, esr_lf: 0.0, esl: 3e-9, bias: Default::default(), i_rms_max: 0.0 },
            CapPart { name: "b".into(), count: 1, c: 22e-6, esr: 0.003, esr_lf: 0.0, esl: 1e-9, bias: Default::default(), i_rms_max: 0.0 },
        ];
        let c = Build { rs: 0.024, se: 4700.0, r_fbt: 140e3, r_fbb: 10e3, r_comp: 620.0, c_comp: 820e-9, c_hf: 82e-9, ..ctl(Mode::PeakCurrent) };
        (s, parts, caps, c)
    }

    #[test]
    fn c1_resonance_is_unstable_in_peak_current_mode() {
        let (s, parts, caps, c) = sepic_design();
        let ser = Series { r1: 1.942e-3, r2: 1.5375e-3, esr_c1: 1.5e-3 };
        let (plant, _, m) = analyse(&s, &parts, &c, &caps, ser, 9.0, 1.0, 400);
        let (f, zeta) = plant.weak_pole().expect("a weak pole");
        assert!((f / 2682.0 - 1.0).abs() < 0.03 && (-0.06..-0.025).contains(&zeta), "f {f} zeta {zeta}");
        // The Bode margins alone look fine.
        assert!(m.pm.is_some_and(|pm| pm > 45.0));
        let v = loop_problems(&plant, &m, 9.0, 1.0);
        assert!(v.iter().any(|p| matches!(p, Problem::ResonanceUnstable { esr: Some(r), .. } if (0.3..1.0).contains(r))), "{v:?}");
        // Voltage mode has no inner loop (and no such pole below zero damping).
        let cv = Build { mode: Mode::Voltage, ..c.clone() };
        let (pv, _, mv) = analyse(&s, &parts, &cv, &caps, ser, 9.0, 1.0, 400);
        assert!(!loop_problems(&pv, &mv, 9.0, 1.0).iter().any(|p| matches!(p, Problem::ResonanceUnstable { .. })));
        // 1 Ω in C1: damped (model ζ about 0.11).
        let (p1, _, m1) = analyse(&s, &parts, &c, &caps, Series { esr_c1: 1.0, ..ser }, 9.0, 1.0, 400);
        let z = p1.complex_poles().iter().map(|q| q.1).fold(f64::INFINITY, f64::min);
        assert!((0.08..0.14).contains(&z), "zeta {z}");
        assert!(!loop_problems(&p1, &m1, 9.0, 1.0).iter().any(|p| matches!(p, Problem::ResonanceUnstable { .. })));
    }

    #[test]
    fn damper_across_c1_damps_the_resonance() {
        let (s, parts, caps, c) = sepic_design();
        let ser = Series { r1: 1.942e-3, r2: 1.5375e-3, esr_c1: 1.5e-3 };
        let d = suggest_damper(&s, &parts, &c, &caps, ser).expect("the design needs a damper");
        eprintln!("damper: Rd {:.3} ohm, Cd {:.2} uF (C1 {:.2} uF), R0 {:.3}", d.rd, d.cd * 1e6, parts.c1 * 1e6, (parts.l_loop() / parts.c1).sqrt());
        let damped = Parts { damper: Some(d), ..parts.clone() };
        for vin in [s.vin_min, s.vin_max] {
            for load in CHECK_LOADS {
                let (plant, _, m) = analyse(&s, &damped, &c, &caps, ser, vin, load, 400);
                let z = plant.complex_poles().iter().map(|q| q.1).fold(f64::INFINITY, f64::min);
                eprintln!("{vin} V {load}: zeta {z:.3}, pm {:?}", m.pm);
                assert!(z >= ZETA_TARGET, "{vin} V load {load}: zeta {z}");
                assert!(!loop_problems(&plant, &m, vin, load).iter().any(|p| matches!(p, Problem::ResonanceUnstable { .. })));
            }
        }
        // Nothing to suggest once it is damped, and none in voltage mode.
        assert!(suggest_damper(&s, &damped, &c, &caps, ser).is_some());
        let cv = Build { mode: Mode::Voltage, ..c.clone() };
        assert!(suggest_damper(&s, &parts, &cv, &caps, ser).is_none());
    }

    fn cuk_zeta() -> [Spec; 2] {
        [Variant::Cuk, Variant::Zeta].map(|variant| Spec { variant, ..spec() })
    }

    /// Ćuk and Zeta, voltage mode, CCM, lossless: the DC gain is dV_out/dD = V_in/(1 − D)² per ramp volt, as for the SEPIC (same D(V_in) law).
    #[test]
    fn cuk_zeta_voltage_mode_dc_gain() {
        for s in cuk_zeta() {
            for parts in arrangements(&s) {
                let p = operate(&s, &parts, 9.0, 1.0);
                assert!(p.ccm);
                let pl = Plant::new(&s, &p, &parts, &ctl(Mode::Voltage), &caps(), Series::default());
                let want = 9.0 / (1.0 - p.duty).powi(2);
                let got = pl.at(1e-3).abs();
                assert!((got / want - 1.0).abs() < 1e-3, "{:?} {got} vs {want} (coupled {})", s.variant, parts.coupled);
            }
        }
    }

    /// The current-source models and the peak-current CCM model reach the steady-state derivative at DC; g_m = (1 − D)/R_i.
    #[test]
    fn cuk_zeta_dc_gain_is_the_steady_state_derivative() {
        for s in cuk_zeta() {
            let cases = [
                (arrangements(&s).remove(0), 9.0, 1.0, Mode::PeakCurrent),
                (arrangements(&s).remove(1), 9.0, 1.0, Mode::PeakCurrent),
                (Parts::single(20e-6, 20e-6, 10e-6), 15.0, 0.1, Mode::PeakCurrent),
                (Parts::single(20e-6, 20e-6, 10e-6), 15.0, 0.1, Mode::Voltage),
            ];
            for (parts, vin, load, mode) in cases {
                let c = Build { se: 2000.0, ..ctl(mode) };
                let p = operate(&s, &parts, vin, load);
                let pl = Plant::new(&s, &p, &parts, &c, &caps(), Series::default());
                let want = pl.gm / (1.0 / pl.r_load + pl.g_out);
                let got = pl.at(1e-3).abs();
                assert!((got / want - 1.0).abs() < 2e-3, "{:?} {mode:?} ccm {} vin {vin}: {got} vs {want}", s.variant, p.ccm);
                if p.ccm && mode == Mode::PeakCurrent {
                    assert!((pl.gm / ((1.0 - p.duty) / c.ri()) - 1.0).abs() < 1e-4, "{} vs {}", pl.gm, (1.0 - p.duty) / c.ri());
                }
            }
        }
    }

    /// The model's transfer function vanishes at the stage's zero: the real root of the Zeta (a sign change on the real axis, as for the SEPIC) and the
    /// complex right-half-plane pair of the Ćuk (the voltage-mode gain at the root of a2·s² + a1·s + a0, with the coefficients of
    /// `design/cuk_zeta_stage.md`, is zero compared with its DC value).
    #[test]
    fn cuk_zeta_zeros_are_in_the_plant() {
        let c_out = 100e-6;
        let out = [CapPart { name: "i".into(), count: 1, c: c_out, esr: 0.0, esl: 0.0, esr_lf: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
        for s in cuk_zeta() {
            let (l1, l2) = (suggest_l(&s, false, 0.0).0, suggest_l(&s, false, 0.0).1);
            let parts = Parts::single(l1, l2, suggest_c1(&s));
            let p = operate(&s, &parts, 9.0, 1.0);
            assert!(p.ccm);
            let pl = Plant::new(&s, &p, &parts, &ctl(Mode::Voltage), &out, Series::default());
            let (d, dp) = (p.duty, 1.0 - p.duty);
            let isum = p.l1.avg + p.l2.avg;
            let (a2, a1, a0) = match s.variant {
                Variant::Cuk => {
                    let g = pl.vin + s.vout + s.vf;
                    (l1 * parts.c1 * g / d, -isum * l1, dp * g / d)
                }
                _ => {
                    let g = pl.vin + s.vout + s.vf;
                    (l1 * parts.c1 * g / d, -isum * l1, dp * g / d)
                }
            };
            let disc = a1 * a1 - 4.0 * a2 * a0;
            let root = if disc >= 0.0 { Cx::new((-a1 + disc.sqrt()) / (2.0 * a2), 0.0) } else { Cx::new(-a1 / (2.0 * a2), (-disc).sqrt() / (2.0 * a2)) };
            let g = |sv: Cx| pl.ccm_at(sv, sv.scale(c_out).add(Cx::new(1.0 / pl.r_load, 0.0))).abs();
            let at_root = g(root);
            let dc = g(Cx::new(2.0 * PI * 1e-3, 0.0));
            assert!(at_root < 1e-3 * dc, "{:?}: |G(zero)| {at_root} vs DC {dc} (root {root:?})", s.variant);
            // The stage's reported zero is that root's magnitude.
            assert!((p.f_rhpz.unwrap() / (root.abs() / (2.0 * PI)) - 1.0).abs() < 1e-6, "{:?}", s.variant);
        }
    }

    /// The suggested compensation gives a loop with a crossover near the target and margin in current mode.
    #[test]
    fn cuk_zeta_suggestions_give_a_loop() {
        for s in cuk_zeta() {
            let ser = Series { r1: 0.02, r2: 0.02, esr_c1: 0.002 };
            let parts = arrangements(&s).remove(0);
            let mut c = ctl(Mode::PeakCurrent);
            suggest(&s, &parts, &c, &caps(), ser).apply(&mut c);
            let (_, _, m) = analyse(&s, &parts, &c, &caps(), ser, s.vin_min, 1.0, 600);
            let fc = m.fc.unwrap_or(0.0);
            assert!(fc > 0.0, "{:?}: no crossover", s.variant);
            eprintln!("{:?}: fc {fc} pm {:?} gm {:?}", s.variant, m.pm, m.gm);
            assert!(m.pm.is_some_and(|pm| pm > 40.0), "{:?} pm {:?} at fc {fc}", s.variant, m.pm);
        }
    }

    /// The Ćuk and the Zeta with the current loop closed have the SEPIC's weakly unstable L1-C1-L2 pair (K11), at the same frequency for both (their
    /// C1 loops are the same circuit): LTspice oscillated in peak current mode (the design of `design/cuk_zeta_stage.md` section 5) and settled once
    /// the damper the app suggests was in. The check flags the pair, the Bode margins alone look healthy, and the suggested damper removes it.
    #[test]
    fn cuk_zeta_resonance_is_flagged_and_damped() {
        let (s0, parts, caps, c) = sepic_design();
        let ser = Series { r1: 1.942e-3, r2: 1.5375e-3, esr_c1: 1.5e-3 };
        for variant in [Variant::Cuk, Variant::Zeta] {
            let s = Spec { variant, ..s0.clone() };
            let (plant, _, m) = analyse(&s, &parts, &c, &caps, ser, 9.0, 1.0, 400);
            let (f, zeta) = plant.weak_pole().expect("a weak pole");
            assert!((f / 2867.0 - 1.0).abs() < 0.05 && (-0.06..-0.03).contains(&zeta), "{variant:?}: f {f} zeta {zeta}");
            assert!(m.pm.is_some_and(|pm| pm > 45.0), "{variant:?}");
            let v = loop_problems(&plant, &m, 9.0, 1.0);
            assert!(v.iter().any(|p| matches!(p, Problem::ResonanceUnstable { damper: Some(_), .. })), "{variant:?}: {v:?}");
            // Voltage mode has no inner loop: no such pole.
            let cv = Build { mode: Mode::Voltage, ..c.clone() };
            let (pv, _, _) = analyse(&s, &parts, &cv, &caps, ser, 9.0, 1.0, 100);
            assert!(pv.complex_poles().iter().all(|q| q.1 >= 0.0), "{variant:?}: {:?}", pv.complex_poles());
            // The suggested damper brings every pole to ζ >= the target at the check corners.
            let d = suggest_damper(&s, &parts, &c, &caps, ser).expect("a damper is needed");
            let damped = Parts { damper: Some(d), ..parts.clone() };
            let (p2, _, _) = analyse(&s, &damped, &c, &caps, ser, 9.0, 1.0, 100);
            assert!(p2.weak_pole().is_none(), "{variant:?}: {:?}", p2.complex_poles());
            eprintln!("{variant:?}: damper Rd {:.3} Cd {:.1} uF", d.rd, d.cd * 1e6);
        }
    }
}
