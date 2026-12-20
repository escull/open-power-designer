// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 for the bridge family (slice 5): the main FETs (two or four, one part) with their drive, the push-pull's leakage-spike
//! clamp, and the secondary rectifier diodes, each a diode or a synchronous FET, with both losses side by side and a suggestion
//! (`opd_core::bridge_switching`, `design/bridge_switching.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::bridge::{self as br, Secondary, Spec, Variant};
use opd_core::bridge_switching::{self as bsw, Build, Problem};
use opd_core::rectifier::{Kind, Loss, SR_MIN_SAVING, SR_MIN_WATTS};
use opd_core::switching::Fet;

use crate::fwd_switching_tab::diode_editor;
use crate::help::Help;
use crate::rectifier_tab::sr_picker;
use crate::switching_tab::fet_fields;
use crate::{eng, number, plot_frame, winding_colour, App};

/// The switching build the user owns, and the search boxes of its FET pickers (main, rectifier).
#[derive(Debug, Clone)]
pub struct BridgeSwitching {
    pub build: Build,
    pub filters: [String; 2],
}

impl Default for BridgeSwitching {
    fn default() -> Self {
        BridgeSwitching { build: Build::new(&br::Spec::starter(Variant::PushPull, Secondary::CenterTap)), filters: Default::default() }
    }
}

pub fn problem_text(p: &Problem, v: Variant) -> String {
    let rating = |what: &str, vin: f64, x: f64, limit: f64| format!("{what} {} at Vin {vin} V above the derated rating {}", eng(x, "V"), eng(limit, "V"));
    match p {
        Problem::DriveCannotSwitch => "Gate drive cannot switch the main FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::VdsOverRating { vin, v: x, limit } => {
            let hint = if v == Variant::PushPull { " (push-pull: 2·Vin plus the leakage spike; a clamp or a lower leakage lowers it)" } else { "" };
            format!("{}{hint}", rating("Switch V_DS", *vin, *x, *limit))
        }
        Problem::RectifierOverRating { vin, v: x, limit } => rating("Rectifier:", *vin, *x, *limit),
        Problem::SyncDrive => "Rectifier: synchronous FET drive not above its Miller plateau".into(),
        Problem::CossAboveCeq { fet, c_eq } => format!("The FET's Coss ({}) is above the effective Coss tab 2 uses for the zero-voltage transitions ({}, FET plus stray): raise it on tab 2 or the zero-voltage numbers are optimistic", eng(*fet, "F"), eng(*c_eq, "F")),
    }
}

impl App {
    /// The stage as built (tab 3) and the output inductance tab 3's choice runs at, for tabs 4 on.
    fn bridge_sw_inputs(&self) -> (Spec, f64) {
        (self.bridge_fed(), self.ni_l_eff())
    }

    pub(crate) fn bridge_switching_problems(&self) -> Vec<String> {
        if !self.bridge_xf_ready() {
            return Vec::new();
        }
        let (s, l) = self.bridge_sw_inputs();
        let key = crate::memo::fingerprint(&(&s, l, &self.bridge_sw.build));
        let v = s.variant;
        self.memo.get("bridge_switching_problems", key, || bsw::check(&s, l, &self.bridge_sw.build).iter().map(|p| problem_text(p, v)).collect())
    }

    pub(crate) fn bridge_switching_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: switches and rectifiers", self.topology.name()));
        if !self.bridge_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        let (s, l) = self.bridge_sw_inputs();
        let v = s.variant;
        let (vin, load) = (self.vin, self.load);
        let lists = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let library: Vec<Fet> = lists.0.iter().chain(&lists.1).cloned().collect();
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let st = &mut self.bridge_sw;
        let p = br::operate(&s, l, vin, load);
        let r = bsw::evaluate(&s, &st.build, &p);
        let at = format!("At Vin {vin} V, {:.0} % load", load * 100.0);
        let k = r.switches;

