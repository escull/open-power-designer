// SPDX-License-Identifier: GPL-3.0-or-later
//! Flyback switching step: main FET losses (gate-charge switching model), RCD clamp, ratings. Design note
//! `design/flyback_switching.md`. SI units throughout.

use crate::flyback::{operate, operate_with, Design, OperatingPoint, Spec};

/// FET data as on a datasheet (SI units).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Fet {
    pub name: String,
    pub vds_max: f64,
    pub rds_on: f64,
    pub qgs: f64,
    pub qgd: f64,
    /// Gate charge at the threshold voltage (part of Qgs).
    pub qg_th: f64,
    pub qg: f64,
    /// Effective output capacitance used for the ½·C·V² loss.
    pub coss: f64,
    pub vgs_th: f64,
    pub v_miller: f64,
    /// Body diode forward voltage.
    pub vsd: f64,
    pub package: String,
}

impl Fet {
    /// A made-up 650 V part so the tab works without any data (not a real device).
    pub fn example() -> Self {
        Fet {
            name: "Example 650 V (made-up values)".into(),
            vds_max: 650.0,
            rds_on: 0.4,
            qgs: 6e-9,
            qgd: 12e-9,
            qg_th: 3.5e-9,
            qg: 30e-9,
            coss: 50e-12,
            vgs_th: 3.5,
            v_miller: 5.5,
            vsd: 0.9,
            package: "TO-220".into(),
        }
    }
}

/// Everything the switching step needs besides the power stage.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub fet: Fet,
    /// Gate drive voltage and total gate resistance (driver + external + FET internal).
    pub vgs: f64,
    pub rg: f64,
    /// Peak gate current the driver can deliver (A).
    pub i_drive_max: f64,
    /// RDS(on) at the working temperature / datasheet RDS(on) at 25 °C.
    pub rds_hot_factor: f64,
    /// Allowed fraction of V_DS(max) at the peak.
    pub derating: f64,
    /// Leakage inductance referred to the primary (H).
    pub leakage: f64,
    /// Clamp voltage as a multiple of V_R, and the allowed clamp capacitor ripple (fraction).
    pub clamp_k: f64,
    pub clamp_ripple: f64,
}

impl Build {
    pub fn new(fet: Fet, lp: f64) -> Self {
        Build {
            fet,
            vgs: 12.0,
            rg: 15.0,
            i_drive_max: 1.0,
            rds_hot_factor: 1.5,
            derating: 0.9,
            leakage: 0.01 * lp,
            clamp_k: 2.0,
            clamp_ripple: 0.1,
        }
    }
}

/// Gate-charge switching times (the usual gate-charge model).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateTimes {
    pub t_rise: f64,
    pub t_fall: f64,
    /// Peak gate current at turn-on (VGS / R_g).
    pub i_gate_peak: f64,
}

/// `None` when the drive cannot switch the FET (VGS ≤ Vmiller, Vmiller ≤ VGS(th) or R_g ≤ 0).
pub fn gate_times(fet: &Fet, vgs: f64, rg: f64) -> Option<GateTimes> {
    if !(vgs > fet.v_miller && fet.v_miller > fet.vgs_th && rg > 0.0) {
        return None;
    }
    let q1 = fet.qgs - fet.qg_th;
    let v_mid = (fet.v_miller + fet.vgs_th) / 2.0;
    Some(GateTimes {
        t_rise: q1 * rg / (vgs - v_mid) + fet.qgd * rg / (vgs - fet.v_miller),
        t_fall: fet.qgd * rg / fet.v_miller + q1 * rg / v_mid,
        i_gate_peak: vgs / rg,
    })
}

/// RCD clamp designed for the largest primary peak current.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clamp {
    /// Design clamp voltage k·V_R, resistor, capacitor.
    pub v_design: f64,
    pub r: f64,
    pub c: f64,
    /// Peak current it was designed for.
    pub i_pk: f64,
}

/// `None` for k ≤ 1 or without leakage / current (no clamp to design).
pub fn design_clamp(v_r: f64, leakage: f64, i_pk: f64, f: f64, k: f64, ripple: f64) -> Option<Clamp> {
    let v = k * v_r;
    let p_leak = 0.5 * leakage * i_pk * i_pk * f;
    if !(k > 1.0 && p_leak > 0.0 && ripple > 0.0) {
        return None;
    }
    let r = v * (v - v_r) / p_leak;
    Some(Clamp { v_design: v, r, c: 1.0 / (r * ripple * f), i_pk })
}

