// SPDX-License-Identifier: GPL-3.0-or-later
//! LTspice export of the LLC family (slice 9, tab 9): an open-loop and a closed-loop schematic (.asc) of the half-bridge or full-bridge LLC with a centre-tapped or full-bridge rectifier, with the parts of tabs 2-8, in the
//! textbook style of the other exports (sheet, symbols and drawing check of `ltspice.rs`; the input side and feedback of `ltspice_ni.rs`). Design note `design/llc_ltspice.md` (assumptions Z1-Z8).
//!
//! - Input: as the other families' (DC source, LISNs, the tab 8 filter, the tab 5 input bank, BUS and PGND).
//! - Primary: one or two legs, the resonant inductance Lr (the leakage and the separate inductor together, with the inductor's resistance), the resonant capacitor, the primary Lm with its resistance, the core loss as a resistor across it.
//! - Secondary: centre tap or full-bridge rectifier, K = 1 (Lr holds the leakage); a synchronous rectifier is drawn as an ideal diode with the FET's channel resistance.
//! - Open loop: two gate pulses at the operating frequency, half a period apart less the dead time. Closed loop: a behavioural oscillator, its frequency falling with COMP, behind the tab 7 error amplifier and network with an ideal isolator; FRA, a load step.

use std::fmt::Write as _;

use crate::capacitors::CapPart;
use crate::llc::{Secondary, Variant};
use crate::ltspice::{comment, directive, num, put_texts, vdmos_card, Rot, Sheet, Sym, LEFT, LEFT_SRC, P};
use crate::ltspice_ni::{feedback_range, input_block};
use crate::ni_control::{self as nctl, Amp};
use crate::ni_emi;
use crate::rectifier::Kind;
use crate::switching::Fet;

/// Everything the two schematics need, in the app's values at the sliders' operating point.
#[derive(Debug, Clone)]
pub struct Export {
    pub variant: Variant,
    pub secondary: Secondary,
    /// Operating frequency at the point (Hz), and the frequency range the controller is limited to.
    pub fs: f64,
    pub f_min: f64,
    pub f_max: f64,
    pub vin: f64,
    pub vout: f64,
    pub iout: f64,
    pub load: f64,
    /// Turns ratio N1/N2, the tank (SI), the transformer's magnetising inductance.
    pub n: f64,
    pub lr: f64,
    pub lm: f64,
    /// Series resistance of Lr (the separate inductor's copper), winding resistances of the primary and of one secondary winding or half (Ω), the core losses as a resistor across the primary (`None`: none).
    pub r_lr: f64,
    pub r_pri: f64,
    pub r_sec: f64,
    pub r_core_x: Option<f64>,
    /// Peak resonant current and off-state voltage of the main FETs.
    pub i_pk: f64,
    pub v_off: f64,
    pub dead_time: f64,
    /// Effective Coss of one switch with its strays (F): the node capacitance beyond the FET model's is added.
    pub c_eq: f64,
    pub filter: ni_emi::Build,
    pub input: Vec<CapPart>,
    pub output: Vec<CapPart>,
    pub cr: Vec<CapPart>,
    pub fet: Fet,
    pub rds_hot: f64,
    pub vgs: f64,
    pub rg: f64,
    /// The rectifier: kind, forward drop and resistance of the part as drawn.
    pub rect_kind: Kind,
    pub rect_vf: f64,
    pub rect_r: f64,
    pub ctl: nctl::Build,
    /// Oscillator gain (Hz/V), the tab 7 crossover (Hz), the load step (fraction of the slider load).
    pub k_vco: f64,
    pub f_cross: Option<f64>,
    pub step: f64,
}

/// COMP at the operating point in the closed-loop schematic (V): the oscillator is centred there. Any value in the amplifier's range would do.
pub const COMP0: f64 = 1.0;

const MIN_PERIODS: f64 = 400.0;
const OPEN_MAX_PERIODS: f64 = 2000.0;
/// Time step limit (s): the tank's own numbers depend on it (`design/llc_losses.md`).
const DT_MAX: f64 = 5e-9;
/// Rails (BUS, PGND / the secondary return) and the top row.
const YB: i32 = -112;
const YG: i32 = 528;
const YO: i32 = 32;

