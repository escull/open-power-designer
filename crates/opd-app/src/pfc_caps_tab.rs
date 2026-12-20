// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 for the boost PFC (slice 4): the bus capacitor bank, sized by the hold-up time and the 2 × line-frequency
//! ripple (`opd_core::pfc_capacitors`, `design/pfc_capacitors.md`). The inductance is the stage's used L (tab 2).

use eframe::egui;
use egui_plot::{HLine, Line};
use opd_core::capacitors::{BankResult, PartResult};
use opd_core::pfc_capacitors::{self as pcap, Build, Problem};

use crate::caps_tab::bank_editor;
use crate::ni_caps_tab::rating_after_add;
use crate::{eng, winding_colour, App};

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::EmptyBank => "The bus capacitor bank has no parts".into(),
        Problem::HoldupShort { have, need } => format!("Hold-up {} is shorter than the {} required", eng(*have, "s"), eng(*need, "s")),
        Problem::Ripple { vac, ripple, limit } => format!("Bus ripple {} pp at {vac} V above the limit {}", eng(*ripple, "V"), eng(*limit, "V")),
        Problem::PartCurrent { part, vac, i, limit } => format!("{part}: ripple current {} per part at {vac} V above its rating {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::Voltage { v, limit } => format!("Highest bus voltage {} above the derated capacitor rating {}", eng(*v, "V"), eng(*limit, "V")),
    }
}

impl App {
    /// The bank as the control loop and the LTspice files should see it (DC bias at the bus voltage).
    pub(crate) fn pfc_caps_models(&self) -> Build {
        self.pfc_caps_build().effective_worst(&self.pfc_spec())
    }

    pub(crate) fn pfc_caps_build(&self) -> Build {
        let (s, r) = (self.pfc_spec(), &self.pfc.req);
        self.pfc_caps.clone().unwrap_or_else(|| Build::new(&s, pcap::start_count(&s, r.holdup_time, r.vmin_holdup)))
    }

    pub(crate) fn pfc_caps_problems(&self) -> Vec<String> {
        if !self.pfc_requirement_problems().is_empty() {
            return Vec::new();
        }
        let r = &self.pfc.req;
        pcap::check(&self.pfc_spec(), self.pfc.l, &self.pfc_caps_build(), r.holdup_time, r.vmin_holdup).iter().map(problem_text).collect()
    }

