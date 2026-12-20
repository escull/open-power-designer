// SPDX-License-Identifier: GPL-3.0-or-later
//! Control loop of the LLC family (slice 9, tab 7): the output voltage regulated by the operating frequency. Design note `design/llc_control.md` (assumptions F1-F8).
//!
//! The plant comes from the exact tank: its half-period map linearised at the operating point (`llc::linearize`), a sampled-data model with the tank's three states, so it holds the beat dynamics and the
//! mode changes. It needs the tank's series resistance: without damping, at the resonance the gain does not depend on the load, so the tank's gain against frequency is not defined. The output network is the
//! real capacitor bank and the load. From the map: δi = G_t(z)·δT + G_v(z)·δv, with z = e^{s·T/2}; at the output δv = Z(s)·δi, so
//!
//! ```text
//! δv/δT = Z·G_t / (1 − Z·G_v)     δT = −(T_half/f)·δf     δf = K_vco·δ(COMP)
//! ```
//!
//! A controller raises the frequency when the output is high, so the plant is taken with that sign: positive at low frequency on the working side of the gain peak.

use crate::capacitors::{CapPart, Cx};
use crate::control::{divider, e_series, margins, BodePoint, Margins, Round, GM_MIN, PM_MIN, SETPOINT_ERROR_PCT};
use crate::llc::{self, Point, SmallSignal, Spec};
use crate::ni_control::{self as nctl, Amp};
use std::f64::consts::PI;

/// Loads the loop is checked at, with Vin min and max: full, and the lightest that must stay regulated (given by the app).
pub const CHECK_POINTS: usize = 300;

/// The tank's series resistance is at least this (Ω): a little always remains, and it keeps the model defined at the resonance.
pub const R_MIN: f64 = 1e-3;

/// What the suggestion keeps above the check limits, for the standard values.
const SUGGEST_MARGIN_DEG: f64 = 5.0;
const SUGGEST_MARGIN_DB: f64 = 2.0;

/// The loop's parts: the compensator of the shared model and the controller's frequency gain.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub comp: nctl::Build,
    /// Frequency per volt at COMP (Hz/V), how the controller's oscillator turns the error into frequency.
    pub k_vco: f64,
}

impl Build {
    /// Starting values: the shared compensator's, a transconductance amplifier, and the frequency range from the resonance to the limit over about 2 V at COMP. GUESS: enter your controller's.
    pub fn new(vout: f64) -> Self {
        Build { comp: nctl::Build { amp: Amp::Gm, ..nctl::Build::new(vout) }, k_vco: 50e3 }
    }
}

/// The plant at one operating point: COMP to the output.
#[derive(Debug, Clone, PartialEq)]
pub struct Plant {
    pub ss: SmallSignal,
    pub caps: Vec<CapPart>,
    pub r_load: f64,
    pub k_vco: f64,
    pub point: Point,
    /// The tank's series resistance it was built with (Ω).
    pub r_s: f64,
}

impl Plant {
    /// The stage `s` (as built) at `vin`, `load`, with the series resistance `r_s` in the tank.
    pub fn new(s: &Spec, ctl: &Build, caps: &[CapPart], r_s: f64, vin: f64, load: f64) -> Plant {
        let d = Spec { extra: None, r_series: r_s.max(R_MIN), ..s.clone() };
        let point = llc::operate_with(&d, vin, load, 0.0);
        let ss = llc::linearize(&d, &point);
        Plant { ss, caps: caps.to_vec(), r_load: s.vout / (s.iout * load).max(1e-9), k_vco: ctl.k_vco, r_s: d.r_series, point }
    }

    /// Admittance of the output: the bank and the load (S).
    fn y_out(&self, f: f64) -> Cx {
        self.caps.iter().fold(Cx::new(1.0 / self.r_load, 0.0), |y, p| y.add(Cx::ONE.div(p.z(f, false))))
    }

    /// The output voltage per unit of frequency change, with the controller's sign (V/Hz): δv/(−δf).
    pub fn per_hz(&self, f: f64) -> Cx {
        let (gt, gv) = self.ss.gains(self.ss.z(f));
        let z = self.y_out(f).inv();
        let dv_dt = z.mul(gt).div(Cx::ONE.add(z.mul(gv).scale(-1.0)));
        dv_dt.scale(self.ss.t_half / self.ss.fs)
    }

