// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 "Capacitors": the input (bulk) and output capacitor banks (`opd_core::capacitors`,
//! `design/flyback_capacitors.md`).

use eframe::egui;

use crate::help::Help;
use egui_plot::Line;
use opd_core::capacitors::{self as caps, AcInput, BankResult, CapPart};
use opd_core::flyback::operate;
use opd_core::waveform::waveforms;

use crate::{eng, number, plot_frame, winding_colour, App};

pub fn problem_text(p: &caps::Problem, app: &App) -> String {
    let bank = |o: &Option<usize>| match o {
        None => "Input".to_string(),
        Some(k) => app.spec.outputs.get(*k).map_or("?".into(), |x| format!("{} output", x.name)),
    };
    match p {
        caps::Problem::PartCurrent { output, part, i, limit } => {
            format!("{} bank, {part}: {} RMS per part above its rating {}", bank(output), eng(*i, "A"), eng(*limit, "A"))
        }
        caps::Problem::OutputRipple { output, vin, ripple, limit } => format!(
            "{} ripple {} p-p at Vin {vin} V, full load (limit {})",
            app.spec.outputs.get(*output).map_or("?", |o| o.name.as_str()),
            eng(*ripple, "V"),
            eng(*limit, "V")
        ),
        caps::Problem::BulkTooSmall { have, need } => format!("Bulk capacitance {} below the {} needed", eng(*have, "F"), eng(*need, "F")),
        caps::Problem::LineTooLow { v_pk } => format!("Line peak {} is not above the converter's minimum input", eng(*v_pk, "V")),
        caps::Problem::EmptyBank { output } => format!("{} bank has no capacitors", bank(output)),
    }
}

/// One bank: editable parts with their results next to them; edits go into `parts`. Returns the rated voltage of
/// a part just added from the library.
/// `with_bias`: offer the DC-bias choice per part (the banks that have a rated voltage: not the flyback's or the PFC's).
pub(crate) fn bank_editor(ui: &mut egui::Ui, id: &str, parts: &mut Vec<CapPart>, lf: bool, with_bias: bool, res: Option<&BankResult>, lib: &[opd_db::CapRow]) -> Option<f64> {
    let mut added = None;
    let mut remove = None;
    egui::Grid::new(id).num_columns(11 + usize::from(lf) + usize::from(with_bias)).striped(true).show(ui, |ui| {
        let mut heads = vec!["Part", "×", "C"];
        if with_bias {
            heads.push("DC bias");
        }
        heads.push("ESR");
        if lf {
            heads.push("ESR (2·f_line)");
        }
        heads.extend(["ESL", "I_rms rating", "I sw", "I line", "I per part", "Loss", ""]);
        for h in heads {
            ui.strong(h);
        }
        ui.end_row();
        for (k, p) in parts.iter_mut().enumerate() {
            ui.add_sized([170.0, 20.0], egui::TextEdit::singleline(&mut p.name));
            ui.add(crate::typed(&mut p.count).range(1..=100));
            let drag = |ui: &mut egui::Ui, v: &mut f64, scale: f64, suffix: &str| {
                let mut shown = *v * scale;
                if ui.add(crate::typed(&mut shown).suffix(suffix).range(0.0..=f64::MAX)).changed() {
                    *v = shown / scale;
                }
            };
            drag(ui, &mut p.c, 1e6, " µF");
            if with_bias {
                egui::ComboBox::from_id_salt((id, "bias", k)).selected_text(p.bias.name()).width(120.0).show_ui(ui, |ui| {
                    for b in opd_core::capacitors::Bias::ALL {
                        ui.selectable_value(&mut p.bias, b, b.name());
                    }
                })
                .response
                .help("How the capacitance falls with the DC voltage across the bank. Off: the C box is the working value (type the datasheet's value at the DC voltage). X7R / X5R: the C box is the value at 0 V and a generic curve (a guess, not data for any part) derates it at the bank's DC voltage and rated voltage. C0G / NP0: no loss to speak of.");
            }
            drag(ui, &mut p.esr, 1e3, " mΩ");
            if lf {
                drag(ui, &mut p.esr_lf, 1e3, " mΩ");
            }
            drag(ui, &mut p.esl, 1e9, " nH");
            drag(ui, &mut p.i_rms_max, 1.0, " A");
            match res.and_then(|r| r.parts.get(k)) {
                Some(r) => {
                    ui.monospace(eng(r.i_hf, "A"));
                    ui.monospace(if lf { eng(r.i_lf, "A") } else { "–".into() });
                    let over = p.i_rms_max > 0.0 && r.i_rms_each > p.i_rms_max;
                    let colour = if over { egui::Color32::RED } else { ui.visuals().text_color() };
                    ui.colored_label(colour, egui::RichText::new(eng(r.i_rms_each, "A")).monospace());
                    ui.monospace(eng(r.loss, "W"));
                }
                None => {
                    for _ in 0..4 {
                        ui.label("");
                    }
                }
            }
            if ui.small_button("✖").help("Remove this part").clicked() {
                remove = Some(k);
            }
            ui.end_row();
        }
    });
    if let Some(k) = remove {
        parts.remove(k);
    }
    ui.horizontal(|ui| {
        if ui.small_button("Add part").clicked() {
            parts.push(parts.last().cloned().unwrap_or_else(|| caps::Build::output_bank()[0].clone()));
        }
        if !lib.is_empty() {
            egui::ComboBox::from_id_salt((id, "lib")).selected_text("Add from library").width(260.0).show_ui(ui, |ui| {
                for c in lib {
                    let label = format!("{}  ({}, {}, {:.0} V, ESR {})", c.part.name, c.kind, eng(c.part.c, "F"), c.v_rated, eng(c.part.esr, "Ω"));
                    if ui.selectable_label(false, label).clicked() {
                        parts.push(c.part.clone());
                        added = Some(c.v_rated);
                    }
                }
            });
        }
    });
    added
}

