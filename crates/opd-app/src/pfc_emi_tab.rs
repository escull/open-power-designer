// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8 for the boost PFC (slice 4): conducted emissions against CISPR 32 / EN 55032 (mains port, class A / B) and the
//! AC line filter with suggestions, the earth leakage and the filter's reactive current (`opd_core::pfc_emi`,
//! `design/pfc_emi.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, Points};
use opd_core::emi::{self, Class, Line as EmiLine, Sources};
use opd_core::pfc_emi::{self as pe, Build, Second};
use opd_core::pfc_switching as psw;

use crate::control_tab::{bode_frame, row};
use crate::help::Help;
use crate::{eng, winding_colour, App};

/// Tab 8 state: the filter, whether its inductors follow the suggestions, and the line voltage shown (0 = Vac min).
#[derive(Debug, Clone)]
pub struct PfcEmi {
    pub build: Build,
    pub follow: bool,
    pub corner: usize,
}

impl Default for PfcEmi {
    fn default() -> Self {
        PfcEmi { build: Build::default(), follow: true, corner: 0 }
    }
}

impl App {
    fn pfc_emi_ready(&self) -> bool {
        self.pfc_requirement_problems().is_empty() && self.pfc_spec().problem().is_none()
    }

    fn pfc_emi_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.pfc_spec(), self.pfc.l, &self.pfc_sw.build, &self.pfc_emi.build.emi.margin))
    }

    /// Sources at one line voltage, full load, edges from the tab 4 switching time.
    fn pfc_emi_sources(&self, vac: f64, class_f_max: f64) -> Sources {
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        let t_edge = psw::evaluate(&s, l, &self.pfc_sw.build, vac).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        pe::sources(&s, l, vac, t_edge, class_f_max)
    }

    /// Sources at Vac min and max, full load (cached; they do not depend on the filter).
    pub(crate) fn pfc_emi_corners(&self) -> Vec<(f64, Sources)> {
        self.memo.get("pfc_emi_corners", self.pfc_emi_key(), || {
            let s = self.pfc_spec();
            [s.vac_min, s.vac_max].iter().map(|&v| (v, self.pfc_emi_sources(v, emi::F_MAX))).collect()
        })
    }

    /// The suggestion for the stage as it stands, cached on the filter's fixed parts.
    fn pfc_emi_suggestion(&self) -> emi::Suggestion {
        let b = &self.pfc_emi.build;
        let key = crate::memo::fingerprint(&(self.pfc_emi_key(), b.emi.class, b.emi.cx, b.emi.cx_esr, b.emi.l_dm_dcr, b.emi.cy, b.emi.c_par, b.c_hf, b.c_hf_esr, b.second.as_ref().map(|s| (s.cx, s.cy))));
        self.memo.get("pfc_emi_suggestion", key, || {
            let src: Vec<Sources> = self.pfc_emi_corners().into_iter().map(|c| c.1).collect();
            pe::suggest(&src, b)
        })
    }

    /// The smallest film capacitor (the typed one, then the E6 values above it up to 10 µF) with which the filter's suggested
    /// inductors and the current loop's suggestion pass every check together: the loop's line-current tracking wants a fast
    /// current loop (D15), the filter's resonance (a smaller film capacitor puts it higher and its impedance larger) wants a
    /// slow one (D13), and the pair of suggestions had no common solution, so a default design showed two red lines until the
    /// compensator and the film capacitor were changed by hand (finding 44, 2026-11-22; fixed 2026-11-23). Only the typed
    /// value when no larger one passes. Cached; the first candidate is the typed value, so a design that already passes costs one
    /// evaluation.
    pub(crate) fn pfc_joint_c_hf(&self) -> f64 {
        let b0 = self.pfc_emi.build.clone();
        let key = crate::memo::fingerprint(&(self.pfc_emi_key(), self.pfc_spec(), self.pfc.l, self.pfc_caps_models(), self.pfc.req.vmin_holdup, &self.pfc_ctl.build, (b0.c_hf, b0.c_hf_esr, b0.emi.cx, b0.emi.class, b0.emi.cy, b0.emi.l_dm_dcr, b0.emi.c_par)));
        self.memo.get("pfc_joint_c_hf", key, || {
            use opd_core::pfc_control as pc;
            let st = self.pfc_ctl_stage();
            let base = self.pfc_ctl.build.clone().unwrap_or_else(|| pc::Build::new(self.pfc.req.vout));
            let src: Vec<Sources> = self.pfc_emi_corners().into_iter().map(|c| c.1).collect();
            const LADDER: [f64; 9] = [4.7e-7, 6.8e-7, 1e-6, 1.5e-6, 2.2e-6, 3.3e-6, 4.7e-6, 6.8e-6, 1e-5];
            for c in std::iter::once(b0.c_hf).chain(LADDER.iter().copied().filter(|&c| c > b0.c_hf * 1.001)) {
                let mut b1 = b0.clone();
                b1.c_hf = c;
                let g = pe::suggest(&src, &b1);
                let mut b2 = b1.with_l(g.l_dm, g.l_cm);
                (b2.emi.rd, b2.emi.cd) = (0.0, 0.0);
                let zs = |f: f64| pe::z_out(&b2, f);
                let s = pc::suggest_behind(&st, &base, &zs);
                let mut p = pc::check(&st, &s.build);
                p.extend(pc::check_filter(&st, &s.build, &zs));
                if p.is_empty() {
                    return c;
                }
            }
            b0.c_hf
        })
    }

    /// The filter in use: the maintainer's, or with the inductors (and no damping) of the suggestion while following; while the
    /// current loop follows its suggestion too, the film capacitor is raised to the joint solution (`pfc_joint_c_hf`).
    pub(crate) fn pfc_emi_build(&self) -> Build {
        let mut b = self.pfc_emi.build.clone();
        if self.pfc_emi.follow && self.pfc_emi_ready() {
            if self.pfc_ctl.follow {
                b.c_hf = self.pfc_joint_c_hf();
            }
            let src: Vec<Sources> = self.pfc_emi_corners().into_iter().map(|c| c.1).collect();
            let g = if b.c_hf == self.pfc_emi.build.c_hf { self.pfc_emi_suggestion() } else { pe::suggest(&src, &b) };
            b = b.with_l(g.l_dm, g.l_cm);
            (b.emi.rd, b.emi.cd) = (0.0, 0.0);
        }
        b
    }

    pub(crate) fn pfc_emi_problems(&self) -> Vec<String> {
        if !self.pfc_emi_ready() {
            return Vec::new();
        }
        let b = self.pfc_emi_build();
        let key = crate::memo::fingerprint(&(self.pfc_emi_key(), format!("{b:?}")));
        self.memo.get("pfc_emi_problems", key, || {
            pe::check(&self.pfc_emi_corners(), &b, self.pfc_spec().vac_max).iter().map(crate::emi_tab::problem_text).collect()
        })
    }

    pub(crate) fn pfc_emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC: conducted emissions and AC line filter");
        if !self.pfc_emi_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        let corners = self.pfc_emi_corners();
        let sugg = self.pfc_emi_suggestion();
        // While following, the used inductors are the suggestion's.
        if self.pfc_emi.follow {
            let b = self.pfc_emi_build();
            self.pfc_emi.build = b;
        }
        let corner = self.pfc_emi.corner.min(1);
        let vac = corners[corner].0;
        let here = &corners[corner].1;
        let r_em = pe::r_emulated(&s, l, s.vac_min);

        egui::CollapsingHeader::new("Schematic").id_salt("pfc-emi-schematic").default_open(true).show(ui, |ui| {
            let b = &self.pfc_emi.build;
            let lab = |label: String, info: String| crate::schematic::CapLabel { label, info };
            let labels = crate::schematic::EmiLabels {
                lisn: lab("LISN".into(), "LISN per line: 50 Ω receiver ∥ 50 µH; the emissions are read across its 50 Ω.".into()),
                cx: lab(format!("C_X {}", eng(b.emi.cx, "F")), format!("X capacitor across the line, {} (ESR {}): shunts differential-mode noise.", eng(b.emi.cx, "F"), eng(b.emi.cx_esr, "Ω"))),
                l_cm: lab(format!("L_CM {}", eng(b.emi.l_cm, "H")), format!("Common-mode choke, {} per winding: blocks the common-mode current that the switch node drives through C_par.", eng(b.emi.l_cm, "H"))),
                l_dm: lab(format!("L_DM {}", eng(b.emi.l_dm, "H")), format!("Differential-mode inductance {} in the loop (half in each line; the CM choke's leakage counts), resistance {}.", eng(b.emi.l_dm, "H"), eng(b.emi.l_dm_dcr, "Ω"))),
                cy: lab(format!("C_Y 2× {}", eng(b.emi.cy, "F")), format!("Y capacitors, {} from each line to earth: return the common-mode current before the LISN (earth leakage limit {}).", eng(b.emi.cy, "F"), eng(b.emi.leakage_max, "A"))),
                bulk: lab(format!("C_HF {}", eng(b.c_hf, "F")), format!("Film capacitor {} across the bridge output (ESR {}): shunts the inductor's switching ripple. The bus electrolytics (tab 5) are behind the boost diode and are not in this path.", eng(b.c_hf, "F"), eng(b.c_hf_esr, "Ω"))),
                damping: None,
                c_par: lab(format!("C_par {}", eng(b.emi.c_par, "F")), format!("Drain-to-chassis capacitance {} (heatsink, layout; GUESS): the switch node drives the common-mode noise through it.", eng(b.emi.c_par, "F"))),
                bridge: true,
                lines: ("L", "N"),
                converter: "boost PFC".into(),
                filter: true,
                second: b.second.as_ref().map(|s2| crate::schematic::Stage2Labels {
                    cx: lab(format!("C_X2 {}", eng(s2.cx, "F")), format!("Second-stage X capacitor {}: shunts the differential-mode noise left by the first stage.", eng(s2.cx, "F"))),
                    l_cm: lab(format!("L_CM2 {}", eng(s2.l_cm, "H")), format!("Second-stage common-mode choke, {} per winding.", eng(s2.l_cm, "H"))),
                    l_dm: lab(format!("L_DM2 {}", eng(s2.l_dm, "H")), format!("Second-stage differential-mode inductance {}.", eng(s2.l_dm, "H"))),
                    cy: lab(format!("C_Y2 2× {}", eng(s2.cy, "F")), format!("Second-stage Y capacitors, {} from each line to earth: they stop the choke resonating with C_par and add to the earth leakage.", eng(s2.cy, "F"))),
                }),
            };
            crate::schematic::emi_filter(ui, &labels);
        });

        ui.add_space(4.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.pfc_emi.follow, "Follow suggestions").help("L_DM and L_CM track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    self.pfc_emi.follow = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Spectrum at");
                ui.radio_value(&mut self.pfc_emi.corner, 0, format!("{} V", corners[0].0));
                ui.radio_value(&mut self.pfc_emi.corner, 1, format!("{} V", corners[1].0));
                ui.label("full load");
            });
            let two = self.pfc_emi.build.second.is_some();
            let mut want_two = two;
            ui.checkbox(&mut want_two, "Two filter stages").help(
                "A second X / DM / CM / Y stage next to the converter. Switching it on halves the first stage's Y capacitors \
                 between the stages (the same earth leakage); the suggestion gives both stages the same inductances.",
            );
            if want_two != two {
                let b = &mut self.pfc_emi.build;
                if want_two {
                    b.emi.cy /= 2.0;
                    b.second = Some(Second { cy: b.emi.cy, cx: b.emi.cx, ..Second::default() });
                } else {
                    b.emi.cy += b.second.take().map_or(0.0, |s| s.cy);
                }
                self.pfc_emi.follow = true;
            }
            let b = &mut self.pfc_emi.build;
            let mut edited = false;
            egui::Grid::new("pfc-emi-in").num_columns(3).striped(true).show(ui, |ui| {
                ui.label("Limit");
                ui.label("");
                egui::ComboBox::from_id_salt("pfc-emi-class")
                    .selected_text(match b.emi.class {
                        Class::B => "Class B (residential)",
                        Class::A => "Class A (industrial)",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut b.emi.class, Class::B, "Class B (residential)");
                        ui.selectable_value(&mut b.emi.class, Class::A, "Class A (industrial)");
                    });
                ui.end_row();
                row(ui, "Margin to aim for", None, &mut b.emi.margin, 1.0, "dB");
                ui.strong("Filter");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                row(ui, "X capacitor", None, &mut b.emi.cx, 1e9, "nF");
                row(ui, "X capacitor ESR", None, &mut b.emi.cx_esr, 1e3, "mΩ");
                edited |= row(ui, "DM inductance (loop)", Some(sugg.l_dm), &mut b.emi.l_dm, 1e6, "µH");
                row(ui, "DM inductor resistance", None, &mut b.emi.l_dm_dcr, 1e3, "mΩ");
                edited |= row(ui, "CM choke", Some(sugg.l_cm), &mut b.emi.l_cm, 1e3, "mH");
                row(ui, "Y capacitor (each, line to earth)", None, &mut b.emi.cy, 1e9, "nF");
                if let Some(s2) = b.second.as_mut() {
                    ui.strong("Second stage (next to the converter)");
                    ui.end_row();
                    row(ui, "X capacitor 2", None, &mut s2.cx, 1e9, "nF");
                    edited |= row(ui, "DM inductance 2", Some(sugg.l_dm), &mut s2.l_dm, 1e6, "µH");
                    edited |= row(ui, "CM choke 2", Some(sugg.l_cm), &mut s2.l_cm, 1e3, "mH");
                    row(ui, "Y capacitor 2 (each, line to earth)", None, &mut s2.cy, 1e9, "nF");
                    ui.strong("Film capacitor");
                    ui.end_row();
                }
                row(ui, "Film capacitor after the bridge", None, &mut b.c_hf, 1e9, "nF");
                row(ui, "Film capacitor ESR", None, &mut b.c_hf_esr, 1e3, "mΩ");
                ui.strong("Parasitics and safety");
                ui.end_row();
                row(ui, "Drain to earth", None, &mut b.emi.c_par, 1e12, "pF");
                row(ui, "Earth leakage limit", None, &mut b.emi.leakage_max, 1e3, "mA");
            });
            if edited {
                self.pfc_emi.follow = false;
            }
            if !sugg.met {
                ui.colored_label(egui::Color32::RED, "The suggestion ran out of inductance (100 mH): more X / Y capacitance, less drain-to-earth capacitance.");
            }
            if sugg.l_cm > 10e-3 && self.pfc_emi.build.second.is_none() {
                ui.colored_label(
                    egui::Color32::from_rgb(180, 110, 0),
                    format!(
                        "A single common-mode choke of {} is hard to build at this current: tick 'Two filter stages' (the attenuations add in dB), \
                         a smaller drain-to-earth capacitance (heatsink tied to the bus return) or more Y capacitance where the leakage limit allows.",
                        eng(sugg.l_cm, "H")
                    ),
                );
            }
            ui.small(
                "Suggested: the smallest E12 inductances that put every harmonic's total the margin below the average limit at \
                 Vac min and max, full load (the larger of DM and CM is raised first). No damping branch: the PFC presents a \
                 resistor, not a negative resistance, to its filter (M5). The film capacitor (470 nF), the X capacitor and the 20 pF \
                 drain-to-earth capacitance are guesses (M7).",
            );

            let ui = &mut cols[1];
            let b = &self.pfc_emi.build;
            let lines = pe::spectrum(here, b);
            egui::Grid::new("pfc-emi-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                let show = |w: Option<(EmiLine, f64)>, sel: fn(&EmiLine) -> f64| {
                    w.map_or("-".into(), |(l, over)| format!("{:.1} dBµV at {} ({:+.1} dB to the limit)", sel(&l), eng(l.f, "Hz"), over))
                };
                ui.label(format!("At {vac} V, full load"));
                ui.end_row();
                r(ui, "Worst total", show(emi::worst(&lines, b.emi.class, |l| l.total), |l| l.total));
                r(ui, "Worst DM", show(emi::worst(&lines, b.emi.class, |l| l.dm), |l| l.dm));
                r(ui, "Worst CM", show(emi::worst(&lines, b.emi.class, |l| l.cm), |l| l.cm));
                for (v, c) in &corners {
                    r(ui, &format!("Worst total, {v} V"), show(emi::worst(&pe::spectrum(c, b), b.emi.class, |l| l.total), |l| l.total));
                }
                if b.second.is_none() && b.emi.l_dm > 0.0 && (b.emi.cx + b.c_hf) > 0.0 {
                    r(ui, "DM inductance / capacitors resonance", eng(1.0 / (2.0 * std::f64::consts::PI * (b.emi.l_dm * (b.emi.cx + b.c_hf)).sqrt()), "Hz"));
                }
                r(ui, "Emulated input resistance", format!("{} ({} V, full load)", eng(r_em, "Ω"), s.vac_min));
                let i_c = pe::reactive_current(b, s.vac_max, s.f_line);
                let i_light = s.pout * 0.1 / s.vac_max;
                r(ui, "Filter capacitors' reactive current", format!("{} at {:.0} V, {:.0} Hz", eng(i_c, "A"), s.vac_max, s.f_line));
                r(ui, "  against the line current at 10 % load", format!("{} → power factor ≈ {:.3}", eng(i_light, "A"), 1.0 / (1.0 + (i_c / i_light).powi(2)).sqrt()));
                r(ui, if b.second.is_some() { "Earth leakage (one Y cap of each stage)" } else { "Earth leakage (each Y cap)" }, format!("{} at {:.0} V, {:.0} Hz", eng(pe::leakage(b, s.vac_max), "A"), s.vac_max, emi::F_LINE_LEAKAGE));
            });
            ui.small(
                "Worst values: the harmonic nearest (or furthest over) the average limit; dB to that limit in brackets. The power \
                 factor line is a rough light-load estimate: the capacitors' reactive current against the in-phase current of 10 % load.",
            );
        });

        ui.separator();
        let b = &self.pfc_emi.build;
        let lines = pe::spectrum(here, b);
        ui.strong(format!("Conducted emissions per line at {vac} V, full load (harmonics of {})", eng(s.fsw, "Hz")));
        let x = |f: f64| f.log10();
        let pts = |sel: fn(&EmiLine) -> f64| lines.iter().map(|l| [x(l.f), sel(l)]).collect::<Vec<[f64; 2]>>();
        let limit = |qp: bool| {
            (0..=200)
                .map(|i| emi::F_MIN * (emi::F_MAX / emi::F_MIN).powf(i as f64 / 200.0))
                .filter_map(|f| emi::limits(b.emi.class, f).map(|(q, a)| [x(f), if qp { q } else { a }]))
                .collect::<Vec<[f64; 2]>>()
        };
        let text = ui.visuals().text_color();
        bode_frame("pfc-emi-spec", egui::Id::unique("pfc-emi-spec"), "dBµV").default_y_bounds(0.0, 100.0).show(ui, |p| {
            p.line(Line::new("Total |DM| + |CM|", pts(|l| l.total)).color(text).width(1.5));
            p.points(Points::new("DM", pts(|l| l.dm)).color(winding_colour(1)).radius(2.0));
            p.points(Points::new("CM", pts(|l| l.cm)).color(winding_colour(2)).radius(2.0));
            p.line(Line::new("Quasi-peak limit", limit(true)).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            p.line(Line::new("Average limit", limit(false)).color(egui::Color32::RED).width(1.5));
        });
        ui.strong("Filter output impedance against the emulated input resistance");
        let (lo, hi, n) = emi::Z_SWEEP;
        let z: Vec<[f64; 2]> = (0..n)
            .map(|i| lo * (hi / lo).powf(i as f64 / (n - 1) as f64))
            .map(|f| [x(f), 20.0 * pe::z_out(b, f).abs().log10()])
            .collect();
        bode_frame("pfc-emi-z", egui::Id::unique("pfc-emi-z"), "dBΩ").show(ui, |p| {
            p.line(Line::new("|Z_out| of the filter", z).color(winding_colour(0)).width(1.5));
            p.hline(HLine::new("PFC input resistance V²/P (Vac min)", 20.0 * r_em.log10()).color(egui::Color32::RED));
        });
        ui.small(
            "Model: the boost inductor's ripple current (largest value of each harmonic over the line cycle) and the switch-node \
             voltage as sources, edges from the tab 4 switching time, two LISNs, DM and CM added in the worse phase, every \
             harmonic a steady line (the average limit decides). The input resistance is plotted for reference only: the \
             average-current loop emulates a resistor up to its crossover, so there is no negative-resistance (Middlebrook) \
             check. Not modelled: DCM ringing, diode recovery spikes, choke self-resonance, spread-spectrum, radiated \
             emissions (M1-M8 in the design note).",
        );

        ui.separator();
        let problems = self.pfc_emi_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vac min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// The tab draws headless for a new project, follows the suggestion into a clean design.
    #[test]
    fn tab_draws() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.pfc_emi_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        assert!(app.pfc_emi.build.emi.l_dm > 0.0 && app.pfc_emi.build.emi.l_cm > 0.0, "{:?}", app.pfc_emi.build);
        let p = app.pfc_emi_problems();
        assert!(p.is_empty(), "{p:?}");
    }

    /// With the second stage (Y capacitance split between the stages) the suggestion is smaller and the design clean.
    #[test]
    fn two_stage_tab() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        app.sync_pfc();
        let one = app.pfc_emi_build();
        app.pfc_emi.build.emi.cy /= 2.0;
        app.pfc_emi.build.second = Some(Second { cy: app.pfc_emi.build.emi.cy, ..Second::default() });
        let two = app.pfc_emi_build();
        assert!(two.emi.l_cm < one.emi.l_cm / 3.0, "{} vs {}", two.emi.l_cm, one.emi.l_cm);
        assert_eq!(two.second.as_ref().unwrap().l_cm, two.emi.l_cm);
        assert!(app.pfc_emi_problems().is_empty(), "{:?}", app.pfc_emi_problems());
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.pfc_emi_tab(ui));
        });
        out.textures_delta.clear();
    }
}
