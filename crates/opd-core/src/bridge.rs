// SPDX-License-Identifier: GPL-3.0-or-later
//! Hard-switched isolated bridges (slice 5, maintainer's choice 2026-11-01): push-pull, half bridge and full bridge, each
//! with a centre-tapped full-wave, a full-bridge-rectifier or a current-doubler secondary, one output. From our spec of
//! Push-pull, half and full bridge. Additions to the textbook model are listed in
//! `design/bridge_stage.md` (assumptions B1-B14).
//!
//! The primary switches alternate: a pulse of `t_on` with the transformer driven by +V_p, a zero-voltage interval of
//! T/2 − t_on, a pulse with −V_p, another zero interval (V_p = Vin, or Vin/2 for the half bridge). With
//! V_sec = V_p/n the output side is a buck unit:
//!
//! | secondary | unit | on-voltage | freewheel drop | inductor |
//! |---|---|---|---|---|
//! | centre-tap | period T/2, current Io | V_sec − Vf | Vf | one, 2·f_sw |
//! | full-bridge rectifier | period T/2, current Io | V_sec − 2·Vf | 2·Vf | one, 2·f_sw |
//! | current doubler | period T, current Io/2, two units | V_sec − Vf | Vf | two, f_sw each, half a period apart |
//!
//! (n = N1/N2 of one half of the secondary for the centre tap, of the whole secondary for the other two.) During a
//! pulse the winding carries the energising inductor current; in the zero-voltage interval the secondary is shorted
//! by the rectifiers and carries the magnetising ampere-turns n·I_m, shared between the diodes. The primary current
//! is `w/n + i_m` during a pulse and zero otherwise, with the magnetising current swinging −I_m/2 … +I_m/2 over a pulse
//! (`I_m = V_p·t_on/Lm`) and held between pulses. A diode current that would go negative in a zero-voltage interval
//! (the magnetising current too large for the load current) makes the point invalid (`mag_ok` false).

use crate::flyback::{Current, ExtraPower};
use crate::nonisolated::{self as ni, rms_about, summary, Piece};
use crate::topology::Topology;

/// The three primaries.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    /// Two switches to the input return, centre-tapped primary: each switch blocks 2·Vin.
    #[default]
    PushPull,
    /// Two switches and a split capacitor leg: the primary sees ±Vin/2, the capacitors block the DC.
    HalfBridge,
    /// Four switches: the primary sees ±Vin (optionally through a blocking capacitor).
    FullBridge,
    /// The full bridge driven by phase shift with the series inductance Lk (`psfb`; `l_leak` is Lk, `c_node` the effective Coss of one FET).
    PhaseShifted,
}

impl Variant {
    pub const ALL: [Variant; 3] = [Variant::PushPull, Variant::HalfBridge, Variant::FullBridge];

    pub fn name(self) -> &'static str {
        match self {
            Variant::PushPull => "Push-pull",
            Variant::HalfBridge => "Half bridge",
            Variant::FullBridge => "Full bridge",
            Variant::PhaseShifted => "Phase-shifted full bridge",
        }
    }

    /// Four switches in two legs (the full bridge and its phase-shifted drive).
    pub fn four_switches(self) -> bool {
        matches!(self, Variant::FullBridge | Variant::PhaseShifted)
    }

    /// Number of primary half-windings (2 for the push-pull's centre-tapped primary).
    pub fn primary_halves(self) -> u32 {
        if self == Variant::PushPull { 2 } else { 1 }
    }

    /// Share of Vin across the primary during a pulse.
    pub fn vp_share(self) -> f64 {
        if self == Variant::HalfBridge { 0.5 } else { 1.0 }
    }

    /// Starting maximum duty per switch for the turns-ratio suggestion (B6, GUESS: the usual recommendations).
    pub fn default_dmax(self) -> f64 {
        match self {
            Variant::PushPull => 0.45,
            Variant::HalfBridge => 0.42,
            Variant::FullBridge => 0.45,
            Variant::PhaseShifted => 0.42,
        }
    }
}

/// The secondary rectification.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Secondary {
    #[default]
    CenterTap,
    FullBridgeRect,
    CurrentDoubler,
}

impl Secondary {
    pub const ALL: [Secondary; 3] = [Secondary::CenterTap, Secondary::FullBridgeRect, Secondary::CurrentDoubler];

    pub fn name(self) -> &'static str {
        match self {
            Secondary::CenterTap => "Centre-tapped full wave",
            Secondary::FullBridgeRect => "Full-bridge rectifier",
            Secondary::CurrentDoubler => "Current doubler",
        }
    }

    /// Number of series halves of the secondary winding (2 for the centre tap, which has two half-windings).
    pub fn halves(self) -> u32 {
        if self == Secondary::CenterTap { 2 } else { 1 }
    }

    /// Number of rectifier diodes.
    pub fn diodes(self) -> u32 {
        if self == Secondary::FullBridgeRect { 4 } else { 2 }
    }

    /// Diodes in the conduction path while a pulse is on (the drop in V').
    fn path_drops(self) -> f64 {
        if self == Secondary::FullBridgeRect { 2.0 } else { 1.0 }
    }
}

/// Requirements, the transformer and the extras (SI units).
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub variant: Variant,
    pub secondary: Secondary,
    pub vin_min: f64,
    pub vin_max: f64,
    pub vout: f64,
    pub iout: f64,
    /// Switching frequency of ONE switch (Hz); the output inductor of a centre-tap or full-bridge-rectifier secondary
    /// runs at twice this.
    pub fsw: f64,
    /// Rectifier diode drop (V).
    pub vf: f64,
    /// Output inductor ripple target, peak-to-peak as a share of Iout (B7: for each inductor of the current doubler, of
    /// its own current Iout/2).
    pub ripple: f64,
    /// Turns ratio N1/N2 (see the module note for which N2).
    pub n: f64,
    /// Magnetising inductance (H).
    pub lm: f64,
    /// Dead time between the two switches' pulses (s; B9).
    pub dead_time: f64,
    /// Leakage inductance referred to one primary half-winding / the primary (H) and the switch-node capacitance (F):
    /// the turn-off spike of the push-pull's switches (B10).
    pub l_leak: f64,
    pub c_node: f64,
    /// Drop of a switch's body diode clamping the bridges' turn-off spike (V; B10).
    pub v_body: f64,
    /// Relative mismatch of the two pulse widths (B11) and the DC resistance of the primary loop (Ω).
    pub vs_mismatch: f64,
    pub r_loop: f64,
    /// Series blocking capacitor of the full bridge (F; `None` = none) and each half-bridge capacitor (F; B12).
    pub c_block: Option<f64>,
    pub c_split: f64,
    /// Losses the stage carries besides the diode drops (fed back from the loss budget): `None` for the ideal stage.
    pub extra: Option<ExtraPower>,
    /// Phase-shifted bridge with synchronous rectifiers: the loop resistance (Ω, primary referred) the circulating current decays through in the freewheel while both rectifier devices are
    /// on (`None`: diode rectifiers, where the winding current follows the inductor).
    pub r_fw: Option<f64>,
}

