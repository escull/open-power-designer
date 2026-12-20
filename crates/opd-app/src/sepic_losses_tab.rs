// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 for the SEPIC (slice 6): the loss budget, efficiency and temperatures, with the losses fed back into the stage
//! (`opd_core::sepic_budget`, `design/sepic_losses.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::budget::Thermal;
use opd_core::flyback::ExtraPower;
use opd_core::magnetics as mag;
use opd_core::ni_budget::Group;
use opd_core::ni_switching as nsw;
use opd_core::sepic::{Parts as Stage, Spec};
use opd_core::sepic_budget::{self as sb, Budget, Parts, Problem};
use opd_core::sepic_capacitors as sc;

use crate::help::Help;
use crate::losses_tab::{share_cells, FEED_SETTLE};
use crate::{eng, number, plot_frame, plot_frame_auto, winding_colour, App};

/// Everything the fed-back losses depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct SepicFeedKey {
    spec: Spec,
    stage: Stage,
    inductors: Vec<mag::Build>,
    switching: nsw::Build,
    capacitors: sc::Build,
    thermal: Thermal,
    sense: f64,
}

/// The solved losses: exact at Vin min / max full load and at the sliders (the last point), a grid elsewhere.
#[derive(Debug, Clone)]
pub struct SepicFeedback {
    key: SepicFeedKey,
    pub table: ExtraPower,
}

const GROUPS: [(Group, &str); 6] = [
    (Group::Inductor, "Inductors"),
    (Group::Switch, "Main FET"),
    (Group::Rectifier, "Diode"),
    (Group::Capacitors, "Capacitors (ESR)"),
    (Group::Driver, "Gate drive"),
    (Group::Sense, "Current sense"),
];

