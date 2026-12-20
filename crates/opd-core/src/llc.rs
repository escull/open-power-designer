// SPDX-License-Identifier: GPL-3.0-or-later
//! LLC resonant converter (slice 9): half bridge or full bridge driving the series Lr-Cr tank and the magnetising inductance Lm of a transformer with a
//! centre-tapped or full-bridge rectifier into a stiff output (the output capacitor's ripple is not part of the tank). Own derivation, `design/llc_stage.md`.
//!
//! The tank is solved in the time domain, exactly: with the output clamp at the rectifier the circuit is piecewise linear, in three modes per half period:
//! - power transfer (a rectifier conducts): Lm is clamped to ±n·(V_o + drops), Lr and Cr resonate (ω1 = 1/√(Lr·Cr)) round the source less the clamp, the magnetising current ramps;
//! - free (no rectifier current): i_r = i_m, Lr + Lm resonate with Cr (ω2 = 1/√((Lr + Lm)·Cr)) until the voltage across Lm reaches the clamp;
//! each mode's solution is a sinusoid, the events (the secondary current reaching zero, Lm reaching the clamp) are found by bisection. The periodic steady state has the
//! half-wave symmetry x(T/2) = −x(0). The frequency for a given input voltage and load current is found
//! by a Newton solve on the state and the frequency together, which starts from the first-harmonic gain.
//! State: resonant current i_r, magnetising current i_m (both primary side), the voltage v_c on Cr (its DC part, V_in/2 of a half bridge, left out).

use crate::capacitors::Cx;
use crate::flyback::ExtraPower;
use std::f64::consts::PI;

/// The drive: a half bridge swings the tank by ±V_in/2 (the capacitor takes the DC), a full bridge by ±V_in.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    #[default]
    Half,
    Full,
}

impl Variant {
    pub fn name(self) -> &'static str {
        match self {
            Variant::Half => "LLC half bridge",
            Variant::Full => "LLC full bridge",
        }
    }

    /// Share of V_in across the tank during a half period.
    pub fn share(self) -> f64 {
        if self == Variant::Half { 0.5 } else { 1.0 }
    }
}

/// Secondary rectification: a centre tap (N2 = one half, one diode drop) or a full-bridge rectifier (N2 = the winding, two drops).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Secondary {
    #[default]
    CenterTap,
    FullBridgeRect,
}

impl Secondary {
    pub const ALL: [Secondary; 2] = [Secondary::CenterTap, Secondary::FullBridgeRect];

    pub fn name(self) -> &'static str {
        match self {
            Secondary::CenterTap => "Centre-tapped full wave",
            Secondary::FullBridgeRect => "Full-bridge rectifier",
        }
    }
}

