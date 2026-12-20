// SPDX-License-Identifier: GPL-3.0-or-later
//! LTspice export of the bridge family (slice 5, tab 9): an open-loop and a closed-loop schematic (.asc) of the push-pull, half-
//! bridge or full-bridge converter with a centre-tapped, full-bridge-rectifier or current-doubler secondary, with the parts of tabs
//! 2-8, in the textbook style of the other exports (sheet, symbols and drawing check of `ltspice.rs`; the input side, controller and
//! feedback of `ltspice_ni.rs`). Design note `design/bridge_ltspice.md` (assumptions S1-S9).
//!
//! - Input: as the buck family's (DC source, LISNs, the tab 8 filter, the tab 5 input bank, BUS and PGND).
//! - Primary: push-pull (two primary halves from BUS, the leakage inductance in series and an RCD clamp across each switch), half
//!   bridge (leg, primary, two split capacitors) or full bridge (two legs, primary, optional blocking capacitor). All coupled with
//!   K = 1 (no leakage except the push-pull's, S2); each winding with its resistance; the core loss as a resistor across the primary.
//! - Secondary: centre-tapped halves with two rectifiers, one winding with a four-device bridge, or one winding with two rectifiers
//!   and two output inductors (current doubler); diodes or synchronous FETs; the output bank, the load; the secondary return is
//!   chassis (0).
//! - Open loop: two gate pulses at the operating point's duty, half a period apart. Closed loop: the buck family's behavioural PWM
//!   clocked at twice the switching frequency, steered alternately to the two pulses; error amplifier and network behind an ideal
//!   isolator, FRA, a load step.

use std::fmt::Write as _;

use crate::bridge::{Secondary, Variant};
use crate::capacitors::CapPart;
use crate::ltspice::{comment, directive, num, open_dt_max, put_texts, vdmos_card, Rot, Sheet, Sym, ABOVE_H, LEFT, LEFT_SRC, P};
pub use crate::ltspice_fwd::Rect;
use crate::ltspice_ni::{controller, feedback, input_block, inductor_row};
use crate::ni_control::{self as nctl, Amp};
use crate::ni_emi;
use crate::rectifier::Kind;
use crate::switching::Fet;

/// The push-pull's clamp across each switch: its voltage at the drain and its loss (W).
#[derive(Debug, Clone)]
pub struct Clamp {
    pub v_c: f64,
    pub p: f64,
}

/// Everything the two schematics need, in the app's values at the sliders' operating point.
#[derive(Debug, Clone)]
pub struct Export {
    pub variant: Variant,
    pub secondary: Secondary,
    pub fsw: f64,
    pub vin: f64,
    pub vout: f64,
    pub iout: f64,
    pub load: f64,
    /// Pulse width over the switching period (the app's duty per switch).
    pub duty: f64,
    /// Turns ratio N1/N2 (see `bridge`), magnetising inductance (H, of one primary half-winding in the push-pull).
    pub n: f64,
    pub lm: f64,
    /// Winding resistances (Ω) of ONE half-winding: primary, secondary (0 when tab 3 has none), the core-loss resistance across the
    /// primary (`None`: no core loss) and the leakage inductance of a push-pull primary half (H; 0 = none).
    pub r_pri: f64,
    pub r_sec: f64,
    pub r_core_x: Option<f64>,
    pub l_leak: f64,
    /// Main switch peak current and off-state voltage, magnetising current (p-p).
    pub i_pk: f64,
    pub v_off: f64,
    pub i_mag: f64,
    /// Output inductor (each of the doubler's two): inductance, series and core-loss resistances, average and peak current.
    pub l: f64,
    pub l_r: f64,
    pub r_core: Option<f64>,
    pub i_l: f64,
    pub i_l_pk: f64,
    pub filter: ni_emi::Build,
    pub input: Vec<CapPart>,
    pub output: Vec<CapPart>,
    /// One half-bridge split capacitor / the full bridge's blocking capacitor (tab 5's mid bank); empty: none.
    pub mid: Vec<CapPart>,
    pub fet: Fet,
    pub rds_hot: f64,
    pub vgs: f64,
    pub rg: f64,
    pub clamp: Option<Clamp>,
    pub rect: Rect,
    pub ctl: nctl::Build,
    /// COMP at the operating point (V), the tab 7 crossover (Hz), the load step (fraction of the slider load).
    pub comp0: f64,
    pub f_cross: Option<f64>,
    pub step: f64,
    /// Dead time between the two switches of a leg (s).
    pub dead_time: f64,
}

/// COMP at the operating point: as the forward's (`duty` is the output unit's duty in voltage mode).
pub fn comp_at(ctl: &nctl::Build, i_sw_pk: f64, t_on: f64, duty_unit: f64) -> f64 {
    crate::ltspice_fwd::comp_at(ctl, i_sw_pk, t_on, duty_unit)
}

const MIN_PERIODS: f64 = 300.0;
const OPEN_MAX_PERIODS: f64 = 1000.0;
/// Rails (BUS, PGND / the secondary return) and the top row (the primary windings' top pins, SA and the output).
const YB: i32 = -112;
const YG: i32 = 528;
const YO: i32 = 32;

/// Labels on the left of an upright diode.
const DIODE_LEFT: &[&str] = &["WINDOW 0 -8 16 Right 2", "WINDOW 3 -8 48 Right 2"];
/// The same for a diode with a wire along its cathode end: the labels higher.
const DIODE_LEFT_UP: &[&str] = &["WINDOW 0 -8 0 Right 2", "WINDOW 3 -8 32 Right 2"];

fn cm(e: &Export) -> bool {
    e.ctl.mode == nctl::Mode::PeakCurrent
}

/// The net the low-side sources return to: the sense node in current mode, else PGND.
fn ret(e: &Export) -> &'static str {
    if cm(e) { "CSN" } else { "PGND" }
}

fn sync(e: &Export) -> bool {
    e.rect.kind == Kind::Sync
}

fn doubler(e: &Export) -> bool {
    e.secondary == Secondary::CurrentDoubler
}

/// A bank's parts as one capacitor: total C, parallel ESR and ESL (a floor only against a zero ESR or ESL).
fn one_part(parts: &[CapPart], name: &str, default_c: f64) -> CapPart {
    let n = |p: &CapPart| p.count.max(1) as f64;
    let c: f64 = parts.iter().map(|p| p.c * n(p)).sum();
    let par = |f: fn(&CapPart) -> f64| 1.0 / parts.iter().map(|p| n(p) / f(p).max(1e-15)).sum::<f64>().max(1e-30);
    CapPart { name: name.into(), count: 1, c: if c > 0.0 { c } else { default_c }, esr: par(|p| p.esr), esr_lf: 0.0, esl: par(|p| p.esl), bias: Default::default(), i_rms_max: 0.0 }
}

/// A horizontal capacitor bank part (pin 1 right, pin 2 left).
fn bank_h(s: &mut Sheet, at: P, inst: &str, p: &CapPart, right: &str, left: &str) -> Vec<P> {
    let n = p.count.max(1) as f64;
    let line = format!("Rser={} Lser={}", num(p.esr / n), num(p.esl / n));
    s.part(Sym::Cap, at, Rot::R90, inst, &num(p.c * n), None, &[("SpiceLine", line)], &[right, left])
}

/// A vertical winding with its top pin at `(x, y)`: pin 1 on top (`flip` false) or pin 1 at the bottom (`flip` true); 80 tall.
#[allow(clippy::too_many_arguments)]
fn winding(s: &mut Sheet, x: i32, y: i32, flip: bool, inst: &str, l: f64, r: f64, nets: [&str; 2], win: Option<&[&str]>) -> Vec<P> {
    let line = format!("Rser={}", num(r.max(1e-6)));
    if flip {
        s.part(Sym::Ind2, (x + 16, y + 96), Rot::R180, inst, &num(l), win, &[("SpiceLine", line)], &nets)
    } else {
        s.part(Sym::Ind2, (x - 16, y - 16), Rot::R0, inst, &num(l), win, &[("SpiceLine", line)], &nets)
    }
}

