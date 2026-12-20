// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 for the forward family (slice 3): the loss budget, efficiency and temperatures, with the losses fed back
//! into the stage (`opd_core::fwd_budget`, `design/forward_losses.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::budget::Thermal;
use opd_core::flyback::ExtraPower;
use opd_core::forward::{Spec, Variant};
use opd_core::fwd_budget::{self as fb, Budget, Device, Group, Parts, Paths, Problem};
use opd_core::fwd_capacitors as fc;
use opd_core::fwd_switching as fsw;
use opd_core::magnetics as mag;
use opd_core::ni_budget::Choke;
use opd_core::rectifier::Kind;

use crate::help::Help;
use crate::losses_tab::{share_cells, FEED_SETTLE};
use crate::ni_losses_tab::ChokeKey;
use crate::{eng, number, plot_frame, plot_frame_auto, winding_colour, App};

/// Everything the fed-back losses depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct FwdFeedKey {
    spec: Spec,
    l: f64,
    transformer: Option<(mag::Build, f64)>,
    choke: ChokeKey,
    switching: fsw::Build,
    capacitors: fc::Build,
    thermal: Thermal,
    paths: Paths,
    sense: f64,
}

/// The solved losses: exact at Vin min / max full load and at the sliders (the last point), a grid elsewhere.
#[derive(Debug, Clone)]
pub struct FwdFeedback {
    key: FwdFeedKey,
    pub table: ExtraPower,
}

const GROUPS: [(Group, &str); 8] = [
    (Group::Transformer, "Transformer"),
    (Group::Inductor, "Output inductor"),
    (Group::Switch, "Main FET"),
    (Group::Reset, "Reset / clamp"),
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
        Group::Reset => winding_colour(6),
        Group::Rectifier => winding_colour(2),
        Group::Driver => winding_colour(3),
        Group::Capacitors => winding_colour(5),
        Group::Sense => winding_colour(7),
    }
}

/// The device's name on this stage, with the rectifier kinds of tab 4.
pub(crate) fn device_name(d: Device, v: Variant, sw: &fsw::Build) -> String {
    let kind = |k: Kind| if k == Kind::Sync { "synchronous FET" } else { "diode" };
    match d {
        Device::MainFet if v == Variant::TwoSwitch => "Main FET (each of 2)".into(),
        Device::MainFet => "Main FET".into(),
        Device::Reset => match v {
            Variant::SingleSwitch => "Reset diode".into(),
            Variant::TwoSwitch => "Reset diode (each of 2)".into(),
            Variant::ActiveClamp => "Clamp FET".into(),
        },
        Device::Rectifier => format!("Rectifier {}", kind(sw.rectifier.kind)),
        Device::Freewheel => format!("Freewheeling {}", kind(sw.freewheel.kind)),
    }
}