impl Secondary {
    pub fn drops(self) -> f64 {
        if self == Secondary::FullBridgeRect { 2.0 } else { 1.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub variant: Variant,
    pub secondary: Secondary,
    pub vin_min: f64,
    pub vin_max: f64,
    pub vout: f64,
    /// Full-load output current (A); the load range of the app's corners is its fractions.
    pub iout: f64,
    pub vf: f64,
    /// Turns ratio N1/N2, resonant inductance and capacitance, magnetising inductance (SI).
    pub n: f64,
    pub lr: f64,
    pub cr: f64,
    pub lm: f64,
    /// Highest operating frequency the controller allows (Hz) and the dead time (s), the effective Coss of one switch with its stray capacitance (F).
    pub f_max: f64,
    pub dead_time: f64,
    pub c_eq: f64,
    /// The fed-back losses (tab 6): what the tank carries as an extra drop at the clamp, and what the source supplies besides; `None`: the lossless tank.
    pub extra: Option<ExtraPower>,
    /// A resistance in series with the tank (ohm, primary referred), solved exactly: used by the small-signal model (`llc_control`); 0 elsewhere.
    pub r_series: f64,
}

impl Spec {
    /// Resonant frequency of Lr and Cr (Hz).
    pub fn fr(&self) -> f64 {
        1.0 / (2.0 * PI * (self.lr * self.cr).sqrt())
    }

    /// The frequency of the second resonance, Lr + Lm with Cr: the lowest the converter works (the gain peak lies between it and fr).
    pub fn f_crit(&self) -> f64 {
        1.0 / (2.0 * PI * ((self.lr + self.lm) * self.cr).sqrt())
    }

    pub fn ln(&self) -> f64 {
        self.lm / self.lr
    }

    /// The output side's voltage across Lm while a rectifier conducts, primary referred (V).
    pub fn clamp(&self) -> f64 {
        self.n * (self.vout + self.secondary.drops() * self.vf)
    }

    /// The voltage an off rectifier device blocks (V): a centre tap's device sees both halves less the conducting drop, a full-bridge rectifier's the output and one drop.
    pub fn rectifier_voltage(&self) -> f64 {
        match self.secondary {
            Secondary::CenterTap => 2.0 * self.vout + self.vf,
            Secondary::FullBridgeRect => self.vout + self.vf,
        }
    }

    /// Characteristic impedance √(Lr/Cr) (Ω).
    pub fn z0(&self) -> f64 {
        (self.lr / self.cr).sqrt()
    }

    /// Q at output current `i` (A): Z0 over the AC load resistance 8·n²·R_load/π² (first-harmonic definition; R_load = V_out/i).
    pub fn q_at(&self, i: f64) -> f64 {
        self.z0() * PI * PI * i / (8.0 * self.n * self.n * self.vout.max(1e-12))
    }

    /// A starting 300 W design (a 360-420 V bus to 24 V / 12.5 A, 200 kHz resonance) with the suggested turns ratio and tank.
    pub fn starter(variant: Variant, secondary: Secondary) -> Spec {
        let mut s = Spec { variant, secondary, vin_min: 360.0, vin_max: 420.0, vout: 24.0, iout: 12.5, vf: 0.5, n: 1.0, lr: 30e-6, cr: 21e-9, lm: 150e-6, f_max: 300e3, dead_time: 150e-9, c_eq: 250e-12, extra: None, r_series: 0.0 };
        s.n = suggest_n(&s);
        let (lr, cr, lm) = suggest_tank(&s, 200e3, 5.0, 1.1).unwrap_or((s.lr, s.cr, s.lm));
        (s.lr, s.cr, s.lm) = (lr, cr, lm);
        s
    }
}

/// Turns ratio for unity gain at the middle of the input range: n = V_in,avg·share / (V_o + drops).
pub fn suggest_n(s: &Spec) -> f64 {
    0.5 * (s.vin_min + s.vin_max) * s.variant.share() / (s.vout + s.secondary.drops() * s.vf)
}

/// First-harmonic voltage gain M = V_out'/V_in,eff at normalised frequency `fn_ = f/f_r` for `ln` and `q`.
pub fn fha_gain(ln: f64, q: f64, fn_: f64) -> f64 {
    let a = 1.0 + (1.0 / ln) * (1.0 - 1.0 / (fn_ * fn_));
    let b = q * (fn_ - 1.0 / fn_);
    1.0 / (a * a + b * b).sqrt()
}

/// Peak of the first-harmonic gain over fn (the maximum gain at `q`), by a scan and refinement.
pub fn fha_peak(ln: f64, q: f64) -> f64 {
    let mut best = 0.0f64;
    let mut lo = 0.2;
    let mut hi = 1.2;
    for _ in 0..4 {
        let mut arg = lo;
        let steps = 400;
        for k in 0..=steps {
            let f = lo + (hi - lo) * k as f64 / steps as f64;
            let m = fha_gain(ln, q, f);
            if m > best {
                best = m;
                arg = f;
            }
        }
        let w = (hi - lo) / 20.0;
        (lo, hi) = ((arg - w).max(0.05), arg + w);
    }
    best
}

/// Resonant tank for the lowest input voltage at full load: the largest Q whose first-harmonic peak gain reaches `margin` × the gain needed at V_in min
/// (the peak is found by a scan), with `ln` = Lm/Lr and the resonance `fr`. Returns (Lr, Cr, Lm).
pub fn suggest_tank(s: &Spec, fr: f64, ln: f64, margin: f64) -> Option<(f64, f64, f64)> {
    let m_need = margin * s.clamp() / (s.vin_min * s.variant.share());
    if m_need <= 1.0 {
        // No boost needed at the lowest input: any Q (use a moderate one).
        let q = 0.4;
        let rac = 8.0 * s.n * s.n * s.vout / (PI * PI * s.iout);
        let z0 = q * rac;
        return Some((z0 / (2.0 * PI * fr), 1.0 / (2.0 * PI * fr * z0), ln * z0 / (2.0 * PI * fr)));
    }
    // fha_peak falls with Q: bisect.
    let (mut lo, mut hi) = (1e-3, 5.0);
    if fha_peak(ln, lo) < m_need {
        return None;
    }
    for _ in 0..50 {
        let mid = 0.5 * (lo + hi);
        if fha_peak(ln, mid) >= m_need { lo = mid } else { hi = mid }
    }
    let q = lo;
    let rac = 8.0 * s.n * s.n * s.vout / (PI * PI * s.iout);
    let z0 = q * rac;
    Some((z0 / (2.0 * PI * fr), 1.0 / (2.0 * PI * fr * z0), ln * z0 / (2.0 * PI * fr)))
}

/// The largest magnetising inductance that still swings the half-bridge node the full input voltage within the dead time at the frequency `fs` and the input voltage
/// `vin`: the magnetising current at the switching instant is about n·V'/(4·Lm·fs), the node needs 2·C_eq·V_in / that current, so
/// Lm ≤ n·V'·t_dead / (8·C_eq·V_in·fs); `margin` > 1 leaves headroom.
pub fn lm_for_zvs(s: &Spec, vin: f64, fs: f64, margin: f64) -> f64 {
    s.clamp() * s.dead_time / (8.0 * s.c_eq * vin * fs * margin)
}

// ---- the time-domain tank ------------------------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
struct X {
    ir: f64,
    im: f64,
    vc: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    /// A rectifier conducts: σ = +1 for the one that clamps Lm at +n·V', −1 for the other.
    Power(f64),
    Free,
}

#[derive(Debug, Clone, Copy)]
struct Tank {
    lr: f64,
    cr: f64,
    lm: f64,
    vcl: f64,
    vs: f64,
    /// Series resistance in the tank (ohm; primary referred): 0 for the operating points, whose losses are carried as a drop; the small-signal model needs its damping.
    r: f64,
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    t0: f64,
    dur: f64,
    mode: Mode,
    x: X,
}

impl Tank {
    fn w1(&self) -> f64 {
        1.0 / (self.lr * self.cr).sqrt()
    }

    fn w2(&self) -> f64 {
        1.0 / ((self.lr + self.lm) * self.cr).sqrt()
    }

    fn mode(&self, x: X) -> Mode {
        let d = x.ir - x.im;
        // A secondary current this small is decided by the voltage across Lm instead (so that a finite-difference nudge of i_m cannot flip the mode).
        let eps = 1e-5 * (x.ir.abs() + x.im.abs() + 1e-2);
        if d > eps {
            Mode::Power(1.0)
        } else if d < -eps {
            Mode::Power(-1.0)
        } else {
            let vlm = self.vlm_free(x);
            if vlm > self.vcl {
                Mode::Power(1.0)
            } else if vlm < -self.vcl {
                Mode::Power(-1.0)
            } else {
                Mode::Free
            }
        }
    }

    /// The voltage across Lm in the free mode (V).
    fn vlm_free(&self, x: X) -> f64 {
        self.lm * (self.vs - x.vc - self.r * x.ir) / (self.lr + self.lm)
    }

    /// A series L, Cr, r ringing from current `i0` and capacitor voltage `u0` about its rest voltage: (current, capacitor voltage about the rest) after `t`.
    fn ring(&self, l: f64, i0: f64, u0: f64, t: f64) -> (f64, f64) {
        let a = self.r / (2.0 * l);
        let w = (1.0 / (l * self.cr) - a * a).max(1e-6).sqrt();
        let (c, s, e) = ((w * t).cos(), (w * t).sin(), (-a * t).exp());
        (e * (i0 * c - (u0 / l + a * i0) / w * s), e * (u0 * c + (i0 / self.cr + a * u0) / w * s))
    }

    /// The state after `t` in `mode` from `x`.
    fn at(&self, x: X, mode: Mode, t: f64) -> X {
        match mode {
            Mode::Power(sg) => {
                let rest = self.vs - sg * self.vcl;
                let (i, u) = self.ring(self.lr, x.ir, x.vc - rest, t);
                X { ir: i, im: x.im + sg * self.vcl * t / self.lm, vc: rest + u }
            }
            Mode::Free => {
                let (i, u) = self.ring(self.lr + self.lm, x.ir, x.vc - self.vs, t);
                X { ir: i, im: i, vc: self.vs + u }
            }
        }
    }

    /// The signed quantity that must stay positive in `mode`: the secondary current of a power mode, the clamp margin of the free mode.
    fn margin(&self, x0: X, mode: Mode, t: f64) -> f64 {
        let x = self.at(x0, mode, t);
        match mode {
            Mode::Power(sg) => sg * (x.ir - x.im),
            Mode::Free => self.vcl - self.vlm_free(x).abs(),
        }
    }

    /// Time to the first event in (0, t_max] (the margin leaving positive), if any.
    fn event(&self, x0: X, mode: Mode, t_max: f64) -> Option<f64> {
        let tfast = 2.0 * PI * (self.lr * self.cr).sqrt();
        let n = ((t_max / (tfast / 48.0)).ceil() as usize).clamp(1, 6000);
        let dt = t_max / n as f64;
        let mut prev = self.margin(x0, mode, 0.0);
        let mut t_prev = 0.0;
        for k in 1..=n {
            let t = dt * k as f64;
            let m = self.margin(x0, mode, t);
            if prev > 0.0 && m <= 0.0 {
                let (mut lo, mut hi) = (t_prev, t);
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if self.margin(x0, mode, mid) > 0.0 { lo = mid } else { hi = mid }
                }
                return Some(0.5 * (lo + hi));
            }
            if m > 0.0 {
                prev = m;
                t_prev = t;
            } else if prev <= 0.0 {
                // Still not positive (a mode entered at zero margin that has not grown yet): keep going.
                t_prev = t;
            }
        }
        None
    }

    /// The modes of one half period from `x` (drive positive), as segments.
    fn half(&self, x: X, t_half: f64) -> Vec<Segment> {
        let mut segs = Vec::new();
        let (mut t, mut x) = (0.0, x);
        let mut mode = self.mode(x);
        for _ in 0..48 {
            if t >= t_half * (1.0 - 1e-12) {
                break;
            }
            let left = t_half - t;
            let (dur, event) = match self.event(x, mode, left) {
                Some(d) if d < left => (d.max(1e-12 * t_half).min(left), true),
                _ => (left, false),
            };
            segs.push(Segment { t0: t, dur, mode, x });
            x = self.at(x, mode, dur);
            t += dur;
            if event {
                // The next mode follows from the event, not from a threshold test at its edge: a secondary current reaching zero frees the tank; Lm reaching the clamp starts
                // the rectifier on that side.
                let vlm = self.vlm_free(x);
                mode = match mode {
                    // The free tank is only valid while Lm stays inside the clamp: after the secondary current ends with the source still pushing Lm beyond it, the other
                    // rectifier takes over at once.
                    Mode::Power(_) if vlm.abs() <= self.vcl * (1.0 + 1e-6) => Mode::Free,
                    _ => Mode::Power(if vlm >= 0.0 { 1.0 } else { -1.0 }),
                };
            }
        }
        if t < t_half * (1.0 - 1e-12) {
            // Chattering: ride the rest of the half period in the last mode.
            if let Some(last) = segs.last().copied() {
                segs.push(Segment { t0: t, dur: t_half - t, mode: last.mode, x });
            }
        }
        segs
    }


    fn end(&self, segs: &[Segment]) -> X {
        let s = segs.last().unwrap();
        self.at(s.x, s.mode, s.dur)
    }

    fn state_at(&self, segs: &[Segment], t: f64) -> X {
        for s in segs {
            if t <= s.t0 + s.dur {
                return self.at(s.x, s.mode, (t - s.t0).clamp(0.0, s.dur));
            }
        }
        self.end(segs)
    }
}

/// The periodic steady state at frequency `fs` from the guess `x`: the fixed point of the half-wave map x → −x(T/2). A few plain iterations (the output clamp damps them)
/// bring the state close, then Newton's method on F(x) = x + x(T/2) with a finite-difference Jacobian finishes it.
fn steady(t: &Tank, fs: f64, guess: X) -> Option<(X, Vec<Segment>)> {
    let t_half = 0.5 / fs;
    let zc = (t.lr / t.cr).sqrt();
    let end = |x: X| {
        let e = t.end(&t.half(x, t_half));
        [e.ir, e.im, e.vc / zc]
    };
    let v = |x: X| [x.ir, x.im, x.vc / zc];
    let from = |a: [f64; 3]| X { ir: a[0], im: a[1], vc: a[2] * zc };
    let mut a = v(guess);
    let norm = |f: [f64; 3]| f[0].abs() + f[1].abs() + f[2].abs();
    let resid = |a: [f64; 3]| {
        let e = end(from(a));
        [a[0] + e[0], a[1] + e[1], a[2] + e[2]]
    };
    let mut f = resid(a);
    for _ in 0..40 {
        let scale = a[0].abs() + a[1].abs() + a[2].abs() + 1e-9;
        if norm(f) < 1e-10 * scale {
            let x = from(a);
            return Some((x, t.half(x, t_half)));
        }
        // Jacobian of F: I + d end / d x.
        let mut j = [[0.0; 3]; 3];
        for c in 0..3 {
            let h = 1e-7 * scale;
            let mut ap = a;
            ap[c] += h;
            let fp = resid(ap);
            for r in 0..3 {
                j[r][c] = (fp[r] - f[r]) / h;
            }
        }
        let Some(dx) = solve(j, [-f[0], -f[1], -f[2]]) else { break };
        let mut step = 1.0;
        let mut ok = false;
        for _ in 0..12 {
            let an = [a[0] + step * dx[0], a[1] + step * dx[1], a[2] + step * dx[2]];
            let fnew = resid(an);
            if norm(fnew) < norm(f) {
                (a, f, ok) = (an, fnew, true);
                break;
            }
            step *= 0.5;
        }
        if !ok {
            break;
        }
    }
    let scale = a[0].abs() + a[1].abs() + a[2].abs() + 1e-9;
    if norm(f) < 1e-7 * scale {
        let x = from(a);
        return Some((x, t.half(x, t_half)));
    }
    // Newton fails at the sharp onset of conduction (the map has a corner there): the plain iteration, slow but safe.
    for _ in 0..6000 {
        let e = end(from(a));
        let next = [-e[0], -e[1], -e[2]];
        let d = (next[0] - a[0]).abs() + (next[1] - a[1]).abs() + (next[2] - a[2]).abs();
        a = next;
        if d < 1e-9 * (a[0].abs() + a[1].abs() + a[2].abs() + 1e-9) {
            let x = from(a);
            return Some((x, t.half(x, t_half)));
        }
    }
    None
}

/// Solves the N×N system j·x = b by Gaussian elimination with pivoting.
fn solve<const N: usize>(mut j: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for c in 0..N {
        let p = (c..N).max_by(|&a, &b2| j[a][c].abs().total_cmp(&j[b2][c].abs()))?;
        if j[p][c].abs() < 1e-14 {
            return None;
        }
        j.swap(c, p);
        b.swap(c, p);
        for r in c + 1..N {
            let k = j[r][c] / j[c][c];
            for cc in c..N {
                j[r][cc] -= k * j[c][cc];
            }
            b[r] -= k * b[c];
        }
    }
    let mut x = [0.0; N];
    for r in (0..N).rev() {
        let s: f64 = (r + 1..N).map(|c| j[r][c] * x[c]).sum();
        x[r] = (b[r] - s) / j[r][r];
    }
    Some(x)
}

/// The first-harmonic state at a drive edge: the resonant current and capacitor voltage of the phasor solution with the AC load resistance for `iload` (the starting point of
/// the exact solve). i_m is taken equal to i_r (the secondary current is about zero at the edge).
fn fha_state(s: &Spec, vin: f64, iload: f64, fs: f64) -> X {
    let w = 2.0 * PI * fs;
    let rac = 8.0 * s.n * s.n * (s.vout + s.secondary.drops() * s.vf) / (PI * PI * iload.max(1e-6));
    let (xlm, xlr, xc) = (w * s.lm, w * s.lr, 1.0 / (w * s.cr));
    // Z = jXlr − jXc + (jXlm ∥ Rac) = jXlr − jXc + (Rac·Xlm² + j·Rac²·Xlm)/(Rac² + Xlm²)
    let den = rac * rac + xlm * xlm;
    let (re, im) = (rac * xlm * xlm / den, xlr - xc + rac * rac * xlm / den);
    let zmag = (re * re + im * im).sqrt();
    let vs1 = 4.0 * s.variant.share() * vin / PI;
    let ir = vs1 / zmag;
    let phi = im.atan2(re);
    let i0 = -ir * phi.sin();
    // Above resonance Lm is clamped for the whole half period and the secondary current is still flowing at the edge: i_m starts at its negative peak.
    let im0 = if fs >= s.fr() { -s.clamp() / (4.0 * s.lm * fs) } else { i0 };
    X { ir: i0.min(im0), im: im0, vc: -ir * xc * phi.cos() }
}

/// The operating point as an algebraic problem: Newton on (i_r0, i_m0, v_c0, f_s) with the half-wave periodicity (3 equations) and the mean output current equal to the
/// load (1). Near the resonance the lossless tank has almost no damping (the eigenvalue of the half-period map approaches 1), so iterating the map is slow or does not settle: this finds what the
/// iteration cannot reach.
fn newton_point(s: &Spec, vin: f64, iload: f64, fs0: f64, x0: X) -> Option<(f64, X)> {
    let t = tank(s, vin);
    let (fr, zc) = (s.fr(), (s.lr / s.cr).sqrt());
    let res = |a: [f64; 4]| -> Option<[f64; 4]> {
        let fs = a[3] * fr;
        if !(fs > 0.05 * fr) || !a.iter().all(|v| v.is_finite()) {
            return None;
        }
        let x = X { ir: a[0], im: a[1], vc: a[2] * zc };
        let segs = t.half(x, 0.5 / fs);
        let e = t.end(&segs);
        let (iout, _) = integrals(&t, s, &segs, fs);
        Some([a[0] + e.ir, a[1] + e.im, a[2] + e.vc / zc, (iout - iload) / s.n])
    };
    let norm = |f: [f64; 4]| f.iter().map(|v| v.abs()).sum::<f64>();
    let mut a = [x0.ir, x0.im, x0.vc / zc, fs0 / fr];
    let mut f = res(a)?;
    let tol = 1e-9 * (iload / s.n + 1e-3);
    for _ in 0..80 {
        if norm(f) < tol {
            return Some((a[3] * fr, X { ir: a[0], im: a[1], vc: a[2] * zc }));
        }
        let mut j = [[0.0; 4]; 4];
        for c in 0..4 {
            let h = 1e-6 * (a[c].abs() + 0.01);
            let mut ap = a;
            ap[c] += h;
            let fp = res(ap)?;
            for r in 0..4 {
                j[r][c] = (fp[r] - f[r]) / h;
            }
        }
        let mut dx = solve(j, [-f[0], -f[1], -f[2], -f[3]])?;
        // Trust region: the frequency moves at most 3 % of fr and the states at most their own size (+ 1 A) per step: the map has corners where a long step lands on
        // the wrong mode sequence.
        let lim = [a[0].abs() + 1.0, a[1].abs() + 1.0, a[2].abs() + 1.0, 0.03];
        let k = (0..4).map(|i| lim[i] / dx[i].abs().max(1e-300)).fold(1.0f64, f64::min);
        for v in dx.iter_mut() {
            *v *= k;
        }
        let mut step = 1.0;
        let mut ok = false;
        for _ in 0..20 {
            let an = [a[0] + step * dx[0], a[1] + step * dx[1], a[2] + step * dx[2], a[3] + step * dx[3]];
            if let Some(fnew) = res(an) {
                if norm(fnew) < norm(f) {
                    (a, f, ok) = (an, fnew, true);
                    break;
                }
            }
            step *= 0.5;
        }
        if !ok {
            return None;
        }
    }
    None
}

fn lm_point(s: &Spec, vin: f64, iload: f64, fs0: f64, x0: X) -> Option<(f64, X)> {
    let t = tank(s, vin);
    let (fr, zc) = (s.fr(), (s.lr / s.cr).sqrt());
    let res = |a: [f64; 4]| -> Option<[f64; 4]> {
        let fs = a[3] * fr;
        if !(fs > 0.05 * fr) || !a.iter().all(|v| v.is_finite()) {
            return None;
        }
        let x = X { ir: a[0], im: a[1], vc: a[2] * zc };
        let segs = t.half(x, 0.5 / fs);
        let e = t.end(&segs);
        let (iout, _) = integrals(&t, s, &segs, fs);
        Some([a[0] + e.ir, a[1] + e.im, a[2] + e.vc / zc, (iout - iload) / s.n])
    };
    let sq = |f: [f64; 4]| f.iter().map(|v| v * v).sum::<f64>();
    let mut a = [x0.ir, x0.im, x0.vc / zc, fs0 / fr];
    let mut f = res(a)?;
    let tol = 1e-9 * (iload / s.n + 1e-3);
    let mut lambda = 1e-3;
    for _ in 0..120 {
        if sq(f).sqrt() < tol {
            return Some((a[3] * fr, X { ir: a[0], im: a[1], vc: a[2] * zc }));
        }
        let mut j = [[0.0; 4]; 4];
        for c in 0..4 {
            let h = 1e-6 * (a[c].abs() + 0.01);
            let mut ap = a;
            ap[c] += h;
            let fp = res(ap)?;
            for r in 0..4 {
                j[r][c] = (fp[r] - f[r]) / h;
            }
        }
        // Levenberg-Marquardt: (JᵀJ + λ·diag(JᵀJ)) dx = −Jᵀ f.
        let mut jtj = [[0.0; 4]; 4];
        let mut jtf = [0.0; 4];
        for r in 0..4 {
            for c in 0..4 {
                for k in 0..4 {
                    jtj[r][c] += j[k][r] * j[k][c];
                }
            }
            for k in 0..4 {
                jtf[r] -= j[k][r] * f[k];
            }
        }
        let mut improved = false;
        for _ in 0..30 {
            let mut m = jtj;
            for d in 0..4 {
                m[d][d] += lambda * (jtj[d][d] + 1e-12);
            }
            if let Some(dx) = solve(m, jtf) {
                let an = [a[0] + dx[0], a[1] + dx[1], a[2] + dx[2], a[3] + dx[3]];
                if let Some(fnew) = res(an) {
                    if sq(fnew) < sq(f) {
                        (a, f, improved) = (an, fnew, true);
                        lambda = (lambda / 4.0).max(1e-12);
                        break;
                    }
                }
            }
            lambda *= 4.0;
        }
        if !improved {
            return None;
        }
    }
    None
}



// ---- operating point -----------------------------------------------------------------------------------------------------------------------------------------

use crate::flyback::Current;

/// The node's swing time may pass the dead time by this much before zero-voltage switching is reported lost: the swing
/// estimate (2·C_eq·V_in at the turn-off current) is far coarser than half a percent, and the wound transformer's rounded
/// turns move it by that much (the flux limit has the same tolerance, `magnetics::B_LIMIT_OVER`).
pub const ZVS_TOLERANCE: f64 = 1.005;

/// Zero-voltage turn-on of the bridge switches: the node swings the input voltage with the switching current i in `t_tr` (needs i > 0, an inductive tank).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zvs {
    pub i: f64,
    pub t_tr: f64,
    pub ok: bool,
    /// Drain-source voltage left at the turn-on (V) when it does not make it.
    pub v_ds_on: f64,
}

