// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 for the non-isolated topologies (slice 2): the loss budget, efficiency and temperatures, with the losses
//! fed back into the stage (`opd_core::ni_budget`, `design/ni_losses.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::budget::Thermal;
use opd_core::flyback::ExtraPower;
use opd_core::inductor_part::Part;
use opd_core::magnetics as mag;
use opd_core::ni_budget::{self as nb, Budget, Choke, Group, Parts, Problem};
use opd_core::ni_capacitors as nc;
use opd_core::ni_switching as nsw;
use opd_core::nonisolated::Spec;
use opd_core::powder;
use opd_core::rectifier::Kind;
use opd_core::topology::{Family, Topology};

use crate::help::Help;
use crate::losses_tab::{share_cells, FEED_SETTLE};
use crate::{eng, number, plot_frame, plot_frame_auto, winding_colour, App};

/// The tab 3 choice, owned (for the feedback key).
#[derive(Debug, Clone, PartialEq)]
pub enum ChokeKey {
    None,
    Ferrite(mag::Build),
    Part(Part, f64),
    Powder(powder::Build),
}

/// Everything the fed-back losses depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct NiFeedKey {
    spec: Spec,
    l: f64,
    choke: ChokeKey,
    switching: nsw::Build,
    capacitors: nc::Build,
    thermal: Thermal,
    sense: f64,
}

/// The solved losses: exact at Vin min / max full load and at the sliders (the last point), a grid elsewhere.
#[derive(Debug, Clone)]
pub struct NiFeedback {
    key: NiFeedKey,
    pub table: ExtraPower,
}

