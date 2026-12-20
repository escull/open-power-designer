// SPDX-License-Identifier: GPL-3.0-or-later
//! LTspice export of the boost PFC (slice 4, tab 9): an open-loop and a closed-loop schematic (.asc) with the parts of
//! tabs 3-8, drawn in the textbook style of the flyback's export (`ltspice.rs`, whose sheet, symbols and drawing check
//! it uses). Design note `design/pfc_ltspice.md` (assumptions L1-L10).
//!
//! - Input: AC line (sine, RMS at the app's slider), two LISNs, the tab 8 filter (one or two stages), the bridge (two
//!   diode columns), the film capacitor across the bridge output. RP / RN: the rectified rails; PGND: the converter's
//!   return, joined to RN through the current-sense resistor (it carries the inductor current, tab 7); earth = 0.
//! - Stage: inductor (tab 3, with its copper and core-loss resistances), FET (VDMOS fitted to the tab 4 values), boost
//!   diode, bus bank (tab 5), a resistive load.
//! - Control, behavioural (tab 7): multiplier (reference current = I_pk,full · V_ea/V_ea,full · v_rect/(√2·Vac)), the
//!   op-amp type II current amplifier, a sawtooth PWM. Open loop: the voltage loop is opened (V_ea held at the
//!   operating point's value). Closed loop: the gm voltage amplifier and its network, and a load step.

use std::fmt::Write as _;

use crate::capacitors::CapPart;
use crate::ltspice::{comment, directive, num, put_texts, vdmos_card, Rot, Sheet, Sym, ABOVE_H, LEFT, LEFT_SRC, P};
use crate::ltspice_ni::inductor_row;
use crate::pfc::{self, Spec};
use crate::pfc_control as pc;
use crate::pfc_emi as pe;
use crate::switching::Fet;

/// Everything the two schematics need, in the app's values at the sliders' operating point.
#[derive(Debug, Clone)]
pub struct Export {
    pub spec: Spec,
    /// Line voltage of the point (V RMS) and the load (fraction).
    pub vac: f64,
    pub load: f64,
    /// Peak line current at full load at this line voltage (A): the multiplier's scale.
    pub ipk_full: f64,
    /// Largest inductor peak (A), for the FET model fit.
    pub i_pk: f64,
    /// Inductance the stage runs at, its series resistance (copper loss / I_rms²) and the parallel core-loss resistance.
    pub l: f64,
    pub l_r: f64,
    pub r_core: Option<f64>,
    pub filter: pe::Build,
    pub bus: Vec<CapPart>,
    pub fet: Fet,
    pub rds_hot: f64,
    pub vgs: f64,
    pub rg: f64,
    pub diode_vf: f64,
    pub diode_rd: f64,
    pub ctl: pc::Build,
    /// Crossovers of the current and voltage loops (Hz) and the load step (fraction of the slider load).
    pub f_ci: Option<f64>,
    pub f_cv: Option<f64>,
    pub step: f64,
}

/// Longest duty the PWM allows (GUESS: a PFC controller's typical maximum, L6).
pub const D_MAX: f64 = 0.98;
/// Corner of the low-pass on the multiplier's voltage input (Hz, L8): below the filter's LC resonance and the current
/// loop's crossover, high enough that the line current's phase shift is small (2.9° at 50 Hz, PF loss 0.1 %).
pub const F_VIN: f64 = 1e3;
/// Highest error amplifier output relative to its full-load value (L7).
pub const EA_MAX_RATIO: f64 = 1.25;
/// Output resistance of the gm amplifier and of the current amplifier (a DC path for the integrators).
const R_DC: f64 = 1e9;
/// Line cycles of the open-loop run, and the cycles before the load step in the closed loop.
const OPEN_CYCLES: f64 = 4.0;
/// Largest time step of the open-loop run (s). Without it LTspice's adaptive step under-resolves the ~30 ns switching edges
/// and the emissions above 150 kHz are 20-40 dB too high (found 2026-10-31, design/pfc_ltspice.md L11); 10 ns = 5 ns to 1 dB.
const OPEN_DT_MAX: f64 = 10e-9;
const STEP_CYCLES: f64 = 3.0;

const YB: i32 = -112;
const YG: i32 = 528;
const YS: i32 = 96;
const LINE_Y: i32 = 16;
const NEG_Y: i32 = 304;
/// Width of one filter stage (X capacitor column to the Y capacitor column).
const STAGE_W: i32 = 720;

fn stage_parts(f: &pe::Build, k: usize) -> (f64, f64, f64, f64, f64) {
    match (k, &f.second) {
        (0, _) => (f.emi.cx, f.emi.l_cm, f.emi.l_dm, f.emi.cy, f.emi.cx_esr),
        (_, Some(s)) => (s.cx, s.l_cm, s.l_dm, s.cy, f.emi.cx_esr),
        _ => (0.0, 0.0, 0.0, 0.0, 0.0),
    }
}

fn stages(f: &pe::Build) -> usize {
    1 + f.second.is_some() as usize
}