fn group_colour(g: Group) -> egui::Color32 {
    match g {
        Group::Inductor => winding_colour(0),
        Group::Switch => winding_colour(1),
        Group::Rectifier => winding_colour(2),
        Group::Driver => winding_colour(3),
        Group::Capacitors => winding_colour(5),
        Group::Sense => winding_colour(6),
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::FetTooHot { vin, tj, limit } => format!("Main FET junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::DiodeTooHot { vin, tj, limit } => format!("Diode junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::InductorTooHot { name, vin, t, limit } => format!("{name} {t:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::InductorRunaway { name, vin } => format!("{name} has no thermal equilibrium at Vin {vin} V, full load (runaway)"),
        Problem::NoLossBalance { vin } => format!("The losses do not settle at Vin {vin} V, full load (the stage cannot carry them)"),
    }
}

impl App {
    /// The tab 3 designs the budget sees (none until they exist).
    pub(crate) fn sepic_inductor_builds(&self) -> Vec<&mag::Build> {
        if self.sepic_ind_started() { self.sepic_ind.iter().map(|i| &i.build).collect() } else { Vec::new() }
    }

    pub(crate) fn sepic_parts<'a>(&'a self, builds: &'a [&'a mag::Build], stage: &'a Stage, caps: &'a sc::Build) -> Parts<'a> {
        Parts { stage, inductors: builds, switching: &self.sepic_sw.build, capacitors: caps, thermal: &self.thermal, sense: self.sepic_sense() }
    }

    /// The stage parts tabs 4 and 5 run at: the inductances as built (tab 3) and tab 2's C1.
    pub(crate) fn sepic_run_parts(&self) -> Stage {
        let (stage, caps, builds) = (self.sepic.parts(), self.sepic_caps_build(), self.sepic_inductor_builds());
        Stage { c1: stage.c1, ..self.sepic_parts(&builds, &stage, &caps).built() }
    }

    /// Fingerprint of everything tabs 3-6 depend on except the sliders (`memo.rs`).
    pub(crate) fn sepic_key(&self) -> u64 {
        let table = self.sepic_extra.as_ref().filter(|_| self.feedback).map(|f| crate::memo::table_key(&f.table));
        crate::memo::fingerprint(&(self.sepic_spec_ideal(), self.sepic.parts(), self.sepic_inductor_builds(), &self.sepic_sw.build, self.sepic_caps_build(), &self.thermal, self.sepic_sense(), table))
    }

    pub(crate) fn sepic_budget_at(&self, vin: f64, load: f64) -> Budget {
        let (stage, caps, builds) = (self.sepic.parts(), self.sepic_caps_build(), self.sepic_inductor_builds());
        sb::budget(&self.sepic_spec(), &self.sepic_parts(&builds, &stage, &caps), vin, load)
    }

    pub(crate) fn sepic_feed_key(&self) -> Option<SepicFeedKey> {
        if !self.feedback || !self.sepic_ind_ready() {
            return None;
        }
        Some(SepicFeedKey {
            spec: self.sepic_spec_ideal(),
            stage: self.sepic.parts(),
            inductors: self.sepic_inductor_builds().into_iter().cloned().collect(),
            switching: self.sepic_sw.build.clone(),
            capacitors: self.sepic_caps_build(),
            thermal: self.thermal.clone(),
            sense: self.sepic_sense(),
        })
    }

    /// Solve the fed-back losses again once the inputs have been still for `FEED_SETTLE`; the sliders' point follows at once.
    /// Called every frame for the SEPIC.
    pub(crate) fn sepic_refresh_feedback_settled(&mut self, ctx: &egui::Context) -> bool {
        let Some(key) = self.sepic_feed_key() else { return false };
        if let Some(f) = &self.sepic_extra {
            if f.key != key {
                let now = std::time::Instant::now();
                let since = match &self.sepic_feed_wait {
                    Some((k, t)) if *k == key => now - *t,
                    _ => {
                        self.sepic_feed_wait = Some((key.clone(), now));
                        std::time::Duration::ZERO
                    }
                };
                if since < FEED_SETTLE {
                    ctx.request_repaint_after(FEED_SETTLE - since);
                    return false;
                }
            }
        }
        self.sepic_feed_wait = None;
        self.sepic_refresh_feedback(key)
    }

    pub(crate) fn sepic_refresh_feedback(&mut self, key: SepicFeedKey) -> bool {
        let slider = (self.vin, self.load);
        let builds: Vec<&mag::Build> = key.inductors.iter().collect();
        let parts = Parts { sense: key.sense, ..self.sepic_parts(&builds, &key.stage, &key.capacitors) };
        let solve = |p: (f64, f64)| {
            let (b, _) = sb::solve(&key.spec, &parts, p.0, p.1);
            if sb::balanced(&b) { (b.p_extra_used, b.p_input_needed) } else { (0.0, 0.0) }
        };
        match &self.sepic_extra {
            Some(f) if f.key == key => {
                if f.table.points.last().map(|q| (q[0], q[1])) == Some(slider) {
                    return false;
                }
                let q = solve(slider);
                if let Some(f) = &mut self.sepic_extra {
                    f.table.set_last(slider.0, slider.1, q.0, q.1);
                }
                true
            }
            _ => {
                let points = [(key.spec.vin_min, 1.0), (key.spec.vin_max, 1.0), slider];
                let table = sb::extra_power(&key.spec, &parts, &points);
                self.sepic_extra = Some(SepicFeedback { key, table });
                true
            }
        }
    }

    pub(crate) fn sepic_losses_problems(&self) -> Vec<String> {
        self.memo.get("sepic_losses_problems", self.sepic_key(), || self.sepic_losses_problems_now())
    }

    fn sepic_losses_problems_now(&self) -> Vec<String> {
        if !self.sepic_ind_ready() {
            return Vec::new();
        }
        let (stage, caps, builds) = (self.sepic.parts(), self.sepic_caps_build(), self.sepic_inductor_builds());
        sb::check(&self.sepic_spec(), &self.sepic_parts(&builds, &stage, &caps)).iter().map(problem_text).collect()
    }

    pub(crate) fn sepic_losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: losses and efficiency", self.topology.name()));
        if !self.sepic_ind_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let b = self.sepic_budget_at(vin, load);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("Efficiency {:.1} %", b.efficiency * 100.0)).heading());
            ui.separator();
            ui.label(format!("P out {}", eng(b.p_out, "W")));
            ui.separator();
            ui.label(format!("Losses {}", eng(b.p_loss, "W")));
            ui.separator();
            ui.label(format!("P in {}", eng(b.p_out + b.p_loss, "W")));
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.feedback, "Feed the losses back into the stage").help(
                "The stage also carries the losses (all except the ideal diode drop already in it, what is only drawn from the source — \
                 inductor core, C_oss, diode recovery, capacitor ESR — and the gate drive): every tab then uses the longer duty and larger currents. \
                 Off: one pass on the ideal stage.",
            );
            if self.feedback {
                if b.p_extra_used >= 0.0 {
                    ui.small(format!(
                        "Besides the output and the tab 1 diode drop ({}), the stage carries {} of the other losses (an equivalent drop of {} in the output path, duty {:.2} %).",
                        eng(b.point.p_diode, "W"),
                        eng(b.p_extra_used, "W"),
                        eng(b.point.v_x, "V"),
                        b.point.duty * 100.0
                    ));
                } else {
                    ui.small(format!(
                        "The stage assumes the tab 1 diode drop ({}); the rectifier really loses {}. So it carries {} less than the other losses (an equivalent drop of {}, duty {:.2} %). The losses and efficiency above are the real ones; set Vf on tab 1 near the synchronous FET's drop to bring the stage closer.",
                        eng(b.point.p_diode, "W"),
                        eng(b.group(Group::Rectifier), "W"),
                        eng(-b.p_extra_used, "W"),
                        eng(b.point.v_x, "V"),
                        b.point.duty * 100.0
                    ));
                }
            } else {
                ui.small("One pass: the losses are added to the output power, not fed back into the stage.");
            }
        });
        if self.sepic_inductor_builds().is_empty() {
            ui.colored_label(egui::Color32::RED, "No inductors on tab 3 yet: their losses are left out.");
        }
        ui.add_space(4.0);

        let ambient_from_inductor = self.sepic_ind_started();
        let th = &mut self.thermal;
        let amb = b.ambient;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Losses at Vin {vin} V, {:.0} % load", load * 100.0));
            egui::Grid::new("sepic-budget").num_columns(4).striped(true).show(ui, |ui| {
                for h in ["", "Loss", "Share", ""] {
                    ui.strong(h);
                }
                ui.end_row();
                for (g, title) in GROUPS {
                    let items: Vec<_> = b.items.iter().filter(|i| i.group == g).collect();
                    if items.is_empty() {
                        continue;
                    }
                    let total = b.group(g);
                    ui.colored_label(group_colour(g), egui::RichText::new(title).strong());
                    ui.monospace(eng(total, "W"));
                    share_cells(ui, total, b.p_loss, group_colour(g));
                    ui.end_row();
                    if items.len() > 1 {
                        for i in items {
                            ui.label(format!("    {}", i.name));
                            ui.monospace(eng(i.p, "W"));
                            share_cells(ui, i.p, b.p_loss, group_colour(g).gamma_multiply(0.5));
                            ui.end_row();
                        }
                    }
                }
                ui.strong("Total");
                ui.monospace(eng(b.p_loss, "W"));
                ui.end_row();
            });
            ui.small("Not included: input filter, controller supply, PCB copper and connectors, snubbers, the leakage inductance's loss in a coupled inductor.");

            let ui = &mut cols[1];
            ui.strong("Temperatures");
            egui::Grid::new("sepic-temps").num_columns(5).striped(true).show(ui, |ui| {
                for h in ["", "Loss", "Junction / part", "Case", "Limit"] {
                    ui.strong(h);
                }
                ui.end_row();
                let row = |ui: &mut egui::Ui, name: &str, p: f64, t: Option<f64>, tc: Option<f64>, limit: Option<f64>| {
                    ui.label(name);
                    ui.monospace(eng(p, "W"));
                    match t {
                        Some(t) => {
                            let colour = if limit.is_some_and(|l| t > l) { egui::Color32::RED } else { ui.visuals().text_color() };
                            ui.colored_label(colour, egui::RichText::new(format!("{t:.0} °C")).monospace());
                        }
                        None => {
                            ui.colored_label(egui::Color32::RED, "runs away");
                        }
                    }
                    ui.monospace(tc.map_or("–".into(), |c| format!("{c:.0} °C")));
                    ui.monospace(limit.map_or("–".into(), |l| format!("{l:.0} °C")));
                    ui.end_row();
                };
                for c in &b.inductors {
                    row(ui, &format!("{} (tab 3 model)", c.name), c.core + c.copper, c.t, None, Some(c.t_max));
                }
                row(ui, "Main FET", b.p_fet, Some(b.tj_fet), b.tc_fet, Some(th.fet.tj_max));
                row(ui, "Diode", b.diode.device(), Some(b.tj_diode), b.tc_diode, Some(th.rectifier(0).tj_max));
            });
            ui.add_space(6.0);
            ui.strong("Thermal paths");
            if ambient_from_inductor {
                ui.label(format!("Ambient {amb:.0} °C (from tab 3)"));
            } else {
                egui::Grid::new("sepic-amb").show(ui, |ui| {
                    number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                });
            }
            if th.rectifiers.is_empty() {
                th.rectifiers.push(th.rectifier(0));
            }
            egui::CollapsingHeader::new(format!("Main FET: {}", th.fet.mount.name())).id_salt("sepic-path-fet").show(ui, |ui| App::path_editor(ui, "sepic-fet", &mut th.fet));
            let path = &mut th.rectifiers[0];
            egui::CollapsingHeader::new(format!("Diode: {}", path.mount.name())).id_salt("sepic-path-rect").show(ui, |ui| App::path_editor(ui, "sepic-rect", path));
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own.");
        });

        ui.separator();
        self.sepic_loss_sweeps(ui);
        ui.separator();
        let problems = self.sepic_losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    /// Losses by group and efficiency against Vin (at the slider's load) and against load (at the slider's Vin).
    fn sepic_loss_sweeps(&self, ui: &mut egui::Ui) {
        const N: usize = 31;
        let (vin, load) = (self.vin, self.load);
        let s = self.sepic_spec();
        let (stage, caps, builds) = (self.sepic.parts(), self.sepic_caps_build(), self.sepic_inductor_builds());
        let parts = self.sepic_parts(&builds, &stage, &caps);
        let at = |v: f64, x: f64| sb::budget(&s, &parts, v, x);
        let (by_vin, by_load): (Vec<(f64, Budget)>, Vec<(f64, Budget)>) = self.memo.get("sepic_loss_sweeps", crate::memo::with_point(self.sepic_key(), vin, load), || {
            let by_vin = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
            let by_load = (0..N).map(|i| 0.02 + 0.98 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).collect();
            (by_vin, by_load)
        });
        let text = ui.visuals().text_color();
        let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, Budget)], mark: f64| {
            p.line(Line::new("Total", pts.iter().map(|(x, b)| [*x, b.p_loss]).collect::<Vec<_>>()).color(text).width(2.0).allow_band(false));
            for (g, title) in GROUPS {
                let v: Vec<[f64; 2]> = pts.iter().map(|(x, b)| [*x, b.group(g)]).collect();
                p.line(Line::new(title, v).color(group_colour(g)).width(1.5).allow_band(false));
            }
            p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        };
        let eff = |p: &mut egui_plot::PlotUi, pts: &[(f64, Budget)], mark: f64| {
            let v: Vec<[f64; 2]> = pts.iter().map(|(x, b)| [*x, b.efficiency * 100.0]).collect();
            p.line(Line::new("Efficiency", v).color(egui::Color32::from_rgb(60, 150, 90)).width(2.0).allow_band(false));
            p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        };
        let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
        ui.strong("Losses and efficiency against Vin and load");
        ui.columns(2, |cols| {
            let (ui, link) = (&mut cols[0], egui::Id::unique("sepic-bud-vin"));
            ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
            plot_frame("sepic-bud-loss-vin", link, 180.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
            plot_frame_auto("sepic-bud-eff-vin", link, 140.0, "Vin (V)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_vin, vin));
            let (ui, link) = (&mut cols[1], egui::Id::unique("sepic-bud-load"));
            ui.label(format!("Against load, at Vin {vin} V"));
            plot_frame("sepic-bud-loss-load", link, 180.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
            plot_frame_auto("sepic-bud-eff-load", link, 140.0, "Load (%)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_load, load * 100.0));
        });
        ui.small("Below about 10 % load the grid of fed-back losses is coarse (interpolated between solved points).");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// A SEPIC project: the feedback solves, the stage then carries the losses it finds at the corners, and a slider move re-solves only its point.
    #[test]
    fn feedback_for_a_sepic() {
        for coupled in [false, true] {
            let mut app = App::new(None);
            app.topology = Topology::Sepic;
            app.sepic.coupled = coupled;
            app.spec.vin_min = 6.0;
            app.spec.vin_max = 15.0;
            app.spec.outputs.truncate(1);
            app.spec.outputs[0].vout = 12.0;
            app.spec.outputs[0].iout = 1.5;
            app.spec.main = 0;
            app.feedback = true;
            app.sync_sepic();
            let key = app.sepic_feed_key().expect("ready");
            app.sepic_refresh_feedback(key);
            let s = app.sepic_spec();
            assert!(s.extra.is_some());
            for vin in [s.vin_min, s.vin_max] {
                let b = app.sepic_budget_at(vin, 1.0);
                assert!(sb::balanced(&b), "{vin}: carries {} needs {}", b.p_extra_used, b.p_extra_needed);
                assert!(b.p_extra_used > 0.0 && b.efficiency > 0.7 && b.efficiency < 1.0, "{b:?}");
            }
            let n = app.sepic_extra.as_ref().unwrap().table.points.len();
            app.vin = 10.0;
            let key = app.sepic_feed_key().unwrap();
            app.sepic_refresh_feedback(key);
            let t = &app.sepic_extra.as_ref().unwrap().table;
            assert_eq!(t.points.len(), n);
            assert_eq!(t.points.last().unwrap()[0], 10.0);
            assert!(sb::balanced(&app.sepic_budget_at(10.0, app.load)));
        }
    }

    /// Tab 6 draws with and without inductors designed, and the suggestions do not move with the fed-back losses.
    #[test]
    fn tab_6_draws() {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.outputs[0].vout = 12.0;
        app.feedback = true;
        let ideal = app.sepic_suggest();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.sync_sepic();
                app.sync_sepic_ind();
                let _ = app.sepic_refresh_feedback_settled(ui.ctx());
                egui::CentralPanel::default().show(ui, |ui| app.sepic_losses_tab(ui));
            });
            out.textures_delta.clear();
        }
        assert!(app.sepic_extra.is_some());
        assert_eq!(app.sepic_suggest(), ideal, "the suggestions come from the ideal stage");
        // The suggested C1 has margin for the losses fed back: no C1 problem on the start design.
        assert!(!app.sepic_caps_problems().iter().any(|p| p.starts_with("C1")), "{:?}", app.sepic_caps_problems());
    }
}
