// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 for the forward family (slice 3): the main switch (two in the two-switch stage) with its drive, the reset
//! part (reset diode(s) or the active clamp's clamp switch), and the two output rectifiers, each a diode or a
//! synchronous FET, with both losses side by side and a suggestion (`opd_core::fwd_switching`,
//! `design/forward_switching.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::forward::{self as fw, Spec, Variant};
use opd_core::fwd_switching::{self as fsw, Build, Position, Problem, RectLosses};
use opd_core::rectifier::{Diode, Kind, Loss, Rectifier, SR_MIN_SAVING, SR_MIN_WATTS};
use opd_core::switching::Fet;

use crate::help::Help;
use crate::rectifier_tab::sr_picker;
use crate::switching_tab::fet_fields;
use crate::{eng, number, plot_frame, winding_colour, App};

/// The switching build the user owns, and the search boxes of its FET pickers (main, clamp, rectifier, freewheel).
#[derive(Debug, Clone)]
pub struct FwdSwitching {
    pub build: Build,
    pub filters: [String; 4],
}

impl Default for FwdSwitching {
    fn default() -> Self {
        let s = Spec {
            variant: Variant::SingleSwitch,
            vin_min: 36.0,
            vin_max: 75.0,
            vout: 12.0,
            iout: 4.0,
            fsw: 200e3,
            vf: 0.5,
            ripple: 0.3,
            n: 1.0,
            lm: 200e-6,
            n_reset: 1.0,
            extra: None,
        };
        FwdSwitching { build: Build::new(&s), filters: Default::default() }
    }
}

fn reset_part(v: Variant) -> &'static str {
    match v {
        Variant::SingleSwitch => "Reset diode",
        Variant::TwoSwitch => "Reset diodes",
        Variant::ActiveClamp => "Clamp FET",
    }
}

pub fn problem_text(p: &Problem, v: Variant) -> String {
    let rating = |what: &str, vin: f64, x: f64, limit: f64| format!("{what} {} at Vin {vin} V above the derated rating {}", eng(x, "V"), eng(limit, "V"));
    match p {
        Problem::DriveCannotSwitch => "Gate drive cannot switch the main FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::VdsOverRating { vin, v: x, limit } => rating("Switch V_DS", *vin, *x, *limit),
        Problem::ResetOverRating { vin, v: x, limit } => rating(&format!("{}:", reset_part(v)), *vin, *x, *limit),
        Problem::ClampDrive => "Clamp FET: gate drive cannot switch it (needs VGS > Vmiller > VGS(th))".into(),
        Problem::RectifierOverRating { at, vin, v: x, limit } => rating(&format!("{}:", at.name()), *vin, *x, *limit),
        Problem::SyncDrive { at } => format!("{}: synchronous FET drive not above its Miller plateau", at.name()),
    }
}

impl App {
    /// Output inductance the stage runs at (tab 3's choice) and the stage as built, for tabs 4 on.
    fn fwd_sw_inputs(&self) -> (Spec, f64) {
        (self.fwd_fed(), self.ni_l_eff())
    }

    pub(crate) fn fwd_switching_problems(&self) -> Vec<String> {
        if !self.fwd_xf_ready() {
            return Vec::new();
        }
        let (s, l) = self.fwd_sw_inputs();
        let key = crate::memo::fingerprint(&(&s, l, &self.fwd_sw.build));
        let v = s.variant;
        self.memo.get("fwd_switching_problems", key, || fsw::check(&s, l, &self.fwd_sw.build).iter().map(|p| problem_text(p, v)).collect())
    }

    pub(crate) fn fwd_switching_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: switches, reset and rectifiers", self.topology.name()));
        if !self.fwd_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        let (s, l) = self.fwd_sw_inputs();
        let v = s.variant;
        let (vin, load) = (self.vin, self.load);
        let lists = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let library: Vec<Fet> = lists.0.iter().chain(&lists.1).cloned().collect();
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let st = &mut self.fwd_sw;
        let p = fw::operate(&s, l, vin, load);
        let r = fsw::evaluate(&s, &st.build, &p);
        let at = format!("At Vin {vin} V, {:.0} % load", load * 100.0);

