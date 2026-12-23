// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8: conducted emissions and the input filter (opd-core::emi): DM and CM spectra against the CISPR 32
//! limits, the filter parts with suggestions, the filter / converter interaction and the earth leakage.

use eframe::egui;

use crate::help::Help;
use egui_plot::{HLine, Line, LineStyle, Points};
use opd_core::emi::{self, Build, Class, Problem, Sources};
use opd_core::flyback::operate;

use crate::control_tab::{bode_frame, row};
use crate::{eng, winding_colour, App};

/// Tab 8 state: the filter and whether its inductors (and damping) follow the suggestions.
pub struct Emi {
    pub build: Build,
    pub follow: bool,
}

impl Default for Emi {
    fn default() -> Self {
        Emi { build: Build::default(), follow: true }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Emission { vin, f, v, limit } => format!(
            "Conducted emission {v:.1} dBµV at {} (Vin {vin} V, full load): over the {limit:.1} dBµV average limit by {:.1} dB",
            eng(*f, "Hz"),
            v - limit
        ),
        Problem::Interaction { f, z_out, r_in } => format!(
            "Filter output impedance {} at {} is within 6 dB of the converter's input resistance {}: it may oscillate (add damping)",
            eng(*z_out, "Ω"),
            eng(*f, "Hz"),
            eng(*r_in, "Ω")
        ),
        Problem::EarthLeakage { i, limit } => {
            format!("Earth leakage {} through a Y capacitor, above {}: smaller Y capacitors", eng(*i, "A"), eng(*limit, "A"))
        }
    }
}

impl App {
    /// Noise sources at (vin, load) on the stage as built, with the switching time of tab 4 for the edges.
    fn emi_sources(&self, vin: f64, load: f64) -> Sources {
        let (spec, design) = self.stage();
        let op = operate(&spec, &design, vin, load);
        let t_edge = opd_core::switching::evaluate(&spec, &design, &self.sw.build, &op).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        emi::sources(&op, spec.fsw, t_edge, emi::F_MAX)
    }

    /// Sources at Vin min and max, full load; the converter's input resistance at Vin min, full load; the
    /// highest line voltage.
    pub(crate) fn emi_inputs(&self) -> (Vec<(f64, Sources)>, f64, f64) {
        let (spec, design) = self.stage();
        let corners = [spec.vin_min, spec.vin_max].iter().map(|&v| (v, self.emi_sources(v, 1.0))).collect();
        let r_in = emi::r_in(spec.vin_min, operate(&spec, &design, spec.vin_min, 1.0).p_in);
        (corners, r_in, spec.vin_max / 2f64.sqrt())
    }

    /// While following, apply the suggested inductors and damping (they do not change the losses, so no guard).
    pub(crate) fn sync_emi(&mut self) {
        if !self.emi.follow || !self.requirements_ok() {
            return;
        }
        let (corners, r_in, _) = self.emi_inputs();
        let src: Vec<Sources> = corners.into_iter().map(|c| c.1).collect();
        let g = emi::suggest(&src, &self.caps.input, &self.emi.build, r_in);
        let b = &mut self.emi.build;
        (b.l_dm, b.l_cm, b.rd, b.cd) = (g.l_dm, g.l_cm, g.rd, g.cd);
    }

