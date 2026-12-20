// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 for the SEPIC (slice 6): the main FET with its drive and the output diode, with their losses and the stresses over the
//! input range (`opd_core::sepic_switching`, `design/sepic_switching.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::sepic::{self, Parts, Spec};
use opd_core::sepic_switching::{self as ssw, Problem};
use opd_core::switching::Fet;

use crate::help::Help;
use crate::rectifier_tab::sr_picker;
use crate::switching_tab::fet_fields;
use crate::{eng, number, plot_frame, winding_colour, App};

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::DriveCannotSwitch => "Gate drive cannot switch the FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::VdsOverRating { vin, v, limit } => format!("Switch V_DS {} at Vin {vin} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
        Problem::DiodeOverRating { vin, v, limit } => format!("Diode: {} reverse at Vin {vin} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
    }
}

impl App {
    pub(crate) fn sepic_switching_problems(&self) -> Vec<String> {
        if !self.sepic_ind_ready() {
            return Vec::new();
        }
        ssw::check(&self.sepic_spec(), &self.sepic_run_parts(), &self.sepic_sw.build).iter().map(problem_text).collect()
    }

    pub(crate) fn sepic_switching_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: switch and diode", self.topology.name()));
        if !self.sepic_ind_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        let (s, parts) = (self.sepic_spec(), self.sepic_run_parts());
        let (vin, load) = (self.vin, self.load);
        let lists = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let library: Vec<Fet> = lists.0.iter().chain(&lists.1).cloned().collect();
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let st = &mut self.sepic_sw;
        let mut save = false;
        let sw_message = self.sw.message.clone();
        let p = sepic::operate(&s, &parts, vin, load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(if s.variant == sepic::Variant::Zeta { "Main FET (high side, in series with the source)" } else { "Main FET (low side)" });
            sr_picker(ui, 0, &mut st.build.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filter);
            fet_fields(ui, "sepic-fet", &mut st.build.fet, &library);
            ui.horizontal(|ui| {
                let saved = lists.0.iter().any(|f| f.name == st.build.fet.name);
                if ui.add_enabled(db.is_some(), egui::Button::new(if saved { "Replace in my list" } else { "Save to my list" })).clicked() {
                    save = true;
                }
            });
            ui.small(&sw_message);
            ui.add_space(6.0);
            ui.strong("Gate drive and ratings");
            if s.variant == sepic::Variant::Zeta {
                ui.small(format!(
                    "High-side switch: its source swings between 0 V and V_in, so the gate must be driven to V_in + V_GS (up to {:.0} V above ground): a floating driver or a bootstrap supply (the parts are not in this model).",
                    s.vin_max + st.build.vgs
                ));
            }
            let b = &mut st.build;
            egui::Grid::new("sepic-drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "V_DS derating", &mut b.derating, 100.0, "%");
            });

            let ui = &mut cols[1];
            ui.strong(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let r = ssw::evaluate(&s, b, &p);
            egui::Grid::new("sepic-swres").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                match r.times {
                    Some(t) => {
                        row("Rise / fall time", format!("{} / {}", eng(t.t_rise, "s"), eng(t.t_fall, "s")));
                        row("Peak gate current", eng(t.i_gate_peak, "A"));
                    }
                    None => row("Switching times", "drive cannot switch".into()),
                }
                row("I at turn-on / turn-off (i1 + i2)", format!("{} / {}", eng(r.i_on, "A"), eng(r.i_off, "A")));
                row("V_DS at turn-on", format!("{}{}", eng(r.v_on, "V"), if p.ccm { "" } else { " (DCM: the node has settled at Vin)" }));
                row("V_DS off-state", format!("{} (limit {})", eng(r.v_off, "V"), eng(b.derating * b.fet.vds_max, "V")));
            });
            ui.add_space(6.0);
            egui::Grid::new("sepic-swloss").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, p: f64, strong: bool| {
                    if strong { ui.strong(a) } else { ui.label(a) };
                    ui.monospace(eng(p, "W"));
                    ui.end_row();
                };
                row("FET conduction", r.p_cond, false);
                row("FET turn-on", r.p_on, false);
                row("FET turn-off", r.p_off, false);
                row("C_oss (charged through the FET)", r.p_coss, false);
                row("Diode recovery (in the FET)", r.p_recovery, false);
                row("FET total", r.p_fet, true);
                row("Gate drive (in the driver)", r.p_driver, false);
                row("Diode (conduction + recovery)", r.diode.total(), false);
                row("Switch + drive + diode", r.total(), true);
            });
        });

        ui.separator();
        if save {
            self.sw.save_fet(st.build.fet.clone());
        }
        diode_section(ui, st, &p, &diodes, &db);
        ui.separator();
        plots(ui, &s, &parts, &st.build, vin, load);
        ui.separator();
        let problems = self.sepic_switching_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
        ui.small(
            "Not modelled: switch-node ringing (snubbers), the diode's junction capacitance, a synchronous rectifier (this family uses a diode), the gate-drive supply (the Zeta's series switch needs a high-side driver or a bootstrap). \
             Starting parts are made-up values. The stage on tab 2 keeps the tab 1 diode drop for now.",
        );
    }
}

