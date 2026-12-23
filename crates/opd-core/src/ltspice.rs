// SPDX-License-Identifier: GPL-3.0-or-later
//! LTspice export (F30, design note `design/flyback_ltspice.md`): the designed flyback as two LTspice
//! schematics (.asc), built from the app's values with LTspice's generic elements (no vendor models; a
//! commented `.lib` line marks where one goes).
//!
//! - Open loop: the FET driven at the operating point's duty cycle.
//! - Closed loop: a behavioural peak current-mode controller (384x-like: clock, set-reset latch, sense
//!   resistor plus slope ramp against COMP, leading-edge blanking, maximum duty), the TL431 + optocoupler
//!   network of tab 7, an FRA device in the loop (for `.fra`) and a load step on the main output.
//!
//! Both have the same input: an AC line or DC source (`.param ac`), a LISN per line, the tab 8 filter
//! (X capacitor, CM choke, DM inductance, Y capacitors), the bridge, the bulk bank and its damping, and the
//! drain-to-earth capacitance. SPICE ground `0` is earth; the primary return is node PGND; the secondary
//! return is tied to earth. The transformer is linear coupled inductors with K = 1 and the
//! primary-referred leakage (tab 4) as a series inductor, each winding with its DC resistance and an R ∥ L for the extra AC resistance, plus a resistor
//! for the core loss.
//!
//! The schematics are drawn like a textbook (design note §7, reference drawings in `design/ltspice_layout/`):
//! parts joined by wires, net labels only for the jumps between blocks (GATE, CS, DRV, COMP, the outputs).
//! Every pin also records the net it is meant to be on; the tests trace the drawn wires and labels and
//! check that they make exactly those nets.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::fmt::Write as _;

use crate::capacitors::{self, AcInput, CapPart};
use crate::control;
use crate::emi;
use crate::flyback::{operate, Design, Spec};
use crate::magnetics as mag;
use crate::rectifier::{Kind, Rectifier};
use crate::switching::{self as sw, Fet};

/// COMP voltage at zero current-sense threshold (V): two diode drops in a 384x (GUESS, typical).
pub const COMP_OFFSET: f64 = 1.4;
/// COMP pull-up supply (V): the 5 V reference of a 384x.
pub const V_PULLUP: f64 = 5.0;
/// Leading-edge blanking (s, GUESS, typical).
pub const T_BLANK: f64 = 150e-9;
/// Junction capacitance across each output rectifier (F, GUESS) so the off-state ringing has a capacitance.
pub const C_JUNCTION: f64 = 100e-12;
// The rectifier capacitance gets a series R and the leakage a parallel R (GUESS damping, standing in for
// the high-frequency losses of a real build): undamped, the ringing after every edge forces tiny time
// steps (default example: 30 s and 430 MB of waveforms against 4.5 s and 66 MB, results within 0.5 %).
/// TL431 transconductance (A/V, GUESS) and current limit (A).
pub const TL431_GM: f64 = 1.0;
pub const TL431_I_MAX: f64 = 0.1;
/// Error amplifier open-loop gain (V/V, GUESS: 80 dB, no pole) in the error-amplifier control modes.
pub const EA_GAIN: f64 = 1e4;

/// One winding: inductance (H), DC resistance and AC resistance at the switching frequency (Ω).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Winding {
    pub l: f64,
    pub rdc: f64,
    pub rac: f64,
}

/// One output: its winding, rectifier (LTspice idealised diode: threshold and on-resistance) and bank.
#[derive(Debug, Clone, PartialEq)]
pub struct Out {
    pub name: String,
    pub vout: f64,
    pub iout: f64,
    pub winding: Winding,
    pub vfwd: f64,
    pub ron: f64,
    /// A synchronous rectifier, exported as an ideal diode with R_DS(on) only.
    pub sync: bool,
    /// This winding's own leakage (H, referred to it; 0 = none), from the star model of the winding build.
    pub leakage: f64,
    pub bank: Vec<CapPart>,
}

/// Everything the two schematics need, in SI units.
#[derive(Debug, Clone, PartialEq)]
pub struct Export {
    pub fsw: f64,
    /// Operating point (the sliders): input voltage (V) and load (fraction of full load).
    pub vin: f64,
    pub load: f64,
    /// Duty cycle at that point (open loop).
    pub duty: f64,
    pub primary: Winding,
    /// Leakage in series with the primary (H). With a transformer build, the primary's branch of the star model
    /// (`magnetics::star_leakage`), each secondary's own branch in `Out::leakage`, all scaled so the primary sees
    /// tab 4's leakage with every secondary conducting; without one, all of tab 4's leakage. The windings
    /// themselves are coupled with K = 1.
    pub leakage: f64,
    /// Tab 4's leakage (H): what the primary sees with every secondary conducting. `leakage` is only the
    /// primary's own share of it when the build gives each secondary a branch (FLY-09, maintainer 2026-11-08: the
    /// schematic's `L_LK` did not match the app's number because this total was not on the drawing).
    pub leakage_total: f64,
    /// Resistor across the primary for the core loss at the operating point (Ω).
    pub r_core: Option<f64>,
    pub outputs: Vec<Out>,
    pub main: usize,
    pub fet: Fet,
    pub vgs: f64,
    pub rg: f64,
    pub rds_hot: f64,
    /// FET model fit: peak drain current at Vin min, full load (A), and the drain voltage at turn-off (V).
    pub i_pk: f64,
    pub v_off: f64,
    /// RCD clamp R (Ω) and C (F).
    pub clamp: Option<(f64, f64)>,
    pub bulk: Vec<CapPart>,
    pub filter: emi::Build,
    pub ac: AcInput,
    pub ctl: control::Build,
    /// Controller duty limit.
    pub dmax: f64,
    /// Crossover from tab 7 at the operating point (Hz).
    pub f_cross: Option<f64>,
    /// Load step on the main output, as a fraction of the slider load.
    pub step: f64,
    /// Start values (closed loop, before the step): COMP to PGND (V), TL431 cathode (V).
    pub comp0: f64,
    pub k0: f64,
}

/// What the export is made from.
pub struct Inputs<'a> {
    /// The stage as built (with the fed-back losses, if any).
    pub spec: &'a Spec,
    pub design: &'a Design,
    /// The transformer build (winding resistances, core loss); `None`: ideal windings.
    pub magnetics: Option<&'a mag::Build>,
    pub sw: &'a sw::Build,
    pub rects: &'a [Rectifier],
    pub caps: &'a capacitors::Build,
    pub emi: &'a emi::Build,
    pub ctl: &'a control::Build,
    pub vin: f64,
    pub load: f64,
    pub step: f64,
}

/// Collect the values for the schematics.
pub fn export(i: &Inputs) -> Export {
    let (spec, design) = (i.spec, i.design);
    let op = operate(spec, design, i.vin, i.load);
    let ratios = design.turns_ratios(spec);
    let res = i.magnetics.filter(|b| b.secondaries.len() == spec.outputs.len()).map(|b| mag::evaluate(b, spec, &op));
    let winding = |k: usize, ratio: f64| {
        let r = res.as_ref().and_then(|r| r.windings.get(k));
        Winding { l: design.lp / (ratio * ratio), rdc: r.map_or(0.0, |w| w.rdc), rac: r.map_or(0.0, |w| w.rac) }
    };
    // Leakage per winding (maintainer's review 2026-10-24: each secondary's own leakage, for cross-regulation).
    let total = i.sw.leakage.max(0.0);
    let star = i
        .magnetics
        .filter(|b| b.secondaries.len() == spec.outputs.len())
        .and_then(|b| mag::star_leakage(b, spec))
        .filter(|st| mag::star_total(st) > 0.0);
    let (lk_primary, lk_secs): (f64, Vec<f64>) = match &star {
        Some(st) => {
            let k = total / mag::star_total(st);
            (st[0] * k, st[1..].iter().zip(&ratios).map(|(l, r)| l * k / (r * r)).collect())
        }
        None => (total, vec![0.0; spec.outputs.len()]),
    };
    let r_core = res.as_ref().map(|r| r.p_core).filter(|&p| p > 0.0).map(|p| {
        (op.vin * op.vin * op.t_on + design.v_r * design.v_r * op.t_off) * spec.fsw / p
    });
    let outputs = spec
        .outputs
        .iter()
        .enumerate()
        .map(|(k, o)| {
            let (vfwd, ron, sync) = match i.rects.get(k) {
                Some(r) if r.kind == Kind::Sync => (0.0, r.sync.fet.rds_on * r.sync.rds_hot_factor, true),
                Some(r) => (r.diode.vf, r.diode.rd, false),
                None => (o.vf, 0.0, false),
            };
            Out {
                name: o.name.clone(),
                vout: o.vout,
                iout: o.iout,
                winding: winding(k + 1, ratios[k]),
                vfwd,
                ron: ron.max(1e-3),
                sync,
                leakage: lk_secs[k],
                bank: i.caps.outputs.get(k).cloned().unwrap_or_default(),
            }
        })
        .collect();
    let s = i.sw;
    let c = i.ctl;
    let op0 = operate(spec, design, i.vin, i.load * (1.0 - i.step));
    let comp0 = (COMP_OFFSET + c.a_cs * (c.rs * op0.primary.max + c.se * op0.t_on)).clamp(COMP_OFFSET, V_PULLUP);
    // LED current that holds COMP there, and the cathode voltage it needs.
    let i_led = (V_PULLUP - comp0) / (c.r_pull * c.ctr);
    let k0 = (c.v_led_branch(spec.outputs[spec.main].vout) - c.v_led - i_led * c.r_d).max(control::TL431_VKA_MIN);
    Export {
        fsw: spec.fsw,
        vin: i.vin,
        load: i.load,
        duty: op.duty,
        primary: winding(0, 1.0),
        leakage: lk_primary,
        leakage_total: total,
        r_core,
        outputs,
        main: spec.main,
        fet: s.fet.clone(),
        vgs: s.vgs,
        rg: s.rg,
        rds_hot: s.fet.rds_on * s.rds_hot_factor,
        i_pk: operate(spec, design, spec.vin_min, 1.0).primary.max,
        v_off: sw::evaluate(spec, design, s, &op).v_off,
        clamp: sw::clamp_for(spec, design, s).map(|cl| (cl.r, cl.c)),
        bulk: i.caps.input.clone(),
        filter: i.emi.clone(),
        ac: i.caps.ac.clone().unwrap_or(AcInput { vac_min: spec.vin_min / 2f64.sqrt(), f_line: 50.0, v_bridge: 2.0, hold_up: 0.0 }),
        ctl: c.clone(),
        dmax: (spec.dmax + 0.05).min(0.95),
        f_cross: control::analyse(spec, design, c, &i.caps.outputs, i.vin, i.load, control::CHECK_POINTS).2.fc,
        step: i.step,
        comp0,
        k0,
    }
}

/// Largest time step of an open-loop run whose emissions are read (s): a third of the faster switching edge of the drive
/// (`sw::gate_times`), 1-10 ns. LTspice's own adaptive step under-resolves the edges and the differential level above
/// roughly 3 MHz x 10 ns / t_edge comes out 10-40 dB too high (found 2026-10-31, design/pfc_ltspice.md L11).
pub(crate) fn open_dt_max(fet: &Fet, vgs: f64, rg: f64) -> f64 {
    sw::gate_times(fet, vgs, rg).map_or(10e-9, |t| (t.t_rise.min(t.t_fall) / 3.0).clamp(1e-9, 10e-9))
}

/// A SPICE number with a scale suffix and up to four significant digits: 4.7e-6 → "4.7u".
pub fn num(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return "0".into();
    }
    let a = x.abs();
    let scales = [(1e9, "G"), (1e6, "Meg"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "u"), (1e-9, "n"), (1e-12, "p"), (1e-15, "f")];
    let (scale, suffix) = scales.into_iter().find(|(s, _)| a >= s * 0.99995).unwrap_or((1e-15, "f"));
    let v = x / scale;
    let decimals = if v.abs() >= 99.995 { 1 } else if v.abs() >= 9.9995 { 2 } else { 3 };
    let mut s = format!("{v:.decimals$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    format!("{s}{suffix}")
}

/// A point on the LTspice sheet (y grows downward; parts and wires sit on a 16-unit grid).
pub(crate) type P = (i32, i32);

/// Rotations about the symbol's position, as LTspice writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rot {
    R0,
    R90,
    R180,
    R270,
}

impl Rot {
    /// Where a symbol's pin offset lands after the rotation (design note §7).
    fn apply(self, (x, y): P) -> P {
        match self {
            Rot::R0 => (x, y),
            Rot::R90 => (-y, x),
            Rot::R180 => (-x, -y),
            Rot::R270 => (y, -x),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Rot::R0 => "R0",
            Rot::R90 => "R90",
            Rot::R180 => "R180",
            Rot::R270 => "R270",
        }
    }
}

/// The symbols used, with their pin positions at R0 in SPICE order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sym {
    Res,
    Cap,
    Ind2,
    Diode,
    Nmos,
    Voltage,
    Bv,
    Bi,
    Current,
    F,
    Fra,
    SrFlop,
}

impl Sym {
    fn name(self) -> &'static str {
        match self {
            Sym::Res => "res",
            Sym::Cap => "cap",
            Sym::Ind2 => "ind2",
            Sym::Diode => "diode",
            Sym::Nmos => "nmos",
            Sym::Voltage => "voltage",
            Sym::Bv => "bv",
            Sym::Bi => "bi",
            Sym::Current => "current",
            Sym::F => "f",
            Sym::Fra => "fra",
            Sym::SrFlop => "Digital\\\\srflop",
        }
    }

    /// Res / ind2: 1, 2 (ind2 draws its dot next to pin 2). Cap: 1, 2. Diode: anode, cathode. Nmos: drain,
    /// gate, source. Voltage / bv: +, −. Bi / current / f: + (current leaves through the source to −), −.
    /// Fra: low-impedance side (the regulated output), feedback side. SrFlop: S, R, Q, common (the unused
    /// /Q goes to common).
    fn pins(self) -> &'static [P] {
        match self {
            Sym::Res | Sym::Ind2 => &[(16, 16), (16, 96)],
            Sym::Cap | Sym::Diode => &[(16, 0), (16, 64)],
            Sym::Nmos => &[(48, 0), (0, 80), (48, 96)],
            Sym::Voltage | Sym::Bv => &[(0, 16), (0, 96)],
            Sym::Bi | Sym::Current | Sym::F => &[(0, 0), (0, 80)],
            Sym::Fra => &[(0, -64), (0, 0)],
            Sym::SrFlop => &[(-48, 48), (-48, 96), (48, 48), (-48, 128)],
        }
    }
}