fn nmos(s: &mut Sheet, at: P, inst: &str, model: &str, nets: [&str; 3]) -> Vec<P> {
    s.part(Sym::Nmos, at, Rot::R0, inst, model, None, &[], &nets)
}

/// [`inductor_row`] with its own instance names (the doubler's second inductor).
fn inductor_row_named(s: &mut Sheet, (l, l_r, r_core): (f64, f64, Option<f64>), x_left: i32, y: i32, left: &str, right: &str, (inst, core): (&str, &str)) -> (P, P) {
    let line = format!("Rser={}", num(l_r.max(1e-4)));
    let lp = s.part(Sym::Ind2, (x_left + 96, y - 16), Rot::R90, inst, &num(l), None, &[("SpiceLine", line)], &[right, left]);
    if let Some(r) = r_core {
        let rc = s.part(Sym::Res, (x_left + 96, y - 128), Rot::R90, core, &num(r), Some(ABOVE_H), &[], &[right, left]);
        s.wire(&[lp[1], rc[1]]);
        s.wire(&[lp[0], rc[0]]);
    }
    (lp[1], lp[0])
}

/// The primary side from `x0` (input bank on its left): returns the x of the transformer core (right of everything primary).
fn primary(s: &mut Sheet, e: &Export, x0: i32, bus: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    let rn = ret(e);
    let v = e.variant;
    s.text((x0 - 32, YB - 96), &format!(";POWER STAGE: {} with {} (tabs 2-5); transformer as coupled inductors, K = 1", v.name().to_lowercase(), e.secondary.name().to_lowercase()));
    let mut rs = |s: &mut Sheet, x: i32, y_row: i32| {
        // The sense resistor (current mode) from the return row at (x, y_row) to PGND; voltage mode: a wire to PGND.
        if cm(e) {
            s.wire(&[(x, y_row), (x, y_row + 16), (x, y_row + 32)]);
            s.stub((x, y_row + 16), "CSN", 48);
            let r = s.part(Sym::Res, (x - 16, y_row + 16), Rot::R0, "R_S", &num(e.ctl.rs), Some(LEFT), &[], &["CSN", "PGND"]);
            s.wire(&[r[1], (x, YG)]);
        } else {
            s.wire(&[(x, y_row), (x, YG)]);
        }
        pgnd.push(x);
    };
    match v {
        Variant::PushPull => {
            let lk = e.l_leak > 0.0;
            let yd = if lk { 240 } else { 144 };
            let x_a = x0 + if e.clamp.is_some() { 480 } else { 192 };
            let x_b = x_a + 288;
            // The two halves: pulse A's from BUS to DA, pulse B's wound the other way (pin 1 at the drain end).
            let (na, nb) = if lk { ("PA", "PB") } else { ("DA", "DB") };
            let lp1 = winding(s, x_a, YO, false, "L_P1", e.lm, e.r_pri, ["BUS", na], Some(LEFT));
            let lp2 = winding(s, x_b, YO, true, "L_P2", e.lm, e.r_pri, [nb, "BUS"], None);
            s.wire(&[(x_a, YB), lp1[0]]);
            s.wire(&[(x_b, YB), lp2[1]]);
            bus.extend([x_a, x_b]);
            if let Some(r) = e.r_core_x {
                let rc = s.part(Sym::Res, (x_a + 80, YO - 16), Rot::R0, "R_CORE_T", &num(r), None, &[], &["BUS", na]);
                s.wire(&[lp1[0], (x_a + 96, lp1[0].1), rc[0]]);
                s.wire(&[lp1[1], (x_a + 96, lp1[1].1), rc[1]]);
            }
            for (k, (x, lw, nin, node, gate, inst, lk_inst)) in [(x_a, &lp1, 1, "DA", "G_A", "M_A", "L_LK1"), (x_b, &lp2, 0, "DB", "G_B", "M_B", "L_LK2")].into_iter().enumerate() {
                let prev = if lk {
                    let l = s.part(Sym::Ind2, (x - 16, 128), Rot::R0, lk_inst, &num(e.l_leak), None, &[("SpiceLine", "Rser=1m".into())], &[if k == 0 { "PA" } else { "PB" }, node]);
                    s.wire(&[lw[nin], l[0]]);
                    l[1]
                } else {
                    lw[nin]
                };
                let drain = (x, yd);
                let m = nmos(s, (x - 48, yd + 16), inst, "QMAIN", [node, gate, rn]);
                s.wire(&[prev, drain, m[0]]);
                s.flag(drain, node);
                s.stub(m[1], gate, -48);
                s.wire(&[m[2], (x, yd + 128)]);
            }
            // Return row of both sources, the sense resistor between them.
            let y_r = yd + 128;
            let x_m = x_a + 144;
            s.wire(&[(x_a, y_r), (x_m, y_r), (x_b, y_r)]);
            rs(s, x_m, y_r);
            // The clamp across each switch: diode to a capacitor and resistor to PGND.
            let mut x_end = x_b;
            if let Some(c) = &e.clamp {
                let r_cl = c.v_c * c.v_c / c.p.max(1e-6);
                let c_cl = (c.p / (e.fsw * 0.05 * c.v_c * c.v_c)).max(1e-9);
                for (k, (x, xc, node, net, d, cc, rr)) in [(x_a, x_a - 384, "DA", "CLA", "D_CL1", "C_CL1", "R_CL1"), (x_b, x_b + 96, "DB", "CLB", "D_CL2", "C_CL2", "R_CL2")].into_iter().enumerate() {
                    let dd = s.part(Sym::Diode, (xc - 16, yd), Rot::R0, d, "DCL", (k == 0).then_some(DIODE_LEFT), &[], &[node, net]);
                    s.wire(&[(x, yd), (xc, yd)]);
                    let cap = s.two(Sym::Cap, (xc - 16, yd + 80), Rot::R0, cc, &num(c_cl), net, "PGND");
                    let rsr = s.two(Sym::Res, (xc + 112, yd + 64), Rot::R0, rr, &num(r_cl), net, "PGND");
                    s.wire(&[dd[1], cap[0]]);
                    s.wire(&[cap[0], (xc + 96, yd + 80)]);
                    s.flag((xc + 96, yd + 80), net);
                    s.wire(&[(xc + 96, yd + 80), rsr[0]]);
                    s.wire(&[cap[1], (xc, YG)]);
                    s.wire(&[rsr[1], (xc + 128, YG)]);
                    pgnd.extend([xc, xc + 128]);
                    if k == 1 {
                        x_end = xc + 128;
                    }
                }
            }
            // The drain's capacitance to chassis (tab 8) below the return rail.
            if e.filter.c_par > 0.0 {
                let cp = s.two(Sym::Cap, (x_a + 96, YG + 64), Rot::R0, "C_PAR", &num(e.filter.c_par), "DA", "0");
                s.stub(cp[0], "DA", -48);
                s.flag(cp[1], "0");
            }
            x_end.max(x_b + 160) + 128
        }
        Variant::HalfBridge => {
            let xl = x0 + 192;
            let xw = xl + 320;
            let xm = xw + 224;
            leg(s, xl, 32, ["M_HI", "M_LO"], ["G_HI", "G_LO"], ["BUS", "SW"], rn);
            bus.push(xl);
            let lp = winding(s, xw, YO, false, "L_P", e.lm, e.r_pri, ["SW", "MID"], None);
            s.wire(&[(xl, 32), (xw - 80, 32), lp[0]]);
            s.stub((xl, 32), "SW", -48);
            if let Some(r) = e.r_core_x {
                let rc = s.part(Sym::Res, (xw - 96, YO - 16), Rot::R0, "R_CORE_T", &num(r), Some(LEFT), &[], &["SW", "MID"]);
                s.wire(&[lp[0], (xw - 80, lp[0].1), rc[0]]);
                s.wire(&[lp[1], (xw - 80, lp[1].1), rc[1]]);
            }
            // Split capacitors: BUS - MID - return.
            let part = one_part(&e.mid, "split", 10e-6);
            let c1 = s.bank((xm - 16, 48), "C_SP1", &part, "BUS", "MID");
            let c2 = s.bank((xm - 16, 112), "C_SP2", &part, "MID", rn);
            s.wire(&[(xm, YB), c1[0]]);
            bus.push(xm);
            s.wire(&[lp[1], (xw + 160, lp[1].1), c1[1]]);
            s.flag((xw + 160, lp[1].1), "MID");
            // The return row: the low switch's source and the lower split capacitor.
            s.wire(&[(xl, 144), (xl, 192), (xm, 192)]);
            s.wire(&[c2[1], (xm, 192)]);
            rs(s, xl, 192);
            if e.filter.c_par > 0.0 {
                let cp = s.two(Sym::Cap, (xl + 96, YG + 64), Rot::R0, "C_PAR", &num(e.filter.c_par), "SW", "0");
                s.stub(cp[0], "SW", -48);
                s.flag(cp[1], "0");
            }
            xm + 128
        }
        Variant::FullBridge | Variant::PhaseShifted => {
            let blk = !e.mid.is_empty();
            let xl1 = x0 + 192;
            let ps = e.variant == Variant::PhaseShifted;
            let xw = xl1 + if ps { 544 } else { 320 };
            let xl2 = xw + if blk { 416 } else { 224 };
            leg(s, xl1, 32, ["M_HA", "M_LA"], ["G_HA", "G_LA"], ["BUS", "SWA"], rn);
            leg(s, xl2, 112, ["M_HB", "M_LB"], ["G_HB", "G_LB"], ["BUS", "SWB"], rn);
            bus.extend([xl1, xl2]);
            let nb = if blk { "XB" } else { "SWB" };
            let na = if ps { "XK" } else { "SWA" };
            let lp = winding(s, xw, YO, false, "L_P", e.lm, e.r_pri, [na, nb], None);
            if ps {
                // The series (leakage) inductance Lk that swings the leg nodes (design/psfb_stage.md).
                let (l_in, l_out) = inductor_row_named(s, (e.l_leak, 1e-3, None), xl1 + 32, 32, "SWA", "XK", ("L_LK", ""));
                s.wire(&[(xl1, 32), l_in]);
                s.wire(&[l_out, (xw - 80, 32), lp[0]]);
            } else {
                s.wire(&[(xl1, 32), (xw - 80, 32), lp[0]]);
            }
            s.stub((xl1, 32), "SWA", -48);
            if let Some(r) = e.r_core_x {
                let rc = s.part(Sym::Res, (xw - 96, YO - 16), Rot::R0, "R_CORE_T", &num(r), Some(LEFT), &[], &[na, nb]);
                s.wire(&[lp[0], (xw - 80, lp[0].1), rc[0]]);
                s.wire(&[lp[1], (xw - 80, lp[1].1), rc[1]]);
            }
            if blk {
                let part = one_part(&e.mid, "block", 1e-6);
                let c = bank_h(s, (xw + 224, 96), "C_BLK", &part, "SWB", "XB");
                s.wire(&[lp[1], c[1]]);
                s.wire(&[c[0], (xl2 - 48, 112), (xl2, 112)]);
            } else {
                s.wire(&[lp[1], (xl2 - 48, 112), (xl2, 112)]);
            }
            s.flag((xl2 - 48, 112), "SWB");
            // The return row of both low switches' sources.
            s.wire(&[(xl1, 144), (xl1, 256), (xl2, 256), (xl2, 224)]);
            rs(s, xl1, 256);
            if e.filter.c_par > 0.0 {
                let cp = s.two(Sym::Cap, (xl1 + 96, YG + 64), Rot::R0, "C_PAR", &num(e.filter.c_par), "SWA", "0");
                s.stub(cp[0], "SWA", -48);
                s.flag(cp[1], "0");
            }
            xl2 + 128
        }
    }
}