/// The diode: library choice and its data, and its loss at the operating point.
fn diode_section(ui: &mut egui::Ui, st: &mut crate::ni_switching_tab::NiSwitching, p: &sepic::Point, diodes: &[(opd_core::rectifier::Diode, String, String)], db: &Option<crate::components::Shared>) {
    ui.strong("Output diode");
    let rb = &mut st.build.rectifier;
    rb.kind = opd_core::rectifier::Kind::Diode;
    ui.horizontal(|ui| {
        if !diodes.is_empty() {
            egui::ComboBox::from_id_salt("sepic-diode-lib").selected_text("From library").width(200.0).show_ui(ui, |ui| {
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
    ui.columns(2, |c| {
        egui::Grid::new("sepic-diode").num_columns(2).striped(true).show(&mut c[0], |ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut rb.diode.name);
            ui.end_row();
            number(ui, "V_F (fixed part)", &mut rb.diode.vf, 1.0, "V");
            number(ui, "Slope resistance r_d", &mut rb.diode.rd, 1e3, "mΩ");
            number(ui, "Q_rr (0 = Schottky)", &mut rb.diode.qrr, 1e9, "nC");
            number(ui, "V_RRM", &mut rb.diode.v_rrm, 1.0, "V");
            number(ui, "Voltage derating", &mut rb.derating, 100.0, "%");
        });
        let ui = &mut c[1];
        let limit = rb.derating * rb.diode.v_rrm;
        egui::Grid::new("sepic-diode-res").num_columns(2).striped(true).show(ui, |ui| {
            ui.label("Reverse voltage / derated rating");
            let colour = if p.v_diode > limit { egui::Color32::RED } else { ui.visuals().text_color() };
            ui.colored_label(colour, egui::RichText::new(format!("{} / {}", eng(p.v_diode, "V"), eng(limit, "V"))).monospace());
            ui.end_row();
            ui.label("Current avg / rms / peak");
            ui.monospace(format!("{} / {} / {}", eng(p.diode.avg, "A"), eng(p.diode.rms, "A"), eng(p.diode.max, "A")));
            ui.end_row();
        });
        ui.small("The diode's recovery charge also costs the main FET as much again (its turn-on, table above). The diode current is i1 + i2 during the off-time.");
    });
}

/// Losses against Vin (at the slider's load) and against load (at the slider's Vin), and the off-state voltages.
fn plots(ui: &mut egui::Ui, s: &Spec, parts: &Parts, b: &opd_core::ni_switching::Build, vin: f64, load: f64) {
    const N: usize = 41;
    let at = |v: f64, x: f64| ssw::evaluate(s, b, &sepic::operate(s, parts, v, x));
    let by_vin: Vec<(f64, ssw::Result)> = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
    let by_load: Vec<(f64, ssw::Result)> = (0..N).map(|i| 0.02 + 0.98 * i as f64 / (N - 1) as f64).map(|x| (x * 100.0, at(vin, x))).collect();
    let curve = |pts: &[(f64, ssw::Result)], f: &dyn Fn(&ssw::Result) -> f64| -> Vec<[f64; 2]> { pts.iter().map(|(x, r)| [*x, f(r)]).collect() };
    let text = ui.visuals().text_color();
    let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, ssw::Result)], mark: f64| {
        let line = |name: &str, f: &dyn Fn(&ssw::Result) -> f64| Line::new(name, curve(pts, f)).allow_band(false);
        p.line(line("Total", &|r| r.total()).color(text).width(2.0));
        p.line(line("FET conduction", &|r| r.p_cond).color(winding_colour(0)).width(1.5));
        p.line(line("FET switching (on + off)", &|r| r.p_on + r.p_off).color(winding_colour(1)).width(1.5));
        p.line(line("C_oss + recovery", &|r| r.p_coss + r.p_recovery).color(winding_colour(3)).width(1.5));
        p.line(line("Diode", &|r| r.diode.total()).color(winding_colour(2)).width(1.5).style(LineStyle::dashed_loose()));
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
        let (ui, link) = (&mut cols[0], egui::Id::unique("ssw-vin"));
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("ssw-loss-vin", link, 170.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_vin, vin));
        plot_frame("ssw-v-vin", link, 140.0, "Vin (V)", "V (V)").legend(left_legend()).show(ui, |p| volts(p, vin));
        let ui = &mut cols[1];
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("ssw-loss-load", egui::Id::unique("ssw-load"), 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
    });
}

#[cfg(test)]
mod tests {
    use crate::App;
    use eframe::egui;
    use opd_core::topology::Topology;

    /// Tab 4 draws (DCM and CCM points) and its parts survive a project round trip.
    #[test]
    fn tab_4_draws() {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.outputs[0].vout = 12.0;
        let ctx = egui::Context::default();
        for load in [1.0, 0.05] {
            app.load = load;
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    app.sync_sepic();
                    egui::CentralPanel::default().show(ui, |ui| app.sepic_switching_tab(ui));
                });
                out.textures_delta.clear();
            }
        }
        assert!(app.sepic_switching_problems().is_empty(), "{:?}", app.sepic_switching_problems());
        app.sepic_sw.build.rg = 3.3;
        app.sepic_sw.build.rectifier.diode.qrr = 12e-9;
        let proj = app.to_project();
        let mut other = App::new(None);
        other.apply_project(proj);
        assert_eq!(other.sepic_sw.build, app.sepic_sw.build);
    }
}