/// Label positions (WINDOW 0 = name, 3 = value) that read well for a symbol and rotation, from LTspice's
/// own examples and our screenshots (design note §7); empty: the symbol's defaults (right of an upright part).
fn windows(sym: Sym, rot: Rot) -> &'static [&'static str] {
    match (sym, rot) {
        (Sym::Res | Sym::Ind2, Rot::R90) => &["WINDOW 0 0 56 VBottom 2", "WINDOW 3 32 56 VTop 2"],
        (Sym::Ind2, Rot::R270) => &["WINDOW 0 32 56 VTop 2", "WINDOW 3 0 56 VBottom 2"],
        (Sym::Cap | Sym::Diode, Rot::R90) => &["WINDOW 0 0 32 VBottom 2", "WINDOW 3 32 32 VTop 2"],
        (Sym::Diode, Rot::R270) => &["WINDOW 0 32 32 VTop 2", "WINDOW 3 0 32 VBottom 2"],
        (Sym::Diode, Rot::R180) => &["WINDOW 0 -8 48 Right 2", "WINDOW 3 -8 16 Right 2"],
        (Sym::Ind2, Rot::R180) => &["WINDOW 0 -24 72 Right 2", "WINDOW 3 -24 40 Right 2"],
        // The name 16 lower than LTspice's default: clear of a wire along the top pin (T11).
        (Sym::Cap, Rot::R0) => &["WINDOW 0 24 24 Left 2", "WINDOW 3 24 56 Left 2"],
        _ => &[],
    }
}

/// Labels on the left of an upright resistor, capacitor or inductor, and of an upright source.
pub(crate) const LEFT: &[&str] = &["WINDOW 0 -8 40 Right 2", "WINDOW 3 -8 72 Right 2"];
pub(crate) const LEFT_SRC: &[&str] = &["WINDOW 0 -40 40 Right 2", "WINDOW 3 -40 72 Right 2"];
/// A horizontal (R90) resistor or inductor with its name and value stacked above it, 16 right of centre: for a part
/// in a parallel pair, whose joining wires run below it (T11).
pub(crate) const ABOVE_H: &[&str] = &["WINDOW 0 0 40 VBottom 2", "WINDOW 3 -32 40 VBottom 2"];
/// The same with both labels below.
pub(crate) const BELOW_H: &[&str] = &["WINDOW 0 32 56 VTop 2", "WINDOW 3 64 56 VTop 2"];

/// A schematic under construction: symbols, wires, net labels, drawing lines and texts. Every pin also
/// records the net it is meant to be on, so the tests can check the drawing against the circuit.
#[derive(Default)]
pub(crate) struct Sheet {
    syms: String,
    wires: Vec<(P, P)>,
    flags: Vec<(P, String)>,
    lines: Vec<(P, P)>,
    texts: Vec<(P, String)>,
    pins: Vec<(P, String, String)>,
}

impl Sheet {
    /// Place `sym` at `at` turned `rot`; `win`: label positions (else [`windows`]); `nets`: the net each pin
    /// is meant to be on. Returns the pin positions in SPICE order.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn part(&mut self, sym: Sym, at: P, rot: Rot, inst: &str, value: &str, win: Option<&[&str]>, attrs: &[(&str, String)], nets: &[&str]) -> Vec<P> {
        assert_eq!(nets.len(), sym.pins().len(), "{inst}: one net per pin");
        let pins: Vec<P> = sym.pins().iter().map(|&p| rot.apply(p)).map(|(dx, dy)| (at.0 + dx, at.1 + dy)).collect();
        let _ = writeln!(self.syms, "SYMBOL {} {} {} {}", sym.name(), at.0, at.1, rot.name());
        for w in win.unwrap_or(windows(sym, rot)) {
            let _ = writeln!(self.syms, "{w}");
        }
        let _ = writeln!(self.syms, "SYMATTR InstName {inst}");
        if !value.is_empty() {
            let _ = writeln!(self.syms, "SYMATTR Value {value}");
        }
        if sym == Sym::Ind2 {
            let _ = writeln!(self.syms, "SYMATTR Type ind");
        }
        for (k, v) in attrs {
            let _ = writeln!(self.syms, "SYMATTR {k} {v}");
        }
        for (p, n) in pins.iter().zip(nets) {
            self.pins.push((*p, n.to_string(), inst.to_string()));
        }
        pins
    }

    /// A two-pin part with the default labels and no extra attributes.
    pub(crate) fn two(&mut self, sym: Sym, at: P, rot: Rot, inst: &str, value: &str, a: &str, b: &str) -> Vec<P> {
        self.part(sym, at, rot, inst, value, None, &[], &[a, b])
    }

    /// A capacitor bank part (`count` in parallel as one capacitor with its ESR and ESL), upright at `at`.
    pub(crate) fn bank(&mut self, at: P, inst: &str, p: &CapPart, a: &str, b: &str) -> Vec<P> {
        let n = p.count.max(1) as f64;
        let line = format!("Rser={} Lser={}", num(p.esr / n), num(p.esl / n));
        self.part(Sym::Cap, at, Rot::R0, inst, &num(p.c * n), None, &[("SpiceLine", line)], &[a, b])
    }

    /// Straight wires through `pts`; a junction is always a wire end (LTspice draws its dot).
    pub(crate) fn wire(&mut self, pts: &[P]) {
        for w in pts.windows(2) {
            assert!(w[0].0 == w[1].0 || w[0].1 == w[1].1, "wire {:?} -> {:?} is not straight", w[0], w[1]);
            if w[0] != w[1] {
                self.wires.push((w[0], w[1]));
            }
        }
    }

    /// A wire along `y` through every x in `xs` (sorted, a junction at each).
    pub(crate) fn rail(&mut self, y: i32, xs: &[i32]) {
        let mut xs = xs.to_vec();
        xs.sort_unstable();
        xs.dedup();
        let pts: Vec<P> = xs.into_iter().map(|x| (x, y)).collect();
        self.wire(&pts);
    }

    pub(crate) fn flag(&mut self, p: P, name: &str) {
        self.flags.push((p, name.to_string()));
    }

    /// A short horizontal wire from `p` ending in a net label (labels read sideways on a bare pin).
    pub(crate) fn stub(&mut self, p: P, name: &str, dx: i32) {
        let q = (p.0 + dx, p.1);
        self.wire(&[p, q]);
        self.flag(q, name);
    }

    pub(crate) fn line(&mut self, a: P, b: P) {
        self.lines.push((a, b));
    }

    /// A text (`;` comment or `!` directive first); LTspice keeps it on one line with `\n` between lines.
    pub(crate) fn text(&mut self, at: P, t: &str) {
        self.texts.push((at, t.replace('\n', "\\n")));
    }

    pub(crate) fn bottom(&self) -> i32 {
        let pts = self.wires.iter().flat_map(|w| [w.0, w.1]).chain(self.pins.iter().map(|p| p.0)).chain(self.flags.iter().map(|f| f.0));
        pts.map(|p| p.1).max().unwrap_or(0)
    }

    pub(crate) fn finish(self) -> String {
        let pts: Vec<P> = self.wires.iter().flat_map(|w| [w.0, w.1]).chain(self.pins.iter().map(|p| p.0)).chain(self.texts.iter().map(|t| t.0)).collect();
        let (x1, y1) = pts.iter().fold((0, 0), |a, p| (a.0.max(p.0), a.1.max(p.1)));
        let mut s = format!("Version 4\nSHEET 1 {} {}\n", x1 + 1200, y1 + 800);
        for (a, b) in &self.wires {
            let _ = writeln!(s, "WIRE {} {} {} {}", a.0, a.1, b.0, b.1);
        }
        for (p, n) in &self.flags {
            let _ = writeln!(s, "FLAG {} {} {n}", p.0, p.1);
        }
        s.push_str(&self.syms);
        for (a, b) in &self.lines {
            let _ = writeln!(s, "LINE Normal {} {} {} {} 0", a.0, a.1, b.0, b.1);
        }
        for (p, t) in &self.texts {
            let _ = writeln!(s, "TEXT {} {} Left 2 {t}", p.0, p.1);
        }
        s
    }

    /// What is wrong with the drawing: wire ends that touch nothing, and pins whose drawn connections differ
    /// from the nets they are meant to be on (a wrong coordinate shorts or opens a net). Empty when fine.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut parent: HashMap<P, P> = HashMap::new();
        fn find(parent: &mut HashMap<P, P>, p: P) -> P {
            let q = *parent.entry(p).or_insert(p);
            if q == p {
                return p;
            }
            let r = find(parent, q);
            parent.insert(p, r);
            r
        }
        let union = |parent: &mut HashMap<P, P>, a: P, b: P| {
            let (ra, rb) = (find(parent, a), find(parent, b));
            if ra != rb {
                parent.insert(ra, rb);
            }
        };
        for &(a, b) in &self.wires {
            union(&mut parent, a, b);
        }
        // Labels with the same name are one net.
        let mut by_name: HashMap<&str, P> = HashMap::new();
        for (p, n) in &self.flags {
            if let Some(&q) = by_name.get(n.as_str()) {
                union(&mut parent, *p, q);
            } else {
                by_name.insert(n, *p);
            }
        }
        let mut out = Vec::new();
        let ends: Vec<P> = self.wires.iter().flat_map(|w| [w.0, w.1]).collect();
        for &p in &ends {
            let touches = ends.iter().filter(|&&q| q == p).count() > 1 || self.pins.iter().any(|x| x.0 == p) || self.flags.iter().any(|f| f.0 == p);
            if !touches {
                out.push(format!("wire end {p:?} touches nothing"));
            }
        }
        let mut net_root: HashMap<&str, (P, &str)> = HashMap::new();
        let mut root_net: HashMap<P, &str> = HashMap::new();
        for (p, net, inst) in &self.pins {
            let r = find(&mut parent, *p);
            match net_root.get(net.as_str()) {
                Some(&(r0, i0)) if r0 != r => out.push(format!("{inst} pin at {p:?} is not connected to net {net} (as {i0} is)")),
                None => {
                    net_root.insert(net, (r, inst));
                }
                _ => {}
            }
            match root_net.get(&r) {
                Some(&other) if other != net => out.push(format!("{inst} pin at {p:?} (net {net}) is connected to net {other}")),
                None => {
                    root_net.insert(r, net);
                }
                _ => {}
            }
        }
        // A label names its net: it must be the net the pins there are meant to be on.
        for (p, n) in &self.flags {
            let r = find(&mut parent, *p);
            if let Some(&net) = root_net.get(&r) {
                if net != n {
                    out.push(format!("label {n} at {p:?} is on net {net}"));
                }
            }
        }
        out
    }
}

/// The y of the bus rail (BUS), the primary return rail (PGND) and the two mains lines.
const YB: i32 = -112;
const YG: i32 = YB + 640;
const LINE_Y: i32 = 16;
const NEUTRAL_Y: i32 = 304;

/// Junction x positions on the BUS and PGND rails, drawn at the end as one wire each.
#[derive(Default)]
struct Rails {
    bus: Vec<i32>,
    pgnd: Vec<i32>,
}

/// A SPICE directive text (`!`) from lines.
pub(crate) fn directive(lines: &[String]) -> String {
    format!("!{}", lines.join("\\n"))
}

/// A comment text (`;`) from lines.
pub(crate) fn comment(lines: &[&str]) -> String {
    format!(";{}", lines.join("\\n"))
}

fn out_net(k: usize) -> String {
    format!("OUT{}", k + 1)
}

/// The LTspice VDMOS card for the main FET (fit GUESS, design note §3): threshold and Kp from the Miller
/// plateau at the peak current, Rd for R_DS(on) when hot, Cgs from Qgs, Cgd split between low and high
/// drain voltage from Qgd, Coss as a constant body-diode capacitance.
fn vdmos(e: &Export) -> String {
    vdmos_card("QMAIN", &e.fet, e.i_pk, e.vgs, e.rds_hot, e.v_off)
}

/// A VDMOS card named `name` fitted to datasheet values (design note §3): threshold and Kp from the Miller plateau
/// at `i_pk`, Rd for `rds_hot` at `vgs`, Cgs from Qgs, Cgd split between low and high drain voltage (`v_off`) from
/// Qgd, Coss as a constant body-diode capacitance, Is for V_SD at 1 A.
pub(crate) fn vdmos_card(name: &str, f: &Fet, i_pk: f64, vgs: f64, rds_hot: f64, v_off: f64) -> String {
    let ov = f.v_miller - f.vgs_th;
    let kp = if ov > 0.1 { 2.0 * i_pk.max(0.1) / (ov * ov) } else { 20.0 };
    let r_ch = if vgs > f.vgs_th { 1.0 / (kp * (vgs - f.vgs_th)) } else { 0.0 };
    let rd = (rds_hot - r_ch).max(0.2 * rds_hot);
    let cgs = f.qgs / f.v_miller.max(1.0);
    let cgd_min = 0.5 * f.qgd / v_off.max(10.0);
    let cgd_max = 0.5 * f.qgd / f.v_miller.max(1.0);
    let cjo = (f.coss - cgd_min).max(0.1 * f.coss);
    let is = (-f.vsd / 0.02585).exp();
    format!(
        ".model {name} VDMOS(Vto={} Kp={} Rd={} Cgs={} Cgdmin={} Cgdmax={} Cjo={} m=0 Is={} Vds={} Ron={} Qg={} mfg=OPD)",
        num(f.vgs_th),
        num(kp),
        num(rd),
        num(cgs),
        num(cgd_min),
        num(cgd_max),
        num(cjo),
        num(is),
        num(f.vds_max),
        num(f.rds_on),
        num(f.qg)
    )
}