/// Clamp voltage with resistor `r` at peak current `i_pk`: V·(V − V_R)/R = ½·L·I²·f.
pub fn clamp_voltage(v_r: f64, r: f64, leakage: f64, i_pk: f64, f: f64) -> f64 {
    (v_r + (v_r * v_r + 2.0 * r * leakage * i_pk * i_pk * f).sqrt()) / 2.0
}

/// Losses and stresses at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub times: Option<GateTimes>,
    /// Drain voltage at turn-on and at turn-off (peak, with the clamp).
    pub v_on: f64,
    pub v_off: f64,
    pub p_cond: f64,
    pub p_on: f64,
    pub p_off: f64,
    pub p_coss: f64,
    /// FET total (conduction + switching + Coss).
    pub p_fet: f64,
    /// Gate drive loss (dissipated in the driver and gate resistors, not in the FET).
    pub p_driver: f64,
    /// Clamp voltage and resistor loss at this point (no clamp: V_R and 0).
    pub v_clamp: f64,
    pub p_clamp: f64,
}

impl Result {
    /// FET, gate drive and clamp (the output rectifiers are in `rectifier`).
    pub fn total(&self) -> f64 {
        self.p_fet + self.p_driver + self.p_clamp
    }
}

/// The clamp for this power stage: sized at the larger primary peak current of Vin min / max, full load, of the
/// ideal stage (fed-back losses left out, so the resistor does not move with them; the clamp voltage at the
/// real peak current comes from `evaluate`).
pub fn clamp_for(spec: &Spec, design: &Design, build: &Build) -> Option<Clamp> {
    let i_pk = [spec.vin_min, spec.vin_max].iter().map(|&v| operate_with(spec, design, v, 1.0, 0.0).primary.max).fold(0.0, f64::max);
    design_clamp(design.v_r, build.leakage, i_pk, spec.fsw, build.clamp_k, build.clamp_ripple)
}