impl Spec {
    /// A starting spec for `variant` and `secondary` with the usual typical values and the suggested n, Lm.
    pub fn starter(variant: Variant, secondary: Secondary) -> Spec {
        if variant == Variant::PhaseShifted {
            return crate::psfb::Spec::starter(secondary).into_bridge();
        }
        let mut s = Spec {
            variant,
            secondary,
            vin_min: 36.0,
            vin_max: 60.0,
            vout: 12.0,
            iout: 20.0,
            fsw: 100e3,
            vf: 0.5,
            ripple: 0.3,
            n: 1.0,
            lm: 1e-3,
            dead_time: 100e-9,
            l_leak: 0.5e-6,
            c_node: 200e-12,
            v_body: 1.0,
            vs_mismatch: 0.01,
            r_loop: 0.1,
            c_block: None,
            c_split: 10e-6,
            extra: None,
            r_fw: None,
        };
        s.n = suggest_n(&s, variant.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    /// Voltage drops in the freewheeling path (V).
    pub fn vf_unit(&self) -> f64 {
        self.vf * if self.secondary == Secondary::FullBridgeRect { 2.0 } else { 1.0 }
    }

    /// Period of the buck unit (s) and the current it carries (A).
    fn unit_period(&self) -> f64 {
        if self.secondary == Secondary::CurrentDoubler { 1.0 / self.fsw } else { 0.5 / self.fsw }
    }

    fn unit_iout(&self) -> f64 {
        if self.secondary == Secondary::CurrentDoubler { 0.5 * self.iout } else { self.iout }
    }

    /// Voltage across the conducting secondary section at `vin`, before the diode drops (V).
    pub fn v_sec(&self, vin: f64) -> f64 {
        self.pulse_share() * vin / self.n
    }

    /// The primary voltage while the secondary conducts, as a share of `vin`. The phase-shifted bridge: Lk carries the magnetising current too, so Lk and Lm divide the voltage (`design/psfb_stage.md`, P11).
    fn pulse_share(&self) -> f64 {
        self.variant.vp_share() * if self.variant == Variant::PhaseShifted { self.lm / (self.lm + self.l_leak) } else { 1.0 }
    }

    /// The input voltage of the output inductor's buck unit at converter input `vin`.
    pub fn unit_vin(&self, vin: f64) -> f64 {
        self.v_unit(vin)
    }

    /// The converter input for the unit's input `v` (the inverse of [`Spec::unit_vin`]).
    pub fn vin_for_unit(&self, v: f64) -> f64 {
        (v + self.secondary.path_drops() * self.vf) * self.n / self.pulse_share()
    }

    /// The buck unit's input voltage at `vin`: the secondary voltage less the conduction drops.
    fn v_unit(&self, vin: f64) -> f64 {
        self.v_sec(vin) - self.secondary.path_drops() * self.vf
    }

    /// The output side as a buck (a centre tap / full-bridge rectifier: one inductor at 2·f_sw; a current doubler: one of
    /// its two inductors at f_sw with half the current), over the spec's input range.
    pub fn unit_spec(&self) -> ni::Spec {
        ni::Spec {
            topology: Topology::Buck,
            vin_min: self.v_unit(self.vin_min),
            vin_max: self.v_unit(self.vin_max),
            vout: self.vout,
            iout: self.unit_iout(),
            fsw: 1.0 / self.unit_period(),
            vf: self.vf_unit(),
            ripple: self.ripple,
            extra: None,
        }
    }
}

/// Turns ratio that reaches `dmax` (per switch, `t_on/T`) at Vin min (the usual rule, ideal stage; the current
/// doubler reaches it with a pulse that is a whole switching period for each inductor).
pub fn suggest_n(spec: &Spec, dmax: f64) -> f64 {
    let c = if spec.secondary == Secondary::CurrentDoubler { 1.0 } else { 2.0 };
    c * dmax * spec.variant.vp_share() * spec.vin_min / (spec.vout + spec.vf_unit())
}

/// Magnetising inductance (H) whose magnetising current (peak to peak) is `k_m` of the reflected unit current
/// (the usual suggestion): Lm = n²·(Vout + Vf_unit)·T_unit / (k_m·I_unit); it does not depend on Vin.
pub fn suggest_lm(spec: &Spec, k_m: f64) -> f64 {
    spec.n * spec.n * (spec.vout + spec.vf_unit()) * spec.unit_period() / (k_m * spec.unit_iout())
}

/// Output inductance (H) for the ripple target at Vin max (the buck rule on the unit; each inductor for the doubler).
pub fn suggest_l(spec: &Spec) -> f64 {
    ni::suggest_l(&spec.unit_spec())
}

/// One operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// The output side: one buck unit (the doubler's second inductor mirrors it): `inductor` is one output inductor.
    pub out: ni::Point,
    pub vin: f64,
    pub load: f64,
    pub ccm: bool,
    /// Pulse width (s) and the duty per switch, `t_on / T`.
    pub t_on: f64,
    pub duty: f64,
    /// Whether both pulses fit in the period with the dead time: `T/2 − t_on − dead_time` (s; negative = shoot-through).
    pub dead_margin: f64,
    /// False when the magnetising ampere-turns exceed what the load current can carry in a zero-voltage interval.
    pub mag_ok: bool,
    /// Magnetising current, peak to peak (A).
    pub i_mag: f64,
    /// One main switch, the primary winding (the push-pull: one half, which carries its pulse only), the secondary
    /// winding (one half of the centre tap, or the whole winding), each rectifier diode.
    pub switch: Current,
    pub primary: Current,
    pub secondary: Current,
    pub rectifier: Current,
    pub i_source: f64,
    pub i_cin_rms: f64,
    pub i_cout_rms: f64,
    /// Switch off-state voltage without and with the turn-off spike (push-pull: 2·Vin + spike; bridges: Vin + body drop).
    pub v_switch_dc: f64,
    pub v_switch: f64,
    /// Reverse voltage of a rectifier diode (V) and the secondary voltage across the conducting section (V).
    pub v_rectifier: f64,
    pub v_sec: f64,
    /// Flux balance (B11, B12): DC voltage across the primary loop from the pulse mismatch, the DC bias current it drives
    /// (0 where a capacitor blocks it), the capacitor's DC and peak-to-peak ripple voltage, and the magnetising peak with the bias.
    pub v_dc: f64,
    pub i_dc: f64,
    pub v_block_dc: f64,
    pub v_block_ripple: f64,
    pub i_mag_peak: f64,
    /// Output power, the rectifier diodes' drop loss, fed-back losses carried and input power.
    pub p_out: f64,
    pub p_rectifier: f64,
    pub p_extra: f64,
    pub p_in: f64,
    /// Fed-back losses the source supplies besides the stage (W; `ExtraPower::input`): in `p_in` and `i_source`.
    pub p_input: f64,
    /// The phase-shifted bridge's own numbers (`Variant::PhaseShifted` only).
    pub ps: Option<Box<crate::psfb::Point>>,
}

/// The stage with output inductance `l` at `vin` and `load` (fraction of full load), carrying the spec's fed-back
/// losses there.
pub fn operate(spec: &Spec, l: f64, vin: f64, load: f64) -> Point {
    let mut p = operate_with(spec, l, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

impl Point {
    /// Losses `x` (W) drawn from the source besides the stage: a DC input current x/Vin on top.
    pub fn add_input(&mut self, x: f64) {
        if x != 0.0 && self.vin > 0.0 {
            self.p_input += x;
            self.p_in += x;
            self.i_source += x / self.vin;
        }
    }
}

/// Pieces of `f` over one period `t`, cut at `breaks` (sorted, within 0..t): inside a piece `f` is straight, so its ends
/// are taken just inside and extended (`f` may jump at a break).
fn pieces(f: &dyn Fn(f64) -> f64, breaks: &[f64], t: f64) -> Vec<Piece> {
    let eps = 1e-9 * t;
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

/// The output side of a centre-tap or full-bridge-rectifier stage over one half period with the transformer's magnetising
/// current in it (finding 52, 2026-11-26). Everything is referred to the secondary: `a` and `b` are the output inductor's
/// voltages while the pulse is on and while it freewheels (V), `vs` the secondary voltage across the energised winding (V),
/// `l` the inductor and `lmp` = Lm / n^2 the magnetising inductance (H), `th` the half period, `t_on` the pulse (s).
///
/// In the zero-voltage interval both rectifier diodes carry the inductor current i, one (i + m) / 2 and the other
/// (i - m) / 2, m being the secondary-referred magnetising current. While i >= m both conduct and m is held. When the
/// inductor current falls to m the second diode stops and the single loop forces i = m: the magnetising inductance and
/// the output inductor discharge together, in series, so the current falls slowly (b / (l + lmp)) and the magnetising
/// energy goes to the output. The state at the start of the next pulse is (i, -m) (the flux reverses). The cycle is
/// solved for its periodic state; nothing is assumed about i reaching zero (the discontinuous mode of the plain buck).
///
/// Returns the inductor current's pieces and the magnetising current's pieces over the half period, and the inductor's
/// mean.
struct MagHalf {
    i: Vec<Piece>,
    m: Vec<Piece>,
    avg: f64,
    /// Energy dissipated per half period where the loops merge (J): the flux linkage is conserved, the energy is not.
    e_merge: f64,
}

fn mag_half(a: f64, b: f64, vs: f64, l: f64, lmp: f64, th: f64, t_on: f64) -> Option<MagHalf> {
    let dm = vs * t_on / lmp;
    let (sa, sb) = (b / l, b / (l + lmp));
    let t_fw = (th - t_on).max(0.0);
    let di = a * t_on / l;
    // The state at the start of a pulse is (x, -x): the inductor current and the magnetising current are equal when the
    // freewheel ends in the single loop (or idle at zero), and the flux reverses. `end` runs the half period from x and
    // returns the current it ends at (and the pieces).
    let end = |x: f64| -> (f64, Vec<Piece>, Vec<Piece>) {
        let (m0, i1) = (-x, x + di);
        let m1 = m0 + dm;
        let mu = m1.max(0.0);
        let mut ip = vec![Piece(t_on, x, i1)];
        let mut mp = vec![Piece(t_on, m0, m1)];
        let x_end;
        if i1 >= mu {
            let t_a = ((i1 - mu) / sa).min(t_fw);
            let i_a = i1 - sa * t_a;
            ip.push(Piece(t_a, i1, i_a));
            mp.push(Piece(t_a, m1, m1));
            let rest = t_fw - t_a;
            if rest > 1e-300 {
                let t_b = rest.min(mu / sb);
                x_end = (mu - sb * t_b).max(0.0);
                ip.push(Piece(t_b, mu, x_end));
                mp.push(Piece(t_b, mu, x_end));
                if rest > t_b {
                    ip.push(Piece(rest - t_b, 0.0, 0.0));
                    mp.push(Piece(rest - t_b, 0.0, 0.0));
                }
            } else {
                x_end = i_a;
            }
        } else {
            // The magnetising current exceeds the inductor current at once: the two loops merge, conserving the flux linkage.
            let i_n = (l * i1 + lmp * mu) / (l + lmp);
            ip.push(Piece(0.0, i1, i_n));
            mp.push(Piece(0.0, m1, i_n));
            let t_b = t_fw.min(i_n / sb);
            x_end = (i_n - sb * t_b).max(0.0);
            ip.push(Piece(t_b, i_n, x_end));
            mp.push(Piece(t_b, i_n, x_end));
            if t_fw > t_b {
                ip.push(Piece(t_fw - t_b, 0.0, 0.0));
                mp.push(Piece(t_fw - t_b, 0.0, 0.0));
            }
        }
        (x_end, ip, mp)
    };
    // x_end(x) - x falls with x (every region has a negative slope): one root in [0, dm / 2], where the plain buck's x = 0
    // is the lower end. A positive value at the top means the output inductor never stops carrying current (continuous).
    let (mut lo, mut hi) = (0.0, 0.5 * dm);
    if end(lo).0 <= 0.0 && dm <= 0.0 {
        let (_, ip, mp) = end(0.0);
        let avg = ip.iter().map(|p| p.0 * (p.1 + p.2) / 2.0).sum::<f64>() / th;
        return Some(MagHalf { i: ip, m: mp, avg, e_merge: 0.0 });
    }
    if end(hi).0 - hi > 1e-12 * (1.0 + hi) {
        return None;
    }
    if end(lo).0 <= lo {
        hi = lo;
    } else {
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if end(mid).0 - mid > 0.0 { lo = mid } else { hi = mid }
        }
    }
    let (_, ip, mp) = end(0.5 * (lo + hi));
    let avg = ip.iter().map(|p| p.0 * (p.1 + p.2) / 2.0).sum::<f64>() / th;
    let e_merge = merge_energy(&ip, &mp, l, lmp);
    Some(MagHalf { i: ip, m: mp, avg, e_merge })
}

/// Energy dissipated at a merge (J): the zero-length piece of the magnetising current `mp` jumps from the pulse's end value to the merged current, the matching
/// zero-length piece of the inductor current `ip` from the inductor's value; the loop's inductances were `l` and `lmp`.
fn merge_energy(ip: &[Piece], mp: &[Piece], l: f64, lmp: f64) -> f64 {
    ip.iter()
        .zip(mp.iter())
        .filter(|(i, m)| i.0 == 0.0 && m.0 == 0.0)
        .map(|(i, m)| 0.5 * (l * lmp / (l + lmp)) * (i.1 - m.1) * (i.1 - m.1))
        .sum()
}

/// The pulse (s) for which the half period of [`mag_half`] delivers the mean inductor current `io`; `None` when the
/// pulse would have to be longer than `t_hi`.
fn mag_pulse(a: f64, b: f64, vs: f64, l: f64, lmp: f64, th: f64, io: f64, t_hi: f64) -> Option<f64> {
    if io <= 0.0 || a <= 0.0 {
        return None;
    }
    let f = |t: f64| mag_half(a, b, vs, l, lmp, th, t).map_or(f64::INFINITY, |h| h.avg - io);
    // At the plain unit's pulse the output inductor may never stop carrying current (no solution of the discontinuous kind: it delivers
    // more than the load needs): the root is below it.
    if mag_half(a, b, vs, l, lmp, th, t_hi).is_some_and(|h| h.avg < io) {
        return None;
    }
    let (mut lo, mut hi) = (0.0, t_hi);
    for _ in 0..70 {
        let mid = 0.5 * (lo + hi);
        if f(mid) > 0.0 { hi = mid } else { lo = mid }
    }
    Some(0.5 * (lo + hi))
}

/// The current doubler's output side over one half period with the magnetising current in it (finding 53, 2026-11-26).
///
/// Everything is referred to the secondary: `a = Vs - Vf - Vo`, `b = Vo + Vf` (the inductors' voltages in the pulse and while they
/// freewheel), `vs` the winding's voltage in the pulse, `l` each output inductor, `lp = Lm / n^2`, `th` the half period. States: the
/// two inductor currents i1 (energised by this half's pulse) and i2, and the magnetising current m; the diodes carry
/// i_D1 = i1 + m and i_D2 = i2 - m between the pulses (and i1 + i2 and 0 in the pulse). After the pulse the idle inductor's current is
/// below m, so D2 stops and L2 merges with the magnetising inductance (flux linkage conserved, i2 = m = j); L2 and the winding then
/// discharge in series at b / (l + lp) while L1 freewheels at b / l, until D1's current i1 + m reaches zero (both diodes off, all the
/// currents constant: i1 = -m, i2 = m). The next half period is this one with the inductors swapped and m reversed, so the state at the
/// start of a pulse is (x, -x, -x) when the half period ends with both diodes off (light load), or (x, y, -x) when D1 still conducts at
/// its end. Both have closed forms; the mean output current is quadratic in the pulse in the first case.
struct DblHalf {
    /// Energy dissipated per half period at the merge (J).
    e_merge: f64,
    t_on: f64,
    i1: Vec<Piece>,
    i2: Vec<Piece>,
    m: Vec<Piece>,
}

/// Mean total output current (A) for the pulse `t_on` (s), and the pieces of the half period.
fn dbl_half(a: f64, b: f64, vs: f64, l: f64, lp: f64, th: f64, t_on: f64) -> Option<(f64, DblHalf)> {
    let t_fw = (th - t_on).max(0.0);
    let (sigma, rho) = (a / l + (vs - b) / (l + lp), b / l + b / (l + lp));
    let tau = t_on * sigma / rho;
    let i1p_rise = a * t_on / l;
    if tau <= t_fw {
        let k = ((vs - b) * t_on - b * tau) / (l + lp);
        let x = 0.5 * k;
        let (i1p, i2p) = (x + i1p_rise, -x - b * t_on / l);
        let (j, m1) = (-x + (vs - b) * t_on / (l + lp), -x + vs * t_on / lp);
        let rest = t_fw - tau;
        let h = DblHalf {
            e_merge: 0.5 * (l * lp / (l + lp)) * (i2p - m1) * (i2p - m1),
            t_on,
            i1: vec![Piece(t_on, x, i1p), Piece(tau, i1p, -x), Piece(rest, -x, -x)],
            i2: vec![Piece(t_on, -x, i2p), Piece(0.0, i2p, j), Piece(tau, j, x), Piece(rest, x, x)],
            m: vec![Piece(t_on, -x, m1), Piece(0.0, m1, j), Piece(tau, j, x), Piece(rest, x, x)],
        };
        Some((dbl_mean(&h, th), h))
    } else {
        let x = ((vs - b) * t_on - b * t_fw) / lp;
        let y = x + (a * t_on - b * t_fw) / l;
        let (i1p, i2p, m1) = (x + i1p_rise, y - b * t_on / l, -x + vs * t_on / lp);
        // The merge at the end of the pulse needs the idle inductor's current below the magnetising current; otherwise both diodes conduct
        // for a while first (not solved: the plain unit stands).
        if i2p >= m1 {
            return None;
        }
        let j = (l * i2p + lp * m1) / (l + lp);
        let h = DblHalf {
            e_merge: 0.5 * (l * lp / (l + lp)) * (i2p - m1) * (i2p - m1),
            t_on,
            i1: vec![Piece(t_on, x, i1p), Piece(t_fw, i1p, i1p - b * t_fw / l)],
            i2: vec![Piece(t_on, y, i2p), Piece(0.0, i2p, j), Piece(t_fw, j, j - b * t_fw / (l + lp))],
            m: vec![Piece(t_on, -x, m1), Piece(0.0, m1, j), Piece(t_fw, j, j - b * t_fw / (l + lp))],
        };
        Some((dbl_mean(&h, th), h))
    }
}

/// Mean of i1 + i2 over the half period from the pieces (A).
fn dbl_mean(h: &DblHalf, th: f64) -> f64 {
    h.i1.iter().chain(h.i2.iter()).map(|p| p.0 * (p.1 + p.2) / 2.0).sum::<f64>() / th
}

/// The pulse for which the doubler delivers the total mean current `io` (A): bisection on [`dbl_half`] (the current rises with the pulse).
fn dbl_solve(a: f64, b: f64, vs: f64, l: f64, lp: f64, th: f64, io: f64) -> Option<DblHalf> {
    if io <= 0.0 || a <= b || b <= 0.0 || l <= 0.0 || lp <= 0.0 {
        return None;
    }
    // Above the pulse at which each inductor's volt-seconds balance over the whole period (a t = b (T - t)) the currents have no periodic state
    // with a stiff output: that is the continuous mode, which the plain unit covers. Where the closed forms do not apply (`None`) the current is
    // taken as larger than any load, so the root lies below.
    let t_hi = (2.0 * th * b / vs).min(th) * (1.0 - 1e-9);
    let mean = |t: f64| dbl_half(a, b, vs, l, lp, th, t).map_or(f64::INFINITY, |r| r.0);
    if mean(t_hi) < io {
        return None;
    }
    let (mut lo, mut hi) = (0.0, t_hi);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if mean(mid) > io { hi = mid } else { lo = mid }
    }
    let t = 0.5 * (lo + hi);
    let (m, h) = dbl_half(a, b, vs, l, lp, th, t)?;
    ((m / io - 1.0).abs() < 1e-6).then_some(h)
}

/// The stage with `p_extra` (W) of losses besides the diode drops (`spec.extra` ignored).
pub fn operate_with(spec: &Spec, l: f64, vin: f64, load: f64, p_extra: f64) -> Point {
    core(spec, l, vin, load, p_extra, false, true).0
}

/// [`operate`] on the plain buck unit (no magnetising current in the discontinuous output stage), for the small-signal
/// model: the averaged equations tie the duty to the input and output voltages (D·V_sec = V_out in CCM), which the
/// merged-loop solution's shorter pulse does not satisfy, and that solution has no small-signal model of its own.
pub(crate) fn operate_plain(spec: &Spec, l: f64, vin: f64, load: f64) -> Point {
    let mut p = operate_with_plain(spec, l, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    p.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    p
}

/// [`operate_with`] without the magnetising current in the discontinuous output stage (the plain buck unit): for the
/// phase-shifted bridge's equivalent stage, whose primary freewheels through the leakage inductance (`psfb`).
pub(crate) fn operate_with_plain(spec: &Spec, l: f64, vin: f64, load: f64, p_extra: f64) -> Point {
    core(spec, l, vin, load, p_extra, false, false).0
}

/// The lowest load (fraction of full load, in steps of 10 % of itself) down to which the point stays valid (`mag_ok`) at `vin`:
/// the magnetising current does not fall with the load, so below some load the secondary cannot carry it (B8). 1 when even
/// full load fails; 0.01 when the whole range is valid.
pub fn min_valid_load(spec: &Spec, l: f64, vin: f64) -> f64 {
    let mut load = 1.0;
    let mut last = 1.0;
    while load >= 0.01 {
        if !operate_with(spec, l, vin, load, 0.0).mag_ok {
            return if load == 1.0 { 1.0 } else { last };
        }
        last = load;
        load *= 0.9;
    }
    0.01
}

/// Waveforms over two switching periods for the plots (A): the time points (s) cut at every corner of the waveforms, so
/// straight lines between them are exact; each column has one value per time point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trace {
    pub t: Vec<f64>,
    /// The output inductor current (the doubler's first inductor), the doubler's second inductor (else all zero) and
    /// their sum (what the output capacitor sees).
    pub il1: Vec<f64>,
    pub il2: Vec<f64>,
    pub il_total: Vec<f64>,
    /// Primary current (signed: the second pulse is negative) and the current of the rectifier diode that carries the
    /// pulse current.
    pub ip: Vec<f64>,
    pub diode: Vec<f64>,
}

/// The waveforms of the stage at `vin` and `load` (with the spec's fed-back losses there).
pub fn trace(spec: &Spec, l: f64, vin: f64, load: f64) -> Trace {
    let p_extra = spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load));
    core(spec, l, vin, load, p_extra, true, true).1.unwrap_or_default()
}

