// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4, lower part: the output rectifiers, a diode or a synchronous rectifier (SR) per output, with both
//! losses side by side and a suggestion (`opd_core::rectifier`, `design/flyback_rectifiers.md`).

use eframe::egui;

use crate::help::Help;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::flyback::operate;
use opd_core::rectifier::{self as rect, Kind, Loss, Rectifier};
use opd_core::switching::Fet;

use crate::{eng, number, plot_frame, winding_colour, App};

pub fn problem_text(p: &rect::Problem, app: &App) -> String {
    let name = |k: &usize| app.spec.outputs.get(*k).map_or("?", |o| o.name.as_str());
    match p {
        rect::Problem::ReverseVoltage { output, vin, v, limit } => {
            format!("{} rectifier: reverse voltage {} at Vin {vin} V above the derated rating {}", name(output), eng(*v, "V"), eng(*limit, "V"))
        }
        rect::Problem::SrDrive { output } => format!("{} SR: gate drive not above the FET's Miller plateau", name(output)),
    }
}

/// SR FET list: your saved FETs, then the library (low-voltage parts are SR territory).
pub(crate) fn sr_picker(ui: &mut egui::Ui, id: usize, fet: &mut Fet, lists: [(&str, &[Fet]); 2], filter: &mut String) {
    let mut pick: Option<Fet> = None;
    egui::ComboBox::from_id_salt(("srfet", id)).width(320.0).selected_text(&fet.name).show_ui(ui, |ui| {
        ui.add(egui::TextEdit::singleline(filter).hint_text("Search name or package"));
        let q = filter.to_lowercase();
        for (title, list) in lists {
            ui.separator();
            ui.weak(title);
            for f in list.iter().filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q) || f.package.to_lowercase().contains(&q)) {
                let label = format!("{}  ({} V, {}, {})", f.name, f.vds_max, eng(f.rds_on, "Ω"), f.package);
                if ui.selectable_label(fet.name == f.name, label).clicked() {
                    pick = Some(f.clone());
                }
            }
        }
    });
    if let Some(f) = pick {
        *fet = f;
    }
}

impl App {
    /// One rectifier per output; a new output starts with a diode at its tab 1 Vf.
    pub(crate) fn sync_rectifiers(&mut self) {
        let n = self.spec.outputs.len();
        self.rects.truncate(n);
        while self.rects.len() < n {
            self.rects.push(Rectifier::new(&self.spec.outputs[self.rects.len()]));
        }
    }

