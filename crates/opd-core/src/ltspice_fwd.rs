// SPDX-License-Identifier: GPL-3.0-or-later
//! LTspice export of the forward family (slice 3, tab 9): an open-loop and a closed-loop schematic (.asc) of the
//! single-switch, two-switch or active-clamp forward with the parts of tabs 2-8, in the textbook style of the other
//! exports (sheet, symbols and drawing check of `ltspice.rs`; the input side, controller and feedback of
//! `ltspice_ni.rs`). Design note `design/forward_ltspice.md` (assumptions V1-V6).
//!
//! - Input: as the buck family's (DC source, LISNs, the tab 8 filter, the tab 5 input bank, BUS and PGND).
//! - Transformer: coupled inductors with K = 1 (no leakage, F5): primary L_P = Lm, secondary Lm/n², the
//!   single-switch's reset winding k²·Lm; each with its winding resistance; the core loss as a resistor across
//!   the primary.
//! - Reset: the reset winding and its diode, two reset diodes, or the clamp FET and capacitor.
//! - Secondary: rectifier and freewheeling rectifier (diode or FET), the output inductor, the tab 5 output bank, the
//!   load; the secondary return is chassis (0), as the flyback's.
//! - Open loop: the gate at the operating point's duty. Closed loop: the buck family's behavioural PWM, error
//!   amplifier and network, the output sensed through an ideal isolator (the optocoupler is not modelled, G8), FRA,
//!   a load step.

use std::fmt::Write as _;

use crate::capacitors::CapPart;
use crate::forward::Variant;
use crate::ltspice::{open_dt_max, comment, directive, num, put_texts, vdmos_card, Rot, Sheet, Sym, LEFT, LEFT_SRC, P};
use crate::ltspice_ni::{controller, feedback, input_block, inductor_row};
use crate::ni_control::{self as nctl, Amp};
use crate::ni_emi;
use crate::rectifier::Kind;
use crate::switching::Fet;

/// One output rectifier as the schematic needs it.
#[derive(Debug, Clone)]
pub struct Rect {
    pub kind: Kind,
    pub diode_vf: f64,
    pub diode_rd: f64,
    pub fet: Fet,
    pub rds_hot: f64,
    pub vgs: f64,
    /// Dead time before it turns on (s).
    pub dead: f64,
    /// Its reverse / off-state voltage at the point (V), for the FET model fit.
    pub v_off: f64,
}

/// Everything the two schematics need, in the app's values at the sliders' operating point.
#[derive(Debug, Clone)]
pub struct Export {
    pub variant: Variant,
    pub fsw: f64,
    pub vin: f64,
    pub vout: f64,
    pub iout: f64,
    pub load: f64,
    pub duty: f64,
    /// Turns ratio N1/N2, magnetising inductance (H), reset winding N3/N1 (single-switch).
    pub n: f64,
    pub lm: f64,
    pub n_reset: f64,
    /// Winding resistances (Ω): primary, secondary, reset winding (the transformer's AC resistances; 0 when tab 3 has
    /// none) and the core-loss resistance across the primary (`None`: no core loss).
    pub r_pri: f64,
    pub r_sec: f64,
    pub r_rst: f64,
    pub r_core_x: Option<f64>,
    /// Main switch peak current and off-state voltage, magnetising current (p-p), clamp voltage (active clamp).
    pub i_pk: f64,
    pub v_off: f64,
    pub i_mag: f64,
    pub v_c: f64,
    /// Output inductor: inductance, series and core-loss resistances, average current at the point, peak current.
    pub l: f64,
    pub l_r: f64,
    pub r_core: Option<f64>,
    pub i_l: f64,
    pub i_l_pk: f64,
    pub filter: ni_emi::Build,
    pub input: Vec<CapPart>,
    pub output: Vec<CapPart>,
    pub clamp_bank: Vec<CapPart>,
    pub fet: Fet,
    pub rds_hot: f64,
    pub vgs: f64,
    pub rg: f64,
    /// Reset diode(s): V_F and r_d.
    pub reset_vf: f64,
    pub reset_rd: f64,
    /// Clamp FET (active clamp), its R_DS(on) hot, gate drive and the dead time before it turns on.
    pub clamp_fet: Fet,
    pub clamp_rds_hot: f64,
    pub clamp_vgs: f64,
    pub clamp_dead: f64,
    pub rect: Rect,
    pub free: Rect,
    pub ctl: nctl::Build,
    /// Volt-second clamp of the duty (D·Vin ≤ d_max·Vin_min, G10) and the input range's low end it refers to.
    pub vs_clamp: bool,
    pub vin_min: f64,
    /// COMP at the operating point (V), the tab 7 crossover (Hz), the load step (fraction of the slider load).
    pub comp0: f64,
    pub f_cross: Option<f64>,
    pub step: f64,
}