    pub(crate) fn emi_problems(&self) -> Vec<Problem> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let (corners, r_in, vac_max) = self.emi_inputs();
        emi::check(&corners, &self.caps.input, &self.emi.build, r_in, vac_max)
    }

    pub(crate) fn emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Conducted emissions and input filter");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (corners, r_in, vac_max) = self.emi_inputs();
        let src: Vec<Sources> = corners.iter().map(|c| c.1.clone()).collect();
        let bulk = self.caps.input.clone();
        let sugg = emi::suggest(&src, &bulk, &self.emi.build, r_in);
        let here = self.emi_sources(vin, load);

        // Schematic of the filter (maintainer's review E1), collapsible.
        egui::CollapsingHeader::new("Schematic").id_salt("emi-schematic").default_open(true).show(ui, |ui| {
            let b = &self.emi.build;
            let lab = |label: String, info: String| crate::schematic::CapLabel { label, info };
            let c_bulk: f64 = bulk.iter().map(|p| p.c * p.count as f64).sum();
            let labels = crate::schematic::EmiLabels {
                lisn: lab("LISN".into(), "LISN per line: 50 Ω receiver ∥ 50 µH; the emissions are read across its 50 Ω.".into()),
                cx: lab(format!("C_X {}", eng(b.cx, "F")), format!("X capacitor across the line, {} (ESR {}): shunts differential-mode noise.", eng(b.cx, "F"), eng(b.cx_esr, "Ω"))),
                l_cm: lab(format!("L_CM {}", eng(b.l_cm, "H")), format!("Common-mode choke, {} per winding: blocks the common-mode current that the drain voltage drives through C_par.", eng(b.l_cm, "H"))),
                l_dm: lab(format!("L_DM {}", eng(b.l_dm, "H")), format!("Differential-mode inductance {} in the loop (half in each line; the CM choke's leakage counts), resistance {}.", eng(b.l_dm, "H"), eng(b.l_dm_dcr, "Ω"))),
                cy: lab(format!("C_Y 2× {}", eng(b.cy, "F")), format!("Y capacitors, {} from each line to earth: return the common-mode current before the LISN (limited by the earth leakage, {} allowed).", eng(b.cy, "F"), eng(b.leakage_max, "A"))),
                bulk: lab(format!("C_bulk {}", eng(c_bulk, "F")), format!("Bulk bank {} (tab 5): shunts the switching current.", eng(c_bulk, "F"))),
                damping: (b.rd > 0.0 && b.cd > 0.0).then(|| lab(format!("R_d {}\nC_d {}", eng(b.rd, "Ω"), eng(b.cd, "F")), format!("Damping branch {} in series with {}: keeps the filter's output impedance below the converter's negative input resistance.", eng(b.rd, "Ω"), eng(b.cd, "F")))),
                c_par: lab(format!("C_par {}", eng(b.c_par, "F")), format!("Drain-to-earth capacitance {} (heatsink, transformer, layout): the switching node drives the common-mode noise through it.", eng(b.c_par, "F"))),
                bridge: true,
                lines: ("L", "N"),
                converter: "flyback".into(),
                filter: true,
                second: None,
            };
            crate::schematic::emi_filter(ui, &labels);
        });

        ui.add_space(4.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let e = &mut self.emi;
            ui.horizontal(|ui| {
                ui.checkbox(&mut e.follow, "Follow suggestions")
                    .help("L_DM, L_CM and the damping track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    e.follow = true;
                }
            });
            let b = &mut e.build;
            let mut edited = false;
            egui::Grid::new("emi-in").num_columns(3).striped(true).show(ui, |ui| {
                ui.label("Limit");
                ui.label("");
                egui::ComboBox::from_id_salt("emi-class")
                    .selected_text(match b.class {
                        Class::B => "Class B (residential)",
                        Class::A => "Class A (industrial)",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut b.class, Class::B, "Class B (residential)");
                        ui.selectable_value(&mut b.class, Class::A, "Class A (industrial)");
                    });
                ui.end_row();
                row(ui, "Margin to aim for", None, &mut b.margin, 1.0, "dB");
                ui.strong("Filter");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                row(ui, "X capacitor", None, &mut b.cx, 1e9, "nF");
                row(ui, "X capacitor ESR", None, &mut b.cx_esr, 1e3, "mΩ");
                edited |= row(ui, "DM inductance (loop)", Some(sugg.l_dm), &mut b.l_dm, 1e6, "µH");
                row(ui, "DM inductor resistance", None, &mut b.l_dm_dcr, 1e3, "mΩ");
                edited |= row(ui, "CM choke", Some(sugg.l_cm), &mut b.l_cm, 1e3, "mH");
                row(ui, "Y capacitor (each, line to earth)", None, &mut b.cy, 1e9, "nF");
                edited |= row(ui, "Damping R (across bulk)", Some(sugg.rd), &mut b.rd, 1.0, "Ω");
                edited |= row(ui, "Damping C", Some(sugg.cd), &mut b.cd, 1e6, "µF");
                ui.strong("Parasitics and safety");
                ui.end_row();
                row(ui, "Drain to earth", None, &mut b.c_par, 1e12, "pF");
                row(ui, "Earth leakage limit", None, &mut b.leakage_max, 1e3, "mA");
            });
            if edited {
                e.follow = false;
            }
            if !sugg.met {
                ui.colored_label(egui::Color32::RED, "The suggestion ran out of inductance (100 mH): more X / Y capacitance, less drain-to-earth capacitance.");
            }
            ui.small(
                "Suggested: the smallest E12 inductances that put every harmonic's total the margin below the average limit at \
                 Vin min and max, full load (the larger of DM and CM is raised first); damping only when the filter comes within \
                 6 dB of the converter's input resistance. The CM choke's leakage counts towards the DM inductance. Drain to earth: \
                 GUESS, mostly the heatsink (tie it to the primary return) and the transformer to an earthed output.",
            );

            let ui = &mut cols[1];
            let b = &self.emi.build;
            let lines = emi::spectrum(&here, &bulk, b);
            egui::Grid::new("emi-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                let show = |w: Option<(emi::Line, f64)>, sel: fn(&emi::Line) -> f64| {
                    w.map_or("-".into(), |(l, over)| format!("{:.1} dBµV at {} ({:+.1} dB to the limit)", sel(&l), eng(l.f, "Hz"), over))
                };
                ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
                ui.end_row();
                r(ui, "Worst total", show(emi::worst(&lines, b.class, |l| l.total), |l| l.total));
                r(ui, "Worst DM", show(emi::worst(&lines, b.class, |l| l.dm), |l| l.dm));
                r(ui, "Worst CM", show(emi::worst(&lines, b.class, |l| l.cm), |l| l.cm));
                for (v, s) in &corners {
                    r(ui, &format!("Worst total, Vin {v} V full load"), show(emi::worst(&emi::spectrum(s, &bulk, b), b.class, |l| l.total), |l| l.total));
                }
                let (ratio, f) = emi::interaction(&bulk, b, r_in);
                r(ui, "Converter input resistance", format!("{} (Vin {} V, full load)", eng(r_in, "Ω"), self.spec.vin_min));
                r(ui, "Filter |Z_out| peak", format!("{} at {} ({:.1} dB below)", eng(ratio * r_in, "Ω"), eng(f, "Hz"), -20.0 * ratio.log10()));
                if b.l_dm > 0.0 && b.cx > 0.0 {
                    r(ui, "X cap / DM resonance", eng(1.0 / (2.0 * std::f64::consts::PI * (b.l_dm * b.cx).sqrt()), "Hz"));
                }
                r(ui, "Earth leakage (each Y cap)", format!("{} at {:.0} V, {:.0} Hz", eng(emi::leakage(b, vac_max), "A"), vac_max, emi::F_LINE_LEAKAGE));
            });

            ui.add_space(6.0);
            ui.label(
                "Line → LISN → X cap → CM choke + DM inductance → Y caps to earth → bridge → bulk (+ damping) → converter",
            );
        });

        ui.separator();
        let b = &self.emi.build;
        let lines = emi::spectrum(&here, &bulk, b);
        ui.strong(format!("Conducted emissions per line at Vin {vin} V, {:.0} % load (harmonics of {})", load * 100.0, eng(self.spec.fsw, "Hz")));
        let x = |f: f64| f.log10();
        let pts = |sel: fn(&emi::Line) -> f64| lines.iter().map(|l| [x(l.f), sel(l)]).collect::<Vec<[f64; 2]>>();
        let limit = |qp: bool| {
            (0..=200)
                .map(|i| emi::F_MIN * (emi::F_MAX / emi::F_MIN).powf(i as f64 / 200.0))
                .filter_map(|f| emi::limits(b.class, f).map(|(q, a)| [x(f), if qp { q } else { a }]))
                .collect::<Vec<[f64; 2]>>()
        };
        let text = ui.visuals().text_color();
        bode_frame("emi-spec", egui::Id::unique("emi-spec"), "dBµV").default_y_bounds(0.0, 100.0).show(ui, |p| {
            p.line(Line::new("Total |DM| + |CM|", pts(|l| l.total)).color(text).width(1.5));
            p.points(Points::new("DM", pts(|l| l.dm)).color(winding_colour(1)).radius(2.0));
            p.points(Points::new("CM", pts(|l| l.cm)).color(winding_colour(2)).radius(2.0));
            p.line(Line::new("Quasi-peak limit", limit(true)).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            p.line(Line::new("Average limit", limit(false)).color(egui::Color32::RED).width(1.5));
        });
        ui.strong("Filter output impedance against the converter's input resistance (Middlebrook)");
        let (lo, hi, n) = emi::Z_SWEEP;
        let z: Vec<[f64; 2]> = (0..n)
            .map(|i| lo * (hi / lo).powf(i as f64 / (n - 1) as f64))
            .map(|f| [x(f), 20.0 * emi::z_filter_out(&bulk, b, f).abs().log10()])
            .collect();
        bode_frame("emi-z", egui::Id::unique("emi-z"), "dBΩ").show(ui, |p| {
            p.line(Line::new("|Z_out| of the filter", z).color(winding_colour(0)).width(1.5));
            p.hline(HLine::new("Converter |R_in| = V²/P", 20.0 * r_in.log10()).color(egui::Color32::RED));
            p.hline(HLine::new("R_in − 6 dB", 20.0 * (r_in / 2.0).log10()).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        });
        ui.small(
            "Model: ideal waveforms (no leakage spike or ringing: real spectra above a few MHz are usually higher), edges from the \
             tab 4 switching time, bridge taken as conducting, LISN 50 Ω ∥ 50 µH per line, DM and CM added in the worse phase. \
             Every harmonic is a steady line, so its average equals its peak: the average limit decides. Not modelled: the \
             transformer's primary-secondary capacitance, choke self-resonance, radiated emissions.",
        );

        ui.separator();
        let problems = self.emi_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full load)");
        }
        for p in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", problem_text(p)));
        }
    }
}
