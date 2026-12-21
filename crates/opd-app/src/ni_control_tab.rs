// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7 for the non-isolated topologies (slice 2): peak current mode or voltage mode, a gm or op-amp error
//! amplifier, type II / III compensation with suggestions, Bode plots and the margins at the corners
//! (`opd_core::ni_control`, `design/ni_control.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::control::{BodePoint, GM_MIN, PM_MIN};
use opd_core::ni_budget::Group;
use opd_core::ni_control::{self as nctl, Amp, Build, Mode, Problem};
use opd_core::topology::Topology;

use crate::control_tab::{bode_frame, row};
use crate::{eng, winding_colour, App};

/// Tab 7 state for the non-isolated stages: the loop parts and whether they follow the suggestions.
#[derive(Debug, Clone)]
pub struct NiControl {
    pub build: Build,
    pub follow: bool,
}

impl Default for NiControl {
    fn default() -> Self {
        NiControl { build: Build::new(5.0), follow: true }
    }
}

pub fn problem_text(p: &Problem) -> String {
    let at = |vin: &f64, load: &f64| format!("Vin {vin} V, {:.0} % load", load * 100.0);
    match p {
        Problem::NoCrossover { vin, load } => format!("No crossover found at {} (loop gain below 1 everywhere)", at(vin, load)),
        Problem::PhaseMargin { vin, load, pm } => format!("Phase margin {}° at {} (at least {PM_MIN:.0}°)", opd_core::ni_control::pm_text(*pm), at(vin, load)),
        Problem::GainMargin { vin, load, gm } => format!("Gain margin {gm:.1} dB at {} (at least {GM_MIN:.0} dB)", at(vin, load)),
        Problem::Subharmonic { vin, load } => format!("Subharmonic oscillation at {}: more slope compensation (m_c·(1 − D) must exceed 0.5)", at(vin, load)),
        Problem::CurrentLimit { vin, v_cs, limit } => format!("Current-sense peak {v_cs:.3} V reaches the {limit:.3} V limit at Vin {vin} V, full load: smaller R_s"),
        Problem::NearRhpz { vin, load, fc, f_rhpz } => format!(
            "Crossover {} above a third of the RHP zero {} at {}: lower the crossover",
            eng(*fc, "Hz"),
            eng(*f_rhpz, "Hz"),
            at(vin, load)
        ),
        Problem::MinOnTime { vin, load, t_on, limit } => format!(
            "On-time {} below the controller's minimum {} at {}: the controller skips pulses (lower fsw, or a controller with a shorter minimum)",
            eng(*t_on, "s"),
            eng(*limit, "s"),
            at(vin, load)
        ),
        Problem::MinOffTime { vin, load, t_off, limit } => format!(
            "Off-time {} below the controller's minimum {} at {}: the duty cannot be reached (lower fsw, or a controller with a shorter minimum)",
            eng(*t_off, "s"),
            eng(*limit, "s"),
            at(vin, load)
        ),
        Problem::ResonanceUnstable { vin, load, f, zeta, esr, damper } => format!(
            "The C1 resonance at {} has damping {zeta:.3} (at least {:.2}) with the current loop closed at {}: {} (the loop gain does not show it)",
            eng(*f, "Hz"),
            opd_core::sepic_control::ZETA_MIN,
            at(vin, load),
            match (damper, esr) {
                (Some(d), _) => format!("a damper across C1 ({} in series with {}; tab 2), or voltage mode", eng(d.rd, "Ω"), eng(d.cd, "F")),
                (None, Some(r)) => format!("{} of series resistance in C1, or voltage mode", eng(*r, "Ω")),
                (None, None) => "a larger damper across C1, or voltage mode".into(),
            }
        ),
        Problem::Setpoint { v, target } => format!(
            "The divider regulates the output to {} instead of {} ({:+.1} %): change R_FBT / R_FBB",
            eng(*v, "V"),
            eng(*target, "V"),
            100.0 * (v / target - 1.0)
        ),
    }
}

impl App {
    /// The sense resistor the budget counts (current mode only).
    pub(crate) fn ni_sense(&self) -> f64 {
        if self.ni_ctl.build.mode == Mode::PeakCurrent { self.ni_ctl.build.rs } else { 0.0 }
    }