const MIN_PERIODS: f64 = 300.0;
const OPEN_MAX_PERIODS: f64 = 1000.0;
/// Rails (BUS, PGND / the secondary return) and the secondary's top row (SEC and the output).
const YB: i32 = -112;
const YG: i32 = 528;
const YO: i32 = 32;
/// The drain row.
const YD: i32 = YB + 256;

/// COMP at the operating point, for the closed loop's start: current mode a_cs·(R_s·I_sw,pk + S_e·t_on), voltage
/// mode D·V_m.
pub fn comp_at(ctl: &nctl::Build, i_sw_pk: f64, t_on: f64, duty: f64) -> f64 {
    match ctl.mode {
        nctl::Mode::PeakCurrent => ctl.a_cs * (ctl.rs * i_sw_pk + ctl.se * t_on),
        nctl::Mode::Voltage => duty * ctl.v_ramp,
    }
}

fn cm(e: &Export) -> bool {
    e.ctl.mode == nctl::Mode::PeakCurrent
}

/// The main FET's source net: the sense node in current mode, else PGND.
fn main_source(e: &Export) -> &'static str {
    if cm(e) { "CSN" } else { "PGND" }
}

/// The clamp bank as one capacitor: total C, parallel ESR and ESL.
fn clamp_part(e: &Export) -> CapPart {
    let n = |p: &CapPart| p.count.max(1) as f64;
    let c: f64 = e.clamp_bank.iter().map(|p| p.c * n(p)).sum();
    // Parts in parallel: 1/Σ(count/x) (a tiny floor only against a zero ESR or ESL).
    let par = |f: fn(&CapPart) -> f64| 1.0 / e.clamp_bank.iter().map(|p| n(p) / f(p).max(1e-15)).sum::<f64>().max(1e-30);
    CapPart { name: "clamp".into(), count: 1, c: if c > 0.0 { c } else { 100e-9 }, esr: par(|p| p.esr), esr_lf: 0.0, esl: par(|p| p.esl), bias: Default::default(), i_rms_max: 0.0 }
}