/// A bank's parts as one capacitor: total C, parallel ESR and ESL (a floor only against a zero ESR or ESL).
fn one_part(parts: &[CapPart], name: &str, default_c: f64) -> CapPart {
    let n = |p: &CapPart| p.count.max(1) as f64;
    let c: f64 = parts.iter().map(|p| p.c * n(p)).sum();
    let par = |f: fn(&CapPart) -> f64| 1.0 / parts.iter().map(|p| n(p) / f(p).max(1e-15)).sum::<f64>().max(1e-30);
    CapPart { name: name.into(), count: 1, c: if c > 0.0 { c } else { default_c }, esr: par(|p| p.esr), esr_lf: 0.0, esl: par(|p| p.esl), bias: Default::default(), i_rms_max: 0.0 }
}

/// A vertical winding with its top pin at `(x, y)`, pin 1 on top; 80 tall.
#[allow(clippy::too_many_arguments)]
fn winding(s: &mut Sheet, x: i32, y: i32, inst: &str, l: f64, r: f64, nets: [&str; 2], win: Option<&[&str]>) -> Vec<P> {
    let line = format!("Rser={}", num(r.max(1e-6)));
    s.part(Sym::Ind2, (x - 16, y - 16), Rot::R0, inst, &num(l), win, &[("SpiceLine", line)], &nets)
}

/// A bridge leg at column `x` with its switch node at row `y_sw`, the low source at row `y_sw + 112`.
fn leg(s: &mut Sheet, x: i32, y_sw: i32, insts: [&str; 2], gates: [&str; 2], node: &str) {
    let hi = s.part(Sym::Nmos, (x - 48, y_sw - 112), Rot::R0, insts[0], "QMAIN", None, &[], &["BUS", gates[0], node]);
    let lo = s.part(Sym::Nmos, (x - 48, y_sw + 16), Rot::R0, insts[1], "QMAIN", None, &[], &[node, gates[1], "PGND"]);
    s.wire(&[(x, YB), hi[0]]);
    s.wire(&[hi[2], (x, y_sw), lo[0]]);
    s.stub(hi[1], gates[0], -48);
    s.stub(lo[1], gates[1], -48);
}

/// The node's capacitance to the return and to chassis below the rail: what C_eq has beyond the FET model's own Coss (two of them swing), and tab 8's C_par.
fn node_caps(s: &mut Sheet, e: &Export, x: i32, node: &str, inst: &str) {
    let extra = 2.0 * (e.c_eq - e.fet.coss);
    if extra > 0.0 {
        let c = s.two(Sym::Cap, (x + 96, YG + 64), Rot::R0, &format!("C_ND{inst}"), &num(extra), node, "PGND");
        s.stub(c[0], node, -48);
        s.flag(c[1], "PGND");
    }
    if e.filter.c_par > 0.0 {
        let c = s.two(Sym::Cap, (x + 256, YG + 64), Rot::R0, &format!("C_PAR{inst}"), &num(e.filter.c_par), node, "0");
        s.stub(c[0], node, -48);
        s.flag(c[1], "0");
    }
}