    /// Series loss resistance of the stage at a point, for the voltage-mode damping (C5): inductor copper, main
    /// FET conduction and the synchronous FET's channel, over the inductor's RMS current squared.
    pub(crate) fn ni_r_s(&self, vin: f64, load: f64) -> f64 {
        let b = self.ni_budget_at(vin, load);
        let named = |g: Group, n: &str| b.items.iter().filter(|i| i.group == g && i.name == n).map(|i| i.p).sum::<f64>();
        let sync = if self.ni_sw.build.kind(self.topology) == opd_core::rectifier::Kind::Sync { b.rect.conduction } else { 0.0 };
        let i2 = b.point.inductor.rms.powi(2);
        if i2 > 0.0 { (named(Group::Inductor, "Copper") + named(Group::Switch, "Conduction") + sync) / i2 } else { 0.0 }
    }

    /// The series loss resistance at Vin min, full load (the suggestion's and the checks' design point), cached.
    pub(crate) fn ni_r_s_design(&self) -> f64 {
        let s = self.ni_spec();
        self.memo.get("ni_r_s_design", self.ni_ctl_key(), || self.ni_r_s(s.vin_min, 1.0))
    }

    /// The tab 7 suggestion for the design as it stands, cached.
    fn ni_ctl_suggestion(&self) -> nctl::Suggestion {
        self.memo.get("ni_ctl_suggestion", self.ni_ctl_key(), || {
            let caps = self.ni_caps_models().output.parts;
            nctl::suggest(&self.ni_spec_ideal(), self.ni_l_eff(), &self.ni_ctl.build, &caps, self.ni_r_s_design())
        })
    }

    /// Follow the suggestions while `follow` is on: once per change of the design (designed on the ideal stage, L5).
    pub(crate) fn sync_ni_control(&mut self) {
        if !self.ind_ready() || !self.ni_ctl.follow {
            return;
        }
        if !self.memo.changed("sync_ni_control", self.ni_ctl_key()) {
            return;
        }
        self.ni_ctl_suggestion().apply(&mut self.ni_ctl.build);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_ni_control", self.ni_ctl_key());
    }

    pub(crate) fn ni_control_problems(&self) -> Vec<String> {
        self.memo.get("ni_control_problems", self.ni_ctl_key(), || self.ni_control_problems_now())
    }

    fn ni_control_problems_now(&self) -> Vec<String> {
        if !self.ind_ready() {
            return Vec::new();
        }
        let s = self.ni_spec();
        let caps = self.ni_caps_models().output.parts;
        nctl::check(&s, self.ni_l_eff(), &self.ni_ctl.build, &caps, self.ni_r_s_design()).iter().map(problem_text).collect()
    }