/// A bridge leg at column `x` with its switch node at row `y_sw`: high switch from BUS to the node, low switch from the node to the
/// return net. The node gets a junction at `(x, y_sw)`. Pins: high-side gate and low-side gate stubs to the left.
fn leg(s: &mut Sheet, x: i32, y_sw: i32, insts: [&str; 2], gates: [&str; 2], nets: [&str; 2], rn: &str) {
    let hi = nmos(s, (x - 48, y_sw - 112), insts[0], "QMAIN", [nets[0], gates[0], nets[1]]);
    let lo = nmos(s, (x - 48, y_sw + 16), insts[1], "QMAIN", [nets[1], gates[1], rn]);
    s.wire(&[(x, YB), hi[0]]);
    s.wire(&[hi[2], (x, y_sw), lo[0]]);
    s.stub(hi[1], gates[0], -48);
    s.stub(lo[1], gates[1], -48);
}

/// Secondary side and output from `x_core`: the core, the windings, the rectifiers, the output inductor(s), the output bank, the
/// load and (closed loop) the load step. Returns the x after it.
fn secondary(s: &mut Sheet, e: &Export, x_core: i32, closed: bool, out_ret: &mut Vec<i32>) -> i32 {
    let tall = if e.secondary == Secondary::CurrentDoubler { 112 } else { 192 };
    for dx in [0, 16] {
        s.line((x_core + dx, YO), (x_core + dx, tall));
    }
    let xs = x_core + 224;
    let x_fw = xs + 320;
    let l_w = e.lm / (e.n * e.n);
    let rect_row = |s: &mut Sheet, row: i32, wpin: P, net: &str, k: usize| -> () {
        // One rectifier along `row`: from the winding pin (net `net`) to the cathode column x_fw.
        let (d, m, g) = (format!("D_R{k}"), format!("M_R{k}"), format!("G_R{k}"));
        match e.rect.kind {
            Kind::Diode => {
                let dd = s.two(Sym::Diode, (xs + 96, row + 16), Rot::R270, &d, "DREC", net, "FW");
                s.wire(&[wpin, (xs + 48, row), dd[0]]);
                s.flag((xs + 48, row), net);
                s.wire(&[dd[1], (x_fw, row)]);
            }
            Kind::Sync => {
                let win: &[&str] = &["WINDOW 0 64 48 VTop 2", "WINDOW 3 96 48 VTop 2"];
                let q = s.part(Sym::Nmos, (xs + 192, row - 48), Rot::R90, &m, "QREC", Some(win), &[], &["FW", &g, net]);
                s.wire(&[wpin, (xs + 48, row), q[2]]);
                s.flag((xs + 48, row), net);
                s.stub(q[1], &g, 48);
                s.wire(&[q[0], (x_fw, row)]);
            }
        }
    };
    match e.secondary {
        Secondary::CenterTap => {
            let s1 = winding(s, xs, YO, false, "L_S1", l_w, e.r_sec, ["SA", "0"], Some(LEFT));
            let s2 = winding(s, xs, YO + 80, false, "L_S2", l_w, e.r_sec, ["0", "SB"], Some(LEFT));
            // The centre tap down to the secondary return.
            s.wire(&[s1[1], (xs - 144, YO + 80), (xs - 144, YG)]);
            out_ret.push(xs - 144);
            rect_row(s, YO, s1[0], "SA", 1);
            rect_row(s, YO + 160, s2[1], "SB", 2);
            s.wire(&[(x_fw, YO + 160), (x_fw, YO)]);
        }
        Secondary::FullBridgeRect => {
            let ls = winding(s, xs, YO, false, "L_S", l_w, e.r_sec, ["SA", "SB"], Some(LEFT));
            s.wire(&[ls[1], (xs, YO + 160)]);
            rect_row(s, YO, ls[0], "SA", 1);
            rect_row(s, YO + 160, (xs, YO + 160), "SB", 2);
            s.wire(&[(x_fw, YO + 160), (x_fw, YO)]);
            // The return devices: from the secondary return up to SA and SB.
            for (k, (x, net)) in [(xs + 128, "SA"), (xs + 416, "SB")].into_iter().enumerate() {
                let n = k + 3;
                match e.rect.kind {
                    Kind::Diode => {
                        let d = s.two(Sym::Diode, (x + 16, YG), Rot::R180, &format!("D_R{n}"), "DREC", "0", net);
                        s.wire(&[d[0], (x, YG)]);
                        s.stub(d[1], net, -48);
                    }
                    Kind::Sync => {
                        let g = format!("G_R{n}");
                        let q = nmos(s, (x - 48, YG - 96), &format!("M_R{n}"), "QREC", [net, &g, "0"]);
                        s.stub(q[0], net, 48);
                        s.stub(q[1], &g, -48);
                        s.wire(&[q[2], (x, YG)]);
                    }
                }
                out_ret.push(x);
            }
        }
        Secondary::CurrentDoubler => {
            let ls = winding(s, xs, YO, false, "L_S", l_w, e.r_sec, ["SA", "SB"], Some(LEFT));
            let xd = xs + 96;
            // Rectifier from the secondary return to SA (above the row) and to SB (below it).
            match e.rect.kind {
                Kind::Diode => {
                    let d1 = s.part(Sym::Diode, (xd - 16, YO - 64), Rot::R0, "D_R1", "DREC", Some(DIODE_LEFT_UP), &[], &["0", "SA"]);
                    s.stub(d1[0], "0", 48);
                    let d2 = s.two(Sym::Diode, (xd + 16, YO + 352), Rot::R180, "D_R2", "DREC", "0", "SB");
                    s.stub(d2[0], "0", 48);
                    s.wire(&[ls[0], (xd, YO), d1[1]]);
                    s.wire(&[ls[1], (xs, YO + 288), (xd, YO + 288), d2[1]]);
                }
                Kind::Sync => {
                    let win: &[&str] = &["WINDOW 0 64 72 Left 2", "WINDOW 3 64 40 Left 2"];
                    let q1 = s.part(Sym::Nmos, (xd + 48, YO), Rot::R180, "M_R1", "QREC", Some(win), &[], &["SA", "G_R1", "0"]);
                    s.stub(q1[2], "0", 48);
                    s.stub(q1[1], "G_R1", 48);
                    let q2 = nmos(s, (xd - 48, YO + 288), "M_R2", "QREC", ["SB", "G_R2", "0"]);
                    s.stub(q2[2], "0", 48);
                    s.stub(q2[1], "G_R2", -48);
                    s.wire(&[ls[0], (xd, YO), q1[0]]);
                    s.wire(&[ls[1], (xs, YO + 288), (xd, YO + 288), q2[0]]);
                }
            }
            let x_inductor = xd + 192;
            // The two inductors' rows run on to OUT.
            let (l1_left, l1_right) = inductor_row(s, (e.l, e.l_r, e.r_core), x_inductor, YO, "SA", "OUT");
            let (l2_left, l2_right) = inductor_row_named(s, (e.l, e.l_r, e.r_core), x_inductor, YO + 288, "SB", "OUT", ("L2", "R_CORE2"));
            s.wire(&[(xd, YO), l1_left]);
            s.wire(&[(xd, YO + 288), l2_left]);
            let x_out = l1_right.0 + 64;
            s.wire(&[l1_right, (x_out, YO)]);
            s.wire(&[l2_right, (x_out, YO + 288), (x_out, YO)]);
            s.flag((x_out, YO), "OUT");
            return output_bank(s, e, x_out, closed, out_ret);
        }
    }
    s.flag((x_fw, YO), "FW");
    let (left, right) = inductor_row(s, (e.l, e.l_r, e.r_core), x_fw + 96, YO, "FW", "OUT");
    s.wire(&[(x_fw, YO), left]);
    let x_out = right.0 + 64;
    s.wire(&[right, (x_out, YO)]);
    s.flag((x_out, YO), "OUT");
    output_bank(s, e, x_out, closed, out_ret)
}