/// The primary from `x0` (input bank on its left): returns the x of the transformer core.
fn primary(s: &mut Sheet, e: &Export, x0: i32, bus: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    s.text((x0 - 32, YB - 96), &format!(";POWER STAGE: {} with {} (tabs 2-5); Lr holds the transformer's leakage, the transformer as coupled inductors, K = 1", e.variant.name().to_lowercase(), e.secondary.name().to_lowercase()));
    let xl = x0 + 192;
    let (node, row_gates, insts) = match e.variant {
        Variant::Half => ("SW", ["G_HI", "G_LO"], ["M_HI", "M_LO"]),
        Variant::Full => ("SWA", ["G_HA", "G_LA"], ["M_HA", "M_LA"]),
    };
    leg(s, xl, 32, insts, row_gates, node);
    bus.push(xl);
    s.stub((xl, 32), node, -48);
    s.wire(&[(xl, 144), (xl, YG)]);
    pgnd.push(xl);
    node_caps(s, e, xl, node, "A");
    // Lr along the top row, then Cr, then the primary.
    let line = format!("Rser={}", num(e.r_lr.max(1e-4)));
    let lr = s.part(Sym::Ind2, (xl + 128, 16), Rot::R90, "L_R", &num(e.lr), None, &[("SpiceLine", line)], &["X1", node]);
    s.wire(&[(xl, 32), lr[1]]);
    let cr = one_part(&e.cr, "Cr", 10e-9);
    let n = cr.count.max(1) as f64;
    let c_line = format!("Rser={} Lser={}", num(cr.esr / n), num(cr.esl / n));
    let x_cr = xl + 416;
    let c = s.part(Sym::Cap, (x_cr, 16), Rot::R90, "C_R", &num(cr.c * n), None, &[("SpiceLine", c_line)], &["PR", "X1"]);
    s.wire(&[lr[0], c[1]]);
    s.flag((xl + 256, 32), "X1");
    let xw = x_cr + 288;
    let (ret, x_core) = match e.variant {
        Variant::Half => ("PGND", xw + 128),
        Variant::Full => ("SWB", xw + 352),
    };
    let lp = winding(s, xw, YO, "L_P", e.lm, e.r_pri, ["PR", ret], None);
    s.wire(&[c[0], (xw - 80, 32), lp[0]]);
    s.flag((xw - 144, 32), "PR");
    if let Some(r) = e.r_core_x {
        let rc = s.part(Sym::Res, (xw - 96, YO - 16), Rot::R0, "R_CORE_T", &num(r), Some(LEFT), &[], &["PR", ret]);
        s.wire(&[(xw - 80, lp[0].1), rc[0]]);
        s.wire(&[lp[1], (xw - 80, lp[1].1), rc[1]]);
    }
    match e.variant {
        Variant::Half => {
            s.wire(&[lp[1], (xw, YG)]);
            pgnd.push(xw);
        }
        Variant::Full => {
            let xb = xw + 224;
            leg(s, xb, 112, ["M_HB", "M_LB"], ["G_HB", "G_LB"], "SWB");
            bus.push(xb);
            s.wire(&[lp[1], (xb - 48, 112), (xb, 112)]);
            s.flag((xb - 48, 112), "SWB");
            s.wire(&[(xb, 224), (xb, YG)]);
            pgnd.push(xb);
            node_caps(s, e, xl + 448, "SWB", "B");
        }
    }
    x_core
}

/// The secondary from `x_core`: the core, the windings, the rectifiers, the output bank, the load and (closed loop) the load step. Returns the x after it.
fn secondary(s: &mut Sheet, e: &Export, x_core: i32, closed: bool, out_ret: &mut Vec<i32>) -> i32 {
    for dx in [0, 16] {
        s.line((x_core + dx, YO), (x_core + dx, 192));
    }
    let xs = x_core + 224;
    let x_out = xs + 320;
    let l_w = e.lm / (e.n * e.n);
    let rect_row = |s: &mut Sheet, row: i32, wpin: P, net: &str, k: usize| {
        let dd = s.two(Sym::Diode, (xs + 96, row + 16), Rot::R270, &format!("D_R{k}"), "DREC", net, "OUT");
        s.wire(&[wpin, (xs + 48, row), dd[0]]);
        s.flag((xs + 48, row), net);
        s.wire(&[dd[1], (x_out, row)]);
    };
    match e.secondary {
        Secondary::CenterTap => {
            let s1 = winding(s, xs, YO, "L_S1", l_w, e.r_sec, ["SA", "0"], Some(LEFT));
            let s2 = winding(s, xs, YO + 80, "L_S2", l_w, e.r_sec, ["0", "SB"], Some(LEFT));
            s.wire(&[s1[1], (xs - 144, YO + 80), (xs - 144, YG)]);
            out_ret.push(xs - 144);
            rect_row(s, YO, s1[0], "SA", 1);
            rect_row(s, YO + 160, s2[1], "SB", 2);
        }
        Secondary::FullBridgeRect => {
            let ls = winding(s, xs, YO, "L_S", l_w, e.r_sec, ["SA", "SB"], Some(LEFT));
            s.wire(&[ls[1], (xs, YO + 160)]);
            rect_row(s, YO, ls[0], "SA", 1);
            rect_row(s, YO + 160, (xs, YO + 160), "SB", 2);
            // The return devices: from the secondary return up to SA and SB.
            for (k, (x, net)) in [(xs + 128, "SA"), (xs + 256, "SB")].into_iter().enumerate() {
                let d = s.two(Sym::Diode, (x + 16, YG), Rot::R180, &format!("D_R{}", k + 3), "DREC", "0", net);
                s.wire(&[d[0], (x, YG)]);
                s.stub(d[1], net, -48);
                out_ret.push(x);
            }
        }
    }
    s.wire(&[(x_out, YO + 160), (x_out, YO)]);
    s.flag((x_out, YO), "OUT");
    let mut x = x_out + 128;
    let mut outs = vec![x_out];
    for (k, p) in e.output.iter().enumerate() {
        let c = s.bank((x - 16, YO + 64), &format!("C_OUT{}", k + 1), p, "OUT", "0");
        s.wire(&[(x, YO), c[0]]);
        s.wire(&[c[1], (x, YG)]);
        outs.push(x);
        out_ret.push(x);
        x += 192;
    }
    let rl = s.two(Sym::Res, (x - 16, YO + 64), Rot::R0, "R_LOAD", "{rload}", "OUT", "0");
    s.wire(&[(x, YO), rl[0]]);
    s.wire(&[rl[1], (x, YG)]);
    outs.push(x);
    out_ret.push(x);
    x += 192;
    if closed {
        let st = s.two(Sym::Current, (x, YO + 64), Rot::R0, "I_STEP", "PULSE(0 {istep} {tstep} 1u 1u {tstep})", "OUT", "0");
        s.wire(&[(x, YO), st[0]]);
        s.wire(&[st[1], (x, YG)]);
        outs.push(x);
        out_ret.push(x);
        x += 192;
    }
    s.rail(YO, &outs);
    x
}

