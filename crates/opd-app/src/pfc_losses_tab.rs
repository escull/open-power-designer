// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 for the boost PFC (slice 4): the loss budget, efficiency and temperatures at the ends of the line range, the
//! losses fed back into the stage, and the losses against the line voltage (`opd_core::pfc_budget`,
//! `design/pfc_losses.md`). The inductance is the stage's used L (tab 2), as in tabs 4 and 5.

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::pfc_budget::{self as pb, Budget, Choke, Group, Parts, Problem};

use crate::help::Help;
use crate::{eng, plot_frame, plot_frame_auto, winding_colour, App};

const GROUPS: [(Group, &str); 7] = [
    (Group::Inductor, "Inductor"),
    (Group::Fet, "Boost FET"),
    (Group::Diode, "Boost diode"),
    (Group::Bridge, "Input bridge"),
    (Group::Capacitors, "Bus capacitor (ESR)"),
    (Group::Driver, "Gate drive"),
    (Group::Sense, "Current sense"),
];

fn group_colour(g: Group) -> egui::Color32 {
    match g {
        Group::Inductor => winding_colour(0),
        Group::Fet => winding_colour(1),
        Group::Diode => winding_colour(2),
        Group::Driver => winding_colour(3),
        Group::Capacitors => winding_colour(5),
        Group::Bridge => winding_colour(6),
        Group::Sense => winding_colour(4),
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::FetTooHot { vac, tj, limit } => format!("Boost FET junction {tj:.0} °C at {vac} V, full load (limit {limit:.0} °C)"),
        Problem::DiodeTooHot { vac, tj, limit } => format!("Boost diode junction {tj:.0} °C at {vac} V, full load (limit {limit:.0} °C)"),
        Problem::InductorTooHot { vac, t, limit } => format!("Inductor {t:.0} °C at {vac} V, full load (limit {limit:.0} °C)"),
        Problem::InductorRunaway { vac } => format!("Inductor has no thermal equilibrium at {vac} V, full load (runaway)"),
        Problem::NoLossBalance { vac } => format!("The losses do not settle at {vac} V, full load (the stage cannot carry them)"),
    }
}

