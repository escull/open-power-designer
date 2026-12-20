// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 for the SEPIC (slice 6): the input bank, the coupling capacitor C1 and the output bank, what they need, their
//! currents, losses, ripple and ratings (`opd_core::sepic_capacitors`, `design/sepic_capacitors.md`).

use eframe::egui;
use egui_plot::Line;
use opd_core::sepic;
use opd_core::sepic_capacitors::{self as sc, Build, Problem, Side};

use crate::caps_tab::bank_editor;
use crate::help::Help;
use crate::ni_caps_tab::{bank_header, rating_after_add};
use crate::{eng, plot_frame, winding_colour, App};

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Input => "Input",
        Side::Coupling => "C1",
        Side::Output => "Output",
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::EmptyBank { side } => format!("{} bank has no capacitors", side_name(*side)),
        Problem::PartCurrent { side, part, i, limit } => {
            format!("{} bank, {part}: {} RMS per part above its rating {}", side_name(*side), eng(*i, "A"), eng(*limit, "A"))
        }
        Problem::Ripple { side, vin, ripple, limit } => {
            format!("{} ripple {} p-p at Vin {vin} V, full load (limit {})", side_name(*side), eng(*ripple, "V"), eng(*limit, "V"))
        }
        Problem::Voltage { side, v, limit } => {
            format!("{} bank: {} DC above {} (the derated voltage rating)", side_name(*side), eng(*v, "V"), eng(*limit, "V"))
        }
        Problem::C1Differs { bank, stage } => {
            format!("The C1 bank ({}) is not the C1 of the power stage (tab 2: {}): the stage's currents and ripple assume that value", eng(*bank, "F"), eng(*stage, "F"))
        }
    }
}

impl App {
    /// The banks in use: the user's, or the starting banks for this stage until the tab is first opened.
    pub(crate) fn sepic_caps_build(&self) -> Build {
        self.sepic_caps.clone().unwrap_or_else(|| {
            let s = self.sepic_spec();
            let b = Build::new(&s, self.sepic.c1);
            if self.sepic_ind_ready() {
                // The stage as built with the unfitted starting banks (the fitted ones are what this computes: no recursion).
                let (stage, builds) = (self.sepic.parts(), self.sepic_inductor_builds());
                let parts = opd_core::sepic::Parts { c1: stage.c1, ..self.sepic_parts(&builds, &stage, &b).built() };
                // Memoised: the fit evaluates the stage several times and this runs every frame until the tab is first opened.
                let key = crate::memo::fingerprint(&(&s, &parts, &b));
                self.memo.get("sepic_caps_fitted", key, || b.clone().fitted(&s, &parts))
            } else {
                b
            }
        })
    }

    /// The banks as the control loop, the input filter and the LTspice files should see them (DC bias at the highest DC voltage).
    pub(crate) fn sepic_caps_models(&self) -> Build {
        self.sepic_caps_build().effective_worst(&self.sepic_spec())
    }

    pub(crate) fn sepic_caps_problems(&self) -> Vec<String> {
        if !self.sepic_ind_ready() {
            return Vec::new();
        }
        sc::check(&self.sepic_spec(), &self.sepic_run_parts(), &self.sepic_caps_build()).iter().map(problem_text).collect()
    }

    pub(crate) fn sepic_caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: input, coupling and output capacitors", self.topology.name()));
        if !self.sepic_ind_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        ui.label(
            "The tables are the parts you use (they start as typical parts: type your datasheet values, with the capacitance a ceramic keeps at its DC voltage). \
             What the design needs is shown above each bank. The C1 bank should add up to the C1 of tab 2, which the stage's currents assume.",
        );
        self.op_sliders(ui);
        let (s, parts) = (self.sepic_spec(), self.sepic_run_parts());
        let (vin, load) = (self.vin, self.load);
        let p = sepic::operate(&s, &parts, vin, load);
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        let c1_stage = parts.c1;
        // The first visit keeps the same fitted starting banks the other tabs have been using (finding 45).
        let start = if self.sepic_caps.is_none() { Some(self.sepic_caps_build()) } else { None };
        let b = self.sepic_caps.get_or_insert_with(|| start.unwrap_or_else(|| Build::new(&s, c1_stage)));
        let r = sc::evaluate(&s, b, &p);
        let (need_in, need_c1, need_out) = sc::needs(&s, &parts, b);
        let derating = b.derating;

        ui.add_space(4.0);
        ui.strong("Input capacitors");
        let variant = s.variant;
        ui.small(if variant.high_side() {
            "The series switch carries the source current, pulsed: the input capacitors carry the switch current's AC part (large, rectangular)."
        } else {
            "They carry the AC part of the L1 current; the source supplies only its average."
        });
        bank_header(ui, "in", &mut b.input, &mut b.ripple_in, s.vin_min, s.vin_max, "Vin min", derating, &need_in, r.ripple_in, p.i_cin_rms, s.fsw);
        if let Some(v) = bank_editor(ui, "sepic-bank-in", &mut b.input.parts, false, true, Some(&r.input), &lib) {
            b.input.v_rated = rating_after_add(b.input.v_rated, v);
        }