    pub(crate) fn ni_control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: control loop", self.topology.name()));
        if !self.ind_ready() {
            ui.label("Complete the requirements (tab 1) for this topology first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let s = self.ni_spec();
        let l = self.ni_l_eff();
        let caps = self.ni_caps_models().output.parts;
        let r_s = self.memo.get("ni_r_s_point", crate::memo::with_point(self.ni_ctl_key(), vin, load), || self.ni_r_s(vin, load));
        let r_s_design = self.ni_r_s_design();
        let sugg = self.ni_ctl_suggestion();
        let corners: Vec<(f64, f64, bool, opd_core::control::Margins)> = self.memo.get("ni_ctl_corners", self.ni_ctl_key(), || {
            [s.vin_min, s.vin_max]
                .iter()
                .flat_map(|&v| nctl::CHECK_LOADS.iter().map(move |&x| (v, x)))
                .map(|(v, x)| {
                    let (pl, _, mm) = nctl::analyse(&s, l, &self.ni_ctl.build, &caps, r_s_design, v, x, nctl::CHECK_POINTS);
                    (v, x, pl.ccm, mm)
                })
                .collect()
        });
        let point = self.memo.get("ni_ctl_point", crate::memo::with_point(self.ni_ctl_key(), vin, load), || nctl::analyse(&s, l, &self.ni_ctl.build, &caps, r_s, vin, load, 600));
        let p = opd_core::nonisolated::operate(&s, l, vin, load);
        let topology = self.topology;
        let c = &mut self.ni_ctl;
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
        if topology == Topology::InvertingBuckBoost {
            ui.small("Negative output: the divider and amplifier need a level shift or a controller referenced to the negative rail (C12); the loop here uses magnitudes.");
        }
        let (plant, pts, m) = point;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let b = &mut c.build;
            let mut edited = false;
            egui::Grid::new("nctl-in").num_columns(3).striped(true).show(ui, |ui| {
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
                "Suggested at Vin {} V, full load, from the ideal stage{}: crossover {} (lower of fsw/10 and the lowest RHP zero / 5); {}. \
                 R_C for unity loop gain at the crossover; standard values (E24 / E96 / E12). Starting values (reference 0.8 V, \
                 g_m 1 mS, ramp 1 V, current limit 0.2 V; max duty 90 %, min on-time 100 ns, min off-time 200 ns) are guesses:                  enter your controller's (C11, C13).",
                sugg.vin,
                if type3 { " (voltage mode: the input where the stage's gain is highest, C14)" } else { "" },
                eng(sugg.fc, "Hz"),
                if type3 {
                    format!(
                        "type III: zeros {} and {} (half and at the LC resonance), poles {} and {}",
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
            egui::Grid::new("nctl-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Regulated setpoint (divider)", format!("{} ({:+.2} % of {} V)", eng(b.setpoint(), "V"), 100.0 * (b.setpoint() / s.vout - 1.0), s.vout));
                r(ui, "Conduction", if plant.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Power stage DC gain", crate::db_text(plant.at(1e-3).abs()));
                if plant.canonical() {
                    r(ui, "LC resonance (L_e, C)", eng(plant.f0(), "Hz"));
                    r(ui, "Series loss resistance", eng(r_s, "Ω"));
                } else {
                    r(ui, "Power stage pole", eng(plant.f_pole(), "Hz"));
                }
                r(ui, "Output capacitor ESR zero", eng(plant.f_esr(), "Hz"));
                r(ui, "RHP zero", plant.f_rhpz.filter(|_| plant.ccm).map_or("– (buck, or DCM)".into(), |f| eng(f, "Hz")));
                if b.mode == Mode::PeakCurrent {
                    r(ui, "Slope factor m_c", format!("{:.2}", plant.mc));
                    r(ui, "Q at fsw/2", match (plant.ccm, plant.q_p()) {
                        (false, _) => "– (DCM)".into(),
                        (true, Some(q)) => format!("{q:.2}"),
                        (true, None) => "unstable (subharmonic)".into(),
                    });
                    r(ui, "Sense peak / limit", format!("{:.3} / {:.3} V", nctl::v_cs_peak(b, &p), b.v_cs_max));
                    r(ui, "Sense resistor loss", eng(nctl::sense_loss(b.rs, &p), "W"));
                }
                r(ui, "On-time / off-time (switch)", format!("{} / {}", eng(p.t_on, "s"), eng(1.0 / s.fsw - p.t_on, "s")));
                r(ui, "Crossover", m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Phase margin", m.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Gain margin", m.gm.map_or("> sweep (phase stays above −180°)".into(), |g| format!("{g:.1} dB")));
            });
            ui.add_space(6.0);
            ui.strong("Checks (Vin min and max, full and 10 % load)");
            egui::Grid::new("nctl-corners").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Vin", "Load", "Mode", "Crossover", "Phase margin", "Gain margin"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (v, ld, ccm, mm) in &corners {
                    {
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
                }
            });
        });

        ui.separator();
        ui.strong(format!("Loop gain at Vin {vin} V, {:.0} % load", load * 100.0));
        let link = egui::Id::unique("ni-bode");
        let x = |f: f64| f.log10();
        let lines = |sel: fn(&BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
        let (c_loop, c_plant, c_comp) = (ui.visuals().text_color(), winding_colour(1), winding_colour(2));
        let rhpz = plant.f_rhpz.filter(|_| plant.ccm);
        bode_frame("ni-bode-gain", link, "Gain (dB)").show(ui, |pl| {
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
        bode_frame("ni-bode-phase", link, "Phase (°)").show(ui, |pl| {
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
            "Model: voltage mode CCM by the canonical averaged circuit (LC with the real output bank, RHP zero of the boost / \
             inverting stage); current mode and DCM as a current source (gain and output conductance from the steady state), \
             RHP zero and, in current mode CCM, the sampling double pole at fsw/2 (Ridley). Amplifier ideal apart from g_m; \
             phase without the −1 of the negative feedback (margin = 180° + phase). Not modelled: the amplifier's own poles, \
             the RHP zero and high-frequency pole in DCM, the input filter (C1-C12 in the design note).",
        );

        ui.separator();
        let problems = self.ni_control_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full and 10 % load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}
