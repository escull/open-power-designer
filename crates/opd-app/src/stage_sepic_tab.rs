// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 2 for the SEPIC (slice 6): L1, L2 (separate or one coupled inductor) and the coupling capacitor C1, suggested and
//! used, the corner table, the operating point with every part's current and voltage, and the waveforms
//! (`opd_core::sepic`, `design/sepic_stage.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::flyback::Current;
use opd_core::sepic::{self, Damper, Parts, Point};

use crate::help::Help;
use crate::stage_ni_tab::rate;
use crate::{eng, plot_frame, winding_colour, App};

/// The suggested C1 is this much above the ripple rule's value: the losses of tab 6 raise the currents a little (0.6 % in the
/// start design), and a C1 sized exactly on the ideal stage would then miss its ripple target.
pub const C1_MARGIN: f64 = 1.05;

/// The SEPIC design the user owns: L1, L2 (the winding for a coupled inductor), C1, and what follows the suggestion.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SepicDesign {
    /// L1, and L2 when the inductors are separate (H). A coupled inductor has two equal windings of `l1`.
    pub l1: f64,
    pub l2: f64,
    /// Coupling capacitor (F).
    pub c1: f64,
    /// One coupled inductor (two equal windings on one core) instead of two separate inductors.
    pub coupled: bool,
    /// Coupling of the two windings (0..1).
    pub k: f64,
    pub follow_l: bool,
    pub follow_c: bool,
    /// Target for C1's peak-to-peak ripple, a share of the lowest input voltage.
    pub c1_ripple: f64,
    /// Damping branch across C1 (R in series with a capacitor), and whether it follows tab 7's suggestion.
    #[serde(default)]
    pub damper: Option<Damper>,
    #[serde(default = "yes")]
    pub follow_damper: bool,
}

fn yes() -> bool {
    true
}

impl Default for SepicDesign {
    fn default() -> Self {
        SepicDesign { l1: 22e-6, l2: 22e-6, c1: 10e-6, coupled: false, k: 0.95, follow_l: true, follow_c: true, c1_ripple: 0.1, damper: None, follow_damper: true }
    }
}

impl SepicDesign {
    pub fn parts(&self) -> Parts {
        let p = if self.coupled { Parts::coupled(self.l1, self.k, self.c1) } else { Parts::single(self.l1, self.l2, self.c1) };
        Parts { damper: self.damper, ..p }
    }
}

impl App {
    /// The stage the tabs work on: the requirements with the fed-back losses of tab 6 (when on).
    pub(crate) fn sepic_spec(&self) -> sepic::Spec {
        let mut s = self.sepic_spec_ideal();
        s.extra = self.sepic_extra.as_ref().filter(|_| self.feedback).map(|f| f.table.clone());
        s
    }

    /// The requirements as a stage without fed-back losses: the suggestions (inductances, C1, turns, wire) are made from it
    /// so they do not move with the losses (as the other families).
    pub(crate) fn sepic_spec_ideal(&self) -> sepic::Spec {
        let o = &self.spec.outputs[self.spec.main.min(self.spec.outputs.len().saturating_sub(1))];
        sepic::Spec {
            vin_min: self.spec.vin_min,
            vin_max: self.spec.vin_max,
            vout: o.vout.abs(),
            iout: o.iout.abs(),
            fsw: self.spec.fsw,
            vf: o.vf,
            ripple1: self.spec.ripple,
            ripple2: self.spec.ripple,
            c1_ripple: self.sepic.c1_ripple,
            variant: self.topology.sepic_variant().unwrap_or_default(),
            extra: None,
        }
    }

    /// The inductances (L1, L2) and C1 the ripple targets ask for.
    pub(crate) fn sepic_suggest(&self) -> (f64, f64, f64) {
        let s = self.sepic_spec_ideal();
        let (l1, l2) = sepic::suggest_l(&s, self.sepic.coupled, self.sepic.k);
        (l1, l2, sepic::suggest_c1(&s) * C1_MARGIN)
    }