    /// The stage's input admittance at `f` (S): δI_in/δVin, with the loop closed through `ctl`. With δT = H·δv and δv = Z·δi_out,
    /// Y = G_is + (G_it·H + G_iv)·Z·G_os / (1 − Z·(G_ot·H + G_ov)). At low frequency the loop holds the output and it tends to the regulated stage's −P/Vin².
    pub fn y_in(&self, ctl: &Build, f: f64) -> Cx {
        let g = self.ss.transfers(self.ss.z(f));
        let z = self.y_out(f).inv();
        // δCOMP = −C·δv, δf = −K·δCOMP, δT = −(T/f)·δf.
        let h = ctl.comp.comp_at(f).scale(-self.ss.t_half / self.ss.fs * ctl.k_vco);
        self.y_with(&g, z, h)
    }

    /// [`Plant::y_in`] with the frequency held (no loop).
    pub fn y_in_open(&self, f: f64) -> Cx {
        let g = self.ss.transfers(self.ss.z(f));
        self.y_with(&g, self.y_out(f).inv(), Cx::new(0.0, 0.0))
    }

    fn y_with(&self, g: &llc::Gains, z: Cx, h: Cx) -> Cx {
        let num = g.it.mul(h).add(g.iv).mul(z).mul(g.os);
        let den = Cx::ONE.add(z.mul(g.ot.mul(h).add(g.ov)).scale(-1.0));
        g.is.add(num.div(den))
    }

    /// COMP to the output.
    pub fn at(&self, f: f64) -> Cx {
        self.per_hz(f).scale(self.k_vco)
    }

    /// The tank's output resistance (Ω): the fall of the output voltage per ampere with the frequency held, from G_v at low frequency.
    pub fn r_out(&self) -> f64 {
        let (_, gv) = self.ss.gains(Cx::ONE);
        -1.0 / gv.re
    }