        let mut save = false;
        let sw_message = self.sw.message.clone();
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(match v {
                Variant::TwoSwitch => "Main FETs (two: high and low side, the same part)",
                _ => "Main FET (low side)",
            });
            sr_picker(ui, 10, &mut st.build.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filters[0]);
            fet_fields(ui, "fwd-fet", &mut st.build.fet, &library);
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
            egui::Grid::new("fwd-drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "V_DS derating", &mut b.derating, 100.0, "%");
            });
            if v == Variant::TwoSwitch {
                ui.small("The high-side FET needs a floating drive (bootstrap or gate transformer): not modelled.");
            }

            let ui = &mut cols[1];
            ui.strong(&at);
            egui::Grid::new("fwd-swres").num_columns(2).striped(true).show(ui, |ui| {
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
                let each = if v == Variant::TwoSwitch { " (each: half of Vin)" } else { " (settled after the reset)" };
                row("V_DS at turn-on", format!("{}{each}", eng(r.v_on, "V")));
                let (t, c) = crate::derating_ui::limit_line(r.v_off, b.derating * b.fet.vds_max);
                flag.set(c);
                row("V_DS off-state", t);
            });
            ui.add_space(6.0);
            egui::Grid::new("fwd-swloss").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, x: f64, strong: bool| {
                    if strong { ui.strong(a) } else { ui.label(a) };
                    ui.monospace(eng(x, "W"));
                    ui.end_row();
                };
                let each = if r.switches == 2 { " (each)" } else { "" };
                row(&format!("FET conduction{each}"), r.p_cond, false);
                row(&format!("FET turn-on{each}"), r.p_on, false);
                row(&format!("FET turn-off{each}"), r.p_off, false);
                row(&format!("C_oss{each}"), r.p_coss, false);
                if b.freewheel.kind == Kind::Diode {
                    row(&format!("Freewheeling diode recovery (in the FET){each}"), r.p_recovery, false);
                }
                row(&format!("FET total{each}"), r.p_fet, true);
                row("Gate drive (in the driver)", r.p_driver, false);
                row(reset_part(v), r.reset.total(), false);
                row("Rectifier + freewheeling rectifier (fitted)", r.rect.fitted.total() + r.free.fitted.total(), false);
                row("All of tab 4", r.total(), true);
            });
        });

        if save {
            self.sw.save_fet(st.build.fet.clone());
        }
        ui.separator();
        reset_section(ui, v, &p, &r, st, &lists, &diodes, &db);
        ui.separator();
        ui.heading("Output rectifiers");
        ui.small(format!(
            "Each is a diode or a synchronous FET. A FET is suggested when it saves at least {:.0} % of the output power and {} at \
             Vin min or max, full load (GUESS thresholds, as for the flyback outputs). The power stage (tab 2) keeps the tab 1 Vf \
             for now; synchronous FETs are taken to run with diode emulation (W8).",
            SR_MIN_SAVING * 100.0,
            eng(SR_MIN_WATTS, "W")
        ));
        for (k, pos) in [Position::Rectifier, Position::Freewheel].into_iter().enumerate() {
            let g = fsw::suggest(&s, l, &st.build, pos);
            let (rect, losses, filter) = match pos {
                Position::Rectifier => (&mut st.build.rectifier, &r.rect, &mut st.filters[2]),
                Position::Freewheel => (&mut st.build.freewheel, &r.free, &mut st.filters[3]),
            };
            ui.add_space(6.0);
            let what = match pos {
                Position::Rectifier => "Rectifier (in series with the secondary, conducts while the switch is on)",
                Position::Freewheel => "Freewheeling rectifier (carries the output inductor current while the switch is off)",
            };
            ui.strong(what);
            rect_block(ui, k, &at, rect, losses, &g, &lists, filter, &diodes, &db);
        }
        ui.small("Not modelled: the synchronous FETs' body-diode recovery, diode junction capacitance, the leakage spike (W5) and snubbers. Starting parts are made-up values.");
        ui.separator();
        plots(ui, &s, l, &st.build, vin, load);
        ui.separator();
        let problems = self.fwd_switching_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// The reset diode(s) or the clamp FET: its data, current, voltage and losses.