/// The output bank, the load and (closed loop) the load step, each from the OUT row down to the secondary return.
fn output_bank(s: &mut Sheet, e: &Export, x_out: i32, closed: bool, ret: &mut Vec<i32>) -> i32 {
    let mut x = x_out + 128;
    let mut outs = vec![x_out];
    for (k, p) in e.output.iter().enumerate() {
        let c = s.bank((x - 16, YO + 64), &format!("C_OUT{}", k + 1), p, "OUT", "0");
        s.wire(&[(x, YO), c[0]]);
        s.wire(&[c[1], (x, YG)]);
        outs.push(x);
        ret.push(x);
        x += 192;
    }
    let rl = s.two(Sym::Res, (x - 16, YO + 64), Rot::R0, "R_LOAD", "{rload}", "OUT", "0");
    s.wire(&[(x, YO), rl[0]]);
    s.wire(&[rl[1], (x, YG)]);
    outs.push(x);
    ret.push(x);
    x += 192;
    if closed {
        let st = s.two(Sym::Current, (x, YO + 64), Rot::R0, "I_STEP", "PULSE(0 {istep} {tstep} 1u 1u {tstep})", "OUT", "0");
        s.wire(&[(x, YO), st[0]]);
        s.wire(&[st[1], (x, YG)]);
        outs.push(x);
        ret.push(x);
        x += 192;
    }
    s.rail(YO, &outs);
    x
}

/// The power stage from `x0`; returns the x after it.
fn stage_block(s: &mut Sheet, e: &Export, x0: i32, closed: bool, bus: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    let x_core = primary(s, e, x0, bus, pgnd);
    let mut out_ret = Vec::new();
    let x = secondary(s, e, x_core, closed, &mut out_ret);
    s.rail(YG, &out_ret);
    s.flag((out_ret[0], YG), "0");
    x
}

/// One gate drive: (instance, formula, gate-drive net, source net, gate resistor, gate net).
type Drive = (String, String, String, String, String, String);

/// The behavioural drivers: the main FETs from their pulse (QA or QB), the synchronous rectifiers off while the opposite pulse is on.
fn drivers(e: &Export) -> Vec<Drive> {
    let rn = ret(e).to_string();
    let any = sync(e);
    let on = |q: &str, vg: &str, td: &str| format!("V={{{vg}}}*(V({q},PGND)>0.5)*(delay(V({q},PGND),{{{td}}})>0.5)");
    let off = |q: &str, vg: &str, td: &str| format!("V={{{vg}}}*(V({q},PGND)<0.5)*(delay(V({q},PGND),{{{td}}})<0.5)");
    let main = |q: &str| if any { on(q, "vgs", "tdm") } else { format!("V={{vgs}}*V({q},PGND)") };
    let d = |inst: &str, f: String, name: &str, src: &str| -> Drive {
        (format!("B_DRV{inst}"), f, format!("GD_{name}"), src.to_string(), format!("R_G{inst}"), format!("G_{name}"))
    };
    let mut v = match e.variant {
        Variant::PushPull => vec![d("A", main("QA"), "A", &rn), d("B", main("QB"), "B", &rn)],
        Variant::HalfBridge => vec![d("H", main("QA"), "HI", "SW"), d("L", main("QB"), "LO", &rn)],
        Variant::FullBridge => vec![d("HA", main("QA"), "HA", "SWA"), d("LB", main("QA"), "LB", &rn), d("HB", main("QB"), "HB", "SWB"), d("LA", main("QB"), "LA", &rn)],
        // Phase shift (design/psfb_stage.md): leg B (lagging) follows the clock (PH), leg A (leading) toggles at the end of each power pulse (XA); the dead time
        // delays each turn-on.
        Variant::PhaseShifted => {
            let hi = |x: &str| format!("V={{vgs}}*(V({x},PGND)>0.5)*(delay(V({x},PGND),{{tdead}})>0.5)");
            let lo = |x: &str| format!("V={{vgs}}*(V({x},PGND)<0.5)*(delay(V({x},PGND),{{tdead}})<0.5)");
            vec![d("HA", hi("XA"), "HA", "SWA"), d("LA", lo("XA"), "LA", &rn), d("HB", hi("PH"), "HB", "SWB"), d("LB", lo("PH"), "LB", &rn)]
        }
    };
    if any {
        let (qa, qb) = ("QA", "QB");
        let r = |k: usize, q: &str, src: &str, v: &mut Vec<Drive>| v.push((format!("B_DRVR{k}"), off(q, "vgsr", "tdr"), format!("GD_R{k}"), src.to_string(), format!("R_GR{k}"), format!("G_R{k}")));
        match e.secondary {
            Secondary::CenterTap => {
                r(1, qb, "SA", &mut v);
                r(2, qa, "SB", &mut v);
            }
            Secondary::FullBridgeRect => {
                r(1, qb, "SA", &mut v);
                r(2, qa, "SB", &mut v);
                r(3, qa, "0", &mut v);
                r(4, qb, "0", &mut v);
            }
            Secondary::CurrentDoubler => {
                r(1, qa, "0", &mut v);
                r(2, qb, "0", &mut v);
            }
        }
    }
    v
}