/// The power stage from `x0` (input bank on its left): reset / clamp column, primary column, core, secondary with
/// the rectifiers, output inductor, output bank and load. Returns the x after it.
fn stage_block(s: &mut Sheet, e: &Export, x0: i32, closed: bool, bus: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    let v = e.variant;
    s.text((x0 - 32, YB - 96), &format!(";POWER STAGE: {} (tabs 2-5); transformer as coupled inductors, K = 1 (no leakage: V2)", v.name().to_lowercase()));
    let xr = x0 + 96; // reset / clamp column
    let xp = x0 + 384; // primary column
    let top = if v == Variant::TwoSwitch { "PTOP" } else { "BUS" };
    bus.push(xp);
    // Primary column: (two-switch: the high-side FET), the primary, the drain, the main FET, the sense resistor.
    if v == Variant::TwoSwitch {
        let m = s.part(Sym::Nmos, (xp - 48, YB + 32), Rot::R0, "M_HI", "QMAIN", None, &[], &["BUS", "G_HI", "PTOP"]);
        s.wire(&[(xp, YB), m[0]]);
        s.wire(&[m[2], (xp, YB + 144)]);
        s.stub(m[1], "G_HI", -48);
    } else {
        s.wire(&[(xp, YB), (xp, YB + 144)]);
    }
    let lp = s.part(Sym::Ind2, (xp - 16, YB + 128), Rot::R0, "L_P", &num(e.lm), None, &[("SpiceLine", format!("Rser={}", num(e.r_pri.max(1e-6))))], &[top, "DRAIN"]);
    if let Some(r) = e.r_core_x {
        let rc = s.part(Sym::Res, (xp + 80, YB + 128), Rot::R0, "R_CORE_T", &num(r), None, &[], &[top, "DRAIN"]);
        s.wire(&[lp[0], (xp + 96, lp[0].1), rc[0]]);
        s.wire(&[lp[1], (xp + 96, lp[1].1), rc[1]]);
    }
    let drain = (xp, YD);
    let m = s.part(Sym::Nmos, (xp - 48, YD + 16), Rot::R0, "M_MAIN", "QMAIN", None, &[], &["DRAIN", "G_MAIN", main_source(e)]);
    s.wire(&[lp[1], drain, m[0]]);
    s.flag(drain, "DRAIN");
    s.stub(m[1], "G_MAIN", -48);
    if cm(e) {
        let rs = s.part(Sym::Res, (xp - 16, m[2].1 + 16), Rot::R0, "R_S", &num(e.ctl.rs), Some(LEFT), &[], &["CSN", "PGND"]);
        s.wire(&[m[2], rs[0]]);
        s.stub(m[2], "CSN", 112);
        s.wire(&[rs[1], (xp, YG)]);
    } else {
        s.wire(&[m[2], (xp, YG)]);
    }
    pgnd.push(xp);
    // The drain's capacitance to chassis (tab 8), below the return rail.
    if e.filter.c_par > 0.0 {
        let cp = s.two(Sym::Cap, (xp + 96, YG + 64), Rot::R0, "C_PAR", &num(e.filter.c_par), "DRAIN", "0");
        s.stub(cp[0], "DRAIN", -48);
        s.flag(cp[1], "0");
    }
    // Reset / clamp column.
    match v {
        Variant::SingleSwitch => {
            // Reset winding upside down (its dot opposite the primary's), from BUS down to the reset diode.
            let lr = s.part(Sym::Ind2, (xr + 16, YB + 240), Rot::R180, "L_R", &num(e.lm * e.n_reset * e.n_reset), None, &[("SpiceLine", format!("Rser={}", num(e.r_rst.max(1e-6))))], &["RSTW", "BUS"]);
            s.wire(&[(xr, YB), lr[1]]);
            let d = s.two(Sym::Diode, (xr + 16, YB + 352), Rot::R180, "D_RST", "DRST", "PGND", "RSTW");
            s.wire(&[lr[0], d[1]]);
            s.wire(&[d[0], (xr, YG)]);
            bus.push(xr);
            pgnd.push(xr);
        }
        Variant::TwoSwitch => {
            // D_RS2 from PGND up to the primary's top, D_RS1 from the drain up to BUS (right of the primary).
            let d2 = s.two(Sym::Diode, (xr + 16, YB + 208), Rot::R180, "D_RS2", "DRST", "PGND", "PTOP");
            // The PTOP label on this wire (the primary's own row carries R_CORE_T's wire).
            s.wire(&[d2[1], (xp - 224, YB + 144), (xp, YB + 144)]);
            s.flag((xp - 224, YB + 144), "PTOP");
            s.wire(&[d2[0], (xr, YG)]);
            pgnd.push(xr);
            let xd = xp + 272;
            let d1 = s.two(Sym::Diode, (xd + 16, YD), Rot::R180, "D_RS1", "DRST", "DRAIN", "BUS");
            s.wire(&[drain, (xd, YD), d1[0]]);
            s.wire(&[d1[1], (xd, YB)]);
            bus.push(xd);
        }
        Variant::ActiveClamp => {
            // Clamp capacitor from BUS down to CLAMP, the clamp FET from CLAMP (drain) to the main drain (source).
            let c = s.bank((xr - 16, YB + 16), "C_CL", &clamp_part(e), "BUS", "CLAMP");
            s.wire(&[(xr, YB), c[0]]);
            let m = s.part(Sym::Nmos, (xr - 48, YB + 112), Rot::R0, "M_CL", "QCL", None, &[], &["CLAMP", "G_CL", "DRAIN"]);
            s.wire(&[c[1], (xr, YB + 96), m[0]]);
            s.stub((xr, YB + 96), "CLAMP", -64);
            s.stub(m[1], "G_CL", -48);
            s.wire(&[m[2], (xr, YD), drain]);
            bus.push(xr);
        }
    }
    // The core between the windings.
    let xc = xp + 352;
    for dx in [0, 16] {
        s.line((xc + dx, YB + 128), (xc + dx, YB + 240));
    }
    // Secondary: its winding (dot as the primary's), the rectifier along the top row, the freewheeling one down to
    // the secondary return (chassis, 0).
    let xs = xp + 480;
    let mut ret = vec![xs];
    let ls = s.part(Sym::Ind2, (xs - 16, YB + 128), Rot::R0, "L_S", &num(e.lm / (e.n * e.n)), None, &[("SpiceLine", format!("Rser={}", num(e.r_sec.max(1e-6))))], &["SEC", "0"]);
    s.wire(&[ls[1], (xs, YG)]);
    let x_fw = xs + 320;
    let rect_out = match e.rect.kind {
        Kind::Diode => {
            let d = s.two(Sym::Diode, (xs + 96, YO + 16), Rot::R270, "D_R", "DREC", "SEC", "FW");
            s.wire(&[ls[0], (xs + 48, YO), d[0]]);
            d[1]
        }
        Kind::Sync => {
            // Labels under the row (the body is above it).
            let win: &[&str] = &["WINDOW 0 64 48 VTop 2", "WINDOW 3 96 48 VTop 2"];
            let m = s.part(Sym::Nmos, (xs + 192, YO - 48), Rot::R90, "M_R", "QREC", Some(win), &[], &["FW", "G_REC", "SEC"]);
            s.wire(&[ls[0], (xs + 48, YO), m[2]]);
            s.stub(m[1], "G_REC", 48);
            m[0]
        }
    };
    s.flag((xs + 48, YO), "SEC");
    s.wire(&[rect_out, (x_fw, YO)]);
    match e.free.kind {
        Kind::Diode => {
            let d = s.two(Sym::Diode, (x_fw + 16, YO + 128), Rot::R180, "D_F", "DFW", "0", "FW");
            s.wire(&[(x_fw, YO), d[1]]);
            s.wire(&[d[0], (x_fw, YG)]);
        }
        Kind::Sync => {
            let m = s.part(Sym::Nmos, (x_fw - 48, YO + 64), Rot::R0, "M_F", "QFW", None, &[], &["FW", "G_FW", "0"]);
            s.wire(&[(x_fw, YO), m[0]]);
            s.stub(m[1], "G_FW", -48);
            s.wire(&[m[2], (x_fw, YG)]);
        }
    }
    s.flag((x_fw, YO), "FW");
    ret.push(x_fw);
    let (left, right) = inductor_row(s, (e.l, e.l_r, e.r_core), x_fw + 96, YO, "FW", "OUT");
    s.wire(&[(x_fw, YO), left]);
    let x_out = right.0 + 64;
    s.wire(&[right, (x_out, YO)]);
    s.flag((x_out, YO), "OUT");
    // Output bank, load and (closed loop) the load step, each from the OUT row to the secondary return.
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
    s.rail(YG, &ret);
    s.flag((xs, YG), "0");
    x
}

