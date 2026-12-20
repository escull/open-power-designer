// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 for the LLC family (slice 9): the loss budget, efficiency and temperatures, with the losses fed back into the tank (`opd_core::llc_budget`, `design/llc_losses.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::bridge_budget::{Device, Group, Problem};
use opd_core::flyback::ExtraPower;
use opd_core::llc::Spec;
use opd_core::llc_budget::{self as lb, Budget, Parts};
use opd_core::llc_capacitors as lc;
use opd_core::llc_switching as lsw;
use opd_core::magnetics as mag;
use opd_core::rectifier::Kind;

use crate::help::Help;
use crate::losses_tab::{share_cells, FEED_SETTLE};
use crate::{eng, number, plot_frame, plot_frame_auto, winding_colour, App};

/// Everything the fed-back losses depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct LlcFeedKey {
    spec: Spec,
    transformer: Option<mag::Build>,
    inductor: Option<mag::Build>,
    switching: lsw::Build,
    capacitors: lc::Build,
}

/// The solved losses: exact at Vin min / max full load and at the sliders (the last point), a grid elsewhere.
#[derive(Debug, Clone)]
pub struct LlcFeedback {
    key: LlcFeedKey,
    pub table: ExtraPower,
}

const GROUPS: [(Group, &str); 6] = [
    (Group::Transformer, "Transformer"),
    (Group::Inductor, "Resonant inductor"),
    (Group::Switch, "Main FETs"),
    (Group::Rectifier, "Rectifiers"),
    (Group::Capacitors, "Capacitors (ESR)"),
    (Group::Driver, "Gate drive"),
];

fn group_colour(g: Group) -> egui::Color32 {
    match g {
        Group::Transformer => winding_colour(4),
        Group::Inductor => winding_colour(0),
        Group::Switch => winding_colour(1),
        Group::Rectifier => winding_colour(2),
        Group::Driver => winding_colour(3),
        Group::Capacitors => winding_colour(5),
        _ => winding_colour(6),
    }
}

/// The device's name on this stage, with the rectifier kind of tab 4.
fn device_name(d: Device, s: &Spec, sw: &lsw::Build) -> String {
    let kind = if sw.rectifier.kind == Kind::Sync { "synchronous FET" } else { "diode" };
    match d {
        Device::MainFet => format!("Main FET (each of {})", lsw::switch_count(s.variant)),
        Device::Rectifier => format!("Rectifier {kind} (each of {})", lsw::rectifier_count(s.secondary)),
    }
}

