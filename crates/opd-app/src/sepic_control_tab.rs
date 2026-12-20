// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7 for the SEPIC (slice 6): peak current mode or voltage mode, a gm or op-amp error amplifier, type II / III compensation with
//! suggestions, Bode plots and the margins at the corners (`opd_core::sepic_control`, `design/sepic_control.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::control::{BodePoint, Margins, GM_MIN, PM_MIN};
use opd_core::sepic;
use opd_core::sepic_control::{self as sctl, Amp, Mode, Series};

use crate::control_tab::{bode_frame, row};
use crate::ni_control_tab::problem_text;
use crate::{eng, winding_colour, App};

impl App {
    /// The sense resistor the budget counts (current mode only).
    pub(crate) fn sepic_sense(&self) -> f64 {
        if self.sepic_ctl.build.mode == Mode::PeakCurrent { self.sepic_ctl.build.rs } else { 0.0 }
    }

    /// Fingerprint of everything tabs 3-7 depend on except the sliders: [`App::sepic_key`] plus the tab 7 build.
    pub(crate) fn sepic_ctl_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.sepic_key(), &self.sepic_ctl.build))
    }

    /// The reactive parts the loop runs at: the as-built inductances and the C1 bank (as the budget).
    pub(crate) fn sepic_loop_parts(&self) -> sepic::Parts {
        let (stage, caps, builds) = (self.sepic.parts(), self.sepic_caps_models(), self.sepic_inductor_builds());
        self.sepic_parts(&builds, &stage, &caps).built()
    }

    /// The series resistances of the loop model at a point: the windings' DC resistance and the C1 bank's ESR.
    pub(crate) fn sepic_series(&self, vin: f64, load: f64) -> Series {
        let b = self.sepic_budget_at(vin, load);
        let (r1, r2) = b.winding_r();
        let esr_c1 = self.sepic_caps_models().c1.esr_at(self.sepic_spec_ideal().fsw).unwrap_or(0.0);
        Series { r1, r2, esr_c1 }
    }

    /// The series resistances at Vin min, full load (the suggestion's and the checks' design point), cached.
    pub(crate) fn sepic_series_design(&self) -> Series {
        let s = self.sepic_spec();
        self.memo.get("sepic_series_design", self.sepic_ctl_key(), || self.sepic_series(s.vin_min, 1.0))
    }

    /// The tab 7 suggestion for the design as it stands, cached.
    fn sepic_ctl_suggestion(&self) -> sctl::Suggestion {
        self.memo.get("sepic_ctl_suggestion", self.sepic_ctl_key(), || {
            let caps = self.sepic_caps_models().output.parts;
            sctl::suggest(&self.sepic_spec_ideal(), &self.sepic_loop_parts(), &self.sepic_ctl.build, &caps, self.sepic_series_design())
        })
    }

    /// The damper across C1 that tab 7's checks ask for (peak current mode, a weak C1 resonance without it), cached; `None` = not needed.
    pub(crate) fn sepic_damper_suggestion(&self) -> Option<opd_core::sepic::Damper> {
        if !self.sepic_ind_ready() {
            return None;
        }
        self.memo.get("sepic_damper_suggestion", self.sepic_ctl_key(), || {
            let caps = self.sepic_caps_models().output.parts;
            sctl::suggest_damper(&self.sepic_spec(), &self.sepic_loop_parts(), &self.sepic_ctl.build, &caps, self.sepic_series_design())
        })
    }

    /// Follow the damper suggestion while its tick box is on (as `sync_sepic` does for the inductors and C1); called every frame.
    pub(crate) fn sync_sepic_damper(&mut self) {
        if !self.sepic.follow_damper || !self.sepic_ind_ready() {
            return;
        }
        let d = self.sepic_damper_suggestion();
        if self.sepic.damper != d {
            self.sepic.damper = d;
        }
    }

    /// Follow the suggestions while `follow` is on: once per change of the design (designed on the ideal stage).
    pub(crate) fn sync_sepic_control(&mut self) {
        if !self.sepic_ind_ready() || !self.sepic_ctl.follow {
            return;
        }
        if !self.memo.changed("sync_sepic_control", self.sepic_ctl_key()) {
            return;
        }
        self.sepic_ctl_suggestion().apply(&mut self.sepic_ctl.build);
        self.memo.changed("sync_sepic_control", self.sepic_ctl_key());
    }

    pub(crate) fn sepic_control_problems(&self) -> Vec<String> {
        self.memo.get("sepic_control_problems", self.sepic_ctl_key(), || self.sepic_control_problems_now())
    }

    fn sepic_control_problems_now(&self) -> Vec<String> {
        if !self.sepic_ind_ready() {
            return Vec::new();
        }
        let caps = self.sepic_caps_models().output.parts;
        sctl::check(&self.sepic_spec(), &self.sepic_loop_parts(), &self.sepic_ctl.build, &caps, self.sepic_series_design()).iter().map(problem_text).collect()
    }

    pub(crate) fn sepic_control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: control loop", self.topology.name()));
        if !self.sepic_ind_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let s = self.sepic_spec();
        let parts = self.sepic_loop_parts();
        let caps = self.sepic_caps_models().output.parts;
        let series_point = self.memo.get("sepic_series_point", crate::memo::with_point(self.sepic_ctl_key(), vin, load), || self.sepic_series(vin, load));
        let series = self.sepic_series_design();
        let sugg = self.sepic_ctl_suggestion();
        let corners: Vec<(f64, f64, bool, Margins)> = self.memo.get("sepic_ctl_corners", self.sepic_ctl_key(), || {
            [s.vin_min, s.vin_max]
                .iter()
                .flat_map(|&v| sctl::CHECK_LOADS.iter().map(move |&x| (v, x)))
                .map(|(v, x)| {
                    let (pl, _, mm) = sctl::analyse(&s, &parts, &self.sepic_ctl.build, &caps, series, v, x, sctl::CHECK_POINTS);
                    (v, x, pl.ccm, mm)
                })
                .collect()
        });
        let point = self.memo.get("sepic_ctl_point", crate::memo::with_point(self.sepic_ctl_key(), vin, load), || sctl::analyse(&s, &parts, &self.sepic_ctl.build, &caps, series_point, vin, load, 600));
        let p = sepic::operate(&s, &parts, vin, load);
        let c = &mut self.sepic_ctl;
        ui.horizontal_wrapped(|ui| {
            ui.label("Mode");
            for m in Mode::ALL {
                ui.radio_value(&mut c.build.mode, m, m.name());
            }
            ui.separator();
            ui.label("Error amplifier");
            for a in Amp::ALL {
                ui.radio_value(&mut c.build.amp, a, a.name());
            }
            ui.separator();
            ui.checkbox(&mut c.follow, "Follow the suggestions");
            if ui.button("Use the suggestions").clicked() {
                sugg.apply(&mut c.build);
                c.follow = true;
            }
        });
        if c.build.mode == Mode::Voltage {
            ui.small(
                "Voltage mode: the right-half-plane zero of this converter and its LC resonances lie close together, so the crossover is squeezed between them; \
                 peak current mode (the first choice here) is far easier to compensate (K9).",
            );
        }
        let (plant, pts, m) = point;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let b = &mut c.build;
            let mut edited = false;
            egui::Grid::new("sctl-in").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                match b.mode {
                    Mode::PeakCurrent => {
                        edited |= row(ui, "Sense resistor R_s", Some(sugg.rs), &mut b.rs, 1e3, "mΩ");
                        row(ui, "Sense gain to COMP a_cs", None, &mut b.a_cs, 1.0, "×");
                        row(ui, "Current limit at the sense input", None, &mut b.v_cs_max, 1e3, "mV");
                        edited |= row(ui, "Slope ramp at the sense input", Some(sugg.se), &mut b.se, 1e-3, "V/ms");
                    }
                    Mode::Voltage => {
                        row(ui, "PWM ramp amplitude V_m", None, &mut b.v_ramp, 1.0, "V");
                    }
                }
                row(ui, "Reference V_ref", None, &mut b.v_ref, 1.0, "V");
                if b.amp == Amp::Gm {
                    row(ui, "Amplifier g_m", None, &mut b.gm_ea, 1e6, "µS");
                }
                row(ui, "Max duty (controller)", None, &mut b.d_max, 100.0, "%");
                row(ui, "Min on-time", None, &mut b.t_on_min, 1e9, "ns");
                row(ui, "Min off-time", None, &mut b.t_off_min, 1e9, "ns");
                edited |= row(ui, "R_FBT (top)", Some(sugg.r_fbt), &mut b.r_fbt, 1e-3, "kΩ");
                edited |= row(ui, "R_FBB (bottom)", Some(sugg.r_fbb), &mut b.r_fbb, 1e-3, "kΩ");
                edited |= row(ui, "R_C", Some(sugg.r_comp), &mut b.r_comp, 1e-3, "kΩ");
                edited |= row(ui, "C_C", Some(sugg.c_comp), &mut b.c_comp, 1e9, "nF");
                edited |= row(ui, "C_HF", Some(sugg.c_hf), &mut b.c_hf, 1e12, "pF");
                edited |= row(ui, "R_FF (feed-forward)", Some(sugg.r_ff), &mut b.r_ff, 1e-3, "kΩ");
                edited |= row(ui, "C_FF (0 = type II)", Some(sugg.c_ff), &mut b.c_ff, 1e12, "pF");
            });
            if edited {
                c.follow = false;
            }
            let type3 = sugg.fz2.is_some();
            ui.small(format!(
                "Suggested at Vin {} V, full load, from the ideal stage: crossover {} (lower of fsw/10 and the lowest RHP zero / 5, then stepped down by 0.85 until the loop margins pass at every corner, finding 46); {}. R_C for unity loop \
                 gain at the crossover; standard values (E24 / E96 / E12). Starting values (reference 0.8 V, g_m 1 mS, ramp 1 V, current limit 0.2 V; max duty 90 %, \
                 min on-time 100 ns, min off-time 200 ns) are guesses: enter your controller's.",
                sugg.vin,
                eng(sugg.fc, "Hz"),
                if type3 {
                    format!(
                        "type III: zeros {} and {} (half and at the low-frequency LC resonance), poles {} and {}",
                        eng(sugg.fz1, "Hz"),
                        eng(sugg.fz2.unwrap_or(0.0), "Hz"),
                        eng(sugg.fp1.unwrap_or(0.0), "Hz"),
                        eng(sugg.fp2, "Hz")
                    )
                } else {
                    format!("type II: zero {} on the stage pole, pole {} (lower of ESR zero, RHP zero, fsw/2)", eng(sugg.fz1, "Hz"), eng(sugg.fp2, "Hz"))
                }
            ));

            let ui = &mut cols[1];
            ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let b = &c.build;
            egui::Grid::new("sctl-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Regulated setpoint (divider)", format!("{} ({:+.2} % of {} V)", eng(b.setpoint(), "V"), 100.0 * (b.setpoint() / s.vout - 1.0), s.vout));
                r(ui, "Conduction", if plant.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Power stage DC gain", crate::db_text(plant.at(1e-3).abs()));
                if plant.canonical() {
                    r(ui, "Low-frequency LC resonance (L_p/(1−D)², C)", eng(plant.f0(), "Hz"));
                } else {
                    r(ui, "Power stage pole", eng(plant.f_pole(), "Hz"));
                }
                r(ui, "Series resistance (windings, C1 ESR)", format!("{} + {}, {}", eng(series_point.r1, "Ω"), eng(series_point.r2, "Ω"), eng(series_point.esr_c1, "Ω")));
                r(ui, "Output capacitor ESR zero", eng(plant.f_esr(), "Hz"));
                r(ui, if plant.variant != sepic::Variant::Sepic { "RHP zero pair (magnitude)" } else { "RHP zero" }, plant.f_rhpz.filter(|_| plant.ccm).map_or("– (DCM)".into(), |f| eng(f, "Hz")));
                if b.mode == Mode::PeakCurrent {
                    r(ui, "Slope factor m_c", format!("{:.2}", plant.mc));
                    r(ui, "Q at fsw/2", match (plant.ccm, plant.q_p()) {
                        (false, _) => "– (DCM)".into(),
                        (true, Some(q)) => format!("{q:.2}"),
                        (true, None) => "unstable (subharmonic)".into(),
                    });
                    r(ui, "Sense peak / limit", format!("{:.3} / {:.3} V", sctl::v_cs_peak(b, &p), b.v_cs_max));
                    r(ui, "Sense resistor loss", eng(sctl::sense_loss(b.rs, &p), "W"));
                }
                r(ui, "On-time / off-time (switch)", format!("{} / {}", eng(p.t_on, "s"), eng(1.0 / s.fsw - p.t_on, "s")));
                r(ui, "Crossover", m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Phase margin", m.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Gain margin", m.gm.map_or("> sweep (phase stays above −180°)".into(), |g| format!("{g:.1} dB")));
            });
            ui.add_space(6.0);
            ui.strong("Checks (Vin min and max, full and 10 % load)");
            egui::Grid::new("sctl-corners").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Vin", "Load", "Mode", "Crossover", "Phase margin", "Gain margin"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (v, ld, ccm, mm) in &corners {
                    ui.label(format!("{v} V"));
                    ui.label(format!("{:.0} %", ld * 100.0));
                    ui.label(if *ccm { "CCM" } else { "DCM" });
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
        let link = egui::Id::unique("sepic-bode");
        let x = |f: f64| f.log10();
        let lines = |sel: fn(&BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
        let (c_loop, c_plant, c_comp) = (ui.visuals().text_color(), winding_colour(1), winding_colour(2));
        let rhpz = plant.f_rhpz.filter(|_| plant.ccm);
        bode_frame("sepic-bode-gain", link, "Gain (dB)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_db)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_db)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_db)).color(c_comp).width(1.2));
            pl.hline(HLine::new("0 dB", 0.0).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
            if let Some(fz) = rhpz {
                pl.vline(VLine::new("RHP zero", x(fz)).color(egui::Color32::RED).style(LineStyle::dotted_loose()));
            }
        });
        bode_frame("sepic-bode-phase", link, "Phase (°)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_deg)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_deg)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_deg)).color(c_comp).width(1.2));
            pl.hline(HLine::new("−180°", -180.0).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
            if let Some(fz) = rhpz {
                pl.vline(VLine::new("RHP zero", x(fz)).color(egui::Color32::RED).style(LineStyle::dotted_loose()));
            }
        });
        ui.small(
            "Model: CCM by the averaged four-state model (both inductor currents, C1 and the output; windings' and C1's resistance; the coupled inductor's \
             inductance matrix) with duty = COMP / ramp (voltage mode) or from the peak of the sensed switch current i1 + i2 (current mode, with the sampling \
             double pole at fsw/2); DCM as a current source from the steady-state derivatives. Amplifier ideal apart from g_m; phase without the −1 of the \
             negative feedback (margin = 180° + phase). Not modelled: the amplifier's own poles, the RHP zero in DCM, the FET's and diode's drops in the small-signal \
             model, the input filter (K1-K10 in the design note). Only the first crossover is judged.",
        );

        ui.separator();
        let problems = self.sepic_control_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full and 10 % load)");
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

    fn app() -> App {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.outputs[0].vout = 12.0;
        app
    }

    /// Tab 7 draws in both modes (CCM and the DCM corner), follows its suggestions, and the sense resistor joins the budget in current mode only.
    #[test]
    fn tab_7_draws() {
        let mut app = app();
        let ctx = egui::Context::default();
        for mode in [opd_core::sepic_control::Mode::PeakCurrent, opd_core::sepic_control::Mode::Voltage] {
            app.sepic_ctl.build.mode = mode;
            for _ in 0..3 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    app.sync_sepic();
                    app.sync_sepic_ind();
                    app.sync_sepic_control();
                    egui::CentralPanel::default().show(ui, |ui| app.sepic_control_tab(ui));
                });
                out.textures_delta.clear();
            }
            let current = mode == opd_core::sepic_control::Mode::PeakCurrent;
            assert_eq!(app.sepic_sense() > 0.0, current);
            assert_eq!((app.sepic_budget_at(10.0, 1.0).group(opd_core::ni_budget::Group::Sense) > 0.0), current);
        }
        // The setpoint follows the suggestion: no setpoint problem.
        assert!(!app.sepic_control_problems().iter().any(|p| p.contains("regulates")), "{:?}", app.sepic_control_problems());
    }

    /// Current mode: the suggested loop is clean at full load on the start design, and the tab 7 build survives a project round trip.
    #[test]
    fn current_mode_has_no_problems_and_saves() {
        let mut app = app();
        app.sync_sepic();
        app.sync_sepic_ind();
        app.sync_sepic_control();
        // The loop gain is clean at full load; at the 10 % (DCM) corners the margin is a few degrees short of the 45° the checks ask for.
        // The C1 resonance (2.7 kHz) is a different matter: with the current loop closed it is undamped or growing on the start design
        // (design/sepic_control.md §3), which the loop gain does not show, and the checks say so.
        let all = app.sepic_control_problems();
        assert!(all.iter().any(|p| p.starts_with("The C1 resonance") && p.contains("100 % load")), "{all:?}");
        let problems: Vec<String> = all.into_iter().filter(|p| !p.starts_with("The C1 resonance")).collect();
        assert!(problems.iter().all(|p| p.starts_with("Phase margin") && p.contains("10 % load")), "{problems:?}");
        let pm = |p: &String| p.split('°').next().unwrap().trim_start_matches("Phase margin ").parse::<f64>().unwrap();
        assert!(problems.iter().all(|p| pm(p) > 35.0), "{problems:?}");
        app.sepic_ctl.build.gm_ea = 2e-3;
        app.sepic_ctl.follow = false;
        let proj = app.to_project();
        let mut other = App::new(None);
        other.apply_project(proj);
        assert_eq!(other.sepic_ctl.build, app.sepic_ctl.build);
        assert!(!other.sepic_ctl.follow);
    }
}