/// One filter stage (as the flyback's input block): X capacitor, CM choke with its damping branch, DM inductance half per
/// line, Y capacitors after the chokes. `b`: x of the X column; `cur`: the nets the stage starts on. Returns the nets it
/// ends on; its Y column is at `b + 592`.
fn filter_stage(s: &mut Sheet, f: &pe::Build, k: usize, b: i32, cur: (String, String)) -> (String, String) {
    let (cx, l_cm, l_dm, cy, cx_esr) = stage_parts(f, k);
    let (l, n) = (LINE_Y, NEG_Y);
    let tag = if k == 0 { String::new() } else { format!("{}", k + 1) };
    if cx > 0.0 {
        let c = s.part(Sym::Cap, (b - 16, 128), Rot::R0, &format!("C_X{}", k + 1), &num(cx), None, &[("SpiceLine", format!("Rser={}", num(cx_esr.max(1e-3))))], &[&cur.0, &cur.1]);
        s.wire(&[(b, l), c[0]]);
        s.wire(&[c[1], (b, n)]);
    }
    let (cm_l, cm_n) = (format!("CM{tag}_L"), format!("CM{tag}_N"));
    let (l1, n1) = if l_cm > 0.0 {
        let cm1 = s.two(Sym::Ind2, (b + 224, l - 16), Rot::R90, &format!("L_CM{}", 2 * k + 1), &num(l_cm), &cm_l, &cur.0);
        let cm2 = s.two(Sym::Ind2, (b + 224, n - 16), Rot::R90, &format!("L_CM{}", 2 * k + 2), &num(l_cm), &cm_n, &cur.1);
        // Damping of the choke's resonance with the Y capacitors (core loss, as the flyback's export).
        let c_cm = (2.0 * cy + f.emi.c_par).max(1e-12);
        let rcmd = s.part(Sym::Res, (b + 224, l - 112), Rot::R90, &format!("R_CMD{}", k + 1), &num(2.0 * (l_cm / c_cm).sqrt()), Some(ABOVE_H), &[], &[&format!("CMD{}", k + 1), &cur.0]);
        let lcmd = s.part(Sym::Ind2, (b + 352, l - 112), Rot::R90, &format!("L_CMD{}", k + 1), &num(2.0 * l_cm), Some(ABOVE_H), &[], &[&cm_l, &format!("CMD{}", k + 1)]);
        s.wire(&[(b, l), cm1[1]]);
        s.wire(&[(b, n), cm2[1]]);
        s.wire(&[cm1[1], rcmd[1]]);
        s.wire(&[rcmd[0], lcmd[1]]);
        s.wire(&[lcmd[0], (b + 336, l)]);
        s.wire(&[cm1[0], (b + 336, l)]);
        s.wire(&[cm2[0], (b + 336, n)]);
        (cm_l, cm_n)
    } else {
        s.wire(&[(b, l), (b + 336, l)]);
        s.wire(&[(b, n), (b + 336, n)]);
        cur
    };
    let (f_l, f_n) = (format!("F{tag}_L"), format!("F{tag}_N"));
    let (l2, n2) = if l_dm > 0.0 {
        let line = format!("Rser={}", num((0.5 * f.emi.l_dm_dcr).max(1e-3)));
        let dm1 = s.part(Sym::Ind2, (b + 512, l - 16), Rot::R90, &format!("L_DM{}", 2 * k + 1), &num(0.5 * l_dm), None, &[("SpiceLine", line.clone())], &[&f_l, &l1]);
        let dm2 = s.part(Sym::Ind2, (b + 512, n - 16), Rot::R90, &format!("L_DM{}", 2 * k + 2), &num(0.5 * l_dm), None, &[("SpiceLine", line)], &[&f_n, &n1]);
        s.wire(&[(b + 336, l), dm1[1]]);
        s.wire(&[dm1[0], (b + 592, l)]);
        s.wire(&[(b + 336, n), dm2[1]]);
        s.wire(&[dm2[0], (b + 592, n)]);
        (f_l, f_n)
    } else {
        s.wire(&[(b + 336, l), (b + 592, l)]);
        s.wire(&[(b + 336, n), (b + 592, n)]);
        (l1, n1)
    };
    if cy > 0.0 {
        for (j, (y, net)) in [(l, &l2), (n, &n2)].into_iter().enumerate() {
            let c = s.two(Sym::Cap, (b + 576, y), Rot::R0, &format!("C_Y{}", 2 * k + j + 1), &num(cy), net, "0");
            s.wire(&[c[1], (b + 592, y + 96)]);
            s.flag((b + 592, y + 96), "0");
        }
    }
    (l2, n2)
}

/// Input side up to the bridge and the film capacitor; returns the x of the stage that follows and fills the rails.
fn input_block(s: &mut Sheet, e: &Export, rp: &mut Vec<i32>, rn: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    let f = &e.filter;
    let (l, n) = (LINE_Y, NEG_Y);
    s.text((-560, YB - 96), ";INPUT: AC line (.param vac, fline), LISN per line (measure V(MEAS_L), V(MEAS_N)), tab 8 filter, bridge, film capacitor");
    let src = s.part(Sym::Bv, (0, 0), Rot::R0, "B_LINE", "V=sqrt(2)*vac*sin(2*pi*fline*time)", Some(LEFT_SRC), &[], &["SRC_L", "0"]);
    s.wire(&[src[1], (0, n), (0, n + 32)]);
    s.flag((0, n + 32), "0");
    let lisl = s.two(Sym::Ind2, (192, l - 16), Rot::R90, "L_LISN_L", "{l_lisn}", "LINE_L", "SRC_L");
    let lisn = s.two(Sym::Ind2, (192, n - 16), Rot::R90, "L_LISN_N", "{l_lisn}", "LINE_N", "0");
    s.wire(&[src[0], lisl[1]]);
    s.wire(&[(0, n), lisn[1]]);
    for (tag, y) in [("L", l), ("N", n)] {
        let (line, meas) = (format!("LINE_{tag}"), format!("MEAS_{tag}"));
        let c = s.two(Sym::Cap, (272, y), Rot::R0, &format!("C_LISN_{tag}"), "100n", &line, &meas);
        let rr = s.part(Sym::Res, (272, y + 64), Rot::R0, &format!("R_LISN_{tag}"), "50", Some(LEFT), &[], &[&meas, "0"]);
        s.wire(&[c[1], rr[0]]);
        s.stub(rr[0], &meas, 96);
        s.flag(rr[1], "0");
    }
    s.wire(&[lisl[0], (288, l), (496, l)]);
    s.wire(&[lisn[0], (288, n), (496, n)]);
    let mut cur = ("LINE_L".to_string(), "LINE_N".to_string());
    let mut b = 496;
    for k in 0..stages(f) {
        cur = filter_stage(s, f, k, b, cur);
        if k + 1 < stages(f) {
            s.wire(&[(b + 592, l), (b + STAGE_W, l)]);
            s.wire(&[(b + 592, n), (b + STAGE_W, n)]);
            b += STAGE_W;
        }
    }
    let ye = b + 592;
    // Bridge: two columns of diodes pointing up; the N line crosses the L column (no junction there).
    let (xa, xb) = (ye + 160, ye + 320);
    s.wire(&[(ye, l), (xa, l)]);
    s.wire(&[(ye, n), (xb, n)]);
    let b1 = s.two(Sym::Diode, (xa + 16, l), Rot::R180, "D_B1", "DBR", &cur.0, "RP");
    let b3 = s.two(Sym::Diode, (xa + 16, l + 64), Rot::R180, "D_B3", "DBR", "RN", &cur.0);
    let b2 = s.two(Sym::Diode, (xb + 16, n), Rot::R180, "D_B2", "DBR", &cur.1, "RP");
    let b4 = s.two(Sym::Diode, (xb + 16, n + 64), Rot::R180, "D_B4", "DBR", "RN", &cur.1);
    s.wire(&[b1[1], (xa, YB)]);
    s.wire(&[b3[0], (xa, YG)]);
    s.wire(&[b2[1], (xb, YB)]);
    s.wire(&[b4[0], (xb, YG)]);
    rp.extend([xa, xb]);
    rn.extend([xa, xb]);
    s.flag((xa, YB), "RP");
    s.flag((xa, YG), "RN");
    // Film capacitor across the bridge output.
    let xc = xb + 224;
    if f.c_hf > 0.0 {
        let part = CapPart { name: "film".into(), c: f.c_hf, count: 1, esr: f.c_hf_esr, esr_lf: f.c_hf_esr, esl: 15e-9, bias: Default::default(), i_rms_max: 0.0 };
        let c = s.bank((xc - 16, 128), "C_HF", &part, "RP", "RN");
        s.wire(&[(xc, YB), c[0]]);
        s.wire(&[c[1], (xc, YG)]);
        rp.push(xc);
        rn.push(xc);
    }
    // Current-sense resistor between RN and PGND (it carries the inductor current, tab 7).
    let xr = xc + 96;
    let rs = s.part(Sym::Res, (xr + 96, YG - 16), Rot::R90, "R_S", &num(e.ctl.rs), None, &[], &["PGND", "RN"]);
    rn.push(xr);
    s.flag(rs[0], "PGND");
    pgnd.push(xr + 80);
    // Earth reference of the converter (a DC path for the simulator).
    let xbl = xr + 176;
    let rb = s.two(Sym::Res, (xbl, YG), Rot::R0, "R_BLEED", "10Meg", "PGND", "0");
    s.wire(&[(xbl + 16, YG), rb[0]]);
    s.flag(rb[1], "0");
    pgnd.push(xbl + 16);
    xbl + 112
}