        let mut save = false;
        let sw_message = self.sw.message.clone();
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Main FETs ({k}, the same part)"));
            sr_picker(ui, 10, &mut st.build.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filters[0]);
            fet_fields(ui, "bsw-fet", &mut st.build.fet, &library);
            ui.horizontal(|ui| {
                let saved = lists.0.iter().any(|f| f.name == st.build.fet.name);
                if ui.add_enabled(db.is_some(), egui::Button::new(if saved { "Replace in my list" } else { "Save to my list" })).clicked() {
                    save = true;
                }
            });
            ui.small(&sw_message);
            ui.add_space(6.0);
            ui.strong("Gate drive and ratings");
            let b = &mut st.build;
            egui::Grid::new("bsw-drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "V_DS derating", &mut b.derating, 100.0, "%");
            });
            ui.small(match v {
                Variant::PushPull => "Both FETs are low side. Dead time: set on tab 2 (the controller leaves the zero-voltage interval between the pulses).",
                Variant::HalfBridge => "The high-side FET needs a floating drive (bootstrap or gate transformer): not modelled.",
                Variant::FullBridge => "The two high-side FETs need floating drives (bootstrap or gate transformers): not modelled.",
                Variant::PhaseShifted => "The two high-side FETs need floating drives: not modelled. Dead time: set on tab 2; the turn-on loss when a leg loses zero-voltage switching is charged below.",
            });

            let ui = &mut cols[1];
            ui.strong(&at);
            egui::Grid::new("bsw-swres").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, x: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(x).monospace()),
                        None => ui.monospace(x),
                    };
                    ui.end_row();
                };
                match r.times {
                    Some(t) => {
                        row("Rise / fall time", format!("{} / {}", eng(t.t_rise, "s"), eng(t.t_fall, "s")));
                        row("Peak gate current", eng(t.i_gate_peak, "A"));
                    }
                    None => row("Switching times", "drive cannot switch".into()),
                }
                let soft = if r.i_on < 0.0 { " (negative: no turn-on overlap)" } else { "" };
                row("I at turn-on / turn-off", format!("{} / {}{soft}", eng(r.i_on, "A"), eng(r.i_off, "A")));
                row("V_DS at turn-on", if s.variant == Variant::PhaseShifted { format!("{} (mean of both legs; zero where they switch softly)", eng(r.v_on, "V")) } else { format!("{} (the rail, hard switching)", eng(r.v_on, "V")) });
                row("V_DS at turn-off (with overshoot)", eng(r.v_off, "V"));
                let kind = if r.v_clamp > 0.0 { " (clamped)" } else { "" };
                let (t, c) = crate::derating_ui::limit_line(r.v_stress, b.derating * b.fet.vds_max);
                flag.set(c);
                row("V_DS off-state peak", format!("{t}{kind}"));
                if r.v_clamp > 0.0 {
                    row("  unclamped (tab 2)", eng(r.v_unclamped, "V"));
                }
            });
            ui.add_space(6.0);
            egui::Grid::new("bsw-swloss").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, x: f64, strong: bool| {
                    if strong { ui.strong(a) } else { ui.label(a) };
                    ui.monospace(eng(x, "W"));
                    ui.end_row();
                };
                row("FET conduction (each)", r.p_cond, false);
                row("FET turn-on (each)", r.p_on, false);
                row("FET turn-off (each)", r.p_off, false);
                row("C_oss (each)", r.p_coss, false);
                if b.rectifier.kind == Kind::Diode {
                    row("Rectifier diode recovery (in the FET, each)", r.p_recovery, false);
                }
                row("FET total (each)", r.p_fet, true);
                row("Gate drive (in the driver)", r.p_driver, false);
                if v == Variant::PushPull {
                    row("Leakage clamp (both)", k as f64 * r.p_clamp, false);
                }
                row("Rectifiers (fitted, all)", r.n_rect as f64 * r.rect.fitted.total(), false);
                row("All of tab 4", r.total(), true);
            });
        });
        if save {
            self.sw.save_fet(st.build.fet.clone());
        }
        ui.separator();
        if v == Variant::PushPull {
            ui.heading("Leakage-spike clamp (RC / RCD across each switch)");
            let b = &mut st.build;
            ui.columns(2, |cols| {
                let ui = &mut cols[0];
                ui.checkbox(&mut b.clamp_on, "Clamp the spike").help(
                    "Each switch blocks 2·Vin plus a spike from the leakage inductance (tab 2, B10). A clamp holds it at the dc level plus the margin below and absorbs the leakage energy ½·L·I² each turn-off: P = ½·L_leak·I_off²·f · Vc/(Vc − V_dc). Tighter clamp = lower switch voltage, more loss.",
                );
                egui::Grid::new("bsw-clamp").num_columns(2).show(ui, |ui| {
                    number(ui, "Clamp margin above 2·Vin", &mut b.clamp_margin, 100.0, "%");
                });
                ui.small("The clamp part (resistor, capacitor, diode) is sized from this voltage and the loss; its leakage L comes from tab 2.");
                let ui = &mut cols[1];
                egui::Grid::new("bsw-clamp-res").num_columns(2).striped(true).show(ui, |ui| {
                    let mut row = |a: &str, x: String| {
                        ui.label(a);
                        ui.monospace(x);
                        ui.end_row();
                    };
                    row("Unclamped off-state voltage", eng(r.v_unclamped, "V"));
                    row("Clamp voltage", if r.v_clamp > 0.0 { eng(r.v_clamp, "V") } else { "not acting".into() });
                    row("Loss per clamp", eng(r.p_clamp, "W"));
                    row("Leakage energy ½·L·I² per turn-off", eng(0.5 * s.l_leak * r.i_off.max(0.0).powi(2), "J"));
                });
            });
            ui.separator();
        }
        ui.heading(format!("Rectifier diodes ({}, the same part)", r.n_rect));
        ui.small(format!(
            "Each is a diode or a synchronous FET. A FET is suggested when it saves at least {:.0} % of the output power and {} at \
             Vin min or max, full load (GUESS thresholds, as for the flyback outputs). Synchronous FETs are taken to run with diode \
             emulation (Y6).",
            SR_MIN_SAVING * 100.0,
            eng(SR_MIN_WATTS, "W")
        ));
        let g = bsw::suggest(&s, l, &st.build);
        ui.add_space(6.0);
        rect_block(ui, &at, &mut st.build.rectifier, &r.rect, &g, &lists, &mut st.filters[1], &diodes, &db, "A diode's recovery charge costs the main FETs as much again (their turn-on), shared between them.");
        ui.small("Not modelled: the synchronous FETs' body-diode recovery, diode junction capacitance, the floating gate drives and (except for the phase-shifted bridge) zero-voltage switching. Starting parts are made-up values.");
        ui.separator();
        plots(ui, &s, l, &st.build, vin, load);
        ui.separator();
        let problems = self.bridge_switching_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// The rectifier: the choice with the suggestion, both losses side by side (each device), and both parts' data.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rect_block(
    ui: &mut egui::Ui,
    at: &str,
    rect: &mut opd_core::rectifier::Rectifier,
    r: &bsw::RectLosses,
    g: &bsw::Suggestion,
    lists: &(Vec<Fet>, Vec<Fet>),
    filter: &mut String,
    diodes: &[(opd_core::rectifier::Diode, String, String)],
    db: &Option<crate::components::Shared>,
    note: &str,
) {
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut rect.kind, Kind::Diode, "Diode");
        ui.radio_value(&mut rect.kind, Kind::Sync, "Synchronous FET").help("Runs with diode emulation (it stops at zero current), as most synchronous controllers do");
        ui.separator();
        let what = if g.kind == Kind::Sync { "synchronous FETs" } else { "diodes" };
        let text = if g.saving >= 0.0 {
            format!("Suggestion: {what} (the FETs save {}, {:.1} % of the output power, at Vin {} V)", eng(g.saving, "W"), g.share * 100.0, g.vin)
        } else {
            format!("Suggestion: {what} (the FETs lose {} more)", eng(-g.saving, "W"))
        };
        if rect.kind == g.kind {
            ui.label(format!("✔ {text}"));
        } else {
            ui.colored_label(egui::Color32::from_rgb(200, 140, 0), text);
            if ui.small_button("Use it").clicked() {
                rect.kind = g.kind;
            }
        }
    });
    ui.columns(3, |c| {
        let ui = &mut c[0];
        ui.weak(format!("{at} (each device)"));
        egui::Grid::new("bsw-rectcmp").num_columns(3).striped(true).show(ui, |ui| {
            ui.strong("");
            ui.strong("Diode");
            ui.strong("FET");
            ui.end_row();
            let mut row = |name: &str, f: &dyn Fn(&Loss) -> f64| {
                ui.label(name);
                ui.monospace(eng(f(&r.diode), "W"));
                ui.monospace(eng(f(&r.sync), "W"));
                ui.end_row();
            };
            row("Conduction", &|l| l.conduction);
            row("Body diode (dead times)", &|l| l.body_diode);
            row("Recovery (in the part)", &|l| l.recovery);
            row("Output capacitance (SR)", &|l| l.coss);
            row("Gate drive", &|l| l.drive);
            row("Total", &|l| l.total());
            ui.label("Reverse voltage");
            for rating in [rect.diode.v_rrm, rect.sync.fet.vds_max] {
                let colour = crate::derating_ui::limit_colour(ui, r.v_reverse, rect.derating * rating);
                ui.colored_label(colour, egui::RichText::new(eng(r.v_reverse, "V")).monospace());
            }
            ui.end_row();
            ui.label("Derated rating");
            for rating in [rect.diode.v_rrm, rect.sync.fet.vds_max] {
                ui.monospace(eng(rect.derating * rating, "V"));
            }
            ui.end_row();
        });
        ui.small(note);

        let ui = &mut c[1];
        ui.weak("Diode");
        diode_editor(ui, "bsw-rect", &mut rect.diode, diodes, db);

        let ui = &mut c[2];
        ui.weak("Synchronous FET");
        sr_picker(ui, 12, &mut rect.sync.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], filter);
        let sr = &mut rect.sync;
        egui::Grid::new("bsw-sync").num_columns(2).striped(true).show(ui, |ui| {
            number(ui, "V_DS(max)", &mut sr.fet.vds_max, 1.0, "V");
            number(ui, "R_DS(on) at 25 °C", &mut sr.fet.rds_on, 1e3, "mΩ");
            number(ui, "R_DS(on) hot / 25 °C", &mut sr.rds_hot_factor, 1.0, "×");
            number(ui, "Q_g (total)", &mut sr.fet.qg, 1e9, "nC");
            number(ui, "V_SD (body diode)", &mut sr.fet.vsd, 1.0, "V");
            number(ui, "Gate drive V_GS", &mut sr.vgs, 1.0, "V");
            number(ui, "Dead time before it turns on", &mut sr.dead_on, 1e9, "ns");
            number(ui, "Dead time after it turns off", &mut sr.dead_off, 1e9, "ns");
            number(ui, "Controller consumption", &mut sr.p_controller, 1e3, "mW");
        });
        egui::Grid::new("bsw-rect-derate").num_columns(2).show(ui, |ui| {
            number(ui, "Voltage derating", &mut rect.derating, 100.0, "%");
        });
    });
}

