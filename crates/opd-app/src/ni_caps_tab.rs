// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 for the non-isolated topologies (slice 2): the input and output capacitor banks, what they need, their
//! currents, losses, ripple and ratings (`opd_core::ni_capacitors`, `design/ni_capacitors.md`).

use eframe::egui;
use egui_plot::Line;
use opd_core::ni_capacitors::{self as nc, Bank, Build, Need, Problem, Side};
use opd_core::nonisolated as ni;
use opd_core::topology::Topology;

use crate::caps_tab::bank_editor;
use crate::help::Help;
use crate::{eng, plot_frame, winding_colour, App};

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Input => "Input",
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
    }
}

impl App {
    /// The banks in use: the user's, or the starting banks for this stage until the tab is first opened.
    pub(crate) fn ni_caps_build(&self) -> Build {
        self.ni_caps.clone().unwrap_or_else(|| Build::new(&self.ni_spec()))
    }

    /// The banks as the control loop, the input filter and the LTspice files should see them: ceramics at their DC-bias
    /// capacitance at the highest DC voltage (the problem checks and the losses derate per corner in `evaluate`).
    pub(crate) fn ni_caps_models(&self) -> Build {
        self.ni_caps_build().effective_worst(&self.ni_spec())
    }

    pub(crate) fn ni_caps_problems(&self) -> Vec<String> {
        self.memo.get("ni_caps_problems", self.ni_key(), || self.ni_caps_problems_now())
    }

    fn ni_caps_problems_now(&self) -> Vec<String> {
        if !self.ind_ready() {
            return Vec::new();
        }
        nc::check(&self.ni_spec(), self.ni_l_eff(), &self.ni_caps_build()).iter().map(problem_text).collect()
    }

    pub(crate) fn ni_caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: input and output capacitors", self.topology.name()));
        if !self.ind_ready() {
            ui.label("Complete the requirements (tab 1) for this topology first.");
            return;
        }
        ui.label(
            "The tables are the parts you use (they start as typical parts: type your datasheet values, with the \
             capacitance a ceramic keeps at its DC voltage). What the design needs is shown above each bank.",
        );
        self.op_sliders(ui);
        let (s, l) = (self.ni_spec(), self.ni_l_eff());
        let (vin, load) = (self.vin, self.load);
        let p = ni::operate(&s, l, vin, load);
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        let b = self.ni_caps.get_or_insert_with(|| Build::new(&s));
        let r = nc::evaluate(&s, b, &p);
        let (need_in, need_out) = nc::needs(&s, l, b);
        let sign = if s.topology == Topology::InvertingBuckBoost { "−" } else { "" };

        ui.add_space(4.0);
        let input_current = match s.topology {
            Topology::Boost => "the inductor current",
            _ => "the switch current (pulsed)",
        };
        ui.strong("Input capacitors");
        ui.small(format!("They carry the AC part of {input_current}; the source supplies only its average (assumption A1)."));
        let derating = b.derating;
        bank_header(ui, "in", &mut b.input, &mut b.ripple_in, s.vin_min, s.vin_max, "Vin min", derating, &need_in, r.ripple_in, p.i_cin_rms, s.fsw);
        if let Some(v) = bank_editor(ui, "ni-bank-in", &mut b.input.parts, false, true, Some(&r.input), &lib) {
            b.input.v_rated = rating_after_add(b.input.v_rated, v);
        }

        ui.separator();
        let output_current = match s.topology {
            Topology::Buck | Topology::SyncBuck => "the inductor current (a triangle)",
            _ => "the rectifier current (pulsed)",
        };
        ui.strong("Output capacitors");
        ui.small(format!("They carry the AC part of {output_current}; the load draws a constant current (assumption A2)."));
        bank_header(ui, "out", &mut b.output, &mut b.ripple_out, s.vout, s.vout, &format!("{sign}Vout"), derating, &need_out, r.ripple_out, p.i_cout_rms, s.fsw);
        if let Some(v) = bank_editor(ui, "ni-bank-out", &mut b.output.parts, false, true, Some(&r.output), &lib) {
            b.output.v_rated = rating_after_add(b.output.v_rated, v);
        }
        ui.horizontal(|ui| {
            ui.label("Voltage derating (both banks)");
            let mut pct = b.derating * 100.0;
            if ui.add(crate::typed(&mut pct).range(10.0..=100.0).suffix(" % of the rating")).changed() {
                b.derating = pct / 100.0;
            }
            ui.separator();
            ui.label(format!("ESR losses at this point: input {}, output {}", eng(r.input.loss, "W"), eng(r.output.loss, "W")));
        });
        ui.small(
            "Currents shared over the harmonics of the real waveform (each part by its impedance); ripple from ESR and C \
             without the ESL edge spikes (A4, A5). Not modelled: ceramic capacitance loss with DC bias and temperature \
             (enter the effective value), ageing, the load step (A7, A9).",
        );