/// The power stage from `x0`: inductor, FET column, boost diode, bus bank, load (and the load step). Returns the x after it.
fn stage_block(s: &mut Sheet, e: &Export, x0: i32, closed: bool, rp: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    s.text((x0 - 32, YB - 96), ";POWER STAGE: boost (tabs 3-5)");
    let xl = x0 + 64;
    rp.push(xl);
    s.wire(&[(xl, YB), (xl, YS)]);
    let (_, right) = inductor_row(s, (e.l, e.l_r, e.r_core), xl, YS, "RP", "SW");
    let xs = right.0 + 80;
    s.wire(&[right, (xs, YS)]);
    let m = s.part(Sym::Nmos, (xs - 48, YS + 64), Rot::R0, "M_MAIN", "QMAIN", None, &[], &["SW", "G_MAIN", "PGND"]);
    s.wire(&[(xs, YS), m[0]]);
    s.stub(m[1], "G_MAIN", -48);
    s.wire(&[m[2], (xs, YG)]);
    pgnd.push(xs);
    s.flag((xs, YS), "SW");
    if e.filter.emi.c_par > 0.0 {
        let cp = s.two(Sym::Cap, (xs + 96, YG + 64), Rot::R0, "C_PAR", &num(e.filter.emi.c_par), "SW", "0");
        s.stub(cp[0], "SW", -48);
        s.flag(cp[1], "0");
    }
    let d = s.two(Sym::Diode, (xs + 32, YS + 16), Rot::R270, "D_R", "DRECT", "SW", "OUT");
    s.wire(&[(xs, YS), d[0]]);
    let x_out = d[1].0 + 96;
    s.wire(&[d[1], (x_out, YS)]);
    s.flag((x_out, YS), "OUT");
    let mut x = x_out + 128;
    let mut outs = vec![x_out];
    for (k, p) in e.bus.iter().enumerate() {
        let c = s.bank((x - 16, YS + 64), &format!("C_BUS{}", k + 1), p, "OUT", "PGND");
        s.wire(&[(x, YS), c[0]]);
        s.wire(&[c[1], (x, YG)]);
        outs.push(x);
        pgnd.push(x);
        x += 192;
    }
    let rl = s.two(Sym::Res, (x - 16, YS + 64), Rot::R0, "R_LOAD", "{rload}", "OUT", "PGND");
    s.wire(&[(x, YS), rl[0]]);
    s.wire(&[rl[1], (x, YG)]);
    outs.push(x);
    pgnd.push(x);
    x += 192;
    if closed {
        let st = s.two(Sym::Current, (x, YS + 64), Rot::R0, "I_STEP", "PULSE(0 {istep} {tstep} 1u 1u {tstep})", "OUT", "PGND");
        s.wire(&[(x, YS), st[0]]);
        s.wire(&[st[1], (x, YG)]);
        outs.push(x);
        pgnd.push(x);
        x += 192;
    }
    s.rail(YS, &outs);
    x
}

/// Gate drive below the stage: the driver referenced to the FET's source and the gate resistor.
fn driver_block(s: &mut Sheet, e: &Export, o: P) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -96), ";GATE DRIVE (tab 4): behavioural driver on the FET's source, gate resistor");
    let (x, y) = (320, 0);
    let b = s.part(Sym::Bv, at(x, y), Rot::R0, "B_DRV", "V={vgs}*V(Q,PGND)", Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &["GD_MAIN", "PGND"]);
    let r = s.two(Sym::Res, at(x + 176, y), Rot::R90, "R_G", &num(e.rg), "G_MAIN", "GD_MAIN");
    s.wire(&[b[0], r[1]]);
    s.stub(r[0], "G_MAIN", 64);
    s.wire(&[b[1], at(x, y + 160)]);
    s.stub(at(x, y + 160), "PGND", -64);
}

/// A behavioural voltage source `out` on PGND, drawn upright at `o`.
fn bsrc(s: &mut Sheet, o: P, name: &str, formula: &str, out: &str) {
    let p = s.part(Sym::Bv, o, Rot::R0, name, formula, Some(&[]), &[], &[out, "PGND"]);
    s.stub(p[0], out, -64);
    s.wire(&[p[1], (o.0, o.1 + 112)]);
    s.stub((o.0, o.1 + 112), "PGND", -64);
}