    /// Follow the suggestions while their tick boxes are on (called every frame).
    pub(crate) fn sync_sepic(&mut self) {
        if !self.requirements_ok() || !self.spec.ripple.is_finite() || self.spec.ripple <= 0.0 || self.sepic.c1_ripple <= 0.0 {
            return;
        }
        let (l1, l2, c1) = self.sepic_suggest();
        if self.sepic.follow_l && l1.is_finite() && l1 > 0.0 && l2.is_finite() && l2 > 0.0 {
            self.sepic.l1 = l1;
            self.sepic.l2 = l2;
        }
        if self.sepic.follow_c && c1.is_finite() && c1 > 0.0 {
            self.sepic.c1 = c1;
        }
    }

    /// Problems of the stage at the corners (Vin min / max, full load).
    pub(crate) fn sepic_problems(&self) -> Vec<String> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let mut v = Vec::new();
        let d = &self.sepic;
        if !(d.l1 > 0.0 && d.c1 > 0.0 && (d.coupled || d.l2 > 0.0) && (0.0..1.0).contains(&d.k)) {
            v.push("Enter positive inductances and capacitance (coupling 0 to below 1).".into());
            return v;
        }
        let s = self.sepic_spec();
        let parts = d.parts();
        for vin in [s.vin_min, s.vin_max] {
            let p = sepic::operate(&s, &parts, vin, 1.0);
            let d_max = self.sepic_ctl.build.d_max;
            if !(p.duty.is_finite() && p.duty <= d_max) {
                v.push(format!("Duty {:.0} % at Vin {vin} V, full load (controller's max {:.0} %, tab 7)", p.duty * 100.0, d_max * 100.0));
            }
        }
        let low = sepic::operate(&s, &parts, s.vin_min, 1.0);
        if low.v_c1_ripple > 0.3 * s.vin_min {
            v.push(format!("C1 ripples {} p-p at Vin {} V ({:.0} % of it): too small a capacitor for the model's assumption of a steady C1 voltage", eng(low.v_c1_ripple, "V"), s.vin_min, 100.0 * low.v_c1_ripple / s.vin_min));
        }
        v
    }

    pub(crate) fn sepic_stage_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} power stage", self.topology.name()));
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let s = self.sepic_spec();
        let (s1, s2, sc) = self.sepic_suggest();
        {
            let parts = self.sepic.parts();
            let p = sepic::operate(&s, &parts, self.vin, self.load);
            sepic_schematic(ui, &s, &parts, &p);
            ui.separator();
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Inductors and coupling capacitor");
            ui.horizontal(|ui| {
                ui.label("Inductors").help(
                    "Separate: two inductors, each with its own ripple. Coupled: two equal windings on one core, which see the same voltage at every instant, \
                     so the ripple of each current is V·t/(L·(1 + k)); the coupling k near 1 halves the inductance for the same ripple.",
                );
                if ui.selectable_label(!self.sepic.coupled, "Separate").clicked() {
                    self.sepic.coupled = false;
                }
                if ui.selectable_label(self.sepic.coupled, "Coupled").clicked() {
                    self.sepic.coupled = true;
                }
            });
            egui::Grid::new("sepic-design").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested").help("Keeps the ripple at the tab 1 target at Vin max, where this converter's ripple is largest. C1: ripple at Vin min.");
                ui.strong("Used");
                ui.end_row();
                let name = if self.sepic.coupled { "Winding inductance Lw" } else { "L1" };
                ui.label(name);
                ui.monospace(eng(s1, "H"));
                let mut uh = self.sepic.l1 * 1e6;
                if ui.add(crate::typed(&mut uh).suffix(" µH").range(0.001..=1e6).max_decimals(3)).changed() {
                    self.sepic.l1 = uh * 1e-6;
                    self.sepic.follow_l = false;
                }
                ui.end_row();
                if !self.sepic.coupled {
                    ui.label("L2");
                    ui.monospace(eng(s2, "H"));
                    let mut uh = self.sepic.l2 * 1e6;
                    if ui.add(crate::typed(&mut uh).suffix(" µH").range(0.001..=1e6).max_decimals(3)).changed() {
                        self.sepic.l2 = uh * 1e-6;
                        self.sepic.follow_l = false;
                    }
                    ui.end_row();
                } else {
                    ui.label("Coupling k");
                    ui.label("");
                    if ui.add(crate::typed(&mut self.sepic.k).range(0.0..=0.999).max_decimals(3)).changed() {
                        self.sepic.k = self.sepic.k.clamp(0.0, 0.999);
                    }
                    ui.end_row();
                }
                ui.label("Coupling capacitor C1");
                ui.monospace(eng(sc, "F"));
                let mut uf = self.sepic.c1 * 1e6;
                if ui.add(crate::typed(&mut uf).suffix(" µF").range(0.001..=1e6).max_decimals(3)).changed() {
                    self.sepic.c1 = uf * 1e-6;
                    self.sepic.follow_c = false;
                }
                ui.end_row();
                let sd = self.sepic_damper_suggestion();
                ui.label("C1 damper Rd").help(
                    "A resistor in series with a capacitor across C1. In peak current mode the loop can make the L1-C1-L2 resonance grow (tab 7, K11); \
                     the damper takes that energy. Needed only when tab 7 finds the resonance weak; no DC current flows in it.",
                );
                ui.monospace(sd.map_or("none needed".into(), |d| eng(d.rd, "Ω")));
                let mut rd = self.sepic.damper.map_or(0.0, |d| d.rd);
                if ui.add(crate::typed(&mut rd).suffix(" Ω").range(0.0..=1e3).max_decimals(3)).changed() {
                    self.sepic.follow_damper = false;
                    let cd = self.sepic.damper.map_or(sd.map_or(4.0 * self.sepic.c1, |d| d.cd), |d| d.cd);
                    self.sepic.damper = (rd > 0.0).then_some(Damper { rd, cd });
                }
                ui.end_row();
                ui.label("C1 damper Cd");
                ui.monospace(sd.map_or("–".into(), |d| eng(d.cd, "F")));
                let mut ucd = self.sepic.damper.map_or(0.0, |d| d.cd * 1e6);
                if ui.add(crate::typed(&mut ucd).suffix(" µF").range(0.0..=1e6).max_decimals(3)).changed() {
                    self.sepic.follow_damper = false;
                    let rd = self.sepic.damper.map_or(sd.map_or(1.0, |d| d.rd), |d| d.rd);
                    self.sepic.damper = (ucd > 0.0).then_some(Damper { rd, cd: ucd * 1e-6 });
                }
                ui.end_row();
                ui.label("C1 ripple target").help("Peak-to-peak ripple of C1's voltage as a share of Vin min; sets the suggested C1 (10 % is a common starting point).");
                ui.label("");
                let mut pct = self.sepic.c1_ripple * 100.0;
                if ui.add(crate::typed(&mut pct).suffix(" %").range(1.0..=50.0).max_decimals(1)).changed() {
                    self.sepic.c1_ripple = pct / 100.0;
                }
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.sepic.follow_l, "Follow the inductor suggestion");
                ui.checkbox(&mut self.sepic.follow_c, "Follow the C1 suggestion");
                ui.checkbox(&mut self.sepic.follow_damper, "Follow the damper suggestion");
            });
            if ui.button("Use all suggestions").clicked() {
                self.sepic.follow_l = true;
                self.sepic.follow_c = true;
                self.sepic.follow_damper = true;
                self.sync_sepic();
            }
            ui.add_space(6.0);
            let parts = self.sepic.parts();
            egui::Grid::new("sepic-corners").num_columns(7).striped(true).show(ui, |ui| {
                for h in ["Vin", "Mode", "Duty", "L1 ripple", "L2 ripple", "C1 ripple", "RHP zero"] {
                    ui.strong(h);
                }
                ui.end_row();
                for vin in [s.vin_min, s.vin_max] {
                    let p = sepic::operate(&s, &parts, vin, 1.0);
                    ui.label(format!("{vin} V"));
                    ui.label(if p.ccm { "CCM" } else { "DCM" });
                    let d = format!("{:.1} %", p.duty * 100.0);
                    if p.duty > self.sepic_ctl.build.d_max { ui.colored_label(egui::Color32::RED, d) } else { ui.monospace(d) };
                    ui.monospace(format!("{} ({:.0} %)", eng(p.ripple1, "A"), 100.0 * p.ripple1 / p.l1.avg));
                    ui.monospace(format!("{} ({:.0} %)", eng(p.ripple2, "A"), 100.0 * p.ripple2 / p.l2.avg));
                    ui.monospace(eng(p.v_c1_ripple, "V"));
                    ui.monospace(p.f_rhpz.map_or("–".into(), |f| eng(f, "Hz")));
                    ui.end_row();
                }
            });
            let ui = &mut cols[1];
            ui.strong("Requirements");
            let o = &self.spec.outputs[self.spec.main];
            ui.label(format!(
                "{}–{} V in, {} out at {}, {} switching. Diode drop {}.",
                s.vin_min,
                s.vin_max,
                eng(s.vout, "V"),
                eng(s.iout, "A"),
                eng(s.fsw, "Hz"),
                eng(s.vf, "V"),
            ));
            ui.small(format!("Output {} (the main output of tab 1). Ripple target {:.0} % for both inductors.", o.name, self.spec.ripple * 100.0));
        });

        ui.separator();
        ui.heading("Operating point (design target)").help("The values chosen on this tab, the target design. The tabs after this one use the parts as built (whole turns, the gap, the real core), so their currents can differ a little.");
        self.op_sliders(ui);
        let parts = self.sepic.parts();
        let p = sepic::operate(&s, &parts, self.vin, self.load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            parts_table(ui, &p, self.sepic.coupled);
            let ui = &mut cols[1];
            egui::Grid::new("sepic-summary").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Mode", if p.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Duty", format!("{:.2} %", p.duty * 100.0));
                r(ui, "On / off / zero time", format!("{} / {} / {}", eng(p.t_on, "s"), eng(p.t_off, "s"), eng(p.t_zero, "s")));
                r(ui, "Output power", eng(p.p_out, "W"));
                r(ui, "Diode drop loss", eng(p.p_diode, "W"));
                r(ui, "Input power / current", format!("{} / {}", eng(p.p_in, "W"), eng(p.i_source, "A")));
                r(ui, "C1 ripple voltage (p-p)", eng(p.v_c1_ripple, "V"));
                r(ui, "C1 average voltage", eng(p.v_c1, "V"));
                r(ui, if s.variant != sepic::Variant::Sepic { "RHP zero pair (magnitude)" } else { "RHP zero" }, p.f_rhpz.map_or("– (none, or DCM)".into(), |f| eng(f, "Hz")));
                r(ui, "C1 series resonance", p.f_c1.map_or("– (ideally coupled)".into(), |f| eng(f, "Hz")));
            });
            ui.small("Ideal apart from the diode drop; switch, inductor and capacitor losses follow on the next tabs.");
        });
        waveforms(ui, &p, s.fsw);
        ui.separator();
        let problems = self.sepic_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// The power-stage drawing with each part's rating at the operating point on its label and in the hover text.
