// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 for the non-isolated topologies (slice 2): the main FET with its drive, and the rectifier, a diode or a
//! synchronous FET, with both losses side by side and a suggestion (`opd_core::ni_switching`,
//! `design/ni_switching.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::ni_switching::{self as nsw, Build, Problem};
use opd_core::nonisolated::{self as ni, Spec};
use opd_core::rectifier::{Kind, Loss, SR_MIN_SAVING, SR_MIN_WATTS};
use opd_core::switching::Fet;
use opd_core::topology::Topology;

use crate::help::Help;
use crate::rectifier_tab::sr_picker;
use crate::switching_tab::fet_fields;
use crate::{eng, number, plot_frame, winding_colour, App};

/// The switching build the user owns, and the search boxes of its pickers.
#[derive(Debug, Clone)]
pub struct NiSwitching {
    pub build: Build,
    pub filter: String,
    pub sync_filter: String,
}

impl Default for NiSwitching {
    fn default() -> Self {
        let s = Spec { topology: Topology::Buck, vin_min: 12.0, vin_max: 24.0, vout: 5.0, iout: 1.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None };
        NiSwitching { build: Build::new(&s), filter: String::new(), sync_filter: String::new() }
    }
}

pub fn problem_text(p: &Problem, topology: Topology) -> String {
    let rect = if topology == Topology::SyncBuck { "Low-side FET" } else { "Rectifier" };
    match p {
        Problem::DriveCannotSwitch => "Gate drive cannot switch the FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::VdsOverRating { vin, v, limit } => format!("Switch V_DS {} at Vin {vin} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
        Problem::RectifierOverRating { vin, v, limit } => {
            format!("{rect}: {} at Vin {vin} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V"))
        }
        Problem::SyncDrive => format!("{}: gate drive not above the FET's Miller plateau", if topology == Topology::SyncBuck { rect } else { "Synchronous FET" }),
    }
}

impl App {
    pub(crate) fn ni_switching_problems(&self) -> Vec<String> {
        self.memo.get("ni_switching_problems", self.ni_key(), || self.ni_switching_problems_now())
    }

    fn ni_switching_problems_now(&self) -> Vec<String> {
        if !self.ind_ready() {
            return Vec::new();
        }
        nsw::check(&self.ni_spec(), self.ni_l_eff(), &self.ni_sw.build).iter().map(|p| problem_text(p, self.topology)).collect()
    }