pub fn evaluate(spec: &Spec, design: &Design, build: &Build, op: &OperatingPoint) -> Result {
    let f = spec.fsw;
    let fet = &build.fet;
    let v_r = design.v_r;
    let (v_clamp, p_clamp) = match clamp_for(spec, design, build) {
        Some(c) => {
            let v = clamp_voltage(v_r, c.r, build.leakage, op.primary.max, f);
            (v, v * v / c.r)
        }
        None => (v_r, 0.0),
    };
    let v_on = if op.ccm { op.vin + v_r } else { op.vin };
    let v_off = op.vin + v_clamp;
    let times = gate_times(fet, build.vgs, build.rg);
    let (p_on, p_off) = times.map_or((0.0, 0.0), |t| (0.5 * v_on * op.primary.min * t.t_rise * f, 0.5 * v_off * op.primary.max * t.t_fall * f));
    let p_cond = op.primary.rms * op.primary.rms * fet.rds_on * build.rds_hot_factor;
    let p_coss = 0.5 * fet.coss * v_on * v_on * f;
    Result {
        times,
        v_on,
        v_off,
        p_cond,
        p_on,
        p_off,
        p_coss,
        p_fet: p_cond + p_on + p_off + p_coss,
        p_driver: fet.qg * build.vgs * f,
        v_clamp,
        p_clamp,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// VGS ≤ Vmiller or Vmiller ≤ VGS(th) or R_g ≤ 0.
    DriveCannotSwitch,
    GateCurrent { i: f64, limit: f64 },
    /// k ≤ 1, no leakage or no ripple: no clamp, the leakage spike is unlimited.
    NoClamp,
    VdsOverRating { vin: f64, v: f64, limit: f64 },
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &Spec, design: &Design, build: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    match gate_times(&build.fet, build.vgs, build.rg) {
        None => v.push(Problem::DriveCannotSwitch),
        Some(t) if t.i_gate_peak > build.i_drive_max => v.push(Problem::GateCurrent { i: t.i_gate_peak, limit: build.i_drive_max }),
        _ => {}
    }
    if clamp_for(spec, design, build).is_none() {
        v.push(Problem::NoClamp);
    }
    let limit = build.derating * build.fet.vds_max;
    for vin in [spec.vin_min, spec.vin_max] {
        let r = evaluate(spec, design, build, &operate(spec, design, vin, 1.0));
        if r.v_off > limit {
            v.push(Problem::VdsOverRating { vin, v: r.v_off, limit });
        }
    }
    v
}

/// Energy lost in the FET at turn-off (J): the channel current falls linearly from `i` to zero over `t_fall` while the node capacitance `c` takes the rest, so the drain voltage rises as
/// v(t) = i·t²/(2·c·t_fall), stopping at `v_max` where the other FET's body diode clamps it. Integral of v·i_channel: i²·t_fall²/(24·c) when the rail is not reached; the hard-switched
/// ½·V·i·t_fall as c goes to zero.
pub fn turn_off_energy(i: f64, t_fall: f64, c: f64, v_max: f64) -> f64 {
    if i <= 0.0 || t_fall <= 0.0 {
        return 0.0;
    }
    if c <= 0.0 {
        return 0.5 * v_max * i * t_fall;
    }
    // The time the drain reaches the rail, if it does within the fall.
    let t1 = (2.0 * c * t_fall * v_max / i).sqrt();
    if t1 >= t_fall {
        i * i * t_fall * t_fall / (24.0 * c)
    } else {
        i * i / (2.0 * c * t_fall) * (t1.powi(3) / 3.0 - t1.powi(4) / (4.0 * t_fall)) + v_max * i * (t_fall - t1).powi(2) / (2.0 * t_fall)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{suggest, Mode, Output};

    fn spec() -> Spec {
        Spec {
            vin_min: 85.0,
            vin_max: 375.0,
            fsw: 100e3,
            dmax: 0.5,
            ripple: 0.5,
            mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }],
            main: 0,
            extra: None,
        }
    }

    #[test]
    fn gate_times_by_hand() {
        // Made-up FET: Qgs 6 nC, Qg(th) 3.5 nC, Qgd 12 nC, Vth 3.5 V, Vmiller 5.5 V; VGS 12 V, R 10 Ω.
        let t = gate_times(&Fet::example(), 12.0, 10.0).unwrap();
        let rise = 2.5e-9 * 10.0 / (12.0 - 4.5) + 12e-9 * 10.0 / (12.0 - 5.5);
        let fall = 12e-9 * 10.0 / 5.5 + 2.5e-9 * 10.0 / 4.5;
        assert!((t.t_rise - rise).abs() < 1e-24 && (t.t_fall - fall).abs() < 1e-24);
        assert!(gate_times(&Fet::example(), 5.0, 10.0).is_none());
    }

    #[test]
    fn clamp_matches_the_formula_and_holds_at_the_design_point() {
        // Worked example: Vo' 12.7 V, n 1, 1 µH, 1.5 A, 200 kHz, k 1.5, 10 %.
        let c = design_clamp(12.7, 1e-6, 1.5, 200e3, 1.5, 0.1).unwrap();
        let v = 1.5 * 12.7;
        let r = 2.0 * v * (v - 12.7) / (1e-6 * 1.5 * 1.5 * 200e3);
        assert!((c.r - r).abs() < 1e-12 * r);
        assert!((c.c - v / (r * 0.1 * v * 200e3)).abs() < 1e-24);
        assert!((clamp_voltage(12.7, c.r, 1e-6, 1.5, 200e3) - v).abs() < 1e-12);
        assert!(design_clamp(12.7, 1e-6, 1.5, 200e3, 1.0, 0.1).is_none());
    }

    #[test]
    fn losses_follow_the_operating_point() {
        let s = spec();
        let d = suggest(&s);
        let b = Build::new(Fet::example(), d.lp);
        let op = operate(&s, &d, 85.0, 1.0);
        let r = evaluate(&s, &d, &b, &op);
        assert!(op.ccm);
        assert!((r.v_on - (85.0 + d.v_r)).abs() < 1e-12);
        assert!(r.v_off > r.v_on, "the clamp sits above V_R");
        let c = clamp_for(&s, &d, &b).unwrap();
        // The clamp resistor dissipates at least the leakage energy.
        assert!(r.p_clamp >= 0.5 * b.leakage * op.primary.max.powi(2) * s.fsw * (1.0 - 1e-12));
        assert!(r.v_clamp <= c.v_design * (1.0 + 1e-12));
        assert!((r.p_fet - (r.p_cond + r.p_on + r.p_off + r.p_coss)).abs() < 1e-15);
        assert!(check(&s, &d, &b).is_empty(), "{:?}", check(&s, &d, &b));
    }
}