    /// The tank's own slowest mode, the beat of the tank against the drive: frequency (Hz) and decay per half period (the magnitude of its eigenvalue).
    pub fn beat(&self) -> (f64, f64) {
        let e = self.ss.eigenvalues();
        let d = e.iter().copied().fold(e[0], |a, x| if x.abs() > a.abs() { x } else { a });
        (d.arg().abs() / (2.0 * PI * self.ss.t_half), d.abs())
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
        let (p, c) = (plant.at(f), ctl.comp.comp_at(f));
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

/// The sweep's top: half the sampling rate is the operating frequency; the model is good well below it.
fn f_top(p: &Plant) -> f64 {
    0.25 * p.ss.fs
}

/// The loop at one operating point: plant, sweep and margins.
pub fn analyse(s: &Spec, ctl: &Build, caps: &[CapPart], r_s: f64, vin: f64, load: f64, n: usize) -> (Plant, Vec<BodePoint>, Margins) {
    let pl = Plant::new(s, ctl, caps, r_s, vin, load);
    let pts = bode(&pl, ctl, 10.0, f_top(&pl), n);
    let m = margins(&pts);
    (pl, pts, m)
}

/// Where the plant's phase first reaches −90° (Hz): about the double pole of the tank's effective inductance with the output capacitor. The sweep's top if it never does.
pub fn f_90(pl: &Plant) -> f64 {
    let (lo, hi) = (10.0, f_top(pl));
    let n = 200;
    let mut prev = 0.0;
    for i in 0..n {
        let f = lo * (hi / lo as f64).powf(i as f64 / (n - 1) as f64);
        let d = pl.at(f).arg().to_degrees();
        // Unwrapped downwards: a jump up by more than 180° is the wrap at ±180°.
        let d = if d - prev > 180.0 { d - 360.0 } else { d };
        if d <= -90.0 {
            return f;
        }
        prev = d;
    }
    hi
}

/// Suggested parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub r_fbb: f64,
    pub r_fbt: f64,
    pub r_comp: f64,
    pub c_comp: f64,
    pub c_hf: f64,
    /// Crossover target, compensator zero and high-frequency pole (Hz), and the corner it was set at.
    pub fc: f64,
    pub fz: f64,
    pub fp: f64,
    pub vin: f64,
    pub load: f64,
}

impl Suggestion {
    pub fn apply(&self, c: &mut Build) {
        (c.comp.r_fbb, c.comp.r_fbt, c.comp.r_comp, c.comp.c_comp, c.comp.c_hf) = (self.r_fbb, self.r_fbt, self.r_comp, self.c_comp, self.c_hf);
        c.comp.c_ff = 0.0;
        c.comp.r_ff = 0.0;
    }
}

/// One corner the loop is designed and checked at: Vin, load, the tank's series resistance there.
pub type Corner = (f64, f64, f64);

/// The compensator for the corners: type II, the zero at the lowest double pole of the corners, a crossover a fifth of that at the corner with the most gain there, the pole at a tenth of the lowest operating
/// frequency. Below the double pole the plant is flat, so the loop is an integrator there.
pub fn suggest(s: &Spec, ctl: &Build, caps: &[CapPart], corners: &[Corner]) -> Suggestion {
    let plants: Vec<(Plant, f64, f64)> = corners.iter().map(|&(v, x, r)| (Plant::new(s, ctl, caps, r, v, x), v, x)).collect();
    let fd = plants.iter().map(|q| f_90(&q.0)).fold(f64::INFINITY, f64::min);
    let fs_min = plants.iter().map(|q| q.0.ss.fs).fold(f64::INFINITY, f64::min);
    let (fz, fp, fc) = (fd, 0.1 * fs_min, 0.2 * fd);
    let (mut c, mut best) = (ctl.clone(), None::<(f64, f64, f64)>);
    (c.comp.r_fbb, c.comp.r_fbt) = divider(s.vout, ctl.comp.v_ref);
    (c.comp.r_ff, c.comp.c_ff) = (0.0, 0.0);
    for (pl, v, x) in &plants {
        let g = pl.at(fc).abs();
        if best.is_none_or(|b| g > b.0) {
            best = Some((g, *v, *x));
        }
    }
    let (g, vin, load) = best.unwrap_or((1.0, s.vin_min, 1.0));
    let with_r = |c: &mut Build, r: f64| {
        c.comp.r_comp = r;
        c.comp.c_comp = 1.0 / (2.0 * PI * fz * r);
        c.comp.c_hf = 1.0 / (2.0 * PI * fp * r);
    };
    // |C(fc)| grows with R_c at fixed time constants: bisect on a log scale for unity loop gain.
    let (mut lo, mut hi) = (1f64.ln(), 100e6f64.ln());
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        with_r(&mut c, mid.exp());
        if g * c.comp.comp_at(fc).abs() > 1.0 { hi = mid } else { lo = mid }
    }
    // A lightly damped double pole peaks above the crossover: the gain comes down until every corner keeps its margins, with room for the standard values.
    let mut r = (0.5 * (lo + hi)).exp();
    for _ in 0..40 {
        with_r(&mut c, r);
        let fine = plants.iter().filter(|q| !q.0.point.no_solution).all(|q| {
            let m = margins(&bode(&q.0, &c, 10.0, f_top(&q.0), 150));
            m.pm.is_none_or(|p| p >= PM_MIN + SUGGEST_MARGIN_DEG) && m.gm.is_none_or(|x| x >= GM_MIN + SUGGEST_MARGIN_DB)
        });
        if fine {
            break;
        }
        r *= 0.8;
    }
    let r_comp = e_series(r, 24, Round::Nearest);
    Suggestion {
        r_fbb: c.comp.r_fbb,
        r_fbt: c.comp.r_fbt,
        r_comp,
        c_comp: e_series(1.0 / (2.0 * PI * fz * r_comp), 12, Round::Nearest),
        c_hf: e_series(1.0 / (2.0 * PI * fp * r_comp), 12, Round::Nearest),
        fc,
        fz,
        fp,
        vin,
        load,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    Setpoint { v: f64, target: f64 },
    /// The operating point is on the wrong side of the gain peak: a higher frequency raises the output, and the loop's feedback turns positive.
    WrongSide { vin: f64, load: f64 },
    /// The tank's own mode does not decay.
    TankUnstable { vin: f64, load: f64, decay: f64 },
    NoCrossover { vin: f64, load: f64 },
    PhaseMargin { vin: f64, load: f64, pm: f64 },
    GainMargin { vin: f64, load: f64, gm: f64 },
}

/// Checks at the corners.
pub fn check(s: &Spec, ctl: &Build, caps: &[CapPart], corners: &[Corner]) -> Vec<Problem> {
    let mut v = Vec::new();
    let sp = ctl.comp.setpoint();
    if (sp / s.vout - 1.0).abs() * 100.0 > SETPOINT_ERROR_PCT {
        v.push(Problem::Setpoint { v: sp, target: s.vout });
    }
    for &(vin, load, r) in corners {
        let (pl, _, m) = analyse(s, ctl, caps, r, vin, load, CHECK_POINTS);
        if pl.point.no_solution {
            continue;
        }
        let (_, decay) = pl.beat();
        if decay >= 1.0 {
            v.push(Problem::TankUnstable { vin, load, decay });
        }
        if pl.at(10.0).re <= 0.0 {
            v.push(Problem::WrongSide { vin, load });
            continue;
        }
        match (m.fc, m.pm) {
            (None, _) => v.push(Problem::NoCrossover { vin, load }),
            (Some(_), Some(pm)) if pm < PM_MIN => v.push(Problem::PhaseMargin { vin, load, pm }),
            _ => {}
        }
        if let Some(gm) = m.gm.filter(|g| *g < GM_MIN) {
            v.push(Problem::GainMargin { vin, load, gm });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llc::{Secondary, Variant};

    fn caps() -> Vec<CapPart> {
        vec![CapPart { name: "bank".into(), count: 1, c: 322e-6, esr: 0.005, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }]
    }

    fn corners(s: &Spec, r: f64) -> Vec<Corner> {
        vec![(s.vin_min, 1.0, r), (s.vin_max, 1.0, r), (s.vin_min, 0.2, r), (s.vin_max, 0.2, r)]
    }

    /// Against LTspice: the switched tank (±180 V and ±210 V drive, 1 Ω in series, centre tap with 0.5 V diodes, 322 µF with 5 mΩ, 1.92 Ω load), its frequency modulated by ±300 Hz, the output's component at the
    /// modulating frequency by Fourier integration over whole cycles (2 ns steps). Gain per Hz within 4 %, phase within 4°, up to past the double pole. The steady output there was 23.95 V and 23.99 V for 24 V.
    #[test]
    fn plant_matches_ltspice() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let ctl = Build::new(24.0);
        let table: [(f64, &[(f64, f64, f64)]); 2] = [
            (360.0, &[(300.0, 0.0898, -2.0), (1e3, 0.0922, -6.0), (3e3, 0.1184, -23.0), (10e3, 0.0365, -163.0)]),
            (420.0, &[(300.0, 0.0671, -3.0), (3e3, 0.0697, -26.0), (10e3, 0.0477, -105.0)]),
        ];
        for (vin, rows) in table {
            let pl = Plant::new(&s, &ctl, &caps(), 1.0, vin, 1.0);
            for &(f, mv, deg) in rows {
                let g = pl.per_hz(f);
                assert!((g.abs() * 1e3 / mv - 1.0).abs() < 0.04, "{vin} V, {f} Hz: {} vs {mv} mV/Hz", g.abs() * 1e3);
                assert!((g.arg().to_degrees() - deg).abs() < 4.0, "{vin} V, {f} Hz: {} vs {deg} deg", g.arg().to_degrees());
            }
        }
    }

    /// Against LTspice: the same tank with the frequency held and the bus modulated by ±5 V, the mean input current's component at the modulating frequency by Fourier integration (2 ns steps). Magnitude within 4 %, phase within 3°. With the
    /// loop closed the stage tends to the regulated −P/Vin² at low frequency.
    #[test]
    fn input_admittance_matches_ltspice() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let ctl = Build::new(24.0);
        let table: [(f64, &[(f64, f64, f64)]); 2] = [
            (360.0, &[(300.0, 3.747, 47.0), (1e3, 9.727, 69.0), (3e3, 37.595, 63.0), (10e3, 38.215, -69.0)]),
            (420.0, &[(1e3, 7.006, 67.0), (10e3, 47.736, -16.0)]),
        ];
        for (vin, rows) in table {
            let pl = Plant::new(&s, &ctl, &caps(), 1.0, vin, 1.0);
            for &(f, ms, deg) in rows {
                let y = pl.y_in_open(f);
                assert!((y.abs() * 1e3 / ms - 1.0).abs() < 0.04, "{vin} V, {f} Hz: {} vs {ms} mS", y.abs() * 1e3);
                assert!((y.arg().to_degrees() - deg).abs() < 3.0, "{vin} V, {f} Hz: {} vs {deg} deg", y.arg().to_degrees());
            }
            let mut c = Build::new(s.vout);
            suggest(&s, &c, &caps(), &corners(&s, 1.0)).apply(&mut c);
            let reg = pl.y_in(&c, 0.05);
            let want = -pl.point.p_in / (vin * vin);
            assert!((reg.re / want - 1.0).abs() < 0.03, "{vin} V: {} vs {want}", reg.re);
        }
    }

    /// The tank's series resistance solved exactly: the power balance holds through it, and at the output current LTspice delivered (12.96 A, 12.84 A and, nearly lossless, 10.51 A at the frequencies given) the
    /// frequency agrees to 0.1 %, however steep the current is in it.
    #[test]
    fn series_resistance_matches_ltspice() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        for (r, f, i_sim, rms) in [(1.0, 169.476e3, 12.96, 2.149), (3.0, 162.180e3, 12.84, 2.192), (1e-3, 173.256e3, 10.51, 1.791)] {
            let d = Spec { r_series: r, ..s.clone() };
            let p = llc::operate(&d, 360.0, i_sim / s.iout);
            assert!((p.fs / f - 1.0).abs() < 2e-3, "{r} ohm: {} vs {f}", p.fs);
            assert!((p.ir.rms / rms - 1.0).abs() < 0.01, "{r} ohm: {} vs {rms}", p.ir.rms);
            assert!((360.0 * p.i_source / p.p_in - 1.0).abs() < 1e-3, "{r} ohm: {} vs {}", 360.0 * p.i_source, p.p_in);
        }
    }

