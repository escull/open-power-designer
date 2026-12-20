// SPDX-License-Identifier: GPL-3.0-or-later
//! LTspice export of the non-isolated stages (slice 2, tab 9): an open-loop and a closed-loop schematic (.asc) of
//! the buck, synchronous buck, boost, inverting buck-boost, SEPIC, Ćuk or Zeta with the parts of tabs 3-8, drawn in the textbook style
//! of the flyback's export (`ltspice.rs`, whose sheet, symbols and drawing check it uses). Design note
//! `design/ni_ltspice.md` (assumptions T1-T10).
//!
//! - Input: DC source, two LISNs (50 Ω ∥ the standard's inductance), the tab 8 filter, the tab 5 input bank with
//!   the damping branch; BUS and PGND rails. SPICE ground 0 is chassis / earth; PGND is the converter's return.
//! - Stage: main FET (VDMOS fitted to the tab 4 values), diode or synchronous FET (with the tab 4 dead times),
//!   the inductor at the inductance the stage runs at with its copper and core-loss resistances, the tab 5 output
//!   bank, the load; current-sense resistor in the switch path in current mode.
//! - Open loop: the gate signal at the operating point's duty. Closed loop: behavioural PWM (peak current or
//!   voltage mode, as tab 7), the tab 7 error amplifier (gm or op-amp) and network, FRA between the output and the
//!   divider, a load step.

use std::fmt::Write as _;

use crate::capacitors::CapPart;
use crate::ltspice::{open_dt_max, comment, directive, num, put_texts, vdmos_card, Rot, Sheet, Sym, ABOVE_H, EA_GAIN, LEFT, LEFT_SRC, P, T_BLANK, V_PULLUP};
use crate::ni_control::{self as nctl, Amp, Mode};
use crate::ni_emi;
use crate::rectifier::Kind;
use crate::switching::Fet;
use crate::topology::Topology;

/// Everything the two schematics need, in the app's values at the sliders' operating point.
#[derive(Debug, Clone)]
pub struct Export {
    pub topology: Topology,
    pub fsw: f64,
    pub vin: f64,
    /// Output magnitude (V), full-load current (A) and the slider load (fraction).
    pub vout: f64,
    pub iout: f64,
    pub load: f64,
    pub duty: f64,
    /// Peak inductor current and the switch's off-state voltage at the point (for the FET model fit).
    pub i_pk: f64,
    pub v_off: f64,
    /// Average inductor current at the point (A), for the start values (T6).
    pub i_l: f64,
    /// Inductance the stage runs at, its series resistance (copper loss / I_rms²) and the parallel core-loss
    /// resistance (`None`: no core loss).
    pub l: f64,
    pub l_r: f64,
    pub r_core: Option<f64>,
    pub filter: ni_emi::Build,
    pub input: Vec<CapPart>,
    pub output: Vec<CapPart>,
    pub fet: Fet,
    pub rds_hot: f64,
    pub vgs: f64,
    pub rg: f64,
    pub kind: Kind,
    pub diode_vf: f64,
    pub diode_rd: f64,
    pub sync: Fet,
    pub sync_rds_hot: f64,
    pub sync_vgs: f64,
    pub dead_on: f64,
    pub dead_off: f64,
    pub ctl: nctl::Build,
    /// COMP at the operating point (V), the tab 7 crossover (Hz), the load step (fraction of the slider load).
    pub comp0: f64,
    pub f_cross: Option<f64>,
    pub step: f64,
    /// The SEPIC's extra parts (topology [`Topology::Sepic`]): L2, C1 and the coupling; `None` for the other stages.
    pub sepic: Option<Sepic>,
}

/// What a SEPIC adds to the boost-like stage of [`Export`]: the second winding, the coupling capacitor and the coupling of the two windings
/// (`k`: one coupled inductor, `K1 L1 L2 k` with both dots at the ends that are positive during the on-time; `None`: separate inductors).
/// `Export::l` / `l_r` / `r_core` describe L1.
#[derive(Debug, Clone)]
pub struct Sepic {
    pub l2: f64,
    pub l2_r: f64,
    pub r_core2: Option<f64>,
    /// Average current of L2 (A), for its start value.
    pub i_l2: f64,
    /// C1: the whole bank as one capacitor, its ESR and ESL.
    pub c1: f64,
    pub c1_esr: f64,
    pub c1_esl: f64,
    pub k: Option<f64>,
    /// Damping branch across C1 (R_D in series with C_D), if the design has one.
    pub damper: Option<crate::sepic::Damper>,
}

/// Error amplifier output current limit (gm amplifier) as a multiple of g_m (A per A/V, i.e. a ±1 V input swing).
/// The LISN inductance in the closed-loop file (H), the parameter `l_lisn`. The standard's 50 µH against a small input
/// bank resonates (buck 18 V, 9.4 µF: 7 kHz) and the converter's negative input resistance excites it: the output
/// swung 10.6 to 13 V at about 9 kHz while the loop itself, with the LISN shorted, held 12 V through the load step
/// (found 2026-10-29). The loop is checked from a stiff source; set `l_lisn=50u` for emissions or the interaction. Not
/// 1 µH: its 52 kHz resonance with the 9.4 µF bank (Q ≈ 11 against the 30 mΩ ESR) still disturbed COMP and the inductor
/// current near the crossover; 10 nH keeps the resonance above 1 MHz at about the ESR in impedance.
pub(crate) const CLOSED_LISN: f64 = 10e-9;

const EA_SWING: f64 = 1.0;
/// Output resistance of the gm amplifier (T12): DC gain gm·R_EAO = 120 dB at 1 mS, its pole far below 0.01 Hz.
const EA_RO: f64 = 1e9;
const MIN_PERIODS: f64 = 300.0;
const OPEN_MAX_PERIODS: f64 = 1000.0;

/// The rails' y (BUS, PGND), the switch-node row and the line rows of the input.
const YB: i32 = -112;
const YG: i32 = 528;
const YS: i32 = 96;
/// How far right of a high-side switch its row carries the SW label (clear of the FET's name and model).
const X_SW: i32 = 128;
const LINE_Y: i32 = 16;
const NEG_Y: i32 = 304;

/// COMP at an operating point, for the closed loop's start (T6): current mode a_cs·(R_s·I_pk + S_e·t_on), voltage
/// mode D·V_m.
pub fn comp_at(ctl: &nctl::Build, p: &crate::nonisolated::Point) -> f64 {
    match ctl.mode {
        Mode::PeakCurrent => ctl.a_cs * (ctl.rs * p.inductor.max + ctl.se * p.t_on),
        Mode::Voltage => p.duty * ctl.v_ramp,
    }
}

/// The topology name for the LTspice files and their help page: lower case and plain ASCII (the files carry no accented letters).
fn ascii_name(t: Topology) -> String {
    t.name().to_lowercase().replace('ć', "c")
}

/// The converters with a negative output (a level shift for the feedback, the load step the other way).
fn inverting(t: Topology) -> bool {
    matches!(t, Topology::InvertingBuckBoost | Topology::Cuk)
}

fn high_side(t: Topology) -> bool {
    !matches!(t, Topology::Boost | Topology::Sepic | Topology::Cuk)
}

/// Net the main FET's source sits on (the boost's sense node in current mode), and the synchronous FET's source.
fn main_source(t: Topology, mode: Mode) -> &'static str {
    match (high_side(t), mode) {
        (true, _) => "SW",
        (false, Mode::PeakCurrent) => "CSN",
        (false, Mode::Voltage) => "PGND",
    }
}
fn sync_source(t: Topology) -> &'static str {
    match t {
        Topology::Buck | Topology::SyncBuck => "PGND",
        Topology::Boost => "SW",
        _ => "OUT",
    }
}

fn fitted_sync(e: &Export) -> bool {
    e.kind == Kind::Sync || e.topology == Topology::SyncBuck
}