    pub(crate) fn ni_switching_tab(&mut self, ui: &mut egui::Ui) {
        let topology = self.topology;
        let sync_buck = topology == Topology::SyncBuck;
        let rect_name = if sync_buck { "low-side FET" } else { "rectifier" };
        ui.heading(format!("{}: switch and {rect_name}", topology.name()));
        if !self.ind_ready() {
            ui.label("Complete the requirements (tab 1) for this topology first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        let (s, l) = (self.ni_spec(), self.ni_l_eff());
        let (vin, load) = (self.vin, self.load);
        let lists = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let library: Vec<Fet> = lists.0.iter().chain(&lists.1).cloned().collect();
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let st = &mut self.ni_sw;
        let side = match topology {
            Topology::Boost => "low side",
            _ => "high side",
        };
        let mut save = false;
        let sw_message = self.sw.message.clone();
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Main FET ({side})"));
            sr_picker(ui, 0, &mut st.build.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filter);
            fet_fields(ui, "ni-fet", &mut st.build.fet, &library);
            ui.horizontal(|ui| {
                let saved = lists.0.iter().any(|f| f.name == st.build.fet.name);
                if ui.add_enabled(db.is_some(), egui::Button::new(if saved { "Replace in my list" } else { "Save to my list" })).clicked() {
                    save = true;
                }
            });
            ui.small(&sw_message);
            ui.add_space(6.0);
            ui.strong("Gate drive and ratings");
            if topology != Topology::Boost {
                let below = if topology == Topology::InvertingBuckBoost {
                    format!(" and down to about −{:.1} V when it is off", s.vout.abs() + s.vf)
                } else {
                    String::new()
                };
                ui.small(format!(
                    "High-side switch: its source swings with the switch node (from 0 V up to V_in{below}), so the gate must be driven to V_in + V_GS (up to {:.0} V above ground): a floating driver or a bootstrap supply (the parts are not in this model).",
                    s.vin_max + st.build.vgs
                ));
            }
            let b = &mut st.build;
            egui::Grid::new("ni-drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "V_DS derating", &mut b.derating, 100.0, "%");
            });

            let ui = &mut cols[1];
            ui.strong(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let p = ni::operate(&s, l, vin, load);
            let r = nsw::evaluate(&s, l, b, &p);
            egui::Grid::new("ni-swres").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                        None => ui.monospace(v),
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
                row("I at turn-on / turn-off", format!("{} / {}", eng(r.i_on, "A"), eng(r.i_off, "A")));
                let on_note = if r.soft {
                    " (soft: the negative current swings the node first)".to_string()
                } else if r.v_res < r.v_on {
                    format!(" (partly swung by the negative current in the dead time; {} without it)", eng(r.v_on, "V"))
                } else if !p.ccm {
                    " (DCM: the node is ringing down from the off-state voltage)".to_string()
                } else {
                    String::new()
                };
                row("V_DS at turn-on", format!("{}{on_note}", eng(r.v_res, "V")));
                let (t, c) = crate::derating_ui::limit_line(r.v_off, b.derating * b.fet.vds_max);
                flag.set(c);
                row("V_DS off-state", t);
            });
            ui.add_space(6.0);
            egui::Grid::new("ni-swloss").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, p: f64, strong: bool| {
                    if strong { ui.strong(a) } else { ui.label(a) };
                    ui.monospace(eng(p, "W"));
                    ui.end_row();
                };
                row("FET conduction", r.p_cond, false);
                row("FET turn-on", r.p_on, false);
                row("FET turn-off", r.p_off, false);
                row("C_oss (charged through the FET)", r.p_coss, false);
                if b.kind(topology) == Kind::Diode {
                    row("Diode recovery (in the FET)", r.p_recovery, false);
                }
                row("FET total", r.p_fet, true);
                row("Gate drive (in the driver)", r.p_driver, false);
                row(&format!("{} (fitted)", if sync_buck { "Low-side FET" } else { "Rectifier" }), r.rect.total(), false);
                row("Switch + drive + rectifier", r.total(), true);
            });
        });

        ui.separator();
        if save {
            self.sw.save_fet(st.build.fet.clone());
        }
        rectifier_section(ui, &s, l, vin, load, st, &lists, &diodes, &db);
        ui.separator();
        plots(ui, &s, l, &st.build, vin, load);
        ui.separator();
        let problems = self.ni_switching_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// Diode or synchronous FET: the choice with the suggestion, both losses side by side, and both parts' data.