/// One operating point at an input voltage and a load (fraction of full load).
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub vin: f64,
    pub load: f64,
    pub iout: f64,
    /// Operating frequency (Hz), its ratio to the resonance, the gain M = n·V'/(V_in·share) the output needs.
    pub fs: f64,
    pub fn_: f64,
    pub gain: f64,
    /// A solution was found at or below `f_max`; `above_fmax`: the frequency needed is above `f_max` (the converter cannot regulate that low a load); `no_solution`: not even the gain peak reaches the load.
    pub valid: bool,
    pub above_fmax: bool,
    pub no_solution: bool,
    /// Time the rectifier conducts per half period (s) and as a share of it (the conduction angle / π).
    pub t_cond: f64,
    pub cond: f64,
    /// Resonant current (the primary), magnetising current, each bridge switch (one half period each).
    pub ir: Current,
    pub im: Current,
    pub fet: Current,
    /// Current at the switching instant (A, positive: inductive) and the zero-voltage turn-on.
    pub i_off: f64,
    pub zvs: Zvs,
    /// Each rectifier device (pair), the secondary winding (a centre tap's half), and the rectifier's current when the half period ends (0: it turned off by itself).
    pub rect: Current,
    pub sec: Current,
    pub i_rect_off: f64,
    /// Resonant capacitor: peak total voltage and peak AC voltage; resonant inductor peak voltage.
    pub vcr_pk: f64,
    pub vcr_ac: f64,
    pub vlr_pk: f64,
    pub i_source: f64,
    pub i_cin_rms: f64,
    pub i_cout_rms: f64,
    pub p_out: f64,
    pub p_rect: f64,
    pub p_in: f64,
    /// The fed-back losses the tank carries (W: the resistance's loss, plus the clamp drop's when the rectifier drops differ from tab 1's), and those the source supplies besides (W).
    pub p_extra: f64,
    pub p_input: f64,
    /// The voltage across Lm while a rectifier conducts at this point (V): `Spec::clamp` plus the drop of `p_extra`.
    pub vcl: f64,
    /// The resistance in the tank at this point (ohm, primary referred): the series-path losses it carries (`operate_with`), 0 for a lossless tank.
    pub r_series: f64,
    state: X,
}