fn sepic_schematic(ui: &mut egui::Ui, s: &sepic::Spec, parts: &Parts, p: &Point) {
    use crate::schematic::{SepKind, SepPart as P};
    let kind = match s.variant {
        sepic::Variant::Sepic => SepKind::Sepic,
        sepic::Variant::Cuk => SepKind::Cuk,
        sepic::Variant::Zeta => SepKind::Zeta,
    };
    let coupled = parts.coupled;
    let sign = if s.variant.inverting() { "−" } else { "" };
    let damper = if parts.damper.is_some() { " A damping branch (R and a capacitor) sits across C1; it is not drawn." } else { "" };
    let label = |part: P| match part {
        P::Source => format!("Vin\n{}", rate(p.vin, "V")),
        P::InputCap => format!("C_in\n{} rms", rate(p.i_cin_rms, "A")),
        P::L1 => format!("L1 {}\n{} pk\n{} rms", rate(parts.l1, "H"), rate(p.l1.max, "A"), rate(p.l1.rms, "A")),
        P::L2 => format!("L2 {}\n{} pk\n{} rms", rate(if parts.coupled { parts.l1 } else { parts.l2 }, "H"), rate(p.l2.max, "A"), rate(p.l2.rms, "A")),
        P::C1 => format!("C1 {}\n{} avg\n{} p-p", rate(parts.c1, "F"), rate(p.v_c1, "V"), rate(p.v_c1_ripple, "V")),
        P::Switch => format!("Q1\n{}\n{} pk", rate(p.v_switch, "V"), rate(p.switch.max, "A")),
        P::Diode => format!("D1\n{}\n{} pk", rate(p.v_diode, "V"), rate(p.diode.max, "A")),
        P::OutputCap => format!("C_out\n{} rms", rate(p.i_cout_rms, "A")),
        P::Output => format!("Vout\n{sign}{}\n{}", rate(s.vout, "V"), rate(p.iout, "A")),
    };
    let info = |part: P| match part {
        P::Source => format!("Source: Vin {}, delivers {} on average ({}) at {:.0} % load.", eng(p.vin, "V"), eng(p.i_source, "A"), eng(p.p_in, "W"), p.load * 100.0),
        P::InputCap => format!("C_in: RMS ripple current {} at Vin {}.", eng(p.i_cin_rms, "A"), eng(p.vin, "V")),
        P::L1 => format!(
            "L1 = {}{}: current {} to {} ({} average, {} RMS), {}.",
            eng(parts.l1, "H"),
            if coupled { " (one winding of the coupled inductor; the dots mark the polarity)" } else { "" },
            eng(p.l1.min, "A"),
            eng(p.l1.max, "A"),
            eng(p.l1.avg, "A"),
            eng(p.l1.rms, "A"),
            if p.ccm { "continuous (CCM)" } else { "discontinuous (DCM)" }
        ),
        P::L2 => format!(
            "L2 = {}{}: current {} to {} ({} average, {} RMS).",
            eng(if parts.coupled { parts.l1 } else { parts.l2 }, "H"),
            if coupled { " (the other winding of the coupled inductor)" } else { "" },
            eng(p.l2.min, "A"),
            eng(p.l2.max, "A"),
            eng(p.l2.avg, "A"),
            eng(p.l2.rms, "A")
        ),
        P::C1 => format!(
            "C1 = {}: average voltage {}, ripple {} peak to peak; current {} RMS (it carries the energy from the input side to the output side).{damper}",
            eng(parts.c1, "F"),
            eng(p.v_c1, "V"),
            eng(p.v_c1_ripple, "V"),
            eng(p.c1.rms, "A")
        ),
        P::Switch => format!(
            "Q1: blocks {} when off; current {} peak, {} RMS, {} average; duty {:.1} %.",
            eng(p.v_switch, "V"),
            eng(p.switch.max, "A"),
            eng(p.switch.rms, "A"),
            eng(p.switch.avg, "A"),
            p.duty * 100.0
        ),
        P::Diode => format!(
            "D1: {} reverse; current {} peak, {} RMS, {} average; drop loss {}.",
            eng(p.v_diode, "V"),
            eng(p.diode.max, "A"),
            eng(p.diode.rms, "A"),
            eng(p.diode.avg, "A"),
            eng(p.p_diode, "W")
        ),
        P::OutputCap => format!("C_out: RMS ripple current {}.", eng(p.i_cout_rms, "A")),
        P::Output => format!("Output: {sign}{} at {} ({}).", eng(s.vout, "V"), eng(p.iout, "A"), eng(p.p_out, "W")),
    };
    crate::schematic::sepic(ui, kind, coupled, label, info);
}

