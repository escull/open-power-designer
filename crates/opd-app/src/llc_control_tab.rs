// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7 for the LLC family (slice 9): the output regulated by the frequency, the plant from the exact tank's half-period map with the output bank (`opd_core::llc_control`, `design/llc_control.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::bridge_budget::Group;
use opd_core::control::{BodePoint, Margins, GM_MIN, PM_MIN};
use opd_core::llc_control::{self as lctl, Build, Corner, Problem};
use opd_core::llc_switching as lsw;
use opd_core::ni_control::Amp;
use opd_core::rectifier::Kind;

use crate::control_tab::{bode_frame, row};
use crate::{eng, winding_colour, App};

/// Tab 7 state for the LLC family: the loop parts and whether they follow the suggestions.
#[derive(Debug, Clone)]
pub struct LlcControl {
    pub build: Build,
    pub follow: bool,
}

impl Default for LlcControl {
    fn default() -> Self {
        LlcControl { build: Build::new(24.0), follow: true }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Setpoint { v, target } => format!("The divider regulates {} against the output {}", eng(*v, "V"), eng(*target, "V")),
        Problem::WrongSide { vin, load } => format!("At Vin {vin} V, {:.0} % load the point is below the gain peak: a higher frequency raises the output, the feedback turns positive: more peak gain on tab 2 (a lower Q or a smaller Lm/Lr)", load * 100.0),
        Problem::TankUnstable { vin, load, decay } => format!("At Vin {vin} V, {:.0} % load the tank's own mode does not decay (magnitude {decay:.3} per half period)", load * 100.0),
        Problem::NoCrossover { vin, load } => format!("No crossover at Vin {vin} V, {:.0} % load", load * 100.0),
        Problem::PhaseMargin { vin, load, pm } => format!("Phase margin {}° at Vin {vin} V, {:.0} % load (at least {PM_MIN:.0}°)", opd_core::ni_control::pm_text(*pm), load * 100.0),
        Problem::GainMargin { vin, load, gm } => format!("Gain margin {gm:.1} dB at Vin {vin} V, {:.0} % load (at least {GM_MIN:.0} dB)", load * 100.0),
    }
}