/// Parameters shared by both files.
fn params(e: &Export) -> Vec<String> {
    vec![
        format!(".param fsw={} tsw={{1/fsw}}", num(e.fsw)),
        format!(".param ac=0 vin={} vac={} fline={} vbr={}", num(e.vin), num(e.ac.vac_min), num(e.ac.f_line), num(e.ac.v_bridge)),
        format!(".param load={} vgs={}", num(e.load), num(e.vgs)),
    ]
}

fn models(e: &Export) -> Vec<String> {
    let mut m = vec![
        vdmos(e),
        ".model DBR D(Vfwd={vbr/2} Ron=50m)".to_string(),
        ".model DCL D(Vfwd=700m Ron=100m)".to_string(),
    ];
    for (k, o) in e.outputs.iter().enumerate() {
        m.push(format!(".model DR{} D(Vfwd={} Ron={})", k + 1, num(o.vfwd), num(o.ron)));
    }
    let names: Vec<String> = std::iter::once("L_P".to_string()).chain((1..=e.outputs.len()).map(|k| format!("L_S{k}"))).collect();
    m.push(format!("K1 {} 1", names.join(" ")));
    if e.filter.l_cm > 0.0 {
        m.push("K2 L_CM1 L_CM2 1".to_string());
    }
    m
}

/// Return net of output `k`: PGND for the take-over winding (it shares the primary 0 V), else earth.
fn out_return(e: &Export, k: usize) -> &'static str {
    if e.ctl.mode == control::Mode::TakeOver && k == e.main { "PGND" } else { "0" }
}

fn ic_lines(e: &Export, extra: &[String]) -> String {
    let mut ic = vec!["V(PGND)={-vbr/2}".to_string(), "V(BUS)={if(ac, sqrt(2)*vac-vbr, vin)-vbr/2}".to_string()];
    ic.extend(e.outputs.iter().enumerate().map(|(k, o)| match out_return(e, k) {
        "PGND" => format!("V({})={{{}-vbr/2}}", out_net(k), num(o.vout)),
        _ => format!("V({})={}", out_net(k), num(o.vout)),
    }));
    ic.extend(extra.iter().cloned());
    format!(".ic {}", ic.join(" "))
}

fn output_names(e: &Export) -> String {
    e.outputs.iter().enumerate().map(|(k, o)| format!("{} = {}", out_net(k), o.name)).collect::<Vec<_>>().join(", ")
}

const SAVE_HINT: &str = "Smaller waveform file: make the .save text a directive (right-click); then only those signals can be plotted.";

/// The optional `.save` line (written as a comment; made a directive, LTspice keeps only these signals and
/// the waveform file shrinks, but other nodes can no longer be probed after the run).
fn save_line(e: &Export, closed: bool) -> String {
    let mut v: Vec<String> = ["BUS", "PGND", "DRAIN", "GATE", "CS", "MEAS_L", "MEAS_N"].iter().map(|n| format!("V({n})")).collect();
    if e.clamp.is_some() {
        v.push("V(CLAMP)".into());
    }
    v.push("I(L_P)".into());
    v.push("Id(M_MAIN)".into());
    if !e.bulk.is_empty() {
        v.push("I(C_BULK1)".into());
    }
    for k in 0..e.outputs.len() {
        let n = k + 1;
        v.extend([format!("V(OUT{n})"), format!("V(SEC{n})"), format!("I(D_R{n})")]);
    }
    if closed {
        v.extend(["V(COMP)", "V(Q)", "V(TH)", "V(CSX)", "V(FB)", "I(I_STEP)"].iter().map(|s| s.to_string()));
        match e.ctl.mode {
            control::Mode::Opto => v.extend(["V(K)", "V(REF)", "I(V_LED)"].iter().map(|s| s.to_string())),
            control::Mode::TakeOver | control::Mode::Secondary => v.extend(["V(EAN)", "V(EAO)"].iter().map(|s| s.to_string())),
        }
    } else {
        v.push("V(DRV)".into());
    }
    format!(".save {}", v.join(" "))
}