#[allow(clippy::too_many_arguments)]
fn rectifier_section(
    ui: &mut egui::Ui,
    s: &Spec,
    l: f64,
    vin: f64,
    load: f64,
    st: &mut NiSwitching,
    lists: &(Vec<Fet>, Vec<Fet>),
    diodes: &[(opd_core::rectifier::Diode, String, String)],
    db: &Option<crate::components::Shared>,
) {
    let sync_buck = s.topology == Topology::SyncBuck;
    let b = &mut st.build;
    if sync_buck {
        ui.strong("Low-side FET (synchronous buck: always a FET)");
    } else {
        ui.strong("Rectifier: diode or synchronous FET");
        let g = nsw::suggest(s, l, b);
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut b.rectifier.kind, Kind::Diode, "Diode");
            ui.radio_value(&mut b.rectifier.kind, Kind::Sync, "Synchronous FET")
                .help("Runs with diode emulation (stays in DCM at light load), as most synchronous controllers do");
            ui.separator();
            let what = if g.kind == Kind::Sync { "synchronous FET" } else { "diode" };
            let text = if g.saving >= 0.0 {
                format!("Suggestion: {what} (the FET saves {}, {:.1} % of the output power, at Vin {} V)", eng(g.saving, "W"), g.share * 100.0, g.vin)
            } else {
                format!("Suggestion: {what} (the FET loses {} more)", eng(-g.saving, "W"))
            };
            if b.rectifier.kind == g.kind {
                ui.label(format!("✔ {text}"));
            } else {
                ui.colored_label(egui::Color32::from_rgb(200, 140, 0), text);
                if ui.small_button("Use it").clicked() {
                    b.rectifier.kind = g.kind;
                }
            }
        });
        ui.small(format!(
            "A synchronous FET is suggested when it saves at least {:.0} % of the output power and {} at Vin min or max, \
             full load (GUESS thresholds, as for the flyback outputs). The stage on tab 2 keeps the tab 1 Vf for now.",
            SR_MIN_SAVING * 100.0,
            eng(SR_MIN_WATTS, "W")
        ));
    }
    let p = ni::operate(s, l, vin, load);
    let r = nsw::evaluate(s, l, b, &p);
    let cols = if sync_buck { 2 } else { 3 };
    ui.columns(cols, |c| {
        let ui = &mut c[0];
        ui.weak(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
        egui::Grid::new("ni-rectcmp").num_columns(if sync_buck { 2 } else { 3 }).striped(true).show(ui, |ui| {
            ui.strong("");
            if !sync_buck {
                ui.strong("Diode");
            }
            ui.strong("FET");
            ui.end_row();
            let mut row = |name: &str, f: &dyn Fn(&Loss) -> f64| {
                ui.label(name);
                if !sync_buck {
                    ui.monospace(eng(f(&r.diode), "W"));
                }
                ui.monospace(eng(f(&r.sync), "W"));
                ui.end_row();
            };
            row("Conduction", &|l| l.conduction);
            row("Body diode (dead times)", &|l| l.body_diode);
            row("Recovery (in the part)", &|l| l.recovery);
            row("Gate drive", &|l| l.drive);
            row("Total", &|l| l.total());
            let rb = &b.rectifier;
            let ratings: Vec<f64> = if sync_buck { vec![rb.sync.fet.vds_max] } else { vec![rb.diode.v_rrm, rb.sync.fet.vds_max] };
            ui.label("Reverse voltage");
            for rating in &ratings {
                let colour = crate::derating_ui::limit_colour(ui, p.v_rectifier, rb.derating * rating);
                ui.colored_label(colour, egui::RichText::new(eng(p.v_rectifier, "V")).monospace());
            }
            ui.end_row();
            ui.label("Derated rating");
            for rating in &ratings {
                ui.monospace(eng(rb.derating * rating, "V"));
            }
            ui.end_row();
        });
        ui.small("The diode's recovery charge also costs the main FET as much again (its turn-on, table above).");

        let mut k = 1;
        if !sync_buck {
            let ui = &mut c[1];
            k = 2;
            ui.weak("Diode");
            let rb = &mut b.rectifier;
            ui.horizontal(|ui| {
                if !diodes.is_empty() {
                    egui::ComboBox::from_id_salt("ni-diode-lib").selected_text("From library").width(200.0).show_ui(ui, |ui| {
                        for (d, pkg, _) in diodes {
                            let label = format!("{}  ({:.0} V, V_F {}, {})", d.name, d.v_rrm, eng(d.vf, "V"), pkg);
                            if ui.selectable_label(rb.diode.name == d.name, label).clicked() {
                                rb.diode = d.clone();
                            }
                        }
                    });
                }
                if let Some(db) = db {
                    if ui.small_button("Save to library").help("Keep this diode (name and values) in the component library as yours").clicked() {
                        let _ = db.borrow_mut().save_user_diode(&rb.diode);
                    }
                }
            });
            egui::Grid::new("ni-diode").num_columns(2).striped(true).show(ui, |ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut rb.diode.name);
                ui.end_row();
                number(ui, "V_F (fixed part)", &mut rb.diode.vf, 1.0, "V");
                number(ui, "Slope resistance r_d", &mut rb.diode.rd, 1e3, "mΩ");
                number(ui, "Q_rr (0 = Schottky)", &mut rb.diode.qrr, 1e9, "nC");
                number(ui, "V_RRM", &mut rb.diode.v_rrm, 1.0, "V");
            });
        }
        let ui = &mut c[k];
        ui.weak(if sync_buck { "Low-side FET" } else { "Synchronous FET" });
        let rb = &mut b.rectifier;
        sr_picker(ui, 1, &mut rb.sync.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.sync_filter);
        let sr = &mut rb.sync;
        egui::Grid::new("ni-sync").num_columns(2).striped(true).show(ui, |ui| {
            number(ui, "V_DS(max)", &mut sr.fet.vds_max, 1.0, "V");
            number(ui, "R_DS(on) at 25 °C", &mut sr.fet.rds_on, 1e3, "mΩ");
            number(ui, "R_DS(on) hot / 25 °C", &mut sr.rds_hot_factor, 1.0, "×");
            number(ui, "Q_g (total)", &mut sr.fet.qg, 1e9, "nC");
            number(ui, "C_oss (effective)", &mut sr.fet.coss, 1e12, "pF");
            number(ui, "V_SD (body diode)", &mut sr.fet.vsd, 1.0, "V");
            number(ui, "Gate drive V_GS", &mut sr.vgs, 1.0, "V");
            number(ui, "Dead time before it turns on", &mut sr.dead_on, 1e9, "ns");
            number(ui, "Dead time after it turns off", &mut sr.dead_off, 1e9, "ns");
        });
        number_row(ui, "Voltage derating", &mut rb.derating);
    });
    ui.small(
        "Not modelled: the synchronous FET's body-diode recovery, a diode's junction capacitance, switch-node ringing \
         (snubbers) and the bootstrap supply. Starting parts are made-up values.",
    );
}

