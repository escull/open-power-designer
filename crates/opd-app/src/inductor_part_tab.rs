// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3, "Use a part" (slice 2): an off-the-shelf inductor from the library (`opd_core::inductor_part`): the
//! parts near the suggested inductance ranked by loss, the chosen part at the operating point, its L(I) curve and
//! its rating checks. The chosen part is kept in the project with its values (like the FETs).

use eframe::egui;
use egui_plot::{LineStyle, Line, Points, VLine};
use opd_core::inductor_part::{self as part, Part, Problem};
use opd_core::nonisolated as ni;

use crate::help::Help;
use crate::{eng, plot_frame, winding_colour, App};

/// The user's choice between designing on a core and using a part, and the part.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PartChoice {
    pub use_part: bool,
    pub part: Option<Part>,
    /// Nominal inductance window for the list, as multiples of the suggested inductance.
    pub l_lo: f64,
    pub l_hi: f64,
    /// Ambient temperature for the part's temperature estimate (°C).
    pub ambient: f64,
    /// Headroom the "Best part that fits" search keeps (percent) and its outcome (not saved).
    #[serde(skip)]
    pub margin_pct: f64,
    #[serde(skip)]
    pub note: String,
    /// The library's parts (read when needed).
    #[serde(skip)]
    pub list: Vec<Part>,
}

impl Default for PartChoice {
    fn default() -> Self {
        PartChoice { use_part: false, part: None, l_lo: 0.8, l_hi: 2.0, ambient: 40.0, margin_pct: 0.0, note: String::new(), list: Vec::new() }
    }
}

pub(crate) const BEST_HELP: &str = "Takes the part in the range below with the lowest loss (at Vin min or max, full load) that passes every check. The library has no part volume, so there is no \"smallest\"; the size is shown in the list. Applies it and sets tab 2's inductance to its nominal value.";
pub(crate) const MARGIN_HELP: &str = "Headroom the search keeps: it looks for a part that still passes with Isat, the rated Irms and the allowed temperature rise each reduced by this percentage (0 = the part that just passes). The tab afterwards shows the normal ratings. Not saved with the project.";

fn problem_text(p: &Problem) -> String {
    match p {
        Problem::AboveIsat { vin, i_pk, isat } => {
            format!("Peak current {} above Isat {} at Vin {vin} V (with the inductance at its tolerance minimum)", eng(*i_pk, "A"), eng(*isat, "A"))
        }
        Problem::AboveIrms { vin, i_rms, irms } => format!("RMS current {} above the rated {} at Vin {vin} V", eng(*i_rms, "A"), eng(*irms, "A")),
        Problem::TooHot { vin, t, t_max } => format!("{t:.0} °C at Vin {vin} V, above the part's {t_max:.0} °C"),
        Problem::LowSrf { srf } => format!(
            "Self-resonance {} below {:.0} × the switching frequency (rule of thumb)",
            eng(*srf, "Hz"),
            part::SRF_MARGIN
        ),
    }
}

impl App {
    /// The library's inductor parts, again (after a library change).
    pub(crate) fn reload_parts(&mut self) {
        self.ind_part.list = self.db.as_ref().and_then(|d| d.borrow().inductors().ok()).map(|v| v.into_iter().map(|(p, _)| p).collect()).unwrap_or_default();
    }

    /// Problems of the chosen part (none chosen: one problem).
    pub(crate) fn part_problems(&self) -> Vec<String> {
        match &self.ind_part.part {
            None => vec!["No inductor part chosen".into()],
            Some(p) => part::check(&self.ni_spec(), p, self.ind_part.ambient).iter().map(problem_text).collect(),
        }
    }

