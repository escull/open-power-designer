// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 for the LLC family (slice 9): the input and output capacitor banks and the resonant capacitor: what they need, their currents, losses, ripple and ratings
//! (`opd_core::llc_capacitors`, `design/llc_capacitors.md`). The Cr bank's capacitance is the tank's Cr as built.

use eframe::egui;
use egui_plot::Line;
use opd_core::llc::Variant;
use opd_core::llc_capacitors::{self as lc, Build, Problem};
use opd_core::ni_capacitors as nc;

use crate::caps_tab::bank_editor;
use crate::help::Help;
use crate::ni_caps_tab::{bank_header, rating_after_add};
use crate::{eng, plot_frame, winding_colour, App};

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::EmptyBank { side } => format!("{} bank has no capacitors", side.name()),
        Problem::PartCurrent { side, part, i, limit } => format!("{} bank, {part}: {} RMS per part above its rating {}", side.name(), eng(*i, "A"), eng(*limit, "A")),
        Problem::Ripple { side, vin, ripple, limit } => format!("{} ripple {} p-p at Vin {vin} V, full load (limit {})", side.name(), eng(*ripple, "V"), eng(*limit, "V")),
        Problem::Voltage { side, v, limit } => format!("{} bank: {} above {} (the derated voltage rating)", side.name(), eng(*v, "V"), eng(*limit, "V")),
        Problem::CrOff { built, target } => format!("The resonant capacitor's parts give {} against {} on tab 2: the resonance moves: change the parts, or use the button to size them for tab 2", eng(*built, "F"), eng(*target, "F")),
    }
}

impl App {
    /// The banks in use: the user's, or the starting banks for this stage until the tab is first opened.
    pub(crate) fn llc_caps_build(&self) -> Build {
        self.llc_caps.clone().unwrap_or_else(|| {
            let s = self.llc_built();
            let mut b = Build::new(&s);
            // The checks run on the stage with the fed-back losses, whose resonant-capacitor peak is a few percent above the ideal
            // one the starting rating was chosen for (finding 47, 2026-11-22: 165 V against 160 V allowed on the full bridge's
            // default): rate the Cr bank for the fed-back peak (and 10 % more).
            b.cr.v_rated = b.cr.v_rated.max(opd_core::ni_capacitors::standard_rating(1.1 * opd_core::llc_capacitors::cr_peak(&self.llc_fed()), b.derating));
            b
        })
    }

    /// The banks as the control loop, the input filter and the LTspice files should see them (DC bias at the highest DC voltage).
    pub(crate) fn llc_caps_models(&self) -> Build {
        self.llc_caps_build().effective_worst(&self.llc_fed())
    }

    pub(crate) fn llc_caps_problems(&self) -> Vec<String> {
        if !self.llc_xf_ready() {
            return Vec::new();
        }
        let s = self.llc_fed();
        let b = self.llc_caps_build();
        let target = self.llc.cr;
        let key = crate::memo::fingerprint(&(&s, &b, target));
        self.memo.get("llc_caps_problems", key, || lc::check(&s, &b, target).iter().map(problem_text).collect())
    }

    pub(crate) fn llc_caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: capacitors", self.topology.name()));
        if !self.llc_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        ui.label(
            "The tables are the parts you use (they start as typical parts: type your datasheet values, with the \
             capacitance a ceramic keeps at its DC voltage). What the design needs is shown above each bank.",
        );
        self.op_sliders(ui);
        if self.llc_caps.is_none() {
            self.llc_caps = Some(self.llc_caps_build());
        }
        let s = self.llc_fed();
        let target = self.llc.cr;
        let design = self.llc_spec();
        let (vin, load) = (self.vin, self.load);
        let p = self.llc_point();
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        let peak = lc::cr_peak(&s);
        let b = self.llc_caps.as_mut().unwrap();
        let r = lc::evaluate(&s, b, &p);
        let [need_in, need_out] = lc::needs(&s, b);
        let derating = b.derating;

        ui.add_space(4.0);
        ui.strong("Input capacitors");
        ui.small(match s.variant {
            Variant::Half => "They carry the AC part of the current the upper switch draws in its half period; the source supplies only the average. This is the high-frequency bank: the bus's bulk capacitor and its hold-up belong to the stage in front.",
            Variant::Full => "They carry the AC part of the tank's current, rectified by the bridge; the source supplies only the average. This is the high-frequency bank: the bus's bulk capacitor and its hold-up belong to the stage in front.",
        });
        bank_header(ui, "llc-in", &mut b.input, &mut b.ripple_in, s.vin_min, s.vin_max, "Vin min", derating, &need_in, r.ripple_in, r.i_in, p.fs);
        if let Some(x) = bank_editor(ui, "llc-bank-in", &mut b.input.parts, false, true, Some(&r.input), &lib) {
            b.input.v_rated = rating_after_add(b.input.v_rated, x);
        }