/// Gate drive below the stage: the pulse signals QA and QB and one behavioural driver per FET on its own source.
fn driver_block(s: &mut Sheet, e: &Export, o: P, open: bool) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -96), ";GATE DRIVE (tab 4): the pulses QA and QB with the dead time between them, behavioural drivers on the FETs' sources, gate resistors");
    let win: &[&str] = &["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"];
    if open {
        let len = "{tsw/2-tdead-5n}";
        for (k, (name, net, start)) in [("V_QA", "QA", "0"), ("V_QB", "QB", "{tsw/2}")].into_iter().enumerate() {
            let y = 256 * k as i32;
            let a = s.part(Sym::Voltage, at(0, y), Rot::R0, name, &format!("PULSE(0 1 {start} 5n 5n {len} {{tsw}})"), Some(LEFT_SRC), &[], &[net, "PGND"]);
            s.stub(a[0], net, 64);
            s.wire(&[a[1], at(0, y + 128)]);
            s.stub(at(0, y + 128), "PGND", -64);
        }
    } else {
        // The oscillator: the sawtooth's rate is the frequency; COMP falling (the output high) raises it. Each pulse leaves half the dead time at each end.
        for (k, (name, net, f)) in [
            ("B_SAW", "SAW", "V=idtmod(limit({fop}+{kvco}*({comp0}-V(COMP,PGND)),{fmin},{fmax}),0,1)"),
            ("B_QA", "QA", "V=(V(SAW,PGND)>{dd})*(V(SAW,PGND)<0.5-{dd})"),
            ("B_QB", "QB", "V=(V(SAW,PGND)>0.5+{dd})*(V(SAW,PGND)<1-{dd})"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 256 * k as i32;
            let b = s.part(Sym::Bv, at(0, y), Rot::R0, name, f, Some(win), &[], &[net, "PGND"]);
            s.stub(b[0], net, 64);
            s.wire(&[b[1], at(0, y + 128)]);
            s.stub(at(0, y + 128), "PGND", -64);
        }
    }
    let list: Vec<(&str, &str, &str, &str)> = match e.variant {
        Variant::Half => vec![("H", "QA", "HI", "SW"), ("L", "QB", "LO", "PGND")],
        Variant::Full => vec![("HA", "QA", "HA", "SWA"), ("LB", "QA", "LB", "PGND"), ("HB", "QB", "HB", "SWB"), ("LA", "QB", "LA", "PGND")],
    };
    for (k, (inst, q, name, src)) in list.into_iter().enumerate() {
        let (x, y) = ((if open { 480 } else { 1216 }) + 640 * (k as i32 / 3), 256 * (k as i32 % 3));
        let (gd, gate) = (format!("GD_{name}"), format!("G_{name}"));
        let b = s.part(Sym::Bv, at(x, y), Rot::R0, &format!("B_DRV{inst}"), &format!("V={{vgs}}*V({q},PGND)"), Some(win), &[], &[&gd, src]);
        let r = s.two(Sym::Res, at(x + 176, y), Rot::R90, &format!("R_G{inst}"), &num(e.rg), &gate, &gd);
        s.wire(&[b[0], r[1]]);
        s.stub(r[0], &gate, 64);
        s.wire(&[b[1], at(x, y + 160)]);
        s.stub(at(x, y + 160), src, -64);
    }
}