/// Input side (as the flyback's `input_block`, without the bridge): DC source, LISN per line, line-side capacitor,
/// CM choke with its damping branch, DM inductance half per line, Y capacitors, the input bank and the damping
/// branch. Returns the x where the stage starts and the BUS / PGND junctions. In the closed-loop file (`closed`) the
/// LISN inductors are the parameter `l_lisn` ([`CLOSED_LISN`]), not the standard's value (see there). (Shared with the
/// forward family.)
pub(crate) fn input_block(s: &mut Sheet, f: &ni_emi::Build, input: &[CapPart], bus: &mut Vec<i32>, pgnd: &mut Vec<i32>, closed: bool) -> i32 {
    let (l, n) = (LINE_Y, NEG_Y);
    // Without a DM inductor the nodes after the line side (or after the CM choke) are BUS and PGND themselves, so
    // they carry those names; the wires to the rails must not join two differently named nets.
    let no_dm = f.l_dm <= 0.0;
    let (line_p, line_n) = if no_dm && f.l_cm <= 0.0 { ("BUS", "PGND") } else { ("LINE_P", "LINE_N") };
    let (cm_p, cm_n) = if no_dm { ("BUS", "PGND") } else { ("CM_P", "CM_N") };
    let lisn = if closed { "{l_lisn}".to_string() } else { num(f.standard.lisn_l()) };
    s.text((-560, YB - 96), &format!(";INPUT: DC source, LISN per line (measure V(MEAS_P), V(MEAS_N); {}), tab 8 filter, tab 5 input bank", f.standard.name()));
    let src = s.part(Sym::Bv, (0, 0), Rot::R0, "B_IN", "V=vin", Some(LEFT_SRC), &[], &["SRC_P", "0"]);
    s.wire(&[src[1], (0, n), (0, n + 32)]);
    s.flag((0, n + 32), "0");
    let lp = s.two(Sym::Ind2, (192, l - 16), Rot::R90, "L_LISN_P", &lisn, line_p, "SRC_P");
    let ln = s.two(Sym::Ind2, (192, n - 16), Rot::R90, "L_LISN_N", &lisn, line_n, "0");
    s.wire(&[src[0], lp[1]]);
    s.wire(&[(0, n), ln[1]]);
    for (tag, y) in [("P", l), ("N", n)] {
        let (line, meas) = (if tag == "P" { line_p } else { line_n }.to_string(), format!("MEAS_{tag}"));
        let c = s.two(Sym::Cap, (272, y), Rot::R0, &format!("C_LISN_{tag}"), "100n", &line, &meas);
        let rr = s.part(Sym::Res, (272, y + 64), Rot::R0, &format!("R_LISN_{tag}"), "50", Some(LEFT), &[], &[&meas, "0"]);
        s.wire(&[c[1], rr[0]]);
        s.stub(rr[0], &meas, 96);
        s.flag(rr[1], "0");
    }
    s.wire(&[lp[0], (288, l), (496, l)]);
    s.wire(&[ln[0], (288, n), (496, n)]);
    if f.c_line > 0.0 {
        let cx = s.part(Sym::Cap, (480, 128), Rot::R0, "C_LINE", &num(f.c_line), None, &[("SpiceLine", format!("Rser={}", num(f.c_line_esr.max(1e-3))))], &[line_p, line_n]);
        s.wire(&[(496, l), cx[0]]);
        s.wire(&[cx[1], (496, n)]);
    }
    let (l1, n1) = if f.l_cm > 0.0 {
        let cm1 = s.two(Sym::Ind2, (720, l - 16), Rot::R90, "L_CM1", &num(f.l_cm), cm_p, line_p);
        let cm2 = s.two(Sym::Ind2, (720, n - 16), Rot::R90, "L_CM2", &num(f.l_cm), cm_n, line_n);
        // Damping of the choke's resonance with the Y capacitors (core loss, as the flyback's export; T5).
        let c_cm = (2.0 * f.cy + f.c_par).max(1e-12);
        let rcmd = s.part(Sym::Res, (720, l - 112), Rot::R90, "R_CMD", &num(2.0 * (f.l_cm / c_cm).sqrt()), Some(ABOVE_H), &[], &["CMD", line_p]);
        let lcmd = s.part(Sym::Ind2, (848, l - 112), Rot::R90, "L_CMD", &num(2.0 * f.l_cm), Some(ABOVE_H), &[], &[cm_p, "CMD"]);
        s.wire(&[(496, l), cm1[1]]);
        s.wire(&[(496, n), cm2[1]]);
        s.wire(&[cm1[1], rcmd[1]]);
        s.wire(&[rcmd[0], lcmd[1]]);
        s.wire(&[lcmd[0], (832, l)]);
        s.wire(&[cm1[0], (832, l)]);
        s.wire(&[cm2[0], (832, n)]);
        (cm_p, cm_n)
    } else {
        s.wire(&[(496, l), (832, l)]);
        s.wire(&[(496, n), (832, n)]);
        (line_p, line_n)
    };
    // Tab 8's DM inductance is for both lines together: half in each line.
    let (l2, n2) = if f.l_dm > 0.0 {
        let line = format!("Rser={}", num((0.5 * f.l_dm_dcr).max(1e-3)));
        let dm1 = s.part(Sym::Ind2, (1008, l - 16), Rot::R90, "L_DM1", &num(0.5 * f.l_dm), None, &[("SpiceLine", line.clone())], &["BUS", l1]);
        let dm2 = s.part(Sym::Ind2, (1008, n - 16), Rot::R90, "L_DM2", &num(0.5 * f.l_dm), None, &[("SpiceLine", line)], &["PGND", n1]);
        s.wire(&[(832, l), dm1[1]]);
        s.wire(&[dm1[0], (1088, l)]);
        s.wire(&[(832, n), dm2[1]]);
        s.wire(&[dm2[0], (1088, n)]);
        ("BUS", "PGND")
    } else {
        s.wire(&[(832, l), (1088, l)]);
        s.wire(&[(832, n), (1088, n)]);
        (l1, n1)
    };
    // Without a DM inductor the filter nodes are BUS and PGND themselves.
    let (pnet, nnet) = if f.l_dm > 0.0 { (l2, n2) } else { ("BUS", "PGND") };
    if f.cy > 0.0 {
        for (k, (y, net)) in [(l, pnet), (n, nnet)].into_iter().enumerate() {
            let c = s.two(Sym::Cap, (1072, y), Rot::R0, &format!("C_Y{}", k + 1), &num(f.cy), net, "0");
            s.wire(&[c[1], (1088, y + 96)]);
            s.flag((1088, y + 96), "0");
        }
    }
    // To the rails: the positive line up to BUS, the return line down to PGND.
    let (xa, xb) = (1248, 1408);
    s.wire(&[(1088, l), (xa, l), (xa, YB)]);
    s.wire(&[(1088, n), (xb, n), (xb, YG)]);
    bus.push(xa);
    pgnd.push(xb);
    s.flag((xa, YB), "BUS");
    s.flag((xb, YG), "PGND");
    let mut x = 1632;
    for (k, p) in input.iter().enumerate() {
        let c = s.bank((x - 16, 128), &format!("C_IN{}", k + 1), p, "BUS", "PGND");
        s.wire(&[(x, YB), c[0]]);
        s.wire(&[c[1], (x, YG)]);
        bus.push(x);
        pgnd.push(x);
        x += 192;
    }
    if f.rd > 0.0 && f.cd > 0.0 {
        let rd = s.two(Sym::Res, (x - 16, YB), Rot::R0, "R_DAMP", &num(f.rd), "BUS", "DAMP");
        let cd = s.two(Sym::Cap, (x - 16, YB + 128), Rot::R0, "C_DAMP", &num(f.cd), "DAMP", "PGND");
        s.wire(&[(x, YB), rd[0]]);
        s.wire(&[rd[1], cd[0]]);
        s.wire(&[cd[1], (x, YG)]);
        bus.push(x);
        pgnd.push(x);
        x += 192;
    }
    x
}

/// The inductor (with its series resistance) from `a` to `b` horizontally at row `y`, pin `a` on the left, with
/// the core-loss resistor above it. Returns the two pin positions (left, right).
fn inductor_h(s: &mut Sheet, e: &Export, x_left: i32, y: i32, left: &str, right: &str) -> (P, P) {
    inductor_row(s, (e.l, e.l_r, e.r_core), x_left, y, left, right)
}

/// [`inductor_h`] for any inductor: (inductance, series resistance, core-loss resistance). (Shared with the forward
/// family.)
pub(crate) fn inductor_row(s: &mut Sheet, (l, l_r, r_core): (f64, f64, Option<f64>), x_left: i32, y: i32, left: &str, right: &str) -> (P, P) {
    let line = format!("Rser={}", num(l_r.max(1e-4)));
    let lp = s.part(Sym::Ind2, (x_left + 96, y - 16), Rot::R90, "L1", &num(l), None, &[("SpiceLine", line)], &[right, left]);
    if let Some(r) = r_core {
        // 112 above the inductor; name and value above it (the wires to L1 run below), 16 right of centre: clear
        // of L1's name and of the boost's BUS wire.
        let rc = s.part(Sym::Res, (x_left + 96, y - 128), Rot::R90, "R_CORE", &num(r), Some(ABOVE_H), &[], &[right, left]);
        s.wire(&[lp[1], rc[1]]);
        s.wire(&[lp[0], rc[0]]);
    }
    (lp[1], lp[0])
}

/// [`inductor_row`] with the instance names `(inductor, core-loss resistor)`; `dot_right` puts the winding's dot (pin 2) at the right end (the
/// Ćuk's L2 is positive at the output end while the switch conducts), the nets still in the order `left`, `right`.
#[allow(clippy::too_many_arguments)]
fn inductor_named(s: &mut Sheet, names: (&str, &str), (l, l_r, r_core): (f64, f64, Option<f64>), x_left: i32, y: i32, left: &str, right: &str, dot_right: bool) -> (P, P) {
    let line = format!("Rser={}", num(l_r.max(1e-4)));
    let (lp, l_left, l_right) = if dot_right {
        let lp = s.part(Sym::Ind2, (x_left - 16, y + 16), Rot::R270, names.0, &num(l), None, &[("SpiceLine", line)], &[left, right]);
        (lp.clone(), lp[0], lp[1])
    } else {
        let lp = s.part(Sym::Ind2, (x_left + 96, y - 16), Rot::R90, names.0, &num(l), None, &[("SpiceLine", line)], &[right, left]);
        (lp.clone(), lp[1], lp[0])
    };
    let _ = lp;
    if let Some(r) = r_core {
        let rc = s.part(Sym::Res, (x_left + 96, y - 128), Rot::R90, names.1, &num(r), Some(ABOVE_H), &[], &[right, left]);
        s.wire(&[l_left, rc[1]]);
        s.wire(&[l_right, rc[0]]);
    }
    (l_left, l_right)
}