fn number_row(ui: &mut egui::Ui, label: &str, v: &mut f64) {
    egui::Grid::new(("ni-derate", label)).num_columns(2).show(ui, |ui| {
        number(ui, label, v, 100.0, "%");
    });
}

/// Losses against Vin (at the slider's load) and against load (at the slider's Vin), and the off-state voltages.
fn plots(ui: &mut egui::Ui, s: &Spec, l: f64, b: &Build, vin: f64, load: f64) {
    const N: usize = 41;
    let at = |v: f64, x: f64| nsw::evaluate(s, l, b, &ni::operate(s, l, v, x));
    let by_vin: Vec<(f64, nsw::Result)> =
        (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
    let by_load: Vec<(f64, nsw::Result)> = (0..N).map(|i| 0.02 + 0.98 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).collect();
    let curve = |pts: &[(f64, nsw::Result)], f: &dyn Fn(&nsw::Result) -> f64| -> Vec<[f64; 2]> { pts.iter().map(|(x, r)| [*x, f(r)]).collect() };
    let text = ui.visuals().text_color();
    let rect = if s.topology == Topology::SyncBuck { "Low-side FET" } else { "Rectifier" };
    let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, nsw::Result)], mark: f64| {
        let line = |name: &str, f: &dyn Fn(&nsw::Result) -> f64| Line::new(name, curve(pts, f)).allow_band(false);
        p.line(line("Total", &|r| r.total()).color(text).width(2.0));
        p.line(line("FET conduction", &|r| r.p_cond).color(winding_colour(0)).width(1.5));
        p.line(line("FET switching (on + off)", &|r| r.p_on + r.p_off).color(winding_colour(1)).width(1.5));
        p.line(line("C_oss + recovery", &|r| r.p_coss + r.p_recovery).color(winding_colour(3)).width(1.5));
        p.line(line(rect, &|r| r.rect.total()).color(winding_colour(2)).width(1.5).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let limit = b.derating * b.fet.vds_max;
    let volts = |p: &mut egui_plot::PlotUi, mark: f64| {
        let v: Vec<[f64; 2]> = by_vin.iter().map(|(x, r)| [*x, r.v_off]).collect();
        p.line(Line::new("Switch V_DS", v).color(egui::Color32::from_rgb(200, 90, 40)).width(2.0).allow_band(false));
        p.hline(HLine::new("Derated rating", limit).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
    ui.strong("Losses and switch voltage");
    ui.columns(2, |cols| {
        let (ui, link) = (&mut cols[0], egui::Id::unique("nsw-vin"));
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("nsw-loss-vin", link, 170.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
        plot_frame("nsw-v-vin", link, 140.0, "Vin (V)", "V (V)").legend(left_legend()).show(ui, |p| volts(p, vin));
        let ui = &mut cols[1];
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("nsw-loss-load", egui::Id::unique("nsw-load"), 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
    });
}