/// An integrator-type amplifier: a current source into `node` (sign: positive when its input is above), the series
/// R + C and the parallel C to PGND, a DC path, and a clamp that keeps `node` in `lo..hi`. Drawn from `o` (as the buck
/// family's gm amplifier: formula at the left, network at the right).
fn amplifier(s: &mut Sheet, o: P, node: &str, src: (&str, &str), net: (&str, &str, f64, f64, f64), clamp: (&str, &str)) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    let x = 480;
    let g = s.part(Sym::Bi, at(x, 32), Rot::R0, src.0, src.1, Some(&["WINDOW 0 24 16 Left 2", "WINDOW 3 24 112 Left 2"]), &[], &[node, "PGND"]);
    s.stub(g[0], node, -64);
    s.wire(&[g[1], at(x, 160)]);
    s.stub(at(x, 160), "PGND", -64);
    let xn = x + 704;
    let zx = format!("{node}X");
    let (rn, cn, r, c, cp) = net;
    let rc = s.part(Sym::Res, at(xn - 16, 0), Rot::R0, rn, &num(r), Some(LEFT), &[], &[node, &zx]);
    let cc = s.part(Sym::Cap, at(xn - 16, 128), Rot::R0, cn, &num(c), Some(LEFT), &[], &[&zx, "PGND"]);
    s.wire(&[rc[1], at(xn, 112), cc[0]]);
    s.stub(at(xn, 112), &zx, 48);
    s.wire(&[cc[1], at(xn, 256)]);
    s.stub(at(xn, 256), "PGND", -64);
    s.stub(rc[0], node, -112);
    let ro = s.two(Sym::Res, at(xn + 112, 48), Rot::R0, &format!("R_{node}O"), &num(R_DC), node, "PGND");
    s.wire(&[at(xn, 16), at(xn + 128, 16), ro[0]]);
    s.wire(&[ro[1], at(xn + 128, 256), at(xn, 256)]);
    let ch = s.two(Sym::Cap, at(xn + 288, 16), Rot::R0, &format!("{}P", cn.trim_end_matches('Z')), &num(cp), node, "PGND");
    s.wire(&[at(xn + 128, 16), at(xn + 304, 16), ch[0]]);
    s.wire(&[ch[1], at(xn + 304, 256), at(xn + 128, 256)]);
    // The clamp below the formula: a stiff current into / out of the node beyond the limits (no wind-up).
    let cl = s.part(Sym::Bi, at(x, 352), Rot::R0, clamp.0, clamp.1, Some(&["WINDOW 0 24 16 Left 2", "WINDOW 3 24 112 Left 2"]), &[], &[node, "PGND"]);
    s.stub(cl[0], node, -64);
    s.wire(&[cl[1], at(x, 480)]);
    s.stub(at(x, 480), "PGND", -64);
}

/// Current loop: sense voltage, the amplifier (op-amp type II as a transimpedance of the error) and its clamp.
fn current_block(s: &mut Sheet, e: &Export, o: P) {
    let c = &e.ctl.current;
    s.text((o.0 - 160, o.1 - 320), ";CURRENT LOOP (tab 7): sense voltage, op-amp type II amplifier, every return is PGND");
    bsrc(s, (o.0 - 320, o.1 - 192), "B_IS", "V=V(PGND,RN)", "ISENSE");
    amplifier(
        s,
        o,
        "CA",
        ("B_CA", &format!("I=(V(ISENSE,PGND)-V(IREF,PGND))/{}", num(c.r_in))),
        ("R_CZ", "C_CZ", c.r_z, c.c_z, c.c_p),
        ("B_CLP", "I=0.1*(max(V(CA,PGND)-{dmax*vm},0)-max(-V(CA,PGND),0))"),
    );
}

/// Multiplier, PWM ramp and comparator; in the open loop the error amplifier output is a fixed source.
fn pwm_block(s: &mut Sheet, o: P, closed: bool) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -320), ";MULTIPLIER AND PWM (tab 7): I_ref = I_pk,full x V_ea / V_ea,full x v_rect / (sqrt(2) x Vac); sawtooth against the amplifier output");
    let mut rows: Vec<(Sym, &str, String, &str)> = vec![
        (Sym::Bv, "B_VR", "V=max(V(RP,RN),0)".into(), "VR"),
        (Sym::Bv, "B_IREF", "V=rs*ipkf*limit(V(COMP,PGND)/veafull,0,1.25)*V(VS,PGND)/(sqrt(2)*vac)".into(), "IREF"),
        (Sym::Voltage, "V_SAW", "PULSE(0 {vm} 0 {tsw-2n} 1n 0 {tsw})".into(), "SAW"),
        (Sym::Bv, "B_PWM", "V=limit(1e3*(V(CA,PGND)-V(SAW,PGND)),0,1)".into(), "Q"),
    ];
    if !closed {
        rows.push((Sym::Voltage, "V_EA", "{vea0}".into(), "COMP"));
    }
    for (k, (sym, name, val, out)) in rows.iter().enumerate() {
        let y = -256 + 144 * k as i32;
        let p = s.part(*sym, at(0, y), Rot::R0, name, val, Some(&[]), &[], &[out, "PGND"]);
        s.stub(p[0], out, -64);
        s.wire(&[p[1], at(0, y + 112)]);
        s.stub(at(0, y + 112), "PGND", -64);
    }
    // The multiplier's voltage input through a low-pass (L8): the raw rectified rail carries the switching ripple and
    // the filter's LC resonance, which the current loop would otherwise feed back.
    let r = s.part(Sym::Res, at(1584, -272), Rot::R0, "R_VF", "10k", None, &[], &["VR", "VS"]);
    s.stub(r[0], "VR", -64);
    let c = s.part(Sym::Cap, at(1584, -144), Rot::R0, "C_VF", "{1/(2*pi*fvin*10k)}", None, &[], &["VS", "PGND"]);
    s.wire(&[r[1], c[0]]);
    s.stub(r[1], "VS", 64);
    s.wire(&[c[1], at(1600, -48)]);
    s.stub(at(1600, -48), "PGND", -64);
}