fn params(e: &Export, closed: bool) -> Vec<String> {
    let rload = e.vout / (e.iout * e.load).max(1e-9);
    let mut v = vec![
        format!(".param fop={} tsw={{1/fop}} vin={} vout={} load={} vgs={} tdead={}", num(e.fs), num(e.vin), num(e.vout), num(e.load), num(e.vgs), num(e.dead_time.max(1e-9))),
    ];
    if closed {
        let r = rload / (1.0 - e.step).max(0.05);
        v.push(format!(".param rload={} istep={} l_lisn={}", num(r), num(e.step * e.iout * e.load), num(crate::ltspice_ni::CLOSED_LISN)));
        v.push(format!(".param kvco={} comp0={} fmin={} fmax={} dd={{tdead*fop/2}}", num(e.k_vco), num(COMP0), num(e.f_min), num(e.f_max)));
    } else {
        v.push(format!(".param rload={}", num(rload)));
    }
    v
}

fn models(e: &Export) -> Vec<String> {
    let mut m = vec![vdmos_card("QMAIN", &e.fet, e.i_pk, e.vgs, e.rds_hot, e.v_off)];
    m.push(format!(".model DREC D(Vfwd={} Ron={})", num(e.rect_vf), num(e.rect_r.max(1e-3))));
    let sec = if e.secondary == Secondary::CenterTap { "L_S1 L_S2" } else { "L_S" };
    m.push(format!("K1 L_P {sec} 1"));
    if e.filter.l_cm > 0.0 {
        m.push("K2 L_CM1 L_CM2 1".to_string());
    }
    m
}

/// Start values: the output, and the tank's nodes at their mean. Half bridge: the primary's far end is the return, so Cr holds Vin/2. Full bridge: the whole tank floats at Vin/2 and Cr holds nothing.
fn ic_values(e: &Export) -> Vec<String> {
    let mut ic = vec![format!("V(OUT)={}", num(e.vout))];
    let mid = num(0.5 * e.vin);
    match e.variant {
        Variant::Half => ic.extend(["V(PR)=0".to_string(), format!("V(X1)={mid}")]),
        Variant::Full => ic.extend([format!("V(PR)={mid}"), format!("V(X1)={mid}"), format!("V(SWA)={mid}"), format!("V(SWB)={mid}")]),
    }
    ic
}

fn draw_power(e: &Export, closed: bool) -> (Sheet, i32) {
    let mut s = Sheet::default();
    let (mut bus, mut pgnd) = (Vec::new(), Vec::new());
    let x0 = input_block(&mut s, &e.filter, &e.input, &mut bus, &mut pgnd, closed);
    let x_core = primary(&mut s, e, x0, &mut bus, &mut pgnd);
    let mut out_ret = Vec::new();
    secondary(&mut s, e, x_core, closed, &mut out_ret);
    s.rail(YG, &out_ret);
    s.flag((out_ret[0], YG), "0");
    s.rail(YB, &bus);
    s.rail(YG, &pgnd);
    (s, x0)
}

fn tau_out(e: &Export) -> f64 {
    e.vout / (e.iout * e.load).max(1e-9) * e.output.iter().map(|p| p.c * p.count as f64).sum::<f64>()
}

fn draw_open_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, false);
    driver_block(&mut s, e, (x0, YG + 288), true);
    let tsw = 1.0 / e.fs;
    let tstop = (3.0 * tau_out(e)).clamp(MIN_PERIODS * tsw, OPEN_MAX_PERIODS * tsw);
    let mut d = params(e, false);
    d.push(format!(".param tstop={} dtmax={}", num(tstop), num(DT_MAX)));
    d.extend(models(e));
    d.push(format!(".ic {}", ic_values(e).join(" ")));
    d.push(".tran 0 {tstop} 0 {dtmax}".into());
    let texts = vec![
        directive(&d),
        comment(&[
            &format!("Open Power Designer: {} with {}, open loop (gates at a fixed frequency). Generated; edit the .param lines.", e.variant.name().to_lowercase(), e.secondary.name().to_lowercase()),
            &format!("Operating point: Vin {} V, load {} %, frequency {} Hz (the app's sliders, losses fed back when that is on).", num(e.vin), num(e.load * 100.0), num(e.fs)),
            "The output depends steeply on the frequency: near the resonance a fraction of a percent of frequency moves V(OUT) visibly. Keep dtmax small: the tank's numbers depend on the time step.",
            "Primary return = PGND, secondary return and chassis / earth = 0 (plot V(OUT), I(L_R), I(L_P), V(X1,PR), the switch node: see the help page; the LISNs tie PGND to 0 at DC).",
            "Conducted emissions: FFT of V(MEAS_P) and V(MEAS_N) (LISN 50 ohm) over the last periods.",
            "Models: LTspice generic elements from the app's values (design/llc_ltspice.md); made-up or GUESS values stay so.",
            ";.lib <vendor FET / diode models>   (then set the FETs' or diodes' value to the model name)",
        ]),
    ];
    let y = s.bottom() + 160;
    put_texts(&mut s, (-560, y), &texts);
    s
}

