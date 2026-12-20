// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 2 for the non-isolated topologies (slice 2): the inductance (suggested and target), the operating point with
//! every part's current and voltage, and the waveforms (`opd_core::nonisolated`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::nonisolated::{self as ni, Point};
use opd_core::topology::Topology;

use crate::help::Help;
use crate::{eng, plot_frame, winding_colour, App};

/// The non-isolated design the user owns: the inductance, and whether it follows the suggestion.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NiDesign {
    /// Inductance (H).
    pub l: f64,
    pub follow: bool,
}

impl Default for NiDesign {
    fn default() -> Self {
        NiDesign { l: 10e-6, follow: true }
    }
}

impl App {
    /// The stage the tabs work on: the requirements with the fed-back losses of tab 6 (when on).
    pub(crate) fn ni_spec(&self) -> ni::Spec {
        let mut s = self.ni_spec_ideal();
        if self.topology.family() == opd_core::topology::Family::NonIsolated {
            s.extra = self.ni_extra.as_ref().filter(|_| self.feedback).map(|f| f.table.clone());
        }
        if self.topology.family() == opd_core::topology::Family::Forward {
            s.extra = opd_core::fwd_budget::output_side_extra(&self.fwd_fed());
        }
        if self.topology.family() == opd_core::topology::Family::Bridge {
            s.extra = opd_core::bridge_budget::output_side_extra(&self.bridge_fed());
        }
        s
    }

    /// The requirements as a non-isolated spec (the main output; magnitudes), without fed-back losses: the
    /// suggestions (inductance, turns, wire) are made from it so they do not move with the losses (tab 6, L5).
    /// For the forward family: its output side, a buck from Vin/n − Vf with the transformer's ratio as built.
    pub(crate) fn ni_spec_ideal(&self) -> ni::Spec {
        if self.topology.family() == opd_core::topology::Family::Forward {
            return self.fwd_built().output_stage();
        }
        if self.topology.family() == opd_core::topology::Family::Bridge {
            return self.bridge_built().unit_spec();
        }
        let o = &self.spec.outputs[self.spec.main.min(self.spec.outputs.len().saturating_sub(1))];
        ni::Spec {
            topology: self.topology,
            vin_min: self.spec.vin_min,
            vin_max: self.spec.vin_max,
            vout: o.vout.abs(),
            iout: o.iout.abs(),
            fsw: self.spec.fsw,
            vf: o.vf,
            ripple: self.spec.ripple,
            extra: None,
        }
    }

    /// Follow the suggested inductance while `follow` is on (called every frame).
    pub(crate) fn sync_ni(&mut self) {
        if self.ni.follow && self.requirements_ok() {
            let l = ni::suggest_l(&self.ni_spec_ideal());
            if l.is_finite() && l > 0.0 {
                self.ni.l = l;
            }
        }
    }