/// Gate drive below the stage (net labels to the gates): the PWM logic signal Q and one behavioural driver per FET,
/// each on its own source: the main FET(s), the clamp FET (complementary, on the drain), the synchronous
/// rectifiers (in phase on SEC, complementary on 0). With a complementary FET the main one waits its dead time.
fn driver_block(s: &mut Sheet, e: &Export, o: P, open: bool) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -96), ";GATE DRIVE (tab 4): behavioural drivers on the FETs' sources, gate resistors");
    if open {
        // The main FET waits tdm after Q rises (the complementary FET's dead time): Q is that much longer, so the
        // main FET's on-time is the app's duty (V4).
        let v = s.part(Sym::Voltage, at(0, 0), Rot::R0, "V_PWM", "PULSE(0 1 0 5n 5n {duty*tsw+tdm-5n} {tsw})", Some(LEFT_SRC), &[], &["Q", "PGND"]);
        s.stub(v[0], "Q", 64);
        s.wire(&[v[1], at(0, 128)]);
        s.stub(at(0, 128), "PGND", -64);
    }
    let complementary = e.variant == Variant::ActiveClamp || e.free.kind == Kind::Sync;
    let on = |vg: &str, td: &str| format!("V={{{vg}}}*(V(Q,PGND)>0.5)*(delay(V(Q,PGND),{{{td}}})>0.5)");
    let off = |vg: &str, td: &str| format!("V={{{vg}}}*(V(Q,PGND)<0.5)*(delay(V(Q,PGND),{{{td}}})<0.5)");
    let main_v = if complementary { on("vgs", "tdm") } else { "V={vgs}*V(Q,PGND)".to_string() };
    let mut drivers = vec![("B_DRV", main_v.clone(), "GD_MAIN", main_source(e), "R_G", "G_MAIN")];
    if e.variant == Variant::TwoSwitch {
        drivers.push(("B_DRVH", main_v, "GD_HI", "PTOP", "R_GH", "G_HI"));
    }
    if e.variant == Variant::ActiveClamp {
        drivers.push(("B_DRVC", off("vgsc", "tdc"), "GD_CL", "DRAIN", "R_GC", "G_CL"));
    }
    if e.rect.kind == Kind::Sync {
        drivers.push(("B_DRVR", on("vgsr", "tdr"), "GD_REC", "SEC", "R_GR", "G_REC"));
    }
    if e.free.kind == Kind::Sync {
        drivers.push(("B_DRVF", off("vgsf", "tdf"), "GD_FW", "0", "R_GF", "G_FW"));
    }
    for (k, (name, value, gd, src, rname, gate)) in drivers.into_iter().enumerate() {
        // Three per column, one under the other: the formulas are long (T11).
        let (x, y) = (320 + 960 * (k as i32 / 3), 256 * (k as i32 % 3));
        let b = s.part(Sym::Bv, at(x, y), Rot::R0, name, &value, Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &[gd, src]);
        let r = s.two(Sym::Res, at(x + 176, y), Rot::R90, rname, &num(e.rg), gate, gd);
        s.wire(&[b[0], r[1]]);
        s.stub(r[0], gate, 64);
        s.wire(&[b[1], at(x, y + 160)]);
        s.stub(at(x, y + 160), src, -64);
    }
}