/// COMP's clamps (V), a twentieth beyond what the oscillator's frequency limits use: the bottom at f_max, the top at f_min. The bottom may be below 0: COMP here is only the oscillator's input.
fn comp_range(e: &Export) -> (f64, f64) {
    let k = e.k_vco.max(1e-9);
    (COMP0 - 1.05 * (e.f_max - e.fs).max(0.0) / k, COMP0 + 1.05 * (e.fs - e.f_min).max(0.0) / k)
}

fn draw_closed_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, true);
    let c = e.ctl.clone();
    let tsw = 1.0 / e.fs;
    let fc = e.f_cross.unwrap_or(1e3);
    let tset = (5.0 / fc).max(MIN_PERIODS * tsw);
    let fend = (4.0 * fc).min(e.fs / 5.0);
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
    feedback_range(&mut s, &c, Some(("B_ISO", "OUTI", "V=V(OUT)", "; B_ISO: ideal isolator (Z5)")), comp_range(e), (0, y1), fra);
    let mut d = params(e, true);
    d.push(format!(".param step={} tset={} tstep={{tset}} tstop={{3*tset}} dtmax={}", num(e.step), num(tset), num(DT_MAX)));
    d.extend(models(e));
    let mut ic = ic_values(e);
    ic.extend([format!("V(COMP)={}", num(COMP0)), format!("V(FB)={}", num(c.v_ref))]);
    match c.amp {
        Amp::Gm => ic.push(format!("V(EAC)={}", num(COMP0))),
        Amp::OpAmp => ic.extend([format!("V(EAO)={}", num(COMP0)), format!("V(EAC)={}", num(COMP0))]),
    }
    d.push(format!(".ic {}", ic.join(" ")));
    d.push(".tran 0 {tstop} {0.8*tset} {dtmax}".into());
    let texts = vec![
        directive(&d),
        comment(&[".fra"]),
        comment(&[
            &format!("Open Power Designer: {} with {}, closed loop (frequency control, {} error amplifier). Generated; edit the .param lines.", e.variant.name().to_lowercase(), e.secondary.name().to_lowercase(), c.amp.name().to_lowercase()),
            &format!("Operating point: Vin {} V, load {} % (the app's sliders), {} Hz; the output steps from {} % to {} % at tstep and back at 2*tstep.", num(e.vin), num(e.load * 100.0), num(e.fs), num(e.load * (1.0 - e.step) * 100.0), num(e.load * 100.0)),
            &format!("Loop gain (compare with tab 7, crossover {}): set step=0, make .tran a comment and .fra a directive (right-click the text), run.", e.f_cross.map_or("not found".into(), |f| format!("{}Hz", num(f)))),
            "Controller: behavioural, the tab 7 values: an oscillator whose frequency falls as COMP rises, limited to fmin..fmax, two pulses with the dead time between them.",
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
         <h1>{t}: LTspice files</h1><p>{} with {}, made at the app's operating point: Vin {} V, load {} %, frequency {} Hz.</p>",
        esc(e.variant.name()),
        esc(&e.secondary.name().to_lowercase()),
        num(e.vin),
        num(e.load * 100.0),
        num(e.fs),
        t = esc(title)
    );
    let rows = [
        ("Open loop", open_file, "two gate pulses at the app's frequency, half a period apart less the dead time; .tran"),
        ("Closed loop", closed_file, "a behavioural oscillator controlled by the tab 7 error amplifier and network behind an ideal isolator, FRA for the loop gain, a load step; .tran (or .fra)"),
    ];
    h.push_str("<table><tr><th>File</th><th>Name</th><th>Contents</th></tr>");
    for (a, b, c) in rows {
        let _ = write!(h, "<tr><td>{a}</td><td><code>{}</code></td><td>{c}</td></tr>", esc(b));
    }
    h.push_str("</table><h2>Parts and values</h2><ul>");
    let rect = match e.rect_kind {
        Kind::Sync => format!("synchronous rectifiers drawn as ideal diodes D_R1.. with the FET's channel resistance ({} ohm)", num(e.rect_r)),
        Kind::Diode => format!("rectifier diodes D_R1..: Vfwd {} V, Ron {}", num(e.rect_vf), num(e.rect_r)),
    };
    let items = [
        format!("Tank: L_R = {} (Rser {}), C_R = tab 5's parts, L_P = Lm = {} (Rser {}){}.", num(e.lr), num(e.r_lr), num(e.lm), num(e.r_pri), e.r_core_x.map_or(String::new(), |r| format!("; the core losses as R_CORE_T = {} across L_P", num(r)))),
        format!("Transformer: secondary {} = Lm/n² = {} (Rser {}), K = 1: Lr holds the leakage.", if e.secondary == Secondary::CenterTap { "L_S1, L_S2" } else { "L_S" }, num(e.lm / (e.n * e.n)), num(e.r_sec)),
        format!("Main FETs: VDMOS fitted to {} (tab 4), gate resistor {}; each on its own source, driven from QA or QB. The node capacitance beyond the FET model's, to tab 2's effective Coss, is C_NDA{}.", esc(&e.fet.name), num(e.rg), if e.variant == Variant::Full { " and C_NDB" } else { "" }),
        format!("Secondary: {}; {}.", e.secondary.name().to_lowercase(), rect),
        format!("Input filter and LISNs as tab 8 ({}); input and output banks as tab 5 (C × count, ESR / count, ESL / count).", e.filter.standard.name()),
        "Plot V(OUT), I(L_R), I(L_P), V(X1,PR) (the voltage on Cr), the switch node (V(SW,PGND) or V(SWA,SWB)), I(D_R1); conducted emissions: FFT of V(MEAS_P) and V(MEAS_N).".to_string(),
        "Closed loop: COMP, FB, SAW, QA, QB, OUTI; the load step is I_STEP. Loop gain: step=0, .tran as a comment, .fra as a directive.".to_string(),
    ];
    for i in items {
        let _ = write!(h, "<li>{i}</li>");
    }
    h.push_str("</ul><h2>Limits</h2><ul><li>All the series inductance is in L_R: with K = 1 there is no separate secondary leakage (Z2).</li>\
        <li>Synchronous rectifiers as ideal diodes: no gate drive, timing or body-diode conduction (Z3).</li>\
        <li>The output reaches the controller through an ideal isolator: no optocoupler gain or pole (Z5).</li>\
        <li>Behavioural oscillator: no charge control, no burst mode; frequency limited to fmin..fmax (Z4).</li>\
        <li>Keep dtmax small: this tank's numbers depend on the time step, and the output is steep in frequency (Z6).</li>\
        <li>The input filter is in the file: tab 8 checks it against the stage's input admittance, and this is where to see its ring after a load step. Read COMP and the bus relative to PGND: the primary return swings against 0.</li></ul></body></html>");
    h
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::llc::{operate, Spec};
    use crate::llc_capacitors as lc;
    use crate::llc_control as lctl;
    use crate::llc_switching as lsw;

    pub(crate) fn export(variant: Variant, secondary: Secondary, kind: Kind, amp: Amp) -> Export {
        let s = Spec { dead_time: 250e-9, ..Spec::starter(variant, secondary) };
        let vin = s.vin_min;
        let p = operate(&s, vin, 1.0);
        let caps = lc::Build::new(&s);
        let sw = lsw::Build::new(&s);
        let mut ctl = lctl::Build::new(s.vout);
        ctl.comp.amp = amp;
        let cs: Vec<lctl::Corner> = vec![(s.vin_min, 1.0, 0.5), (s.vin_max, 1.0, 0.5)];
        lctl::suggest(&s, &ctl, &caps.output.parts, &cs).apply(&mut ctl);
        Export {
            variant,
            secondary,
            fs: p.fs,
            f_min: 0.5 * s.fr(),
            f_max: s.f_max,
            vin,
            vout: s.vout,
            iout: s.iout,
            load: 1.0,
            n: s.n,
            lr: s.lr,
            lm: s.lm,
            r_lr: 0.05,
            r_pri: 0.1,
            r_sec: 0.002,
            r_core_x: Some(50e3),
            i_pk: p.ir.max,
            v_off: vin,
            dead_time: s.dead_time,
            c_eq: s.c_eq,
            filter: ni_emi::Build { l_dm: 100e-6, l_cm: 1e-3, cy: 4.7e-9, rd: 5.0, cd: 1e-6, ..ni_emi::Build::default() },
            input: caps.input.parts.clone(),
            output: caps.output.parts.clone(),
            cr: caps.cr.parts.clone(),
            fet: sw.fet.clone(),
            rds_hot: 0.6,
            vgs: 10.0,
            rg: 5.0,
            rect_kind: kind,
            rect_vf: if kind == Kind::Diode { 0.5 } else { 0.0 },
            rect_r: 0.01,
            k_vco: ctl.k_vco,
            f_cross: Some(600.0),
            step: 0.5,
            ctl: ctl.comp,
        }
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

    /// Every pairing draws connected, with its own parts, and names only labelled nodes.
    #[test]
    fn every_pairing_is_connected() {
        for variant in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                for kind in [Kind::Diode, Kind::Sync] {
                    for amp in Amp::ALL {
                        let e = export(variant, sec, kind, amp);
                        let t = format!("{variant:?} {sec:?} {kind:?} {amp:?}");
                        let p = drawing_problems(&e);
                        assert!(p.is_empty(), "{t}: {p:#?}");
                        let (o, c) = (open_loop(&e), closed_loop(&e));
                        assert!(o.starts_with("Version 4") && c.contains("SYMBOL fra") && c.contains("B_ISO"), "{t}");
                        assert_eq!(c.contains("M_HB"), variant == Variant::Full, "{t}");
                        assert_eq!(c.contains("L_S1"), sec == Secondary::CenterTap, "{t}");
                        assert_eq!(c.contains("D_R3"), sec == Secondary::FullBridgeRect, "{t}");
                        assert!(c.contains("idtmod") && !o.contains("idtmod"), "{t}");
                        // The tank starts at its mean: the full bridge's whole tank floats at half the input.
                        assert_eq!(o.contains(&format!("V(SWB)={}", num(0.5 * e.vin))), variant == Variant::Full, "{t}");
                        for asc in [&o, &c] {
                            let u = unnamed_nodes(asc);
                            assert!(u.is_empty(), "{t}: {u:?}");
                        }
                    }
                }
            }
        }
    }

    /// The help page names the files and the operating point.
    /// COMP's clamps leave the oscillator's whole range open, and COMP0 well inside: the buck family's clamps here held the file at 21.8 V instead of 24 V (2026-11-06).
    #[test]
    fn comp_clamps_cover_the_frequency_range() {
        let e = export(Variant::Half, Secondary::CenterTap, Kind::Diode, Amp::Gm);
        let (bot, top) = comp_range(&e);
        assert!(bot < COMP0 && COMP0 < top, "{bot} {top}");
        assert!(e.fs + e.k_vco * (COMP0 - bot) >= e.f_max && e.fs + e.k_vco * (COMP0 - top) <= e.f_min, "{bot} {top}");
        assert!(closed_loop(&e).contains(&format!("max(x-{},0)", crate::ltspice::num(top))));
    }

    /// With OPD_LTSPICE=<LTspice.exe>: LTspice turns the files of every pairing into netlists.
    #[test]
    #[ignore]
    fn ltspice_netlists() {
        let mut files = Vec::new();
        for variant in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                for kind in [Kind::Diode, Kind::Sync] {
                    for amp in Amp::ALL {
                        let e = export(variant, sec, kind, amp);
                        let base = format!("llc_{variant:?}_{sec:?}_{kind:?}_{amp:?}");
                        files.push((format!("{base}_open"), open_loop(&e)));
                        files.push((format!("{base}_closed"), closed_loop(&e)));
                    }
                }
            }
        }
        crate::ltspice::netlist_files("llc", files);
    }

    #[test]
    fn help_page() {
        let e = export(Variant::Half, Secondary::CenterTap, Kind::Diode, Amp::Gm);
        let h = help_html(&e, "Test", "a.asc", "b.asc");
        assert!(h.contains("a.asc") && h.contains("b.asc") && h.contains(&num(e.fs)) && h.ends_with("</body></html>"));
    }
}