impl App {
    /// Fingerprint of everything tab 7 depends on, except the sliders.
    fn llc_ctl_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.llc_feed_key_all(), self.llc.min_load, &self.llc_ctl.build))
    }

    /// The tank's series resistance at a point (Ω, primary referred): the ohmic losses on its path (copper, FET channels, Cr and output capacitor ESR, synchronous channels) over the resonant current squared.
    pub(crate) fn llc_r_s(&self, vin: f64, load: f64) -> f64 {
        let b = self.llc_budget_at(vin, load);
        let named = |g: Group, n: &str| b.items.iter().filter(|i| i.group == g && i.name == n).map(|i| i.p).sum::<f64>();
        let sw = &self.llc_sw.build;
        let s = self.llc_fed();
        let r = lsw::evaluate(&s, sw, &b.point);
        let channels = if sw.rectifier.kind == Kind::Sync { r.n_rect as f64 * r.rect.fitted.conduction } else { 0.0 };
        let copper = named(Group::Transformer, "Copper") + named(Group::Inductor, "Copper");
        let caps = named(Group::Capacitors, "Resonant capacitor") + named(Group::Capacitors, "Output capacitors");
        let i2 = b.point.ir.rms.powi(2);
        if i2 > 0.0 { (copper + named(Group::Switch, "Conduction") + caps + channels) / i2 } else { 0.0 }
    }

    /// Vin min and max at full load and at the lightest load that must stay regulated, with the series resistance at each.
    fn llc_ctl_corners(&self) -> Vec<Corner> {
        let s = self.llc_built();
        let mut v = Vec::new();
        for load in [1.0, self.llc.min_load] {
            for vin in [s.vin_min, s.vin_max] {
                v.push((vin, load, self.llc_r_s(vin, load)));
            }
        }
        v
    }

    pub(crate) fn llc_ctl_corners_cached(&self) -> Vec<Corner> {
        self.memo.get("llc_ctl_corners", crate::memo::fingerprint(&(self.llc_feed_key_all(), self.llc.min_load)), || self.llc_ctl_corners())
    }

    /// The tab 7 suggestion for the design as it stands, cached.
    fn llc_ctl_suggestion(&self) -> lctl::Suggestion {
        self.memo.get("llc_ctl_suggestion", self.llc_ctl_key(), || {
            let caps = self.llc_caps_models().output.parts;
            lctl::suggest(&self.llc_built(), &self.llc_ctl.build, &caps, &self.llc_ctl_corners_cached())
        })
    }

    /// The parts follow the suggestions while `follow` is on, once per change of the design (called every frame).
    pub(crate) fn sync_llc_control(&mut self) {
        if !self.llc_xf_ready() || !self.llc_ctl.follow || !self.memo.changed("sync_llc_control", self.llc_ctl_key()) {
            return;
        }
        self.llc_ctl_suggestion().apply(&mut self.llc_ctl.build);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_llc_control", self.llc_ctl_key());
    }

    pub(crate) fn llc_control_problems(&self) -> Vec<String> {
        if !self.llc_xf_ready() {
            return Vec::new();
        }
        self.memo.get("llc_control_problems", self.llc_ctl_key(), || {
            let caps = self.llc_caps_models().output.parts;
            lctl::check(&self.llc_built(), &self.llc_ctl.build, &caps, &self.llc_ctl_corners_cached()).iter().map(problem_text).collect()
        })
    }

    pub(crate) fn llc_control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: control loop", self.topology.name()));
        if !self.llc_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let s = self.llc_built();
        let caps = self.llc_caps_models().output.parts;
        let key = self.llc_ctl_key();
        let sugg = self.llc_ctl_suggestion();
        let corners = self.llc_ctl_corners_cached();
        let rows: Vec<(f64, f64, f64, f64, Margins)> = self.memo.get("llc_ctl_rows", key, || {
            corners
                .iter()
                .map(|&(v, x, r)| {
                    let (pl, _, m) = lctl::analyse(&s, &self.llc_ctl.build, &caps, r, v, x, lctl::CHECK_POINTS);
                    (v, x, pl.point.fs, r, m)
                })
                .collect()
        });
        let r_s = self.memo.get("llc_r_s_point", crate::memo::with_point(key, vin, load), || self.llc_r_s(vin, load));
        let (plant, pts, m) = self.memo.get("llc_ctl_point", crate::memo::with_point(key, vin, load), || lctl::analyse(&s, &self.llc_ctl.build, &caps, r_s, vin, load, 500));
        let c = &mut self.llc_ctl;
        ui.horizontal_wrapped(|ui| {
            ui.label("Error amplifier");
            for a in Amp::ALL {
                ui.radio_value(&mut c.build.comp.amp, a, a.name());
            }
            ui.separator();
            ui.checkbox(&mut c.follow, "Follow the suggestions");
            if ui.button("Use the suggestions").clicked() {
                sugg.apply(&mut c.build);
                c.follow = true;
            }
        });
        ui.small("The output is regulated by the frequency: the controller raises it when the output is high. The controller sits on the primary; the output voltage reaches it through an isolated feedback (optocoupler, not modelled). The tank looks like a stiff voltage source with a small output resistance, its effective inductance forming a double pole with the output capacitor, so the suggestion crosses over well below that pole with the amplifier's integrator.");
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let b = &mut c.build;
            let mut edited = false;
            egui::Grid::new("lctl-in").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                row(ui, "Frequency per volt at COMP", None, &mut b.k_vco, 1e-3, "kHz/V");
                row(ui, "Reference V_ref", None, &mut b.comp.v_ref, 1.0, "V");
                if b.comp.amp == Amp::Gm {
                    row(ui, "Amplifier g_m", None, &mut b.comp.gm_ea, 1e6, "µS");
                }
                edited |= row(ui, "R_FBT (top)", Some(sugg.r_fbt), &mut b.comp.r_fbt, 1e-3, "kΩ");
                edited |= row(ui, "R_FBB (bottom)", Some(sugg.r_fbb), &mut b.comp.r_fbb, 1e-3, "kΩ");
                edited |= row(ui, "R_C", Some(sugg.r_comp), &mut b.comp.r_comp, 1e-3, "kΩ");
                edited |= row(ui, "C_C", Some(sugg.c_comp), &mut b.comp.c_comp, 1e9, "nF");
                edited |= row(ui, "C_HF", Some(sugg.c_hf), &mut b.comp.c_hf, 1e12, "pF");
            });
            if edited {
                c.follow = false;
            }
            ui.small(format!(
                "Suggested: type II, the zero {} at the lowest double pole of the corners, the crossover {} a fifth of that at the corner with the most gain (Vin {} V, {:.0} % load), the pole {} at a tenth of the lowest operating frequency. R_C for unity loop gain at that crossover, then lowered (a few hundred hertz, see the crossover below) until every corner keeps its phase and gain margins at the lightly damped double pole; standard values. Frequency per volt, reference and g_m are guesses: enter your controller's.",
                eng(sugg.fz, "Hz"),
                eng(sugg.fc, "Hz"),
                sugg.vin,
                sugg.load * 100.0,
                eng(sugg.fp, "Hz")
            ));

            let ui = &mut cols[1];
            ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let b = &c.build;
            let (beat, decay) = plant.beat();
            egui::Grid::new("lctl-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Regulated setpoint (divider)", format!("{} ({:+.2} % of {} V)", eng(b.comp.setpoint(), "V"), 100.0 * (b.comp.setpoint() / s.vout - 1.0), s.vout));
                r(ui, "Operating frequency (with the series resistance)", eng(plant.point.fs, "Hz"));
                r(ui, "Series resistance in the tank", eng(plant.r_s, "Ω"));
                r(ui, "Tank's output resistance", eng(plant.r_out(), "Ω"));
                r(ui, "Output per frequency, low frequency", format!("{:.1} mV/kHz", plant.per_hz(10.0).re * 1e6));
                r(ui, "Power stage DC gain", crate::db_text(plant.at(10.0).abs()));
                r(ui, "Double pole (phase −90°)", eng(lctl::f_90(&plant), "Hz"));
                r(ui, "Tank's slowest mode, per half period", if beat > 1.0 { format!("{decay:.3}, beat {}", eng(beat, "Hz")) } else { format!("{decay:.3}") });
                r(ui, "Crossover", m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Phase margin", m.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Gain margin", m.gm.map_or("> sweep (phase stays above −180°)".into(), |g| format!("{g:.1} dB")));
            });
            ui.add_space(6.0);
            ui.strong("Checks (Vin min and max, full and lightest load)");
            egui::Grid::new("lctl-corners").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Vin", "Load", "f", "Crossover", "Phase margin", "Gain margin"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (v, x, f, _, mm) in &rows {
                    ui.label(format!("{v} V"));
                    ui.label(format!("{:.0} %", x * 100.0));
                    ui.monospace(eng(*f, "Hz"));
                    ui.monospace(mm.fc.map_or("none".into(), |f| eng(f, "Hz")));
                    let pm = mm.pm.map_or("–".into(), |p| format!("{p:.0}°"));
                    if mm.pm.is_some_and(|p| p < PM_MIN) { ui.colored_label(egui::Color32::RED, pm) } else { ui.monospace(pm) };
                    let gm = mm.gm.map_or("–".into(), |g| format!("{g:.1} dB"));
                    if mm.gm.is_some_and(|g| g < GM_MIN) { ui.colored_label(egui::Color32::RED, gm) } else { ui.monospace(gm) };
                    ui.end_row();
                }
            });
        });

        ui.separator();
        ui.strong(format!("Loop gain at Vin {vin} V, {:.0} % load", load * 100.0));
        let link = egui::Id::unique("llc-bode");
        let x = |f: f64| f.log10();
        let lines = |sel: fn(&BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
        let (c_loop, c_plant, c_comp) = (ui.visuals().text_color(), winding_colour(1), winding_colour(2));
        bode_frame("llc-bode-gain", link, "Gain (dB)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_db)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_db)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_db)).color(c_comp).width(1.2));
            pl.hline(HLine::new("0 dB", 0.0).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        bode_frame("llc-bode-phase", link, "Phase (°)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_deg)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_deg)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_deg)).color(c_comp).width(1.2));
            pl.hline(HLine::new("−180°", -180.0).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        ui.small("Model: the exact tank's half-period map, linearised, with the tank's ohmic losses as a series resistance, and the real output bank with the load. Amplifier ideal apart from g_m; phase without the −1 of the negative feedback (margin = 180° + phase). Not modelled: the optocoupler, the amplifier's own poles, frequency-range limits, burst mode, the bus ripple, the input filter.");

        ui.separator();
        let problems = self.llc_control_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full and lightest load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Status, Tab};
    use opd_core::llc::Secondary;
    use opd_core::topology::Topology;

    /// 360-420 V → 24 V / 12.5 A in both bridges and rectifiers, losses fed back: the suggestions settle; tab 7 is done with both amplifiers; a hot frequency gain is flagged; the loop survives save and open; the tab draws.
    #[test]
    fn llc_tab_7() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let mut app = crate::stage_llc_tab::tests::design(t);
                app.llc.secondary = sec;
                app.vin = app.spec.vin_min;
                app.thermal.rectifiers = vec![opd_core::budget::Path::free_air(10.0, 125.0)];
                app.thermal.fet = opd_core::budget::Path::free_air(10.0, 125.0);
                crate::llc_losses_tab::tests::solved(&mut app, t);
                for amp in Amp::ALL {
                    app.llc_ctl.build.comp.amp = amp;
                    app.llc_ctl.follow = true;
                    app.sync_llc_control();
                    let p = app.llc_control_problems();
                    assert!(p.is_empty(), "{t:?}/{sec:?} {amp:?}: {p:?}");
                    assert_eq!(app.status(Tab::Control), Status::Done, "{t:?}/{sec:?}");
                    assert!((app.llc_ctl.build.comp.setpoint() / 24.0 - 1.0).abs() < 0.01, "{t:?}/{sec:?}");
                }
                let ctx = eframe::egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
                        eframe::egui::CentralPanel::default().show(ui, |ui| app.llc_control_tab(ui));
                    });
                    out.textures_delta.clear();
                }
                app.llc_ctl.follow = false;
                app.llc_ctl.build.k_vco *= 100.0;
                let p = app.llc_control_problems();
                assert!(p.iter().any(|x| x.starts_with("Phase margin") || x.starts_with("Gain margin")), "{t:?}/{sec:?}: {p:?}");
                assert_eq!(app.status(Tab::Control), Status::Problems);
                let mut other = App::new(None);
                let notes = other.apply_project(app.to_project());
                assert!(notes.is_empty(), "{notes:?}");
                assert_eq!(other.llc_ctl.build, app.llc_ctl.build, "{t:?}/{sec:?}");
                assert_eq!(other.llc_ctl.follow, app.llc_ctl.follow);
            }
        }
    }
}