        ui.separator();
        ui.strong(format!("Ripple over one period at Vin {vin} V, {:.0} % load", load * 100.0));
        let mv = |tr: &opd_core::waveform::Trace| -> Vec<[f64; 2]> { tr.iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect() };
        ui.columns(2, |cols| {
            let link = egui::Id::unique("ni-ripple");
            cols[0].label("Input");
            plot_frame("ni-rip-in", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut cols[0], |pl| {
                pl.line(Line::new("Input ripple", mv(&r.v_in)).color(winding_colour(0)).width(1.5).allow_band(false));
            });
            cols[1].label("Output");
            plot_frame("ni-rip-out", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut cols[1], |pl| {
                pl.line(Line::new("Output ripple", mv(&r.v_out)).color(winding_colour(1)).width(1.5).allow_band(false));
            });
        });

        ui.separator();
        let problems = self.ni_caps_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// A library part's rating joins the bank: the bank is as strong as its weakest part (0 = not set yet).
pub(crate) fn rating_after_add(bank: f64, part: f64) -> f64 {
    match (bank > 0.0, part > 0.0) {
        (true, true) => bank.min(part),
        (false, _) => part,
        (true, false) => bank,
    }
}

/// The bank's limits (ripple, rating) and what the design needs, above its parts table.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bank_header(ui: &mut egui::Ui, id: &str, bank: &mut Bank, ripple: &mut f64, v_ref: f64, v_dc: f64, ref_name: &str, derating: f64, need: &Need, ripple_now: f64, i_rms: f64, fsw: f64) {
    let limit = *ripple * v_ref;
    ui.horizontal_wrapped(|ui| {
        ui.label("Ripple limit");
        let mut pct = *ripple * 100.0;
        if ui.add(crate::typed(&mut pct).range(0.01..=50.0).suffix(format!(" % of {ref_name}"))).changed() {
            *ripple = pct / 100.0;
        }
        ui.label(format!("= {} p-p", eng(limit, "V")));
        ui.separator();
        ui.label("Rated voltage");
        ui.add(crate::typed(&mut bank.v_rated).range(0.0..=2000.0).suffix(" V"))
            .help("Rated voltage of the lowest-rated part in the bank (0 = not checked). Adding a library part sets it.");
        let sugg = nc::standard_rating(v_dc, derating);
        if bank.v_rated != sugg && ui.small_button(format!("Use {sugg} V")).help("The next standard rating with the DC voltage within the derating").clicked() {
            bank.v_rated = sugg;
        }
        let allowed = derating * bank.v_rated;
        let (little, over) = (bank.v_rated > 0.0 && v_dc > crate::derating_ui::LITTLE_MARGIN * allowed, bank.v_rated > 0.0 && v_dc > allowed);
        let colour = if over { egui::Color32::RED } else if little { crate::derating_ui::AMBER } else { ui.visuals().text_color() };
        let note = if !over && little { ", little margin" } else { "" };
        ui.colored_label(colour, format!("DC {} (allowed {}{note})", eng(v_dc, "V"), eng(allowed, "V")));
    });
    egui::Grid::new(("ni-need", id)).num_columns(4).striped(true).show(ui, |ui| {
        ui.strong("");
        ui.strong("Needs").help("At the worse of Vin min and max, full load. Capacitance with zero ESR, ESR with infinite capacitance: the real bank needs margin on both (A6).");
        ui.strong("Bank");
        ui.strong("");
        ui.end_row();
        ui.label("Capacitance");
        ui.monospace(format!("≥ {}", eng(need.c, "F")));
        // Ceramics lose capacitance under DC bias: the bank is judged at its highest DC voltage.
        let working = nc::Bank { parts: opd_core::capacitors::biased(&bank.parts, v_dc, bank.v_rated), v_rated: bank.v_rated };
        let c = working.capacitance();
        let low = c < need.c;
        ui.colored_label(if low { egui::Color32::RED } else { ui.visuals().text_color() }, egui::RichText::new(eng(c, "F")).monospace());
        ui.small(format!("charge swing {} / ripple limit", eng(need.q_pp, "C")));
        ui.end_row();
        ui.label("ESR").help("Bank: the real part of the bank's impedance at the switching frequency (not the parallel of the ESRs)");
        ui.monospace(format!("≤ {}", eng(need.esr, "Ω")));
        let esr = working.esr_at(fsw);
        ui.monospace(esr.map_or("–".into(), |e| eng(e, "Ω")));
        ui.small(format!("ripple limit / current swing {} p-p", eng(need.i_pp, "A")));
        ui.end_row();
        ui.label("At this point");
        let over = ripple_now > limit;
        ui.colored_label(if over { egui::Color32::RED } else { ui.visuals().text_color() }, egui::RichText::new(format!("{} p-p", eng(ripple_now, "V"))).monospace());
        ui.monospace(format!("{} RMS", eng(i_rms, "A")));
        ui.small("ripple, and the bank's RMS current");
        ui.end_row();
    });
    if bank.parts.iter().any(|p| p.bias != opd_core::capacitors::Bias::Off) {
        let nominal = bank.capacitance();
        let working = nc::Bank { parts: opd_core::capacitors::biased(&bank.parts, v_dc, bank.v_rated), v_rated: bank.v_rated }.capacitance();
        ui.small(format!(
            "DC bias: the ceramics keep {} of {} ({:.0} %) at {} DC on a {} rating (generic curves, a guess: type the datasheet value and choose Off when known).",
            eng(working, "F"), eng(nominal, "F"), 100.0 * working / nominal.max(1e-30), eng(v_dc, "V"), eng(bank.v_rated, "V")
        ));
    }
}