/// Current and voltage of every part at the operating point.
fn parts_table(ui: &mut egui::Ui, p: &Point, coupled: bool) {
    egui::Grid::new("sepic-parts").num_columns(6).striped(true).show(ui, |ui| {
        for h in ["Part", "I min", "I max", "I avg", "I rms", "Voltage"] {
            ui.strong(h);
        }
        ui.end_row();
        let row = |ui: &mut egui::Ui, name: &str, c: Option<&Current>, rms: f64, v: String| {
            ui.label(name);
            match c {
                Some(c) => {
                    ui.monospace(eng(c.min, "A"));
                    ui.monospace(eng(c.max, "A"));
                    ui.monospace(eng(c.avg, "A"));
                }
                None => {
                    for _ in 0..3 {
                        ui.label("");
                    }
                }
            }
            ui.monospace(eng(rms, "A"));
            ui.monospace(v);
            ui.end_row();
        };
        let (n1, n2) = if coupled { ("Winding 1", "Winding 2") } else { ("L1", "L2") };
        row(ui, n1, Some(&p.l1), p.l1.rms, String::new());
        row(ui, n2, Some(&p.l2), p.l2.rms, String::new());
        row(ui, "Switch (FET)", Some(&p.switch), p.switch.rms, format!("{} off-state", eng(p.v_switch, "V")));
        row(ui, "Diode", Some(&p.diode), p.diode.rms, format!("{} reverse", eng(p.v_diode, "V")));
        row(ui, "Coupling capacitor C1", Some(&p.c1), p.c1.rms, format!("{} avg, {} p-p", eng(p.vin, "V"), eng(p.v_c1_ripple, "V")));
        row(ui, "Input capacitor", None, p.i_cin_rms, eng(p.vin, "V"));
        row(ui, "Output capacitor", None, p.i_cout_rms, String::new());
    });
}