/// C1 (with the damper, if any) in the switch-node row from `x_left` to the node XB at `xb`: the coupling capacitor between the two with the
/// damper's R_D and C_D in a row above it, tapped from the SW wire (left) and the XB wire (right).
fn c1_branch(s: &mut Sheet, sp: &Sepic, x_left: i32, xb: i32) {
    let line = format!("Rser={} Lser={}", num(sp.c1_esr.max(1e-4)), num(sp.c1_esl));
    let c1 = s.part(Sym::Cap, (x_left + 112, YS - 16), Rot::R90, "C1", &num(sp.c1), None, &[("SpiceLine", line)], &["XB", "SW"]);
    if let Some(d) = sp.damper {
        let yr = YS - 96;
        let (tl, tr) = (x_left + 16, x_left + 208);
        let rd = s.two(Sym::Res, (x_left + 112, yr - 16), Rot::R90, "R_D", &num(d.rd), "DMP", "SW");
        let cd = s.part(Sym::Cap, (x_left + 192, yr - 16), Rot::R90, "C_D", &num(d.cd), None, &[], &["XB", "DMP"]);
        s.wire(&[(x_left, YS), (tl, YS), c1[1]]);
        s.wire(&[(tl, YS), (tl, yr), rd[1]]);
        s.wire(&[rd[0], cd[1]]);
        s.wire(&[cd[0], (tr, yr), (tr, YS)]);
        s.wire(&[c1[0], (tr, YS), (xb, YS)]);
    } else {
        s.wire(&[(x_left, YS), c1[1]]);
        s.wire(&[c1[0], (xb, YS)]);
    }
}