    pub(crate) fn part_tab(&mut self, ui: &mut egui::Ui) {
        if self.ind_part.list.is_empty() {
            self.reload_parts();
        }
        ui.add_space(4.0);
        let s = self.ni_spec();
        let sugg = ni::suggest_l(&s);
        let c = &mut self.ind_part;
        ui.horizontal(|ui| {
            ui.label("Nominal L from");
            let mut lo = c.l_lo * 100.0;
            if ui.add(crate::typed(&mut lo).suffix(" %").range(10.0..=100.0)).changed() {
                c.l_lo = lo / 100.0;
            }
            ui.label("to");
            let mut hi = c.l_hi * 100.0;
            if ui.add(crate::typed(&mut hi).suffix(" %").range(100.0..=1000.0)).changed() {
                c.l_hi = hi / 100.0;
            }
            ui.label(format!("of the suggested {} (tab 2).", eng(sugg, "H")));
            ui.separator();
            ui.label("Ambient");
            ui.add(crate::typed(&mut c.ambient).suffix(" °C"));
        });
        let range = (c.l_lo * sugg, c.l_hi * sugg);
        let list = part::candidates(&s, &c.list, range, c.ambient);
        let mut chosen: Option<Part> = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Best part that fits").on_hover_text(BEST_HELP).clicked() {
                match part::best_part(&s, &c.list, range, c.ambient, c.margin_pct / 100.0) {
                    Some(i) => {
                        c.note = format!("{}: lowest loss of the parts in range that pass", c.list[i].name);
                        chosen = Some(c.list[i].clone());
                    }
                    None => c.note = "No part in the range passes every check; widen the range or lower the margin".into(),
                }
            }
            ui.add(crate::typed(&mut c.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
            if !c.note.is_empty() {
                crate::inductor_tab::show_note(ui, &c.note);
            }
        });
        if list.is_empty() {
            ui.label(format!(
                "No part in the library between {} and {}. Add parts in File → Component library… → Inductors (by hand or from a CSV file), or widen the range.",
                eng(c.l_lo * sugg, "H"),
                eng(c.l_hi * sugg, "H")
            ));
        } else {
            ui.small("Ranked: parts without problems first, then by the larger loss of Vin min and Vin max at full load.");
            egui::ScrollArea::vertical().id_salt("part-list").max_height(220.0).show(ui, |ui| {
                egui::Grid::new("part-list-grid").striped(true).show(ui, |ui| {
                    for h in ["", "Part", "Maker", "L", "Isat", "Irms", "DCR", "Loss", "Temp.", "Checks"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for cand in &list {
                        let p = &c.list[cand.index];
                        let is_used = c.part.as_ref().is_some_and(|u| u.name == p.name);
                        if ui.add_enabled(!is_used, egui::Button::new(if is_used { "Used" } else { "Use" })).clicked() {
                            chosen = Some(p.clone());
                        }
                        ui.label(&p.name).help(&p.size);
                        ui.label(&p.maker);
                        ui.monospace(eng(p.l, "H"));
                        ui.monospace(eng(p.isat, "A"));
                        ui.monospace(eng(p.irms, "A"));
                        ui.monospace(eng(p.dcr, "Ω"));
                        let w = &cand.worst;
                        ui.monospace(if w.p_core.is_some() { eng(w.p_total, "W") } else { format!("{} + core?", eng(w.p_total, "W")) });
                        ui.monospace(w.t.map_or("–".into(), |t| format!("{t:.0} °C")));
                        if cand.problems.is_empty() {
                            ui.colored_label(crate::ok_green(ui), "✔");
                        } else {
                            let text: Vec<String> = cand.problems.iter().map(problem_text).collect();
                            ui.colored_label(egui::Color32::RED, format!("⚠ {}", cand.problems.len())).help(text.join("\n"));
                        }
                        ui.end_row();
                    }
                });
            });
        }
        if let Some(p) = chosen {
            // Tab 2 follows the part's nominal inductance.
            self.set_out_l(p.l);
            self.ind_part.part = Some(p);
        }
        ui.separator();
        let Some(p) = self.ind_part.part.clone() else {
            ui.label("Pick a part with Use.");
            return;
        };
        let ambient = self.ind_part.ambient;
        let e = part::evaluate(&s, &p, self.out_vin(self.vin), self.load, ambient);
        ui.heading(&p.name);
        ui.small(format!("{} {} · tab 2 uses its nominal {}", p.maker, p.size, eng(p.l, "H")));
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("At Vin {} V, {:.0} % load", self.vin, self.load * 100.0));
            egui::Grid::new("part-res").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, v: String, h: &str| {
                    ui.label(a).help(h);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("L the stage sees", eng(e.l, "H"), "The chord of the part's L(I) curve over the current swing (nominal part)");
                row("I peak / ripple", format!("{} / {}", eng(e.i_pk, "A"), eng(e.ripple, "A")), "");
                row("I rms", eng(e.i_rms, "A"), "");
                row("Copper loss (DC, hot)", eng(e.p_cu, "W"), "DCR typical, raised with the copper temperature; AC winding loss is not in datasheets and is left out");
                row("Core loss", e.p_core.map_or("not given".into(), |x| eng(x, "W")), "From the part's loss law P = k·f^a·ΔI^b");
                row("Total loss", eng(e.p_total, "W"), "");
                row("Thermal resistance", e.rth.map_or("–".into(), |r| format!("{r:.1} K/W")), "Estimate (GUESS): the rated rise over the DC loss at the rated Irms");
                row("Temperature", e.t.map_or("–".into(), |t| format!("{t:.0} °C (rise {:.0} K)", t - ambient)), "Ambient plus loss × the thermal resistance above");
            });
            ui.add_space(6.0);
            egui::Grid::new("part-corners").num_columns(5).striped(true).show(ui, |ui| {
                for h in ["Vin (full load)", "Mode", "I peak (L −tol)", "Isat", "I rms / Irms"] {
                    ui.strong(h);
                }
                ui.end_row();
                for vin in [s.vin_min, s.vin_max] {
                    let (low, _) = part::operate(&s, &p, 1.0 - p.tol.clamp(0.0, 0.9), vin, 1.0);
                    let nom = part::evaluate(&s, &p, vin, 1.0, ambient);
                    ui.label(format!("{} V", self.real_vin(vin)));
                    ui.label(if nom.point.ccm { "CCM" } else { "DCM" });
                    let pk = eng(low.inductor.max, "A");
                    if p.isat > 0.0 && low.inductor.max > p.isat { ui.colored_label(egui::Color32::RED, pk) } else { ui.monospace(pk) };
                    ui.monospace(eng(p.isat, "A"));
                    ui.monospace(format!("{} / {}", eng(nom.i_rms, "A"), eng(p.irms, "A")));
                    ui.end_row();
                }
            });
            let ui = &mut cols[1];
            ui.strong("Inductance against current");
            curve_plot(ui, &p, e.i_pk);
        });
        ui.separator();
        let problems = self.part_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// L(I) of the part (nominal and at the tolerance minimum), with the peak current and Isat.
