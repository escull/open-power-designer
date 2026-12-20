// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 for the bridge family (slice 5): the loss budget, efficiency and temperatures, with the losses fed back into the stage
//! (`opd_core::bridge_budget`, `design/bridge_losses.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::bridge::{Spec, Variant};
use opd_core::bridge_budget::{self as bb, Budget, Device, Group, Parts, Problem};
use opd_core::bridge_capacitors as bc;
use opd_core::bridge_switching as bsw;
use opd_core::budget::Thermal;
use opd_core::flyback::ExtraPower;
use opd_core::magnetics as mag;
use opd_core::ni_budget::Choke;
use opd_core::rectifier::Kind;

use crate::help::Help;
use crate::losses_tab::{share_cells, FEED_SETTLE};
use crate::ni_losses_tab::ChokeKey;
use crate::{eng, number, plot_frame, plot_frame_auto, winding_colour, App};

/// Everything the fed-back losses depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeFeedKey {
    spec: Spec,
    l: f64,
    transformer: Option<mag::Build>,
    choke: ChokeKey,
    switching: bsw::Build,
    capacitors: bc::Build,
    thermal: Thermal,
    sense: f64,
}

/// The solved losses: exact at Vin min / max full load and at the sliders (the last point), a grid elsewhere.
#[derive(Debug, Clone)]
pub struct BridgeFeedback {
    key: BridgeFeedKey,
    pub table: ExtraPower,
}

const GROUPS: [(Group, &str); 8] = [
    (Group::Transformer, "Transformer"),
    (Group::Inductor, "Output inductor(s)"),
    (Group::Switch, "Main FETs"),
    (Group::Clamp, "Leakage clamp"),
    (Group::Rectifier, "Rectifiers"),
    (Group::Capacitors, "Capacitors (ESR)"),
    (Group::Driver, "Gate drive"),
    (Group::Sense, "Current sense"),
];

fn group_colour(g: Group) -> egui::Color32 {
    match g {
        Group::Transformer => winding_colour(4),
        Group::Inductor => winding_colour(0),
        Group::Switch => winding_colour(1),
        Group::Clamp => winding_colour(6),
        Group::Rectifier => winding_colour(2),
        Group::Driver => winding_colour(3),
        Group::Capacitors => winding_colour(5),
        Group::Sense => winding_colour(7),
    }
}

/// The device's name on this stage, with the rectifier kind of tab 4.
pub(crate) fn device_name(d: Device, s: &Spec, sw: &bsw::Build) -> String {
    let kind = if sw.rectifier.kind == Kind::Sync { "synchronous FET" } else { "diode" };
    match d {
        Device::MainFet => format!("Main FET (each of {})", bsw::switch_count(s.variant)),
        Device::Rectifier => format!("Rectifier {kind} (each of {})", s.secondary.diodes()),
    }
}