/// The power stage from `x0` (input bank on its left): switch column, rectifier, inductor, output bank, load.
/// Returns the x after it.
fn stage_block(s: &mut Sheet, e: &Export, x0: i32, closed: bool, bus: &mut Vec<i32>, pgnd: &mut Vec<i32>) -> i32 {
    let t = e.topology;
    let cm = e.ctl.mode == Mode::PeakCurrent;
    let sync = fitted_sync(e);
    s.text((x0 - 32, YB - 96), &format!(";POWER STAGE: {} (tabs 3-5)", ascii_name(t)));
    let xs; // the switch node's column
    let x_out; // where the output row starts
    let model_main = "QMAIN";
    if high_side(t) {
        // BUS → R_S (current mode) → drain; source = SW. 128 from the input side: G_MAIN's label clear of it.
        xs = x0 + 128;
        bus.push(xs);
        let top = if cm {
            let rs = s.part(Sym::Res, (xs - 16, YB), Rot::R0, "R_S", &num(e.ctl.rs), Some(LEFT), &[], &["BUS", "DRN"]);
            s.wire(&[(xs, YB), rs[0]]);
            rs[1]
        } else {
            (xs, YB)
        };
        let drn = if cm { "DRN" } else { "BUS" };
        let m = s.part(Sym::Nmos, (xs - 48, YS - 96), Rot::R0, "M_MAIN", model_main, None, &[], &[drn, "G_MAIN", "SW"]);
        s.wire(&[top, m[0]]);
        if cm {
            // Named: the controller reads the sense voltage V(BUS,DRN).
            s.stub(m[0], "DRN", 48);
        }
        s.stub(m[1], "G_MAIN", -48);
        let _ = m[2]; // (xs, YS): the switch node
    } else {
        // Boost: BUS → inductor → SW; FET from SW down to R_S / PGND.
        let xl = x0 + 64;
        bus.push(xl);
        s.wire(&[(xl, YB), (xl, YS)]);
        let (_, right) = inductor_h(s, e, xl, YS, "BUS", "SW");
        xs = right.0 + 80;
        s.wire(&[right, (xs, YS)]);
        let m = s.part(Sym::Nmos, (xs - 48, YS + 64), Rot::R0, "M_MAIN", model_main, None, &[], &["SW", "G_MAIN", main_source(t, e.ctl.mode)]);
        s.wire(&[(xs, YS), m[0]]);
        s.stub(m[1], "G_MAIN", -48);
        if cm {
            let rs = s.part(Sym::Res, (xs - 16, m[2].1 + 16), Rot::R0, "R_S", &num(e.ctl.rs), Some(LEFT), &[], &["CSN", "PGND"]);
            s.wire(&[m[2], rs[0]]);
            s.wire(&[rs[1], (xs, YG)]);
            s.stub(m[2], "CSN", 128);
        } else {
            s.wire(&[m[2], (xs, YG)]);
        }
        pgnd.push(xs);
    }
    // The SW label: a high-side switch's row runs right to X_SW first, clear of the FET's labels (T11).
    let x_sw = if high_side(t) { xs + X_SW } else { xs };
    s.flag((x_sw, YS), "SW");
    // The switch node's capacitance to chassis (tab 8), below the return rail, labelled onto SW.
    if e.filter.c_par > 0.0 {
        let cp = s.two(Sym::Cap, (xs + 96, YG + 64), Rot::R0, "C_PAR", &num(e.filter.c_par), "SW", "0");
        s.stub(cp[0], "SW", -48);
        s.flag(cp[1], "0");
    }
    match t {
        Topology::Buck | Topology::SyncBuck => {
            // Rectifier from PGND up to SW; inductor from SW to the output.
            if sync {
                let m = s.part(Sym::Nmos, (xs - 48, YS + 192), Rot::R0, "M_SYNC", "QSYNC", None, &[], &["SW", "G_SYNC", "PGND"]);
                s.wire(&[(xs, YS), m[0]]);
                s.stub(m[1], "G_SYNC", -48);
                s.wire(&[m[2], (xs, YG)]);
            } else {
                let d = s.two(Sym::Diode, (xs + 16, YG), Rot::R180, "D_R", "DRECT", "PGND", "SW");
                s.wire(&[(xs, YS), d[1]]);
            }
            pgnd.push(xs);
            let (left, right) = inductor_h(s, e, xs + X_SW + 64, YS, "SW", "OUT");
            s.wire(&[(xs, YS), (x_sw, YS), left]);
            x_out = right.0 + 64;
            s.wire(&[right, (x_out, YS)]);
        }
        Topology::Boost => {
            // Rectifier from SW to the output, pointing right.
            let x1 = if sync {
                // Labels under the row (the body is above it), clear of M_MAIN's.
                let win: &[&str] = &["WINDOW 0 64 48 VTop 2", "WINDOW 3 96 48 VTop 2"];
                let m = s.part(Sym::Nmos, (xs + 128, YS - 48), Rot::R90, "M_SYNC", "QSYNC", Some(win), &[], &["OUT", "G_SYNC", "SW"]);
                s.wire(&[(xs, YS), m[2]]);
                s.stub(m[1], "G_SYNC", 48);
                m[0]
            } else {
                let d = s.two(Sym::Diode, (xs + 32, YS + 16), Rot::R270, "D_R", "DRECT", "SW", "OUT");
                s.wire(&[(xs, YS), d[0]]);
                d[1]
            };
            x_out = x1.0 + 96;
            s.wire(&[x1, (x_out, YS)]);
        }
        Topology::Sepic | Topology::Cuk | Topology::Zeta => {
            let sp = e.sepic.as_ref().expect("a SEPIC-family export carries its extra parts");
            let xb = x_sw + 320;
            if t == Topology::Zeta {
                // The series switch's node SW (its label sits X_SW right of the FET column); L1 from SW down to PGND, dot at the top (positive while the
                // switch conducts).
                s.wire(&[(xs, YS), (x_sw, YS)]);
                let lv = s.part(Sym::Ind2, (x_sw + 16, YS + 176), Rot::R180, "L1", &num(e.l), None, &[("SpiceLine", format!("Rser={}", num(e.l_r.max(1e-4))))], &["PGND", "SW"]);
                s.wire(&[(x_sw, YS), lv[1]]);
                s.wire(&[lv[0], (x_sw, YG)]);
                pgnd.push(x_sw);
                if let Some(r) = e.r_core {
                    let rc = s.two(Sym::Res, (x_sw + 176, YS + 64), Rot::R0, "R_CORE", &num(r), "SW", "PGND");
                    s.wire(&[lv[1], rc[0]]);
                    s.wire(&[lv[0], rc[1]]);
                }
            }
            // C1 (with its damper) from SW to the node XB.
            c1_branch(s, sp, x_sw, xb);
            s.flag((xb, YS), "XB");
            match t {
                Topology::Sepic => {
                    // The diode from XB to the output, L2 from XB down to PGND.
                    let l2 = s.part(Sym::Ind2, (xb - 16, YS + 64), Rot::R0, "L2", &num(sp.l2), Some(LEFT), &[("SpiceLine", format!("Rser={}", num(sp.l2_r.max(1e-4))))], &["XB", "PGND"]);
                    s.wire(&[(xb, YS), l2[0]]);
                    s.wire(&[l2[1], (xb, YG)]);
                    pgnd.push(xb);
                    if let Some(r) = sp.r_core2 {
                        let rc = s.two(Sym::Res, (xb + 80, YS + 64), Rot::R0, "R_CORE2", &num(r), "XB", "PGND");
                        s.wire(&[l2[0], rc[0]]);
                        s.wire(&[l2[1], rc[1]]);
                    }
                    let d = s.two(Sym::Diode, (xb + 32, YS + 16), Rot::R270, "D_R", "DRECT", "XB", "OUT");
                    s.wire(&[(xb, YS), d[0]]);
                    x_out = d[1].0 + 96;
                    s.wire(&[d[1], (x_out, YS)]);
                }
                _ => {
                    // The Ćuk: the diode from XB down to PGND (anode at XB), L2 from XB right to the (negative) output, dot at the OUT end (positive while
                    // the switch conducts). The Zeta: the diode from PGND up to XB (cathode at XB), L2 right to the output, dot at the XB end.
                    let cuk = t == Topology::Cuk;
                    if cuk {
                        let d = s.two(Sym::Diode, (xb - 16, YS + 96), Rot::R0, "D_R", "DRECT", "XB", "PGND");
                        s.wire(&[(xb, YS), d[0]]);
                        s.wire(&[d[1], (xb, YG)]);
                    } else {
                        let d = s.two(Sym::Diode, (xb + 16, YG), Rot::R180, "D_R", "DRECT", "PGND", "XB");
                        s.wire(&[(xb, YS), d[1]]);
                    }
                    pgnd.push(xb);
                    let (left, right) = inductor_named(s, ("L2", "R_CORE2"), (sp.l2, sp.l2_r, sp.r_core2), xb + 128, YS, "XB", "OUT", cuk);
                    s.wire(&[(xb, YS), left]);
                    x_out = right.0 + 64;
                    s.wire(&[right, (x_out, YS)]);
                }
            }
        }
        _ => {
            // Inverting: inductor from SW down to PGND; rectifier from the (negative) output to SW, pointing left.
            let lv = s.part(Sym::Ind2, (xs - 16, YS + 64), Rot::R0, "L1", &num(e.l), Some(LEFT), &[("SpiceLine", format!("Rser={}", num(e.l_r.max(1e-4))))], &["SW", "PGND"]);
            s.wire(&[(xs, YS), lv[0]]);
            s.wire(&[lv[1], (xs, YG)]);
            pgnd.push(xs);
            if let Some(r) = e.r_core {
                let rc = s.two(Sym::Res, (xs + 80, YS + 64), Rot::R0, "R_CORE", &num(r), "SW", "PGND");
                s.wire(&[lv[0], rc[0]]);
                s.wire(&[lv[1], rc[1]]);
            }
            let xr = x_sw + 64;
            let x1 = if sync {
                let m = s.part(Sym::Nmos, (xr, YS + 48), Rot::R270, "M_SYNC", "QSYNC", None, &[], &["SW", "G_SYNC", "OUT"]);
                s.wire(&[(xs, YS), (x_sw, YS), m[0]]);
                s.stub(m[1], "G_SYNC", 48);
                m[2]
            } else {
                let d = s.two(Sym::Diode, (xr + 64, YS - 16), Rot::R90, "D_R", "DRECT", "OUT", "SW");
                s.wire(&[(xs, YS), (x_sw, YS), d[1]]);
                d[0]
            };
            x_out = x1.0 + 192;
            s.wire(&[x1, (x_out, YS)]);
        }
    }
    s.flag((x_out, YS), "OUT");
    // Output bank, load and (closed loop) the load step, each from the OUT row to PGND.
    let mut x = x_out + 128;
    let mut outs = vec![x_out];
    for (k, p) in e.output.iter().enumerate() {
        let c = s.bank((x - 16, YS + 64), &format!("C_OUT{}", k + 1), p, "OUT", "PGND");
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

/// Gate drive below the stage (net labels to the gates): the PWM logic signal Q, the main driver (referenced to its
/// FET's source) and, with a synchronous rectifier, the complementary driver with the dead times (T3).
fn driver_block(s: &mut Sheet, e: &Export, o: P, open: bool) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    let t = e.topology;
    let sync = fitted_sync(e);
    s.text(at(-160, -96), ";GATE DRIVE (tab 4): behavioural drivers on the FETs' sources, gate resistors");
    if open {
        let v = s.part(Sym::Voltage, at(0, 0), Rot::R0, "V_PWM", "PULSE(0 1 0 5n 5n {duty*tsw-5n} {tsw})", Some(LEFT_SRC), &[], &["Q", "PGND"]);
        s.stub(v[0], "Q", 64);
        s.wire(&[v[1], at(0, 128)]);
        s.stub(at(0, 128), "PGND", -64);
    }
    let main_v = if sync { "V={vgs}*(V(Q,PGND)>0.5)*(delay(V(Q,PGND),{tdon})>0.5)".to_string() } else { "V={vgs}*V(Q,PGND)".to_string() };
    let mut drivers = vec![("B_DRV", main_v, "GD_MAIN", main_source(t, e.ctl.mode), "R_G", "G_MAIN", e.rg)];
    if sync {
        drivers.push(("B_DRVS", "V={vgss}*(V(Q,PGND)<0.5)*(delay(V(Q,PGND),{tdoff})<0.5)".to_string(), "GD_SYNC", sync_source(t), "R_GS", "G_SYNC", e.rg));
    }
    for (k, (name, value, gd, src, rname, gate, rg)) in drivers.into_iter().enumerate() {
        // One under the other: the formulas are long (T11).
        let (x, y) = (320, 256 * k as i32);
        let b = s.part(Sym::Bv, at(x, y), Rot::R0, name, &value, Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &[gd, src]);
        let r = s.two(Sym::Res, at(x + 176, y), Rot::R90, rname, &num(rg), gate, gd);
        s.wire(&[b[0], r[1]]);
        s.stub(r[0], gate, 64);
        s.wire(&[b[1], at(x, y + 160)]);
        s.stub(at(x, y + 160), src, -64);
    }
}

/// Behavioural PWM controller on PGND (closed loop): clock, sawtooth, the reset condition of the mode (current:
/// sense + slope against COMP; voltage: ramp against COMP), the latch.
fn controller_block(s: &mut Sheet, e: &Export, o: P) {
    let cs = if high_side(e.topology) { "V(BUS,DRN)" } else { "V(CSN,PGND)" };
    controller(s, &e.ctl, e.fsw, cs, &format!("{:.4}", e.ctl.d_max), T_BLANK, o);
}

/// The top of COMP's useful range with a tenth to spare: the current limit (peak current mode) or the top of the ramp (voltage mode).
fn comp_top(c: &nctl::Build) -> f64 {
    1.1 * match c.mode {
        Mode::PeakCurrent => c.a_cs * c.v_cs_max,
        Mode::Voltage => c.v_ramp,
    }
}

/// [`controller_block`] with the current-sense voltage `cs` (a V(…) expression) and the duty limit `d_max` (a number
/// or an expression: the forward's volt-second clamp). (Shared with the forward family.)
pub(crate) fn controller(s: &mut Sheet, c: &nctl::Build, fsw: f64, cs: &str, d_max: &str, t_blank: f64, o: P) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    let tsw = 1.0 / fsw;
    s.text(at(-160, -320), &format!(";PWM CONTROLLER (behavioural, tab 7: {}), every return is PGND", c.mode.name().to_lowercase()));
    let mut eqs = vec![
        (Sym::Voltage, "V_CLK", "PULSE(0 1 0 1n 1n 20n {tsw})".to_string(), "CLK"),
        (Sym::Voltage, "V_SAW", "PULSE(0 1 0 {tsw-2n} 1n 0 {tsw})".to_string(), "SAW"),
    ];
    match c.mode {
        Mode::PeakCurrent => {
            eqs.push((Sym::Bv, "B_CSX", format!("V={}*({cs}+{}*V(SAW,PGND))", num(c.a_cs), num(c.se * tsw)), "CSX"));
            eqs.push((Sym::Bv, "B_TH", format!("V=limit(V(COMP,PGND),0,{})", num(c.a_cs * c.v_cs_max)), "TH"));
            eqs.push((Sym::Bv, "B_RST", format!("V=if(V(SAW,PGND)>{d_max},1,if((V(SAW,PGND)>{:.4})&(V(CSX,PGND)>V(TH,PGND)),1,0))", t_blank * fsw), "RST"));
        }
        Mode::Voltage => {
            eqs.push((Sym::Bv, "B_RST", format!("V=if(V(SAW,PGND)>{d_max},1,if({}*V(SAW,PGND)>V(COMP,PGND),1,0))", num(c.v_ramp)), "RST"));
        }
    }
    for (k, (sym, name, val, out)) in eqs.iter().enumerate() {
        let y = -256 + 144 * k as i32;
        let p = s.part(*sym, at(0, y), Rot::R0, name, val, Some(&[]), &[], &[out, "PGND"]);
        s.stub(p[0], out, -64);
        s.wire(&[p[1], at(0, y + 112)]);
        s.stub(at(0, y + 112), "PGND", -64);
    }
    let y1 = -256 + 144 * eqs.len() as i32 + 64;
    let la = s.part(Sym::SrFlop, at(48, y1), Rot::R0, "A_LATCH", "", Some(&[]), &[("SpiceLine", "Trise=5n".into())], &["CLK", "RST", "Q", "PGND"]);
    s.stub(la[0], "CLK", -64);
    s.stub(la[1], "RST", -64);
    s.stub(la[3], "PGND", -64);
    s.stub(la[2], "Q", 64);
}

/// Feedback (closed loop): FRA from the output (or its level-shifted copy for the inverting stage) to the divider,
/// the divider with the feed-forward branch, the error amplifier and the tab 7 network.
fn feedback_block(s: &mut Sheet, e: &Export, o: P, fra: String) {
    let sense = inverting(e.topology).then_some(("B_INV", "OUTS", "V=-V(OUT,PGND)", "; B_INV: ideal level shift of the negative output (T8)"));
    feedback(s, &e.ctl, sense, o, fra);
}