fn params(e: &Export, closed: bool) -> Vec<String> {
    let rload = e.vout / (e.iout * e.load).max(1e-9);
    let td = |x: f64| num(x.max(1e-9));
    // The main FET's wait for a complementary FET (clamp, synchronous freewheeling rectifier); 0 without one.
    let complementary = e.variant == Variant::ActiveClamp || e.free.kind == Kind::Sync;
    let tdm = if e.variant == Variant::ActiveClamp { e.clamp_dead } else { 0.0 }.max(if e.free.kind == Kind::Sync { e.free.dead } else { 0.0 });
    let tdm = if complementary { td(tdm) } else { "0".into() };
    let mut v = vec![
        format!(".param fsw={} tsw={{1/fsw}} vin={} vout={} load={} vgs={}", num(e.fsw), num(e.vin), num(e.vout), num(e.load), num(e.vgs)),
        format!(
            ".param vgsc={} vgsr={} vgsf={} tdm={} tdc={} tdr={} tdf={}",
            num(e.clamp_vgs),
            num(e.rect.vgs),
            num(e.free.vgs),
            tdm,
            td(e.clamp_dead),
            td(e.rect.dead),
            td(e.free.dead)
        ),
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
    match e.variant {
        Variant::ActiveClamp => m.push(vdmos_card("QCL", &e.clamp_fet, (e.i_mag / 2.0).max(0.1), e.clamp_vgs, e.clamp_rds_hot, e.v_off)),
        _ => m.push(format!(".model DRST D(Vfwd={} Ron={})", num(e.reset_vf), num(e.reset_rd.max(1e-3)))),
    }
    for (r, fet, diode) in [(&e.rect, "QREC", "DREC"), (&e.free, "QFW", "DFW")] {
        match r.kind {
            Kind::Sync => m.push(vdmos_card(fet, &r.fet, e.i_l_pk, r.vgs, r.rds_hot, r.v_off)),
            Kind::Diode => m.push(format!(".model {diode} D(Vfwd={} Ron={})", num(r.diode_vf), num(r.diode_rd.max(1e-3)))),
        }
    }
    m.push(if e.variant == Variant::SingleSwitch { "K1 L_P L_S L_R 1".into() } else { "K1 L_P L_S 1".into() });
    if e.filter.l_cm > 0.0 {
        m.push("K2 L_CM1 L_CM2 1".to_string());
    }
    m
}

/// Longest output time constant R_load·C (s) at the slider load.
fn tau_out(e: &Export) -> f64 {
    e.vout / (e.iout * e.load).max(1e-9) * e.output.iter().map(|p| p.c * p.count as f64).sum::<f64>()
}

/// Start values: the output, the output inductor (horizontal: against its pin order), the clamp capacitor.
fn ic_values(e: &Export) -> Vec<String> {
    let mut ic = vec![format!("V(OUT)={}", num(e.vout)), format!("I(L1)={}", num(-e.i_l))];
    if e.variant == Variant::ActiveClamp {
        ic.push(format!("V(CLAMP)={}", num(e.vin + e.v_c)));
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
            &format!("Open Power Designer: {}, open loop (gate at a fixed duty cycle). Generated; edit the .param lines.", e.variant.name().to_lowercase()),
            &format!("Operating point: Vin {} V, load {} %, duty {:.1} % (the app's sliders, losses fed back when that is on).", num(e.vin), num(e.load * 100.0), e.duty * 100.0),
            "Primary return = PGND, secondary return and chassis / earth = 0 (plot V(OUT), V(DRAIN,PGND), I(L_P), I(L1); the LISNs tie PGND to 0 at DC).",
            "Conducted emissions: FFT of V(MEAS_P) and V(MEAS_N) (LISN 50 ohm) over the last periods.",
            "Models: LTspice generic elements from the app's values (design/forward_ltspice.md); made-up or GUESS values stay so.",
            ";.lib <vendor FET / diode models>   (then set the FETs' or diodes' value to the model name)",
        ]),
    ];
    let y = s.bottom() + 160;
    put_texts(&mut s, (-560, y), &texts);
    s
}