pub fn problem_text(p: &Problem, s: &Spec, sw: &bsw::Build) -> String {
    match p {
        Problem::TooHot { device, vin, tj, limit } => {
            format!("{} junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)", device_name(*device, s, sw))
        }
        Problem::TransformerTooHot { vin, t, limit } => format!("Transformer {t:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::TransformerRunaway { vin } => format!("Transformer has no thermal equilibrium at Vin {vin} V, full load (runaway)"),
        Problem::InductorTooHot { vin, t, limit } => format!("Output inductor {t:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::InductorRunaway { vin } => format!("Output inductor has no thermal equilibrium at Vin {vin} V, full load (runaway)"),
        Problem::NoLossBalance { vin } => format!("The losses do not settle at Vin {vin} V, full load (the stage cannot carry them)"),
    }
}

impl App {
    /// The fed-back losses of tab 6 (when on), indexed by the converter's input.
    pub(crate) fn bridge_extra_table(&self) -> Option<ExtraPower> {
        self.bridge_extra.as_ref().filter(|_| self.feedback).map(|f| f.table.clone())
    }

    /// The stage as built (tab 3, tab 5's mid capacitor) carrying the fed-back losses: tabs 3-6 work on it.
    pub(crate) fn bridge_fed(&self) -> Spec {
        Spec { extra: self.bridge_extra_table(), ..self.bridge_built() }
    }

    /// The tab 2 design carrying the fed-back losses (tab 2's operating point and checks).
    pub(crate) fn bridge_spec_fed(&self) -> Spec {
        Spec { extra: self.bridge_extra_table(), ..self.bridge_spec() }
    }

    pub(crate) fn bridge_parts<'a>(&'a self, caps: &'a bc::Build) -> Parts<'a> {
        Parts { transformer: self.bridge_transformer(), choke: self.ni_choke(), switching: &self.bridge_sw.build, capacitors: caps, thermal: &self.thermal, sense: self.bridge_sense() }
    }

    pub(crate) fn bridge_budget_at(&self, vin: f64, load: f64) -> Budget {
        let caps = self.bridge_caps_build();
        bb::budget(&self.bridge_fed(), self.out_l(), &self.bridge_parts(&caps), vin, load)
    }

    pub(crate) fn bridge_feed_key(&self) -> Option<BridgeFeedKey> {
        if !self.feedback || !self.bridge_xf_ready() {
            return None;
        }
        Some(BridgeFeedKey {
            spec: self.bridge_built(),
            l: self.out_l(),
            transformer: self.bridge_transformer().cloned(),
            choke: self.ni_choke_key(),
            switching: self.bridge_sw.build.clone(),
            capacitors: self.bridge_caps_build(),
            thermal: self.thermal.clone(),
            sense: self.bridge_sense(),
        })
    }

    /// Solve the fed-back losses again once the inputs have been still for `FEED_SETTLE` (as the other families' tab 6); the
    /// sliders' point follows at once. Called every frame for the bridge family.
    pub(crate) fn bridge_refresh_feedback_settled(&mut self, ctx: &egui::Context) -> bool {
        let Some(key) = self.bridge_feed_key() else { return false };
        if let Some(f) = &self.bridge_extra {
            if f.key != key {
                let now = std::time::Instant::now();
                let since = match &self.bridge_feed_wait {
                    Some((k, t)) if *k == key => now - *t,
                    _ => {
                        self.bridge_feed_wait = Some((key.clone(), now));
                        std::time::Duration::ZERO
                    }
                };
                if since < FEED_SETTLE {
                    ctx.request_repaint_after(FEED_SETTLE - since);
                    return false;
                }
            }
        }
        self.bridge_feed_wait = None;
        self.bridge_refresh_feedback(key)
    }

    pub(crate) fn bridge_refresh_feedback(&mut self, key: BridgeFeedKey) -> bool {
        let slider = (self.vin, self.load);
        let caps = key.capacitors.clone();
        let parts = self.bridge_parts(&caps);
        let solve = |p: (f64, f64)| {
            let (b, _) = bb::solve(&key.spec, key.l, &parts, p.0, p.1);
            if bb::balanced(&b) { (b.p_extra_used, b.p_input_needed) } else { (0.0, 0.0) }
        };
        match &self.bridge_extra {
            Some(f) if f.key == key => {
                if f.table.points.last().map(|q| (q[0], q[1])) == Some(slider) {
                    return false;
                }
                let q = solve(slider);
                if let Some(f) = &mut self.bridge_extra {
                    f.table.set_last(slider.0, slider.1, q.0, q.1);
                }
                true
            }
            _ => {
                let points = [(key.spec.vin_min, 1.0), (key.spec.vin_max, 1.0), slider];
                let table = bb::extra_power(&key.spec, key.l, &parts, &points);
                self.bridge_extra = Some(BridgeFeedback { key, table });
                true
            }
        }
    }

    pub(crate) fn bridge_losses_problems(&self) -> Vec<String> {
        if !self.bridge_xf_ready() {
            return Vec::new();
        }
        let key = crate::memo::fingerprint(&(self.bridge_feed_key_all(), self.bridge_extra_table().map(|t| crate::memo::table_key(&t))));
        self.memo.get("bridge_losses_problems", key, || {
            let caps = self.bridge_caps_build();
            let (s, sw) = (self.bridge_fed(), &self.bridge_sw.build);
            bb::check(&s, self.out_l(), &self.bridge_parts(&caps)).iter().map(|p| problem_text(p, &s, sw)).collect()
        })
    }

    /// The feedback key's contents whether or not the feedback is on (for the caches).
    pub(crate) fn bridge_feed_key_all(&self) -> String {
        format!("{:?}", (self.bridge_built(), self.out_l(), self.bridge_transformer(), self.ni_choke_key(), &self.bridge_sw.build, self.bridge_caps_build(), &self.thermal, self.bridge_sense(), self.feedback))
    }

    pub(crate) fn bridge_losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: losses and efficiency", self.topology.name()));
        if !self.bridge_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let b = self.bridge_budget_at(vin, load);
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
                "The stage also carries the losses (all except the ideal diode drops already in it, the input-side losses and \
                 the gate drives): every tab then uses the longer pulses and larger currents. Off: one pass on the ideal stage.",
            );
            if self.feedback {
                // The stage is built with the tab 1 diode drops; what the rectifiers really lose can be far less
                // (synchronous FETs), so the stage may carry less than the other losses: say so, not a negative loss.
                if b.p_extra_used >= 0.0 {
                    ui.small(format!(
                        "Besides the output and the diode drops of tab 1 ({}), the stage carries {} of the other losses (duty {:.2} % per switch; L3).",
                        eng(b.point.p_rectifier, "W"),
                        eng(b.p_extra_used, "W"),
                        b.point.duty * 100.0
                    ));
                } else {
                    ui.small(format!(
                        "The stage assumes the diode drops of tab 1 ({}); the rectifiers really lose {}. So it carries {} less than the other losses (duty {:.2} % per switch; L3). \
                         The losses and efficiency above are the real ones; set Vf on tab 1 near the synchronous FET's drop to bring the stage closer.",
                        eng(b.point.p_rectifier, "W"),
                        eng(b.group(Group::Rectifier), "W"),
                        eng(-b.p_extra_used, "W"),
                        b.point.duty * 100.0
                    ));
                }
            } else {
                ui.small("One pass: the losses are added to the output power, not fed back into the stage.");
            }
        });
        if b.transformer.is_none() {
            ui.colored_label(egui::Color32::RED, "No transformer on tab 3 for this stage yet: its losses are left out.");
        }
        if matches!(self.ni_choke(), Choke::None) {
            ui.colored_label(egui::Color32::RED, "No output inductor on tab 3 yet: its losses are left out.");
        }
        ui.add_space(4.0);

        let s = self.bridge_built();
        let sw = self.bridge_sw.build.clone();
        let fixed_ambient = self.bridge_transformer().map(|x| x.ambient).or(self.ni_choke().ambient());
        let th = &mut self.thermal;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Losses at Vin {vin} V, {:.0} % load", load * 100.0));
            egui::Grid::new("br-budget").num_columns(4).striped(true).show(ui, |ui| {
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
            ui.small("Not included: input filter, controller supply, PCB copper and connectors, the leakage energy beyond the clamp (L6).");

            let ui = &mut cols[1];
            ui.strong("Temperatures");
            egui::Grid::new("br-temps").num_columns(5).striped(true).show(ui, |ui| {
                for h in ["", "Loss (each)", "Junction / part", "Case", "Limit"] {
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
                if let Some(x) = b.transformer {
                    row(ui, "Transformer (tab 3 model)", x.core + x.copper, x.t, None, Some(x.t_max));
                }
                if let Some(c) = b.choke {
                    row(ui, "Output inductor, each (tab 3 model)", c.core + c.copper, c.t, None, c.t_max);
                }
                for t in &b.temps {
                    row(ui, &device_name(t.device, &s, &sw), t.p, Some(t.tj), t.tc, Some(t.tj_max));
                }
            });
            ui.add_space(6.0);
            ui.strong("Thermal paths");
            match fixed_ambient {
                Some(a) => {
                    ui.label(format!("Ambient {a:.0} °C (from tab 3)"));
                }
                None => {
                    egui::Grid::new("br-amb").show(ui, |ui| {
                        number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                    });
                }
            }
            if th.rectifiers.is_empty() {
                th.rectifiers.push(th.rectifier(0));
            }
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::MainFet, &s, &sw), th.fet.mount.name()))
                .id_salt("br-path-fet")
                .show(ui, |ui| Self::path_editor(ui, "br-fet", &mut th.fet));
            let path = &mut th.rectifiers[0];
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::Rectifier, &s, &sw), path.mount.name()))
                .id_salt("br-path-rect")
                .show(ui, |ui| Self::path_editor(ui, "br-rect", path));
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own (L5).");
        });

        ui.separator();
        self.bridge_loss_sweeps(ui);
        ui.separator();
        let problems = self.bridge_losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    /// Losses by group and efficiency against Vin (at the slider's load) and against load (at the slider's Vin).
    fn bridge_loss_sweeps(&self, ui: &mut egui::Ui) {
        const N: usize = 31;
        let (vin, load) = (self.vin, self.load);
        let s = self.bridge_fed();
        let caps = self.bridge_caps_build();
        let parts = self.bridge_parts(&caps);
        let l = self.out_l();
        let at = |v: f64, x: f64| bb::budget(&s, l, &parts, v, x);
        let key = crate::memo::with_point(crate::memo::fingerprint(&(self.bridge_feed_key_all(), format!("{:?}", s.extra))), vin, load);
        let (by_vin, by_load): (Vec<(f64, Budget)>, Vec<(f64, Budget)>) = self.memo.get("bridge_loss_sweeps", key, || {
            let by_vin = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
            let by_load = (0..N).map(|i| 0.02 + 0.98 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).collect();
            (by_vin, by_load)
        });
        let text = ui.visuals().text_color();
        let push_pull = s.variant == Variant::PushPull;
        let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, Budget)], mark: f64| {
            p.line(Line::new("Total", pts.iter().map(|(x, b)| [*x, b.p_loss]).collect::<Vec<_>>()).color(text).width(2.0).allow_band(false));
            for (g, title) in GROUPS {
                if g == Group::Clamp && !push_pull {
                    continue;
                }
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
            let (ui, link) = (&mut cols[0], egui::Id::unique("br-bud-vin"));
            ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
            plot_frame("br-bud-loss-vin", link, 180.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
            plot_frame_auto("br-bud-eff-vin", link, 140.0, "Vin (V)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_vin, vin));
            let (ui, link) = (&mut cols[1], egui::Id::unique("br-bud-load"));
            ui.label(format!("Against load, at Vin {vin} V"));
            plot_frame("br-bud-loss-load", link, 180.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
            plot_frame_auto("br-bud-eff-load", link, 140.0, "Load (%)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_load, load * 100.0));
        });
        ui.small("Below about 10 % load the grid of fed-back losses is coarse (interpolated between solved points; L4).");
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bridge_switching_tab::tests::app;
    use crate::{Status, Tab};
    use opd_core::bridge::Secondary;
    use opd_core::rectifier::Kind;
    use opd_core::topology::Topology;

    /// Solve the feedback; at the corners the stage carries what it finds, and the output side (tab 3's inductor) the same
    /// losses at the same point.
    pub(crate) fn solved(app: &mut App, t: Topology) {
        app.feedback = true;
        // As the frames do: follow the suggestions, then solve the losses again, until nothing moves.
        let mut passes = 0;
        loop {
            app.sync_bridge();
            app.sync_bridge_xf();
            app.sync_ind();
            let key = app.bridge_feed_key().expect("ready");
            if app.bridge_extra.as_ref().is_some_and(|f| f.key == key) {
                break;
            }
            app.bridge_refresh_feedback(key);
            passes += 1;
            // The phase-shifted bridge takes the most: its n and Lm depend on each other through the divider (P11).
            assert!(passes < 14, "{t:?}: the suggestions and the losses do not settle");
        }
        assert!(app.bridge_problems().is_empty(), "{t:?}: {:?}", app.bridge_problems());
        let s = app.bridge_fed();
        assert!(s.extra.is_some(), "{t:?}");
        for vin in [s.vin_min, s.vin_max] {
            let b = app.bridge_budget_at(vin, 1.0);
            assert!(bb::balanced(&b), "{t:?} {vin}: carries {} needs {}", b.p_extra_used, b.p_extra_needed);
            assert!(b.p_extra_used != 0.0 && b.efficiency > 0.8 && b.efficiency < 0.99, "{t:?} {vin}: eff {} used {} needed {}", b.efficiency, b.p_extra_used, b.p_extra_needed);
            let o = app.ni_spec();
            let want = s.extra.as_ref().unwrap().at(vin, 1.0) * if s.secondary == Secondary::CurrentDoubler { 0.5 } else { 1.0 };
            assert!((o.extra.as_ref().unwrap().at(s.unit_vin(vin), 1.0) - want).abs() < 1e-12);
        }
    }

    /// 36-60 V → 12 V / 20 A in every bridge with synchronous rectifiers and the starting banks: the feedback solves; tab 6 has no
    /// problems with a good heat path; a hot main FET is flagged; the thermal paths survive save and open.
    #[test]
    fn bridge_tab_6() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            let mut app = app(t, Secondary::CenterTap);
            app.bridge_sw.build.rectifier.kind = Kind::Sync;
            app.thermal.rectifiers = vec![opd_core::budget::Path::free_air(10.0, 125.0)];
            app.thermal.fet = opd_core::budget::Path::free_air(10.0, 125.0);
            solved(&mut app, t);
            assert!(app.bridge_losses_problems().is_empty(), "{t:?}: {:?}", app.bridge_losses_problems());
            assert_eq!(app.status(Tab::Losses), Status::Done, "{t:?}");
            app.thermal.fet.r_ja = 1000.0;
            let p = app.bridge_losses_problems();
            assert!(p.iter().any(|x| x.starts_with("Main FET (each of") && x.contains("junction")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Losses), Status::Problems);
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.thermal, app.thermal, "{t:?}");
        }
    }

    /// With the transformer and output inductor of tab 3 (when the core library is there): both are in the budget (the doubler's
    /// two inductors counted), the feedback still settles, and tabs 3 to 5 read the same stage.
    #[test]
    fn bridge_tab_6_with_magnetics() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                let Some(dir) = crate::data_dir() else { return };
                let mut app = App::new(Some(dir));
                let Ok(m) = &app.mag else { return };
                let Some(core) = m.lib.cores.iter().find(|c| c.size.starts_with("ETD49") && !m.lib.materials_for(c).is_empty()).cloned() else { return };
                let Some(material) = m.lib.materials_for(&core).iter().find(|x| x.fit_covers(100e3)).copied().cloned() else { return };
                let fresh = app_for(t, sec);
                (app.topology, app.spec, app.vin, app.bridge) = (t, fresh.spec, fresh.vin, fresh.bridge);
                {
                    let x = app.bridge_xf.as_mut().unwrap();
                    x.family = core.family.clone();
                    x.build.core = core;
                    x.build.material = material;
                }
                app.bridge_sw.build.rectifier.kind = Kind::Sync;
                solved(&mut app, t);
                let b = app.bridge_budget_at(48.0, 1.0);
                assert!(b.transformer.is_some() && b.choke.is_some(), "{t:?}/{sec:?}");
                assert!(b.group(Group::Transformer) > 0.0 && b.group(Group::Inductor) > 0.0, "{t:?}/{sec:?}");
                assert!(bb::balanced(&b), "{t:?}/{sec:?}");
                println!("{t:?}/{sec:?} at 48 V: losses {:.2} W, efficiency {:.2} %, problems {:?}", b.p_loss, b.efficiency * 100.0, app.bridge_losses_problems());
            }
        }
    }

    fn app_for(t: Topology, sec: Secondary) -> App {
        let mut a = app(t, sec);
        if t == Topology::FullBridge {
            a.bridge.c_block = Some(4.7e-6);
        }
        a
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 6 for each bridge draws without a panic (headless).
    #[test]
    fn tab_6_draws() {
        for t in [opd_core::topology::Topology::PushPull, opd_core::topology::Topology::HalfBridge, opd_core::topology::Topology::FullBridge] {
            for sec in opd_core::bridge::Secondary::ALL {
                let mut app = crate::bridge_switching_tab::tests::app(t, sec);
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| app.bridge_losses_tab(ui));
                    });
                    out.textures_delta.clear();
                }
            }
        }
    }
}