    pub(crate) fn rect_problems(&self) -> Vec<rect::Problem> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let (spec, design) = self.stage();
        rect::check(&self.rects, &operate(&spec, &design, spec.vin_max, 1.0))
    }

    pub(crate) fn rectifiers_section(&mut self, ui: &mut egui::Ui) {
        self.sync_rectifiers();
        let (spec, design) = self.stage();
        let (vin, load) = (self.vin, self.load);
        let op = operate(&spec, &design, vin, load);
        let worst = operate(&spec, &design, spec.vin_min, 1.0);
        let high = operate(&spec, &design, spec.vin_max, 1.0);
        ui.strong("Output rectifiers: diode or synchronous rectifier (SR)");
        ui.small(format!(
            "Both are calculated for every output; the fitted one goes into the loss budget (tab 6). An SR is suggested \
             when it saves at least {:.0} % of the output's power and {} at Vin min, full load (GUESS thresholds).",
            rect::SR_MIN_SAVING * 100.0,
            eng(rect::SR_MIN_WATTS, "W")
        ));
        let lists_owned = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let mut new_vf: Option<(usize, f64)> = None;
        for (k, r) in self.rects.iter_mut().enumerate() {
            let (Some(o), Some(sec), Some(sec_w), Some(sec_h)) =
                (spec.outputs.get(k), op.secondaries.get(k), worst.secondaries.get(k), high.secondaries.get(k))
            else {
                continue;
            };
            ui.add_space(6.0);
            let sug = rect::suggest(r, sec_w, &worst, spec.fsw, o.vout);
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(winding_colour(k + 1), egui::RichText::new(format!("{} output", o.name)).strong());
                ui.radio_value(&mut r.kind, Kind::Diode, "Diode");
                ui.radio_value(&mut r.kind, Kind::Sync, "Synchronous (SR)");
                ui.separator();
                let what = if sug.kind == Kind::Sync { "SR" } else { "diode" };
                let text = if sug.saving >= 0.0 {
                    format!("Suggestion: {what} (SR saves {}, {:.1} % of the output power)", eng(sug.saving, "W"), sug.share * 100.0)
                } else {
                    format!("Suggestion: {what} (SR loses {} more)", eng(-sug.saving, "W"))
                };
                if r.kind == sug.kind {
                    ui.label(format!("✔ {text}"));
                } else {
                    ui.colored_label(egui::Color32::from_rgb(200, 140, 0), text);
                    if ui.small_button("Use it").clicked() {
                        r.kind = sug.kind;
                    }
                }
            });
            let (d, s) = rect::both(r, sec, &op, spec.fsw);
            let fitted = if r.kind == Kind::Sync { s } else { d };
            let rev = sec_h.v_diode_reverse.abs();
            ui.columns(3, |cols| {
                let ui = &mut cols[0];
                ui.weak(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
                egui::Grid::new(("rectcmp", k)).num_columns(3).striped(true).show(ui, |ui| {
                    for h in ["", "Diode", "SR"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    let mut row = |name: &str, f: &dyn Fn(&Loss) -> f64| {
                        ui.label(name);
                        ui.monospace(eng(f(&d), "W"));
                        ui.monospace(eng(f(&s), "W"));
                        ui.end_row();
                    };
                    row("Conduction", &|l| l.conduction);
                    row("Body diode (dead times)", &|l| l.body_diode);
                    row("Reverse recovery", &|l| l.recovery);
                    row("Output capacitance (SR)", &|l| l.coss);
                    row("Gate drive + controller", &|l| l.drive);
                    row("Total", &|l| l.total());
                    ui.label("Effective drop");
                    ui.monospace(eng(rect::effective_drop(&d, sec), "V"));
                    ui.monospace(eng(rect::effective_drop(&s, sec), "V"));
                    ui.end_row();
                    ui.label("Reverse voltage, Vin max");
                    for rating in [r.diode.v_rrm, r.sync.fet.vds_max] {
                        let colour = crate::derating_ui::limit_colour(ui, rev, r.derating * rating);
                        ui.colored_label(colour, egui::RichText::new(format!("{} / {}", eng(rev, "V"), eng(r.derating * rating, "V"))).monospace());
                    }
                    ui.end_row();
                });
                let drop = rect::effective_drop(&fitted, sec);
                ui.horizontal_wrapped(|ui| {
                    ui.small(format!("Tab 1 uses Vf {} for the turns ratio.", eng(o.vf, "V")));
                    if (drop - o.vf).abs() > 0.005 && ui.small_button(format!("Use {}", eng(drop, "V"))).help(
                        "Set the output's Vf on tab 1 to the fitted rectifier's effective drop at this operating point \
                         (changes the target turns ratio)",
                    ).clicked() {
                        new_vf = Some((k, (drop * 1000.0).round() / 1000.0));
                    }
                });

                let ui = &mut cols[1];
                ui.weak("Diode");
                ui.horizontal(|ui| {
                    if !diodes.is_empty() {
                        egui::ComboBox::from_id_salt(("diode-lib", k)).selected_text("From library").width(200.0).show_ui(ui, |ui| {
                            for (d, pkg, _) in &diodes {
                                let label = format!("{}  ({:.0} V, V_F {}, {})", d.name, d.v_rrm, eng(d.vf, "V"), pkg);
                                if ui.selectable_label(r.diode.name == d.name, label).clicked() {
                                    r.diode = d.clone();
                                }
                            }
                        });
                    }
                    if let Some(db) = &db {
                        if ui.small_button("Save to library").help("Keep this diode (name and values) in the component library as yours").clicked() {
                            let _ = db.borrow_mut().save_user_diode(&r.diode);
                        }
                    }
                });
                egui::Grid::new(("diode", k)).num_columns(2).striped(true).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut r.diode.name);
                    ui.end_row();
                    number(ui, "V_F (fixed part)", &mut r.diode.vf, 1.0, "V");
                    number(ui, "Slope resistance r_d", &mut r.diode.rd, 1e3, "mΩ");
                    number(ui, "Q_rr (0 = Schottky)", &mut r.diode.qrr, 1e9, "nC");
                    number(ui, "V_RRM", &mut r.diode.v_rrm, 1.0, "V");
                    number(ui, "Voltage derating", &mut r.derating, 100.0, "%");
                });

                let ui = &mut cols[2];
                ui.weak("SR FET and controller");
                let lists: [(&str, &[Fet]); 2] = [("Your FETs", &lists_owned.0), ("Library", &lists_owned.1)];
                sr_picker(ui, k, &mut r.sync.fet, lists, &mut self.sw.filter);
                let sr = &mut r.sync;
                egui::Grid::new(("sr", k)).num_columns(2).striped(true).show(ui, |ui| {
                    number(ui, "V_DS(max)", &mut sr.fet.vds_max, 1.0, "V");
                    number(ui, "R_DS(on) at 25 °C", &mut sr.fet.rds_on, 1e3, "mΩ");
                    number(ui, "R_DS(on) hot / 25 °C", &mut sr.rds_hot_factor, 1.0, "×");
                    number(ui, "Q_g (total)", &mut sr.fet.qg, 1e9, "nC");
                    number(ui, "V_SD (body diode)", &mut sr.fet.vsd, 1.0, "V");
                    number(ui, "Gate drive V_GS", &mut sr.vgs, 1.0, "V");
                    number(ui, "Dead time at turn-on", &mut sr.dead_on, 1e9, "ns");
                    number(ui, "Dead time at turn-off", &mut sr.dead_off, 1e9, "ns");
                    number(ui, "Controller consumption", &mut sr.p_controller, 1e3, "mW");
                });
            });
        }
        if let Some((k, vf)) = new_vf {
            self.spec.outputs[k].vf = vf;
        }
        ui.small(
            "Not modelled: the SR body diode's reverse recovery (CCM), diode junction capacitance and the \
             ringing at turn-off (snubbers), SR controller timing errors at light load. Starting parts are made-up values.",
        );
        ui.add_space(6.0);
        self.rectifier_plot(ui);
    }

    /// Diode (solid) and SR (dashed) total loss of every output against load, at the slider's Vin.
    fn rectifier_plot(&self, ui: &mut egui::Ui) {
        const N: usize = 41;
        let (spec, design) = self.stage();
        let vin = self.vin;
        let pts: Vec<(f64, opd_core::flyback::OperatingPoint)> =
            (0..N).map(|i| 0.05 + 0.95 * i as f64 / (N - 1) as f64).map(|l| (l * 100.0, operate(&spec, &design, vin, l))).collect();
        ui.label(format!("Rectifier losses against load at Vin {vin} V: diode solid, SR dashed"));
        plot_frame("rect-load", egui::Id::unique("rect-load"), 170.0, "Load (%)", "P (W)")
            .legend(egui_plot::Legend::default().position(egui_plot::Corner::LeftTop))
            .show(ui, |p| {
                for (k, (o, r)) in spec.outputs.iter().zip(&self.rects).enumerate() {
                    let curve = |sr: bool| -> Vec<[f64; 2]> {
                        pts.iter()
                            .filter_map(|(x, op)| {
                                let (d, s) = rect::both(r, op.secondaries.get(k)?, op, spec.fsw);
                                Some([*x, if sr { s.total() } else { d.total() }])
                            })
                            .collect()
                    };
                    let c = winding_colour(k + 1);
                    p.line(Line::new(format!("{} diode", o.name), curve(false)).color(c).width(1.5).allow_band(false));
                    p.line(Line::new(format!("{} SR", o.name), curve(true)).color(c).width(1.5).style(LineStyle::dashed_loose()).allow_band(false));
                }
                p.vline(VLine::new("Operating point", self.load * 100.0).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            });
    }
}