/// Inductor, switch, diode and C1 currents over two periods.
fn waveforms(ui: &mut egui::Ui, p: &Point, fsw: f64) {
    let t = 1.0 / fsw;
    let (lo1, hi1) = (p.l1.min, p.l1.max);
    let (lo2, hi2) = (p.l2.min, p.l2.max);
    let (mut l1, mut l2, mut sw, mut di, mut c1) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for k in 0..2 {
        let t0 = k as f64 * t;
        let (a, b, c) = (t0, t0 + p.t_on, t0 + p.t_on + p.t_off);
        let e = t0 + t;
        l1.extend([[a, lo1], [b, hi1], [c, lo1], [e, lo1]]);
        l2.extend([[a, lo2], [b, hi2], [c, lo2], [e, lo2]]);
        sw.extend([[a, 0.0], [a, lo1 + lo2], [b, hi1 + hi2], [b, 0.0], [e, 0.0]]);
        di.extend([[a, 0.0], [b, 0.0], [b, hi1 + hi2], [c, lo1 + lo2], [c, 0.0], [e, 0.0]]);
        // C1 (switch node to diode node): −i2 while the switch conducts, i1 while it is off.
        c1.extend([[a, -lo2], [b, -hi2], [b, hi1], [c, lo1], [e, lo1]]);
    }
    let us = |v: Vec<[f64; 2]>| v.into_iter().map(|q| [q[0] * 1e6, q[1]]).collect::<Vec<_>>();
    ui.strong("Currents over two periods");
    ui.columns(2, |cols| {
        let link = egui::Id::unique("sepic-waves-link");
        plot_frame("sepic-waves-l", link, 200.0, "t (µs)", "I (A)").show(&mut cols[0], |pl| {
            pl.line(Line::new("L1", us(l1)).color(winding_colour(0)).width(2.0).allow_band(false));
            pl.line(Line::new("L2", us(l2)).color(winding_colour(1)).width(2.0).allow_band(false).style(LineStyle::dashed_loose()));
            pl.line(Line::new("C1", us(c1)).color(winding_colour(3)).width(1.4).allow_band(false));
            pl.vline(VLine::new("t_on", p.t_on * 1e6).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        });
        plot_frame("sepic-waves-sd", link, 200.0, "t (µs)", "I (A)").show(&mut cols[1], |pl| {
            pl.line(Line::new("Switch", us(sw)).color(winding_colour(2)).width(1.6).allow_band(false));
            pl.line(Line::new("Diode", us(di)).color(winding_colour(4)).width(1.6).allow_band(false).style(LineStyle::dashed_loose()));
            pl.vline(VLine::new("t_on", p.t_on * 1e6).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    fn draw(app: &mut App) {
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_sepic();
                    app.sepic_stage_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
    }

    /// Tab 2 draws (separate and coupled) without a panic; the suggestions are followed and give no problems.
    #[test]
    fn tab_2_draws() {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.outputs[0].vout = 12.0;
        for coupled in [false, true] {
            app.sepic.coupled = coupled;
            draw(&mut app);
            let (l1, l2, c1) = app.sepic_suggest();
            assert!((app.sepic.l1 - l1).abs() < 1e-15 && (app.sepic.c1 - c1).abs() < 1e-15);
            if !coupled {
                assert!((app.sepic.l2 - l2).abs() < 1e-15);
            }
            assert!(app.sepic_problems().is_empty(), "{:?}", app.sepic_problems());
        }
    }

    /// The suggested inductors give the ripple the requirements ask for at Vin max.
    #[test]
    fn suggestion_meets_the_ripple_target() {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.sync_sepic();
        let s = app.sepic_spec();
        let p = sepic::operate(&s, &app.sepic.parts(), s.vin_max, 1.0);
        if p.ccm {
            assert!((p.ripple1 / p.l1.avg - app.spec.ripple).abs() < 1e-9, "{}", p.ripple1 / p.l1.avg);
        }
    }
}