#[allow(clippy::too_many_arguments)]
fn reset_section(
    ui: &mut egui::Ui,
    v: Variant,
    p: &fw::Point,
    r: &fsw::Result,
    st: &mut FwdSwitching,
    lists: &(Vec<Fet>, Vec<Fet>),
    diodes: &[(Diode, String, String)],
    db: &Option<crate::components::Shared>,
) {
    ui.heading(match v {
        Variant::SingleSwitch => "Reset diode (in series with the reset winding)",
        Variant::TwoSwitch => "Reset diodes (two, from the primary's ends back to the input)",
        Variant::ActiveClamp => "Clamp FET (with the clamp capacitor across the primary)",
    });
    let b = &mut st.build;
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        if v == Variant::ActiveClamp {
            sr_picker(ui, 11, &mut b.clamp.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filters[1]);
            let c = &mut b.clamp;
            egui::Grid::new("fwd-clamp").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "V_DS(max)", &mut c.fet.vds_max, 1.0, "V");
                number(ui, "R_DS(on) at 25 °C", &mut c.fet.rds_on, 1e3, "mΩ");
                number(ui, "R_DS(on) hot / 25 °C", &mut c.rds_hot_factor, 1.0, "×");
                number(ui, "Q_g (total)", &mut c.fet.qg, 1e9, "nC");
                number(ui, "Q_gd", &mut c.fet.qgd, 1e9, "nC");
                number(ui, "V_SD (body diode)", &mut c.fet.vsd, 1.0, "V");
                number(ui, "Gate drive V_GS", &mut c.vgs, 1.0, "V");
                number(ui, "Body diode time before it turns on", &mut c.dead_on, 1e9, "ns");
            });
            ui.small("Driven with the main FET's gate resistance, in antiphase with a dead time; a high-side clamp needs a floating drive (not modelled).");
        } else {
            diode_editor(ui, "fwd-reset", &mut b.reset_diode, diodes, db);
            ui.small("The reset current falls to zero before the switch turns on again: no recovery loss (W9).");
        }
        egui::Grid::new("fwd-reset-derate").num_columns(2).show(ui, |ui| {
            number(ui, "Voltage derating", &mut b.reset_derating, 100.0, "%");
        });

        let ui = &mut cols[1];
        egui::Grid::new("fwd-reset-res").num_columns(2).striped(true).show(ui, |ui| {
            let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
            let mut row = |a: &str, x: String| {
                ui.label(a);
                match flag.take() {
                    Some(c) => ui.colored_label(c, egui::RichText::new(x).monospace()),
                    None => ui.monospace(x),
                };
                ui.end_row();
            };
            let each = if v == Variant::TwoSwitch { " (each)" } else { "" };
            row(&format!("Current peak / avg / RMS{each}"), format!("{} / {} / {}", eng(p.reset.max, "A"), eng(p.reset.avg, "A"), eng(p.reset.rms, "A")));
            let rating = if v == Variant::ActiveClamp { b.clamp.fet.vds_max } else { b.reset_diode.v_rrm };
            let kind = if v == Variant::ActiveClamp { "off-state" } else { "reverse" };
            let (t, c) = crate::derating_ui::limit_line(p.v_reset, b.reset_derating * rating);
            flag.set(c);
            row(&format!("Voltage ({kind})"), t);
            let both = if v == Variant::TwoSwitch { " (both)" } else { "" };
            row(&format!("Conduction{both}"), eng(r.reset.conduction, "W"));
            if v == Variant::ActiveClamp {
                row("Body diode before turn-on", eng(r.reset.body_diode, "W"));
                row("Turn-off at I_m/2", eng(r.reset.switching, "W"));
                row("Turn-on", "0 W (its body diode conducts first)".into());
                row("Gate drive (in the driver)", eng(r.reset.drive, "W"));
                row("Clamp capacitor voltage", eng(p.v_clamp, "V"));
            }
            row("Total", eng(r.reset.total(), "W"));
        });
    });
}