const GROUPS: [(Group, &str); 6] = [
    (Group::Inductor, "Inductor"),
    (Group::Switch, "Main FET"),
    (Group::Rectifier, "Rectifier"),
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

pub fn problem_text(p: &Problem, topology: Topology) -> String {
    let rect = if topology == Topology::SyncBuck { "Low-side FET" } else { "Rectifier" };
    match p {
        Problem::FetTooHot { vin, tj, limit } => format!("Main FET junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::RectifierTooHot { vin, tj, limit } => format!("{rect} junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::InductorTooHot { vin, t, limit } => format!("Inductor {t:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::InductorRunaway { vin } => format!("Inductor has no thermal equilibrium at Vin {vin} V, full load (runaway)"),
        Problem::NoLossBalance { vin } => format!("The losses do not settle at Vin {vin} V, full load (the stage cannot carry them)"),
    }
}

impl App {
    /// The inductor of tab 3 as the budget sees it.
    pub(crate) fn ni_choke(&self) -> Choke<'_> {
        if self.ind_part.use_part {
            return self.ind_part.part.as_ref().map_or(Choke::None, |p| Choke::Part(p, self.ind_part.ambient));
        }
        if self.ind_powder.on {
            return self.ind_powder.build.as_ref().map_or(Choke::None, Choke::Powder);
        }
        self.ind.as_ref().map_or(Choke::None, |i| Choke::Ferrite(&i.build))
    }

    /// Fingerprint of everything the buck family's power-stage results (tabs 3-6) depend on, except the sliders
    /// (`memo.rs`): the requirements, the inductance, the tab 3 choice, the switch, banks, thermal paths, the sense
    /// resistor the budget counts and the fed-back losses without the sliders' own point. Tabs 7 and 8 add their own
    /// builds ([`App::ni_ctl_key`], [`App::ni_emi_key`]), so editing those leaves tabs 3-6 cached.
    pub(crate) fn ni_key(&self) -> u64 {
        // The forward family's output side carries the forward stage's fed-back losses (tab 6).
        let fed = if self.topology.family() == Family::Bridge { self.bridge_extra.as_ref().map(|f| &f.table) } else if self.topology.family() == Family::Forward { self.fwd_extra.as_ref().map(|f| &f.table) } else { self.ni_extra.as_ref().map(|f| &f.table) };
        let table = fed.filter(|_| self.feedback).map(crate::memo::table_key);
        crate::memo::fingerprint(&(
            self.topology,
            self.ni_spec_ideal(),
            self.out_l(),
            self.ni_choke_key(),
            &self.ni_sw.build,
            self.ni_caps_build(),
            &self.thermal,
            self.ni_sense(),
            table,
        ))
    }

    /// [`App::ni_key`] plus the tab 7 build.
    pub(crate) fn ni_ctl_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.ni_key(), &self.ni_ctl.build))
    }

    /// [`App::ni_key`] plus the tab 8 build.
    pub(crate) fn ni_emi_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.ni_key(), &self.ni_emi.build))
    }

    pub(crate) fn ni_choke_key(&self) -> ChokeKey {
        match self.ni_choke() {
            Choke::None => ChokeKey::None,
            Choke::Ferrite(b) => ChokeKey::Ferrite(b.clone()),
            Choke::Part(p, a) => ChokeKey::Part(p.clone(), a),
            Choke::Powder(b) => ChokeKey::Powder(b.clone()),
        }
    }

    pub(crate) fn ni_parts<'a>(&'a self, caps: &'a nc::Build) -> Parts<'a> {
        Parts { choke: self.ni_choke(), switching: &self.ni_sw.build, capacitors: caps, thermal: &self.thermal, sense: self.ni_sense() }
    }

    /// The inductance the stage runs at with the tab 3 choice: as built (ferrite), the chord over the swing at Vin
    /// min, full load (part, powder; L6), else tab 2's. Tabs 4 and 5 use it too.
    pub(crate) fn ni_l_eff(&self) -> f64 {
        self.memo.get("ni_l_eff", self.ni_key(), || self.ni_l_eff_now())
    }

    fn ni_l_eff_now(&self) -> f64 {
        let s = self.ni_spec();
        let caps = self.ni_caps_build();
        let parts = self.ni_parts(&caps);
        let amb = nb::ambient(&parts);
        let p_x = s.extra.as_ref().map_or(0.0, |e| e.at(s.vin_min, 1.0));
        let l = self.out_l();
        parts.choke.at(&Spec { extra: None, ..s.clone() }, l, s.vin_min, 1.0, p_x, amb).1.map_or(l, |c| c.l)
    }

    pub(crate) fn ni_budget_at(&self, vin: f64, load: f64) -> Budget {
        let caps = self.ni_caps_build();
        nb::budget(&self.ni_spec(), self.ni.l, &self.ni_parts(&caps), vin, load)
    }

    pub(crate) fn ni_feed_key(&self) -> Option<NiFeedKey> {
        if !self.feedback || !self.ind_ready() {
            return None;
        }
        Some(NiFeedKey {
            spec: self.ni_spec_ideal(),
            l: self.ni.l,
            choke: self.ni_choke_key(),
            switching: self.ni_sw.build.clone(),
            capacitors: self.ni_caps_build(),
            thermal: self.thermal.clone(),
            sense: self.ni_sense(),
        })
    }

    /// Solve the fed-back losses again once the inputs have been still for `FEED_SETTLE` (as the flyback's tab 6);
    /// the sliders' point follows at once. Called every frame for the non-isolated topologies.
    pub(crate) fn ni_refresh_feedback_settled(&mut self, ctx: &egui::Context) -> bool {
        let Some(key) = self.ni_feed_key() else { return false };
        if let Some(f) = &self.ni_extra {
            if f.key != key {
                let now = std::time::Instant::now();
                let since = match &self.ni_feed_wait {
                    Some((k, t)) if *k == key => now - *t,
                    _ => {
                        self.ni_feed_wait = Some((key.clone(), now));
                        std::time::Duration::ZERO
                    }
                };
                if since < FEED_SETTLE {
                    ctx.request_repaint_after(FEED_SETTLE - since);
                    return false;
                }
            }
        }
        self.ni_feed_wait = None;
        self.ni_refresh_feedback(key)
    }

    pub(crate) fn ni_refresh_feedback(&mut self, key: NiFeedKey) -> bool {
        let slider = (self.vin, self.load);
        let caps = key.capacitors.clone();
        let parts = self.ni_parts(&caps);
        let solve = |p: (f64, f64)| {
            let (b, _) = nb::solve(&key.spec, key.l, &parts, p.0, p.1);
            if nb::balanced(&b) { (b.p_extra_used, b.p_input_needed) } else { (0.0, 0.0) }
        };
        match &self.ni_extra {
            Some(f) if f.key == key => {
                if f.table.points.last().map(|q| (q[0], q[1])) == Some(slider) {
                    return false;
                }
                let q = solve(slider);
                if let Some(f) = &mut self.ni_extra {
                    f.table.set_last(slider.0, slider.1, q.0, q.1);
                }
                true
            }
            _ => {
                let points = [(key.spec.vin_min, 1.0), (key.spec.vin_max, 1.0), slider];
                let table = nb::extra_power(&key.spec, key.l, &parts, &points);
                self.ni_extra = Some(NiFeedback { key, table });
                true
            }
        }
    }

    pub(crate) fn ni_losses_problems(&self) -> Vec<String> {
        self.memo.get("ni_losses_problems", self.ni_key(), || self.ni_losses_problems_now())
    }

    fn ni_losses_problems_now(&self) -> Vec<String> {
        if !self.ind_ready() {
            return Vec::new();
        }
        let caps = self.ni_caps_build();
        nb::check(&self.ni_spec(), self.ni.l, &self.ni_parts(&caps)).iter().map(|p| problem_text(p, self.topology)).collect()
    }

    pub(crate) fn ni_losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: losses and efficiency", self.topology.name()));
        if !self.ind_ready() {
            ui.label("Complete the requirements (tab 1) for this topology first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let b = self.ni_budget_at(vin, load);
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
                "The stage also carries the losses (all except the ideal rectifier drop already in it, the input capacitors \
                 and the gate drives): every tab then uses the longer duty and larger currents. Off: one pass on the ideal stage.",
            );
            if self.feedback {
                if b.p_extra_used >= 0.0 {
                    ui.small(format!(
                        "Besides the outputs and the tab 1 Vf drop ({}), the stage carries {} of the other losses (an equivalent drop of {} on the inductor path, duty {:.2} %).",
                        eng(b.point.p_rectifier, "W"),
                        eng(b.p_extra_used, "W"),
                        eng(b.point.v_x, "V"),
                        b.point.duty * 100.0
                    ));
                } else {
                    // A synchronous rectifier loses less than the Vf drop the stage is built with: say what that means, not a negative loss.
                    ui.small(format!(
                        "The stage assumes the tab 1 Vf drop ({}); the rectifier really loses {}. So it carries {} less than the other losses (an equivalent drop of {}, duty {:.2} %). The losses and efficiency above are the real ones; set Vf on tab 1 near the synchronous FET's drop to bring the stage closer.",
                        eng(b.point.p_rectifier, "W"),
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
        if matches!(self.ni_choke(), Choke::None) {
            ui.colored_label(egui::Color32::RED, "No inductor on tab 3 yet: its losses are left out.");
        }
        ui.add_space(4.0);

        let topology = self.topology;
        let sync = self.ni_sw.build.kind(topology) == Kind::Sync;
        let choke_ambient = self.ni_choke().ambient();
        let th = &mut self.thermal;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Losses at Vin {vin} V, {:.0} % load", load * 100.0));
            egui::Grid::new("ni-budget").num_columns(4).striped(true).show(ui, |ui| {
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
            ui.small("Not included: input filter, controller supply, PCB copper and connectors, snubbers (L9).");

            let ui = &mut cols[1];
            ui.strong("Temperatures");
            egui::Grid::new("ni-temps").num_columns(5).striped(true).show(ui, |ui| {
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
                            ui.colored_label(egui::Color32::RED, "runs away / no rating");
                        }
                    }
                    ui.monospace(tc.map_or("–".into(), |c| format!("{c:.0} °C")));
                    ui.monospace(limit.map_or("–".into(), |l| format!("{l:.0} °C")));
                    ui.end_row();
                };
                if let Some(c) = b.choke {
                    row(ui, "Inductor (tab 3 model)", c.core + c.copper, c.t, None, c.t_max);
                }
                row(ui, "Main FET", b.p_fet, Some(b.tj_fet), b.tc_fet, Some(th.fet.tj_max));
                let rect = if topology == Topology::SyncBuck { "Low-side FET" } else if sync { "Synchronous FET" } else { "Diode" };
                row(ui, rect, b.rect.device(), Some(b.tj_rect), b.tc_rect, Some(th.rectifier(0).tj_max));
            });
            ui.add_space(6.0);
            ui.strong("Thermal paths");
            match choke_ambient {
                Some(a) => {
                    ui.label(format!("Ambient {a:.0} °C (from tab 3)"));
                }
                None => {
                    egui::Grid::new("ni-amb").show(ui, |ui| {
                        number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                    });
                }
            }
            if th.rectifiers.is_empty() {
                th.rectifiers.push(th.rectifier(0));
            }
            egui::CollapsingHeader::new(format!("Main FET: {}", th.fet.mount.name())).id_salt("ni-path-fet").show(ui, |ui| Self::path_editor(ui, "ni-fet", &mut th.fet));
            let path = &mut th.rectifiers[0];
            egui::CollapsingHeader::new(format!("{rect_title}: {}", path.mount.name(), rect_title = if sync { "Synchronous FET" } else { "Diode" }))
                .id_salt("ni-path-rect")
                .show(ui, |ui| Self::path_editor(ui, "ni-rect", path));
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own (L7).");
        });

        ui.separator();
        self.ni_loss_sweeps(ui);
        ui.separator();
        let problems = self.ni_losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    /// Losses by group and efficiency against Vin (at the slider's load) and against load (at the slider's Vin).
    fn ni_loss_sweeps(&self, ui: &mut egui::Ui) {
        const N: usize = 31;
        let (vin, load) = (self.vin, self.load);
        let s = self.ni_spec();
        let caps = self.ni_caps_build();
        let parts = self.ni_parts(&caps);
        let at = |v: f64, x: f64| nb::budget(&s, self.ni.l, &parts, v, x);
        let (by_vin, by_load): (Vec<(f64, Budget)>, Vec<(f64, Budget)>) = self.memo.get("ni_loss_sweeps", crate::memo::with_point(self.ni_key(), vin, load), || {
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
            let (ui, link) = (&mut cols[0], egui::Id::unique("ni-bud-vin"));
            ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
            plot_frame("ni-bud-loss-vin", link, 180.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
            plot_frame_auto("ni-bud-eff-vin", link, 140.0, "Vin (V)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_vin, vin));
            let (ui, link) = (&mut cols[1], egui::Id::unique("ni-bud-load"));
            ui.label(format!("Against load, at Vin {vin} V"));
            plot_frame("ni-bud-loss-load", link, 180.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
            plot_frame_auto("ni-bud-eff-load", link, 140.0, "Load (%)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_load, load * 100.0));
        });
        ui.small("Below about 10 % load the grid of fed-back losses is coarse (interpolated between solved points; L4).");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buck project: the feedback solves, every tab's stage then carries the losses it finds at the corners, and
    /// a slider move re-solves only its point.
    #[test]
    fn feedback_for_a_buck() {
        let mut app = App::new(None);
        app.topology = Topology::Buck;
        app.spec.vin_min = 18.0;
        app.spec.vin_max = 36.0;
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 4.0;
        app.spec.main = 0;
        app.feedback = true;
        app.sync_ni();
        let key = app.ni_feed_key().expect("ready");
        app.ni_refresh_feedback(key);
        let s = app.ni_spec();
        assert!(s.extra.is_some());
        for vin in [s.vin_min, s.vin_max] {
            let b = app.ni_budget_at(vin, 1.0);
            assert!(nb::balanced(&b), "{vin}: carries {} needs {}", b.p_extra_used, b.p_extra_needed);
            assert!(b.p_extra_used > 0.0 && b.efficiency > 0.8 && b.efficiency < 1.0, "{b:?}");
        }
        let n = app.ni_extra.as_ref().unwrap().table.points.len();
        app.vin = 30.0;
        let key = app.ni_feed_key().unwrap();
        app.ni_refresh_feedback(key);
        let t = &app.ni_extra.as_ref().unwrap().table;
        assert_eq!(t.points.len(), n);
        assert_eq!(t.points.last().unwrap()[0], 30.0);
        assert!(nb::balanced(&app.ni_budget_at(30.0, app.load)));
    }
}