pub fn problem_text(p: &Problem, v: Variant, sw: &fsw::Build) -> String {
    match p {
        Problem::TooHot { device, vin, tj, limit } => {
            format!("{} junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)", device_name(*device, v, sw))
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
    pub(crate) fn fwd_extra_table(&self) -> Option<ExtraPower> {
        self.fwd_extra.as_ref().filter(|_| self.feedback).map(|f| f.table.clone())
    }

    /// The stage as built (tab 3) carrying the fed-back losses: tabs 3-6 work on it.
    pub(crate) fn fwd_fed(&self) -> Spec {
        Spec { extra: self.fwd_extra_table(), ..self.fwd_built() }
    }

    /// The tab 2 design carrying the fed-back losses (tab 2's operating point and checks).
    pub(crate) fn fwd_spec_fed(&self) -> Spec {
        Spec { extra: self.fwd_extra_table(), ..self.fwd_spec() }
    }

    /// The transformer of tab 3 as the budget sees it (when it has the windings this stage needs).
    pub(crate) fn fwd_transformer(&self) -> Option<(&mag::Build, f64)> {
        let v = self.fwd_variant();
        self.fwd_xf.as_ref().filter(|x| self.fwd_xf_ready() && x.fits(v)).map(|x| (&x.build, x.b_rem))
    }

    pub(crate) fn fwd_parts<'a>(&'a self, caps: &'a fc::Build) -> Parts<'a> {
        Parts { transformer: self.fwd_transformer(), choke: self.ni_choke(), switching: &self.fwd_sw.build, capacitors: caps, thermal: &self.thermal, paths: &self.fwd_paths, sense: self.fwd_sense() }
    }

    pub(crate) fn fwd_budget_at(&self, vin: f64, load: f64) -> Budget {
        let caps = self.fwd_caps_build();
        fb::budget(&self.fwd_fed(), self.out_l(), &self.fwd_parts(&caps), vin, load)
    }

    pub(crate) fn fwd_feed_key(&self) -> Option<FwdFeedKey> {
        if !self.feedback || !self.fwd_xf_ready() {
            return None;
        }
        Some(FwdFeedKey {
            spec: self.fwd_built(),
            l: self.out_l(),
            transformer: self.fwd_transformer().map(|(b, r)| (b.clone(), r)),
            choke: self.ni_choke_key(),
            switching: self.fwd_sw.build.clone(),
            capacitors: self.fwd_caps_build(),
            thermal: self.thermal.clone(),
            paths: self.fwd_paths.clone(),
            sense: self.fwd_sense(),
        })
    }

    /// Solve the fed-back losses again once the inputs have been still for `FEED_SETTLE` (as the other families'
    /// tab 6); the sliders' point follows at once. Called every frame for the forward family.
    pub(crate) fn fwd_refresh_feedback_settled(&mut self, ctx: &egui::Context) -> bool {
        let Some(key) = self.fwd_feed_key() else { return false };
        if let Some(f) = &self.fwd_extra {
            if f.key != key {
                let now = std::time::Instant::now();
                let since = match &self.fwd_feed_wait {
                    Some((k, t)) if *k == key => now - *t,
                    _ => {
                        self.fwd_feed_wait = Some((key.clone(), now));
                        std::time::Duration::ZERO
                    }
                };
                if since < FEED_SETTLE {
                    ctx.request_repaint_after(FEED_SETTLE - since);
                    return false;
                }
            }
        }
        self.fwd_feed_wait = None;
        self.fwd_refresh_feedback(key)
    }

    pub(crate) fn fwd_refresh_feedback(&mut self, key: FwdFeedKey) -> bool {
        let slider = (self.vin, self.load);
        let caps = key.capacitors.clone();
        let parts = self.fwd_parts(&caps);
        let solve = |p: (f64, f64)| {
            let (b, _) = fb::solve(&key.spec, key.l, &parts, p.0, p.1);
            if fb::balanced(&b) { (b.p_extra_used, b.p_input_needed) } else { (0.0, 0.0) }
        };
        match &self.fwd_extra {
            Some(f) if f.key == key => {
                if f.table.points.last().map(|q| (q[0], q[1])) == Some(slider) {
                    return false;
                }
                let q = solve(slider);
                if let Some(f) = &mut self.fwd_extra {
                    f.table.set_last(slider.0, slider.1, q.0, q.1);
                }
                true
            }
            _ => {
                let points = [(key.spec.vin_min, 1.0), (key.spec.vin_max, 1.0), slider];
                let table = fb::extra_power(&key.spec, key.l, &parts, &points);
                self.fwd_extra = Some(FwdFeedback { key, table });
                true
            }
        }
    }

    pub(crate) fn fwd_losses_problems(&self) -> Vec<String> {
        if !self.fwd_xf_ready() {
            return Vec::new();
        }
        let key = crate::memo::fingerprint(&(self.fwd_feed_key_all(), self.fwd_extra_table().map(|t| crate::memo::table_key(&t))));
        self.memo.get("fwd_losses_problems", key, || {
            let caps = self.fwd_caps_build();
            let (v, sw) = (self.fwd_variant(), &self.fwd_sw.build);
            fb::check(&self.fwd_fed(), self.out_l(), &self.fwd_parts(&caps)).iter().map(|p| problem_text(p, v, sw)).collect()
        })
    }

    /// The feedback key's contents whether or not the feedback is on (for the caches).
    pub(crate) fn fwd_feed_key_all(&self) -> String {
        format!(
            "{:?}",
            (self.fwd_built(), self.out_l(), self.fwd_transformer(), self.ni_choke_key(), &self.fwd_sw.build, self.fwd_caps_build(), &self.thermal, &self.fwd_paths, self.fwd_sense(), self.feedback)
        )
    }

    pub(crate) fn fwd_losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: losses and efficiency", self.topology.name()));
        if !self.fwd_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let b = self.fwd_budget_at(vin, load);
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
                "The stage also carries the losses (all except the ideal diode drops already in it, the input capacitors and \
                 the gate drives): every tab then uses the longer duty and larger currents. Off: one pass on the ideal stage.",
            );
            if self.feedback {
                // The stage is built with the tab 1 diode drops (Vf x current): that is `assumed`. What the rectifiers and the
                // reset path really lose (`real`) can be far less (synchronous FETs), so the stage may carry less than the
                // other losses: a negative number would read as a negative loss, so say what it is.
                let assumed = b.point.p_rectifier + b.point.p_freewheel + b.point.p_reset;
                let real: f64 = b.temps.iter().map(|t| t.p * t.count as f64).sum::<f64>() - b.temps.iter().filter(|t| t.device == fb::Device::MainFet).map(|t| t.p * t.count as f64).sum::<f64>();
                let text = if b.p_extra_used >= 0.0 {
                    format!(
                        "Besides the output and the diode drops of tab 1 ({}), the stage carries {} of the other losses (duty {:.2} %; E3).",
                        eng(assumed, "W"),
                        eng(b.p_extra_used, "W"),
                        b.point.duty * 100.0
                    )
                } else {
                    format!(
                        "The stage assumes the diode drops of tab 1 ({}); the rectifiers and reset path really lose {}. So it carries {} less than the other losses (duty {:.2} %; E3). \
                         The losses and efficiency above are the real ones; set Vf on tab 1 near the synchronous FET's drop to bring the stage closer.",
                        eng(assumed, "W"),
                        eng(real, "W"),
                        eng(-b.p_extra_used, "W"),
                        b.point.duty * 100.0
                    )
                };
                ui.small(text);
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

        let v = self.fwd_variant();
        let sw = self.fwd_sw.build.clone();
        let fixed_ambient = self.fwd_transformer().map(|(x, _)| x.ambient).or(self.ni_choke().ambient());
        let (th, paths) = (&mut self.thermal, &mut self.fwd_paths);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Losses at Vin {vin} V, {:.0} % load", load * 100.0));
            egui::Grid::new("fwd-budget").num_columns(4).striped(true).show(ui, |ui| {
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
            ui.small("Not included: input filter, controller supply, PCB copper and connectors, snubbers, the leakage inductance's energy (E9).");

            let ui = &mut cols[1];
            ui.strong("Temperatures");
            egui::Grid::new("fwd-temps").num_columns(5).striped(true).show(ui, |ui| {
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
                if let Some(x) = b.transformer {
                    row(ui, "Transformer (tab 3 model)", x.core + x.copper, x.t, None, Some(x.t_max));
                }
                if let Some(c) = b.choke {
                    row(ui, "Output inductor (tab 3 model)", c.core + c.copper, c.t, None, c.t_max);
                }
                for t in &b.temps {
                    row(ui, &device_name(t.device, v, &sw), t.p, Some(t.tj), t.tc, Some(t.tj_max));
                }
            });
            ui.add_space(6.0);
            ui.strong("Thermal paths");
            match fixed_ambient {
                Some(a) => {
                    ui.label(format!("Ambient {a:.0} °C (from tab 3)"));
                }
                None => {
                    egui::Grid::new("fwd-amb").show(ui, |ui| {
                        number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                    });
                }
            }
            if th.rectifiers.is_empty() {
                th.rectifiers.push(th.rectifier(0));
            }
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::MainFet, v, &sw), th.fet.mount.name()))
                .id_salt("fwd-path-fet")
                .show(ui, |ui| Self::path_editor(ui, "fwd-fet", &mut th.fet));
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::Reset, v, &sw), paths.reset.mount.name()))
                .id_salt("fwd-path-reset")
                .show(ui, |ui| Self::path_editor(ui, "fwd-reset", &mut paths.reset));
            let path = &mut th.rectifiers[0];
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::Rectifier, v, &sw), path.mount.name()))
                .id_salt("fwd-path-rect")
                .show(ui, |ui| Self::path_editor(ui, "fwd-rect", path));
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::Freewheel, v, &sw), paths.freewheel.mount.name()))
                .id_salt("fwd-path-free")
                .show(ui, |ui| Self::path_editor(ui, "fwd-free", &mut paths.freewheel));
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own (E7).");
        });

        ui.separator();
        self.fwd_loss_sweeps(ui);
        ui.separator();
        let problems = self.fwd_losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    /// Losses by group and efficiency against Vin (at the slider's load) and against load (at the slider's Vin).
    fn fwd_loss_sweeps(&self, ui: &mut egui::Ui) {
        const N: usize = 31;
        let (vin, load) = (self.vin, self.load);
        let s = self.fwd_fed();
        let caps = self.fwd_caps_build();
        let parts = self.fwd_parts(&caps);
        let l = self.out_l();
        let at = |v: f64, x: f64| fb::budget(&s, l, &parts, v, x);
        let key = crate::memo::with_point(crate::memo::fingerprint(&(self.fwd_feed_key_all(), format!("{:?}", s.extra))), vin, load);
        let (by_vin, by_load): (Vec<(f64, Budget)>, Vec<(f64, Budget)>) = self.memo.get("fwd_loss_sweeps", key, || {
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
            let (ui, link) = (&mut cols[0], egui::Id::unique("fwd-bud-vin"));
            ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
            plot_frame("fwd-bud-loss-vin", link, 180.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
            plot_frame_auto("fwd-bud-eff-vin", link, 140.0, "Vin (V)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_vin, vin));
            let (ui, link) = (&mut cols[1], egui::Id::unique("fwd-bud-load"));
            ui.label(format!("Against load, at Vin {vin} V"));
            plot_frame("fwd-bud-loss-load", link, 180.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
            plot_frame_auto("fwd-bud-eff-load", link, 140.0, "Load (%)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_load, load * 100.0));
        });
        ui.small("Below about 10 % load the grid of fed-back losses is coarse (interpolated between solved points; E4).");
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fwd_switching_tab::tests::app;
    use crate::{Status, Tab};
    use opd_core::topology::Topology;

    /// The tab 3 test's design (36-75 V → 12 V / 4 A, 200 kHz) on an ETD29 with the transformer and the output
    /// inductor following their suggestions; None without the core library.
    pub(crate) fn with_magnetics(t: Topology) -> Option<App> {
        let dir = crate::data_dir()?;
        let mut app = App::new(Some(dir));
        let Ok(m) = &app.mag else { return None };
        let core = m.lib.cores.iter().find(|c| c.size == "ETD29/16/10" && !m.lib.materials_for(c).is_empty()).cloned()?;
        let material = m.lib.materials_for(&core).iter().find(|x| x.fit_covers(200e3)).copied().cloned()?;
        let fresh = crate::fwd_switching_tab::tests::app(t);
        (app.topology, app.spec, app.vin) = (t, fresh.spec, fresh.vin);
        {
            let x = app.fwd_xf.as_mut()?;
            x.family = core.family.clone();
            x.build.core = core;
            x.build.material = material;
        }
        app.sync_fwd();
        app.sync_fwd_xf();
        app.sync_ind();
        Some(app)
    }

    /// Solve the feedback; at the corners the stage carries what it finds, and the output side (tab 3's inductor)
    /// the same losses at the same point.
    pub(crate) fn solved(app: &mut App, t: Topology) {
        app.feedback = true;
        // As the frames do: follow the suggestions, then solve the losses again, until nothing moves.
        let mut passes = 0;
        loop {
            app.sync_fwd();
            app.sync_fwd_xf();
            app.sync_ind();
            app.sync_fwd_control();
            app.sync_fwd_emi();
            let key = app.fwd_feed_key().expect("ready");
            if app.fwd_extra.as_ref().is_some_and(|f| f.key == key) {
                break;
            }
            app.fwd_refresh_feedback(key);
            passes += 1;
            assert!(passes < 8, "{t:?}: the suggestions and the losses do not settle");
        }
        assert!(app.fwd_problems().is_empty(), "{t:?}: {:?}", app.fwd_problems());
        let s = app.fwd_fed();
        assert!(s.extra.is_some(), "{t:?}");
        for vin in [s.vin_min, s.vin_max] {
            let b = app.fwd_budget_at(vin, 1.0);
            assert!(fb::balanced(&b), "{t:?} {vin}: carries {} needs {}", b.p_extra_used, b.p_extra_needed);
            assert!(b.p_extra_used > 0.0 && b.efficiency > 0.8 && b.efficiency < 0.97, "{t:?}: {}", b.efficiency);
            let o = app.ni_spec();
            assert_eq!(o.extra.as_ref().unwrap().at(vin / s.n - s.vf, 1.0), s.extra.as_ref().unwrap().at(vin, 1.0));
        }
    }

    /// 36-75 V → 12 V / 4 A in each forward stage with the made-up semiconductors and the starting banks: the
    /// feedback solves; tab 6 has no problems; a hot freewheeling diode is flagged; the thermal paths survive save and
    /// open.
    #[test]
    fn forward_tab_6() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = app(t);
            solved(&mut app, t);
            assert!(app.fwd_losses_problems().is_empty(), "{t:?}: {:?}", app.fwd_losses_problems());
            assert_eq!(app.status(Tab::Losses), Status::Done, "{t:?}");
            app.fwd_paths.freewheel.r_ja = 1000.0;
            let p = app.fwd_losses_problems();
            assert!(p.iter().any(|x| x.starts_with("Freewheeling diode junction")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Losses), Status::Problems);
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.fwd_paths, app.fwd_paths, "{t:?}");
        }
    }

    /// With the transformer and output inductor of tab 3 (when the core library is there): both are in the budget,
    /// the feedback still settles and the capacitors (tab 5), the loop (tab 7) and the filter (tab 8) have no problems.
    #[test]
    fn forward_tab_6_with_magnetics() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let Some(mut app) = with_magnetics(t) else { return };
            solved(&mut app, t);
            let b = app.fwd_budget_at(48.0, 1.0);
            assert!(b.transformer.is_some() && b.choke.is_some(), "{t:?}");
            assert!(b.group(Group::Transformer) > 0.0 && b.group(Group::Inductor) > 0.0, "{t:?}");
            println!("{t:?} at 48 V: losses {:.3} W, efficiency {:.2} %", b.p_loss, b.efficiency * 100.0);
            for i in &b.items {
                println!("   {:?} {} {:.4}", i.group, i.name, i.p);
            }
            if let Some(x) = b.transformer {
                println!("   transformer {:?} °C", x.t);
            }
            if let Some(c) = b.choke {
                println!("   inductor {:?} °C", c.t);
            }
            println!("   problems {:?} / tab 2 {:?} / tab 3 {:?} / tab 4 {:?} / tab 5 {:?}", app.fwd_losses_problems(), app.fwd_problems(), app.fwd_magnetics_problems(), app.fwd_switching_problems(), app.fwd_caps_problems());
            let c = &app.fwd_ctl.build;
            println!("   tab 7 {:?}: R_s {} S_e {} R_C {} C_C {} C_HF {}", app.fwd_control_problems(), c.rs, c.se, c.r_comp, c.c_comp, c.c_hf);
            // Before the losses were split (E11) the input-side ones lengthened the light-load duty and cost the active
            // clamp 2 dB of gain margin at Vin min, 10 % load; now every corner is clean.
            assert!(app.fwd_control_problems().is_empty(), "{t:?}: {:?}", app.fwd_control_problems());
            assert!(app.fwd_caps_problems().is_empty(), "{t:?}: {:?}", app.fwd_caps_problems());
            let s = app.fwd_fed();
            let l = app.ni_l_eff();
            let d = |v: f64, x: f64| opd_core::forward::operate(&s, l, v, x).duty;
            println!("   duty at Vin min: full {:.4}, 10 % {:.4}; input-side {:.3} W", d(s.vin_min, 1.0), d(s.vin_min, 0.1), s.extra.as_ref().unwrap().at_input(s.vin_min, 1.0));
            let e = &app.fwd_emi.build;
            println!("   tab 8 {:?}: L_DM {} L_CM {} C_Y {} R_d {} C_d {}", app.fwd_emi_problems(), e.l_dm, e.l_cm, e.cy, e.rd, e.cd);
            assert!(app.fwd_emi_problems().is_empty(), "{t:?}: {:?}", app.fwd_emi_problems());
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 6 for each forward stage draws without a panic (headless).
    #[test]
    fn tab_6_draws() {
        for t in [opd_core::topology::Topology::ForwardSingle, opd_core::topology::Topology::ForwardTwoSwitch, opd_core::topology::Topology::ForwardActiveClamp] {
            let mut app = crate::fwd_switching_tab::tests::app(t);
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.fwd_losses_tab(ui));
                });
                out.textures_delta.clear();
            }
        }
    }
}