/// One output rectifier: the choice with the suggestion, both losses side by side, and both parts' data.
#[allow(clippy::too_many_arguments)]
fn rect_block(
    ui: &mut egui::Ui,
    k: usize,
    at: &str,
    rect: &mut Rectifier,
    r: &RectLosses,
    g: &fsw::Suggestion,
    lists: &(Vec<Fet>, Vec<Fet>),
    filter: &mut String,
    diodes: &[(Diode, String, String)],
    db: &Option<crate::components::Shared>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut rect.kind, Kind::Diode, "Diode");
        ui.radio_value(&mut rect.kind, Kind::Sync, "Synchronous FET").help("Runs with diode emulation (it stops at zero current), as most synchronous controllers do");
        ui.separator();
        let what = if g.kind == Kind::Sync { "synchronous FET" } else { "diode" };
        let text = if g.saving >= 0.0 {
            format!("Suggestion: {what} (the FET saves {}, {:.1} % of the output power, at Vin {} V)", eng(g.saving, "W"), g.share * 100.0, g.vin)
        } else {
            format!("Suggestion: {what} (the FET loses {} more)", eng(-g.saving, "W"))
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
        ui.weak(at);
        egui::Grid::new(("fwd-rectcmp", k)).num_columns(3).striped(true).show(ui, |ui| {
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
        if k == 1 {
            ui.small("A freewheeling diode's recovery charge costs the main switch as much again (its turn-on).");
        }

        let ui = &mut c[1];
        ui.weak("Diode");
        diode_editor(ui, &format!("fwd-rect-{k}"), &mut rect.diode, diodes, db);

        let ui = &mut c[2];
        ui.weak("Synchronous FET");
        sr_picker(ui, 12 + k, &mut rect.sync.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], filter);
        let sr = &mut rect.sync;
        egui::Grid::new(("fwd-sync", k)).num_columns(2).striped(true).show(ui, |ui| {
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
        egui::Grid::new(("fwd-rect-derate", k)).num_columns(2).show(ui, |ui| {
            number(ui, "Voltage derating", &mut rect.derating, 100.0, "%");
        });
    });
}

/// A diode's data, with a pick from the component library and a save to it.
pub(crate) fn diode_editor(ui: &mut egui::Ui, salt: &str, d: &mut Diode, diodes: &[(Diode, String, String)], db: &Option<crate::components::Shared>) {
    ui.horizontal(|ui| {
        if !diodes.is_empty() {
            egui::ComboBox::from_id_salt((salt, "lib")).selected_text("From library").width(200.0).show_ui(ui, |ui| {
                for (x, pkg, _) in diodes {
                    let label = format!("{}  ({:.0} V, V_F {}, {})", x.name, x.v_rrm, eng(x.vf, "V"), pkg);
                    if ui.selectable_label(d.name == x.name, label).clicked() {
                        *d = x.clone();
                    }
                }
            });
        }
        if let Some(db) = db {
            if ui.small_button("Save to library").help("Keep this diode (name and values) in the component library as yours").clicked() {
                let _ = db.borrow_mut().save_user_diode(d);
            }
        }
    });
    egui::Grid::new((salt, "diode")).num_columns(2).striped(true).show(ui, |ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut d.name);
        ui.end_row();
        number(ui, "V_F (fixed part)", &mut d.vf, 1.0, "V");
        number(ui, "Slope resistance r_d", &mut d.rd, 1e3, "mΩ");
        number(ui, "Q_rr (0 = Schottky)", &mut d.qrr, 1e9, "nC");
        number(ui, "V_RRM", &mut d.v_rrm, 1.0, "V");
    });
}