fn draw_closed_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, true);
    let c = &e.ctl;
    let tsw = 1.0 / e.fsw;
    let fc = e.f_cross.unwrap_or(e.fsw / 20.0);
    let tset = (5.0 / fc).max(MIN_PERIODS * tsw);
    let fend = (4.0 * fc).min(e.fsw / 5.0);
    let fstart = (fc / 8.0).min(fend / 4.0);
    let pp0 = e.vout / 40.0;
    let fra = format!(
        "delay={} fstart={} fend={} oct=2 fcoarse={} nmax=2 pp0={} pp1={} f0={} f1={} tavgmin={} tsettle={}",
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
    // The divider and B_ISO sit on PGND, which moves against 0 across the LISNs: the FRA measures against PGND (V7).
    let fra = format!("{fra} refnode=PGND");
    driver_block(&mut s, e, (x0, YG + 288), false);
    let y1 = s.bottom() + 480;
    let iso = ("B_ISO", "OUTI", "V=V(OUT)", "; B_ISO: ideal isolator (G8)");
    feedback(&mut s, c, Some(iso), (0, y1), fra);
    // The duty limit, with the volt-second clamp D·Vin ≤ d_max·Vin_min when it is on (G10).
    let d_max = if e.vs_clamp { format!("min({:.4},{}/V(BUS,PGND))", c.d_max, num(c.d_max * e.vin_min)) } else { format!("{:.4}", c.d_max) };
    controller(&mut s, c, e.fsw, "V(CSN,PGND)", &d_max, crate::ltspice::T_BLANK, (1840, y1));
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
            &format!("Open Power Designer: {}, closed loop ({}, {} error amplifier). Generated; edit the .param lines.", e.variant.name().to_lowercase(), c.mode.name().to_lowercase(), c.amp.name().to_lowercase()),
            &format!(
                "Operating point: Vin {} V, load {} % (the app's sliders); the output steps from {} % to {} % at tstep and back at 2*tstep.",
                num(e.vin),
                num(e.load * 100.0),
                num(e.load * (1.0 - e.step) * 100.0),
                num(e.load * 100.0)
            ),
            &format!("Loop gain (compare with tab 7, crossover {}): set step=0, make .tran a comment and .fra a directive (right-click the text), run.", e.f_cross.map_or("not found".into(), |f| format!("{}Hz", num(f)))),
            "Controller: behavioural, the tab 7 values; current mode compares a_cs x (sense + slope) with COMP after 150 ns blanking, the sense on the main FET's source.",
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
         <h1>{t}: LTspice files</h1><p>{}, made at the app's operating point: Vin {} V, load {} %, duty {:.1} %.</p>",
        esc(e.variant.name()),
        num(e.vin),
        num(e.load * 100.0),
        e.duty * 100.0,
        t = esc(title)
    );
    let rows = [
        ("Open loop", open_file, "the gate at the app's duty cycle; .tran"),
        ("Closed loop", closed_file, "behavioural PWM (tab 7 mode), the tab 7 error amplifier and network behind an ideal isolator, FRA for the loop gain, a load step; .tran (or .fra)"),
    ];
    h.push_str("<table><tr><th>File</th><th>Name</th><th>Contents</th></tr>");
    for (a, b, c) in rows {
        let _ = write!(h, "<tr><td>{a}</td><td><code>{}</code></td><td>{c}</td></tr>", esc(b));
    }
    h.push_str("</table><h2>Parts and values</h2><ul>");
    let rect = |r: &Rect, d: &str, q: &str| match r.kind {
        Kind::Sync => format!("{q}: VDMOS fitted to {}, driven with a dead time of {}", esc(&r.fet.name), num(r.dead)),
        Kind::Diode => format!("{d}: Vfwd {} V, Ron {}", num(r.diode_vf), num(r.diode_rd)),
    };
    let mut items = vec![
        format!(
            "Transformer: L_P = Lm = {} (Rser {}), L_S = Lm/n² = {} (Rser {}){}, K = 1 (no leakage){}.",
            num(e.lm),
            num(e.r_pri),
            num(e.lm / (e.n * e.n)),
            num(e.r_sec),
            if e.variant == Variant::SingleSwitch { format!(", reset winding L_R = k²·Lm = {} (Rser {})", num(e.lm * e.n_reset * e.n_reset), num(e.r_rst)) } else { String::new() },
            e.r_core_x.map_or(String::new(), |r| format!(", core loss as R_CORE_T = {} across the primary", num(r)))
        ),
        format!("Main FET{}: VDMOS fitted to {} (tab 4), gate resistor {}.", if e.variant == Variant::TwoSwitch { "s M_HI and M_MAIN" } else { " M_MAIN" }, esc(&e.fet.name), num(e.rg)),
        match e.variant {
            Variant::ActiveClamp => format!("Clamp: C_CL and M_CL (VDMOS fitted to {}), turned on {} after the main FET turns off; the main FET waits as long.", esc(&e.clamp_fet.name), num(e.clamp_dead)),
            _ => format!("Reset diode(s): Vfwd {} V, Ron {} (tab 4).", num(e.reset_vf), num(e.reset_rd)),
        },
        format!("Rectifier {}; freewheeling rectifier {}.", rect(&e.rect, "D_R", "M_R"), rect(&e.free, "D_F", "M_F")),
        format!("Output inductor L1 = {} with Rser {}{}.", num(e.l), num(e.l_r), e.r_core.map_or(String::new(), |r| format!(", core loss as R_CORE = {} across it", num(r)))),
        format!("Input filter and LISNs as tab 8 ({}); input, output and clamp banks as tab 5 (C × count, ESR / count, ESL / count).", e.filter.standard.name()),
        "Plot V(OUT), V(DRAIN,PGND), I(L_P), I(L1), Id(M_MAIN); conducted emissions: FFT of V(MEAS_P) and V(MEAS_N).".to_string(),
        "Closed loop: COMP, FB, Q, RST, OUTI; the load step is I_STEP. Loop gain: step=0, .tran as a comment, .fra as a directive.".to_string(),
    ];
    if e.variant == Variant::ActiveClamp {
        items.push("Also V(CLAMP,BUS): the clamp voltage V_c.".into());
    }
    for i in items {
        let _ = write!(h, "<li>{i}</li>");
    }
    h.push_str("</ul><h2>Limits</h2><ul><li>No leakage inductance: no turn-off spike above the clamped drain voltage, no clamp current from it (F5).</li>\
        <li>Synchronous rectifiers switched in step with the PWM signal (no diode emulation, no self-driven gates).</li>\
        <li>The output reaches the controller through an ideal isolator: no optocoupler gain or pole (G8).</li>\
        <li>Swinging inductance (powder cores, parts): one fixed value, the one the stage runs at at Vin min, full load.</li>\
        <li>Behavioural controller and amplifier: no internal poles or delays beyond the blanking.</li></ul></body></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forward::{operate, suggest_l, suggest_lm, suggest_n, Spec};
    use crate::fwd_capacitors as fc;
    use crate::fwd_switching as fsw;
    use crate::ni_control::Mode;

    fn export(variant: Variant, rect: Kind, free: Kind, mode: Mode, amp: Amp) -> Export {
        let mut s = Spec { variant, vin_min: 36.0, vin_max: 75.0, vout: 12.0, iout: 4.0, fsw: 200e3, vf: 0.5, ripple: 0.3, n: 0.0, lm: 0.0, n_reset: 1.0, extra: None };
        s.n = suggest_n(&s, variant.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        let l = suggest_l(&s);
        let p = operate(&s, l, 48.0, 1.0);
        let sw = fsw::Build::new(&s);
        let caps = fc::Build::new(&s, l);
        let mut ctl = nctl::Build { mode, amp, ..crate::fwd_control::starting(&s, variant.default_dmax()) };
        crate::fwd_control::suggest(&s, l, &ctl, &caps.output.parts, 0.03, &Default::default()).apply(&mut ctl);
        let r = |kind: Kind, v_off: f64| Rect { kind, diode_vf: 0.5, diode_rd: 0.01, fet: sw.rectifier.sync.fet.clone(), rds_hot: 0.01, vgs: 10.0, dead: 50e-9, v_off };
        Export {
            variant,
            fsw: s.fsw,
            vin: 48.0,
            vout: 12.0,
            iout: 4.0,
            load: 1.0,
            duty: p.duty,
            n: s.n,
            lm: s.lm,
            n_reset: 1.0,
            r_pri: 0.05,
            r_sec: 0.01,
            r_rst: 0.1,
            r_core_x: Some(10e3),
            i_pk: p.switch.max,
            v_off: p.v_switch,
            i_mag: p.i_mag,
            v_c: p.v_clamp,
            l,
            l_r: 0.01,
            r_core: Some(20e3),
            i_l: p.out.inductor.avg,
            i_l_pk: p.out.inductor.max,
            filter: ni_emi::Build { l_dm: 100e-6, l_cm: 1e-3, cy: 4.7e-9, rd: 5.0, cd: 18.8e-6, ..ni_emi::Build::default() },
            input: caps.input.parts.clone(),
            output: caps.output.parts.clone(),
            clamp_bank: caps.clamp.parts.clone(),
            fet: sw.fet.clone(),
            rds_hot: 0.045,
            vgs: 10.0,
            rg: 5.0,
            reset_vf: 0.5,
            reset_rd: 0.0,
            clamp_fet: sw.clamp.fet.clone(),
            clamp_rds_hot: 0.2,
            clamp_vgs: 10.0,
            clamp_dead: 50e-9,
            rect: r(rect, p.v_rectifier),
            free: r(free, p.v_freewheel),
            comp0: comp_at(&ctl, p.switch.max, p.t_on, p.duty),
            vs_clamp: variant == Variant::ActiveClamp,
            vin_min: s.vin_min,
            f_cross: crate::fwd_control::analyse(&s, l, &ctl, &caps.output.parts, 0.03, &Default::default(), 48.0, 1.0, nctl::CHECK_POINTS).2.fc,
            step: 0.5,
            ctl,
        }
    }

    /// OPD_ASC_DIR=<dir>: writes the first variant's open-loop sheet (diode rectifier, current mode) and prints tab 8's
    /// levels (dBuV per line) at the harmonics of f_sw, to compare with an LTspice run (design/forward_ltspice.md).
    #[test]
    #[ignore]
    fn print_forward_emission_levels() {
        let variant = Variant::ALL[0];
        let e = export(variant, Kind::Diode, Kind::Diode, Mode::PeakCurrent, Amp::Gm);
        let mut s = Spec { variant, vin_min: 36.0, vin_max: 75.0, vout: 12.0, iout: 4.0, fsw: 200e3, vf: 0.5, ripple: 0.3, n: 0.0, lm: 0.0, n_reset: 1.0, extra: None };
        s.n = suggest_n(&s, variant.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        let caps = fc::Build::new(&s, e.l);
        let p = operate(&s, e.l, 48.0, 1.0);
        let sw = fsw::Build::new(&s);
        let t_edge = fsw::evaluate(&s, &sw, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        let src = crate::fwd_emi::sources(&s, &p, t_edge, 1.6e6);
        println!("t_edge {t_edge:e} variant {variant:?} standard {}", e.filter.standard.name());
        for l in crate::ni_emi::spectrum(&src, &caps.input.parts, &e.filter) {
            println!("  {:.0} kHz  dm {:.1}  cm {:.1}  total {:.1}", l.f / 1e3, l.dm, l.cm, l.total);
        }
        if let Ok(dir) = std::env::var("OPD_ASC_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("fwd_open.asc"), open_loop(&e)).unwrap();
        }
    }

    fn all() -> Vec<Export> {
        let mut v = Vec::new();
        for variant in Variant::ALL {
            for (rect, free) in [(Kind::Diode, Kind::Diode), (Kind::Sync, Kind::Sync), (Kind::Diode, Kind::Sync)] {
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        v.push(export(variant, rect, free, mode, amp));
                    }
                }
            }
        }
        v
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

    /// Every stage × rectifiers × mode × amplifier draws a connected schematic with every V(...) node labelled; each
    /// stage has its own reset parts and the reset winding only in the single-switch stage.
    /// No input filter (tab 8 "none") and a DM-only or CM-only filter still draw a connected schematic.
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

    #[test]
    fn every_variant_is_connected() {
        for e in all() {
            let tag = format!("{:?} {:?}/{:?} {:?} {:?}", e.variant, e.rect.kind, e.free.kind, e.ctl.mode, e.ctl.amp);
            let p = drawing_problems(&e);
            assert!(p.is_empty(), "{tag}: {p:#?}");
            let (o, c) = (open_loop(&e), closed_loop(&e));
            assert!(o.starts_with("Version 4") && c.contains("SYMBOL fra") && c.contains("B_ISO"), "{tag}");
            assert!(!o.contains('\r') && !c.lines().any(|l| l.starts_with("TEXT") && l.contains('\n')));
            assert_eq!(c.contains("L_R"), e.variant == Variant::SingleSwitch, "{tag}");
            assert_eq!(c.contains("M_HI") && c.contains("D_RS1"), e.variant == Variant::TwoSwitch, "{tag}");
            assert_eq!(c.contains("M_CL") && c.contains("C_CL"), e.variant == Variant::ActiveClamp, "{tag}");
            assert_eq!(c.contains("M_R"), e.rect.kind == Kind::Sync, "{tag}");
            assert_eq!(c.contains("R_S"), e.ctl.mode == Mode::PeakCurrent, "{tag}");
            assert_eq!(c.contains("/V(BUS,PGND))"), e.vs_clamp, "{tag}: the volt-second clamp in the controller");
            for asc in [&o, &c] {
                let missing = unnamed_nodes(asc);
                assert!(missing.is_empty(), "{tag}: V() of unlabelled nodes {missing:?}");
            }
        }
    }

    /// Text on every variant's drawings reads clearly (no label on another, as the other exports).
    #[test]
    fn every_variant_reads_clearly() {
        let mut bad = std::collections::BTreeSet::new();
        for e in all() {
            for (name, asc) in [("open", open_loop(&e)), ("closed", closed_loop(&e))] {
                for p in crate::ltspice::text_overlaps(&asc) {
                    bad.insert(format!("{:?} {:?}/{:?} {:?} {:?} {name}: {p}", e.variant, e.rect.kind, e.free.kind, e.ctl.mode, e.ctl.amp));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.into_iter().collect::<Vec<_>>().join("\n"));
    }

    /// With OPD_LTSPICE=<LTspice.exe>: LTspice turns the files of every variant (gm amplifier) into netlists.
    #[test]
    #[ignore]
    fn ltspice_netlists() {
        let mut files = Vec::new();
        for e in all().into_iter().filter(|e| e.ctl.amp == Amp::Gm) {
            let base = format!("fwd_{:?}_{:?}_{:?}_{:?}", e.variant, e.rect.kind, e.free.kind, e.ctl.mode);
            files.push((format!("{base}_open"), open_loop(&e)));
            files.push((format!("{base}_closed"), closed_loop(&e)));
        }
        crate::ltspice::netlist_files("fwd", files);
    }

    /// OPD_ASC_DIR=<dir>: write a few variants' files for a look in LTspice.
    #[test]
    fn write_some_variants() {
        let Ok(dir) = std::env::var("OPD_ASC_DIR") else { return };
        for e in all().into_iter().filter(|e| e.ctl.amp == Amp::Gm) {
            let base = std::path::Path::new(&dir).join(format!("fwd_{:?}_{:?}_{:?}_{:?}", e.variant, e.rect.kind, e.free.kind, e.ctl.mode));
            std::fs::write(base.with_extension("open.asc"), open_loop(&e)).unwrap();
            std::fs::write(base.with_extension("closed.asc"), closed_loop(&e)).unwrap();
        }
    }
}