/// [`feedback_block`] with an optional behavioural source in front: (instance, its net, formula, the title's note);
/// without one the FRA sits on OUT. (Shared with the forward family.)
pub(crate) fn feedback(s: &mut Sheet, c: &nctl::Build, src: Option<(&str, &str, &str, &str)>, o: P, fra: String) {
    feedback_range(s, c, src, (0.0, comp_top(c)), o, fra);
}

/// [`feedback`] with COMP's clamps given: (bottom, top) in volts. COMP means what its controller makes of it, so the range is the caller's: the LLC's oscillator works around 1 V, and its own range comes from its frequency limits.
pub(crate) fn feedback_range(s: &mut Sheet, c: &nctl::Build, src: Option<(&str, &str, &str, &str)>, range: (f64, f64), o: P, fra: String) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    s.text(at(-160, -320), &format!(";FEEDBACK (tab 7): {} error amplifier, type {}{}", c.amp.name().to_lowercase(), if c.c_ff > 0.0 { "III" } else { "II" }, src.map_or("", |x| x.3)));
    let sense = match src {
        Some((inst, net, formula, _)) => {
            let b = s.part(Sym::Bv, at(-320, -192), Rot::R0, inst, formula, Some(&[]), &[], &[net, "PGND"]);
            s.stub(b[0], net, -64);
            s.wire(&[b[1], at(-320, -80)]);
            s.stub(at(-320, -80), "PGND", -64);
            net
        }
        None => "OUT",
    };
    let fr = s.part(Sym::Fra, at(0, 0), Rot::R0, "@1", "", None, &[("SpiceLine", fra)], &[sense, "FBT"]);
    s.wire(&[fr[0], at(0, -128)]);
    s.stub(at(0, -128), sense, -64);
    let rt = s.part(Sym::Res, at(-16, 16), Rot::R0, "R_FBT", &num(c.r_fbt), Some(LEFT), &[], &["FBT", "FB"]);
    let rb = s.part(Sym::Res, at(-16, 160), Rot::R0, "R_FBB", &num(c.r_fbb), Some(LEFT), &[], &["FB", "PGND"]);
    let fb = at(0, 144);
    s.wire(&[rt[1], fb, rb[0]]);
    s.flag(rb[1], "PGND");
    s.stub(fb, "FB", -96);
    if c.c_ff > 0.0 {
        // Feed-forward across R_FBT: C_FF down the right of it, R_FF (if any) along the FB row.
        let lower = if c.r_ff > 0.0 { "FFX" } else { "FB" };
        let cf = s.two(Sym::Cap, at(112, 16), Rot::R0, "C_FF", &num(c.c_ff), "FBT", lower);
        s.wire(&[fr[1], at(0, 16), rt[0]]);
        s.wire(&[at(0, 16), cf[0]]);
        if c.r_ff > 0.0 {
            let rf = s.two(Sym::Res, at(144, 128), Rot::R90, "R_FF", &num(c.r_ff), "FFX", "FB");
            s.wire(&[cf[1], rf[0]]);
            s.wire(&[rf[1], fb]);
        } else {
            s.wire(&[cf[1], at(128, 144), fb]);
        }
    } else {
        s.wire(&[fr[1], rt[0]]);
    }
    let x = 480;
    match c.amp {
        Amp::Gm => {
            // g_m current from COMP to PGND; network from COMP to PGND.
            let g = s.part(
                Sym::Bi,
                at(x, 32),
                Rot::R0,
                "B_EA",
                // COMP stops at the ends of its useful range, as a real amplifier's clamps do: unclamped it wound up to tens of volts in a start-up and held the output off its setpoint for milliseconds.
                // A steep slope rather than a switch: a switch in the formula stopped LTspice ("time step too small").
                "I=ea(V(FB,PGND))+cl(V(COMP,PGND))",
                Some(&["WINDOW 0 24 16 Left 2", "WINDOW 3 24 112 Left 2"]),
                &[],
                &["COMP", "PGND"],
            );
            s.stub(g[0], "COMP", -64);
            s.wire(&[g[1], at(x, 160)]);
            s.stub(at(x, 160), "PGND", -64);
            s.text(
                at(x - 32, 304),
                &format!(
                    "!.func ea(x) {{limit({}*(x-{}),{},{})}}\n.func cl(x) {{{}*(max(x-{},0)+min(x{},0))}}",
                    num(c.gm_ea),
                    num(c.v_ref),
                    num(-EA_SWING * c.gm_ea),
                    num(EA_SWING * c.gm_ea),
                    num(100.0 * c.gm_ea),
                    num(range.1),
                    if range.0 == 0.0 { String::new() } else if range.0 < 0.0 { format!("+{}", num(-range.0)) } else { format!("-{}", num(range.0)) }
                ),
            );
            // The network right of the amplifier's formula (T11).
            let xn = x + 576;
            let rc = s.part(Sym::Res, at(xn - 16, 0), Rot::R0, "R_C", &num(c.r_comp), Some(LEFT), &[], &["COMP", "EAC"]);
            let cc = s.part(Sym::Cap, at(xn - 16, 128), Rot::R0, "C_C", &num(c.c_comp), Some(LEFT), &[], &["EAC", "PGND"]);
            s.wire(&[rc[1], at(xn, 112), cc[0]]);
            s.stub(at(xn, 112), "EAC", 48);
            s.wire(&[cc[1], at(xn, 256)]);
            s.stub(at(xn, 256), "PGND", -64);
            s.stub(rc[0], "COMP", -64);
            // The amplifier's output resistance (T12): gives COMP / EAC a DC path (LTspice: "node is floating").
            let ro = s.two(Sym::Res, at(xn + 112, 48), Rot::R0, "R_EAO", &num(EA_RO), "COMP", "PGND");
            s.wire(&[at(xn, 16), at(xn + 128, 16), ro[0]]);
            s.wire(&[ro[1], at(xn + 128, 256), at(xn, 256)]);
            if c.c_hf > 0.0 {
                let ch = s.two(Sym::Cap, at(xn + 288, 16), Rot::R0, "C_HF", &num(c.c_hf), "COMP", "PGND");
                s.wire(&[at(xn + 128, 16), at(xn + 304, 16), ch[0]]);
                s.wire(&[ch[1], at(xn + 304, 256), at(xn + 128, 256)]);
            }
        }
        Amp::OpAmp => {
            // Network from the amplifier output EAO to FB; B_COMP copies EAO to COMP (T7).
            let k = at(x + 480, 144);
            let rc = s.two(Sym::Res, at(x + 464, 128), Rot::R90, "R_C", &num(c.r_comp), "EAO", "EAC");
            let cc = s.two(Sym::Cap, at(x + 304, 128), Rot::R90, "C_C", &num(c.c_comp), "EAC", "FB");
            s.wire(&[k, rc[0]]);
            s.wire(&[rc[1], at(x + 336, 144), cc[0]]);
            s.flag(at(x + 336, 144), "EAC");
            s.wire(&[cc[1], at(x + 96, 144)]);
            s.stub(at(x + 96, 144), "FB", -64);
            if c.c_hf > 0.0 {
                let ch = s.two(Sym::Cap, at(x + 368, 288), Rot::R90, "C_HF", &num(c.c_hf), "EAO", "FB");
                s.wire(&[k, at(x + 480, 304), ch[0]]);
                s.wire(&[ch[1], at(x + 96, 304), at(x + 96, 144)]);
            }
            let ea = s.part(
                Sym::Bv,
                at(x + 640, 128),
                Rot::R0,
                "B_EA",
                &format!("V=limit({}*({}-V(FB,PGND)),0,{})", num(EA_GAIN), num(c.v_ref), num(V_PULLUP)),
                Some(&["WINDOW 0 24 40 Left 2", "WINDOW 3 24 112 Left 2"]),
                &[],
                &["EAO", "PGND"],
            );
            s.wire(&[k, at(x + 560, 144), ea[0]]);
            s.flag(at(x + 560, 144), "EAO");
            s.flag(ea[1], "PGND");
            let bc = s.part(Sym::Bv, at(x + 640, 320), Rot::R0, "B_COMP", "V=V(EAO,PGND)", Some(&[]), &[], &["COMP", "PGND"]);
            s.stub(bc[0], "COMP", -64);
            s.wire(&[bc[1], at(x + 640, 432)]);
            s.stub(at(x + 640, 432), "PGND", -64);
        }
    }
}

fn params(e: &Export, closed: bool) -> Vec<String> {
    let rload = e.vout / (e.iout * e.load).max(1e-9);
    let mut v = vec![
        format!(".param fsw={} tsw={{1/fsw}} vin={} vout={} load={} vgs={} vgss={}", num(e.fsw), num(e.vin), num(e.vout), num(e.load), num(e.vgs), num(e.sync_vgs)),
        format!(".param tdon={} tdoff={}", num(e.dead_on.max(1e-9)), num(e.dead_off.max(1e-9))),
    ];
    if closed {
        // The load resistor carries (1 − step) of the slider load; the step source adds the rest (negative output:
        // the step current flows the other way).
        let r = rload / (1.0 - e.step).max(0.05);
        let i = e.step * e.iout * e.load * if inverting(e.topology) { -1.0 } else { 1.0 };
        v.push(format!(".param rload={} istep={} l_lisn={}", num(r), num(i), num(CLOSED_LISN)));
    } else {
        v.push(format!(".param rload={} duty={:.4}", num(rload), e.duty));
    }
    v
}