/// Losses against Vin (at the slider's load) and against load (at the slider's Vin), and the off-state voltages.
fn plots(ui: &mut egui::Ui, s: &Spec, l: f64, b: &Build, vin: f64, load: f64) {
    const N: usize = 41;
    let at = |v: f64, x: f64| {
        let p = fw::operate(s, l, v, x);
        (fsw::evaluate(s, b, &p), p.v_reset)
    };
    let by_vin: Vec<(f64, (fsw::Result, f64))> = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
    let by_load: Vec<(f64, (fsw::Result, f64))> = (0..N).map(|i| 0.02 + 0.98 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).collect();
    let curve = |pts: &[(f64, (fsw::Result, f64))], f: &dyn Fn(&fsw::Result) -> f64| -> Vec<[f64; 2]> { pts.iter().map(|(x, r)| [*x, f(&r.0)]).collect() };
    let text = ui.visuals().text_color();
    let reset = reset_part(s.variant);
    let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, (fsw::Result, f64))], mark: f64| {
        let line = |name: &str, f: &dyn Fn(&fsw::Result) -> f64| Line::new(name, curve(pts, f)).allow_band(false);
        let k = |r: &fsw::Result| r.switches as f64;
        p.line(line("Total", &|r| r.total()).color(text).width(2.0));
        p.line(line("Switch conduction", &|r| k(r) * r.p_cond).color(winding_colour(0)).width(1.5));
        p.line(line("Switching, C_oss, recovery", &|r| k(r) * (r.p_on + r.p_off + r.p_coss + r.p_recovery)).color(winding_colour(1)).width(1.5));
        p.line(line(reset, &|r| r.reset.total()).color(winding_colour(3)).width(1.5));
        p.line(line("Output rectifiers", &|r| r.rect.fitted.total() + r.free.fitted.total()).color(winding_colour(2)).width(1.5).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let limit = b.derating * b.fet.vds_max;
    let volts = |p: &mut egui_plot::PlotUi, mark: f64| {
        let v: Vec<[f64; 2]> = by_vin.iter().map(|(x, r)| [*x, r.0.v_off]).collect();
        p.line(Line::new("Switch V_DS", v).color(egui::Color32::from_rgb(200, 90, 40)).width(2.0).allow_band(false));
        let vr: Vec<[f64; 2]> = by_vin.iter().map(|(x, r)| [*x, r.1]).collect();
        p.line(Line::new(reset, vr).color(winding_colour(3)).width(1.5).allow_band(false).style(LineStyle::dashed_loose()));
        p.hline(HLine::new("Switch derated rating", limit).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
    ui.strong("Losses and voltages");
    ui.columns(2, |cols| {
        let (ui, link) = (&mut cols[0], egui::Id::unique("fsw-vin"));
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("fsw-loss-vin", link, 170.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
        plot_frame("fsw-v-vin", link, 140.0, "Vin (V)", "V (V)").legend(left_legend()).show(ui, |p| volts(p, vin));
        let ui = &mut cols[1];
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("fsw-loss-load", egui::Id::unique("fsw-load"), 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::{App, Status, Tab};
    use opd_core::rectifier::Kind;
    use opd_core::topology::Topology;

    pub(crate) fn app(t: Topology) -> App {
        let mut app = App::new(None);
        app.topology = t;
        app.spec.vin_min = 36.0;
        app.spec.vin_max = 75.0;
        app.spec.fsw = 200e3;
        app.spec.ripple = 0.3;
        app.spec.dmax = t.forward_variant().unwrap().default_dmax();
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 4.0;
        app.spec.outputs[0].vf = 0.5;
        app.spec.main = 0;
        app.vin = 48.0;
        app.sync_fwd();
        app
    }

    /// 36-75 V → 12 V / 4 A in each forward stage with the made-up parts: tab 4 has no problems and is done; a 100 V
    /// switch is flagged (above 80 V at Vin max); the choice survives save and open.
    #[test]
    fn forward_tab_4() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = app(t);
            assert!(app.fwd_switching_problems().is_empty(), "{t:?}: {:?}", app.fwd_switching_problems());
            assert_eq!(app.status(Tab::Switching), Status::Done, "{t:?}");
            app.fwd_sw.build.fet.vds_max = 60.0;
            let p = app.fwd_switching_problems();
            assert!(p.iter().any(|x| x.starts_with("Switch V_DS") && x.contains("Vin 75 V")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Switching), Status::Problems);
            app.fwd_sw.build.freewheel.kind = Kind::Sync;
            app.fwd_sw.build.rg = 3.3;
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.fwd_sw.build, app.fwd_sw.build, "{t:?}");
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 4 for each forward stage draws without a panic (headless), with diodes and with synchronous FETs.
    #[test]
    fn tab_4_draws() {
        for t in [opd_core::topology::Topology::ForwardSingle, opd_core::topology::Topology::ForwardTwoSwitch, opd_core::topology::Topology::ForwardActiveClamp] {
            let mut app = super::tests::app(t);
            for sync in [false, true] {
                let kind = if sync { opd_core::rectifier::Kind::Sync } else { opd_core::rectifier::Kind::Diode };
                app.fwd_sw.build.rectifier.kind = kind;
                app.fwd_sw.build.freewheel.kind = kind;
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| app.fwd_switching_tab(ui));
                    });
                    out.textures_delta.clear();
                }
            }
        }
    }
}