fn tank(s: &Spec, vin: f64) -> Tank {
    Tank { lr: s.lr, cr: s.cr, lm: s.lm, vcl: s.clamp(), vs: vin * s.variant.share(), r: s.r_series }
}

/// Mean output current (A) over a period of the steady state `segs` and the integral of i_r over a half period (A·s), exactly (the integrals of the modes' sinusoids).
fn integrals(t: &Tank, s: &Spec, segs: &[Segment], fs: f64) -> (f64, f64) {
    let mut sec_charge = 0.0;
    let mut ir_charge = 0.0;
    for g in segs {
        let e = t.at(g.x, g.mode, g.dur);
        let q_ir = t.cr * (e.vc - g.x.vc);
        ir_charge += q_ir;
        if let Mode::Power(sg) = g.mode {
            let q_im = g.x.im * g.dur + sg * t.vcl * g.dur * g.dur / (2.0 * t.lm);
            sec_charge += sg * (q_ir - q_im);
        }
    }
    (2.0 * fs * s.n * sec_charge, ir_charge)
}

/// The output current (A) at frequency `fs`, from the guess state; also the steady state.
fn output_current(t: &Tank, s: &Spec, fs: f64, guess: X) -> Option<(f64, X)> {
    let (x, segs) = steady(t, fs, guess)?;
    Some((integrals(t, s, &segs, fs).0, x))
}