    /// Problems of the non-isolated stage at the corners (Vin min / max, full load).
    pub(crate) fn ni_problems(&self) -> Vec<String> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let mut v = Vec::new();
        let o = &self.spec.outputs[self.spec.main];
        if let Some(p) = self.topology.voltage_problem(self.spec.vin_min, self.spec.vin_max, o.vout.abs()) {
            v.push(p);
            return v;
        }
        let s = self.ni_spec();
        for vin in [s.vin_min, s.vin_max] {
            let p = ni::operate(&s, self.ni.l, vin, 1.0);
            let d_max = self.ni_ctl.build.d_max;
            if !(p.duty.is_finite() && p.duty <= d_max) {
                v.push(format!("Duty {:.0} % at Vin {vin} V, full load (controller's max {:.0} %, tab 7)", p.duty * 100.0, d_max * 100.0));
            }
        }
        v
    }

    pub(crate) fn ni_stage_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} power stage", self.topology.name()));
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let s = self.ni_spec();
        let sugg = ni::suggest_l(&s);
        let topology = self.topology;
        // The schematic shows the operating point set by the sliders below (one frame behind while one is dragged).
        let p_now = ni::operate(&s, self.ni.l, self.vin, self.load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Inductance");
            egui::Grid::new("ni-design").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested").help("Keeps the ripple at the tab 1 target where it is largest over the input range (Vin max for a buck or an inverting buck-boost; duty 1/3 or the nearest end of the range for a boost).");
                ui.strong("Used");
                ui.end_row();
                ui.label("Inductance L");
                ui.monospace(eng(sugg, "H"));
                let mut uh = self.ni.l * 1e6;
                if ui.add(crate::typed(&mut uh).suffix(" µH").range(0.001..=1e6).max_decimals(3)).changed() {
                    self.ni.l = uh * 1e-6;
                    self.ni.follow = false;
                }
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.ni.follow, "Follow the suggestion");
                if ui.button("Use the suggestion").clicked() {
                    self.ni.l = sugg;
                    self.ni.follow = true;
                }
            });
            ui.add_space(6.0);
            egui::Grid::new("ni-corners").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Vin", "Mode", "Duty", "Ripple", "I_L peak", "RHP zero"] {
                    ui.strong(h);
                }
                ui.end_row();
                for vin in [s.vin_min, s.vin_max] {
                    let p = ni::operate(&s, self.ni.l, vin, 1.0);
                    ui.label(format!("{vin} V"));
                    ui.label(if p.ccm { "CCM" } else { "DCM" });
                    let d = format!("{:.1} %", p.duty * 100.0);
                    if p.duty > self.ni_ctl.build.d_max { ui.colored_label(egui::Color32::RED, d) } else { ui.monospace(d) };
                    ui.monospace(format!("{} ({:.0} %)", eng(p.inductor.max - p.inductor.min, "A"), 100.0 * (p.inductor.max - p.inductor.min) / p.inductor.avg));
                    ui.monospace(eng(p.inductor.max, "A"));
                    ui.monospace(p.f_rhpz.map_or("–".into(), |f| eng(f, "Hz")));
                    ui.end_row();
                }
            });
            let ui = &mut cols[1];
            ui.strong("Requirements");
            let o = &self.spec.outputs[self.spec.main];
            let sign = if self.topology == Topology::InvertingBuckBoost { "−" } else { "" };
            ui.label(format!(
                "{}–{} V in, {sign}{} out at {}, {} switching. Rectifier drop {} ({}).",
                s.vin_min,
                s.vin_max,
                eng(s.vout, "V"),
                eng(s.iout, "A"),
                eng(s.fsw, "Hz"),
                eng(if self.topology == Topology::SyncBuck { 0.0 } else { s.vf }, "V"),
                if self.topology == Topology::SyncBuck { "low-side FET" } else { "diode, tab 1 Vf" }
            ));
            ui.small(format!("Output {} (the main output of tab 1).", o.name));
            ui.add_space(4.0);
            ni_schematic(ui, topology, &s, &p_now, self.ni.l);
        });

        ui.separator();
        ui.heading("Operating point (design target)").help("The values chosen on this tab, the target design. The tabs after this one use the parts as built (whole turns, the gap, the real core), so their currents can differ a little.");
        self.op_sliders(ui);
        let p = ni::operate(&s, self.ni.l, self.vin, self.load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            parts_table(ui, &p, self.topology);
            let ui = &mut cols[1];
            egui::Grid::new("ni-summary").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Mode", if p.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Duty", format!("{:.2} %", p.duty * 100.0));
                r(ui, "On / off / zero time", format!("{} / {} / {}", eng(p.t_on, "s"), eng(p.t_off, "s"), eng(p.t_zero, "s")));
                r(ui, "Output power", eng(p.p_out, "W"));
                r(ui, "Rectifier drop loss", eng(p.p_rectifier, "W"));
                r(ui, "Input power / current", format!("{} / {}", eng(p.p_in, "W"), eng(p.i_source, "A")));
                r(ui, "RHP zero", p.f_rhpz.map_or("– (none, or DCM)".into(), |f| eng(f, "Hz")));
            });
            ui.small("Ideal apart from the rectifier drop; switch, inductor and capacitor losses follow on the next tabs.");
        });
        waveforms(ui, &p, s.fsw, self.topology);
        ui.separator();
        let problems = self.ni_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// A number for a schematic label: three significant figures.
pub(crate) fn rate(x: f64, unit: &str) -> String {
    let s = eng(x, unit);
    match s.split_once(' ') {
        Some((num, rest)) => match num.parse::<f64>() {
            Ok(v) => format!("{v:.d$} {rest}", d = if v.abs() >= 100.0 { 0 } else if v.abs() >= 10.0 { 1 } else { 2 }),
            Err(_) => s,
        },
        None => s,
    }
}