/// Gate drive below the stage: the two pulse signals QA and QB (open loop: two pulse sources; closed loop: the controller's Q steered
/// by a phase signal) and one behavioural driver per FET on its own source.
fn driver_block(s: &mut Sheet, e: &Export, o: P, open: bool) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -96), ";GATE DRIVE (tab 4): the pulses QA and QB, behavioural drivers on the FETs' sources, gate resistors");
    if open {
        let len = "{duty*tsw+tdm-5n}";
        let a = s.part(Sym::Voltage, at(0, 0), Rot::R0, "V_QA", &format!("PULSE(0 1 0 5n 5n {len} {{tsw}})"), Some(LEFT_SRC), &[], &["QA", "PGND"]);
        s.stub(a[0], "QA", 64);
        s.wire(&[a[1], at(0, 128)]);
        s.stub(at(0, 128), "PGND", -64);
        let b = s.part(Sym::Voltage, at(0, 256), Rot::R0, "V_QB", &format!("PULSE(0 1 {{tsw/2}} 5n 5n {len} {{tsw}})"), Some(LEFT_SRC), &[], &["QB", "PGND"]);
        s.stub(b[0], "QB", 64);
        s.wire(&[b[1], at(0, 384)]);
        s.stub(at(0, 384), "PGND", -64);
    } else {
        // The phase: low for the first pulse of each period, high for the second; its edges are the clock's.
        let ph = s.part(Sym::Voltage, at(0, 0), Rot::R0, "V_PH", "PULSE(0 1 {tsw} 1n 1n {tsw-1n} {2*tsw})", Some(LEFT_SRC), &[], &["PH", "PGND"]);
        s.stub(ph[0], "PH", 64);
        s.wire(&[ph[1], at(0, 128)]);
        s.stub(at(0, 128), "PGND", -64);
        for (k, (name, net, f)) in [("B_QA", "QA", "V=V(Q,PGND)*(V(PH,PGND)<0.5)"), ("B_QB", "QB", "V=V(Q,PGND)*(V(PH,PGND)>0.5)")].into_iter().enumerate() {
            let y = 256 * (k as i32 + 1);
            let b = s.part(Sym::Bv, at(0, y), Rot::R0, name, f, Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &[net, "PGND"]);
            s.stub(b[0], net, 64);
            s.wire(&[b[1], at(0, y + 128)]);
            s.stub(at(0, y + 128), "PGND", -64);
        }
    }
    if e.variant == Variant::PhaseShifted {
        // PH (low in the first half period, high in the second) is the lagging leg's clock; XA = PH xor (a power pulse is on): the leading leg toggles
        // when the pulse ends. A glitch filter (hold for `tgl`) keeps the edges of PH and of the pulse from chattering the gate.
        let y = if open { 512 } else { 768 };
        if open {
            let ph = s.part(Sym::Voltage, at(0, y), Rot::R0, "V_PH", "PULSE(0 1 {tsw/2} 1n 1n {tsw/2-1n} {tsw})", Some(LEFT_SRC), &[], &["PH", "PGND"]);
            s.stub(ph[0], "PH", 64);
            s.wire(&[ph[1], at(0, y + 128)]);
            s.stub(at(0, y + 128), "PGND", -64);
        }
        let x = "abs((V(PH,PGND)>0.5)-((V(QA,PGND)+V(QB,PGND))>0.5))";
        let yx = y + if open { 256 } else { 0 };
        let b = s.part(Sym::Bv, at(0, yx), Rot::R0, "B_XA", &format!("V=max({x},delay({x},{{tgl}}))"), Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &["XA", "PGND"]);
        s.stub(b[0], "XA", 64);
        s.wire(&[b[1], at(0, yx + 128)]);
        s.stub(at(0, yx + 128), "PGND", -64);
    }
    for (k, (name, value, gd, src, rname, gate)) in drivers(e).into_iter().enumerate() {
        // Three per column, one under the other: the formulas are long.
        let (x, y) = ((if open { 320 } else { 704 }) + 960 * (k as i32 / 3), 256 * (k as i32 % 3));
        let b = s.part(Sym::Bv, at(x, y), Rot::R0, &name, &value, Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &[&gd, &src]);
        let r = s.two(Sym::Res, at(x + 176, y), Rot::R90, &rname, &num(e.rg), &gate, &gd);
        s.wire(&[b[0], r[1]]);
        s.stub(r[0], &gate, 64);
        s.wire(&[b[1], at(x, y + 160)]);
        s.stub(at(x, y + 160), &src, -64);
    }
}

fn params(e: &Export, closed: bool) -> Vec<String> {
    let rload = e.vout / (e.iout * e.load).max(1e-9);
    let td = |x: f64| num(x.max(1e-9));
    // The main FETs wait for the synchronous rectifiers' dead time; 0 without them.
    let tdm = if sync(e) { td(e.rect.dead) } else { "0".into() };
    // The controller's blocks read `tsw` as their clock period: closed loop, that is a half switching period (S7).
    let tsw = if closed { "{0.5/fsw}" } else { "{1/fsw}" };
    let mut v = vec![
        format!(".param fsw={} tsw={tsw} vin={} vout={} load={} vgs={}", num(e.fsw), num(e.vin), num(e.vout), num(e.load), num(e.vgs)),
        format!(".param vgsr={} tdm={} tdr={}", num(e.rect.vgs), tdm, td(e.rect.dead)),
        format!(".param tdead={} tgl=20n", td(e.dead_time)),
    ];
    if closed {
        let r = rload / (1.0 - e.step).max(0.05);
        v.push(format!(".param rload={} istep={} l_lisn={}", num(r), num(e.step * e.iout * e.load), num(crate::ltspice_ni::CLOSED_LISN)));
    } else {
        v.push(format!(".param rload={} duty={:.4}", num(rload), e.duty));
    }
    v
}

fn models(e: &Export) -> Vec<String> {
    let mut m = vec![vdmos_card("QMAIN", &e.fet, e.i_pk, e.vgs, e.rds_hot, e.v_off)];
    if e.clamp.is_some() {
        m.push(".model DCL D(Vfwd=0.7 Ron=0.05)".into());
    }
    let r = &e.rect;
    match r.kind {
        Kind::Sync => m.push(vdmos_card("QREC", &r.fet, e.i_l_pk, r.vgs, r.rds_hot, r.v_off)),
        Kind::Diode => m.push(format!(".model DREC D(Vfwd={} Ron={})", num(r.diode_vf), num(r.diode_rd.max(1e-3)))),
    }
    let sec = match e.secondary {
        Secondary::CenterTap => "L_S1 L_S2",
        _ => "L_S",
    };
    let pri = if e.variant == Variant::PushPull { "L_P1 L_P2" } else { "L_P" };
    m.push(format!("K1 {pri} {sec} 1"));
    if e.filter.l_cm > 0.0 {
        m.push("K2 L_CM1 L_CM2 1".to_string());
    }
    m
}

/// Longest output time constant R_load·C (s) at the slider load.
fn tau_out(e: &Export) -> f64 {
    e.vout / (e.iout * e.load).max(1e-9) * e.output.iter().map(|p| p.c * p.count as f64).sum::<f64>()
}

