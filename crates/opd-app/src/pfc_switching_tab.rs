// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 for the boost PFC (slice 4): the boost FET with its drive, the boost diode and the input bridge, with the
//! losses averaged over the line cycle at the ends of the line range and a plot of the loss over the half cycle
//! (`opd_core::pfc_switching`, `design/pfc_switching.md`). The inductance is the stage's used L (tab 2).

use eframe::egui;
use egui_plot::{HLine, Line};
use opd_core::pfc_switching::{self as psw, Build, Problem};
use opd_core::switching::Fet;

use crate::rectifier_tab::sr_picker;
use crate::switching_tab::fet_fields;
use crate::{eng, number, plot_frame, winding_colour, App};

/// The build the user owns, and the search box of its FET picker.
#[derive(Debug, Clone)]
pub struct PfcSwitching {
    pub build: Build,
    pub filter: String,
    /// Line voltage the loss plot shows (V; 0 = the lowest line). Not a design value.
    pub view_vac: f64,
}

impl Default for PfcSwitching {
    fn default() -> Self {
        PfcSwitching { build: Build::new(&crate::stage_pfc_tab::PfcDesign::default().spec()), filter: String::new(), view_vac: 0.0 }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::DriveCannotSwitch => "Gate drive cannot switch the FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::VdsOverRating { v, limit } => format!("Switch V_DS {} above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
        Problem::DiodeOverRating { v, limit } => format!("Boost diode reverse voltage {} above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
        Problem::BridgeOverRating { vac, v, limit } => {
            format!("Bridge diode reverse voltage {} at {vac} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V"))
        }
        Problem::DropMismatch { vf, tab1 } => {
            format!("Diode V_F {} differs from the boost diode drop in tab 1 ({}): the stage's power balance uses the tab 1 value", eng(*vf, "V"), eng(*tab1, "V"))
        }
    }
}

impl App {
    pub(crate) fn pfc_switching_problems(&self) -> Vec<String> {
        if !self.pfc_requirement_problems().is_empty() {
            return Vec::new();
        }
        psw::check(&self.pfc_spec(), &self.pfc_sw.build).iter().map(problem_text).collect()
    }