impl App {
    /// The input power the bulk capacitor sees: output plus every loss except the input capacitors' own.
    fn input_power(&self, vin: f64, load: f64) -> f64 {
        let (spec, design) = self.stage();
        let b = opd_core::budget::budget(&spec, &design, &self.parts(), vin, load);
        let p_input_caps: f64 = b.items.iter().filter(|i| i.name == "Input capacitors").map(|i| i.p).sum();
        b.p_out + b.p_loss - p_input_caps
    }

    pub(crate) fn caps_problems(&self) -> Vec<caps::Problem> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let (spec, design) = self.stage();
        let p_in = self.input_power(spec.vin_min, 1.0);
        caps::check(&spec, &design, &self.caps, p_in)
    }

    pub(crate) fn caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Capacitors");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        ui.label(
            "The tables are the parts you use (they start as typical parts: type your datasheet values). \
             What the design needs is shown next to them (\"needs …\", ripple limit, RMS current in red when over the rating).",
        );
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (spec, design) = self.stage();
        let op = operate(&spec, &design, vin, load);
        let p_in = self.input_power(vin, load);
        let p_in_full = self.input_power(spec.vin_min, 1.0);
        let r = caps::evaluate(&spec, &self.caps, &op, p_in);
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        // Schematic of the banks (maintainer's review K1), collapsible.
        egui::CollapsingHeader::new("Schematic").id_salt("caps-schematic").default_open(true).show(ui, |ui| {
            let part = |prefix: &str, i: usize, p: &CapPart, res: Option<&caps::PartResult>| crate::schematic::CapLabel {
                label: format!("{prefix}{}: {}× {}", i + 1, p.count, eng(p.c, "F")),
                info: format!(
                    "{prefix}{}: {} — {} × {}, ESR {}{}",
                    i + 1,
                    p.name,
                    p.count,
                    eng(p.c, "F"),
                    eng(p.esr, "Ω"),
                    res.map_or(String::new(), |q| format!(": {} RMS each, loss {} at this operating point", eng(q.i_rms_each, "A"), eng(q.loss, "W")))
                ),
            };
            let input: Vec<_> = self.caps.input.iter().enumerate().map(|(i, p)| part("C_in", i, p, r.input.parts.get(i))).collect();
            let outputs: Vec<_> = spec
                .outputs
                .iter()
                .enumerate()
                .map(|(k, o)| {
                    let bank = self.caps.outputs.get(k).map(|b| b.iter().enumerate().map(|(i, p)| part(&format!("C{}.", k + 1), i, p, r.outputs.get(k).and_then(|x| x.parts.get(i)))).collect()).unwrap_or_default();
                    let load = format!("{}: {} at {}, {:.0} % load", o.name, eng(o.vout, "V"), eng(op.secondaries[k].iout, "A"), load * 100.0);
                    (o.name.clone(), bank, load)
                })
                .collect();
            crate::schematic::capacitors(ui, self.caps.ac.is_some(), &input, &outputs);
        });
        let ripples = caps::output_ripple(&spec, &self.caps, &op, caps::RIPPLE_POINTS);
        let c = &mut self.caps;

        ui.add_space(4.0);
        ui.strong("Input (bulk) capacitors");
        let mut ac_on = c.ac.is_some();
        if ui.checkbox(&mut ac_on, "Rectified AC line in front (bulk capacitor ripple)").changed() {
            c.ac = ac_on.then(|| AcInput { vac_min: 85.0, f_line: 47.0, v_bridge: 2.0, hold_up: 0.0 });
        }
        let have = c.input_capacitance();
        if let Some(ac) = &mut c.ac {
            ui.columns(2, |cols| {
                egui::Grid::new("ac").num_columns(2).striped(true).show(&mut cols[0], |ui| {
                    number(ui, "Lowest line voltage", &mut ac.vac_min, 1.0, "V RMS");
                    number(ui, "Lowest line frequency", &mut ac.f_line, 1.0, "Hz");
                    number(ui, "Bridge drop (2 diodes)", &mut ac.v_bridge, 1.0, "V");
                    number(ui, "Hold-up time (0 = none)", &mut ac.hold_up, 1e3, "ms");
                });
                let ui = &mut cols[1];
                match caps::bulk_required(ac, spec.vin_min, p_in_full) {
                    Some(b) => {
                        ui.label(format!(
                            "Line peak {}, valley allowed down to {} (the converter's Vin min). At {} in (Vin min, full load) \
                             it needs {} for the ripple{}.",
                            eng(b.v_pk, "V"),
                            eng(b.v_min, "V"),
                            eng(p_in_full, "W"),
                            eng(b.c_ripple, "F"),
                            if ac.hold_up > 0.0 { format!(" and {} for the hold-up", eng(b.c_hold_up, "F")) } else { String::new() }
                        ));
                        let colour = if have < b.c_required { egui::Color32::RED } else { ui.visuals().text_color() };
                        ui.colored_label(colour, format!("Bank: {} (needs {}).", eng(have, "F"), eng(b.c_required, "F")));
                    }
                    None => {
                        ui.colored_label(egui::Color32::RED, "The line peak is not above the converter's minimum input.");
                    }
                }
                if let Some((i, v)) = r.bulk_ripple {
                    ui.label(format!("At this operating point: line ripple current {} RMS, valley {}.", eng(i, "A"), eng(v, "V")));
                }
                ui.small("Ideal bridge, no line impedance (exact for that circuit; real charging pulses are wider and the RMS a little lower).");
            });
        }
        bank_editor(ui, "bank-in", &mut c.input, c.ac.is_some(), false, Some(&r.input), &lib);
        ui.small(format!("Switching-frequency part of the input current: {} RMS (power stage C_in).", eng(op.i_cin_rms, "A")));

        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Output capacitors");
            ui.label("  ripple limit");
            let mut pct = c.ripple_limit * 100.0;
            if ui.add(crate::typed(&mut pct).range(0.01..=50.0).suffix(" % of Vout")).changed() {
                c.ripple_limit = pct / 100.0;
            }
        });
        for (k, o) in spec.outputs.iter().enumerate() {
            let limit = c.ripple_limit * o.vout;
            let ripple = ripples.get(k).copied().unwrap_or(0.0);
            let colour = if ripple > limit { egui::Color32::RED } else { ui.visuals().text_color() };
            ui.horizontal(|ui| {
                ui.colored_label(winding_colour(k + 1), egui::RichText::new(&o.name).strong());
                ui.colored_label(colour, format!("ripple {} p-p (limit {}), capacitor current {} RMS", eng(ripple, "V"), eng(limit, "V"), eng(op.secondaries[k].i_cout_rms, "A")));
            });
            if let Some(bank) = c.outputs.get_mut(k) {
                bank_editor(ui, &format!("bank-{k}"), bank, false, false, r.outputs.get(k), &lib);
            }
            ui.add_space(4.0);
        }
        ui.small(
            "Currents shared over the harmonics of the real waveform (each part by its impedance); ripple from ESR and C \
             without the ESL edge spikes. Starting parts are typical values: enter datasheet values.",
        );

        ui.separator();
        ui.strong(format!("Output ripple over one period at Vin {vin} V, {:.0} % load", load * 100.0));
        let period = 1.0 / spec.fsw;
        let w = waveforms(&op, 1);
        let traces: Vec<_> = self.caps.outputs.iter().zip(&w.secondaries).map(|(parts, tr)| caps::bank_voltage(parts, tr, period, 400)).collect();
        plot_frame("ripple", egui::Id::unique("ripple-link"), 180.0, "t (µs)", "ΔV (mV)").show(ui, |p| {
            for (k, (o, tr)) in spec.outputs.iter().zip(&traces).enumerate() {
                let pts: Vec<[f64; 2]> = tr.iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect();
                p.line(Line::new(o.name.clone(), pts).color(winding_colour(k + 1)).width(1.5).allow_band(false));
            }
        });

        ui.separator();
        let problems = self.caps_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for p in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", problem_text(p, self)));
        }
    }
}