        ui.separator();
        ui.strong("Output capacitors");
        ui.small("They carry the AC part of the rectified output current (pulses at twice the operating frequency, with no output inductor to smooth them: a large RMS current for the power); the load draws a constant current.");
        bank_header(ui, "llc-out", &mut b.output, &mut b.ripple_out, s.vout, s.vout, "Vout", derating, &need_out, r.ripple_out, r.i_out, p.fs);
        if let Some(x) = bank_editor(ui, "llc-bank-out", &mut b.output.parts, false, true, Some(&r.output), &lib) {
            b.output.v_rated = rating_after_add(b.output.v_rated, x);
        }

        ui.separator();
        ui.strong("Resonant capacitor Cr");
        ui.small(match s.variant {
            Variant::Half => "In series with the primary. Part of the tank: its AC voltage is what the design asks for, so there is no ripple limit. It carries the full resonant current and holds Vin/2 under its AC voltage. The parts here are the Cr the tank is built with: tab 2's corners use this capacitance. Film (polypropylene) or C0G; check the part's AC rating at the operating frequency, which falls well below its DC rating.",
            Variant::Full => "In series with the primary. Part of the tank: its AC voltage is what the design asks for, so there is no ripple limit. It carries the full resonant current; with the full bridge it holds no DC. The parts here are the Cr the tank is built with: tab 2's corners use this capacitance. Film (polypropylene) or C0G; check the part's AC rating at the operating frequency, which falls well below its DC rating.",
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Rated voltage");
            ui.add(crate::typed(&mut b.cr.v_rated).range(0.0..=5000.0).suffix(" V")).help("Rated voltage of the lowest-rated part (0 = not checked). Checked against the peak voltage, the DC level included.");
            let sugg = nc::standard_rating(peak, derating);
            if b.cr.v_rated != sugg && ui.small_button(format!("Use {sugg} V")).help("The next standard rating with the peak voltage within the derating").clicked() {
                b.cr.v_rated = sugg;
            }
            let over = b.cr.v_rated > 0.0 && peak > derating * b.cr.v_rated;
            ui.colored_label(if over { egui::Color32::RED } else { ui.visuals().text_color() }, format!("peak {} at Vin min or max, full load (allowed {})", eng(peak, "V"), eng(derating * b.cr.v_rated, "V")));
        });
        egui::Grid::new("llc-cr").num_columns(2).striped(true).show(ui, |ui| {
            let c = b.cr.capacitance();
            let off = target > 0.0 && (c / target - 1.0).abs() > lc::CR_LIMIT;
            ui.label("Capacitance: tab 2 / these parts");
            ui.colored_label(if off { egui::Color32::RED } else { ui.visuals().text_color() }, egui::RichText::new(format!("{} / {}", eng(target, "F"), eng(c, "F"))).monospace());
            ui.end_row();
            ui.label("Resonance with these parts");
            ui.monospace(eng(s.fr(), "Hz"));
            ui.end_row();
            ui.label("At this point: current RMS");
            ui.monospace(eng(r.i_cr, "A"));
            ui.end_row();
            ui.label("At this point: AC voltage RMS / peak voltage");
            ui.monospace(format!("{} / {}", eng(r.v_cr_ac, "V"), eng(r.v_cr_pk, "V")));
            ui.end_row();
        });
        if ui.button("Size the parts for tab 2's Cr").help("One E12 value in parallel: the fewest parts within 5 %. Keeps nothing of the table above.").clicked() {
            b.cr = lc::cr_bank(&design, derating);
        }
        if let Some(x) = bank_editor(ui, "llc-bank-cr", &mut b.cr.parts, false, true, Some(&r.cr), &lib) {
            b.cr.v_rated = rating_after_add(b.cr.v_rated, x);
        }