        ui.separator();
        ui.strong("Coupling capacitor C1");
        let (c1_current, c1_voltage) = match variant {
            sepic::Variant::Sepic => ("−i2 while the switch conducts and i1 while it is off", "Vin"),
            sepic::Variant::Cuk => ("−i2 while the switch conducts and i1 while it is off", "Vin + |Vout|"),
            sepic::Variant::Zeta => ("i2 while the switch conducts and −i1 while it is off", "Vout"),
        };
        ui.small(format!(
            "C1 carries {c1_current} (average 0); its DC voltage is {c1_voltage} plus half its ripple. Tab 2's C1: {}. The bank here is {}.",
            eng(c1_stage, "F"),
            eng(b.c1.capacitance(), "F")
        ));
        let hi = sepic::operate(&s, &parts, s.vin_max, 1.0);
        let c1_dc = hi.v_c1 + hi.v_c1_ripple / 2.0;
        bank_header(ui, "c1", &mut b.c1, &mut b.ripple_c1, s.vin_min, c1_dc, "Vin min", derating, &need_c1, r.ripple_c1, p.c1.rms, s.fsw);
        ui.horizontal(|ui| {
            if ui.button("Scale the bank to tab 2's C1").help("Multiplies every part's capacitance by the same factor so the bank adds up to the C1 of the power stage").clicked() {
                let c = b.c1.capacitance();
                if c > 0.0 {
                    let k = c1_stage / c;
                    for part in &mut b.c1.parts {
                        part.c *= k;
                    }
                }
            }
        });
        if let Some(v) = bank_editor(ui, "sepic-bank-c1", &mut b.c1.parts, false, true, Some(&r.c1), &lib) {
            b.c1.v_rated = rating_after_add(b.c1.v_rated, v);
        }

        ui.separator();
        ui.strong("Output capacitors");
        ui.small(if variant == sepic::Variant::Sepic {
            "They carry the AC part of the diode current (i1 + i2, pulsed); the load draws a constant current."
        } else {
            "L2 is in series with the output: the capacitors carry only L2's ripple (the load draws a constant current)."
        });
        bank_header(ui, "out", &mut b.output, &mut b.ripple_out, s.vout, s.vout, "Vout", derating, &need_out, r.ripple_out, p.i_cout_rms, s.fsw);
        if let Some(v) = bank_editor(ui, "sepic-bank-out", &mut b.output.parts, false, true, Some(&r.output), &lib) {
            b.output.v_rated = rating_after_add(b.output.v_rated, v);
        }
        ui.horizontal(|ui| {
            ui.label("Voltage derating (all banks)");
            let mut pct = b.derating * 100.0;
            if ui.add(crate::typed(&mut pct).range(10.0..=100.0).suffix(" % of the rating")).changed() {
                b.derating = pct / 100.0;
            }
            ui.separator();
            ui.label(format!("ESR losses at this point: input {}, C1 {}, output {}", eng(r.input.loss, "W"), eng(r.c1.loss, "W"), eng(r.output.loss, "W")));
        });
        ui.small(
            "Currents shared over the harmonics of the real waveform (each part by its impedance); ripple from ESR and C without the ESL edge spikes. \
             Not modelled: ceramic capacitance loss with DC bias and temperature (enter the effective value), ageing, the load step.",
        );

        ui.separator();
        ui.strong(format!("Ripple over one period at Vin {vin} V, {:.0} % load", load * 100.0));
        let mv = |tr: &opd_core::waveform::Trace| -> Vec<[f64; 2]> { tr.iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect() };
        ui.columns(3, |cols| {
            let link = egui::Id::unique("sepic-ripple");
            cols[0].label("Input");
            plot_frame("sepic-rip-in", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut cols[0], |pl| {
                pl.line(Line::new("Input ripple", mv(&r.v_in)).color(winding_colour(0)).width(1.5).allow_band(false));
            });
            cols[1].label("C1");
            plot_frame("sepic-rip-c1", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut cols[1], |pl| {
                pl.line(Line::new("C1 ripple", mv(&r.v_c1)).color(winding_colour(3)).width(1.5).allow_band(false));
            });
            cols[2].label("Output");
            plot_frame("sepic-rip-out", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut cols[2], |pl| {
                pl.line(Line::new("Output ripple", mv(&r.v_out)).color(winding_colour(1)).width(1.5).allow_band(false));
            });
        });

        ui.separator();
        let problems = self.sepic_caps_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::App;
    use eframe::egui;
    use opd_core::topology::Topology;

    /// Tab 5 draws, the starting banks have no problems, and the banks survive a project round trip.
    #[test]
    fn tab_5_draws() {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.outputs[0].vout = 12.0;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.sync_sepic();
                egui::CentralPanel::default().show(ui, |ui| app.sepic_caps_tab(ui));
            });
            out.textures_delta.clear();
        }
        assert!(app.sepic_caps.is_some());
        let problems = app.sepic_caps_problems();
        // The made-up starting banks need not meet the ripple targets, but the stage C1 and the ratings fit.
        assert!(!problems.iter().any(|p| p.contains("not the C1") || p.contains("DC above") || p.contains("no capacitors")), "{problems:?}");
        app.sepic_caps.as_mut().unwrap().ripple_out = 0.02;
        let proj = app.to_project();
        let mut other = App::new(None);
        other.apply_project(proj);
        assert_eq!(other.sepic_caps, app.sepic_caps);
    }
}