/// One-page HTML guide to the two exported files (maintainer's request 2026-10-24): what is in them, how the
/// transformer and parts are modelled with this design's values, what to run and plot, and the limits.
/// Content follows design/flyback_ltspice.md.
pub fn help_html(e: &Export, title: &str, open_file: &str, closed_file: &str) -> String {
    use std::fmt::Write;
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut h = String::new();
    let _ = write!(
        h,
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{t}: LTspice files</title><style>\
         body{{font-family:sans-serif;font-size:13px;margin:24px;max-width:900px;color:#222}}h1{{font-size:21px}}\
         h2{{font-size:16px;margin-top:24px;border-bottom:1px solid #ccc}}table{{border-collapse:collapse;margin:6px 0}}\
         td,th{{border:1px solid #ccc;padding:3px 7px;text-align:left}}th{{background:#f2f2f2}}tr:nth-child(even) td{{background:#f6f8fb}}\
         code{{background:#f2f2f2;padding:0 3px}}.g{{color:#a60}}</style></head><body>\
         <h1>{t}: LTspice files</h1><p>Written by Open Power Designer next to the project. \
         <span class=\"g\">GUESS</span> marks typical values standing in for real part data.</p>",
        t = esc(title)
    );
    let _ = write!(
        h,
        "<h2>1. The two files</h2><table><tr><th></th><th>{o}</th><th>{c}</th></tr>\
         <tr><td>Gate drive</td><td>pulse source at a fixed duty cycle ({d:.1} %)</td><td>behavioural current-mode controller (latch, clock, sense, COMP)</td></tr>\
         <tr><td>Main output load</td><td>resistor at the slider load</td><td>resistor at (1 − step) × load plus a current step of {s:.0} % from <code>tstep</code></td></tr>\
         <tr><td>Analysis</td><td><code>.tran</code></td><td><code>.tran</code>; loop gain by the FRA device <code>@1</code> (its <code>.fra</code> line is a comment: enable it to measure)</td></tr></table>\
         <p>Both are the stage <b>as built</b> (whole turns, Lp from the gap, fed-back losses) at the sliders' operating point: \
         Vin {vin} V, load {load:.0} %, fsw {fsw}Hz. Change the <code>.param</code> lines to move the point: \
         <code>vin</code>, <code>load</code>, <code>ac</code> (0 = DC source, 1 = rectified AC line <code>vac</code> at <code>fline</code>).</p>",
        o = esc(open_file),
        c = esc(closed_file),
        d = 100.0 * e.duty,
        s = 100.0 * e.step,
        vin = num(e.vin),
        load = 100.0 * e.load,
        fsw = num(e.fsw)
    );
    h.push_str(
        "<h2>2. Transformer</h2><p>Linear coupled inductors: the windings are coupled with <code>K = 1</code> (ideal between the \
         secondaries, as the app assumes) and the leakage is one series inductor <code>L_LK</code> before the primary. \
         Inductance ratio = turns ratio squared. Each winding has its DC resistance as the inductor's series R; the extra AC \
         resistance (R_ac − R_dc) is a resistor in parallel with a small inductor (corner fsw/10), so DC sees R_dc and the \
         switching ripple sees R_ac, as on tab 3. No saturation: check B peak on tab 3.</p>\
         <table><tr><th>Winding</th><th>L</th><th>Np : Ns</th><th>R_dc</th><th>R_ac</th></tr>",
    );
    let row = |h: &mut String, name: &str, w: &Winding| {
        let _ = write!(h, "<tr><td>{}</td><td>{}H</td><td>{:.3}</td><td>{}Ω</td><td>{}Ω</td></tr>", esc(name), num(w.l), (e.primary.l / w.l).sqrt(), num(w.rdc), num(w.rac));
    };
    row(&mut h, "Primary L_P", &e.primary);
    for (k, o) in e.outputs.iter().enumerate() {
        row(&mut h, &format!("L_S{} ({})", k + 1, o.name), &o.winding);
    }
    let _ = write!(h, "</table><p>Leakage <code>L_LK</code> = {}H in series with the primary, damped by <code>R_LKD</code> (<span class=\"g\">GUESS</span>). ", num(e.leakage));
    let own: Vec<String> = e.outputs.iter().enumerate().filter(|(_, o)| o.leakage > 0.0).map(|(k, o)| format!("<code>L_LKS{}</code> {}H ({})", k + 1, num(o.leakage), esc(&o.name))).collect();
    if !own.is_empty() {
        let _ = write!(
            h,
            "Each secondary's own leakage sits in its return leg: {} (star model of the winding build, referred to each              winding, damped by <code>R_LKDS</code>); all scaled so the primary sees tab 4's leakage ({}H) with every secondary              conducting (<code>L_LK</code> plus the secondaries' branches, each times its turns ratio squared, in parallel). This is what makes the unregulated outputs move with load (cross-regulation). ",
            own.join(", "),
            num(e.leakage_total)
        );
    }
    match e.r_core {
        Some(r) => {
            let _ = write!(h, "Core loss: <code>R_CORE</code> = {}Ω across the primary, sized to dissipate the tab 3 core loss at this operating point only.</p>", num(r));
        }
        None => h.push_str("Core loss: not modelled (no core loss at this point).</p>"),
    }
    let _ = write!(
        h,
        "<h2>Feedback: {}</h2><p>{}</p>",
        e.ctl.mode.name(),
        match e.ctl.mode {
            control::Mode::Opto => "TL431 (behavioural transconductance) with the type II network, LED through R_D, optocoupler as a current \
                source CTR × I_LED into COMP with R_PULL to 5 V and C_OPTO for its pole.",
            control::Mode::TakeOver => "The main output is a take-over winding on the primary 0 V: its return is <code>PGND</code>, not earth. \
                Divider R_FBT / R_FBB into the controller's error amplifier <code>B_EA</code> (gain 1e4, no pole, output 0-5 V: GUESS), \
                type II network R_COMP + C_COMP, C_HF from its output EAO to the inverting input; <code>B_COMP</code> copies EAO to COMP. The other outputs follow by \
                their turns (cross-regulation; one leakage for the whole transformer makes it look better than it is).",
            control::Mode::Secondary => "Controller on the secondary: divider into its error amplifier <code>B_EA</code> on earth (GUESS: gain \
                1e4, no pole), type II network around it; <code>B_ISO</code> copies its output to COMP on the primary (an ideal isolator \
                standing in for the pulse transformer or digital isolator).",
        }
    );
    let _ = write!(
        h,
        "<h2>3. Semiconductors and capacitors</h2><ul>\
         <li>Main FET <code>M_MAIN</code>: LTspice VDMOS fitted to the tab 4 values ({fet}: threshold, R_DS(on) hot, Q_gs, Q_gd, C_oss, body diode) \
         <span class=\"g\">GUESS</span> fit; a commented <code>.lib</code> line is the slot for the vendor model.</li>\
         <li>Rectifiers: idealised diodes (forward drop and on-resistance only, no reverse recovery); a synchronous rectifier is an ideal \
         diode with R_DS(on). 100 pF + damping resistor across each (<span class=\"g\">GUESS</span> junction capacitance).</li>\
         <li>Capacitors: tab 5 banks (C × count, ESR and ESL per part / count); bulk on the input side.</li>\
         <li>Clamp: RCD with the tab 4 R and C.</li></ul>",
        fet = esc(&e.fet.name)
    );
    h.push_str(
        "<h2>4. Input side and controller</h2><ul>\
         <li>Source, LISN per line (50 µH, 50 Ω: measure <code>V(MEAS_L)</code>, <code>V(MEAS_N)</code>), the tab 8 filter, bridge, bulk.</li>\
         <li>Ground: SPICE <code>0</code> is earth; the primary return is <code>PGND</code>. Plot primary nodes against it, \
         e.g. <code>V(DRAIN,PGND)</code>.</li>\
         <li>Closed loop: behavioural UC384x-type controller with typical values (<span class=\"g\">GUESS</span>), feedback as chosen on \
         tab 7 (see Feedback above). Replace them with the real parts' models for a final check. It starts from the <code>.ic</code> values \
         (no start-up, no soft start).</li></ul>\
         <h2>5. Running it</h2><ul>\
         <li>Open the <code>.asc</code> in LTspice and press Run. Waveform files are large (tens to hundreds of MB): the commented \
         <code>.save</code> line keeps only the key signals when made a directive.</li>\
         <li>Useful plots: <code>V(DRAIN,PGND)</code>, <code>I(L_P)</code>, <code>V(OUTn)</code>, <code>I(D_Rn)</code>; closed loop also \
         <code>V(COMP)</code> and the load step on the main output.</li>\
         <li>Compare with the app at the same point: tabs 2-4 (currents, voltages), tab 7 (loop gain).</li></ul>\
         <h2>6. Limits</h2><ul><li>No core saturation, one core-loss resistor for one operating point.</li>\
         <li>Leakage per winding from a star model (a fit: windings in the middle of a layered build get none of their          own); low-frequency values, no winding capacitance.</li>\
         <li>No reverse recovery, no SR timing.</li></ul></body></html>",
    );
    h
}

/// Load resistor (ohm) for an output with no current set.
const NO_LOAD: f64 = 1e6;

/// Run lengths in switching periods (maintainer's design run 2026-10-24: lightly loaded outputs with large banks gave
/// output time constants of 0.1-1 s, so the old "2 time constants up to 3000 periods" settling made a 90 ms,
/// 18 000-period closed-loop run and a 3 GB waveform file). The outputs start at their expected voltages (.ic),
/// so the closed loop settles at the loop's speed (5/fc) and the open loop drifts only a little: at least
/// `MIN_PERIODS`, the open loop up to one output time constant, at most `OPEN_MAX_PERIODS`.
const MIN_PERIODS: f64 = 300.0;
const OPEN_MAX_PERIODS: f64 = 1000.0;

/// Open-loop run length (s).
fn open_tstop(e: &Export) -> f64 {
    let tsw = 1.0 / e.fsw;
    tau_out(e).clamp(MIN_PERIODS * tsw, OPEN_MAX_PERIODS * tsw)
}

/// Closed loop: settling time before the load step (s), from the crossover (`fc`, Hz).
fn closed_tset(e: &Export, fc: f64) -> f64 {
    (5.0 / fc).max(MIN_PERIODS / e.fsw)
}

/// Longest output time constant R_load·C (s), at the slider load.
fn tau_out(e: &Export) -> f64 {
    e.outputs
        .iter()
        .filter(|o| o.iout > 0.0)
        .map(|o| o.vout / (o.iout * e.load.max(0.01)) * o.bank.iter().map(|p| p.c * p.count as f64).sum::<f64>())
        .fold(0.0, f64::max)
}

/// Input side (reference drawing `design/ltspice_layout/input_filter.asc`): line or DC source, LISN per line,
/// X capacitor, CM choke with its damping branch, DM inductance half per line, Y capacitors, bridge (two
/// diode columns between BUS and PGND), bleed resistor, bulk bank, damping. Returns the x where the power
/// stage starts.
fn input_block(s: &mut Sheet, e: &Export, r: &mut Rails) -> i32 {
    let f = &e.filter;
    let (l, n) = (LINE_Y, NEUTRAL_Y);
    s.text((-560, YB - 96), ";INPUT: line or DC source (.param ac), LISN (measure V(MEAS_L), V(MEAS_N)), tab 8 filter, bridge, tab 5 bulk");
    let src = s.part(Sym::Bv, (0, 0), Rot::R0, "B_LINE", "V=if(ac, sqrt(2)*vac*cos(2*pi*fline*time), vin+vbr)", Some(LEFT_SRC), &[], &["SRC_L", "0"]);
    s.wire(&[src[1], (0, n), (0, n + 32)]);
    s.flag((0, n + 32), "0");
    // LISN: 50 µH from the source; 100 nF + 50 Ω to earth, measured across the 50 Ω.
    let lisl = s.two(Sym::Ind2, (192, l - 16), Rot::R90, "L_LISN_L", "50u", "LINE_L", "SRC_L");
    let lisn = s.two(Sym::Ind2, (192, n - 16), Rot::R90, "L_LISN_N", "50u", "LINE_N", "0");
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
    if f.cx > 0.0 {
        let cx = s.part(Sym::Cap, (480, 128), Rot::R0, "C_X", &num(f.cx), None, &[("SpiceLine", format!("Rser={}", num(f.cx_esr.max(1e-3))))], &["LINE_L", "LINE_N"]);
        s.wire(&[(496, l), cx[0]]);
        s.wire(&[cx[1], (496, n)]);
    }
    // CM choke, both windings the same way round, with its damping branch (core loss, GUESS) across the L winding.
    let (l1, n1) = if f.l_cm > 0.0 {
        let cm1 = s.two(Sym::Ind2, (720, l - 16), Rot::R90, "L_CM1", &num(f.l_cm), "CM_L", "LINE_L");
        let cm2 = s.two(Sym::Ind2, (720, n - 16), Rot::R90, "L_CM2", &num(f.l_cm), "CM_N", "LINE_N");
        // R = 2·√(L_CM/C_Y) damps the CM resonance with the Y capacitors, the series 2·L_CM keeps 2/3 of the
        // choke's inductance at high frequency. Lossless, that resonance (35 kHz on the default example) built
        // up to ±12 kV in the simulation.
        let c_cm = (2.0 * f.cy + f.c_par).max(1e-12);
        let rcmd = s.part(Sym::Res, (720, l - 112), Rot::R90, "R_CMD", &num(2.0 * (f.l_cm / c_cm).sqrt()), Some(ABOVE_H), &[], &["CMD", "LINE_L"]);
        let lcmd = s.part(Sym::Ind2, (848, l - 112), Rot::R90, "L_CMD", &num(2.0 * f.l_cm), Some(ABOVE_H), &[], &["CM_L", "CMD"]);
        s.wire(&[(496, l), cm1[1]]);
        s.wire(&[(496, n), cm2[1]]);
        s.wire(&[cm1[1], rcmd[1]]);
        s.wire(&[rcmd[0], lcmd[1]]);
        s.wire(&[lcmd[0], (832, l)]);
        s.wire(&[cm1[0], (832, l)]);
        s.wire(&[cm2[0], (832, n)]);
        ("CM_L", "CM_N")
    } else {
        s.wire(&[(496, l), (832, l)]);
        s.wire(&[(496, n), (832, n)]);
        ("LINE_L", "LINE_N")
    };
    // Tab 8's DM inductance is for both lines together (the CM choke's leakage): half in each line. All of it in
    // one line would turn DM ripple into CM through the Y capacitors (default example: CM 50 dB too high).
    let (l2, n2) = if f.l_dm > 0.0 {
        let line = format!("Rser={}", num((0.5 * f.l_dm_dcr).max(1e-3)));
        let dm1 = s.part(Sym::Ind2, (1008, l - 16), Rot::R90, "L_DM1", &num(0.5 * f.l_dm), None, &[("SpiceLine", line.clone())], &["F_L", l1]);
        let dm2 = s.part(Sym::Ind2, (1008, n - 16), Rot::R90, "L_DM2", &num(0.5 * f.l_dm), None, &[("SpiceLine", line)], &["F_N", n1]);
        s.wire(&[(832, l), dm1[1]]);
        s.wire(&[dm1[0], (1088, l)]);
        s.wire(&[(832, n), dm2[1]]);
        s.wire(&[dm2[0], (1088, n)]);
        ("F_L", "F_N")
    } else {
        s.wire(&[(832, l), (1088, l)]);
        s.wire(&[(832, n), (1088, n)]);
        (l1, n1)
    };
    if f.cy > 0.0 {
        for (k, (y, net)) in [(l, l2), (n, n2)].into_iter().enumerate() {
            let c = s.two(Sym::Cap, (1072, y), Rot::R0, &format!("C_Y{}", k + 1), &num(f.cy), net, "0");
            s.wire(&[c[1], (1088, y + 96)]);
            s.flag((1088, y + 96), "0");
        }
    }
    // Bridge: two columns of diodes pointing up; the N line crosses the L column (no junction there).
    let (xa, xb) = (1248, 1408);
    s.wire(&[(1088, l), (xa, l)]);
    s.wire(&[(1088, n), (xb, n)]);
    let b1 = s.two(Sym::Diode, (xa + 16, l), Rot::R180, "D_B1", "DBR", l2, "BUS");
    let b3 = s.two(Sym::Diode, (xa + 16, l + 64), Rot::R180, "D_B3", "DBR", "PGND", l2);
    let b2 = s.two(Sym::Diode, (xb + 16, n), Rot::R180, "D_B2", "DBR", n2, "BUS");
    let b4 = s.two(Sym::Diode, (xb + 16, n + 64), Rot::R180, "D_B4", "DBR", "PGND", n2);
    s.wire(&[b1[1], (xa, YB)]);
    s.wire(&[b3[0], (xa, YG)]);
    s.wire(&[b2[1], (xb, YB)]);
    s.wire(&[b4[0], (xb, YG)]);
    r.bus.extend([xa, xb]);
    r.pgnd.extend([xa, xb]);
    s.flag((xa, YB), "BUS");
    s.flag((xa, YG), "PGND");
    let rb = s.two(Sym::Res, (1504, YG), Rot::R0, "R_BLEED", "10Meg", "PGND", "0");
    s.wire(&[(1520, YG), rb[0]]);
    s.flag(rb[1], "0");
    r.pgnd.push(1520);
    // Bulk bank and the damping branch across it.
    let mut x = 1632;
    for (k, p) in e.bulk.iter().enumerate() {
        let c = s.bank((x - 16, 128), &format!("C_BULK{}", k + 1), p, "BUS", "PGND");
        s.wire(&[(x, YB), c[0]]);
        s.wire(&[c[1], (x, YG)]);
        r.bus.push(x);
        r.pgnd.push(x);
        x += 192;
    }
    if f.rd > 0.0 && f.cd > 0.0 {
        let rd = s.two(Sym::Res, (x - 16, YB), Rot::R0, "R_DAMP", &num(f.rd), "BUS", "DAMP");
        let cd = s.two(Sym::Cap, (x - 16, YB + 128), Rot::R0, "C_DAMP", &num(f.cd), "DAMP", "PGND");
        s.wire(&[(x, YB), rd[0]]);
        s.wire(&[rd[1], cd[0]]);
        s.wire(&[cd[1], (x, YG)]);
        r.bus.push(x);
        r.pgnd.push(x);
        x += 192;
    }
    x
}

/// Power stage (reference drawing `design/ltspice_layout/flyback_stage_clamp_2out.asc`): the primary column
/// (leakage + its damping, Lp + core-loss resistor, the AC part of the winding resistance, FET, sense
/// resistor), the RCD clamp on its left, the gate drive, the drain-to-earth capacitance, the core, and one
/// row per output (winding facing the primary, AC resistance, rectifier with its damped capacitance, bank,
/// load, the load step on the main output). Returns the bottom y.
fn stage_block(s: &mut Sheet, e: &Export, x0: i32, closed: bool, r: &mut Rails) -> i32 {
    let xp = x0 + 640;
    let (xc1, xc2) = (xp - 544, xp - 416);
    s.text((xc1 - 32, YB - 96), ";POWER STAGE: clamp, transformer (K = 1, leakage L_LK), FET (tabs 3, 4)");
    if e.leakage_total > 0.0 && e.leakage_total != e.leakage {
        s.text((xc1 - 32, YB - 80), &format!(";Leakage seen from the primary, all outputs on: {}H (tab 4); L_LK is the primary's own share", num(e.leakage_total)));
    }
    // Primary column, top to bottom.
    let p = &e.primary;
    let top = if e.leakage > 0.0 {
        let lk = s.two(Sym::Ind2, (xp - 16, YB), Rot::R0, "L_LK", &num(e.leakage), "BUS", "LK");
        // Damps the leakage ringing with the drain capacitance at 2·√(L/C).
        let c_drain = (e.fet.coss + e.filter.c_par).max(10e-12);
        let rk = s.part(Sym::Res, (xp - 112, YB), Rot::R0, "R_LKD", &num(2.0 * (e.leakage / c_drain).sqrt()), Some(LEFT), &[], &["BUS", "LK"]);
        s.wire(&[(xp, YB), lk[0]]);
        s.wire(&[rk[0], lk[0]]);
        s.wire(&[rk[1], lk[1], (xp, YB + 128)]);
        "LK"
    } else {
        s.wire(&[(xp, YB), (xp, YB + 128)]);
        "BUS"
    };
    let has_ac = p.rac > p.rdc * 1.001;
    let pw = if has_ac { "PW" } else { "DRAIN" };
    let lp = s.part(Sym::Ind2, (xp - 16, YB + 128), Rot::R0, "L_P", &num(p.l), None, &[("SpiceLine", format!("Rser={}", num(p.rdc.max(1e-6))))], &[top, pw]);
    s.wire(&[(xp, YB + 128), lp[0]]);
    if let Some(rc) = e.r_core {
        let c = s.part(Sym::Res, (xp - 112, YB + 128), Rot::R0, "R_CORE", &num(rc), Some(LEFT), &[], &[top, pw]);
        s.wire(&[c[0], lp[0]]);
        s.wire(&[c[1], lp[1]]);
    }
    if has_ac {
        let ra = p.rac - p.rdc;
        // Labels 16 higher than the default: clear of the DRAIN label below.
        let rac = s.part(Sym::Res, (xp - 16, YB + 256), Rot::R0, "R_ACP", &num(ra), Some(&["WINDOW 0 36 24 Left 2", "WINDOW 3 36 56 Left 2"]), &[], &[pw, "DRAIN"]);
        let lac = s.part(Sym::Ind2, (xp - 112, YB + 256), Rot::R0, "L_ACP", &num(10.0 * ra / (2.0 * PI * e.fsw)), Some(LEFT), &[], &[pw, "DRAIN"]);
        s.wire(&[lp[1], rac[0]]);
        s.wire(&[lac[0], rac[0]]);
        s.wire(&[lac[1], rac[1]]);
    } else {
        s.wire(&[lp[1], (xp, YB + 352)]);
    }
    let drain = (xp, YB + 368);
    let m = s.part(Sym::Nmos, (xp - 48, YB + 384), Rot::R0, "M_MAIN", "QMAIN", None, &[], &["DRAIN", "GATE", "CS"]);
    s.wire(&[(xp, YB + 352), drain, m[0]]);
    s.flag(drain, "DRAIN");
    let cs = (xp, YB + 504);
    let rs = s.two(Sym::Res, (xp - 16, YB + 512), Rot::R0, "R_S", &num(e.ctl.rs), "CS", "PGND");
    s.wire(&[m[2], cs, rs[0]]);
    s.stub(cs, "CS", 64);
    s.wire(&[rs[1], (xp, YG)]);
    r.bus.push(xp);
    r.pgnd.push(xp);
    // RCD clamp: R and C from the bus down to the clamp line, the diode from the drain.
    if let Some((rv, cv)) = e.clamp {
        let rcl = s.two(Sym::Res, (xc1 - 16, YB), Rot::R0, "R_CL", &num(rv), "BUS", "CLAMP");
        let ccl = s.two(Sym::Cap, (xc2 - 16, YB + 16), Rot::R0, "C_CL", &num(cv), "BUS", "CLAMP");
        let dcl = s.two(Sym::Diode, (xp - 240, YB + 352), Rot::R90, "D_CL", "DCL", "DRAIN", "CLAMP");
        s.wire(&[(xc1, YB), rcl[0]]);
        s.wire(&[(xc2, YB), ccl[0]]);
        s.wire(&[rcl[1], (xc1, drain.1), (xc2, drain.1), dcl[1]]);
        s.wire(&[ccl[1], (xc2, drain.1)]);
        s.wire(&[dcl[0], drain]);
        s.flag((xc2, drain.1), "CLAMP");
        r.bus.extend([xc1, xc2]);
    }
    // Gate: R_G from the drive node DRV; open loop: the pulse source right here.
    let gate = (xp - 64, YB + 464);
    let rg = s.two(Sym::Res, (xp - 80, YB + 448), Rot::R90, "R_G", &num(e.rg), "GATE", "DRV");
    s.wire(&[rg[0], gate, m[1]]);
    s.flag(gate, "GATE");
    if closed {
        s.stub(rg[1], "DRV", -64);
    } else {
        let xv = xp - 288;
        let v = s.part(
            Sym::Voltage,
            (xv, YB + 448),
            Rot::R0,
            "V_DRV",
            "PULSE(0 {vgs} 0 10n 10n {duty*tsw} {tsw})",
            Some(&["WINDOW 0 -40 40 Right 2", "WINDOW 3 -160 256 Left 2"]),
            &[],
            &["DRV", "PGND"],
        );
        s.wire(&[v[0], (xp - 240, gate.1), rg[1]]);
        s.flag((xp - 240, gate.1), "DRV");
        s.wire(&[v[1], (xv, YG)]);
        r.pgnd.push(xv);
    }
    if e.filter.c_par > 0.0 {
        let c = s.two(Sym::Cap, (xp + 144, drain.1), Rot::R0, "C_PAR", &num(e.filter.c_par), "DRAIN", "0");
        s.wire(&[drain, c[0]]);
        s.flag(c[1], "0");
    }
    // Secondaries, one row each, facing the primary across the core.
    let xs = xp + 352;
    let mut bottom = YG;
    for (k, o) in e.outputs.iter().enumerate() {
        let n = k + 1;
        let top = YB + 16 + 416 * k as i32;
        let w = &o.winding;
        let gnd = out_return(e, k);
        // With its own leakage the return leg holds L_LKS (and R_LKDS across it): the rail moves down one part.
        let lk = o.leakage > 0.0;
        let ret = top + if lk { 240 } else { 160 };
        let (sec, out, j) = (format!("SEC{n}"), out_net(k), format!("J{n}"));
        let lks = format!("LKS{n}");
        let ls_low = if lk { lks.as_str() } else { gnd };
        let has_ac = w.rac > w.rdc * 1.001;
        let swn = if has_ac { format!("SW{n}") } else { sec.clone() };
        let ls = s.part(Sym::Ind2, (xs + 16, top + 96), Rot::R180, &format!("L_S{n}"), &num(w.l), None, &[("SpiceLine", format!("Rser={}", num(w.rdc.max(1e-6))))], &[ls_low, &swn]);
        if has_ac {
            let ra = w.rac - w.rdc;
            // R_ACS's labels below it, L_ACS's above it: nothing between the pair's joining wires (T11).
            let rac = s.part(Sym::Res, (xs + 288, top - 16), Rot::R90, &format!("R_ACS{n}"), &num(ra), Some(BELOW_H), &[], &[&sec, &swn]);
            let lac = s.part(Sym::Ind2, (xs + 288, top - 128), Rot::R90, &format!("L_ACS{n}"), &num(10.0 * ra / (2.0 * PI * e.fsw)), Some(ABOVE_H), &[], &[&sec, &swn]);
            s.wire(&[ls[1], rac[1]]);
            s.wire(&[rac[1], lac[1]]);
            s.wire(&[lac[0], rac[0]]);
        } else {
            s.wire(&[ls[1], (xs + 272, top)]);
        }
        let title = format!("Output {n}: {} ({} V, {} A{})", o.name, num(o.vout), num(o.iout), if o.sync { ", synchronous rectifier as an ideal diode" } else { "" });
        s.text((xs + 96, top - 224), &format!(";{title}"));
        let d = s.two(Sym::Diode, (xs + 400, top + 16), Rot::R270, &format!("D_R{n}"), &format!("DR{n}"), &sec, &out);
        let xj = xs + 352;
        s.wire(&[(xs + 272, top), (xj, top), d[0]]);
        s.flag((xj, top), &sec);
        // Rectifier capacitance (GUESS) damped at its ringing with the leakage referred to this winding.
        let l_ref = e.leakage * w.l / e.primary.l;
        let cj = s.two(Sym::Cap, (xs + 416, top - 128), Rot::R90, &format!("C_J{n}"), &num(C_JUNCTION), &j, &sec);
        let rj = s.two(Sym::Res, (xs + 528, top - 128), Rot::R90, &format!("R_J{n}"), &num((l_ref / C_JUNCTION).sqrt().max(1.0)), &out, &j);
        s.wire(&[(xj, top), cj[1]]);
        s.wire(&[cj[0], rj[1]]);
        s.wire(&[rj[0], (xs + 512, top)]);
        let mut tops = vec![d[1].0, xs + 512, xs + 608];
        s.flag((xs + 608, top), &out);
        let mut rets = vec![xs];
        let mut x = xs + 512;
        for (jdx, bp) in o.bank.iter().enumerate() {
            x += 192;
            let c = s.bank((x - 16, top), &format!("C_O{n}_{}", jdx + 1), bp, &out, gnd);
            s.wire(&[c[1], (x, ret)]);
            tops.push(x);
            rets.push(x);
        }
        let full = format!("{}/({}*load", num(o.vout), num(o.iout));
        let main = closed && k == e.main;
        x += 224;
        // A 0 A output (no load) gets a bleeder instead of V/(0*load), which LTspice rejects (division by zero).
        let load = if o.iout <= 0.0 {
            num(NO_LOAD)
        } else if main {
            format!("{{{full}*(1-step))}}")
        } else {
            format!("{{{full})}}")
        };
        let rl = s.two(Sym::Res, (x - 16, top - 16), Rot::R0, &format!("R_LOAD{n}"), &load, &out, gnd);
        s.wire(&[rl[1], (x, ret)]);
        tops.push(x);
        rets.push(x);
        if main {
            x += 384;
            let st = s.two(Sym::Current, (x, top), Rot::R0, "I_STEP", &format!("PULSE(0 {{{}*load*step}} {{tstep}} 10u 10u {{tstep}})", num(o.iout)), &out, gnd);
            s.wire(&[st[1], (x, ret)]);
            tops.push(x);
            rets.push(x);
        }
        s.rail(top, &tops);
        if lk {
            let l = s.two(Sym::Ind2, (xs - 16, top + 128), Rot::R0, &format!("L_LKS{n}"), &num(o.leakage), &lks, gnd);
            let r = s.part(Sym::Res, (xs - 112, top + 128), Rot::R0, &format!("R_LKDS{n}"), &num(2.0 * (o.leakage / C_JUNCTION).sqrt()), Some(LEFT), &[], &[&lks, gnd]);
            s.wire(&[ls[0], l[0]]);
            s.wire(&[l[1], (xs, ret)]);
            s.wire(&[r[0], l[0]]);
            s.wire(&[r[1], l[1]]);
        } else {
            s.wire(&[ls[0], (xs, ret)]);
        }
        s.rail(ret, &rets);
        s.flag((xs, ret), gnd);
        bottom = bottom.max(ret + 64);
    }
    let xk = xp + 284;
    s.line((xk, YB - 64), (xk, bottom - 32));
    s.line((xk + 8, YB - 64), (xk + 8, bottom - 32));
    bottom.max(YG + 160)
}

/// Feedback, secondary side (reference drawing `design/ltspice_layout/controller_feedback.asc`): FRA in the
/// loop, divider to REF, TL431 (behavioural) with its type II network, the LED branch.
fn feedback_block(s: &mut Sheet, e: &Export, o: P, fra: String) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    let c = &e.ctl;
    let main = out_net(e.main);
    s.text(at(-128, -320), ";FEEDBACK (tab 7), secondary side: FRA in the loop, divider, TL431, optocoupler LED");
    let fr = s.part(Sym::Fra, at(0, 0), Rot::R0, "@1", "", None, &[("SpiceLine", fra)], &[&main, "FB"]);
    s.wire(&[fr[0], at(0, -128)]);
    s.stub(at(0, -128), &main, -64);
    let rfbt = s.part(Sym::Res, at(-16, 16), Rot::R0, "R_FBT", &num(c.r_fbt), Some(LEFT), &[], &["FB", "REF"]);
    let rfbb = s.part(Sym::Res, at(-16, 160), Rot::R0, "R_FBB", &num(c.r_fbb), Some(LEFT), &[], &["REF", "0"]);
    s.wire(&[fr[1], at(0, 16), rfbt[0]]);
    s.stub(at(0, 16), "FB", 64);
    let rf = at(0, 144);
    s.wire(&[rfbt[1], rf, rfbb[0]]);
    s.flag(rfbb[1], "0");
    s.flag(rf, "REF");
    // Type II network from the cathode K to REF: R_COMP + C_COMP, C_HF below.
    let k = at(480, 144);
    let rc = s.two(Sym::Res, at(464, 128), Rot::R90, "R_COMP", &num(c.r_comp), "K", "TLC");
    // C_COMP 64 left of R_COMP: room for the TLC label between their names (T11).
    let cc = s.two(Sym::Cap, at(240, 128), Rot::R90, "C_COMP", &num(c.c_comp), "TLC", "REF");
    s.wire(&[k, rc[0]]);
    s.wire(&[rc[1], at(304, 144), cc[0]]);
    s.flag(at(304, 144), "TLC");
    s.wire(&[cc[1], at(96, 144), rf]);
    if c.c_hf > 0.0 {
        let ch = s.two(Sym::Cap, at(368, 288), Rot::R90, "C_HF", &num(c.c_hf), "K", "REF");
        s.wire(&[k, at(480, 304), ch[0]]);
        s.wire(&[ch[1], at(96, 304), at(96, 144)]);
    }
    let tl = s.part(
        Sym::Bi,
        at(640, 144),
        Rot::R0,
        "B_TL431",
        &format!("I=limit({}*(V(REF)-{}),0,{})*tanh(max(V(K),0)/0.2)", num(TL431_GM), num(c.v_ref), num(TL431_I_MAX)),
        Some(&["WINDOW 0 24 40 Left 2", "WINDOW 3 -48 128 Left 2"]),
        &[],
        &["K", "0"],
    );
    s.wire(&[k, at(560, 144), tl[0]]);
    s.flag(at(560, 144), "K");
    s.flag(tl[1], "0");
    // LED branch: supply, R_D, LED, then the 0 V source that measures the LED current for F_OPTO.
    let vl = s.part(Sym::Voltage, at(480, 48), Rot::R0, "V_LED", "0", Some(&["WINDOW 0 40 24 Left 2", "WINDOW 3 40 56 Left 2"]), &[], &["LEDK", "K"]);
    let dl = s.two(Sym::Diode, at(464, -48), Rot::R0, "D_LED", "DLED", "LEDA", "LEDK");
    let supply = if c.fast_lane { "FB" } else { "LEDS" };
    let rd = s.two(Sym::Res, at(464, -176), Rot::R0, "R_D", &num(c.r_d), supply, "LEDA");
    s.wire(&[dl[1], vl[0]]);
    s.wire(&[rd[1], dl[0]]);
    if c.fast_lane {
        s.wire(&[rd[0], at(480, -192)]);
        s.stub(at(480, -192), "FB", 96);
    } else {
        let vs = s.two(Sym::Voltage, at(720, -208), Rot::R0, "V_LEDS", &num(c.v_led_supply), "LEDS", "0");
        s.wire(&[rd[0], at(480, -192), vs[0]]);
        s.flag(vs[1], "0");
    }
}

/// Feedback through the controller's error amplifier (take-over winding on PGND, or a secondary-side controller
/// on earth): FRA in the loop, divider to the inverting input EAN, the same type II network as the TL431's, and
/// the amplifier (behavioural: gain EA_GAIN, output 0 to 5 V) with its output EAO; the controller block copies
/// EAO to COMP.
fn ea_feedback_block(s: &mut Sheet, e: &Export, o: P, fra: String) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    let c = &e.ctl;
    let main = out_net(e.main);
    let take_over = c.mode == control::Mode::TakeOver;
    let (ret, eao) = if take_over { ("PGND", "EAO") } else { ("0", "EAO") };
    let title = if take_over {
        ";FEEDBACK (tab 7), primary side: take-over winding on PGND, divider into the controller's error amplifier"
    } else {
        ";FEEDBACK (tab 7), secondary-side controller: divider into its error amplifier (earth)"
    };
    s.text(at(-128, -320), title);
    let fr = s.part(Sym::Fra, at(0, 0), Rot::R0, "@1", "", None, &[("SpiceLine", fra)], &[&main, "FB"]);
    s.wire(&[fr[0], at(0, -128)]);
    s.stub(at(0, -128), &main, -64);
    let rfbt = s.part(Sym::Res, at(-16, 16), Rot::R0, "R_FBT", &num(c.r_fbt), Some(LEFT), &[], &["FB", "EAN"]);
    let rfbb = s.part(Sym::Res, at(-16, 160), Rot::R0, "R_FBB", &num(c.r_fbb), Some(LEFT), &[], &["EAN", ret]);
    s.wire(&[fr[1], at(0, 16), rfbt[0]]);
    s.stub(at(0, 16), "FB", 64);
    let rf = at(0, 144);
    s.wire(&[rfbt[1], rf, rfbb[0]]);
    s.flag(rfbb[1], ret);
    s.flag(rf, "EAN");
    // Type II network from the amplifier output to EAN: R_COMP + C_COMP, C_HF below.
    let k = at(480, 144);
    let rc = s.two(Sym::Res, at(464, 128), Rot::R90, "R_COMP", &num(c.r_comp), eao, "EAC");
    // C_COMP 64 left of R_COMP: room for the EAC label between their names (T11).
    let cc = s.two(Sym::Cap, at(240, 128), Rot::R90, "C_COMP", &num(c.c_comp), "EAC", "EAN");
    s.wire(&[k, rc[0]]);
    s.wire(&[rc[1], at(304, 144), cc[0]]);
    s.flag(at(304, 144), "EAC");
    s.wire(&[cc[1], at(96, 144), rf]);
    if c.c_hf > 0.0 {
        let ch = s.two(Sym::Cap, at(368, 288), Rot::R90, "C_HF", &num(c.c_hf), eao, "EAN");
        s.wire(&[k, at(480, 304), ch[0]]);
        s.wire(&[ch[1], at(96, 304), at(96, 144)]);
    }
    let input = if take_over { "V(EAN,PGND)" } else { "V(EAN)" };
    let ea = s.part(
        Sym::Bv,
        at(640, 128),
        Rot::R0,
        "B_EA",
        &format!("V=limit({}*({}-{input}),0,{})", num(EA_GAIN), num(c.v_ref), num(V_PULLUP)),
        Some(&["WINDOW 0 24 40 Left 2", "WINDOW 3 24 112 Left 2"]),
        &[],
        &[eao, ret],
    );
    s.wire(&[k, at(560, 144), ea[0]]);
    s.flag(at(560, 144), eao);
    s.flag(ea[1], ret);
}

/// Behavioural current-mode controller on PGND (reference drawing `design/ltspice_layout/controller_feedback.asc`):
/// the behavioural sources as an equation list (output label left, equation right, PGND return), then the
/// latch and the gate driver, then the COMP network with the optocoupler.
fn controller_block(s: &mut Sheet, e: &Export, o: P) {
    let at = |x: i32, y: i32| (o.0 + x, o.1 + y);
    let c = &e.ctl;
    let tsw = 1.0 / e.fsw;
    s.text(at(-160, -320), ";CONTROLLER (behavioural 384x, GUESS values), primary side: every return is PGND");
    let eqs = [
        (Sym::Voltage, "V_CLK", "PULSE(0 1 0 1n 1n 20n {tsw})".to_string(), "CLK"),
        (Sym::Voltage, "V_SAW", "PULSE(0 1 0 {tsw-2n} 1n 0 {tsw})".to_string(), "SAW"),
        (Sym::Bv, "B_CSX", format!("V=V(CS,PGND)+{}*V(SAW,PGND)", num(c.se * tsw)), "CSX"),
        (Sym::Bv, "B_TH", format!("V=limit((V(COMP,PGND)-{})/{},0,{})", num(COMP_OFFSET), num(c.a_cs), num(c.v_cs_max)), "TH"),
        (Sym::Bv, "B_RST", format!("V=if(V(SAW,PGND)>{:.4},1,if((V(SAW,PGND)>{:.4})&(V(CSX,PGND)>V(TH,PGND)),1,0))", e.dmax, T_BLANK * e.fsw), "RST"),
    ];
    for (k, (sym, name, val, out)) in eqs.iter().enumerate() {
        let y = -256 + 144 * k as i32;
        let p = s.part(*sym, at(0, y), Rot::R0, name, val, Some(&[]), &[], &[out, "PGND"]);
        s.stub(p[0], out, -64);
        s.wire(&[p[1], at(0, y + 112)]);
        s.stub(at(0, y + 112), "PGND", -64);
    }
    // Latch and gate driver. A finite rise time keeps the time steps at the edges reasonable (default
    // example: 21 s against 87 s).
    let y1 = 560;
    let la = s.part(Sym::SrFlop, at(48, y1), Rot::R0, "A_LATCH", "", Some(&[]), &[("SpiceLine", "Trise=5n".into())], &["CLK", "RST", "Q", "PGND"]);
    s.stub(la[0], "CLK", -64);
    s.stub(la[1], "RST", -64);
    s.stub(la[3], "PGND", -64);
    s.stub(la[2], "Q", 64);
    let drv = s.part(Sym::Bv, at(320, y1), Rot::R0, "B_DRV", "V={vgs}*V(Q,PGND)", Some(&["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"]), &[], &["DRV", "PGND"]);
    s.wire(&[drv[0], at(320, y1)]);
    s.stub(at(320, y1), "DRV", 96);
    s.wire(&[drv[1], at(320, y1 + 112)]);
    s.stub(at(320, y1 + 112), "PGND", -64);
    let y2 = 848;
    match c.mode {
        control::Mode::Opto => {}
        // The error amplifier's output EAO is copied to COMP: on PGND (take-over: the controller's own amplifier;
        // driving COMP directly from B_EA made LTspice about ten times slower, maintainer's design run 2026-10-24), or
        // across the barrier (secondary side: ideal isolator for a pulse transformer / digital isolator).
        control::Mode::TakeOver | control::Mode::Secondary => {
            let (name, value) = if c.mode == control::Mode::TakeOver { ("B_COMP", "V=V(EAO,PGND)") } else { ("B_ISO", "V=V(EAO)") };
            let b = s.part(Sym::Bv, at(0, y2), Rot::R0, name, value, Some(&[]), &[], &["COMP", "PGND"]);
            s.stub(b[0], "COMP", -64);
            s.wire(&[b[1], at(0, y2 + 112)]);
            s.stub(at(0, y2 + 112), "PGND", -64);
            return;
        }
    }
    // COMP: pull-up to 5 V, the optocoupler as a current source (CTR × LED current) and the capacitance that
    // makes its pole with R_PULL.
    let vp = s.two(Sym::Voltage, at(0, y2), Rot::R0, "V_PULL", &num(V_PULLUP), "VCC5", "PGND");
    let rp = s.two(Sym::Res, at(144, y2), Rot::R0, "R_PULL", &num(c.r_pull), "VCC5", "COMP");
    s.wire(&[vp[0], at(0, y2 - 16), at(160, y2 - 16), rp[0]]);
    s.wire(&[vp[1], at(0, y2 + 128)]);
    s.stub(at(0, y2 + 128), "PGND", -64);
    let yc = y2 + 128;
    let co = s.two(Sym::Cap, at(304, yc), Rot::R0, "C_OPTO", &num(1.0 / (2.0 * PI * c.r_pull * c.f_opto)), "COMP", "PGND");
    // Labels inside the symbol's height: clear of the COMP wire along its top pin.
    let fo = s.part(Sym::F, at(528, yc), Rot::R0, "F_OPTO", &format!("V_LED {}", num(c.ctr)), Some(&["WINDOW 0 24 32 Left 2", "WINDOW 3 24 64 Left 2"]), &[], &["COMP", "PGND"]);
    s.wire(&[rp[1], at(160, yc), co[0], fo[0], at(784, yc)]);
    s.flag(at(784, yc), "COMP");
    s.wire(&[co[1], at(320, yc + 112)]);
    s.wire(&[fo[1], at(528, yc + 112)]);
    s.wire(&[at(320, yc + 112), at(528, yc + 112)]);
    s.stub(at(320, yc + 112), "PGND", -64);
}

/// Input block and power stage with the two rails; returns the sheet and the y below them.
fn draw_power(e: &Export, closed: bool) -> (Sheet, i32) {
    let mut s = Sheet::default();
    let mut r = Rails::default();
    let x0 = input_block(&mut s, e, &mut r);
    let bottom = stage_block(&mut s, e, x0, closed, &mut r);
    s.rail(YB, &r.bus);
    s.rail(YG, &r.pgnd);
    (s, bottom)
}

/// The directive and comment texts, one under the other from `at`.
pub(crate) fn put_texts(s: &mut Sheet, at: P, texts: &[String]) {
    let mut y = at.1;
    for t in texts {
        s.text((at.0, y), t);
        y += 40 * (t.matches("\\n").count() as i32 + 1) + 48;
    }
}

/// The open-loop drawing: the FET at the operating point's duty cycle.
fn draw_open_loop(e: &Export) -> Sheet {
    let (mut s, bottom) = draw_power(e, false);
    let tstop = open_tstop(e);
    let mut d = params(e);
    d.push(format!(".param duty={:.4} tstop={} dtmax={}", e.duty, num(tstop), num(open_dt_max(&e.fet, e.vgs, e.rg))));
    d.extend(models(e));
    d.push(ic_lines(e, &[]));
    // Emissions are read from the DC run: the edges need the small step (open_dt_max); the AC run (line behaviour) a step of tsw/20.
    d.push(".tran 0 {if(ac, 3/fline, tstop)} 0 {if(ac, tsw/20, dtmax)}".into());
    let texts = vec![
        directive(&d),
        comment(&[&save_line(e, false)]),
        comment(&[
            "Open Power Designer: flyback, open loop (FET at a fixed duty cycle). Generated; edit the .param lines.",
            &format!("Operating point: Vin {} V, load {} %, duty {:.1} % (the app's sliders). ac=1: AC line at vac, fline (3 line cycles).", num(e.vin), num(e.load * 100.0), e.duty * 100.0),
            &format!("Outputs: {}. Earth = 0, primary return = PGND (plot primary nodes against PGND, e.g. V(DRAIN,PGND)).", output_names(e)),
            "Conducted emissions: FFT of V(MEAS_L) and V(MEAS_N) (LISN 50 ohm) over the last cycles.",
            "Models: LTspice generic elements from the app's values (design/flyback_ltspice.md); made-up or GUESS values stay so.",
            SAVE_HINT,
            ";.lib <vendor FET model>   (then set M_MAIN's value to its name; same for D_R1...)",
        ]),
    ];
    put_texts(&mut s, (-560, bottom + 160), &texts);
    s
}

/// The open-loop schematic (.asc).
pub fn open_loop(e: &Export) -> String {
    draw_open_loop(e).finish()
}

/// The closed-loop drawing: behavioural current-mode controller, TL431 + optocoupler, FRA, load step.
fn draw_closed_loop(e: &Export) -> Sheet {
    let (mut s, bottom) = draw_power(e, true);
    let c = &e.ctl;
    let tsw = 1.0 / e.fsw;
    let fc = e.f_cross.unwrap_or(e.fsw / 20.0);
    let tset = closed_tset(e, fc);
    let fend = (4.0 * fc).min(e.fsw / 5.0);
    let fstart = (fc / 8.0).min(fend / 4.0);
    let pp0 = e.outputs[e.main].vout / 40.0;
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
    // The take-over winding's output sits on PGND, which moves against 0 across the LISNs: measure against it.
    let fra = if out_return(e, e.main) == "PGND" { format!("{fra} refnode=PGND") } else { fra };
    let y0 = bottom + 480;
    if c.mode.error_amp() {
        ea_feedback_block(&mut s, e, (0, y0), fra);
    } else {
        feedback_block(&mut s, e, (0, y0), fra);
    }
    controller_block(&mut s, e, (1600, y0));
    let mut d = params(e);
    d.push(format!(".param step={} tset={} tstep={{tset}} tstop={{if(ac, tset+3/fline, 3*tset)}}", num(e.step), num(tset)));
    d.extend(models(e));
    let pgnd = -e.ac.v_bridge / 2.0;
    let comp = e.comp0 + pgnd;
    let ic = match c.mode {
        control::Mode::Opto => {
            d.push(format!(".model DLED D(Vfwd={} Ron=5)", num(c.v_led)));
            vec![format!("V(COMP)={}", num(comp)), format!("V(K)={}", num(e.k0)), format!("V(TLC)={}", num(e.k0)), format!("V(REF)={}", num(c.v_ref))]
        }
        // No DC current in C_COMP: its far end EAC sits at the amplifier output.
        control::Mode::TakeOver => vec![
            format!("V(COMP)={}", num(comp)),
            format!("V(EAO)={}", num(comp)),
            format!("V(EAC)={}", num(comp)),
            format!("V(EAN)={}", num(c.v_ref + pgnd)),
        ],
        control::Mode::Secondary => vec![
            format!("V(COMP)={}", num(comp)),
            format!("V(EAO)={}", num(e.comp0)),
            format!("V(EAC)={}", num(e.comp0)),
            format!("V(EAN)={}", num(c.v_ref)),
        ],
    };
    d.push(ic_lines(e, &ic));
    // Waveforms saved from shortly before the step (the start is only the settling from the .ic values).
    d.push(".tran 0 {tstop} {0.8*tset}".into());
    let texts = vec![
        directive(&d),
        comment(&[".fra"]),
        comment(&[&save_line(e, true)]),
        comment(&[
            &format!("Open Power Designer: flyback, closed loop (peak current mode; feedback: {}). Generated; edit the .param lines.", c.mode.name()),
            &format!(
                "Operating point: Vin {} V, load {} % (the app's sliders); the main output steps from {} % to {} % at tstep and back at 2*tstep.",
                num(e.vin),
                num(e.load * 100.0),
                num(e.load * (1.0 - e.step) * 100.0),
                num(e.load * 100.0)
            ),
            &format!("Outputs: {}. Earth = 0, primary return = PGND (plot primary nodes against PGND, e.g. V(DRAIN,PGND), V(COMP,PGND)).", output_names(e)),
            &format!("Loop gain (compare with tab 7, crossover {}): set step=0, make .tran a comment and .fra a directive (right-click the text), run.", e.f_cross.map_or("not found".into(), |f| format!("{}Hz", num(f)))),
            "AC line: ac=1 (the run then lasts tset + 3 line cycles). Conducted emissions: FFT of V(MEAS_L), V(MEAS_N).",
            "Controller: COMP - 1.4 V over the sense gain against the sense voltage plus slope, 150 ns blanking, duty limit; GUESS values of a 384x.",
            match c.mode {
                control::Mode::Opto => "TL431: behavioural transconductance (no internal pole); optocoupler: CTR as a current gain, its pole from C_OPTO with R_PULL.",
                control::Mode::TakeOver => "Error amplifier B_EA: the controller's own (gain 1e4, no pole, output 0-5 V, GUESS), on PGND like the take-over winding (the main output returns to PGND); B_COMP copies its output to COMP.",
                control::Mode::Secondary => "Error amplifier B_EA on the secondary (gain 1e4, no pole, GUESS); B_ISO carries its output to COMP (ideal isolator).",
            },
            SAVE_HINT,
            ";.lib <vendor models>   (FET, rectifiers, TL431, optocoupler: replace the generic parts)",
        ]),
    ];
    let yt = s.bottom() + 192;
    put_texts(&mut s, (-560, yt), &texts);
    s
}

/// The closed-loop schematic (.asc).
pub fn closed_loop(e: &Export) -> String {
    draw_closed_loop(e).finish()
}

/// Drawing faults of both schematics (empty when fine): a wire end that touches nothing, or a drawn connection
/// that differs from the circuit (an open or shorted net, a label on the wrong net).
pub fn drawing_problems(e: &Export) -> Vec<String> {
    let open = draw_open_loop(e).problems().into_iter().map(|p| format!("open loop: {p}"));
    open.chain(draw_closed_loop(e).problems().into_iter().map(|p| format!("closed loop: {p}"))).collect()
}

/// Pins per net in a schematic (`FLAG x y net` lines).
pub fn net_pins(asc: &str) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for l in asc.lines() {
        if let Some(rest) = l.strip_prefix("FLAG ") {
            if let Some(net) = rest.split_whitespace().nth(2) {
                *m.entry(net.to_string()).or_insert(0) += 1;
            }
        }
    }
    m
}

/// Text on a finished schematic that overlaps other text, or part labels and comments that a wire runs through
/// (design note ni_ltspice.md T11). A heuristic: size-2 text measured on screenshots (16 units an upper-case
/// character or digit, 14 lower case, 11 narrow punctuation; 28 a line), labels placed as the symbols' own WINDOW defaults (from LTspice's .asy files) or the file's
/// WINDOW lines, net labels beside their wire. One line per clash; empty when the drawing reads clearly.
pub fn text_overlaps(asc: &str) -> Vec<String> {
    const LH: i32 = 28;
    let width = |t: &str| -> i32 {
        t.chars()
            .map(|c| if "()[]{},.;:'!|iIl1 *jtf".contains(c) { 11 } else if c.is_ascii_uppercase() || c.is_ascii_digit() || "_=<>+-@%&".contains(c) { 16 } else { 14 })
            .sum()
    };
    type B = (i32, i32, i32, i32);
    fn rotate(rot: &str, (x, y): P) -> P {
        match rot {
            "R90" => (-y, x),
            "R180" => (-x, -y),
            "R270" => (y, -x),
            _ => (x, y),
        }
    }
    // Box of `text` written with `just` at `off` from a symbol at `origin` turned `rot`.
    let text_box = |origin: P, rot: &str, off: P, just: &str, text: &str| -> B {
        let lines: Vec<&str> = text.split("\\n").collect();
        let w = lines.iter().map(|l| width(l)).max().unwrap_or(0);
        let h = LH * lines.len() as i32;
        let (x0, x1, y0, y1) = match just {
            "Right" => (-w, 0, -LH / 2, h - LH / 2),
            "Center" => (-w / 2, w / 2, -LH / 2, h - LH / 2),
            "Top" => (-w / 2, w / 2, 0, h),
            "Bottom" => (-w / 2, w / 2, -h, 0),
            "VTop" => (0, h, -w / 2, w / 2),
            "VBottom" => (-h, 0, -w / 2, w / 2),
            "VLeft" => (-h / 2, h / 2, -w, 0),
            "VRight" => (-h / 2, h / 2, 0, w),
            _ => (0, w, -LH / 2, h - LH / 2),
        };
        let a = rotate(rot, (off.0 + x0, off.1 + y0));
        let b = rotate(rot, (off.0 + x1, off.1 + y1));
        (origin.0 + a.0.min(b.0), origin.1 + a.1.min(b.1), origin.0 + a.0.max(b.0), origin.1 + a.1.max(b.1))
    };
    // LTspice's default label windows (name, value) and pins of the symbols the exports use.
    let defaults = |sym: &str| -> ([(i32, i32); 2], &'static [P]) {
        match sym {
            "res" => ([(36, 40), (36, 76)], &[(16, 16), (16, 96)]),
            "ind2" => ([(36, 40), (36, 80)], &[(16, 16), (16, 96)]),
            "cap" => ([(24, 8), (24, 56)], &[(16, 0), (16, 64)]),
            "diode" => ([(24, 0), (24, 64)], &[(16, 0), (16, 64)]),
            "nmos" => ([(56, 32), (56, 72)], &[(48, 0), (0, 80), (48, 96)]),
            "voltage" | "bv" => ([(24, 16), (24, 96)], &[(0, 16), (0, 96)]),
            "fra" => ([(21, -39), (21, 0)], &[(0, -64), (0, 0)]),
            s if s.ends_with("srflop") => ([(-40, 0), (-40, 152)], &[]),
            _ => ([(24, 0), (24, 80)], &[(0, 0), (0, 80)]),
        }
    };
    let mut texts: Vec<(B, String, bool)> = Vec::new(); // box, what, a wire must not cross it
    let mut wires: Vec<(P, P)> = Vec::new();
    let mut flags: Vec<(P, String)> = Vec::new();
    let mut pins: Vec<(P, P)> = Vec::new(); // pin, its symbol's centre
    // The symbol being read: name, position, rotation, windows (index -> offset, justification), name, value.
    struct Cur {
        sym: String,
        at: P,
        rot: String,
        win: HashMap<u32, (P, String)>,
        inst: String,
        value: String,
    }
    let mut cur: Option<Cur> = None;
    let flush = |c: Option<Cur>, texts: &mut Vec<(B, String, bool)>, pins: &mut Vec<(P, P)>| {
        let Some(c) = c else { return };
        let (def, ps) = defaults(&c.sym);
        for (k, (idx, text)) in [(0u32, &c.inst), (3, &c.value)].into_iter().enumerate() {
            if text.is_empty() {
                continue;
            }
            let (off, just) = c.win.get(&idx).cloned().unwrap_or((def[k], "Left".into()));
            let what = if idx == 0 { format!("name {}", c.inst) } else { format!("value of {} ({})", c.inst, c.value) };
            texts.push((text_box(c.at, &c.rot, off, &just, text), what, true));
        }
        let ps: Vec<P> = ps.iter().map(|&p| rotate(&c.rot, p)).map(|(x, y)| (c.at.0 + x, c.at.1 + y)).collect();
        if !ps.is_empty() {
            let n = ps.len() as i32;
            let centre = (ps.iter().map(|p| p.0).sum::<i32>() / n, ps.iter().map(|p| p.1).sum::<i32>() / n);
            pins.extend(ps.into_iter().map(|p| (p, centre)));
        }
    };
    let int = |s: Option<&str>| s.and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
    for l in asc.lines() {
        let mut w = l.split_whitespace();
        match w.next() {
            Some("WINDOW") => {
                if let Some(c) = cur.as_mut() {
                    let idx = int(w.next()) as u32;
                    let off = (int(w.next()), int(w.next()));
                    c.win.insert(idx, (off, w.next().unwrap_or("Left").to_string()));
                }
            }
            Some("SYMATTR") => {
                if let Some(c) = cur.as_mut() {
                    match w.next() {
                        Some("InstName") => c.inst = w.collect::<Vec<_>>().join(" "),
                        Some("Value") => c.value = w.collect::<Vec<_>>().join(" "),
                        _ => {}
                    }
                }
            }
            first => {
                flush(cur.take(), &mut texts, &mut pins);
                match first {
                    Some("SYMBOL") => {
                        let sym = w.next().unwrap_or("").to_string();
                        let at = (int(w.next()), int(w.next()));
                        let rot = w.next().unwrap_or("R0").to_string();
                        cur = Some(Cur { sym, at, rot, win: HashMap::new(), inst: String::new(), value: String::new() });
                    }
                    Some("WIRE") => wires.push(((int(w.next()), int(w.next())), (int(w.next()), int(w.next())))),
                    Some("FLAG") => {
                        let p = (int(w.next()), int(w.next()));
                        flags.push((p, w.next().unwrap_or("").to_string()));
                    }
                    Some("TEXT") => {
                        let at = (int(w.next()), int(w.next()));
                        let just = w.next().unwrap_or("Left").to_string();
                        let _size = w.next();
                        let t = w.collect::<Vec<_>>().join(" ");
                        let short: String = t.chars().take(30).collect();
                        texts.push((text_box(at, "R0", (0, 0), &just, t.get(1..).unwrap_or("")), format!("text \"{short}\""), true));
                    }
                    _ => {}
                }
            }
        }
    }
    flush(cur.take(), &mut texts, &mut pins);
    // Net labels: beside a lone wire on the far side of it, along its direction; above a junction.
    for (p, name) in &flags {
        if name == "0" {
            continue;
        }
        let mut dirs: Vec<P> = wires
            .iter()
            .filter_map(|&(a, b)| if a == *p { Some(b) } else if b == *p { Some(a) } else { None })
            .map(|q| ((q.0 - p.0).signum(), (q.1 - p.1).signum()))
            .collect();
        if dirs.is_empty() {
            dirs.extend(pins.iter().filter(|(q, _)| q == p).map(|(_, c)| {
                let (dx, dy) = (c.0 - p.0, c.1 - p.1);
                if dx.abs() > dy.abs() { (dx.signum(), 0) } else { (0, dy.signum()) }
            }));
        }
        let w = width(name);
        let b = match dirs.as_slice() {
            [(1, 0)] => (p.0 - 8 - w, p.1 - LH / 2, p.0 - 8, p.1 + LH / 2),
            [(-1, 0)] => (p.0 + 8, p.1 - LH / 2, p.0 + 8 + w, p.1 + LH / 2),
            [(0, 1)] => (p.0 - LH / 2, p.1 - 8 - w, p.0 + LH / 2, p.1 - 8),
            [(0, -1)] => (p.0 - LH / 2, p.1 + 8, p.0 + LH / 2, p.1 + 8 + w),
            _ => (p.0 - w / 2, p.1 - 8 - LH, p.0 + w / 2, p.1 - 8),
        };
        texts.push((b, format!("label {name}"), false));
    }
    let hit = |a: &B, b: &B| a.0 < b.2 - 2 && b.0 < a.2 - 2 && a.1 < b.3 - 2 && b.1 < a.3 - 2;
    let mut out = Vec::new();
    for i in 0..texts.len() {
        for j in i + 1..texts.len() {
            if hit(&texts[i].0, &texts[j].0) {
                out.push(format!("{} overlaps {}", texts[i].1, texts[j].1));
            }
        }
        if texts[i].2 {
            let b = texts[i].0;
            if wires.iter().any(|&(a, c)| hit(&b, &(a.0.min(c.0), a.1.min(c.1), a.0.max(c.0) + 1, a.1.max(c.1) + 1))) {
                out.push(format!("a wire runs through {}", texts[i].1));
            }
        }
    }
    out
}

/// Test helper for the ignored LTspice runs of every export family. With `OPD_LTSPICE=<LTspice.exe, or a wrapper
/// that runs it under wine>` it writes each `(name, .asc text)` into a folder (`OPD_LTSPICE_OUT=<dir>` keeps them,
/// else a temp folder that is removed), has LTspice turn every file into a netlist (four at a time) and fails
/// with the list of files whose netlist is missing or has no `.end`. Without the variable it does nothing.
#[cfg(test)]
pub(crate) fn netlist_files(tag: &str, files: Vec<(String, String)>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let Ok(exe) = std::env::var("OPD_LTSPICE") else { return };
    let keep = std::env::var("OPD_LTSPICE_OUT").ok().map(std::path::PathBuf::from);
    let dir = keep.clone().unwrap_or_else(std::env::temp_dir).join(format!("opd_netlist_{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let next = AtomicUsize::new(0);
    let bad: Mutex<Vec<String>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some((name, text)) = files.get(i) else { break };
                let p = dir.join(format!("{name}.asc"));
                std::fs::write(&p, text).unwrap();
                let ran = std::process::Command::new(&exe).arg("-netlist").arg(&p).status().map(|st| st.success()).unwrap_or(false);
                let net = std::fs::read_to_string(p.with_extension("net")).unwrap_or_default();
                if !ran || !net.contains(".end") {
                    bad.lock().unwrap().push(format!("{name}: LTspice ran {ran}, netlist {} bytes", net.len()));
                }
            });
        }
    });
    if keep.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    let bad = bad.into_inner().unwrap();
    assert!(bad.is_empty(), "{} of {} files failed:\n{}", bad.len(), files.len(), bad.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{suggest, Mode, Output};

    #[test]
    fn numbers() {
        assert_eq!(num(4.7e-6), "4.7u");
        assert_eq!(num(0.4), "400m");
        assert_eq!(num(650.0), "650");
        assert_eq!(num(1e6), "1Meg");
        assert_eq!(num(100e3), "100k");
        assert_eq!(num(2.2e-9), "2.2n");
        assert_eq!(num(0.0), "0");
        assert_eq!(num(999.97), "1k");
        assert_eq!(num(12.345678), "12.35");
        assert_eq!(num(-0.5), "-500m");
    }

    fn example() -> Export {
        example_with(vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 }])
    }

    fn example_with(outputs: Vec<Output>) -> Export {
        example_mode(outputs, control::Mode::Opto)
    }

    /// The example with its loop parts suggested for feedback `mode`.
    fn example_mode(outputs: Vec<Output>, mode: control::Mode) -> Export {
        let spec = Spec {
            vin_min: 85.0,
            vin_max: 375.0,
            fsw: 100e3,
            dmax: 0.45,
            ripple: 0.5,
            mode: Mode::Ccm,
            outputs,
            main: 0,
            extra: None,
        };
        let design = suggest(&spec);
        let swb = sw::Build::new(Fet::example(), design.lp);
        let caps = capacitors::Build::new(2);
        let rects: Vec<Rectifier> = spec.outputs.iter().map(Rectifier::new).collect();
        let mut ctl = control::Build::new(12.0);
        (ctl.mode, ctl.v_ref) = (mode, mode.v_ref());
        control::suggest(&spec, &design, &ctl, &caps.outputs).apply(&mut ctl);
        let emi = emi::Build { l_dm: 10e-6, l_cm: 4.7e-3, rd: 1.0, cd: 10e-6, ..emi::Build::default() };
        export(&Inputs { spec: &spec, design: &design, magnetics: None, sw: &swb, rects: &rects, caps: &caps, emi: &emi, ctl: &ctl, vin: 85.0, load: 1.0, step: 0.5 })
    }

    /// Each secondary's own leakage (star model of a made-up winding build) is drawn in its return leg, and the
    /// primary still sees tab 4's leakage with every secondary conducting.
    #[test]
    fn secondary_leakage_in_the_return_legs() {
        let spec = Spec {
            vin_min: 85.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 }],
            main: 0, extra: None,
        };
        let design = suggest(&spec);
        // Made-up core and material (no vendor data in this crate), about ETD44 size.
        let core = mag::Core {
            family: "X".into(), size: "X44".into(), le: 103e-3, ae: 173e-6, amin: 172e-6, ve: 17.8e-6, lleg: 30e-3,
            bcf: 29e-3, hw: 7.3e-3, lav: 77e-3, materials: vec!["M".into()],
        };
        let fit = mag::LossFit { cm: 2.0, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = mag::Material { name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 400e3, resistivity: vec![] };
        let mut b = mag::Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.25, gap: 0.0, min_gap: 0.0,
            primary: mag::Wire::new(1, 0.5e-3, 1), secondaries: vec![mag::Wire::new(1, 0.5e-3, 1); 2], split: false,
        };
        let g = mag::suggest(&spec, &design, &b);
        b.primary = mag::Wire::new(g.n1, g.d[0], 1);
        b.secondaries = (0..2).map(|k| mag::Wire::new(g.ns[k], g.d[k + 1], 1)).collect();
        b.gap = g.gap.unwrap();
        let (s2, d2) = b.as_built(&spec);
        let mut swb = sw::Build::new(Fet::example(), d2.lp);
        swb.leakage = mag::leakage(&b, &s2).unwrap();
        let caps = capacitors::Build::new(2);
        let rects: Vec<Rectifier> = s2.outputs.iter().map(Rectifier::new).collect();
        let mut ctl = control::Build::new(12.0);
        control::suggest(&s2, &d2, &ctl, &caps.outputs).apply(&mut ctl);
        let emi = emi::Build { l_dm: 10e-6, l_cm: 4.7e-3, rd: 1.0, cd: 10e-6, ..emi::Build::default() };
        let e = export(&Inputs { spec: &s2, design: &d2, magnetics: Some(&b), sw: &swb, rects: &rects, caps: &caps, emi: &emi, ctl: &ctl, vin: 85.0, load: 1.0, step: 0.5 });
        // Back to the primary: n² × each secondary's branch, in parallel, plus the primary's.
        let ratios = d2.turns_ratios(&s2);
        let refl: Vec<f64> = e.outputs.iter().zip(&ratios).map(|(o, r)| o.leakage * r * r).collect();
        let seen = e.leakage + if refl.iter().any(|&l| l <= 0.0) { 0.0 } else { 1.0 / refl.iter().map(|l| 1.0 / l).sum::<f64>() };
        assert!((seen / swb.leakage - 1.0).abs() < 1e-9, "{seen} vs {}", swb.leakage);
        assert!(e.outputs.iter().any(|o| o.leakage > 0.0), "{:?}", e.outputs.iter().map(|o| o.leakage).collect::<Vec<_>>());
        for asc in [check_sheet(draw_open_loop(&e)), check_sheet(draw_closed_loop(&e))] {
            for (k, o) in e.outputs.iter().enumerate() {
                assert_eq!(asc.contains(&format!("InstName L_LKS{}", k + 1)), o.leakage > 0.0);
            }
        }
        if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
            std::fs::write(std::path::Path::new(&dir).join("leak_closed.asc"), closed_loop(&e)).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("leak_open.asc"), open_loop(&e)).unwrap();
        }
    }

    /// The drawing makes exactly the intended nets (no open or shorted net, no loose wire end); every node a
    /// behavioural source, `.ic` or `.save` refers to has a label (LTspice names nets only by labels); the
    /// parts' names are unique; ASCII only.
    fn check_sheet(sheet: Sheet) -> String {
        let problems = sheet.problems();
        assert!(problems.is_empty(), "{problems:#?}");
        let asc = sheet.finish();
        let clashes = text_overlaps(&asc);
        assert!(clashes.is_empty(), "text clashes (T11):
{}", clashes.join("
"));
        assert!(asc.starts_with("Version 4
SHEET 1 "));
        assert!(asc.is_ascii());
        let labels: std::collections::HashSet<&str> = asc.lines().filter_map(|l| l.strip_prefix("FLAG ")).filter_map(|r| r.split_whitespace().nth(2)).collect();
        let mut rest = asc.as_str();
        while let Some(i) = rest.find("V(") {
            let tail = &rest[i + 2..];
            let inner = &tail[..tail.find(')').unwrap()];
            for node in inner.split(',') {
                assert!(node == "0" || labels.contains(node), "V({inner}): node {node} has no label");
            }
            rest = tail;
        }
        let mut names = std::collections::HashSet::new();
        for n in asc.lines().filter_map(|l| l.strip_prefix("SYMATTR InstName ")) {
            assert!(names.insert(n), "duplicate {n}");
        }
        let save = asc.lines().find_map(|l| l.split_once(" ;.save ").map(|x| x.1)).expect("a .save comment");
        for sig in save.split_whitespace().filter(|s| !s.starts_with("V(")) {
            let name = sig.trim_end_matches(')').split_once('(').unwrap().1;
            assert!(names.contains(name), "{sig}: no such part");
        }
        asc
    }

    #[test]
    fn drawing_check_catches_mistakes() {
        // Two resistors in series from A to 0 through M; rotated R90 puts the pins at (x-16, y+16), (x-96, y+16).
        let good = |s: &mut Sheet| {
            let r1 = s.two(Sym::Res, (96, 0), Rot::R90, "R1", "1k", "M", "A");
            let r2 = s.two(Sym::Res, (256, 0), Rot::R90, "R2", "1k", "0", "M");
            (r1, r2)
        };
        let mut s = Sheet::default();
        let (r1, r2) = good(&mut s);
        s.wire(&[r1[0], r2[1]]);
        s.flag(r1[1], "A");
        s.flag(r2[0], "0");
        assert!(s.problems().is_empty(), "{:?}", s.problems());
        assert_eq!(r1, vec![(80, 16), (0, 16)]);
        // Missing wire: M is open.
        let mut s = Sheet::default();
        let (r1, r2) = good(&mut s);
        s.flag(r1[1], "A");
        assert!(s.problems().iter().any(|p| p.contains("not connected to net M")), "{:?}", s.problems());
        let _ = r2;
        // Short: A wired to M.
        let mut s = Sheet::default();
        let (r1, r2) = good(&mut s);
        s.wire(&[r1[0], r2[1]]);
        s.wire(&[r1[1], (0, -32), (80, -32), r1[0]]);
        assert!(s.problems().iter().any(|p| p.contains("is connected to net")), "{:?}", s.problems());
        // Loose wire end, and a label on the wrong net.
        let mut s = Sheet::default();
        let (r1, r2) = good(&mut s);
        s.wire(&[r1[0], r2[1]]);
        s.wire(&[r2[0], (240, 64)]);
        s.flag(r1[0], "A");
        let p = s.problems();
        assert!(p.iter().any(|p| p.contains("touches nothing")) && p.iter().any(|p| p.contains("label A")), "{p:?}");
    }

    #[test]
    fn both_schematics_are_connected() {
        let e = example();
        assert!(e.leakage > 0.0 && e.leakage < 0.1 * e.primary.l, "leakage {}", e.leakage);
        assert!(e.duty > 0.3 && e.duty < 0.5, "duty {}", e.duty);
        let open = check_sheet(draw_open_loop(&e));
        let closed = check_sheet(draw_closed_loop(&e));
        assert!(open.contains("V_DRV") && !open.contains("A_LATCH"));
        assert!(closed.contains("A_LATCH") && closed.contains("@1") && closed.contains("I_STEP"));
        assert!(closed.contains("K2 L_CM1 L_CM2 1"));
        assert!(e.comp0 > COMP_OFFSET && e.comp0 < V_PULLUP, "COMP {}", e.comp0);
    }

    /// Run length does not grow with the output time constants (maintainer's seb_PSU: 0.1-1 s of R·C made 18 000 periods).
    #[test]
    fn run_length_follows_the_loop_not_the_output_rc() {
        let mut e = example();
        let tsw = 1.0 / e.fsw;
        let fc = e.f_cross.unwrap();
        let (open, tset) = (open_tstop(&e), closed_tset(&e, fc));
        for b in e.outputs.iter_mut().flat_map(|o| o.bank.iter_mut()) {
            b.c *= 1000.0;
        }
        assert!(tau_out(&e) > 1.0);
        assert_eq!(closed_tset(&e, fc), tset);
        assert!((tset - (5.0 / fc).max(300.0 * tsw)).abs() < 1e-15);
        assert!(open_tstop(&e) <= 1000.0 * tsw * (1.0 + 1e-12) && open >= 300.0 * tsw * (1.0 - 1e-12));
    }

    /// An output with no current (maintainer's design1: a 0 A third rail) used to export R_LOAD = V/(0*load).
    #[test]
    fn zero_current_output_gets_a_bleeder() {
        let e = example_with(vec![
            Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 },
            Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 },
            Output { name: "GD".into(), vout: 12.0, iout: 0.0, vf: 0.4 },
        ]);
        assert!(tau_out(&e).is_finite());
        for asc in [check_sheet(draw_open_loop(&e)), check_sheet(draw_closed_loop(&e))] {
            assert!(!asc.contains("(0*load"));
            let i = asc.find("SYMATTR InstName R_LOAD3").unwrap();
            assert!(asc[i..].lines().nth(1) == Some("SYMATTR Value 1Meg"), "{}", &asc[i..i + 80]);
        }
    }

    /// Both error-amplifier modes draw a connected sheet; the take-over winding returns to PGND.
    #[test]
    fn error_amplifier_modes_are_connected() {
        for mode in [control::Mode::TakeOver, control::Mode::Secondary] {
            let e = example_mode(vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 }], mode);
            let open = check_sheet(draw_open_loop(&e));
            let closed = check_sheet(draw_closed_loop(&e));
            assert!(closed.contains("B_EA") && !closed.contains("B_TL431") && !closed.contains("F_OPTO"), "{mode:?}");
            assert_eq!(closed.contains("B_ISO"), mode == control::Mode::Secondary);
            assert_eq!(closed.contains("B_COMP"), mode == control::Mode::TakeOver);
            let pgnd_out = mode == control::Mode::TakeOver;
            for asc in [&open, &closed] {
                assert_eq!(asc.contains("V(OUT1)={12-vbr/2}"), pgnd_out, "{mode:?}");
            }
            assert!(help_html(&e, "t", "a", "b").contains(mode.name()));
            if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
                std::fs::write(std::path::Path::new(&dir).join(format!("{mode:?}_closed.asc")), &closed).unwrap();
                std::fs::write(std::path::Path::new(&dir).join(format!("{mode:?}_open.asc")), &open).unwrap();
            }
        }
    }

    /// Every feedback mode with one to three outputs draws without text clashes (maintainer's buck run U3).
    #[test]
    fn every_mode_reads_clearly() {
        let outs = [
            Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 },
            Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 },
            Output { name: "GD".into(), vout: 15.0, iout: 0.1, vf: 0.7 },
        ];
        for mode in [control::Mode::Opto, control::Mode::TakeOver, control::Mode::Secondary] {
            for n in 1..=3 {
                let e = example_mode(outs[..n].to_vec(), mode);
                check_sheet(draw_open_loop(&e));
                check_sheet(draw_closed_loop(&e));
            }
        }
    }

    #[test]
    fn help_page_lists_the_windings() {
        let e = example();
        let h = help_html(&e, "Test <1>", "a.open_loop.asc", "a.closed_loop.asc");
        assert!(h.contains("Test &lt;1&gt;: LTspice files") && h.contains("a.closed_loop.asc"));
        assert!(h.contains("Primary L_P") && h.contains("L_S1 (12 V)") && h.contains("L_S2 (5 V)"));
        assert!(h.ends_with("</html>"));
    }

    /// OPD_ASC_DIR=<dir>: writes the example's open-loop sheet and prints tab 8's levels (dBuV per line, DC 85 V, full
    /// load) at the harmonics of f_sw, to compare with an LTspice run (design/flyback_ltspice.md 5.1).
    #[test]
    #[ignore]
    fn print_flyback_emission_levels() {
        let spec = Spec {
            vin_min: 85.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 }],
            main: 0, extra: None,
        };
        let design = suggest(&spec);
        let swb = sw::Build::new(Fet::example(), design.lp);
        let caps = capacitors::Build::new(2);
        let b = emi::Build { l_dm: 10e-6, l_cm: 4.7e-3, rd: 1.0, cd: 10e-6, ..emi::Build::default() };
        let op = operate(&spec, &design, 85.0, 1.0);
        let t_edge = sw::evaluate(&spec, &design, &swb, &op).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        let src = emi::sources(&op, spec.fsw, t_edge, 1.0e6);
        println!("t_edge {t_edge:e} dtmax {:e}", open_dt_max(&swb.fet, swb.vgs, swb.rg));
        for l in emi::spectrum(&src, &caps.input, &b) {
            println!("  {:.0} kHz  dm {:.1}  cm {:.1}  total {:.1}", l.f / 1e3, l.dm, l.cm, l.total);
        }
        if let Ok(dir) = std::env::var("OPD_ASC_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("fb_open.asc"), open_loop(&example())).unwrap();
        }
    }

    /// Runs LTspice when it is installed (OPD_LTSPICE=<LTspice.exe>): netlists both files and simulates the
    /// open-loop one; OPD_LTSPICE_OUT=<dir> keeps the files.
    #[test]
    #[ignore]
    fn ltspice_runs() {
        let Ok(exe) = std::env::var("OPD_LTSPICE") else { return };
        let dir = std::env::var("OPD_LTSPICE_OUT").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join("opd_ltspice"));
        std::fs::create_dir_all(&dir).unwrap();
        let e = example();
        for (name, text) in [("open_loop", open_loop(&e)), ("closed_loop", closed_loop(&e))] {
            let p = dir.join(format!("{name}.asc"));
            std::fs::write(&p, text).unwrap();
            let st = std::process::Command::new(&exe).arg("-netlist").arg(&p).status().unwrap();
            assert!(st.success());
            let net = std::fs::read_to_string(p.with_extension("net")).unwrap();
            assert!(net.contains("M_MAIN DRAIN GATE CS CS QMAIN") || net.contains("M_MAIN DRAIN GATE CS QMAIN"), "{net}");
        }
    }
}