        ui.horizontal(|ui| {
            ui.label("Voltage derating (all banks)");
            let mut pct = b.derating * 100.0;
            if ui.add(crate::typed(&mut pct).range(10.0..=100.0).suffix(" % of the rating")).changed() {
                b.derating = pct / 100.0;
            }
            ui.separator();
            ui.label(format!("ESR losses at this point: input {}, output {}, Cr {}", eng(r.input.loss, "W"), eng(r.output.loss, "W"), eng(r.cr.loss, "W")));
        });
        ui.small("Currents shared over the harmonics of the exact tank's waveform (each part by its impedance); ripple from ESR and C without the ESL edge spikes. Not modelled: a split pair of resonant capacitors across the input, Cr's tolerance and its change with temperature, ceramic capacitance loss with DC bias (enter the effective value), ageing, start-up and overload peaks on Cr, the load step.");

        ui.separator();
        ui.strong(format!("Over one period at Vin {vin} V, {:.0} % load", load * 100.0));
        let mv = |tr: &opd_core::waveform::Trace| -> Vec<[f64; 2]> { tr.iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect() };
        let volts: Vec<[f64; 2]> = r.v_cr.iter().map(|q| [q[0] * 1e6, q[1]]).collect();
        ui.columns(3, |c| {
            let link = egui::Id::unique("llc-ripple");
            c[0].label("Input ripple");
            plot_frame("llc-rip-in", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[0], |pl| {
                pl.line(Line::new("Input ripple", mv(&r.v_in)).color(winding_colour(0)).width(1.5).allow_band(false));
            });
            c[1].label("Output ripple");
            plot_frame("llc-rip-out", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[1], |pl| {
                pl.line(Line::new("Output ripple", mv(&r.v_out)).color(winding_colour(1)).width(1.5).allow_band(false));
            });
            c[2].label("Voltage on Cr");
            plot_frame("llc-v-cr", link, 170.0, "t (µs)", "V (V)").show(&mut c[2], |pl| {
                pl.line(Line::new("Cr", volts).color(winding_colour(3)).width(1.5).allow_band(false));
            });
        });

        ui.separator();
        let problems = self.llc_caps_problems();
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
    use crate::{App, Status, Tab};
    use opd_core::llc::Secondary;
    use opd_core::topology::Topology;

    /// 360-420 V → 24 V / 12.5 A in both bridges and rectifiers with the starting banks: tab 5 has no problems and is done, and tab 2 still has none with the Cr of the parts; a 250 V input rating
    /// is flagged; the Cr parts are the tank's as built and a far value is flagged; the banks survive save and open; the tab draws.
    #[test]
    fn llc_tab_5() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let mut app = crate::stage_llc_tab::tests::design(t);
                app.llc.secondary = sec;
                app.sync_llc();
                app.vin = app.spec.vin_min;
                assert_eq!(app.status(Tab::Capacitors), Status::Done, "{t:?}/{sec:?}: {:?}", app.llc_caps_problems());
                let ctx = eframe::egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
                        eframe::egui::CentralPanel::default().show(ui, |ui| app.llc_caps_tab(ui));
                    });
                    out.textures_delta.clear();
                }
                assert!(app.llc_caps.is_some(), "{t:?}/{sec:?}");
                let c = app.llc_caps.as_ref().unwrap().cr.capacitance();
                assert_eq!(app.llc_built().cr, c, "{t:?}/{sec:?}");
                assert!((c / app.llc.cr - 1.0).abs() <= opd_core::llc_capacitors::CR_LIMIT);
                assert_eq!(app.status(Tab::Capacitors), Status::Done, "{t:?}/{sec:?}: {:?}", app.llc_caps_problems());
                assert!(app.llc_problems().is_empty(), "{t:?}/{sec:?}: {:?}", app.llc_problems());

                let b = app.llc_caps.as_mut().unwrap();
                b.input.v_rated = 250.0;
                let p = app.llc_caps_problems();
                assert!(p.iter().any(|x| x.starts_with("Input bank: 420.0 V")), "{t:?}/{sec:?}: {p:?}");
                assert_eq!(app.status(Tab::Capacitors), Status::Problems);
                let b = app.llc_caps.as_mut().unwrap();
                b.input.v_rated = 630.0;
                b.cr.parts[0].c *= 1.5;
                let (c2, fr) = (b.cr.capacitance(), app.llc_built().fr());
                assert_eq!(app.llc_built().cr, c2);
                assert!(fr < app.llc_spec().fr());
                assert!(app.llc_caps_problems().iter().any(|x| x.starts_with("The resonant capacitor's parts")), "{t:?}/{sec:?}");
                let mut other = App::new(None);
                let notes = other.apply_project(app.to_project());
                assert!(notes.is_empty(), "{notes:?}");
                assert_eq!(other.llc_caps, app.llc_caps, "{t:?}/{sec:?}");
            }
        }
    }
}