/// Start values: the output, the output inductor(s) (horizontal: against their pin order), the half bridge's mid-point, the clamps.
fn ic_values(e: &Export) -> Vec<String> {
    let mut ic = vec![format!("V(OUT)={}", num(e.vout)), format!("I(L1)={}", num(-e.i_l))];
    if doubler(e) {
        ic.push(format!("I(L2)={}", num(-e.i_l)));
    }
    if e.variant == Variant::HalfBridge {
        ic.push(format!("V(MID)={}", num(0.5 * e.vin)));
    }
    if let Some(c) = &e.clamp {
        ic.push(format!("V(CLA)={} V(CLB)={}", num(c.v_c), num(c.v_c)));
    }
    ic
}

fn draw_power(e: &Export, closed: bool) -> (Sheet, i32) {
    let mut s = Sheet::default();
    let (mut bus, mut pgnd) = (Vec::new(), Vec::new());
    let x0 = input_block(&mut s, &e.filter, &e.input, &mut bus, &mut pgnd, closed);
    stage_block(&mut s, e, x0, closed, &mut bus, &mut pgnd);
    s.rail(YB, &bus);
    s.rail(YG, &pgnd);
    (s, x0)
}

fn draw_open_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, false);
    driver_block(&mut s, e, (x0, YG + 288), true);
    let tsw = 1.0 / e.fsw;
    let tstop = tau_out(e).clamp(MIN_PERIODS * tsw, OPEN_MAX_PERIODS * tsw);
    let mut d = params(e, false);
    d.push(format!(".param tstop={} dtmax={}", num(tstop), num(open_dt_max(&e.fet, e.vgs, e.rg))));
    d.extend(models(e));
    d.push(format!(".ic {}", ic_values(e).join(" ")));
    d.push(".tran 0 {tstop} 0 {dtmax}".into());
    let texts = vec![
        directive(&d),
        comment(&[
            &format!("Open Power Designer: {} with {}, open loop (gates at a fixed duty cycle). Generated; edit the .param lines.", e.variant.name().to_lowercase(), e.secondary.name().to_lowercase()),
            &format!("Operating point: Vin {} V, load {} %, duty {:.1} % per switch (the app's sliders, losses fed back when that is on).", num(e.vin), num(e.load * 100.0), e.duty * 100.0),
            "Primary return = PGND, secondary return and chassis / earth = 0 (plot V(OUT), I(L_P*), I(L1), the switch node: see the help page; the LISNs tie PGND to 0 at DC).",
            "Conducted emissions: FFT of V(MEAS_P) and V(MEAS_N) (LISN 50 ohm) over the last periods.",
            "Models: LTspice generic elements from the app's values (design/bridge_ltspice.md); made-up or GUESS values stay so.",
            ";.lib <vendor FET / diode models>   (then set the FETs' or diodes' value to the model name)",
        ]),
    ];
    let y = s.bottom() + 160;
    put_texts(&mut s, (-560, y), &texts);
    s
}

/// Leading-edge blanking of the current comparator (s). The phase-shifted drive delays each turn-on by the dead time, so a hard turn-on's spike comes that much later: with the
/// plain blanking it tripped the comparator and ended the pulse at once, no inductor current means no ZVS, and the stage locked up with COMP at its ceiling (found 2026-11-06).
fn t_blank(e: &Export) -> f64 {
    crate::ltspice::T_BLANK + if e.variant == Variant::PhaseShifted { e.dead_time } else { 0.0 }
}

fn draw_closed_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, true);
    // The controller runs at the pulse rate: 2·f_sw, its duty limit per pulse is twice the per-switch limit; a current doubler's duty
    // is the unit's per full period, so its ramp comparison is halved (H1, H2).
    let mut c = e.ctl.clone();
    if doubler(e) {
        c.v_ramp *= 0.5;
    }
    let f_clk = 2.0 * e.fsw;
    let tsw = 1.0 / e.fsw;
    let fc = e.f_cross.unwrap_or(e.fsw / 10.0);
    let tset = (5.0 / fc).max(MIN_PERIODS * tsw);
    let fend = (4.0 * fc).min(e.fsw / 5.0);
    let fstart = (fc / 8.0).min(fend / 4.0);
    let pp0 = e.vout / 40.0;
    let fra = format!(
        "delay={} fstart={} fend={} oct=2 fcoarse={} nmax=2 pp0={} pp1={} f0={} f1={} tavgmin={} tsettle={} refnode=PGND",
        num(tset),
        num(fstart),
        num(fend),
        num(2.0 * fstart),
        num(pp0),
        num(pp0 / 4.0),
        num(fc / 4.0),
        num(2.0 * fc),
        num(100.0 * tsw),
        num(2.0 / fc)
    );
    driver_block(&mut s, e, (x0, YG + 288), false);
    let y1 = s.bottom() + 480;
    let iso = ("B_ISO", "OUTI", "V=V(OUT)", "; B_ISO: ideal isolator (S5)");
    feedback(&mut s, &c, Some(iso), (0, y1), fra);
    let d_max = format!("{:.4}", (2.0 * c.d_max).min(0.98));
    controller(&mut s, &c, f_clk, "V(CSN,PGND)", &d_max, t_blank(e), (1840, y1));
    let mut d = params(e, true);
    d.push(format!(".param step={} tset={} tstep={{tset}} tstop={{3*tset}}", num(e.step), num(tset)));
    d.extend(models(e));
    let mut ic = ic_values(e);
    ic.extend([format!("V(COMP)={}", num(e.comp0)), format!("V(FB)={}", num(c.v_ref))]);
    match c.amp {
        Amp::Gm => ic.push(format!("V(EAC)={}", num(e.comp0))),
        Amp::OpAmp => ic.extend([format!("V(EAO)={}", num(e.comp0)), format!("V(EAC)={}", num(e.comp0))]),
    }
    d.push(format!(".ic {}", ic.join(" ")));
    d.push(".tran 0 {tstop} {0.8*tset}".into());
    let texts = vec![
        directive(&d),
        comment(&[".fra"]),
        comment(&[
            &format!("Open Power Designer: {} with {}, closed loop ({}, {} error amplifier). Generated; edit the .param lines.", e.variant.name().to_lowercase(), e.secondary.name().to_lowercase(), c.mode.name().to_lowercase(), c.amp.name().to_lowercase()),
            &format!(
                "Operating point: Vin {} V, load {} % (the app's sliders); the output steps from {} % to {} % at tstep and back at 2*tstep.",
                num(e.vin),
                num(e.load * 100.0),
                num(e.load * (1.0 - e.step) * 100.0),
                num(e.load * 100.0)
            ),
            &format!("Loop gain (compare with tab 7, crossover {}): set step=0, make .tran a comment and .fra a directive (right-click the text), run.", e.f_cross.map_or("not found".into(), |f| format!("{}Hz", num(f)))),
            "Controller: behavioural, the tab 7 values, clocked at twice the switching frequency; its pulses go alternately to QA and QB; current mode compares a_cs x (sense + slope) with COMP after blanking, the sense on the common return.",
            "Primary return = PGND, secondary return and chassis / earth = 0. The LISN inductors are the parameter l_lisn (10n here: the standard's 50u against the input bank rings at its resonance); set l_lisn=50u for conducted emissions (FFT of V(MEAS_P), V(MEAS_N)).",
            ";.lib <vendor models>   (FETs, diodes, controller: replace the generic parts)",
        ]),
    ];
    let yt = s.bottom() + 192;
    put_texts(&mut s, (-560, yt), &texts);
    s
}

/// The open-loop schematic (.asc).
pub fn open_loop(e: &Export) -> String {
    draw_open_loop(e).finish()
}

/// The closed-loop schematic (.asc).
pub fn closed_loop(e: &Export) -> String {
    draw_closed_loop(e).finish()
}

/// Drawing faults of both schematics (empty when fine).
pub fn drawing_problems(e: &Export) -> Vec<String> {
    let open = draw_open_loop(e).problems().into_iter().map(|p| format!("open loop: {p}"));
    open.chain(draw_closed_loop(e).problems().into_iter().map(|p| format!("closed loop: {p}"))).collect()
}