/// The power-stage drawing with each part's rating at the operating point on its label and in the hover text.
fn ni_schematic(ui: &mut egui::Ui, topology: Topology, s: &ni::Spec, p: &Point, l: f64) {
    use crate::schematic::{NiKind, NiPart};
    let kind = match topology {
        Topology::SyncBuck => NiKind::SyncBuck,
        Topology::Boost => NiKind::Boost,
        Topology::InvertingBuckBoost => NiKind::Inverting,
        _ => NiKind::Buck,
    };
    let sync = kind == NiKind::SyncBuck;
    let sign = if kind == NiKind::Inverting { "−" } else { "" };
    let rect = if sync { "Q2" } else { "D1" };
    let label = |part: NiPart| match part {
        NiPart::Source => format!("Vin\n{}", rate(p.vin, "V")),
        NiPart::InputCap => format!("C_in\n{} rms", rate(p.i_cin_rms, "A")),
        NiPart::Switch => format!("Q1\n{} · {} pk", rate(p.v_switch, "V"), rate(p.switch.max, "A")),
        NiPart::Rectifier => format!("{rect}\n{} · {} pk", rate(p.v_rectifier, "V"), rate(p.rectifier.max, "A")),
        NiPart::Inductor => format!("L {}\n{} pk\n{} rms", rate(l, "H"), rate(p.inductor.max, "A"), rate(p.inductor.rms, "A")),
        NiPart::OutputCap => format!("C_out\n{} rms", rate(p.i_cout_rms, "A")),
        NiPart::Output => format!("Vout\n{sign}{}\n{}", rate(s.vout, "V"), rate(p.iout, "A")),
    };
    let info = |part: NiPart| match part {
        NiPart::Source => format!("Source: Vin {}, delivers {} on average ({}) at {:.0} % load.", eng(p.vin, "V"), eng(p.i_source, "A"), eng(p.p_in, "W"), p.load * 100.0),
        NiPart::InputCap => format!("C_in: RMS ripple current {} at Vin {}.", eng(p.i_cin_rms, "A"), eng(p.vin, "V")),
        NiPart::Switch => format!(
            "Q1: blocks {} when off; current {} peak, {} RMS, {} average; duty {:.1} %.",
            eng(p.v_switch, "V"),
            eng(p.switch.max, "A"),
            eng(p.switch.rms, "A"),
            eng(p.switch.avg, "A"),
            p.duty * 100.0
        ),
        NiPart::Rectifier => format!(
            "{rect}: {} reverse voltage; current {} peak, {} RMS, {} average{}.",
            eng(p.v_rectifier, "V"),
            eng(p.rectifier.max, "A"),
            eng(p.rectifier.rms, "A"),
            eng(p.rectifier.avg, "A"),
            if sync { String::new() } else { format!("; drop loss {}", eng(p.p_rectifier, "W")) }
        ),
        NiPart::Inductor => format!(
            "L = {}: current {} to {} ({} average, {} RMS), {}.",
            eng(l, "H"),
            eng(p.inductor.min, "A"),
            eng(p.inductor.max, "A"),
            eng(p.inductor.avg, "A"),
            eng(p.inductor.rms, "A"),
            if p.ccm { "continuous (CCM)" } else { "discontinuous (DCM)" }
        ),
        NiPart::OutputCap => format!("C_out: RMS ripple current {}.", eng(p.i_cout_rms, "A")),
        NiPart::Output => format!("Output: {sign}{} at {} ({}).", eng(s.vout, "V"), eng(p.iout, "A"), eng(p.p_out, "W")),
    };
    crate::schematic::nonisolated(ui, kind, label, info);
}

/// Current and voltage of every part at the operating point.
fn parts_table(ui: &mut egui::Ui, p: &Point, topology: Topology) {
    let rect = if topology == Topology::SyncBuck { "Low-side FET" } else { "Diode" };
    egui::Grid::new("ni-parts").num_columns(6).striped(true).show(ui, |ui| {
        for h in ["Part", "I min", "I max", "I avg", "I rms", "Voltage"] {
            ui.strong(h);
        }
        ui.end_row();
        let row = |ui: &mut egui::Ui, name: &str, c: Option<&opd_core::flyback::Current>, rms: f64, v: String| {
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
        row(ui, "Inductor", Some(&p.inductor), p.inductor.rms, String::new());
        row(ui, "Switch (FET)", Some(&p.switch), p.switch.rms, format!("{} off-state", eng(p.v_switch, "V")));
        row(ui, rect, Some(&p.rectifier), p.rectifier.rms, format!("{} reverse", eng(p.v_rectifier, "V")));
        row(ui, "Input capacitor", None, p.i_cin_rms, eng(p.vin, "V"));
        row(ui, "Output capacitor", None, p.i_cout_rms, String::new());
    });
}

/// Inductor, switch and rectifier currents over two periods.
fn waveforms(ui: &mut egui::Ui, p: &Point, fsw: f64, topology: Topology) {
    let t = 1.0 / fsw;
    let (lo, hi) = if p.ccm { (p.inductor.min, p.inductor.max) } else { (0.0, p.inductor.max) };
    let mut il = Vec::new();
    let mut isw = Vec::new();
    let mut ird = Vec::new();
    for k in 0..2 {
        let t0 = k as f64 * t;
        let (a, b, c) = (t0, t0 + p.t_on, t0 + p.t_on + p.t_off);
        il.extend([[a, lo], [b, hi], [c, lo], [t0 + t, lo]]);
        isw.extend([[a, 0.0], [a, lo], [b, hi], [b, 0.0], [t0 + t, 0.0]]);
        ird.extend([[a, 0.0], [b, 0.0], [b, hi], [c, lo], [c, 0.0], [t0 + t, 0.0]]);
    }
    let us = |v: Vec<[f64; 2]>| v.into_iter().map(|q| [q[0] * 1e6, q[1]]).collect::<Vec<_>>();
    let rect = if topology == Topology::SyncBuck { "Low-side FET" } else { "Diode" };
    ui.strong("Currents over two periods");
    plot_frame("ni-waves", egui::Id::unique("ni-waves-link"), 200.0, "t (µs)", "I (A)").show(ui, |pl| {
        pl.line(Line::new("Inductor", us(il)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("Switch", us(isw)).color(winding_colour(1)).width(1.4).allow_band(false));
        pl.line(Line::new(rect, us(ird)).color(winding_colour(2)).width(1.4).allow_band(false).style(LineStyle::dashed_loose()));
        pl.vline(VLine::new("t_on", p.t_on * 1e6).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    });
}