/// First-harmonic estimate of the operating frequency (Hz): the root of M(fn) = needed gain on the branch above the gain peak.
fn fha_frequency(s: &Spec, vin: f64, iload: f64) -> f64 {
    let m = s.clamp() / (vin * s.variant.share());
    let (ln, q) = (s.ln(), s.q_at(iload));
    let mut peak_fn = 1.0;
    let mut best = 0.0;
    for k in 0..400 {
        let f = 0.2 + 1.2 * k as f64 / 400.0;
        let g = fha_gain(ln, q, f);
        if g > best {
            (best, peak_fn) = (g, f);
        }
    }
    if m >= best {
        return peak_fn * s.fr();
    }
    let (mut lo, mut hi) = (peak_fn, 6.0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if fha_gain(ln, q, mid) > m { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi) * s.fr()
}

/// The operating point at `vin` and `load` (fraction of full load) with the spec's fed-back losses: the frequency at which the tank, solved exactly, delivers the load current.
pub fn operate(s: &Spec, vin: f64, load: f64) -> Point {
    let mut p = operate_with(s, vin, load, s.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(s.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

/// The point with the tank carrying `p_extra` (W) on its series path. The tank is solved lossless, with the power those losses take as an extra drop at the output clamp, ΔV = P/I_load: the energy balance is
/// exact and the gain the tank must provide rises by the drop (design/llc_losses.md, E1; negative where the fitted rectifier drops less than tab 1's Vf).
pub fn operate_with(s: &Spec, vin: f64, load: f64, p_extra: f64) -> Point {
    // A positive loss on the series path (copper, FET conduction, Cr ESR) is a resistance in the tank, solved exactly: R = P / I_r,rms^2 (a few
    // substitutions). As a drop at the clamp (below) it was exact in energy and at full load, but at light load the circulating magnetising current
    // carries most of that loss while the load current is small, so P / I_load became a drop of several volts and pulled the frequency down a quarter
    // (LLC half bridge, 300 V, 10 % load: 61 kHz against LTspice's 80 kHz; at 61 kHz the sheet gave 17.7 V). Finding 51.
    if p_extra > 0.0 && s.r_series == 0.0 {
        let base = Spec { extra: None, ..s.clone() };
        let mut p = solve_point(&base, vin, load);
        let mut r = 0.0;
        for _ in 0..40 {
            let rn = p_extra / p.ir.rms.powi(2).max(1e-12);
            let done = (rn - r).abs() <= 1e-7 * rn.max(1e-12);
            r = rn;
            p = solve_point(&Spec { r_series: r, ..base.clone() }, vin, load);
            if done {
                break;
            }
        }
        p.p_rect = s.secondary.drops() * s.vf * p.iout;
        p.p_extra = r * p.ir.rms.powi(2);
        return p;
    }
    let dv = p_extra / (s.iout * load).max(1e-9);
    let drops = s.secondary.drops();
    let carried = Spec { vf: s.vf + dv / drops, extra: None, ..s.clone() };
    let mut p = solve_point(&carried, vin, load);
    p.p_rect = drops * s.vf * p.iout;
    p.p_extra = dv * p.iout;
    p
}

impl Point {
    /// Losses the source supplies besides the tank: they raise the input current only.
    pub fn add_input(&mut self, x: f64) {
        if x != 0.0 && self.vin > 0.0 {
            self.p_input += x;
            self.p_in += x;
            self.i_source += x / self.vin;
        }
    }
}

/// The tank at `vin` solved exactly (lossless, with the spec's drops): the frequency at which it delivers the load current.
fn solve_point(s: &Spec, vin: f64, load: f64) -> Point {
    let iload = s.iout * load;
    let t = tank(s, vin);
    let fr = s.fr();
    // Start from the first-harmonic amplitudes: the capacitor swings ±I_pk/(2π·f·Cr) with I_pk = π·I_load/(2n); the currents are near zero as the drive flips.
    let mut guess = fha_state(s, vin, iload, fha_frequency(s, vin, iload).clamp(0.3 * fr, 6.0 * fr));
    let g = |fs: f64, guess: &mut X| -> Option<f64> {
        let (i, x) = output_current(&t, s, fs, *guess)?;
        *guess = x;
        Some(i - iload)
    };
    let mut fs = fha_frequency(s, vin, iload).clamp(0.3 * fr, 6.0 * fr);
    // The algebraic solve first: from the first-harmonic frequency and amplitudes.
    let solved = newton_point(s, vin, iload, fs, guess).or_else(|| lm_point(s, vin, iload, fs, guess));
    if let Some((f_n, x_n)) = solved {
        if f_n > 0.2 * fr && f_n < 8.0 * fr {
            return finish(s, &t, vin, load, f_n, x_n, true);
        }
    }
    let mut bracket: Option<(f64, f64)> = None;
    let mut found = false;
    let mut g0 = g(fs, &mut guess);
    // Step to a sign change: more current than the load needs raises the frequency.
    for _ in 0..140 {
        let Some(v) = g0 else { break };
        let (up, next) = if v > 0.0 { (true, (fs * 1.04).min(8.0 * fr)) } else { (false, (fs / 1.04).max(0.25 * fr)) };
        let g1 = g(next, &mut guess);
        match g1 {
            Some(w) if (w > 0.0) != (v > 0.0) => {
                bracket = Some(if up { (fs, next) } else { (next, fs) });
                found = true;
                break;
            }
            Some(_) => {
                fs = next;
                g0 = g1;
            }
            None => break,
        }
        if next <= 0.25 * fr || next >= 8.0 * fr {
            break;
        }
    }
    let (mut x, mut fsol) = (guess, fs);
    if let (true, Some((mut lo, mut hi))) = (found, bracket) {
        // g(lo) > 0 > g(hi): bisect.
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            match g(mid, &mut guess) {
                Some(v) if v > 0.0 => lo = mid,
                Some(_) => hi = mid,
                None => break,
            }
        }
        fsol = 0.5 * (lo + hi);
        x = guess;
    }
    finish(s, &t, vin, load, fsol, x, found)
}

fn finish(s: &Spec, t: &Tank, vin: f64, load: f64, fs: f64, guess: X, found: bool) -> Point {
    let (x, segs) = steady(t, fs, guess).unwrap_or_else(|| (guess, t.half(guess, 0.5 / fs)));
    let th = 0.5 / fs;
    let (i_avg, ir_charge) = integrals(t, s, &segs, fs);
    let n_s = 2000;
    let (mut ir, mut im) = ([f64::INFINITY, f64::NEG_INFINITY, 0.0, 0.0], [f64::INFINITY, f64::NEG_INFINITY, 0.0, 0.0]);
    let (mut fet, mut rect, mut ioc, mut io_pk) = (0.0, 0.0, 0.0, 0.0f64);
    let (mut vc_pk, mut vlr_pk) = (0.0f64, 0.0f64);
    for k in 0..n_s {
        let tt = th * (k as f64 + 0.5) / n_s as f64;
        let xs = t.state_at(&segs, tt);
        let mode = segs.iter().find(|g| tt <= g.t0 + g.dur).map_or(Mode::Free, |g| g.mode);
        let io = if let Mode::Power(sg) = mode { s.n * sg * (xs.ir - xs.im) } else { 0.0 };
        ir[0] = ir[0].min(xs.ir);
        ir[1] = ir[1].max(xs.ir);
        ir[2] += xs.ir;
        ir[3] += xs.ir * xs.ir;
        im[0] = im[0].min(xs.im);
        im[1] = im[1].max(xs.im);
        im[2] += xs.im;
        im[3] += xs.im * xs.im;
        fet += xs.ir * xs.ir;
        rect += io;
        ioc += io * io;
        io_pk = io_pk.max(io.abs());
        vc_pk = vc_pk.max(xs.vc.abs());
        let vlr = match mode {
            Mode::Power(sg) => t.vs - xs.vc - sg * t.vcl,
            Mode::Free => t.lr / (t.lr + t.lm) * (t.vs - xs.vc - t.r * xs.ir),
        };
        vlr_pk = vlr_pk.max(vlr.abs());
    }
    let nf = n_s as f64;
    let cur = |a: [f64; 4]| Current { min: a[0], max: a[1], avg: a[2] / nf, rms: (a[3] / nf).sqrt() };
    let (irc, imc) = (cur(ir), cur(im));
    // The rectifier: each device (pair) carries the rectified current of one half period's pattern, so half the mean and 1/√2 of the RMS; the winding of a
    // full-bridge rectifier carries both halves.
    let rect_rms = (ioc / nf).sqrt();
    let rect_c = Current { min: 0.0, max: io_pk, avg: rect / nf * 0.5, rms: rect_rms * std::f64::consts::FRAC_1_SQRT_2 };
    let t_cond: f64 = segs.iter().filter(|g| matches!(g.mode, Mode::Power(_))).map(|g| g.dur).sum();
    let e = t.end(&segs);
    let i_off = e.ir;
    let t_tr = if i_off > 0.0 { 2.0 * s.c_eq * vin / i_off } else { f64::INFINITY };
    let ok = i_off > 0.0 && t_tr <= s.dead_time * ZVS_TOLERANCE;
    let v_ds_on = if ok { 0.0 } else { (vin - (i_off.max(0.0) * s.dead_time / (2.0 * s.c_eq))).max(0.0) };
    let share_in = if s.variant == Variant::Half { 1.0 } else { 2.0 };
    let i_source = share_in * fs * ir_charge;
    let i_cin_rms = (share_in * 0.5 * fet / nf - i_source * i_source).max(0.0).sqrt();
    let i_rect_off = match segs.last().map(|g| g.mode) {
        Some(Mode::Power(sg)) => (s.n * sg * (e.ir - e.im)).max(0.0),
        _ => 0.0,
    };
    let p_out = s.vout * i_avg;
    let p_rect = s.secondary.drops() * s.vf * i_avg;
    let above = found && fs > s.f_max;
    let sec_rms = match s.secondary {
        Secondary::CenterTap => rect_c.rms,
        Secondary::FullBridgeRect => rect_rms,
    };
    Point {
        vin,
        load,
        iout: i_avg,
        fs,
        fn_: fs / s.fr(),
        gain: s.clamp() / (vin * s.variant.share()),
        valid: found && !above,
        above_fmax: above,
        no_solution: !found,
        t_cond,
        cond: t_cond / th,
        ir: Current { avg: 0.0, ..irc },
        im: Current { avg: 0.0, ..imc },
        fet: Current { min: irc.min, max: irc.max, avg: irc.avg * 0.5, rms: (0.5 * irc.rms * irc.rms).sqrt() },
        i_off,
        zvs: Zvs { i: i_off, t_tr, ok, v_ds_on },
        rect: rect_c,
        sec: match s.secondary {
            Secondary::CenterTap => rect_c,
            Secondary::FullBridgeRect => Current { min: -io_pk, max: io_pk, avg: 0.0, rms: sec_rms },
        },
        i_rect_off,
        vcr_pk: vc_pk + if s.variant == Variant::Half { 0.5 * vin } else { 0.0 },
        vcr_ac: vc_pk,
        vlr_pk,
        i_source,
        i_cin_rms,
        i_cout_rms: (ioc / nf - i_avg * i_avg).max(0.0).sqrt(),
        p_out,
        p_rect,
        p_in: p_out + p_rect + t.r * irc.rms * irc.rms,
        p_extra: 0.0,
        r_series: s.r_series,
        p_input: 0.0,
        vcl: t.vcl,
        state: x,
    }
}


// ---- the small-signal model ----------------------------------------------------------------------------------------------------------------------------------

/// The half-period map linearised at a steady state: the tank state (i_r, i_m, v_c/Z0) at the drive's edges, with the half period T, the output-side voltage v = V_o + drops·V_f and the input voltage as inputs, and the
/// mean output and input currents over each half period as outputs. δx' = A·δx + B·δT + E·δv + F·δVin, δi = C·δx + D_t·δT + D_v·δv + D_s·δVin. Finite differences of the exact map, so it holds the tank's beat dynamics and every mode change.
#[derive(Debug, Clone, PartialEq)]
pub struct SmallSignal {
    pub a: [[f64; 3]; 3],
    pub b: [f64; 3],
    pub e: [f64; 3],
    pub f: [f64; 3],
    /// Output current's row: state, then T, v, Vin.
    pub c: [f64; 3],
    pub d_t: f64,
    pub d_v: f64,
    pub d_s: f64,
    /// Input current's row.
    pub ci: [f64; 3],
    pub di_t: f64,
    pub di_v: f64,
    pub di_s: f64,
    /// The half period (s) and the operating frequency (Hz).
    pub t_half: f64,
    pub fs: f64,
}

/// One evaluation of the map: the next state and the mean output and input currents over the half period.
type MapOut = ([f64; 3], f64, f64);

/// [`SmallSignal`] at `p`, a point of `s` (with its `r_series`, without `extra`).
pub fn linearize(s: &Spec, p: &Point) -> SmallSignal {
    let zc = s.z0();
    let t_half = 0.5 / p.fs;
    let v0 = p.vcl / s.n;
    let share = s.variant.share();
    let base = Tank { vcl: p.vcl, ..tank(s, p.vin) };
    let x0 = [p.state.ir, p.state.im, p.state.vc / zc];
    let map = |x: [f64; 3], th: f64, v: f64, vin: f64| -> MapOut {
        let t = Tank { vcl: s.n * v, vs: vin * share, ..base };
        let segs = t.half(X { ir: x[0], im: x[1], vc: x[2] * zc }, th);
        let e = t.end(&segs);
        let (i_out, charge) = integrals(&t, s, &segs, 0.5 / th);
        // The source gives the half period's charge through the bridge: one half period of two in a half bridge, both in a full bridge.
        ([-e.ir, -e.im, -e.vc / zc], i_out, share * charge / th)
    };
    let diff = |plus: MapOut, minus: MapOut, h: f64| -> MapOut {
        ([(plus.0[0] - minus.0[0]) / (2.0 * h), (plus.0[1] - minus.0[1]) / (2.0 * h), (plus.0[2] - minus.0[2]) / (2.0 * h)], (plus.1 - minus.1) / (2.0 * h), (plus.2 - minus.2) / (2.0 * h))
    };
    let (mut a, mut c, mut ci) = ([[0.0; 3]; 3], [0.0; 3], [0.0; 3]);
    let hx = 1e-5 * (x0[0].abs() + x0[1].abs() + x0[2].abs() + 1e-3);
    for k in 0..3 {
        let (mut up, mut dn) = (x0, x0);
        up[k] += hx;
        dn[k] -= hx;
        let (col, row, rowi) = diff(map(up, t_half, v0, p.vin), map(dn, t_half, v0, p.vin), hx);
        for r in 0..3 {
            a[r][k] = col[r];
        }
        (c[k], ci[k]) = (row, rowi);
    }
    let ht = 1e-5 * t_half;
    let (b, d_t, di_t) = diff(map(x0, t_half + ht, v0, p.vin), map(x0, t_half - ht, v0, p.vin), ht);
    let hv = 1e-5 * v0;
    let (e, d_v, di_v) = diff(map(x0, t_half, v0 + hv, p.vin), map(x0, t_half, v0 - hv, p.vin), hv);
    let hs = 1e-5 * p.vin;
    let (f, d_s, di_s) = diff(map(x0, t_half, v0, p.vin + hs), map(x0, t_half, v0, p.vin - hs), hs);
    SmallSignal { a, b, e, f, c, d_t, d_v, d_s, ci, di_t, di_v, di_s, t_half, fs: p.fs }
}

/// The map's transfers at one frequency, each from T, v or Vin to the output current (`o`) or the input current (`i`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gains {
    pub ot: Cx,
    pub ov: Cx,
    pub os: Cx,
    pub it: Cx,
    pub iv: Cx,
    pub is: Cx,
}

impl SmallSignal {
    /// (zI − A) y = u, by Gaussian elimination on the complex matrix.
    fn resolvent(&self, z: Cx, u: [f64; 3]) -> [Cx; 3] {
        let mut m = [[Cx::new(0.0, 0.0); 4]; 3];
        for r in 0..3 {
            for k in 0..3 {
                m[r][k] = Cx::new(-self.a[r][k], 0.0);
            }
            m[r][r] = m[r][r].add(z);
            m[r][3] = Cx::new(u[r], 0.0);
        }
        for k in 0..3 {
            let p = (k..3).max_by(|&i, &j| m[i][k].abs2().total_cmp(&m[j][k].abs2())).unwrap_or(k);
            m.swap(k, p);
            for r in k + 1..3 {
                let q = m[r][k].div(m[k][k]);
                for j in k..4 {
                    m[r][j] = m[r][j].add(q.mul(m[k][j]).scale(-1.0));
                }
            }
        }
        let mut y = [Cx::new(0.0, 0.0); 3];
        for r in (0..3).rev() {
            let mut t = m[r][3];
            for j in r + 1..3 {
                t = t.add(m[r][j].mul(y[j]).scale(-1.0));
            }
            y[r] = t.div(m[r][r]);
        }
        y
    }

    /// Every transfer at the sampling variable `z`.
    pub fn transfers(&self, z: Cx) -> Gains {
        let row = |y: [Cx; 3], c: [f64; 3], d: f64| (0..3).fold(Cx::new(d, 0.0), |acc, k| acc.add(y[k].scale(c[k])));
        let (yt, yv, ys) = (self.resolvent(z, self.b), self.resolvent(z, self.e), self.resolvent(z, self.f));
        Gains {
            ot: row(yt, self.c, self.d_t),
            ov: row(yv, self.c, self.d_v),
            os: row(ys, self.c, self.d_s),
            it: row(yt, self.ci, self.di_t),
            iv: row(yv, self.ci, self.di_v),
            is: row(ys, self.ci, self.di_s),
        }
    }

    /// (G_t, G_v) at the sampling variable `z`: δi_out/δT and δi_out/δv.
    pub fn gains(&self, z: Cx) -> (Cx, Cx) {
        let g = self.transfers(z);
        (g.ot, g.ov)
    }

    /// The sampling variable at the frequency `f` (Hz).
    pub fn z(&self, f: f64) -> Cx {
        let th = 2.0 * PI * f * self.t_half;
        Cx::new(th.cos(), th.sin())
    }

    /// The three eigenvalues of A (the tank's own modes, per half period), by the Durand-Kerner iteration on its characteristic polynomial.
    pub fn eigenvalues(&self) -> [Cx; 3] {
        let a = &self.a;
        let tr = a[0][0] + a[1][1] + a[2][2];
        let m2 = a[0][0] * a[1][1] - a[0][1] * a[1][0] + a[0][0] * a[2][2] - a[0][2] * a[2][0] + a[1][1] * a[2][2] - a[1][2] * a[2][1];
        let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
        let poly = |x: Cx| x.mul(x).mul(x).add(x.mul(x).scale(-tr)).add(x.scale(m2)).add(Cx::new(-det, 0.0));
        let mut r = [Cx::new(0.4, 0.9), Cx::new(-0.65, 0.72), Cx::new(0.1, -0.8)];
        for _ in 0..200 {
            for k in 0..3 {
                let mut den = Cx::ONE;
                for j in 0..3 {
                    if j != k {
                        den = den.mul(r[k].add(r[j].scale(-1.0)));
                    }
                }
                let step = poly(r[k]).div(den);
                r[k] = r[k].add(step.scale(-1.0));
            }
        }
        r
    }
}

/// Waveforms of the steady state over two periods (the second half-period is the first with the signs of the tank state flipped).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Trace {
    pub t: Vec<f64>,
    /// Resonant current, magnetising current (primary referred), the rectified output current (secondary side, before the output capacitor), the total voltage on Cr.
    pub ir: Vec<f64>,
    pub im: Vec<f64>,
    pub io: Vec<f64>,
    pub vcr: Vec<f64>,
}

/// The steady-state waveforms of the point `p` (from [`operate`]), `per_half` samples per half period.
pub fn trace(s: &Spec, p: &Point, per_half: usize) -> Trace {
    let t = Tank { vcl: p.vcl, r: p.r_series, ..tank(s, p.vin) };
    let th = 0.5 / p.fs;
    let segs = t.half(p.state, th);
    let dc = if s.variant == Variant::Half { 0.5 * p.vin } else { 0.0 };
    let mut tr = Trace::default();
    for half in 0..4 {
        let sg = if half % 2 == 0 { 1.0 } else { -1.0 };
        for k in 0..=per_half {
            let tt = th * k as f64 / per_half as f64;
            let x = t.state_at(&segs, tt);
            let mode = segs.iter().find(|g| tt <= g.t0 + g.dur).map_or(Mode::Free, |g| g.mode);
            let io = if let Mode::Power(m) = mode { s.n * m * (x.ir - x.im) } else { 0.0 };
            tr.t.push(th * half as f64 + tt);
            tr.ir.push(sg * x.ir);
            tr.im.push(sg * x.im);
            tr.io.push(io);
            tr.vcr.push(sg * x.vc + dc);
        }
    }
    tr
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
    }

    #[test]
    fn starter_design_is_sane() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        assert!(close(s.fr(), 200e3, 1e-9), "{}", s.fr());
        assert!(s.n > 3.0 && s.n < 12.0, "n {}", s.n);
        assert!(s.lm > s.lr && s.f_crit() < s.fr());
        // Peak gain reaches what the lowest input needs.
        let m = s.clamp() / (s.vin_min * 0.5);
        assert!(fha_peak(s.ln(), s.q_at(s.iout)) >= m, "{} vs {m}", fha_peak(s.ln(), s.q_at(s.iout)));
    }

    /// The tank's periodic state: half-wave antisymmetric, the energy in equals the energy out (the clamp is the only sink).
    #[test]
    fn energy_balance_and_symmetry() {
        for v in [Variant::Half, Variant::Full] {
            for sec in [Secondary::CenterTap, Secondary::FullBridgeRect] {
                let s = Spec::starter(v, sec);
                for vin in [s.vin_min, 0.5 * (s.vin_min + s.vin_max), s.vin_max] {
                    for load in [1.0, 0.6, 0.3] {
                        let p = operate(&s, vin, load);
                        assert!(p.valid, "{v:?}/{sec:?} {vin} V {load}: {:?}", (p.fs, p.above_fmax, p.no_solution));
                        assert!(close(p.iout, s.iout * load, 1e-4), "{v:?}/{sec:?} {vin} {load}: iout {} vs {}", p.iout, s.iout * load);
                        let pin = vin * p.i_source;
                        assert!(close(pin, p.p_in, 2e-4), "{v:?}/{sec:?} {vin} V {load}: source {pin} vs {}", p.p_in);
                        let t = tank(&s, vin);
                        let segs = t.half(p.state, 0.5 / p.fs);
                        let e = t.end(&segs);
                        assert!(close(e.ir, -p.state.ir, 1e-6) && close(e.im, -p.state.im, 1e-6), "{v:?}/{sec:?}: {:?} vs {:?}", e, p.state);
                    }
                }
            }
        }
    }

    /// The first-harmonic gain and the exact solution agree on the operating frequency to within the approximation.
    #[test]
    fn fha_agrees_with_the_exact_frequency() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        for vin in [s.vin_min, s.vin_max] {
            let p = operate(&s, vin, 1.0);
            let f_fha = fha_frequency(&s, vin, s.iout);
            assert!((p.fs / f_fha - 1.0).abs() < 0.12, "{vin} V: exact {} fha {f_fha}", p.fs);
        }
    }


    /// Against LTspice (the bare tank with a ±180 V square drive, a centre-tap rectifier into a stiff 24.5 V, losses 10 mΩ in the tank and 10 mΩ per diode): at 128 kHz the
    /// simulation gave 25.68 A output (mean), 4.868 A RMS and 8.53 A peak resonant current, 34.04 A RMS and 61.4 A peak rectified output current; the lossless model agrees
    /// to within what those losses explain (the model carries a little more current).
    #[test]
    fn matches_the_ltspice_tank() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let t = tank(&s, 360.0);
        let (x, _) = steady(&t, 128e3, X { ir: 0.0, im: 0.0, vc: -400.0 }).expect("steady");
        let p = finish(&s, &t, 360.0, 1.0, 128e3, x, true);
        let near = |a: f64, b: f64, tol: f64| (a / b - 1.0).abs() < tol;
        assert!(near(p.iout, 25.68, 0.03), "iout {}", p.iout);
        assert!(near(p.ir.rms, 4.868, 0.02), "ir rms {}", p.ir.rms);
        assert!(near(p.ir.max, 8.53, 0.02), "ir pk {}", p.ir.max);
        assert!(near(p.rect.rms * std::f64::consts::SQRT_2, 34.04, 0.02), "rect rms {}", p.rect.rms * std::f64::consts::SQRT_2);
        assert!(near(p.rect.max, 61.4, 0.02), "rect pk {}", p.rect.max);
    }

    /// Against LTspice, the tank with a series resistance R (±180 V square drive, centre tap into a stiff 24.5 V, 1 mΩ diodes, 0.5 ns steps, gear and trap agree): at the frequency the model gave for 12.5 A with
    /// the resistance's loss carried as a clamp drop (the model until 2026-11-24), 169.476 kHz for 1 Ω and 162.180 kHz for 3 Ω, the simulation delivered 12.96 A and 12.84 A, with 2.149 A and 2.192 A RMS, 3.21 A and 3.35 A peak resonant current.
    /// Since 2026-11-24 the positive carried loss is that resistance in the tank, solved exactly (finding 51); the frequencies are 169.787 kHz and 162.796 kHz (0.18 % and 0.39 % above the drop's: the simulation's current slope of about 2.5 A per kHz puts the
    /// frequency for 12.5 A at about 169.66 and 162.32 kHz, so both representations are within 0.3 % at this full-load bench).
    /// The output current is very steep in the frequency here (about 2.5 A per kHz), so that is the frequency right to about 0.1 %.
    #[test]
    fn carried_loss_matches_ltspice() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        for (r, f, i_sim, rms, pk) in [(1.0, 169.787e3, 12.96, 2.149, 3.21), (3.0, 162.796e3, 12.84, 2.192, 3.35)] {
            let mut x = 0.0;
            for _ in 0..50 {
                x = operate_with(&s, 360.0, 1.0, x).ir.rms.powi(2) * r;
            }
            let p = operate_with(&s, 360.0, 1.0, x);
            assert!((p.fs / f - 1.0).abs() < 1e-3, "{r} ohm: f {}", p.fs);
            assert!((p.iout / i_sim - 1.0).abs() < 0.05, "{r} ohm: {} vs {i_sim}", p.iout);
            assert!((p.ir.rms / rms - 1.0).abs() < 0.04, "{r} ohm: {} vs {rms}", p.ir.rms);
            assert!((p.ir.max / pk - 1.0).abs() < 0.05, "{r} ohm: {} vs {pk}", p.ir.max);
            assert!((360.0 * p.i_source / (p.p_out + p.p_rect + p.p_extra) - 1.0).abs() < 1e-3, "{r} ohm: power balance");
        }
    }

    /// A full bridge at half the input voltage is the half bridge's tank: the same frequency and resonant current (only the source side differs).
    #[test]
    fn full_bridge_is_the_half_bridge_at_twice_the_voltage() {
        let h = Spec::starter(Variant::Half, Secondary::CenterTap);
        let f = Spec { variant: Variant::Full, ..h.clone() };
        for (vin, load) in [(380.0, 1.0), (400.0, 0.5)] {
            let ph = operate(&h, vin, load);
            let pf = operate(&f, 0.5 * vin, load);
            assert!(ph.valid && pf.valid);
            assert!(close(ph.fs, pf.fs, 1e-6) && close(ph.ir.rms, pf.ir.rms, 1e-6), "{} vs {}", ph.fs, pf.fs);
            // The full bridge draws twice the current from half the voltage.
            assert!(close(2.0 * ph.i_source, pf.i_source, 1e-6), "{} vs {}", ph.i_source, pf.i_source);
        }
    }

    /// Soft switching: the half-bridge starter is inductive (positive switching current, ZVS within the dead time) over its range; a tiny dead time is flagged.
    #[test]
    fn zero_voltage_switching() {
        let mut s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let p = operate(&s, 0.5 * (s.vin_min + s.vin_max), 1.0);
        assert!(p.valid && p.i_off > 0.0, "{:?}", (p.fs, p.i_off));
        assert!(p.zvs.ok == (p.zvs.t_tr <= s.dead_time * ZVS_TOLERANCE));
        s.dead_time = 1e-9;
        let p2 = operate(&s, 0.5 * (s.vin_min + s.vin_max), 1.0);
        assert!(!p2.zvs.ok && p2.zvs.v_ds_on > 0.0);
    }


    /// The traces cover two periods, are continuous across the half period and the rectified output current averages to the load current.
    #[test]
    fn trace_is_consistent() {
        for v in [Variant::Half, Variant::Full] {
            let s = Spec::starter(v, Secondary::CenterTap);
            let p = operate(&s, s.vin_min, 1.0);
            let tr = trace(&s, &p, 300);
            let n = tr.t.len();
            assert_eq!(n, 1204);
            assert!((tr.t[n - 1] - 2.0 / p.fs).abs() < 1e-9 / p.fs);
            // End of the first half period against the start of the second.
            assert!((tr.ir[300] - tr.ir[301]).abs() < 1e-6 * (1.0 + tr.ir[300].abs()), "{} vs {}", tr.ir[300], tr.ir[301]);
            let mean: f64 = tr.t.windows(2).zip(tr.io.windows(2)).map(|(t, i)| (t[1] - t[0]) * 0.5 * (i[0] + i[1])).sum::<f64>() / (tr.t[n - 1] - tr.t[0]);
            assert!((mean / s.iout - 1.0).abs() < 0.02, "{v:?}: mean {mean}");
        }
    }

    /// Finding 51: the series-path loss is a resistance in the tank, not a drop at the clamp. On the walk-through LLC half bridge (300-400 V, 12 V / 4 A, n 14,
    /// Lr 62.5 uH, Cr 40.5285 nF, Lm 312.5 uH) 1 W carried at 10 % load used to be a 2.5 V drop (21 %), which pulled the frequency from 80.5 to 67.6 kHz (the app's
    /// own loss table pulled it to 61 kHz); LTspice's open loop at 61.25 kHz and 10 % load gave 17.7 V, at 80.7 kHz 12.19 V, and at 78.74 kHz and full load 12.26 V.
    #[test]
    fn series_loss_barely_moves_the_light_load_frequency() {
        let s = Spec { variant: Variant::Half, secondary: Secondary::CenterTap, vin_min: 300.0, vin_max: 400.0, vout: 12.0, iout: 4.0, vf: 0.5, n: 14.0, lr: 62.5e-6, cr: 40.5285e-9, lm: 312.5e-6, f_max: 197.3e3, dead_time: 250e-9, c_eq: 250e-12, extra: None, r_series: 0.0 };
        for (vin, load) in [(300.0, 1.0), (300.0, 0.1), (300.0, 0.05), (400.0, 0.1)] {
            let bare = operate(&s, vin, load);
            let lossy = operate_with(&s, vin, load, 1.0);
            assert!((lossy.fs / bare.fs - 1.0).abs() < 0.03, "{vin} V {load}: {} vs {}", lossy.fs, bare.fs); // above the resonance a resistance can even raise it a little
            assert!(close(lossy.iout, s.iout * load, 1e-4), "{vin} V {load}: iout {}", lossy.iout);
            assert!((lossy.p_extra - 1.0).abs() < 1e-5, "{vin} V {load}: the tank carries {} W", lossy.p_extra);
            assert!((vin * lossy.i_source / (lossy.p_out + lossy.p_rect + lossy.p_extra) - 1.0).abs() < 2e-3, "{vin} V {load}: power balance");
            let tr = trace(&s, &lossy, 100);
            assert!((tr.ir[100] - tr.ir[101]).abs() < 1e-5 * (1.0 + tr.ir[100].abs()), "{vin} V {load}: the trace is the solved steady state");
        }
        // The point LTspice measured: 10 % load at 300 V sits near 80 kHz (12.19 V at 80.7 kHz), not at 61 kHz.
        let p = operate_with(&s, 300.0, 0.1, 1.0);
        assert!(p.fs > 78e3 && p.fs < 83e3, "{}", p.fs);
    }
}