/// Voltage loop (closed): divider, the gm amplifier and its network, and the clamp on V_ea.
fn voltage_block(s: &mut Sheet, e: &Export, o: P) {
    let c = &e.ctl;
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -320), ";VOLTAGE LOOP (tab 7): bus divider, gm amplifier with R_VZ + C_VZ and C_VP, V_ea clamped to the multiplier range");
    let rt = s.part(Sym::Res, at(-16, 16), Rot::R0, "R_FBT", &num(c.r_fbt), Some(LEFT), &[], &["OUT", "FB"]);
    let rb = s.part(Sym::Res, at(-16, 160), Rot::R0, "R_FBB", &num(c.r_fbb), Some(LEFT), &[], &["FB", "PGND"]);
    let fb = at(0, 144);
    s.wire(&[rt[1], fb, rb[0]]);
    s.flag(rb[1], "PGND");
    s.stub(fb, "FB", -96);
    s.stub(rt[0], "OUT", -96);
    amplifier(
        s,
        o,
        "COMP",
        ("B_EA", &format!("I=limit({}*(V(FB,PGND)-{}),{},{})", num(c.voltage.gm), num(c.v_ref), num(-c.voltage.gm * 2.0), num(c.voltage.gm * 2.0))),
        ("R_VZ", "C_VZ", c.voltage.r_z, c.voltage.c_z, c.voltage.c_p),
        ("B_CLV", "I=0.1*(max(V(COMP,PGND)-{eamax},0)-max(-V(COMP,PGND),0))"),
    );
}

fn rload(e: &Export, closed: bool) -> f64 {
    let r = e.spec.vout * e.spec.vout / (e.spec.pout * e.load.max(0.01));
    if closed { r / (1.0 - e.step).max(0.05) } else { r }
}

/// Parameters shared by both files.
fn params(e: &Export, closed: bool) -> Vec<String> {
    let c = &e.ctl;
    let pf = e.spec.pout / e.spec.vout;
    let mut v = vec![
        format!(".param fsw={} tsw={{1/fsw}} vac={} fline={} vbr={}", num(e.spec.fsw), num(e.vac), num(e.spec.f_line), num(e.spec.v_bridge)),
        format!(".param vgs={} vm={} dmax={} rs={} ipkf={} fvin={}", num(e.vgs), num(c.v_ramp), num(D_MAX), num(c.rs), num(e.ipk_full), num(F_VIN)),
        format!(".param veafull={} eamax={{{}*veafull}} vea0={}", num(c.v_ea_full), num(EA_MAX_RATIO), num(vea_start(e, closed))),
        format!(".param l_lisn={}", if closed { "1u".to_string() } else { "50u".to_string() }),
    ];
    if closed {
        let i = e.step * pf * e.load;
        v.push(format!(".param rload={} istep={}", num(rload(e, true)), num(i)));
    } else {
        v.push(format!(".param rload={}", num(rload(e, false))));
    }
    v
}

fn models(e: &Export) -> Vec<String> {
    let mut m = vec![
        vdmos_card("QMAIN", &e.fet, e.i_pk, e.vgs, e.rds_hot, e.spec.vout + e.spec.vf),
        format!(".model DRECT D(Vfwd={} Ron={})", num(e.diode_vf), num(e.diode_rd.max(1e-3))),
        ".model DBR D(Vfwd={vbr/2} Ron=50m)".to_string(),
    ];
    let f = &e.filter;
    for k in 0..stages(f) {
        if stage_parts(f, k).1 > 0.0 {
            m.push(format!("K{} L_CM{} L_CM{} 1", k + 1, 2 * k + 1, 2 * k + 2));
        }
    }
    m
}

fn draw_power(e: &Export, closed: bool) -> (Sheet, i32) {
    let mut s = Sheet::default();
    let (mut rp, mut rn, mut pgnd) = (Vec::new(), Vec::new(), Vec::new());
    let x0 = input_block(&mut s, e, &mut rp, &mut rn, &mut pgnd);
    stage_block(&mut s, e, x0, closed, &mut rp, &mut pgnd);
    s.rail(YB, &rp);
    s.rail(YG, &rn);
    s.rail(YG, &pgnd);
    (s, x0)
}

/// V_ea at the start: the multiplier input for the load the run starts at (the closed loop starts at (1 − step) of the
/// slider load, L9).
fn vea_start(e: &Export, closed: bool) -> f64 {
    e.ctl.v_ea_full * e.load * if closed { 1.0 - e.step } else { 1.0 }
}

fn ic_line(e: &Export, closed: bool, extra: &[String]) -> String {
    let vea = num(vea_start(e, closed));
    let mut ic = vec![format!("V(OUT)={}", num(e.spec.vout)), "V(PGND)=0".to_string(), format!("V(COMP)={vea}"), format!("V(CA)={}", num(0.9 * e.ctl.v_ramp))];
    if closed {
        ic.push(format!("V(COMPX)={vea}"));
    }
    ic.extend(extra.iter().cloned());
    format!(".ic {}", ic.join(" "))
}

fn draw_open_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, false);
    driver_block(&mut s, e, (x0, YG + 288));
    let y1 = s.bottom() + 480;
    current_block(&mut s, e, (0, y1));
    pwm_block(&mut s, (1840, y1), false);
    let mut d = params(e, false);
    d.push(format!(".param tstop={{{}/fline}} dtmax={}", num(OPEN_CYCLES), num(OPEN_DT_MAX)));
    d.extend(models(e));
    d.push(ic_line(e, false, &[]));
    d.push(".tran 0 {tstop} 0 {dtmax}".into());
    let texts = vec![
        directive(&d),
        comment(&[
            "Open Power Designer: boost PFC, voltage loop open (V_ea held at the operating point's value, the current loop closed). Generated; edit the .param lines.",
            &format!("Operating point: {} V RMS, {} Hz, load {} % (the app's sliders; losses fed back when that is on). Run: {} line cycles, maximum step dtmax (needed for the emissions; the run takes minutes).", num(e.vac), num(e.spec.f_line), num(e.load * 100.0), num(OPEN_CYCLES)),
            "Plot: I(L1), V(OUT,PGND) (bus), V(SW,PGND), the line current I(L_LISN_L); power factor and distortion from the FFT of the line current.",
            "Conducted emissions: FFT of V(MEAS_L) and V(MEAS_N) (LISN 50 ohm) over the last cycles.",
            "Chassis / earth = 0, converter return = PGND; RP, RN: rectified rails, the sense resistor R_S sits between RN and PGND (V(PGND,RN) = R_S x inductor current).",
            "Models: LTspice generic elements from the app's values (design/pfc_ltspice.md); made-up or GUESS values stay so.",
            ";.lib <vendor FET / diode models>   (then set M_MAIN's or D_R's value to the model name)",
        ]),
    ];
    let y = s.bottom() + 160;
    put_texts(&mut s, (-560, y), &texts);
    s
}