    pub(crate) fn pfc_switching_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC: switch, boost diode and bridge");
        if !self.pfc_requirement_problems().is_empty() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        let lists = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let library: Vec<Fet> = lists.0.iter().chain(&lists.1).cloned().collect();
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let sw_message = self.sw.message.clone();
        let st = &mut self.pfc_sw;
        let mut save = false;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Boost FET (low side)");
            sr_picker(ui, 1, &mut st.build.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filter);
            fet_fields(ui, "pfc-fet", &mut st.build.fet, &library);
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
            egui::Grid::new("pfc-drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "Voltage derating", &mut b.derating, 100.0, "%");
            });
            ui.add_space(6.0);
            ui.strong("Boost diode");
            crate::fwd_switching_tab::diode_editor(ui, "pfc-diode", &mut b.diode, &diodes, &db);
            ui.add_space(6.0);
            ui.strong("Input bridge");
            egui::Grid::new("pfc-bridge").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Bridge diode V_RRM", &mut b.bridge_vrrm, 1.0, "V");
            });
            ui.small("The bridge's total drop is set in tab 1.");

            let ui = &mut cols[1];
            ui.strong("Losses over the line cycle, full load");
            let rs = [psw::evaluate(&s, l, b, s.vac_min), psw::evaluate(&s, l, b, s.vac_max)];
            egui::Grid::new("pfc-swloss").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                for r in &rs {
                    ui.strong(format!("{} V", r.vac));
                }
                ui.end_row();
                let mut row = |name: &str, strong: bool, f: &dyn Fn(&psw::Result) -> String| {
                    if strong { ui.strong(name) } else { ui.label(name) };
                    for r in &rs {
                        ui.monospace(f(r));
                    }
                    ui.end_row();
                };
                row("FET conduction", false, &|r| eng(r.p_cond, "W"));
                row("FET turn-on", false, &|r| eng(r.p_on, "W"));
                row("FET turn-off", false, &|r| eng(r.p_off, "W"));
                row("C_oss", false, &|r| eng(r.p_coss, "W"));
                row("Diode recovery (in the FET)", false, &|r| eng(r.p_recovery, "W"));
                row("FET total", true, &|r| eng(r.p_fet, "W"));
                row("Gate drive (in the driver)", false, &|r| eng(r.p_driver, "W"));
                row("Boost diode conduction", false, &|r| eng(r.diode.conduction, "W"));
                row("Boost diode recovery", false, &|r| eng(r.diode.recovery, "W"));
                row("Boost diode total", true, &|r| eng(r.diode.total(), "W"));
                row("Bridge (four diodes)", true, &|r| eng(r.p_bridge, "W"));
                row("Switch + drive + diode + bridge", true, &|r| eng(r.total(), "W"));
                row("Share of the output power", false, &|r| format!("{:.2} %", 100.0 * r.total() / s.pout));
                row("Peak FET current", false, &|r| eng(r.i_peak, "A"));
                row("Switch / diode voltage off", false, &|r| crate::derating_ui::limit_line(r.v_switch, b.derating * b.fet.vds_max).0);
                row("Bridge diode reverse", false, &|r| crate::derating_ui::limit_line(r.v_bridge_rev, b.derating * b.bridge_vrrm).0);
                match rs[0].times {
                    Some(t) => row("Rise / fall time, peak gate current", false, &|_| format!("{} / {}, {}", eng(t.t_rise, "s"), eng(t.t_fall, "s"), eng(t.i_gate_peak, "A"))),
                    None => row("Switching times", false, &|_| "drive cannot switch".into()),
                }
            });
            ui.small("The diode here has no synchronous option: a continuous-conduction PFC needs a diode (design/pfc_switching.md). Junction temperatures follow in the losses tab.");
        });
        if save {
            self.sw.save_fet(self.pfc_sw.build.fet.clone());
        }
        ui.separator();
        let (lo, hi) = (s.vac_min, s.vac_max);
        if self.pfc_sw.view_vac < lo || self.pfc_sw.view_vac > hi {
            self.pfc_sw.view_vac = lo;
        }
        ui.add(egui::Slider::new(&mut self.pfc_sw.view_vac, lo..=hi).text("Line voltage (V RMS)"));
        loss_plot(ui, &s, l, &self.pfc_sw.build, self.pfc_sw.view_vac);
        ui.separator();
        let problems = self.pfc_switching_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (ratings, drive and drop)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// Loss of each switching period over half a line cycle: the instantaneous loss while the line is at that angle.
fn loss_plot(ui: &mut egui::Ui, s: &opd_core::pfc::Spec, l: f64, b: &Build, vac: f64) {
    let pr = psw::profile(s, l, b, vac, 400);
    let ms = |th: f64| th / (2.0 * std::f64::consts::PI * s.f_line) * 1e3;
    let series = |f: &dyn Fn(&(f64, f64, f64)) -> f64| pr.iter().map(|p| [ms(p.0), f(p)]).collect::<Vec<_>>();
    ui.strong("FET and boost-diode loss over half a line cycle");
    let r = psw::evaluate(s, l, b, vac);
    plot_frame("pfc-swloss-plot", egui::Id::unique("pfc-swloss-link"), 200.0, "t (ms)", "P (W)").show(ui, |pl| {
        pl.line(Line::new("FET", series(&|p| p.1)).color(winding_colour(0)).width(1.8).allow_band(false));
        pl.line(Line::new("Boost diode", series(&|p| p.2)).color(winding_colour(2)).width(1.8).allow_band(false));
        pl.hline(HLine::new("FET cycle average", r.p_fet).color(winding_colour(0)).style(egui_plot::LineStyle::dashed_loose()));
        pl.hline(HLine::new("Diode cycle average", r.diode.total()).color(winding_colour(2)).style(egui_plot::LineStyle::dashed_loose()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// The tab draws headless, has no problems with the made-up parts, and the build survives a project round trip.
    #[test]
    fn tab_draws_and_round_trips() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.pfc_switching_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        assert!(app.pfc_switching_problems().is_empty(), "{:?}", app.pfc_switching_problems());
        app.pfc_sw.build.rg = 4.7;
        let text = serde_json::to_string(&app.to_project()).unwrap();
        let back: crate::project::Project = serde_json::from_str(&text).unwrap();
        assert_eq!(back.pfc_switching.unwrap().rg, 4.7);
    }
}
