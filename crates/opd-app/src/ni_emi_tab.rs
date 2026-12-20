// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8 for the non-isolated topologies (slice 2): conducted emissions against CISPR 32 or CISPR 25 and the DC input
//! filter with suggestions and the Middlebrook check (`opd_core::ni_emi`, `design/ni_emi.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, Points};
use opd_core::capacitors::CapPart;
use opd_core::emi::{Class, Line as EmiLine, Sources};
use opd_core::ni_emi::{self as ne, Build, Problem, Standard};
use opd_core::ni_switching as nsw;
use opd_core::nonisolated as ni;

use crate::control_tab::{bode_frame, row};
use crate::help::Help;
use crate::{eng, winding_colour, App};

/// Tab 8 state for the non-isolated stages: the filter and whether it follows the suggestions.
#[derive(Debug, Clone)]
pub struct NiEmi {
    pub build: Build,
    pub follow: bool,
}

impl Default for NiEmi {
    fn default() -> Self {
        NiEmi { build: Build::default(), follow: true }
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
    }
}

const STANDARDS: [Standard; 7] = [
    Standard::Cispr32(Class::B),
    Standard::Cispr32(Class::A),
    Standard::Cispr25(5),
    Standard::Cispr25(4),
    Standard::Cispr25(3),
    Standard::Cispr25(2),
    Standard::Cispr25(1),
];

/// What the shared tab 8 panel shows (the buck / boost and forward families).
pub(crate) struct EmiView<'a> {
    pub corners: &'a [(f64, Sources)],
    pub r_in: f64,
    pub bank: &'a [CapPart],
    pub sugg: &'a ne::Suggestion,
    pub here: &'a Sources,
    pub vin: f64,
    pub load: f64,
    pub vin_min: f64,
    pub fsw: f64,
    /// The converter's name in the schematic, what drives C_par (its tooltip), and a family's own model note.
    pub converter: String,
    pub c_par_info: String,
    pub note: &'a str,
}