fn draw_closed_loop(e: &Export) -> Sheet {
    let (mut s, x0) = draw_power(e, true);
    driver_block(&mut s, e, (x0, YG + 288));
    let y1 = s.bottom() + 480;
    current_block(&mut s, e, (0, y1));
    pwm_block(&mut s, (1840, y1), true);
    let y2 = s.bottom() + 480;
    voltage_block(&mut s, e, (0, y2));
    let fcv = e.f_cv.unwrap_or(10.0);
    let trec = (4.0 / fcv).clamp(0.08, 0.5);
    let mut d = params(e, true);
    d.push(format!(".param step={} tstep={{{}/fline}} tstop={{tstep+{}}}", num(e.step), num(STEP_CYCLES), num(trec)));
    d.extend(models(e));
    d.push(ic_line(e, true, &[format!("V(FB)={}", num(e.ctl.v_ref))]));
    d.push(".tran 0 {tstop}".into());
    let texts = vec![
        directive(&d),
        comment(&[
            "Open Power Designer: boost PFC, closed loop (average current mode, gm voltage amplifier). Generated; edit the .param lines.",
            &format!(
                "Operating point: {} V RMS, load {} % (the app's sliders); the load steps from {} % to {} % at tstep and back at 2*tstep.",
                num(e.vac),
                num(e.load * 100.0),
                num(e.load * (1.0 - e.step) * 100.0),
                num(e.load * 100.0)
            ),
            &format!(
                "Loops (tab 7): current crossover {}, voltage crossover {}. The voltage loop is slow: the run is long (tstop); lower fsw or tstop to shorten it.",
                e.f_ci.map_or("not found".into(), |f| format!("{}Hz", num(f))),
                e.f_cv.map_or("not found".into(), |f| format!("{}Hz", num(f)))
            ),
            "The LISN inductors are the parameter l_lisn (1u here: the standard's 50u rings with the filter and the bus bank); set l_lisn=50u for conducted emissions (FFT of V(MEAS_L), V(MEAS_N)).",
            "No FRA: the loops are checked by tab 7's Bode plots (the 2 x line frequency bus ripple makes a swept measurement slow and noisy).",
            ";.lib <vendor models>   (FET, diode, controller: replace the generic parts)",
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
         <h1>{t}: LTspice files</h1><p>Boost PFC, made at the app's operating point: {} V RMS, {} Hz, load {} %.</p>",
        num(e.vac),
        num(e.spec.f_line),
        num(e.load * 100.0),
        t = esc(title)
    );
    let rows = [
        ("Open loop", open_file, "voltage loop opened (V_ea fixed), current loop closed; .tran over four line cycles"),
        ("Closed loop", closed_file, "both loops closed, gm voltage amplifier and network, a load step; .tran (long)"),
    ];
    h.push_str("<table><tr><th>File</th><th>Name</th><th>Contents</th></tr>");
    for (a, b, c) in rows {
        let _ = write!(h, "<tr><td>{a}</td><td><code>{}</code></td><td>{c}</td></tr>", esc(b));
    }
    h.push_str("</table><h2>Parts and values</h2><ul>");
    let items = [
        format!("Inductor L1 = {} with Rser {} (copper loss / I_rms²){}.", num(e.l), num(e.l_r), e.r_core.map_or(String::new(), |r| format!(", core loss as R_CORE = {} across it", num(r)))),
        format!("Boost FET M_MAIN: VDMOS fitted to {} (tab 4), gate resistor {}; boost diode D_R: Vfwd {} V, Ron {}.", esc(&e.fet.name), num(e.rg), num(e.diode_vf), num(e.diode_rd)),
        format!("Bridge D_B1-D_B4: {} V per pair of diodes (tab 1). Sense resistor R_S = {} between RN and PGND.", num(e.spec.v_bridge), num(e.ctl.rs)),
        "Input filter and LISNs as tab 8 (a second stage when it is on); film capacitor C_HF across the bridge output; bus bank as tab 5 (C × count, ESR / count, ESL / count); resistive load.".to_string(),
        format!("Current loop: the reference voltage is R_S x I_pk,full x (V_ea / V_ea,full) x v_rect / (√2 x Vac), the amplifier is the tab 7 type II network (R_CI {}), the PWM a sawtooth of {} V.", num(e.ctl.current.r_in), num(e.ctl.v_ramp)),
        "Plot I(L1), V(OUT,PGND), V(SW,PGND), the line current I(L_LISN_L); conducted emissions: FFT of V(MEAS_L) and V(MEAS_N).".to_string(),
    ];
    for i in items {
        let _ = write!(h, "<li>{i}</li>");
    }
    h.push_str("</ul><h2>Limits</h2><ul><li>Average current control by behavioural blocks: no amplifier poles, no multiplier non-linearity, no soft start; the reference uses the rectified voltage as it is (no low-pass).</li>\
        <li>Swinging inductance (powder cores, parts): one fixed value, the one the stage runs at.</li>\
        <li>The open loop holds V_ea at its operating-point value: the bus drifts slowly if the losses differ from the tab 6 estimate.</li>\
        <li>No FRA: tab 7's Bode plots are the loop reference.</li></ul></body></html>");
    h
}

/// The inductor's series and core-loss resistances at a line voltage, from its copper and core losses (W).
pub fn inductor_resistances(spec: &Spec, l: f64, vac: f64, copper: f64, core: f64) -> (f64, Option<f64>) {
    let o = pfc::operate(spec, l, vac);
    let i2 = o.inductor.rms * o.inductor.rms;
    let pts = pfc::line_points(spec, l, vac, 90);
    let vo = spec.vout + spec.vf;
    let n = pts.len().max(1) as f64;
    // Ripple voltage across the inductor: v during the on time, v − (Vout + Vf) during the off time; RMS² per period.
    let v2 = pts.iter().map(|p| p.vin * p.vin * p.duty + (vo - p.vin) * (vo - p.vin) * (1.0 - p.duty)).sum::<f64>() / n;
    (if i2 > 0.0 { copper / i2 } else { 0.0 }, (core > 1e-9 && v2 > 0.0).then(|| v2 / core))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pfc_capacitors as pcap;
    use crate::pfc_switching as psw;

    pub(crate) fn export() -> Export {
        let spec = Spec { vac_min: 90.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 600.0, fsw: 65e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 };
        let l = pfc::suggest_l(&spec);
        let sw = psw::Build::new(&spec);
        let caps = pcap::Build::new(&spec, 2);
        let mut ctl = pc::Build::new(spec.vout);
        let st = pc::Stage::new(&spec, l, &caps, 300.0);
        ctl = pc::suggest(&st, &ctl).build;
        let vac = spec.vac_min;
        let filter = pe::Build { emi: crate::emi::Build { l_dm: 330e-6, l_cm: 39e-3, ..pe::Build::default().emi }, ..pe::Build::default() };
        let o = pfc::operate(&spec, l, vac);
        Export {
            ipk_full: o.ipk,
            i_pk: o.inductor.max,
            vac,
            load: 1.0,
            l,
            l_r: 0.1,
            r_core: Some(30e3),
            filter,
            bus: caps.bank.parts.clone(),
            rds_hot: sw.fet.rds_on * sw.rds_hot_factor,
            fet: sw.fet.clone(),
            vgs: sw.vgs,
            rg: sw.rg,
            diode_vf: sw.diode.vf,
            diode_rd: sw.diode.rd,
            f_ci: pc::current_loop(&st, &ctl, l, 200).1.fc,
            f_cv: pc::voltage_loop(&st, &ctl, 1.0, 200).1.fc,
            step: 0.5,
            ctl,
            spec,
        }
    }

    /// Writes the verification schematics (high line; two-stage filter at low line) to the folder in OPD_PFC_OUT.
    /// Run: OPD_PFC_OUT=<dir> cargo test -p opd-core --lib write_verification_sheets -- --ignored
    #[test]
    #[ignore]
    fn write_verification_sheets() {
        let Ok(dir) = std::env::var("OPD_PFC_OUT") else { return };
        let mut hi = export();
        hi.vac = 265.0;
        let o = pfc::operate(&hi.spec, hi.l, hi.vac);
        hi.ipk_full = o.ipk;
        hi.i_pk = o.inductor.max;
        std::fs::write(format!("{dir}/pfc_high_open.asc"), open_loop(&hi)).unwrap();
        let mut two = export();
        two.filter.emi.l_dm = 27e-6;
        two.filter.emi.l_cm = 4.7e-3;
        two.filter.second = Some(pe::Second { l_dm: 27e-6, l_cm: 4.7e-3, ..Default::default() });
        std::fs::write(format!("{dir}/pfc_two_open.asc"), open_loop(&two)).unwrap();
        std::fs::write(format!("{dir}/pfc_low_open.asc"), open_loop(&export())).unwrap();
        std::fs::write(format!("{dir}/pfc_low_closed.asc"), closed_loop(&export())).unwrap();
        std::fs::write(format!("{dir}/pfc_high_closed.asc"), closed_loop(&hi)).unwrap();
        std::fs::write(format!("{dir}/pfc_two_closed.asc"), closed_loop(&two)).unwrap();
    }

    /// Prints the current loop of the verification design with an ideal source and behind the filter (D12 of pfc_control.md),
    /// at a few frequencies, for the DC-input FRA check in LTspice.
    #[test]
    #[ignore]
    fn print_current_loop_with_filter() {
        let e = export();
        let caps = crate::pfc_capacitors::Build::new(&e.spec, 2);
        let st = pc::Stage::new(&e.spec, e.l, &caps, 300.0);
        let zs = |f: f64| pe::z_out(&e.filter, f);
        let (ip, im) = pc::current_loop(&st, &e.ctl, e.l, 400);
        let (fp, fm) = pc::current_loop_src(&st, &e.ctl, e.l, 400, &zs);
        let sb = pc::suggest_behind(&st, &pc::Build::new(e.spec.vout), &zs);
        let (_, sm) = pc::current_loop_src(&st, &sb.build, e.l, 400, &zs);
        println!("suggest_behind parts: r_in {} r_z {} c_z {:e} c_p {:e}", sb.build.current.r_in, sb.build.current.r_z, sb.build.current.c_z, sb.build.current.c_p);
        let (np, _) = pc::current_loop_src(&st, &sb.build, e.l, 400, &zs);
        for w in np.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if (a.loop_db >= 0.0) != (b.loop_db >= 0.0) {
                println!("new crossing {} near {:.0} Hz, phase margin {:.1} deg", if b.loop_db < 0.0 { "down" } else { "up" }, a.f, 180.0 + a.loop_deg);
            }
        }
        for w in np.windows(2).filter(|w| w[0].f > 9.5e3 && w[0].f < 17e3).step_by(2) {
            println!("new {:8.0} Hz {:6.2} dB {:7.1} deg", w[0].f, w[0].loop_db, 180.0 + w[0].loop_deg);
        }
        println!("suggest_behind: fci {:.0} Hz limited {} -> fc {:?} pm {:?} gm {:?}", sb.fci, sb.filter_limited, sm.fc, sm.pm, sm.gm);
        println!("L {:.4e} ctl rs {} r_in {} r_z {} c_z {} c_p {}", e.l, e.ctl.rs, e.ctl.current.r_in, e.ctl.current.r_z, e.ctl.current.c_z, e.ctl.current.c_p);
        println!("ideal    fc {:?} pm {:?} gm {:?}", im.fc, im.pm, im.gm);
        println!("filtered fc {:?} pm {:?} gm {:?}", fm.fc, fm.pm, fm.gm);
        for w in fp.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if (a.loop_db >= 0.0) != (b.loop_db >= 0.0) {
                let x = a.loop_db / (a.loop_db - b.loop_db);
                println!("filtered crossing {} at {:.0} Hz, phase margin {:.1} deg", if b.loop_db < 0.0 { "down" } else { "up" }, a.f * (b.f / a.f).powf(x), 180.0 + a.loop_deg + x * (b.loop_deg - a.loop_deg));
            }
        }
        for w in fp.windows(2).filter(|w| w[0].f > 10e3 && w[0].f < 17e3) {
            println!("{:8.0} Hz filtered {:6.2} dB {:7.1} deg", w[0].f, w[0].loop_db, 180.0 + w[0].loop_deg);
        }
        for (a, b) in ip.iter().zip(&fp).step_by(20) {
            println!("{:9.1} Hz ideal {:7.2} dB {:8.1} deg | filter {:7.2} dB {:8.1} deg", a.f, a.loop_db, a.loop_deg, b.loop_db, b.loop_deg);
        }
    }

    /// Prints the tab 7 load-step model (D11) for the closed-loop verification design (50 % to 100 % at 90 V).
    #[test]
    #[ignore]
    fn print_load_step_model() {
        let e = export();
        let caps = pcap::Build::new(&e.spec, 2);
        let st = pc::Stage::new(&e.spec, e.l, &caps, 300.0);
        println!("C {:e} ripple_pp {} fcv {:?} ctl {:?}", st.c, st.ripple_pp, e.f_cv, e.ctl.voltage);
        println!("{:?}", pc::load_step(&st, &e.ctl, 0.5, 1.0));
    }

    /// Prints tab 8's predicted levels (dBuV RMS, one line to earth) for the verification sheets' operating points.
    #[test]
    #[ignore]
    fn print_tab8_levels() {
        let e = export();
        let sw = psw::Build::new(&e.spec);
        let caps = pcap::Build::new(&e.spec, 2);
        let _ = caps;
        for (name, vac, two) in [("single 90 V", 90.0, false), ("two-stage 90 V", 90.0, true), ("single 265 V", 265.0, false)] {
            let mut f = e.filter.clone();
            if two {
                f.emi.l_dm = 27e-6;
                f.emi.l_cm = 4.7e-3;
                f.second = Some(pe::Second { l_dm: 27e-6, l_cm: 4.7e-3, ..Default::default() });
            }
            let t_edge = psw::evaluate(&e.spec, e.l, &sw, vac).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
            let src = pe::sources(&e.spec, e.l, vac, t_edge, 500e3);
            println!("{name}: t_edge {t_edge:e}");
            for l in pe::spectrum(&src, &f) {
                println!("  {:.0} kHz  dm {:.1}  cm {:.1}  total {:.1}", l.f / 1e3, l.dm, l.cm, l.total);
            }
        }
    }

    #[test]
    #[ignore]
    fn print_dm_transfer() {
        let e = export();
        let mut two = e.filter.clone();
        two.emi.l_dm = 27e-6;
        two.emi.l_cm = 4.7e-3;
        two.second = Some(pe::Second { l_dm: 27e-6, l_cm: 4.7e-3, cy: 1.1e-9, ..Default::default() });
        for (name, f) in [("single", &e.filter), ("two", &two)] {
            let v: Vec<String> = (1..=7).map(|k| format!("{:.1}", 20.0 * (pe::dm_transfer(f, k as f64 * 65e3).abs() * 1e6).log10())).collect();
            println!("{name} dm transfer dBuV/A: {}", v.join(" "));
        }
    }

    #[test]
    fn schematics_are_connected() {
        let mut e = export();
        for second in [false, true] {
            e.filter.second = second.then(|| pe::Second { l_dm: 27e-6, l_cm: 4.7e-3, ..Default::default() });
            let p = drawing_problems(&e);
            assert!(p.is_empty(), "second {second}: {p:#?}");
            let (o, c) = (open_loop(&e), closed_loop(&e));
            assert!(o.starts_with("Version 4") && c.contains("B_EA") && !o.contains("B_EA"));
            assert!(o.contains("V_EA") && !c.contains("V_EA"));
            assert_eq!(c.contains("L_CM3"), second);
        }
    }

    #[test]
    fn partial_filters_are_connected() {
        for (l_dm, l_cm, cy) in [(0.0, 0.0, 0.0), (0.0, 0.0, 4.7e-9), (0.0, 100e-6, 4.7e-9), (10e-6, 0.0, 4.7e-9)] {
            let mut e = export();
            e.filter.emi.l_dm = l_dm;
            e.filter.emi.l_cm = l_cm;
            e.filter.emi.cy = cy;
            e.filter.emi.cx = 0.0;
            e.filter.c_hf = 0.0;
            let p = drawing_problems(&e);
            assert!(p.is_empty(), "{l_dm} {l_cm} {cy}: {p:#?}");
        }
    }

    /// Nodes named in V(...) that carry no label on the sheet.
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
    fn every_named_node_exists_and_text_reads_clearly() {
        let e = export();
        for asc in [open_loop(&e), closed_loop(&e)] {
            let missing = unnamed_nodes(&asc);
            assert!(missing.is_empty(), "{missing:?}");
            let t = crate::ltspice::text_overlaps(&asc);
            assert!(t.is_empty(), "{t:#?}");
        }
    }

    #[test]
    fn resistances_of_the_inductor() {
        let e = export();
        let (r, rc) = inductor_resistances(&e.spec, e.l, e.vac, 1.0, 0.5);
        assert!(r > 0.0 && rc.unwrap() > 0.0);
        assert_eq!(inductor_resistances(&e.spec, e.l, e.vac, 0.0, 0.0).1, None);
    }

    /// With OPD_LTSPICE=<LTspice.exe>: LTspice turns both files, with and without the line filter, into netlists.
    #[test]
    #[ignore]
    fn ltspice_netlists() {
        let e = export();
        let mut n = e.clone();
        n.filter.emi.cx = 0.0;
        n.filter.emi.l_dm = 0.0;
        n.filter.emi.l_cm = 0.0;
        n.filter.emi.cy = 0.0;
        crate::ltspice::netlist_files(
            "pfc",
            vec![
                ("pfc_open".into(), open_loop(&e)),
                ("pfc_closed".into(), closed_loop(&e)),
                ("pfc_nofilter_open".into(), open_loop(&n)),
                ("pfc_nofilter_closed".into(), closed_loop(&n)),
            ],
        );
    }

    /// With OPD_ASC_DIR=<dir>: write both files (to open them in LTspice).
    #[test]
    fn write_files() {
        let Ok(dir) = std::env::var("OPD_ASC_DIR") else { return };
        let e = export();
        std::fs::write(std::path::Path::new(&dir).join("pfc.open.asc"), open_loop(&e)).unwrap();
        std::fs::write(std::path::Path::new(&dir).join("pfc.closed.asc"), closed_loop(&e)).unwrap();
        // The same stage without the line filter (to check the loops from a stiff source).
        let mut n = e.clone();
        n.filter.emi.cx = 0.0;
        n.filter.emi.l_dm = 0.0;
        n.filter.emi.l_cm = 0.0;
        n.filter.emi.cy = 0.0;
        std::fs::write(std::path::Path::new(&dir).join("pfc.nofilter.open.asc"), open_loop(&n)).unwrap();
        std::fs::write(std::path::Path::new(&dir).join("pfc.nofilter.closed.asc"), closed_loop(&n)).unwrap();
    }
}