    pub(crate) fn pfc_caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC: bus capacitor");
        if !self.pfc_requirement_problems().is_empty() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        let (hold, vmin) = (self.pfc.req.holdup_time, self.pfc.req.vmin_holdup);
        let start = Build::new(&s, pcap::start_count(&s, hold, vmin));
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        let b = self.pfc_caps.get_or_insert(start);
        let need = pcap::needs(&s, hold, vmin, b.ripple_max, b.eff_holdup);
        let rs = [pcap::evaluate(&s, l, b, vmin, s.vac_min), pcap::evaluate(&s, l, b, vmin, s.vac_max)];
        ui.label(
            "The table is the parts you use (it starts as made-up electrolytics: type your datasheet values, the ESR at 100 Hz \
             and at the switching frequency). What the design needs is shown below.",
        );
        ui.add_space(4.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Requirements on the bank");
            egui::Grid::new("pfc-capneed").num_columns(2).striped(true).show(ui, |ui| {
                crate::number(ui, "Ripple limit at 2 × line (pp)", &mut b.ripple_max, 1.0, "V");
                crate::number(ui, "Efficiency while held up", &mut b.eff_holdup, 100.0, "%");
                crate::number(ui, "Voltage derating", &mut b.derating, 100.0, "%");
                ui.label("Rated voltage (weakest part)");
                ui.add(crate::typed(&mut b.bank.v_rated).suffix(" V").range(0.0..=2000.0));
                ui.end_row();
            });
            ui.add_space(4.0);
            egui::Grid::new("pfc-capneed2").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("Capacitance for the hold-up", format!("{} ({} down to {})", eng(need.c_holdup, "F"), eng(hold, "s"), eng(vmin, "V")));
                row("Capacitance for the ripple limit", eng(need.c_ripple, "F"));
                row("Bank capacitance", eng(rs[0].c, "F"));
            });

            let ui = &mut cols[1];
            ui.strong("Over the line range, full load");
            egui::Grid::new("pfc-capres").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                for r in &rs {
                    ui.strong(format!("{} V", r.vac));
                }
                ui.end_row();
                let mut row = |name: &str, f: &dyn Fn(&pcap::Result) -> String| {
                    ui.label(name);
                    for r in &rs {
                        ui.monospace(f(r));
                    }
                    ui.end_row();
                };
                row("Ripple at 2 × line (pp)", &|r| eng(r.ripple_lf, "V"));
                row("Switching ripple (pp, estimate)", &|r| eng(r.ripple_hf, "V"));
                row("Highest bus voltage", &|r| eng(r.v_peak, "V"));
                row("Hold-up time", &|r| eng(r.t_holdup, "s"));
                row("ESR loss in the bank", &|r| eng(r.loss, "W"));
            });
        });
        ui.add_space(4.0);
        let br = BankResult {
            parts: rs[0].parts.iter().map(|p| PartResult { i_hf: p.i_hf, i_lf: p.i_lf, i_rms_each: p.i_each, loss: p.loss }).collect(),
            loss: rs[0].loss,
        };
        ui.strong(format!("Parts (currents at {} V)", s.vac_min));
        if let Some(v) = bank_editor(ui, "pfc-bank", &mut b.bank.parts, true, false, Some(&br), &lib) {
            b.bank.v_rated = rating_after_add(b.bank.v_rated, v);
        }
        ui.small(
            "The bus carries a constant load current; the boost diode feeds it plus a ripple at twice the line frequency \
             (amplitude Iout) and the switching-frequency current, each shared over the parts by impedance. Hold-up starts from \
             the ripple valley. Not modelled: capacitor ageing and temperature, inrush, the load step.",
        );
        ui.separator();
        ui.strong(format!("Bus voltage over half a line cycle at {} V", s.vac_min));
        let pts = pcap::ripple_trace(&s, &rs[0], 200);
        let ms: Vec<[f64; 2]> = pts.iter().map(|p| [p[0] * 1e3, p[1]]).collect();
        plot_frame_auto_bus(ui, ms, s.vout, b.ripple_max);
        ui.separator();
        let problems = self.pfc_caps_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (line min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

fn plot_frame_auto_bus(ui: &mut egui::Ui, pts: Vec<[f64; 2]>, vout: f64, ripple_max: f64) {
    crate::plot_frame_auto("pfc-bus", egui::Id::unique("pfc-bus-link"), 170.0, "t (ms)", "V bus (V)").show(ui, |pl| {
        pl.line(Line::new("Bus", pts).color(winding_colour(0)).width(1.8).allow_band(false));
        pl.hline(HLine::new("Bus voltage", vout).color(egui::Color32::GRAY).style(egui_plot::LineStyle::dotted_loose()));
        pl.hline(HLine::new("Ripple limit", vout - ripple_max / 2.0).color(egui::Color32::RED).style(egui_plot::LineStyle::dashed_loose()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// The tab draws headless, the starting bank has no hold-up or ripple problem, and the bank round-trips.
    #[test]
    fn tab_draws_and_round_trips() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.pfc_caps_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        let p = app.pfc_caps_problems();
        assert!(p.iter().all(|t| t.contains("ripple current")), "{p:?}");
        app.pfc_caps.as_mut().unwrap().eff_holdup = 0.9;
        let text = serde_json::to_string(&app.to_project()).unwrap();
        let back: crate::project::Project = serde_json::from_str(&text).unwrap();
        assert_eq!(back.pfc_capacitors.unwrap().eff_holdup, 0.9);
    }
}