fn models(e: &Export) -> Vec<String> {
    let mut m = vec![vdmos_card("QMAIN", &e.fet, e.i_pk, e.vgs, e.rds_hot, e.v_off)];
    if fitted_sync(e) {
        m.push(vdmos_card("QSYNC", &e.sync, e.i_pk, e.sync_vgs, e.sync_rds_hot, e.v_off));
    } else {
        m.push(format!(".model DRECT D(Vfwd={} Ron={})", num(e.diode_vf), num(e.diode_rd.max(1e-3))));
    }
    if e.filter.l_cm > 0.0 {
        m.push("K2 L_CM1 L_CM2 1".to_string());
    }
    if let Some(k) = e.sepic.as_ref().and_then(|x| x.k) {
        m.push(format!("K1 L1 L2 {}", num(k)));
    }
    m
}

/// Start value of I(L1): the average inductor current in the device's own direction (L1's pin 1 → pin 2 is the
/// physical direction for the inverting stage's vertical inductor, against it for the horizontal ones).
fn il_start(e: &Export) -> f64 {
    if e.topology == Topology::InvertingBuckBoost { e.i_l } else { -e.i_l }
}

/// The inductors' start currents for the `.ic` line (` I(L1)=…`). A SEPIC has none: C1 blocks DC, so forced inductor currents have no DC path in
/// the bias point (the node voltages blow up and the run with them); without them the bias point charges C1 to V_in through the inductors, which is
/// the right start, and the currents build up in the first cycles (the output starts at its set value).
fn inductor_start(e: &Export) -> String {
    if e.sepic.is_some() { String::new() } else { format!(" I(L1)={}", num(il_start(e))) }
}

fn vout_signed(e: &Export) -> f64 {
    if inverting(e.topology) { -e.vout } else { e.vout }
}

/// Longest output time constant R_load·C (s) at the slider load.
fn tau_out(e: &Export) -> f64 {
    e.vout / (e.iout * e.load).max(1e-9) * e.output.iter().map(|p| p.c * p.count as f64).sum::<f64>()
}

fn draw_power(e: &Export, closed: bool) -> (Sheet, i32, i32) {
    let mut s = Sheet::default();
    let (mut bus, mut pgnd) = (Vec::new(), Vec::new());
    let x0 = input_block(&mut s, &e.filter, &e.input, &mut bus, &mut pgnd, closed);
    let x1 = stage_block(&mut s, e, x0, closed, &mut bus, &mut pgnd);
    s.rail(YB, &bus);
    s.rail(YG, &pgnd);
    (s, x0, x1)
}

fn draw_open_loop(e: &Export) -> Sheet {
    let (mut s, x0, _) = draw_power(e, false);
    driver_block(&mut s, e, (x0, YG + 288), true);
    let tsw = 1.0 / e.fsw;
    // A SEPIC settles slowly (C1 and both inductors on top of the output's time constant): about eight of them, up to 1500 periods.
    let (factor, max_periods) = if e.sepic.is_some() { (8.0, 1500.0) } else { (1.0, OPEN_MAX_PERIODS) };
    let tstop = (factor * tau_out(e)).clamp(MIN_PERIODS * tsw, max_periods * tsw);
    let mut d = params(e, false);
    d.push(format!(".param tstop={} dtmax={}", num(tstop), num(open_dt_max(&e.fet, e.vgs, e.rg))));
    d.extend(models(e));
    d.push(format!(".ic V(OUT)={}{}", num(vout_signed(e)), inductor_start(e)));
    d.push(".tran 0 {tstop} 0 {dtmax}".into());
    let texts = vec![
        directive(&d),
        comment(&[
            &format!("Open Power Designer: {}, open loop (gate at a fixed duty cycle). Generated; edit the .param lines.", ascii_name(e.topology)),
            &format!("Operating point: Vin {} V, load {} %, duty {:.1} % (the app's sliders, losses fed back when that is on).", num(e.vin), num(e.load * 100.0), e.duty * 100.0),
            "Chassis / earth = 0, converter return = PGND (plot V(OUT,PGND), V(SW,PGND); the LISNs tie PGND to 0 at DC).",
            "Conducted emissions: FFT of V(MEAS_P) and V(MEAS_N) (LISN 50 ohm) over the last periods.",
            "Models: LTspice generic elements from the app's values (design/ni_ltspice.md); made-up or GUESS values stay so.",
            ";.lib <vendor FET / diode models>   (then set M_MAIN's, M_SYNC's or D_R's value to the model name)",
        ]),
    ];
    let y = s.bottom() + 160;
    put_texts(&mut s, (-560, y), &texts);
    s
}