/// A short HTML guide to the two files (what is in them, what to plot, the limits).
pub fn help_html(e: &Export, title: &str, open_file: &str, closed_file: &str) -> String {
    let mut h = String::new();
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let _ = write!(
        h,
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{t}: LTspice files</title><style>body{{font-family:sans-serif;font-size:13px;margin:24px;max-width:900px}}\
         td,th{{border:1px solid #ccc;padding:3px 7px;text-align:left}}table{{border-collapse:collapse}}code{{background:#f4f4f4}}</style></head><body>\
         <h1>{t}: LTspice files</h1><p>{} with {}, made at the app's operating point: Vin {} V, load {} %, duty {:.1} % per switch.</p>",
        esc(e.variant.name()),
        esc(&e.secondary.name().to_lowercase()),
        num(e.vin),
        num(e.load * 100.0),
        e.duty * 100.0,
        t = esc(title)
    );
    let rows = [
        ("Open loop", open_file, "two gate pulses at the app's duty cycle, half a period apart; .tran"),
        ("Closed loop", closed_file, "behavioural PWM at twice the switching frequency steered to the two pulses (tab 7 mode), the tab 7 error amplifier and network behind an ideal isolator, FRA for the loop gain, a load step; .tran (or .fra)"),
    ];
    h.push_str("<table><tr><th>File</th><th>Name</th><th>Contents</th></tr>");
    for (a, b, c) in rows {
        let _ = write!(h, "<tr><td>{a}</td><td><code>{}</code></td><td>{c}</td></tr>", esc(b));
    }
    h.push_str("</table><h2>Parts and values</h2><ul>");
    let halves = |n: u32| if n > 1 { " (each half)" } else { "" };
    let (hp, hs) = (e.variant.primary_halves(), e.secondary.halves());
    let rect = match e.rect.kind {
        Kind::Sync => format!("synchronous rectifiers M_R1.. : VDMOS fitted to {}, driven off while the opposite pulse is on, turning on {} after it ends", esc(&e.rect.fet.name), num(e.rect.dead)),
        Kind::Diode => format!("rectifier diodes D_R1..: Vfwd {} V, Ron {}", num(e.rect.diode_vf), num(e.rect.diode_rd)),
    };
    let mut items = vec![
        format!(
            "Transformer: primary {} = Lm = {} (Rser {}){}, secondary {} = Lm/n² = {} (Rser {}){}, all coupled with K = 1{}.",
            if hp > 1 { "L_P1, L_P2" } else { "L_P" },
            num(e.lm),
            num(e.r_pri),
            halves(hp),
            if hs > 1 { "L_S1, L_S2" } else { "L_S" },
            num(e.lm / (e.n * e.n)),
            num(e.r_sec),
            halves(hs),
            e.r_core_x.map_or(String::new(), |r| format!("; core loss as R_CORE_T = {} across the first primary winding", num(r)))
        ),
        format!(
            "Main FETs ({}): VDMOS fitted to {} (tab 4), gate resistor {}; each on its own source, driven from QA or QB.",
            match e.variant {
                Variant::PushPull => "M_A, M_B",
                Variant::HalfBridge => "M_HI, M_LO",
                Variant::FullBridge | Variant::PhaseShifted => "M_HA, M_LA, M_HB, M_LB",
            },
            esc(&e.fet.name),
            num(e.rg)
        ),
        format!("Secondary: {}; {}.", e.secondary.name().to_lowercase(), rect),
        format!("Output inductor{} L1{} = {} with Rser {}{}.", if doubler(e) { "s" } else { "" }, if doubler(e) { ", L2" } else { "" }, num(e.l), num(e.l_r), e.r_core.map_or(String::new(), |r| format!(", core loss as R_CORE = {} across each", num(r)))),
        format!("Input filter and LISNs as tab 8 ({}); input, output and mid banks as tab 5 (C × count, ESR / count, ESL / count).", e.filter.standard.name()),
        "Plot V(OUT), I(L_P) or I(L_P1) and I(L_P2), I(L1), the drain or switch node (V(DA,PGND), V(SW,PGND), V(SWA,PGND)); conducted emissions: FFT of V(MEAS_P) and V(MEAS_N).".to_string(),
        "Closed loop: COMP, FB, Q (the controller's pulse train), QA, QB, PH, OUTI; the load step is I_STEP. Loop gain: step=0, .tran as a comment, .fra as a directive.".to_string(),
    ];
    match e.variant {
        Variant::PushPull => {
            let lk = e.clamp.as_ref().map_or(String::new(), |c| format!("; RCD clamp across each switch (D_CL, C_CL, R_CL): holds the drain at about {} V and takes {} per clamp", num(c.v_c), num(c.p)));
            items.push(format!("Leakage inductance in series with each primary half: L_LK1, L_LK2 = {} (tab 2){}.", num(e.l_leak), lk));
        }
        Variant::HalfBridge => items.push("Split capacitors C_SP1 (BUS to MID) and C_SP2 (MID to the return): tab 5's mid bank, one each.".into()),
        Variant::PhaseShifted => items.push(format!("Phase-shifted full bridge: lagging leg (HB, LB) follows the clock PH, leading leg (HA, LA) toggles when each power pulse ends (XA); series inductance L_LK = {} between the leg A node and the primary; dead time tdead = {} delays each turn-on. The diode or synchronous rectifiers and the control are as the hard-switched bridge.", num(e.l_leak), num(e.dead_time))),
        Variant::FullBridge => items.push(if e.mid.is_empty() { "No blocking capacitor (tab 2): the pulse mismatch's DC bias flows in the primary loop.".into() } else { "Blocking capacitor C_BLK in series with the primary: tab 5's mid bank.".into() }),
    }
    for i in items {
        let _ = write!(h, "<li>{i}</li>");
    }
    h.push_str("</ul><h2>Limits</h2><ul><li>No leakage inductance except the push-pull's (S2): no turn-off spike on the bridges beyond the body-diode clamp, no leakage commutation loss of duty.</li>\
        <li>The push-pull's drain capacitance is the FET model's; tab 2 uses its own node capacitance for the spike (S3).</li>\
        <li>Synchronous rectifiers switched in step with the PWM pulses (no diode emulation, no self-driven gates).</li>\
        <li>The output reaches the controller through an ideal isolator: no optocoupler gain or pole (S5).</li>\
        <li>The common return carries the sense resistor in both pulses; the half bridge's lower split capacitor returns through it too (S6).</li>\
        <li>Swinging inductance (powder cores, parts): one fixed value, the one the stage runs at at Vin min, full load.</li>\
        <li>Behavioural controller and amplifier: no internal poles or delays beyond the blanking.</li></ul></body></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{operate, suggest_l, Spec};
    use crate::bridge_capacitors as bc;
    use crate::bridge_control as bctl;
    use crate::bridge_switching as bsw;
    use crate::ni_control::Mode;

    pub(crate) fn export(variant: Variant, secondary: Secondary, kind: Kind, mode: Mode, amp: Amp) -> Export {
        let mut s = Spec::starter(variant, secondary);
        s.c_block = (variant == Variant::FullBridge).then_some(1e-6);
        let l = suggest_l(&s);
        let vin = 48.0;
        let p = operate(&s, l, vin, 1.0);
        let caps = bc::Build::new(&s, l);
        let sw = bsw::Build::new(&s);
        let r = bsw::evaluate(&s, &sw, &p);
        let mut ctl = Build { mode, amp, ..bctl::starting(&s, variant.default_dmax()) };
        bctl::suggest(&s, l, &ctl, &caps.output.parts, 0.03).apply(&mut ctl);
        let rect = Rect {
            kind,
            diode_vf: 0.5,
            diode_rd: 0.01,
            fet: sw.rectifier.sync.fet.clone(),
            rds_hot: 0.01,
            vgs: 10.0,
            dead: 50e-9,
            v_off: p.v_rectifier,
        };
        let du = p.out.duty;
        Export {
            variant,
            secondary,
            fsw: s.fsw,
            vin,
            vout: s.vout,
            iout: s.iout,
            load: 1.0,
            duty: p.duty,
            n: s.n,
            lm: s.lm,
            r_pri: 0.02,
            r_sec: 0.002,
            r_core_x: Some(10e3),
            l_leak: if variant == Variant::PushPull { s.l_leak } else { 0.0 },
            i_pk: p.switch.max,
            v_off: p.v_switch,
            i_mag: p.i_mag,
            l,
            l_r: 0.005,
            r_core: Some(20e3),
            i_l: p.out.inductor.avg,
            i_l_pk: p.out.inductor.max,
            filter: ni_emi::Build { l_dm: 100e-6, l_cm: 1e-3, cy: 4.7e-9, rd: 5.0, cd: 18.8e-6, ..ni_emi::Build::default() },
            input: caps.input.parts.clone(),
            output: caps.output.parts.clone(),
            mid: if bc::has_mid(&s) { caps.mid.parts.clone() } else { Vec::new() },
            fet: sw.fet.clone(),
            rds_hot: 0.045,
            vgs: 10.0,
            rg: 5.0,
            clamp: (r.v_clamp > 0.0).then(|| Clamp { v_c: r.v_clamp, p: r.p_clamp }),
            rect,
            comp0: comp_at(&ctl, p.switch.max, p.t_on, du),
            f_cross: bctl::analyse(&s, l, &ctl, &caps.output.parts, 0.03, vin, 1.0, nctl::CHECK_POINTS).2.fc,
            step: 0.5,
            dead_time: s.dead_time,
            ctl,
        }
    }

    use crate::ni_control::Build;

    pub(crate) fn all() -> Vec<Export> {
        let mut v = Vec::new();
        for variant in Variant::ALL {
            for secondary in Secondary::ALL {
                for kind in [Kind::Diode, Kind::Sync] {
                    for mode in Mode::ALL {
                        v.push(export(variant, secondary, kind, mode, Amp::Gm));
                    }
                }
            }
        }
        v
    }

    fn tag(e: &Export) -> String {
        format!("{:?} {:?} {:?} {:?}", e.variant, e.secondary, e.rect.kind, e.ctl.mode)
    }

    /// Nodes named in V(...) (formulas, .ic) that carry no label on the sheet: LTspice would not know them.
    fn unnamed_nodes(asc: &str) -> Vec<String> {
        let labels = crate::ltspice::net_pins(asc);
        let mut out = Vec::new();
        for (i, _) in asc.match_indices("V(") {
            let rest = &asc[i + 2..];
            let Some(end) = rest.find(')') else { continue };
            for name in rest[..end].split(',') {
                let name = name.trim();
                if !name.is_empty() && name != "0" && !labels.contains_key(name) && !out.iter().any(|x: &String| x == name) {
                    out.push(name.to_string());
                }
            }
        }
        out
    }

    #[test]
    fn every_pairing_is_connected() {
        for e in all() {
            let t = tag(&e);
            let p = drawing_problems(&e);
            assert!(p.is_empty(), "{t}: {p:#?}");
            let (o, c) = (open_loop(&e), closed_loop(&e));
            assert!(o.starts_with("Version 4") && c.contains("SYMBOL fra") && c.contains("B_ISO"), "{t}");
            assert!(!o.contains('\r') && !c.lines().any(|l| l.starts_with("TEXT") && l.contains('\n')));
            assert_eq!(c.contains("L_P1"), e.variant == Variant::PushPull, "{t}");
            assert_eq!(c.contains("D_CL1"), e.clamp.is_some(), "{t}");
            assert_eq!(c.contains("C_SP1"), e.variant == Variant::HalfBridge, "{t}");
            assert_eq!(c.contains("C_BLK"), e.variant == Variant::FullBridge && !e.mid.is_empty(), "{t}");
            assert_eq!(c.contains("M_LB"), e.variant == Variant::FullBridge, "{t}");
            assert_eq!(c.contains("L_S1"), e.secondary == Secondary::CenterTap, "{t}");
            assert_eq!(c.contains("InstName L2
"), e.secondary == Secondary::CurrentDoubler, "{t}");
            assert_eq!(c.contains("M_R1"), e.rect.kind == Kind::Sync, "{t}");
            assert_eq!(c.contains("M_R4"), e.rect.kind == Kind::Sync && e.secondary == Secondary::FullBridgeRect, "{t}");
            assert_eq!(c.contains("R_S"), e.ctl.mode == nctl::Mode::PeakCurrent, "{t}");
            // The blanking outlasts the phase-shifted drive's dead time, or a hard turn-on's spike ends the pulse (lock-up found 2026-11-06).
            assert!(t_blank(&e) >= crate::ltspice::T_BLANK + if e.variant == Variant::PhaseShifted { e.dead_time } else { 0.0 }, "{t}");
            if e.ctl.mode == nctl::Mode::PeakCurrent {
                assert!(c.contains(&format!("(V(SAW,PGND)>{:.4})", t_blank(&e) * 2.0 * e.fsw)), "{t}");
            }
            for asc in [&o, &c] {
                let missing = unnamed_nodes(asc);
                assert!(missing.is_empty(), "{t}: V() of unlabelled nodes {missing:?}");
            }
        }
    }

    #[test]
    fn partial_filters_are_connected() {
        for (l_dm, l_cm, cy) in [(0.0, 0.0, 0.0), (0.0, 0.0, 4.7e-9), (0.0, 1e-3, 4.7e-9), (100e-6, 0.0, 4.7e-9)] {
            let mut e = all().remove(0);
            e.filter.l_dm = l_dm;
            e.filter.l_cm = l_cm;
            e.filter.cy = cy;
            let p = drawing_problems(&e);
            assert!(p.is_empty(), "l_dm {l_dm} l_cm {l_cm} cy {cy}: {p:#?}");
        }
    }

    /// No core loss, no leakage, no blocking capacitor, no clamp still draw a connected schematic.
    #[test]
    fn bare_stages_are_connected() {
        for mut e in all() {
            e.r_core_x = None;
            e.r_core = None;
            e.l_leak = 0.0;
            e.clamp = None;
            e.mid.clear();
            if e.variant == Variant::HalfBridge {
                continue;
            }
            let p = drawing_problems(&e);
            assert!(p.is_empty(), "{}: {p:#?}", tag(&e));
        }
    }

    /// Text on every pairing's drawings reads clearly (no label on another, as the other exports).
    #[test]
    fn every_pairing_reads_clearly() {
        let mut bad = std::collections::BTreeSet::new();
        for e in all() {
            for (name, asc) in [("open", open_loop(&e)), ("closed", closed_loop(&e))] {
                for p in crate::ltspice::text_overlaps(&asc) {
                    bad.insert(format!("{} {name}: {p}", tag(&e)));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.into_iter().collect::<Vec<_>>().join("\n"));
    }

    /// With OPD_LTSPICE=<LTspice.exe>: LTspice turns the files of every pairing (gm amplifier) into netlists.
    #[test]
    #[ignore]
    fn ltspice_netlists() {
        let mut files = Vec::new();
        for e in all() {
            let base = format!("br_{:?}_{:?}_{:?}_{:?}", e.variant, e.secondary, e.rect.kind, e.ctl.mode);
            files.push((format!("{base}_open"), open_loop(&e)));
            files.push((format!("{base}_closed"), closed_loop(&e)));
        }
        crate::ltspice::netlist_files("bridge", files);
    }

    /// OPD_ASC_DIR=<dir>: write the files of every pairing (gm amplifier) for a look in LTspice.
    #[test]
    fn write_some_pairings() {
        let Ok(dir) = std::env::var("OPD_ASC_DIR") else { return };
        for e in all() {
            let base = std::path::Path::new(&dir).join(format!("br_{:?}_{:?}_{:?}_{:?}", e.variant, e.secondary, e.rect.kind, e.ctl.mode));
            std::fs::write(base.with_extension("open.asc"), open_loop(&e)).unwrap();
            std::fs::write(base.with_extension("closed.asc"), closed_loop(&e)).unwrap();
        }
    }
}