/// Tab 8's schematic, filter editor, results, spectrum and filter-impedance plots (without the problems).
pub(crate) fn emi_panel(ui: &mut egui::Ui, e: &mut NiEmi, v: &EmiView) {
    let (corners, r_in, bank, sugg, here) = (v.corners, v.r_in, v.bank, v.sugg, v.here);
    let (vin, load, vin_min, fsw) = (v.vin, v.load, v.vin_min, v.fsw);
    let c_bank: f64 = bank.iter().map(|p| p.c * p.count as f64).sum();
    // Schematic of the filter, collapsible (as the flyback's tab 8).
    egui::CollapsingHeader::new("Schematic").id_salt("ni-emi-schematic").default_open(true).show(ui, |ui| {
        let b = &e.build;
        let lab = |label: String, info: String| crate::schematic::CapLabel { label, info };
        let labels = crate::schematic::EmiLabels {
            lisn: lab("LISN".into(), format!("LISN per line: 50 Ω receiver ∥ {} ({}); the emissions are read across its 50 Ω.", eng(b.standard.lisn_l(), "H"), b.standard.name())),
            cx: lab(format!("C_line {}", eng(b.c_line, "F")), format!("Line-side capacitor across the input, {} (ESR {}): with the DM inductance it forms the filter; the inductance needed falls as it grows.", eng(b.c_line, "F"), eng(b.c_line_esr, "Ω"))),
            l_cm: lab(format!("L_CM {}", eng(b.l_cm, "H")), format!("Common-mode choke, {} per winding: blocks the common-mode current the switch node drives through C_par (none needed when there is no chassis connection).", eng(b.l_cm, "H"))),
            l_dm: lab(format!("L_DM {}", eng(b.l_dm, "H")), format!("Differential-mode inductance {} for both lines together (half in each line; the CM choke's leakage counts), resistance {}.", eng(b.l_dm, "H"), eng(b.l_dm_dcr, "Ω"))),
            cy: lab(format!("C_Y 2× {}", eng(b.cy, "F")), format!("Y capacitors, {} from each line to chassis: return the common-mode current before the LISN.", eng(b.cy, "F"))),
            bulk: lab(format!("C_in {}", eng(c_bank, "F")), format!("Input bank {} (tab 5): carries the switching current's AC part.", eng(c_bank, "F"))),
            damping: (b.filter && b.rd > 0.0 && b.cd > 0.0).then(|| lab(format!("R_d {}\nC_d {}", eng(b.rd, "Ω"), eng(b.cd, "F")), format!("Damping branch {} in series with {}: keeps the filter's output impedance below the converter's negative input resistance (Middlebrook).", eng(b.rd, "Ω"), eng(b.cd, "F")))),
            c_par: lab(format!("C_par {}", eng(b.c_par, "F")), format!("{} {} (heatsink, layout; GUESS unless measured): drives the common-mode noise.", v.c_par_info, eng(b.c_par, "F"))),
            bridge: false,
            lines: ("+", "−"),
            converter: v.converter.clone(),
            filter: b.filter,
            second: None,
        };
        crate::schematic::emi_filter(ui, &labels);
    });
    ui.add_space(4.0);
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        ui.horizontal(|ui| {
            ui.checkbox(&mut e.follow, "Follow suggestions").help("L_DM, L_CM, the Y capacitors and the damping track the suggestions; editing one switches this off");
            if ui.button("Use the suggestions").clicked() {
                e.follow = true;
            }
        });
        let b = &mut e.build;
        ui.horizontal(|ui| {
            ui.label("Filter");
            ui.radio_value(&mut b.filter, true, "Fitted").help("The filter below between the supply and the input bank");
            ui.radio_value(&mut b.filter, false, "None (input bank only)")
                .help("No filter: the emissions with the tab 5 input bank alone (some designs need none). The values below are kept for when it is fitted again; the suggestions still show what a filter would need.");
        });
        let fitted = b.filter;
        let mut edited = false;
        egui::Grid::new("ni-emi-in").num_columns(3).striped(true).show(ui, |ui| {
            ui.label("Standard");
            ui.label("");
            egui::ComboBox::from_id_salt("ni-emi-std").selected_text(b.standard.name()).show_ui(ui, |ui| {
                for s in STANDARDS {
                    ui.selectable_value(&mut b.standard, s, s.name());
                }
            });
            ui.end_row();
            row(ui, "Margin to aim for", None, &mut b.margin, 1.0, "dB");
            ui.strong("Filter");
            ui.strong("Suggested");
            ui.strong(if fitted { "Used" } else { "Used (not fitted)" });
            ui.end_row();
            row(ui, "Line-side capacitor", None, &mut b.c_line, 1e6, "µF");
            row(ui, "Line-side capacitor ESR", None, &mut b.c_line_esr, 1e3, "mΩ");
            edited |= row(ui, "DM inductance (loop)", Some(sugg.l_dm), &mut b.l_dm, 1e6, "µH");
            row(ui, "DM inductor resistance", None, &mut b.l_dm_dcr, 1e3, "mΩ");
            edited |= row(ui, "CM choke", Some(sugg.l_cm), &mut b.l_cm, 1e6, "µH");
            edited |= row(ui, "Y capacitor (each, line to chassis)", Some(sugg.cy), &mut b.cy, 1e9, "nF");
            edited |= row(ui, "Damping R (across the input bank)", Some(sugg.rd), &mut b.rd, 1.0, "Ω");
            edited |= row(ui, "Damping C", Some(sugg.cd), &mut b.cd, 1e6, "µF");
            ui.strong("Parasitics");
            ui.end_row();
            row(ui, "Switch node to chassis", None, &mut b.c_par, 1e12, "pF");
        });
        if edited {
            e.follow = false;
        }
        if !sugg.met {
            ui.colored_label(egui::Color32::RED, "The suggestion ran out of inductance (8.2 mH): more line-side or Y capacitance, less switch-node capacitance.");
        }
        if !sugg.damped {
            ui.colored_label(
                egui::Color32::RED,
                "Even the largest damping branch (32 × the input bank) leaves the filter within 6 dB of the converter's input resistance: \
                 a larger input bank (tab 5), a smaller DM inductor, or a lower-impedance source.",
            );
        }
        ui.small(format!(
            "Suggested: the smallest E12 inductances (or none) that put every harmonic's total the margin below the average limit \
             at Vin min and max, full load; Y capacitors ({}) first when common mode is the larger part; damping (Erickson's \
             optimum, n = C_d / C{}) only when the filter comes within 6 dB of the converter's input resistance. Input bank \
             {} from tab 5. Switch node to chassis 5 pF and the 1 µF line capacitor are guesses (E8).",
            eng(ne::CY_SUGGEST, "F"),
            sugg.n.map_or(String::new(), |n| format!(" = {n}")),
            eng(c_bank, "F")
        ));

        let ui = &mut cols[1];
        let b = &e.build;
        let lines = ne::spectrum(here, bank, b);
        egui::Grid::new("ni-emi-res").num_columns(2).striped(true).show(ui, |ui| {
            let r = |ui: &mut egui::Ui, a: &str, v: String| {
                ui.label(a);
                ui.monospace(v);
                ui.end_row();
            };
            let show = |w: Option<(EmiLine, f64)>, sel: fn(&EmiLine) -> f64| {
                w.map_or("–".into(), |(l, over)| format!("{:.1} dBµV, {} ({:+.1} dB)", sel(&l), eng(l.f, "Hz"), over))
            };
            ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            ui.end_row();
            r(ui, "Worst total", show(ne::worst(&lines, b.standard, |l| l.total), |l| l.total));
            r(ui, "Worst DM", show(ne::worst(&lines, b.standard, |l| l.dm), |l| l.dm));
            r(ui, "Worst CM", show(ne::worst(&lines, b.standard, |l| l.cm), |l| l.cm));
            for (vc, s) in corners {
                r(ui, &format!("Worst total, Vin {vc} V"), show(ne::worst(&ne::spectrum(s, bank, b), b.standard, |l| l.total), |l| l.total));
            }
            let (ratio, f) = ne::interaction(bank, b, r_in);
            r(ui, "Converter input resistance", format!("{} (Vin {vin_min} V)", eng(r_in, "Ω")));
            r(ui, "Filter |Z_out| peak", format!("{}, {} ({:.1} dB below)", eng(ratio * r_in, "Ω"), eng(f, "Hz"), -20.0 * ratio.log10()));
            if b.filter && b.l_dm > 0.0 && c_bank > 0.0 {
                r(ui, "DM inductance / input bank resonance", eng(1.0 / (2.0 * std::f64::consts::PI * (b.l_dm * c_bank).sqrt()), "Hz"));
            }
            r(ui, "LISN", format!("50 Ω ∥ {} per line", eng(b.standard.lisn_l(), "H")));
        });
        ui.small("Worst values: the harmonic nearest (or furthest over) the average limit; dB to that limit in brackets.");
        ui.small(
            "The DM inductance needed scales with 1 / (line-side capacitance): a larger line-side capacitor (several µF of ceramics) gives a much smaller inductor.",
        );
    });

    ui.separator();
    let b = &e.build;
    let lines = ne::spectrum(here, bank, b);
    ui.strong(format!("Conducted emissions per line at Vin {vin} V, {:.0} % load (harmonics of {})", load * 100.0, eng(fsw, "Hz")));
    let x = |f: f64| f.log10();
    let pts = |sel: fn(&EmiLine) -> f64| lines.iter().map(|l| [x(l.f), sel(l)]).collect::<Vec<[f64; 2]>>();
    let f_top = b.standard.f_max();
    // Limit lines per band (CISPR 25 has gaps between its bands).
    let segments = |qp: bool| -> Vec<Vec<[f64; 2]>> {
        let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
        let mut cur: Vec<[f64; 2]> = Vec::new();
        let mut last: Option<f64> = None;
        for i in 0..=600 {
            let f = 150e3 * (f_top / 150e3).powf(i as f64 / 600.0);
            match ne::limits(b.standard, f) {
                Some((q, a)) => {
                    let v = if qp { q } else { a };
                    if last.is_some_and(|l| (l - v).abs() > 0.5) && !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.push([x(f), v]);
                    last = Some(v);
                }
                None => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                    last = None;
                }
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    };
    let text = ui.visuals().text_color();
    bode_frame("ni-emi-spec", egui::Id::unique("ni-emi-spec"), "dBµV").default_y_bounds(0.0, 100.0).show(ui, |p| {
        p.line(Line::new("Total |DM| + |CM|", pts(|l| l.total)).color(text).width(1.5));
        p.points(Points::new("DM", pts(|l| l.dm)).color(winding_colour(1)).radius(2.0));
        p.points(Points::new("CM", pts(|l| l.cm)).color(winding_colour(2)).radius(2.0));
        for seg in segments(true) {
            p.line(Line::new("Quasi-peak limit", seg).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        }
        for seg in segments(false) {
            p.line(Line::new("Average limit", seg).color(egui::Color32::RED).width(1.5));
        }
    });
    ui.strong("Filter output impedance against the converter's input resistance (Middlebrook)");
    let (lo, hi, n) = opd_core::emi::Z_SWEEP;
    let z: Vec<[f64; 2]> = (0..n).map(|i| lo * (hi / lo).powf(i as f64 / (n - 1) as f64)).map(|f| [x(f), 20.0 * ne::z_out(bank, b, f).log10()]).collect();
    bode_frame("ni-emi-z", egui::Id::unique("ni-emi-z"), "dBΩ").show(ui, |p| {
        p.line(Line::new("|Z_out| of the filter", z).color(winding_colour(0)).width(1.5));
        p.hline(HLine::new("Converter |R_in| = V²/P", 20.0 * r_in.log10()).color(egui::Color32::RED));
        p.hline(HLine::new("R_in − 6 dB", 20.0 * (r_in / 2.0).log10()).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
    });
    ui.small(
        "Model: ideal waveforms (no ringing: real spectra above a few MHz are usually higher), edges from the tab 4 switching \
         time, two LISNs, DM and CM added in the worse phase, every harmonic a steady line (its average equals its peak: the \
         average limit decides). Ideal filter parts: no self-resonance of the inductors or capacitors, a lossless CM choke. \
         CISPR 25 limits written from memory: check them against the standard (E2). Not modelled: radiated emissions, \
         the source's own impedance (E1-E10 in the design note).",
    );
    if !v.note.is_empty() {
        ui.small(v.note);
    }
}

impl App {
    /// Noise sources at (vin, load) on the fed-back stage, edges from the tab 4 switching time.
    fn ni_emi_sources(&self, vin: f64, load: f64) -> Sources {
        let (s, l) = (self.ni_spec(), self.ni_l_eff());
        let p = ni::operate(&s, l, vin, load);
        let t_edge = nsw::evaluate(&s, l, &self.ni_sw.build, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        ne::sources(&s, &p, t_edge, self.ni_emi.build.standard.f_max())
    }

    /// Sources at Vin min and max, full load, and the converter's input resistance V²/P at Vin min, full load (the
    /// input power from the tab 6 budget).
    pub(crate) fn ni_emi_inputs(&self) -> (Vec<(f64, Sources)>, f64) {
        self.memo.get("ni_emi_inputs", self.ni_emi_key(), || self.ni_emi_inputs_now())
    }

    fn ni_emi_inputs_now(&self) -> (Vec<(f64, Sources)>, f64) {
        let s = self.ni_spec();
        let corners = [s.vin_min, s.vin_max].iter().map(|&v| (v, self.ni_emi_sources(v, 1.0))).collect();
        let b = self.ni_budget_at(s.vin_min, 1.0);
        (corners, s.vin_min * s.vin_min / (b.p_out + b.p_loss).max(1e-9))
    }

    /// While following, apply the suggested inductors, Y capacitors and damping (they do not change the losses).
    pub(crate) fn sync_ni_emi(&mut self) {
        if !self.ni_emi.follow || !self.ind_ready() {
            return;
        }
        if !self.memo.changed("sync_ni_emi", self.ni_emi_key()) {
            return;
        }
        let g = self.ni_emi_suggestion();
        let b = &mut self.ni_emi.build;
        (b.l_dm, b.l_cm, b.cy, b.rd, b.cd) = (g.l_dm, g.l_cm, g.cy, g.rd, g.cd);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_ni_emi", self.ni_emi_key());
    }

    /// The tab 8 suggestion for the design as it stands, cached (it re-runs the spectra for every ladder step).
    fn ni_emi_suggestion(&self) -> ne::Suggestion {
        self.memo.get("ni_emi_suggestion", self.ni_emi_key(), || {
            let (corners, r_in) = self.ni_emi_inputs();
            let src: Vec<Sources> = corners.into_iter().map(|c| c.1).collect();
            ne::suggest(&src, &self.ni_caps_models().input.parts, &self.ni_emi.build, r_in)
        })
    }

    pub(crate) fn ni_emi_problems(&self) -> Vec<String> {
        self.memo.get("ni_emi_problems", self.ni_emi_key(), || self.ni_emi_problems_now())
    }

    fn ni_emi_problems_now(&self) -> Vec<String> {
        if !self.ind_ready() {
            return Vec::new();
        }
        let (corners, r_in) = self.ni_emi_inputs();
        let b = &self.ni_emi.build;
        let none = if b.filter { "" } else { " (no filter fitted: choose Fitted, the suggestion shows what it needs)" };
        ne::check(&corners, &self.ni_caps_models().input.parts, b, r_in)
            .iter()
            .map(|p| match p {
                Problem::Emission { .. } => format!("{}{none}", problem_text(p)),
                _ => problem_text(p),
            })
            .collect()
    }

    pub(crate) fn ni_emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: conducted emissions and input filter", self.topology.name()));
        if !self.ind_ready() {
            ui.label("Complete the requirements (tab 1) for this topology first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (corners, r_in) = self.ni_emi_inputs();
        let bank = self.ni_caps_models().input.parts;
        let sugg = self.ni_emi_suggestion();
        let here = self.memo.get("ni_emi_here", crate::memo::with_point(self.ni_emi_key(), vin, load), || self.ni_emi_sources(vin, load));
        let view = EmiView {
            corners: &corners,
            r_in,
            bank: &bank,
            sugg: &sugg,
            here: &here,
            vin,
            load,
            vin_min: self.spec.vin_min,
            fsw: self.spec.fsw,
            converter: self.topology.name().to_lowercase(),
            c_par_info: "Switch node to chassis".into(),
            note: "",
        };
        emi_panel(ui, &mut self.ni_emi, &view);

        ui.separator();
        let problems = self.ni_emi_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}