impl App {
    /// The inductor of tab 3 as the budget sees it.
    pub(crate) fn pfc_choke(&self) -> Choke<'_> {
        if self.ind_part.use_part {
            return self.ind_part.part.as_ref().map_or(Choke::None, |p| Choke::Part(p, self.ind_part.ambient));
        }
        if self.ind_powder.on {
            return self.ind_powder.build.as_ref().map_or(Choke::None, Choke::Powder);
        }
        self.ind.as_ref().map_or(Choke::None, |i| Choke::Ferrite(&i.build))
    }

    /// Fingerprint of everything the results depend on.
    pub(crate) fn pfc_losses_key(&self, caps: &opd_core::pfc_capacitors::Build) -> u64 {
        crate::memo::fingerprint(&(self.pfc_spec(), self.pfc.l, self.pfc.req.vmin_holdup, format!("{:?}", self.pfc_choke()), &self.pfc_sw.build, caps, &self.thermal, self.pfc_ctl_build().rs.to_bits()))
    }

    pub(crate) fn pfc_losses_problems(&self) -> Vec<String> {
        if !self.pfc_requirement_problems().is_empty() {
            return Vec::new();
        }
        let caps = self.pfc_caps_build();
        self.memo.get("pfc_losses_problems", self.pfc_losses_key(&caps), || {
            let parts = Parts { choke: self.pfc_choke(), switching: &self.pfc_sw.build, capacitors: &caps, thermal: &self.thermal, vmin_holdup: self.pfc.req.vmin_holdup, sense: self.pfc_ctl_build().rs };
            pb::check(&self.pfc_spec(), self.pfc.l, &parts).iter().map(problem_text).collect()
        })
    }

    pub(crate) fn pfc_losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC: losses and efficiency");
        if !self.pfc_requirement_problems().is_empty() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let caps = self.pfc_caps_build();
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        let vmin = self.pfc.req.vmin_holdup;
        let choke = self.pfc_choke();
        let choke_ambient = choke.ambient();
        let sense = self.pfc_ctl_build().rs;
        let feedback = self.feedback;
        let solved: Vec<Budget> = {
            let parts = Parts { choke, switching: &self.pfc_sw.build, capacitors: &caps, thermal: &self.thermal, vmin_holdup: vmin, sense };
            [s.vac_min, s.vac_max]
                .iter()
                .map(|&v| if feedback { pb::solve(&s, l, &parts, v).0 } else { pb::budget_with(&s, l, &parts, v) })
                .collect()
        };
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.feedback, "Feed the losses back into the stage").help(
                "The stage also carries the losses (all except the boost diode's V_F drop and the bridge drop, already in it, \
                 and the gate drive): the line current is then a little larger. Off: one pass on the ideal stage. The \
                 other tabs always use the ideal stage.",
            );
            for b in &solved {
                ui.separator();
                ui.label(egui::RichText::new(format!("{} V: η {:.1} %, PF {:.3} (ideal current control)", b.vac, b.efficiency * 100.0, b.pf)).strong());
            }
        });
        if matches!(self.pfc_choke(), Choke::None) {
            ui.colored_label(egui::Color32::RED, "No inductor on tab 3 yet: its losses are left out.");
        }
        ui.add_space(4.0);
        let th = &mut self.thermal;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Losses over the line cycle, full load");
            egui::Grid::new("pfc-budget").num_columns(5).striped(true).show(ui, |ui| {
                ui.strong("");
                for b in &solved {
                    ui.strong(format!("{} V", b.vac));
                    ui.strong("Share");
                }
                ui.end_row();
                for (g, title) in GROUPS {
                    if solved[0].items.iter().all(|i| i.group != g) {
                        continue;
                    }
                    ui.colored_label(group_colour(g), egui::RichText::new(title).strong());
                    for b in &solved {
                        ui.monospace(eng(b.group(g), "W"));
                        ui.monospace(format!("{:.1} %", 100.0 * b.group(g) / b.p_loss));
                    }
                    ui.end_row();
                    let n = solved[0].items.iter().filter(|i| i.group == g).count();
                    if n > 1 {
                        for (k, it) in solved[0].items.iter().filter(|i| i.group == g).enumerate() {
                            ui.label(format!("    {}", it.name));
                            for b in &solved {
                                let p = b.items.iter().filter(|i| i.group == g).nth(k).map_or(0.0, |i| i.p);
                                ui.monospace(eng(p, "W"));
                                ui.monospace("");
                            }
                            ui.end_row();
                        }
                    }
                }
                ui.strong("Total");
                for b in &solved {
                    ui.monospace(eng(b.p_loss, "W"));
                    ui.monospace("");
                }
                ui.end_row();
                ui.label("Line power");
                for b in &solved {
                    ui.monospace(eng(b.p_in, "W"));
                    ui.monospace("");
                }
                ui.end_row();
            });
            if feedback {
                ui.small(format!(
                    "The stage carries {} / {} besides the output and the diode and bridge drops (tabs 2-5 show the ideal stage).",
                    eng(solved[0].p_extra_used, "W"),
                    eng(solved[1].p_extra_used, "W")
                ));
            }
            ui.small("Not included: input filter and fuse, controller supply, PCB copper and connectors, snubbers, inrush (P7).");

            let ui = &mut cols[1];
            ui.strong("Temperatures, full load");
            egui::Grid::new("pfc-temps").num_columns(5).striped(true).show(ui, |ui| {
                for h in ["", "Loss", "Junction / part", "Case", "Limit"] {
                    ui.strong(h);
                }
                ui.end_row();
                let row = |ui: &mut egui::Ui, name: String, p: f64, t: Option<f64>, tc: Option<f64>, limit: Option<f64>| {
                    ui.label(name);
                    ui.monospace(eng(p, "W"));
                    match t {
                        Some(t) => {
                            let colour = if limit.is_some_and(|l| t > l) { egui::Color32::RED } else { ui.visuals().text_color() };
                            ui.colored_label(colour, egui::RichText::new(format!("{t:.0} °C")).monospace());
                        }
                        None => {
                            ui.colored_label(egui::Color32::RED, "runs away / no rating");
                        }
                    }
                    ui.monospace(tc.map_or("–".into(), |c| format!("{c:.0} °C")));
                    ui.monospace(limit.map_or("–".into(), |l| format!("{l:.0} °C")));
                    ui.end_row();
                };
                for b in &solved {
                    if let Some(c) = b.choke {
                        row(ui, format!("Inductor, {} V", b.vac), c.core + c.copper, c.t, None, c.t_max);
                    }
                    row(ui, format!("Boost FET, {} V", b.vac), b.p_fet, Some(b.tj_fet), b.tc_fet, Some(th.fet.tj_max));
                    row(ui, format!("Boost diode, {} V", b.vac), b.p_diode, Some(b.tj_diode), b.tc_diode, Some(th.rectifier(0).tj_max));
                }
            });
            ui.add_space(6.0);
            ui.strong("Thermal paths");
            match choke_ambient {
                Some(a) => {
                    ui.label(format!("Ambient {a:.0} °C (from tab 3)"));
                }
                None => {
                    egui::Grid::new("pfc-amb").show(ui, |ui| {
                        crate::number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                    });
                }
            }
            if th.rectifiers.is_empty() {
                th.rectifiers.push(th.rectifier(0));
            }
            egui::CollapsingHeader::new(format!("Boost FET: {}", th.fet.mount.name())).id_salt("pfc-path-fet").show(ui, |ui| Self::path_editor(ui, "pfc-fet", &mut th.fet));
            let path = &mut th.rectifiers[0];
            egui::CollapsingHeader::new(format!("Boost diode: {}", path.mount.name())).id_salt("pfc-path-diode").show(ui, |ui| Self::path_editor(ui, "pfc-diode", path));
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own (P6). The bridge has no thermal model.");
        });

        ui.separator();
        self.pfc_loss_sweep(ui, &caps);
        ui.separator();
        let problems = self.pfc_losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (line min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    /// Losses by group and efficiency against the line voltage, full load.
    fn pfc_loss_sweep(&self, ui: &mut egui::Ui, caps: &opd_core::pfc_capacitors::Build) {
        const N: usize = 13;
        let s = self.pfc_spec();
        let key = crate::memo::with_point(self.pfc_losses_key(caps), if self.feedback { 1.0 } else { 0.0 }, 0.0);
        let pts: Vec<(f64, Budget)> = self.memo.get("pfc_loss_sweep", key, || {
            let parts = Parts { choke: self.pfc_choke(), switching: &self.pfc_sw.build, capacitors: caps, thermal: &self.thermal, vmin_holdup: self.pfc.req.vmin_holdup, sense: self.pfc_ctl_build().rs };
            (0..N)
                .map(|i| s.vac_min + (s.vac_max - s.vac_min) * i as f64 / (N - 1) as f64)
                .map(|v| (v, if self.feedback { pb::solve(&s, self.pfc.l, &parts, v).0 } else { pb::budget_with(&s, self.pfc.l, &parts, v) }))
                .collect()
        });
        let text = ui.visuals().text_color();
        let mark = self.pfc.view_vac.clamp(s.vac_min, s.vac_max);
        ui.strong("Losses and efficiency against the line voltage, full load");
        ui.columns(2, |cols| {
            let link = egui::Id::unique("pfc-bud");
            cols[0].label("Losses");
            plot_frame("pfc-bud-loss", link, 180.0, "Vac (V)", "P (W)").legend(egui_plot::Legend::default().position(egui_plot::Corner::RightTop)).show(&mut cols[0], |p| {
                p.line(Line::new("Total", pts.iter().map(|(x, b)| [*x, b.p_loss]).collect::<Vec<_>>()).color(text).width(2.0).allow_band(false));
                for (g, title) in GROUPS {
                    let v: Vec<[f64; 2]> = pts.iter().map(|(x, b)| [*x, b.group(g)]).collect();
                    p.line(Line::new(title, v).color(group_colour(g)).width(1.5).allow_band(false));
                }
                p.vline(VLine::new("Tab 2 / 3 line voltage", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            });
            cols[1].label("Efficiency");
            plot_frame_auto("pfc-bud-eff", link, 180.0, "Vac (V)", "η (%)").show(&mut cols[1], |p| {
                let v: Vec<[f64; 2]> = pts.iter().map(|(x, b)| [*x, b.efficiency * 100.0]).collect();
                p.line(Line::new("Efficiency", v).color(egui::Color32::from_rgb(60, 150, 90)).width(2.0).allow_band(false));
                p.vline(VLine::new("Tab 2 / 3 line voltage", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// The tab draws headless for a new project (no inductor yet), reports a budget for both line ends, and the
    /// checks run.
    #[test]
    fn tab_draws() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.pfc_losses_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        let p = app.pfc_losses_problems();
        assert!(p.iter().all(|t| !t.contains("settle")), "{p:?}");
    }
}