fn core(spec: &Spec, l: f64, vin: f64, load: f64, p_extra: f64, want_trace: bool, mag_model: bool) -> (Point, Option<Trace>) {
    if spec.variant == Variant::PhaseShifted {
        return crate::psfb::bridge_point(spec, l, vin, load, p_extra, want_trace);
    }
    let t = 1.0 / spec.fsw;
    let th = 0.5 * t;
    let (n, vf) = (spec.n, spec.vf);
    let doubler = spec.secondary == Secondary::CurrentDoubler;
    let mut unit = ni::operate_with(&spec.unit_spec(), l, spec.v_unit(vin), load, if doubler { 0.5 * p_extra } else { p_extra });
    let io = unit.iout * if doubler { 2.0 } else { 1.0 };
    let tu = spec.unit_period();
    // The discontinuous output stage with the magnetising current in it (finding 52): the plain buck unit assumes the inductor
    // current dies out to zero in the zero-voltage interval, but the transformer carries its magnetising current on through the
    // rectifiers and the magnetising energy reaches the output. Solved for the periodic state; the unit's pulse, inductor current
    // and mean are replaced by it. The current doubler keeps the plain unit.
    let mut mag: Option<MagHalf> = None;
    let mut p_merge = 0.0;
    // Also where the plain unit is continuous but its lowest current is below the magnetising peak: the diode that would go negative
    // stops and the loops merge (B8 marks that point invalid; the model now follows what the circuit does).
    let dm_plain = n * (spec.variant.vp_share() * vin * unit.t_on.min(th) / spec.lm);
    let floor_too_low = unit.ccm && unit.inductor.min < 0.5 * dm_plain * (1.0 - 1e-9);
    if mag_model && !doubler && (!unit.ccm || floor_too_low) && unit.t_on > 0.0 {
        let uspec = spec.unit_spec();
        let (a, b) = uspec.volts_for(spec.v_unit(vin), unit.v_x);
        let lmp = spec.lm / (n * n);
        if let Some(t_new) = mag_pulse(a, b, spec.v_sec(vin), l, lmp, tu, unit.iout, unit.t_on * 1.0001) {
            if let Some(h) = mag_half(a, b, spec.v_sec(vin), l, lmp, tu, t_new) {
                unit.t_on = t_new;
                unit.duty = t_new / tu;
                unit.t_off = h.i.iter().skip(1).filter(|p| p.2 > 0.0 || p.1 > 0.0).map(|p| p.0).sum();
                unit.t_zero = (tu - t_new - unit.t_off).max(0.0);
                unit.inductor = summary(&h.i, tu);
                p_merge = 2.0 * h.e_merge * spec.fsw;
                mag = Some(h);
            }
        }
    }
    // The current doubler with the magnetising current in it (finding 53): three states, solved in closed form per regime (`dbl_half`).
    let mut dbl: Option<DblHalf> = None;
    if mag_model && doubler && (!unit.ccm || floor_too_low) && unit.t_on > 0.0 {
        let uspec = spec.unit_spec();
        let (a, b) = uspec.volts_for(spec.v_unit(vin), unit.v_x);
        if let Some(h) = dbl_solve(a, b, spec.v_sec(vin), l, spec.lm / (n * n), th, io) {
            unit.t_on = h.t_on;
            unit.duty = h.t_on / tu;
            unit.t_off = 0.0;
            unit.t_zero = 0.0;
            let both: Vec<Piece> = h.i1.iter().chain(h.i2.iter()).copied().collect();
            unit.inductor = summary(&both, tu);
            p_merge = 2.0 * h.e_merge * spec.fsw;
            dbl = Some(h);
        }
    }
    let ton_raw = unit.t_on;
    // A pulse longer than half a period leaves no zero-voltage interval: the waveforms are built with it cut to half a
    // period (`dead_margin` is then negative).
    let t_on = ton_raw.min(th);
    let (u_lo, u_hi) = if unit.ccm { (unit.inductor.min, unit.inductor.max) } else { (0.0, unit.inductor.max) };
    let t_off_u = unit.t_off;
    // One inductor's current over the unit period, and (for the half period) the magnetising current referred to the
    // secondary, as straight pieces.
    let i_half: Vec<Piece> = match (&mag, &dbl) {
        (_, Some(h)) => h.i1.iter().chain(h.i2.iter()).copied().collect(),
        (Some(h), _) => h.i.clone(),
        _ => {
            let mut v = vec![Piece(t_on, u_lo, u_hi), Piece(t_off_u, u_hi, u_lo)];
            let rest = tu - t_on - t_off_u;
            if !unit.ccm && rest > 0.0 {
                v.push(Piece(rest, 0.0, 0.0));
            }
            v
        }
    };
    let dm_pp = n * (spec.variant.vp_share() * vin * t_on / spec.lm);
    let m_half: Vec<Piece> = match (&mag, &dbl) {
        (_, Some(h)) => h.m.clone(),
        (Some(h), _) => h.m.clone(),
        _ => vec![Piece(t_on, -0.5 * dm_pp, 0.5 * dm_pp), Piece((th - t_on).max(0.0), 0.5 * dm_pp, 0.5 * dm_pp)],
    };
    let at_pieces = |ps: &[Piece], x: f64| -> f64 {
        let mut t0 = 0.0;
        let mut last = 0.0;
        for p in ps {
            if p.0 > 0.0 && x < t0 + p.0 {
                return p.1 + (p.2 - p.1) * (x - t0) / p.0;
            }
            if p.0 > 0.0 {
                last = p.2;
            }
            t0 += p.0;
        }
        last
    };
    let il_unit = |tau: f64| -> f64 {
        let tau = tau.rem_euclid(tu);
        if t_on <= 0.0 { 0.0 } else { at_pieces(&i_half, tau) }
    };
    let (il1, il2): (Box<dyn Fn(f64) -> f64>, Box<dyn Fn(f64) -> f64>) = if doubler {
        (Box::new(move |t| il_unit(t)), Box::new(move |t| il_unit(t - th)))
    } else {
        (Box::new(move |t| il_unit(t)), Box::new(|_| 0.0))
    };
    let il_total = |x: f64| if doubler { il1(x) + il2(x) } else { il1(x) };

    // Magnetising current (positive in the A direction) and the phase of the period.
    let vp = spec.variant.vp_share() * vin;
    let i_m = vp * t_on / spec.lm;
    let im = |x: f64| -> f64 {
        if x < th {
            at_pieces(&m_half, x) / n
        } else {
            -at_pieces(&m_half, x - th) / n
        }
    };
    #[derive(PartialEq)]
    enum Ph {
        A,
        FwA,
        B,
        FwB,
    }
    let phase = |x: f64| -> Ph {
        if x < t_on {
            Ph::A
        } else if x < th {
            Ph::FwA
        } else if x < th + t_on {
            Ph::B
        } else {
            Ph::FwB
        }
    };
    // Net secondary ampere-turns current (winding current): the energising inductor's in a pulse, n·i_m between pulses.
    let w = |x: f64| -> f64 {
        match phase(x) {
            Ph::A => il1(x),
            Ph::B => -(if doubler { il2(x) } else { il1(x) }),
            _ => n * im(x),
        }
    };
    // Rectifier diode that carries the pulse current (a centre tap: winding a's diode; the full-bridge rectifier's
    // diodes come in two identical pairs; the doubler's D2, which also returns the other inductor's current).
    let d_main = |x: f64| -> f64 {
        match phase(x) {
            Ph::A => if doubler { il1(x) + il2(x) } else { il1(x) },
            Ph::B => 0.0,
            _ if dbl.is_some() => (il2(x) - n * im(x)).max(0.0),
            _ => {
                let d = if doubler { il2(x) + n * im(x) } else { 0.5 * (il1(x) + n * im(x)) };
                // Discontinuous: as the inductor current dies out below the reflected magnetising current the diode has
                // nothing to carry (the circulating magnetising current is not modelled, B5).
                if unit.ccm { d } else { d.max(0.0) }
            }
        }
    };
    // The diode that would go negative first in the zero-voltage interval after pulse A (the other half's, or the other
    // inductor's): continuous operation checks the whole interval, discontinuous only its start.
    let d_other = |x: f64| -> f64 { if doubler { il1(x) - n * im(x) } else { 0.5 * (il1(x) - n * im(x)) } };
    // Primary current and the current into the bridge from the source node.
    let ip = |x: f64| -> f64 {
        match phase(x) {
            Ph::A | Ph::B => w(x) / n + im(x),
            _ => 0.0,
        }
    };
    let s1 = |x: f64| -> f64 { if phase(x) == Ph::A { ip(x) } else { 0.0 } };
    let node = |x: f64| -> f64 {
        match (spec.variant, phase(x)) {
            (Variant::HalfBridge, Ph::A) => ip(x),
            (Variant::HalfBridge, _) => 0.0,
            (_, Ph::A) => ip(x),
            (_, Ph::B) => -ip(x),
            _ => 0.0,
        }
    };
    let i_c = |x: f64| il_total(x) - io;
    let prim_ac = |x: f64| ip(x);
    let wind = |x: f64| if spec.secondary == Secondary::CenterTap { d_main(x) } else { w(x) };

    let mut br = vec![0.0, t_on, th, th + t_on, t];
    for k in [0.0, th] {
        for d in [0.0, t_on, t_on + t_off_u] {
            let x = (k + d).rem_euclid(t);
            br.push(x);
            if doubler {
                br.push((x + th).rem_euclid(t));
            }
        }
        // The corners of the output stage's own pieces (the magnetising solution has more than the plain buck's).
        for ps in [&i_half, &m_half] {
            let mut c = 0.0;
            for p in ps.iter().filter(|p| p.0 > 0.0) {
                c += p.0;
                br.push((k + c).rem_euclid(t));
                if doubler {
                    br.push((k + c + th).rem_euclid(t));
                }
            }
        }
    }
    br.sort_by(|a, b| a.total_cmp(b));
    br.dedup_by(|a, b| (*a - *b).abs() < 1e-12 * t);
    let cur = |f: &dyn Fn(f64) -> f64| summary(&pieces(f, &br, t), t);
    let switch = cur(&s1);
    let rectifier = cur(&d_main);
    let secondary = cur(&wind);
    let primary = if spec.variant == Variant::PushPull { switch } else { cur(&prim_ac) };
    let src = pieces(&node, &br, t);
    let i_source = summary(&src, t).avg;
    let i_cin_rms = rms_about(&src, t, i_source);
    let i_cout_rms = summary(&pieces(&i_c, &br, t), t).rms;

    let tol = 1e-9 * io.max(1e-30);
    let e = 1e-9 * t;
    // Discontinuous: the centre-tap stages now carry the magnetising current through the interval (`mag_half`), so the start is the check; the
    // current doubler keeps the plain unit, whose inductor current is zero at the end of the interval while the magnetising current is not:
    // the diode that would go negative is checked there too (the point is outside what the doubler model represents; LTspice at 10 % load reads +25 to +147 %).
    let lowest = if unit.ccm || doubler { d_other(t_on + e).min(d_other(th - e)) } else { d_other(t_on + e) };
    // A continuous point whose plain current floor was below the magnetising peak stays flagged: the stage now follows what the circuit does there
    // (the loops merge), but the load is still too light for the magnetising current (B8).
    // The doubler's discontinuous check tolerates a magnetising peak up to 5 % of the unit's mean current (the plain unit is still a fair model then).
    let tol_low = if doubler && !unit.ccm { tol.max(0.05 * unit.iout) } else { tol };
    // With the doubler's own solution the point is valid where the reflected magnetising peak is at most 5 % of the unit's mean current.
    let m_peak = m_half.iter().map(|p| p.1.abs().max(p.2.abs())).fold(0.0, f64::max);
    let mag_ok = if dbl.is_some() {
        m_peak <= 0.05 * unit.iout && ton_raw <= th * (1.0 + 1e-12)
    } else {
        lowest >= -tol_low && ton_raw <= th * (1.0 + 1e-12) && !floor_too_low
    };
    let p_rectifier = vf * spec.secondary.diodes() as f64 * rectifier.avg;
    let p_out = unit.p_out * if doubler { 2.0 } else { 1.0 };
    let p_extra = unit.p_extra * if doubler { 2.0 } else { 1.0 };

    // Switch off-state voltage: the push-pull's second half winding doubles it and its leakage inductance rings against
    // the node capacitance; the bridges' body diodes clamp it to the rail (B10).
    let v_switch_dc = if spec.variant == Variant::PushPull { 2.0 * vin } else { vin };
    let i_off = switch.max.max(0.0);
    let v_switch = match spec.variant {
        Variant::PushPull => v_switch_dc + i_off * (spec.l_leak / spec.c_node.max(1e-15)).sqrt(),
        _ => v_switch_dc + spec.v_body,
    };
    let v_sec = spec.v_sec(vin);
    let v_rectifier = match spec.secondary {
        Secondary::CenterTap => 2.0 * v_sec - vf,
        _ => v_sec,
    };

    // Flux balance (B11, B12).
    let blocked = spec.variant == Variant::HalfBridge || (spec.variant == Variant::FullBridge && spec.c_block.is_some());
    let v_dc = vp * spec.vs_mismatch * t_on / t;
    let i_dc = if blocked { 0.0 } else { v_dc / spec.r_loop.max(1e-12) };
    let pulse_avg = if t_on > 0.0 { switch.avg / (t_on / t) } else { 0.0 };
    let v_block_ripple = match (spec.variant, spec.c_block) {
        (Variant::HalfBridge, _) => pulse_avg * t_on / (2.0 * spec.c_split.max(1e-15)),
        (Variant::FullBridge, Some(c)) => pulse_avg * t_on / c.max(1e-15),
        _ => 0.0,
    };

    let tr = want_trace.then(|| {
        let mut tr = Trace::default();
        let eps = 1e-9 * t;
        for k in 0..2 {
            let t0 = k as f64 * t;
            for w in br.windows(2).filter(|w| w[1] - w[0] > 4.0 * eps) {
                for x in [w[0] + eps, w[1] - eps] {
                    tr.t.push(t0 + x);
                    tr.il1.push(il1(x));
                    tr.il2.push(il2(x));
                    tr.il_total.push(il_total(x));
                    tr.ip.push(ip(x));
                    tr.diode.push(d_main(x));
                }
            }
        }
        tr
    });
    let point = Point {
        vin,
        load,
        ccm: unit.ccm,
        t_on: ton_raw,
        duty: ton_raw / t,
        dead_margin: th - ton_raw - spec.dead_time,
        mag_ok,
        i_mag: i_m,
        switch,
        primary,
        secondary,
        rectifier,
        i_source,
        i_cin_rms,
        i_cout_rms,
        v_switch_dc,
        v_switch,
        v_rectifier,
        v_sec,
        v_dc,
        i_dc,
        v_block_dc: if blocked { v_dc } else { 0.0 },
        v_block_ripple,
        i_mag_peak: 0.5 * i_m + i_dc,
        p_out,
        p_rectifier,
        p_extra,
        // The energy lost where the loops merge is drawn from the source too (flux linkage is conserved there, energy is not).
        p_in: p_out + p_rectifier + p_extra + p_merge,
        p_input: 0.0,
        ps: None,
        out: unit,
    };
    (point, tr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(v: Variant, s: Secondary) -> Spec {
        let mut sp = Spec::starter(v, s);
        if v == Variant::HalfBridge {
            sp.vin_min = 300.0;
            sp.vin_max = 400.0;
            sp.vout = 24.0;
            sp.iout = 10.0;
            sp.n = suggest_n(&sp, v.default_dmax());
            sp.lm = suggest_lm(&sp, 0.1);
        }
        sp
    }

    /// Energy balance: the source delivers the output plus every diode drop (the magnetising energy averages out), at both
    /// ends of the input range, CCM and DCM, every primary with every secondary.
    #[test]
    fn balances() {
        for v in Variant::ALL {
            for s in Secondary::ALL {
                let mut sp = spec(v, s);
                let l = suggest_l(&sp);
                for vin in [sp.vin_min, sp.vin_max] {
                    for (load, lx) in [(1.0, 1.0), (0.5, 1.0), (0.5, 0.02)] {
                        // The discontinuous point (small L, light load) needs a small magnetising current too, or the
                        // secondary cannot carry it (mag_ok).
                        sp.lm = suggest_lm(&sp, if lx < 1.0 { 0.002 } else { 0.1 });
                        let p = operate(&sp, l * lx, vin, load);
                        assert!(p.mag_ok, "{v:?} {s:?} {vin} {load} {lx}");
                        let pin = vin * p.i_source;
                        assert!((pin / p.p_in - 1.0).abs() < 2e-3, "{v:?} {s:?} vin {vin} load {load} L x{lx}: source {pin} model {}", p.p_in);
                    }
                }
            }
        }
    }

    /// The rectifiers carry the load: the diodes' average currents add to the output current (doubler: both diodes' avg =
    /// the output current less the energising share), and a centre tap's two halves are the same.
    #[test]
    fn diodes_carry_the_load() {
        for v in Variant::ALL {
            let sp = spec(v, Secondary::CenterTap);
            let l = suggest_l(&sp);
            let p = operate(&sp, l, sp.vin_min, 1.0);
            assert!((2.0 * p.rectifier.avg - sp.iout).abs() < 1e-6 * sp.iout, "{v:?}: {}", 2.0 * p.rectifier.avg);
            assert!((p.out.inductor.avg - sp.iout).abs() < 1e-6 * sp.iout);
        }
    }

    /// The duty follows the turns ratio: the suggestion reaches the maximum duty at Vin min in CCM, for every pairing.
    #[test]
    fn suggestion_reaches_dmax() {
        for v in Variant::ALL {
            for s in Secondary::ALL {
                let sp = spec(v, s);
                let p = operate(&sp, suggest_l(&sp) * 0.2, sp.vin_min, 1.0);
                assert!((p.duty - v.default_dmax()).abs() < 1e-9, "{v:?} {s:?}: duty {}", p.duty);
            }
        }
    }

    /// Push-pull blocks twice the input voltage plus a leakage spike; the bridges only Vin plus the body drop.
    #[test]
    fn switch_voltages() {
        let p = operate(&spec(Variant::PushPull, Secondary::CenterTap), 5e-6, 48.0, 1.0);
        assert!(p.v_switch > 2.0 * 48.0 && p.v_switch_dc == 96.0);
        let h = operate(&spec(Variant::FullBridge, Secondary::CenterTap), 5e-6, 48.0, 1.0);
        assert!((h.v_switch - 49.0).abs() < 1e-9);
    }

    /// Flux balance: the push-pull's bias current is driven by the pulse mismatch, the half bridge's capacitors and a full
    /// bridge's blocking capacitor stop it and take the DC voltage instead.
    #[test]
    fn flux_balance() {
        let pp = operate(&spec(Variant::PushPull, Secondary::CenterTap), 5e-6, 48.0, 1.0);
        assert!(pp.i_dc > 0.0 && pp.v_block_dc == 0.0);
        let hb = operate(&spec(Variant::HalfBridge, Secondary::CenterTap), 20e-6, 350.0, 1.0);
        assert!(hb.i_dc == 0.0 && hb.v_block_dc > 0.0 && hb.v_block_ripple > 0.0);
        let mut fb = spec(Variant::FullBridge, Secondary::CenterTap);
        let free = operate(&fb, 5e-6, 48.0, 1.0);
        assert!(free.i_dc > 0.0);
        fb.c_block = Some(2e-6);
        let blocked = operate(&fb, 5e-6, 48.0, 1.0);
        assert!(blocked.i_dc == 0.0 && blocked.v_block_dc > 0.0 && blocked.v_block_ripple > 0.0);
    }

    /// A magnetising current large against the load current is flagged: the secondary would have to carry negative current.
    #[test]
    fn too_much_magnetising_current_is_flagged() {
        let mut sp = spec(Variant::FullBridge, Secondary::CenterTap);
        sp.lm /= 200.0;
        let p = operate(&sp, suggest_l(&sp), sp.vin_min, 0.5);
        assert!(!p.mag_ok);
    }

    /// The load range the magnetising current allows: valid down to a lower load with a larger Lm, and the valid range does not
    /// have holes (the first failure ends it).
    #[test]
    fn valid_load_range() {
        for v in Variant::ALL {
            let mut sp = spec(v, Secondary::CenterTap);
            let l = suggest_l(&sp);
            let a = min_valid_load(&sp, l, sp.vin_max);
            sp.lm *= 10.0;
            let b = min_valid_load(&sp, l, sp.vin_max);
            assert!(b <= a && a <= 1.0 && b >= 0.01, "{v:?}: {a} {b}");
            assert!(operate(&sp, l, sp.vin_max, b).mag_ok);
        }
    }

    /// Dead time: a pulse that leaves less than the dead time of zero-voltage interval is flagged.
    #[test]
    fn dead_time_margin() {
        let mut sp = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = suggest_l(&sp);
        let a = operate(&sp, l, sp.vin_min, 1.0);
        assert!(a.dead_margin > 0.0);
        sp.dead_time = 1e-6;
        assert!(operate(&sp, l, sp.vin_min, 1.0).dead_margin < 0.0);
    }

    /// Finding 52 (26 Nov): the magnetising current reaches the output in the discontinuous mode of the centre-tap stages. The walk-through
    /// half bridge as built (100-200 V, 12 V / 4 A, n 3.5096, Lm 598 uH, L 17.54 uH, 10 % load at 200 V): the plain buck unit gave a duty of 14.2 %
    /// per switch, the LTspice open loop at that duty read 24.7 % high (14.96 V); at the duty of this model (10.98 %) it read 12.34 V (+2.8 %,
    /// the sheet's switch edges on a 1.1 us pulse).
    #[test]
    fn magnetising_energy_shortens_the_discontinuous_pulse() {
        let mut s = Spec::starter(Variant::HalfBridge, Secondary::CenterTap);
        (s.vin_min, s.vin_max, s.vout, s.iout, s.vf, s.n, s.lm) = (100.0, 200.0, 12.0, 4.0, 0.5, 3.5096, 598e-6);
        let l = 17.5407e-6;
        let p = operate_with(&s, l, 200.0, 0.1, 0.0);
        assert!(!p.ccm);
        let plain = operate_with_plain(&s, l, 200.0, 0.1, 0.0);
        assert!(p.duty < 0.85 * plain.duty, "{} vs plain {}", p.duty, plain.duty);
        assert!((p.duty / 0.1098 - 1.0).abs() < 0.03, "duty {}", p.duty);
        // The inductor delivers the load and the source delivers the output plus the diode drops (the magnetising energy averages out).
        assert!((p.out.inductor.avg / (4.0 * 0.1) - 1.0).abs() < 1e-9, "{}", p.out.inductor.avg);
        assert!((p.i_source * 200.0 / p.p_in - 1.0).abs() < 2e-3, "{} vs {}", p.i_source * 200.0, p.p_in);
        // A large Lm leaves the plain discontinuous stage: the two agree.
        let big = Spec { lm: 1.0, ..s.clone() };
        let (a, b) = (operate_with(&big, l, 200.0, 0.1, 0.0), operate_with_plain(&big, l, 200.0, 0.1, 0.0));
        assert!((a.duty / b.duty - 1.0).abs() < 2e-3, "{} vs {}", a.duty, b.duty);
        // Continuous mode is untouched.
        let (a, b) = (operate_with(&s, l, 200.0, 1.0, 0.0), operate_with_plain(&s, l, 200.0, 1.0, 0.0));
        assert_eq!(a.duty, b.duty);
    }

    /// Finding 52, the low-line corner (26 Nov): the walk-through half bridge at 100 V and 10 % load is continuous for the plain buck unit (duty 43.9 %, current
    /// 0.18-0.62 A) but the reflected magnetising peak (0.64 A) is above its floor: the diode that would go negative stops and the loops merge. LTspice at the
    /// plain duty read 13.58 V (+13.2 %); at this model's duty (29.9 %) 11.73 V (-2.3 %). The point stays flagged (B8).
    #[test]
    fn low_line_light_load_follows_the_merged_loops() {
        let mut s = Spec::starter(Variant::HalfBridge, Secondary::CenterTap);
        (s.vin_min, s.vin_max, s.vout, s.iout, s.vf, s.n, s.lm) = (100.0, 200.0, 12.0, 4.0, 0.5, 3.5096, 598e-6);
        let l = 17.5407e-6;
        let p = operate_with(&s, l, 100.0, 0.1, 0.0);
        let q = operate_with_plain(&s, l, 100.0, 0.1, 0.0);
        assert!(!p.mag_ok && !q.mag_ok);
        assert!(p.duty < 0.8 * q.duty && p.duty > 0.6 * q.duty, "{} vs plain {}", p.duty, q.duty);
        assert!((p.out.inductor.avg / 0.4 - 1.0).abs() < 1e-9);
        // The merge conserves the flux linkage, not the energy: the difference (0.3 % here) is what the merging diodes dissipate.
        assert!((p.i_source * 100.0 / p.p_in - 1.0).abs() < 1e-2, "{} vs {}", p.i_source * 100.0, p.p_in);
        // Valid points are untouched.
        for load in [1.0, 0.3] {
            let (a, b) = (operate_with(&s, l, 100.0, load, 0.0), operate_with_plain(&s, l, 100.0, load, 0.0));
            assert_eq!(a.duty, b.duty);
        }
    }

    /// Current doubler at light load (26 Nov): the doubler keeps the plain buck unit, which does not carry the magnetising current through the
    /// zero-voltage interval. LTspice (full bridge with a doubler, 100-375 V, 12 V / 1.5 A, n 3.1763, Lm 1.752 mH, L 237.9 uH each, 10 % load, diodes) read
    /// +107 % at 375 V (and still rising) and +25 % at 100 V at the model's duty. The point is flagged invalid (B8), also in the discontinuous mode.
    #[test]
    fn doubler_light_load_with_a_large_magnetising_current_is_flagged() {
        let mut s = Spec::starter(Variant::FullBridge, Secondary::CurrentDoubler);
        (s.vin_min, s.vin_max, s.vout, s.iout, s.vf, s.n, s.lm) = (100.0, 375.0, 12.0, 1.5, 0.5, 3.1763, 1.752e-3);
        let l = 237.9e-6;
        let light = operate_with(&s, l, 375.0, 0.1, 0.0);
        assert!(!light.ccm && !light.mag_ok);
        assert!(operate_with(&s, l, 375.0, 1.0, 0.0).mag_ok);
        // A small magnetising current leaves the discontinuous doubler valid (the plain unit is a fair model then).
        let small = Spec { lm: suggest_lm(&s, 0.002), ..s.clone() };
        assert!(operate_with(&small, l * 0.02, 375.0, 0.1, 0.0).mag_ok);
    }

    /// A brute-force time-stepped simulation of the doubler's three states with ideal diodes (the merge when a diode would reverse), run to
    /// its periodic state: the closed forms of `dbl_half` give the same mean current and the same state at the start of the pulse.
    fn dbl_sim(a: f64, b: f64, vs: f64, l: f64, lp: f64, th: f64, t_on: f64) -> (f64, [f64; 3]) {
        let n = 40000;
        let dt = th / n as f64;
        let (mut i1, mut i2, mut m) = (0.0f64, 0.0f64, 0.0f64);
        let mut start = [0.0; 3];
        let mut mean = 0.0;
        for per in 0..400 {
            if per == 399 {
                start = [i1, i2, m];
            }
            let mut sum = 0.0;
            let (mut tie2, mut tie1) = (false, false);
            for k in 0..n {
                let t = (k as f64 + 0.5) * dt;
                if t < t_on {
                    // pulse: D2 returns i1 + i2, D1 off
                    i1 += a / l * dt;
                    i2 -= b / l * dt;
                    m += vs / lp * dt;
                } else {
                    if k > 0 && (k as f64) * dt - dt < t_on && (k as f64) * dt >= t_on - 1e-18 {}
                    // merge tests at the start of the freewheel and during it
                    if !tie2 && i2 - m < 0.0 {
                        let j = (l * i2 + lp * m) / (l + lp);
                        (i2, m) = (j, j);
                        tie2 = true;
                    }
                    if !tie1 && !tie2 && i1 + m < 0.0 {
                        let j = (l * i1 - lp * m) / (l + lp);
                        (i1, m) = (j, -j);
                        tie1 = true;
                    }
                    if tie2 && i1 + m <= 0.0 {
                        // both off: constants i1 = -m, i2 = m
                        let mm = m;
                        (i1, i2, m) = (-mm, mm, mm);
                        sum += 0.0;
                        continue;
                    }
                    if tie2 {
                        i1 -= b / l * dt;
                        let dj = -b / (l + lp) * dt;
                        i2 += dj;
                        m += dj;
                    } else {
                        i1 -= b / l * dt;
                        i2 -= b / l * dt;
                    }
                }
                sum += i1 + i2;
            }
            mean = sum / n as f64;
            (i1, i2, m) = (i2, i1, -m);
        }
        (mean, start)
    }

    /// Finding 53: the doubler's closed forms against the time-stepped circuit, in both regimes (both diodes off at the end of the half period, and D1
    /// still conducting at its end).
    #[test]
    fn doubler_closed_forms_match_the_stepped_circuit() {
        // The walk-through doubler as built: Vs 118.1 V, 105.6 / 12.5 V across the inductors, L 237.9 uH, Lm 1.752 mH / n^2 = 173.65 uH, half period 5 us.
        let (a, b, vs, l, lp, th) = (105.6, 12.5, 118.1, 237.9e-6, 173.65e-6, 5.0e-6);
        for t_on in [0.2e-6, 0.62e-6, 0.9e-6, 1.04e-6] {
            let Some((io, h)) = dbl_half(a, b, vs, l, lp, th, t_on) else { continue };
            let (sim, start) = dbl_sim(a, b, vs, l, lp, th, t_on);
            assert!((io / sim - 1.0).abs() < 2e-3, "t_on {t_on}: closed {io} sim {sim}");
            let s0 = [h.i1[0].1, h.i2[0].1, h.m[0].1];
            for (k, (x, y)) in s0.iter().zip(start.iter()).enumerate() {
                assert!((x - y).abs() < 2e-3 * (1.0 + y.abs()), "t_on {t_on}: state {k}: closed {x} sim {y}");
            }
        }
        // The solver finds the pulse for a load current and the lossless energy balance holds: the source's pulse power equals the output's.
        let h = dbl_solve(a, b, vs, l, lp, th, 0.15).expect("a pulse for 0.15 A");
        assert!((dbl_half(a, b, vs, l, lp, th, h.t_on).unwrap().0 / 0.15 - 1.0).abs() < 1e-6);
    }
}