fn curve_plot(ui: &mut egui::Ui, p: &Part, i_pk: f64) {
    let i_end = [p.isat, i_pk, p.curve.last().map_or(0.0, |c| c.0)].into_iter().fold(0.0, f64::max) * 1.3 + 1e-3;
    let pts = |scale: f64| (0..=100).map(|k| i_end * k as f64 / 100.0).map(|i| [i, p.l_at(i) * scale * 1e6]).collect::<Vec<_>>();
    plot_frame("part-curve", egui::Id::unique("part-curve-link"), 200.0, "I (A)", "L (µH)").show(ui, |pl| {
        pl.line(Line::new("L nominal", pts(1.0)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("L at −tolerance", pts(1.0 - p.tol)).color(winding_colour(0)).width(1.0).style(LineStyle::dashed_loose()).allow_band(false));
        if !p.curve.is_empty() {
            pl.points(Points::new("datasheet points", p.curve.iter().map(|(i, l)| [*i, l * 1e6]).collect::<Vec<_>>()).radius(3.0).color(winding_colour(1)));
        }
        pl.vline(VLine::new("I peak", i_pk).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        if p.isat > 0.0 {
            pl.vline(VLine::new("Isat", p.isat).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The part tab draws headless with the example parts, with the search row on top.
    #[test]
    fn part_tab_draws_with_the_search_row() {
        let mut app = App::new(None);
        app.ind_part.list = opd_core::inductor_part::examples();
        app.ind_part.use_part = true;
        app.ind_part.margin_pct = 10.0;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| app.part_tab(ui));
            });
            out.textures_delta.clear();
        }
        assert!(app.ind_part.part.is_none());
    }
}