    /// The output resistance is the series resistance reflected by n², with the sampled rectifier's factor about one; the tank's mode decays faster with more resistance.
    #[test]
    fn output_resistance_and_decay() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let ctl = Build::new(24.0);
        let vin = s.clamp() / s.variant.share();
        let (a, b) = (Plant::new(&s, &ctl, &caps(), 1.0, vin, 1.0), Plant::new(&s, &ctl, &caps(), 3.0, vin, 1.0));
        assert!(a.r_out() > 0.5 / (s.n * s.n) && a.r_out() < 3.0 / (s.n * s.n), "{} vs {}", a.r_out(), 1.0 / (s.n * s.n));
        assert!(b.r_out() > 2.0 * a.r_out());
        assert!(b.beat().1 < a.beat().1 && a.beat().1 < 1.0);
    }

    /// The suggestion is stable with margin at every corner, for both bridges and rectifiers and a range of series resistance and output bank.
    #[test]
    fn suggestions_are_stable() {
        for v in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                let s = Spec::starter(v, sec);
                for (r, c) in [(0.2, 100e-6), (0.2, 1000e-6), (1.0, 322e-6), (3.0, 100e-6)] {
                    let bank = vec![CapPart { name: "bank".into(), count: 1, c, esr: 0.01, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
                    let mut ctl = Build::new(s.vout);
                    let cs = corners(&s, r);
                    suggest(&s, &ctl, &bank, &cs).apply(&mut ctl);
                    let p = check(&s, &ctl, &bank, &cs);
                    assert!(p.is_empty(), "{v:?}/{sec:?} R {r} C {c}: {p:?} setpoint {}", ctl.comp.setpoint());
                }
            }
        }
    }

    /// A gain raised far beyond the suggestion loses its margin; a divider off the output is flagged; a point below the gain peak is on the wrong side.
    #[test]
    fn checks() {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        let bank = caps();
        let cs = corners(&s, 1.0);
        let mut ctl = Build::new(s.vout);
        suggest(&s, &ctl, &bank, &cs).apply(&mut ctl);
        assert!(check(&s, &ctl, &bank, &cs).is_empty());
        let mut hot = ctl.clone();
        hot.k_vco *= 100.0;
        let p = check(&s, &hot, &bank, &cs);
        assert!(p.iter().any(|x| matches!(x, Problem::PhaseMargin { .. } | Problem::GainMargin { .. })), "{p:?}");
        let mut off = ctl.clone();
        off.comp.r_fbt *= 1.2;
        assert!(check(&s, &off, &bank, &cs).iter().any(|x| matches!(x, Problem::Setpoint { .. })));
        // Far too large a turns ratio asks for more gain than the tank has at full load with this resistance: the solve stays on the working side or reports no solution, never a silent wrong sign.
        let big = Spec { n: 3.0 * s.n, ..s.clone() };
        let r = check(&big, &ctl, &bank, &corners(&big, 1.0));
        assert!(!r.is_empty());
    }
}