/// Losses against Vin (at the slider's load) and against load (at the slider's Vin), and the off-state voltage.
fn plots(ui: &mut egui::Ui, s: &Spec, l: f64, b: &Build, vin: f64, load: f64) {
    const N: usize = 41;
    let at = |v: f64, x: f64| bsw::evaluate(s, b, &br::operate(s, l, v, x));
    let by_vin: Vec<(f64, bsw::Result)> = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
    let by_load: Vec<(f64, bsw::Result)> = (0..N).map(|i| 0.02 + 0.98 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).collect();
    let curve = |pts: &[(f64, bsw::Result)], f: &dyn Fn(&bsw::Result) -> f64| -> Vec<[f64; 2]> { pts.iter().map(|(x, r)| [*x, f(r)]).collect() };
    let text = ui.visuals().text_color();
    let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, bsw::Result)], mark: f64| {
        let line = |name: &str, f: &dyn Fn(&bsw::Result) -> f64| Line::new(name, curve(pts, f)).allow_band(false);
        let k = |r: &bsw::Result| r.switches as f64;
        p.line(line("Total", &|r| r.total()).color(text).width(2.0));
        p.line(line("Switch conduction", &|r| k(r) * r.p_cond).color(winding_colour(0)).width(1.5));
        p.line(line("Switching, C_oss, recovery", &|r| k(r) * (r.p_on + r.p_off + r.p_coss + r.p_recovery)).color(winding_colour(1)).width(1.5));
        if s.variant == Variant::PushPull {
            p.line(line("Leakage clamp", &|r| k(r) * r.p_clamp).color(winding_colour(3)).width(1.5));
        }
        p.line(line("Rectifiers", &|r| r.n_rect as f64 * r.rect.fitted.total()).color(winding_colour(2)).width(1.5).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let limit = b.derating * b.fet.vds_max;
    let volts = |p: &mut egui_plot::PlotUi, mark: f64| {
        let v: Vec<[f64; 2]> = by_vin.iter().map(|(x, r)| [*x, r.v_stress]).collect();
        p.line(Line::new("Switch V_DS", v).color(egui::Color32::from_rgb(200, 90, 40)).width(2.0).allow_band(false));
        p.hline(HLine::new("Switch derated rating", limit).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
    ui.strong("Losses and voltages");
    ui.columns(2, |cols| {
        let (ui, link) = (&mut cols[0], egui::Id::unique("bsw-vin"));
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("bsw-loss-vin", link, 170.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
        plot_frame("bsw-v-vin", link, 140.0, "Vin (V)", "V (V)").legend(left_legend()).show(ui, |p| volts(p, vin));
        let ui = &mut cols[1];
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("bsw-loss-load", egui::Id::unique("bsw-load"), 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::{App, Status, Tab};
    use opd_core::bridge::Secondary;
    use opd_core::rectifier::Kind;
    use opd_core::topology::Topology;

    pub(crate) fn app(t: Topology, sec: Secondary) -> App {
        let mut app = App::new(None);
        app.topology = t;
        app.spec.vin_min = 36.0;
        app.spec.vin_max = 60.0;
        app.spec.fsw = 100e3;
        app.spec.ripple = 0.3;
        app.spec.dmax = t.bridge_variant().unwrap().default_dmax();
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 20.0;
        app.spec.outputs[0].vf = 0.5;
        app.spec.main = 0;
        app.vin = 48.0;
        app.bridge.secondary = sec;
        app.bridge.vs_mismatch = 0.0;
        if t == Topology::PhaseShiftedFullBridge {
            // What choosing the topology in the app starts from.
            let st = opd_core::bridge::Spec::starter(opd_core::bridge::Variant::PhaseShifted, sec);
            (app.bridge.dead_time, app.bridge.l_leak, app.bridge.c_node) = (st.dead_time, st.l_leak, st.c_node);
        }
        app.sync_bridge();
        app
    }

    /// 36-60 V → 12 V / 20 A in every bridge and secondary with the made-up parts: tab 4 has no problems and is done (the FET
    /// rating at the push-pull's clamped voltage); a 100 V switch is flagged; the choice survives save and open.
    #[test]
    fn bridge_tab_4() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                let mut app = app(t, sec);
                assert!(app.bridge_switching_problems().is_empty(), "{t:?}/{sec:?}: {:?}", app.bridge_switching_problems());
                assert_eq!(app.status(Tab::Switching), Status::Done, "{t:?}/{sec:?}");
                app.bridge_sw.build.fet.vds_max = 60.0;
                let p = app.bridge_switching_problems();
                assert!(p.iter().any(|x| x.starts_with("Switch V_DS") && x.contains("Vin 60 V")), "{t:?}/{sec:?}: {p:?}");
                assert_eq!(app.status(Tab::Switching), Status::Problems);
                app.bridge_sw.build.rectifier.kind = Kind::Sync;
                assert_eq!(app.bridge_r_fw().is_some(), t == Topology::PhaseShiftedFullBridge, "{t:?}/{sec:?}");
                app.bridge_sw.build.rg = 3.3;
                let mut other = App::new(None);
                let notes = other.apply_project(app.to_project());
                assert!(notes.is_empty(), "{notes:?}");
                assert_eq!(other.bridge_sw.build, app.bridge_sw.build, "{t:?}/{sec:?}");
            }
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 4 for each bridge draws without a panic (headless), with diodes and with synchronous FETs.
    #[test]
    fn tab_4_draws() {
        for t in [opd_core::topology::Topology::PushPull, opd_core::topology::Topology::HalfBridge, opd_core::topology::Topology::FullBridge] {
            for sec in opd_core::bridge::Secondary::ALL {
                let mut app = super::tests::app(t, sec);
                for sync in [false, true] {
                    app.bridge_sw.build.rectifier.kind = if sync { opd_core::rectifier::Kind::Sync } else { opd_core::rectifier::Kind::Diode };
                    let ctx = egui::Context::default();
                    for _ in 0..2 {
                        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                            egui::CentralPanel::default().show(ui, |ui| app.bridge_switching_tab(ui));
                        });
                        out.textures_delta.clear();
                    }
                }
            }
        }
    }
}