fn problem_text(p: &Problem, s: &Spec, sw: &lsw::Build) -> String {
    match p {
        Problem::TooHot { device, vin, tj, limit } => format!("{} junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)", device_name(*device, s, sw)),
        Problem::TransformerTooHot { vin, t, limit } => format!("Transformer {t:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::TransformerRunaway { vin } => format!("Transformer has no thermal equilibrium at Vin {vin} V, full load (runaway)"),
        Problem::InductorTooHot { vin, t, limit } => format!("Resonant inductor {t:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        Problem::InductorRunaway { vin } => format!("Resonant inductor has no thermal equilibrium at Vin {vin} V, full load (runaway)"),
        Problem::NoLossBalance { vin } => format!("The losses do not settle at Vin {vin} V, full load (the tank cannot carry them)"),
    }
}

impl App {
    /// The fed-back losses of tab 6 (when on), indexed by the converter's input.
    pub(crate) fn llc_extra_table(&self) -> Option<ExtraPower> {
        self.llc_extra.as_ref().filter(|_| self.feedback).map(|f| f.table.clone())
    }

    /// The stage as built carrying the fed-back losses: the tabs work on it.
    pub(crate) fn llc_fed(&self) -> Spec {
        Spec { extra: self.llc_extra_table(), ..self.llc_built() }
    }

    /// The tab 2 design carrying the fed-back losses (the transformer's checks start from it).
    pub(crate) fn llc_spec_fed(&self) -> Spec {
        Spec { extra: self.llc_extra_table(), ..self.llc_spec() }
    }

    pub(crate) fn llc_parts<'a>(&'a self, caps: &'a lc::Build) -> Parts<'a> {
        let x = self.llc_transformer();
        Parts { transformer: x.map(|x| &x.build), inductor: x.filter(|x| x.res_on).map(|x| &x.res), switching: &self.llc_sw.build, capacitors: caps, thermal: &self.thermal }
    }

    pub(crate) fn llc_budget_at(&self, vin: f64, load: f64) -> Budget {
        let caps = self.llc_caps_build();
        lb::budget(&self.llc_fed(), &self.llc_parts(&caps), vin, load)
    }

    pub(crate) fn llc_feed_key(&self) -> Option<LlcFeedKey> {
        if !self.feedback || !self.llc_xf_ready() {
            return None;
        }
        let caps = self.llc_caps_build();
        let p = self.llc_parts(&caps);
        Some(LlcFeedKey { spec: self.llc_built(), transformer: p.transformer.cloned(), inductor: p.inductor.cloned(), switching: self.llc_sw.build.clone(), capacitors: caps.clone() })
    }

    /// Solve the fed-back losses again once the inputs have been still for `FEED_SETTLE` (as the other families' tab 6); the sliders' point follows at once. Called every frame for the LLC family.
    pub(crate) fn llc_refresh_feedback_settled(&mut self, ctx: &egui::Context) -> bool {
        let Some(key) = self.llc_feed_key() else { return false };
        if let Some(f) = &self.llc_extra {
            if f.key != key {
                let now = std::time::Instant::now();
                let since = match &self.llc_feed_wait {
                    Some((k, t)) if *k == key => now - *t,
                    _ => {
                        self.llc_feed_wait = Some((key.clone(), now));
                        std::time::Duration::ZERO
                    }
                };
                if since < FEED_SETTLE {
                    ctx.request_repaint_after(FEED_SETTLE - since);
                    return false;
                }
            }
        }
        self.llc_feed_wait = None;
        self.llc_refresh_feedback(key)
    }

    pub(crate) fn llc_refresh_feedback(&mut self, key: LlcFeedKey) -> bool {
        let slider = (self.vin, self.load);
        let caps = key.capacitors.clone();
        let parts = self.llc_parts(&caps);
        let solve = |p: (f64, f64)| {
            let (b, _) = lb::solve(&key.spec, &parts, p.0, p.1);
            if lb::balanced(&b) { (b.p_extra_used, b.p_input_needed) } else { (0.0, 0.0) }
        };
        match &self.llc_extra {
            Some(f) if f.key == key => {
                if f.table.points.last().map(|q| (q[0], q[1])) == Some(slider) {
                    return false;
                }
                let q = solve(slider);
                if let Some(f) = &mut self.llc_extra {
                    f.table.set_last(slider.0, slider.1, q.0, q.1);
                }
                true
            }
            _ => {
                let points = [(key.spec.vin_min, 1.0), (key.spec.vin_max, 1.0), slider];
                let table = lb::extra_power(&key.spec, &parts, &points);
                self.llc_extra = Some(LlcFeedback { key, table });
                true
            }
        }
    }

    /// The contents of the feedback's inputs whether or not the feedback is on (for the caches).
    pub(crate) fn llc_feed_key_all(&self) -> String {
        let caps = self.llc_caps_build();
        let p = self.llc_parts(&caps);
        format!("{:?}", (self.llc_built(), p.transformer, p.inductor, &self.llc_sw.build, &caps, &self.thermal, self.feedback))
    }

    pub(crate) fn llc_losses_problems(&self) -> Vec<String> {
        if !self.llc_xf_ready() {
            return Vec::new();
        }
        let key = crate::memo::fingerprint(&(self.llc_feed_key_all(), self.llc_extra_table().map(|t| crate::memo::table_key(&t))));
        self.memo.get("llc_losses_problems", key, || {
            let caps = self.llc_caps_build();
            let (s, sw) = (self.llc_fed(), &self.llc_sw.build);
            lb::check(&s, &self.llc_parts(&caps)).iter().map(|p| problem_text(p, &s, sw)).collect()
        })
    }

    pub(crate) fn llc_losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: losses and efficiency", self.topology.name()));
        if !self.llc_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let b = self.llc_budget_at(vin, load);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("Efficiency {:.1} %", b.efficiency * 100.0)).heading());
            ui.separator();
            ui.label(format!("P out {}", eng(b.p_out, "W")));
            ui.separator();
            ui.label(format!("Losses {}", eng(b.p_loss, "W")));
            ui.separator();
            ui.label(format!("P in {}", eng(b.p_out + b.p_loss, "W")));
            ui.separator();
            ui.label(format!("f {}", eng(b.point.fs, "Hz")));
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.feedback, "Feed the losses back into the tank").help(
                "The tank also carries the losses on its series path (FET channels, windings, the rectifier beyond tab 1's Vf, Cr and output capacitor ESR) as a drop at the output: the gain it must provide rises and the frequency falls. The cores, switching and dead-time losses and the input capacitors are drawn from the source. Off: one pass on the lossless tank.",
            );
            if self.feedback {
                ui.small(format!("The tank carries {} besides the output and the tab 1 diode drops; the source supplies {} more.", eng(b.p_extra_used, "W"), eng(b.p_input_needed, "W")));
            } else {
                ui.small("One pass: the losses are added to the output power, not fed back into the tank.");
            }
        });
        if b.transformer.is_none() {
            ui.colored_label(egui::Color32::RED, "No transformer on tab 3 for this stage yet: its losses are left out.");
        }
        ui.add_space(4.0);

        let s = self.llc_built();
        let sw = self.llc_sw.build.clone();
        let fixed_ambient = self.llc_transformer().map(|x| x.build.ambient);
        let th = &mut self.thermal;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Losses at Vin {vin} V, {:.0} % load", load * 100.0));
            egui::Grid::new("llc-budget").num_columns(4).striped(true).show(ui, |ui| {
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
            ui.small("Not included: input filter, controller supply, PCB copper and connectors, fringing loss around the gap, the bus's bulk capacitor.");

            let ui = &mut cols[1];
            ui.strong("Temperatures");
            egui::Grid::new("llc-temps").num_columns(5).striped(true).show(ui, |ui| {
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
                            ui.colored_label(egui::Color32::RED, "runs away");
                        }
                    }
                    ui.monospace(tc.map_or("–".into(), |c| format!("{c:.0} °C")));
                    ui.monospace(limit.map_or("–".into(), |l| format!("{l:.0} °C")));
                    ui.end_row();
                };
                if let Some(x) = b.transformer {
                    row(ui, "Transformer (tab 3 model)", x.core + x.copper, x.t, None, Some(x.t_max));
                }
                if let Some(x) = b.inductor {
                    row(ui, "Resonant inductor (tab 3 model)", x.core + x.copper, x.t, None, Some(x.t_max));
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
                    egui::Grid::new("llc-amb").show(ui, |ui| {
                        number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                    });
                }
            }
            if th.rectifiers.is_empty() {
                th.rectifiers.push(th.rectifier(0));
            }
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::MainFet, &s, &sw), th.fet.mount.name())).id_salt("llc-path-fet").show(ui, |ui| Self::path_editor(ui, "llc-fet", &mut th.fet));
            let path = &mut th.rectifiers[0];
            egui::CollapsingHeader::new(format!("{}: {}", device_name(Device::Rectifier, &s, &sw), path.mount.name())).id_salt("llc-path-rect").show(ui, |ui| Self::path_editor(ui, "llc-rect", path));
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own.");
        });

        ui.separator();
        self.llc_loss_sweeps(ui);
        ui.separator();
        let problems = self.llc_losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    /// Losses by group and efficiency against Vin (at the slider's load) and against load (at the slider's Vin).
    fn llc_loss_sweeps(&self, ui: &mut egui::Ui) {
        const N: usize = 21;
        let (vin, load) = (self.vin, self.load);
        let s = self.llc_fed();
        let caps = self.llc_caps_build();
        let parts = self.llc_parts(&caps);
        let at = |v: f64, x: f64| lb::budget(&s, &parts, v, x);
        let key = crate::memo::with_point(crate::memo::fingerprint(&(self.llc_feed_key_all(), format!("{:?}", s.extra))), vin, load);
        let (by_vin, by_load): (Vec<(f64, Budget)>, Vec<(f64, Budget)>) = self.memo.get("llc_loss_sweeps", key, || {
            let keep = |b: &Budget| !b.point.no_solution;
            let by_vin = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).filter(|q| keep(&q.1)).collect();
            let by_load = (0..N).map(|i| 0.05 + 0.95 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).filter(|q| keep(&q.1)).collect();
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
            let (ui, link) = (&mut cols[0], egui::Id::unique("llc-bud-vin"));
            ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
            plot_frame("llc-bud-loss-vin", link, 180.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
            plot_frame_auto("llc-bud-eff-vin", link, 140.0, "Vin (V)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_vin, vin));
            let (ui, link) = (&mut cols[1], egui::Id::unique("llc-bud-load"));
            ui.label(format!("Against load, at Vin {vin} V"));
            plot_frame("llc-bud-loss-load", link, 180.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
            plot_frame_auto("llc-bud-eff-load", link, 140.0, "Load (%)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_load, load * 100.0));
        });
        ui.small("Between the solved points the fed-back losses are interpolated on a grid (5 input voltages, 7 loads from 10 %); the sliders' point is solved exactly.");
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Status, Tab};
    use opd_core::llc::Secondary;
    use opd_core::topology::Topology;

    /// Solve the feedback as the frames do, until nothing moves; the tank then carries what it finds at the corners.
    pub(crate) fn solved(app: &mut App, t: Topology) {
        app.feedback = true;
        let mut passes = 0;
        loop {
            app.sync_llc();
            app.sync_llc_xf();
            let key = app.llc_feed_key().expect("ready");
            if app.llc_extra.as_ref().is_some_and(|f| f.key == key) {
                break;
            }
            app.llc_refresh_feedback(key);
            passes += 1;
            assert!(passes < 8, "{t:?}: the suggestions and the losses do not settle");
        }
        let s = app.llc_fed();
        assert!(s.extra.is_some(), "{t:?}");
        for vin in [s.vin_min, s.vin_max] {
            let b = app.llc_budget_at(vin, 1.0);
            assert!(lb::balanced(&b), "{t:?} {vin}: carries {} needs {}", b.p_extra_used, b.p_extra_needed);
            assert!(b.efficiency > 0.8 && b.efficiency < 0.995, "{t:?} {vin}: eff {}", b.efficiency);
        }
    }

    /// 360-420 V → 24 V / 12.5 A in both bridges and rectifiers: the feedback solves; tab 6 has no problems with a good heat path; a hot main FET is flagged; the frequency falls with the loss on the path; the tab draws.
    #[test]
    fn llc_tab_6() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let mut app = crate::stage_llc_tab::tests::design(t);
                app.llc.secondary = sec;
                app.vin = app.spec.vin_min;
                app.thermal.rectifiers = vec![opd_core::budget::Path::free_air(10.0, 125.0)];
                app.thermal.fet = opd_core::budget::Path::free_air(10.0, 125.0);
                solved(&mut app, t);
                assert!(app.llc_losses_problems().is_empty(), "{t:?}/{sec:?}: {:?}", app.llc_losses_problems());
                assert_eq!(app.status(Tab::Losses), Status::Done, "{t:?}/{sec:?}");
                assert!(app.llc_problems().is_empty(), "{t:?}/{sec:?}: tab 2 with the losses: {:?}", app.llc_problems());
                let (fed, plain) = (opd_core::llc::operate(&app.llc_fed(), app.spec.vin_min, 1.0), opd_core::llc::operate(&app.llc_built(), app.spec.vin_min, 1.0));
                assert!(fed.fs < plain.fs, "{t:?}/{sec:?}: {} vs {}", fed.fs, plain.fs);
                let ctx = eframe::egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
                        eframe::egui::CentralPanel::default().show(ui, |ui| app.llc_losses_tab(ui));
                    });
                    out.textures_delta.clear();
                }
                app.thermal.fet.r_ja = 1000.0;
                let p = app.llc_losses_problems();
                assert!(p.iter().any(|x| x.starts_with("Main FET (each of") && x.contains("junction")), "{t:?}/{sec:?}: {p:?}");
                assert_eq!(app.status(Tab::Losses), Status::Problems);
            }
        }
    }

    /// With the transformer and inductor of tab 3 (when the core library is there): both are in the budget, the feedback settles, tabs 2-5 read the same stage.
    #[test]
    fn llc_tab_6_with_magnetics() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            let Some(mut app) = crate::xfmr_llc_tab::tests::app(t, "ETD39") else { return };
            app.thermal.rectifiers = vec![opd_core::budget::Path::free_air(10.0, 125.0)];
            app.thermal.fet = opd_core::budget::Path::free_air(10.0, 125.0);
            solved(&mut app, t);
            let vin = app.spec.vin_min;
            let b = app.llc_budget_at(vin, 1.0);
            assert!(b.transformer.is_some() && b.inductor.is_some(), "{t:?}");
            assert!(b.group(Group::Transformer) > 0.0 && b.group(Group::Inductor) > 0.0, "{t:?}");
            assert!(app.llc_losses_problems().is_empty(), "{t:?}: {:?}", app.llc_losses_problems());
            println!("{t:?} at {vin} V: losses {:.2} W, efficiency {:.2} %, f {:.1} kHz, problems {:?} {:?}", b.p_loss, b.efficiency * 100.0, b.point.fs * 1e-3, app.llc_magnetics_problems(), app.llc_problems());
        }
    }
}