fn draw_closed_loop(e: &Export) -> Sheet {
    let (mut s, x0, _) = draw_power(e, true);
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
    // The output and divider sit on PGND, which moves against 0 across the LISNs: the FRA measures against PGND
    // (found with the forward's export, 2026-10-26; before, the measured gain was pulled towards 1).
    let fra = format!("{fra} refnode=PGND");
    let y0 = YG + 288;
    driver_block(&mut s, e, (x0, y0), false);
    let y1 = s.bottom() + 480;
    feedback_block(&mut s, e, (0, y1), fra);
    controller_block(&mut s, e, (1840, y1));
    let mut d = params(e, true);
    d.push(format!(".param step={} tset={} tstep={{tset}} tstop={{3*tset}}", num(e.step), num(tset)));
    d.extend(models(e));
    let mut ic = vec![format!("V(OUT)={}{}", num(vout_signed(e)), inductor_start(e)), format!("V(COMP)={}", num(e.comp0)), format!("V(FB)={}", num(c.v_ref))];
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
            &format!("Open Power Designer: {}, closed loop ({}, {} error amplifier). Generated; edit the .param lines.", ascii_name(e.topology), c.mode.name().to_lowercase(), c.amp.name().to_lowercase()),
            &format!(
                "Operating point: Vin {} V, load {} % (the app's sliders); the output steps from {} % to {} % at tstep and back at 2*tstep.",
                num(e.vin),
                num(e.load * 100.0),
                num(e.load * (1.0 - e.step) * 100.0),
                num(e.load * 100.0)
            ),
            &format!("Loop gain (compare with tab 7, crossover {}): set step=0, make .tran a comment and .fra a directive (right-click the text), run.", e.f_cross.map_or("not found".into(), |f| format!("{}Hz", num(f)))),
            "Controller: behavioural, the tab 7 values; current mode compares a_cs x (sense + slope) with COMP after 150 ns blanking; voltage mode compares the ramp with COMP.",
            "Chassis / earth = 0, converter return = PGND. The LISN inductors are the parameter l_lisn (10n here: the standard's 50u against the input bank rings at its resonance); set l_lisn=50u for conducted emissions (FFT of V(MEAS_P), V(MEAS_N)).",
            ";.lib <vendor models>   (FETs, diode, controller: replace the generic parts)",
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
        esc(&ascii_name(e.topology)),
        num(e.vin),
        num(e.load * 100.0),
        e.duty * 100.0,
        t = esc(title)
    );
    let rows = [
        ("Open loop", open_file, "the gate at the app's duty cycle; .tran"),
        ("Closed loop", closed_file, "behavioural PWM (tab 7 mode), the tab 7 error amplifier and network, FRA for the loop gain, a load step; .tran (or .fra)"),
    ];
    h.push_str("<table><tr><th>File</th><th>Name</th><th>Contents</th></tr>");
    for (a, b, c) in rows {
        let _ = write!(h, "<tr><td>{a}</td><td><code>{}</code></td><td>{c}</td></tr>", esc(b));
    }
    h.push_str("</table><h2>Parts and values</h2><ul>");
    let items = [
        format!("Inductor L1 = {} with Rser {} (copper loss / I_rms² at the point){}.", num(e.l), num(e.l_r), e.r_core.map_or(String::new(), |r| format!(", core loss as R_CORE = {} across it", num(r)))),
        e.sepic.as_ref().map_or(String::new(), |x| {
            format!(
                "Coupling capacitor C1 = {} (ESR {}, ESL {}) between SW and the node XB{}; L2 = {} with Rser {}{}{}.",
                num(x.c1), num(x.c1_esr), num(x.c1_esl),
                x.damper.map_or(String::new(), |d| format!(", with the damper R_D = {} in series with C_D = {} across it", num(d.rd), num(d.cd))),
                num(x.l2), num(x.l2_r),
                x.r_core2.map_or(String::new(), |r| format!(", core loss as R_CORE2 = {}", num(r))),
                x.k.map_or(", separate inductors".to_string(), |k| format!("; one coupled inductor: K1 couples L1 and L2 with k = {} (L1 and L2 are the windings' self-inductances, both dots at the ends positive in the on-time)", num(k)))
            )
        }),
        format!("Main FET M_MAIN: VDMOS fitted to {} (tab 4), gate resistor {}.", esc(&e.fet.name), num(e.rg)),
        if fitted_sync(e) {
            format!("Synchronous FET M_SYNC: VDMOS fitted to {}; dead times {} / {} from delay() in the driver.", esc(&e.sync.name), num(e.dead_on), num(e.dead_off))
        } else {
            format!("Rectifier D_R: Vfwd {} V, Ron {} (tab 4).", num(e.diode_vf), num(e.diode_rd))
        },
        format!("Input filter and LISNs as tab 8 ({}); input and output banks as tab 5 (C × count, ESR / count, ESL / count).", e.filter.standard.name()),
        "Plot V(OUT,PGND), V(SW,PGND), I(L1), Id(M_MAIN); conducted emissions: FFT of V(MEAS_P) and V(MEAS_N).".to_string(),
        "Closed loop: COMP, FB, Q, RST; the load step is I_STEP. Loop gain: step=0, .tran as a comment, .fra as a directive.".to_string(),
    ];
    for i in items.into_iter().filter(|i| !i.is_empty()) {
        let _ = write!(h, "<li>{i}</li>");
    }
    h.push_str("</ul><h2>Limits</h2><ul><li>The synchronous FET is switched complementary (no diode emulation): at light load it conducts negative current, unlike the app's assumption for the buck, boost and inverting stages.</li>\
        <li>Swinging inductance (powder cores, parts): one fixed value, the one the stage runs at at Vin min, full load.</li>\
        <li>The inverting stage's feedback uses an ideal level shift of the negative output.</li>\
        <li>Behavioural controller and amplifier: no internal poles or delays beyond the blanking.</li></ul></body></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ni_capacitors;
    use crate::ni_switching;
    use crate::nonisolated::{operate, suggest_l, Spec};

    fn export(topology: Topology, kind: Kind, mode: Mode, amp: Amp) -> Export {
        let (vin, vout, iout) = match topology {
            Topology::Boost => ((12.0, 24.0), 48.0, 1.0),
            Topology::InvertingBuckBoost => ((10.0, 14.0), 15.0, 0.7),
            _ => ((18.0, 36.0), 12.0, 4.0),
        };
        let s = Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        let l = suggest_l(&s);
        let p = operate(&s, l, s.vin_min, 1.0);
        let sw = ni_switching::Build::new(&s);
        let caps = ni_capacitors::Build::new(&s);
        let mut ctl = nctl::Build { mode, amp, ..nctl::Build::new(vout) };
        nctl::suggest(&s, l, &ctl, &caps.output.parts, 0.03).apply(&mut ctl);
        let emi = ni_emi::Build { l_dm: 10e-6, l_cm: 100e-6, cy: 4.7e-9, rd: 495.7e-3, cd: 18.8e-6, ..ni_emi::Build::default() };
        Export {
            topology,
            fsw: s.fsw,
            vin: s.vin_min,
            vout,
            iout,
            load: 1.0,
            duty: p.duty,
            i_pk: p.inductor.max,
            v_off: p.v_switch,
            i_l: p.inductor.avg,
            l,
            l_r: 0.02,
            r_core: Some(29.01e3),
            filter: emi,
            input: caps.input.parts.clone(),
            output: caps.output.parts.clone(),
            fet: sw.fet.clone(),
            rds_hot: 0.012,
            vgs: 10.0,
            rg: 5.0,
            kind,
            diode_vf: 0.5,
            diode_rd: 0.01,
            sync: sw.rectifier.sync.fet.clone(),
            sync_rds_hot: 0.012,
            sync_vgs: 10.0,
            dead_on: 30e-9,
            dead_off: 30e-9,
            comp0: comp_at(&ctl, &p),
            f_cross: nctl::analyse(&s, l, &ctl, &caps.output.parts, 0.03, s.vin_min, 1.0, nctl::CHECK_POINTS).2.fc,
            step: 0.5,
            sepic: None,
            ctl,
        }
    }

    /// Every topology × rectifier × mode × amplifier draws a connected schematic (the drawing check of the
    /// flyback's export: no loose wire ends, every pin on its intended net).
    /// No input filter (tab 8 "none") and a DM-only or CM-only filter still draw a connected schematic.
    #[test]
    fn partial_filters_are_connected() {
        for (l_dm, l_cm, cy) in [(0.0, 0.0, 0.0), (0.0, 0.0, 4.7e-9), (0.0, 100e-6, 4.7e-9), (10e-6, 0.0, 4.7e-9)] {
            for t in [Topology::Buck, Topology::Boost] {
                let mut e = export(t, Kind::Diode, Mode::ALL[0], Amp::ALL[0]);
                e.filter.l_dm = l_dm;
                e.filter.l_cm = l_cm;
                e.filter.cy = cy;
                let p = drawing_problems(&e);
                assert!(p.is_empty(), "{t:?} l_dm {l_dm} l_cm {l_cm} cy {cy}: {p:#?}");
            }
        }
    }

    #[test]
    fn every_variant_is_connected() {
        for t in [Topology::Buck, Topology::SyncBuck, Topology::Boost, Topology::InvertingBuckBoost] {
            for kind in [Kind::Diode, Kind::Sync] {
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        let e = export(t, kind, mode, amp);
                        let p = drawing_problems(&e);
                        assert!(p.is_empty(), "{t:?} {kind:?} {mode:?} {amp:?}: {p:#?}");
                        let (o, c) = (open_loop(&e), closed_loop(&e));
                        assert!(o.starts_with("Version 4") && c.contains("SYMBOL fra"));
                        assert!(!o.contains('\r') && !c.lines().any(|l| l.starts_with("TEXT") && l.contains('\n')));
                        assert_eq!(c.contains("M_SYNC"), kind == Kind::Sync || t == Topology::SyncBuck);
                        assert_eq!(c.contains("R_S"), mode == Mode::PeakCurrent);
                        for asc in [&o, &c] {
                            let missing = unnamed_nodes(asc);
                            assert!(missing.is_empty(), "{t:?} {kind:?} {mode:?} {amp:?}: V() of unlabelled nodes {missing:?}");
                        }
                    }
                }
            }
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

    /// With OPD_LTSPICE=<LTspice.exe>: LTspice turns every variant's files into netlists without complaint.
    #[test]
    #[ignore]
    fn ltspice_netlists() {
        let Ok(exe) = std::env::var("OPD_LTSPICE") else { return };
        let dir = std::env::temp_dir().join("opd_ni_ltspice");
        std::fs::create_dir_all(&dir).unwrap();
        for t in [Topology::Buck, Topology::SyncBuck, Topology::Boost, Topology::InvertingBuckBoost] {
            for (kind, mode, amp) in [(Kind::Diode, Mode::PeakCurrent, Amp::Gm), (Kind::Sync, Mode::Voltage, Amp::OpAmp)] {
                let e = export(t, kind, mode, amp);
                for (name, asc) in [("open", open_loop(&e)), ("closed", closed_loop(&e))] {
                    let p = dir.join(format!("{t:?}_{kind:?}_{name}.asc"));
                    std::fs::write(&p, asc).unwrap();
                    let st = std::process::Command::new(&exe).arg("-netlist").arg(&p).status().unwrap();
                    assert!(st.success(), "{}", p.display());
                    assert!(p.with_extension("net").exists(), "{}", p.display());
                }
            }
        }
    }

    /// OPD_ASC=<file.asc>: print the text clashes in a saved schematic (to check `text_overlaps` on real files).
    #[test]
    fn overlaps_in_a_file() {
        let Ok(f) = std::env::var("OPD_ASC") else { return };
        for p in crate::ltspice::text_overlaps(&std::fs::read_to_string(f).unwrap()) {
            eprintln!("{p}");
        }
    }

    /// OPD_ASC_DIR=<dir>: write every variant's two files (to compare drawings before and after a change).
    #[test]
    fn write_every_variant() {
        let Ok(dir) = std::env::var("OPD_ASC_DIR") else { return };
        for t in [Topology::Buck, Topology::SyncBuck, Topology::Boost, Topology::InvertingBuckBoost] {
            for kind in [Kind::Diode, Kind::Sync] {
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        let e = export(t, kind, mode, amp);
                        let base = std::path::Path::new(&dir).join(format!("{t:?}_{kind:?}_{mode:?}_{amp:?}"));
                        std::fs::write(base.with_extension("open.asc"), open_loop(&e)).unwrap();
                        std::fs::write(base.with_extension("closed.asc"), closed_loop(&e)).unwrap();
                    }
                }
            }
        }
    }

    /// OPD_ASC_DIR=<dir>: writes the buck test case's open-loop sheet and prints tab 8's levels (dBuV per line, 1 line to
    /// earth) at the harmonics of f_sw, to compare with an LTspice run (design/ni_ltspice.md).
    #[test]
    #[ignore]
    fn print_buck_emission_levels() {
        let e = export(Topology::Buck, Kind::Diode, Mode::PeakCurrent, Amp::Gm);
        let s = Spec { topology: Topology::Buck, vin_min: 18.0, vin_max: 36.0, vout: 12.0, iout: 4.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        let caps = ni_capacitors::Build::new(&s);
        let p = operate(&s, e.l, s.vin_min, 1.0);
        let sw = ni_switching::Build::new(&s);
        let t_edge = ni_switching::evaluate(&s, e.l, &sw, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        let src = ni_emi::sources(&s, &p, t_edge, 2.2e6);
        println!("t_edge {t_edge:e} standard {}", e.filter.standard.name());
        for l in ni_emi::spectrum(&src, &caps.input.parts, &e.filter) {
            println!("  {:.0} kHz  dm {:.1}  cm {:.1}  total {:.1}", l.f / 1e3, l.dm, l.cm, l.total);
        }
        if let Ok(dir) = std::env::var("OPD_ASC_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("buck_open.asc"), open_loop(&e)).unwrap();
        }
    }

    /// The model's margins of the buck test case (Buck, diode, current mode, gm), to compare with LTspice's FRA.
    #[test]
    #[ignore]
    fn fra_reference_numbers() {
        let e = export(Topology::Buck, Kind::Diode, Mode::PeakCurrent, Amp::Gm);
        let s = Spec { topology: Topology::Buck, vin_min: 18.0, vin_max: 36.0, vout: 12.0, iout: 4.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        let caps = ni_capacitors::Build::new(&s);
        let (_, _, m) = nctl::analyse(&s, e.l, &e.ctl, &caps.output.parts, 0.03, s.vin_min, 1.0, nctl::CHECK_POINTS);
        println!("model: fc {:?} pm {:?}", m.fc, m.pm);
        // OPD_ASC_DIR: the same case without the made-up input filter (its own resonance would disturb the loop).
        if let Ok(dir) = std::env::var("OPD_ASC_DIR") {
            let e = Export { filter: ni_emi::Build { filter: false, ..e.filter.clone() }.fitted(), ..e };
            std::fs::write(std::path::Path::new(&dir).join("buck_nofilter.closed.asc"), closed_loop(&e)).unwrap();
            let v = export(Topology::Buck, Kind::Diode, Mode::Voltage, Amp::Gm);
            let v = Export { filter: ni_emi::Build { filter: false, ..v.filter.clone() }.fitted(), ..v };
            std::fs::write(std::path::Path::new(&dir).join("buck_nofilter_vm.closed.asc"), closed_loop(&v)).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("buck_nofilter.open.asc"), open_loop(&e)).unwrap();
        }
    }

    /// Text on every variant's drawings reads clearly (T11).
    #[test]
    fn every_variant_reads_clearly() {
        let mut all = std::collections::BTreeSet::new();
        for t in [Topology::Buck, Topology::SyncBuck, Topology::Boost, Topology::InvertingBuckBoost] {
            for kind in [Kind::Diode, Kind::Sync] {
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        let e = export(t, kind, mode, amp);
                        for (name, asc) in [("open", open_loop(&e)), ("closed", closed_loop(&e))] {
                            for p in crate::ltspice::text_overlaps(&asc) {
                                all.insert(format!("{t:?} {kind:?} {mode:?} {amp:?} {name}: {p}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(all.is_empty(), "{}", all.into_iter().collect::<Vec<_>>().join("
"));
    }
}

#[cfg(test)]
mod sepic_tests {
    use super::*;
    use crate::sepic::{self, Parts};
    use crate::sepic_capacitors as sc;
    use crate::sepic_control as sctl;

    /// A SEPIC export from the stage model at Vin min, full load (separate or coupled windings).
    fn export(t: Topology, coupled: bool, damper: bool, mode: Mode, amp: Amp) -> Export {
        let s = sepic::Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: t.sepic_variant().unwrap(), extra: None };
        let parts = if coupled {
            Parts::coupled(sepic::suggest_l(&s, true, 0.95).0, 0.95, sepic::suggest_c1(&s))
        } else {
            let (l1, l2) = sepic::suggest_l(&s, false, 0.0);
            Parts::single(l1, l2, sepic::suggest_c1(&s))
        };
        let p = sepic::operate(&s, &parts, s.vin_min, 1.0);
        let sw = crate::sepic_switching::new_build(&s);
        let caps = sc::Build::new(&s, parts.c1);
        let mut ctl = nctl::Build { mode, amp, ..nctl::Build::new(s.vout) };
        sctl::suggest(&s, &parts, &ctl, &caps.output.parts, sctl::Series::default()).apply(&mut ctl);
        let emi = ni_emi::Build { l_dm: 10e-6, l_cm: 100e-6, cy: 4.7e-9, rd: 495.7e-3, cd: 18.8e-6, ..ni_emi::Build::default() };
        let comp0 = match mode {
            Mode::PeakCurrent => ctl.a_cs * (ctl.rs * p.switch.max + ctl.se * p.t_on),
            Mode::Voltage => p.duty * ctl.v_ramp,
        };
        Export {
            topology: t,
            fsw: s.fsw,
            vin: s.vin_min,
            vout: s.vout,
            iout: s.iout,
            load: 1.0,
            duty: p.duty,
            i_pk: p.switch.max,
            v_off: p.v_switch,
            i_l: p.l1.avg,
            l: parts.l1,
            l_r: 0.02,
            r_core: Some(5e3),
            filter: emi,
            input: caps.input.parts.clone(),
            output: caps.output.parts.clone(),
            fet: sw.fet.clone(),
            rds_hot: sw.fet.rds_on * sw.rds_hot_factor,
            vgs: sw.vgs,
            rg: sw.rg,
            kind: Kind::Diode,
            diode_vf: sw.rectifier.diode.vf,
            diode_rd: sw.rectifier.diode.rd,
            sync: sw.fet.clone(),
            sync_rds_hot: 0.0,
            sync_vgs: 10.0,
            dead_on: 30e-9,
            dead_off: 30e-9,
            comp0,
            f_cross: Some(2e3),
            step: 0.5,
            sepic: Some(Sepic {
                l2: parts.l2_self(),
                l2_r: 0.02,
                r_core2: Some(5e3),
                i_l2: p.l2.avg,
                c1: parts.c1,
                c1_esr: 0.002,
                c1_esl: 1e-9,
                k: coupled.then_some(parts.k),
                damper: damper.then_some(crate::sepic::Damper { rd: 2.0, cd: 40e-6 }),
            }),
            ctl,
        }
    }

    /// Every arrangement × mode × amplifier draws a connected schematic with C1, L2, the diode between the diode node and OUT, and the K
    /// statement only for the coupled inductor; the text reads clearly.
    #[test]
    fn sepic_schematics_are_connected() {
        for t in [Topology::Sepic, Topology::Cuk, Topology::Zeta] {
            for (coupled, damper) in [(false, false), (false, true), (true, false), (true, true)] {
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        let e = export(t, coupled, damper, mode, amp);
                        assert!(drawing_problems(&e).is_empty(), "{t:?} coupled {coupled} damper {damper} {mode:?} {amp:?}: {:?}", drawing_problems(&e));
                        for (name, c) in [("open", open_loop(&e)), ("closed", closed_loop(&e))] {
                            for needle in ["SYMATTR InstName C1", "SYMATTR InstName L2", "SYMATTR InstName L1", "SYMATTR InstName D_R", "DRECT", "XB", "M_MAIN"] {
                                assert!(c.contains(needle), "{t:?} {name}: {needle}");
                            }
                            assert_eq!(c.contains("K1 L1 L2"), coupled, "{t:?} {name}");
                            assert_eq!(c.lines().any(|l| l == "SYMATTR InstName R_D") && c.lines().any(|l| l == "SYMATTR InstName C_D"), damper, "{t:?} {name}");
                            let ic = if t == Topology::Cuk { ".ic V(OUT)=-12" } else { ".ic V(OUT)=12" };
                            assert!(c.contains(ic), "{t:?} {name}: {ic}");
                            assert!(!c.contains("I(L1)=") && !c.contains("I(L2)="), "{t:?} {name}: no forced inductor currents");
                            assert!(crate::ltspice::text_overlaps(&c).is_empty(), "{t:?} {name}: {:?}", crate::ltspice::text_overlaps(&c));
                        }
                    }
                }
            }
        }
    }

    /// With OPD_LTSPICE=<LTspice.exe>: LTspice turns every arrangement's files (SEPIC, Cuk, Zeta; coupled or
    /// separate inductors; with and without the damper; both modes and amplifiers) into netlists.
    #[test]
    #[ignore]
    fn ltspice_netlists() {
        let mut files = Vec::new();
        for t in [Topology::Sepic, Topology::Cuk, Topology::Zeta] {
            for (coupled, damper) in [(false, false), (false, true), (true, false), (true, true)] {
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        let e = export(t, coupled, damper, mode, amp);
                        let base = format!("{}_{}_{}_{mode:?}_{amp:?}", t.name().to_lowercase().replace('ć', "c"), if coupled { "coupled" } else { "separate" }, if damper { "damper" } else { "plain" });
                        files.push((format!("{base}_open"), open_loop(&e)));
                        files.push((format!("{base}_closed"), closed_loop(&e)));
                    }
                }
            }
        }
        crate::ltspice::netlist_files("sepic", files);
    }

    /// OPD_ASC_DIR=<dir>: write the variants of the family (for a run in LTspice).
    #[test]
    fn write_sepic_variants() {
        let Ok(dir) = std::env::var("OPD_ASC_DIR") else { return };
        for t in [Topology::Sepic, Topology::Cuk, Topology::Zeta] {
            for coupled in [false, true] {
                for mode in Mode::ALL {
                    let e = export(t, coupled, true, mode, Amp::Gm);
                    let base = std::path::Path::new(&dir).join(format!("{}_{}_{mode:?}", t.name().to_lowercase().replace('ć', "c"), if coupled { "coupled" } else { "separate" }));
                    std::fs::write(base.with_extension("open.asc"), open_loop(&e)).unwrap();
                    std::fs::write(base.with_extension("closed.asc"), closed_loop(&e)).unwrap();
                }
            }
        }
    }
}
