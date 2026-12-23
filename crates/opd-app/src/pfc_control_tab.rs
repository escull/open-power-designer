// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7 for the boost PFC (slice 4): the average-current loop and the slow voltage loop with suggestions, Bode plots,
//! margins at the corners, the bus-ripple distortion and the sense resistor (`opd_core::pfc_control`,
//! `design/pfc_control.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::control::BodePoint;
use opd_core::pfc_control::{self as pc, Build, Problem, Stage, GM_MIN, PM_MIN};

use crate::control_tab::{bode_frame, row};
use crate::{eng, winding_colour, App};

/// Tab 7 state: the loop parts (missing: the suggestion) and whether they follow the suggestions.
#[derive(Debug, Clone)]
pub struct PfcControl {
    pub build: Option<Build>,
    pub follow: bool,
    /// Load step shown on the tab: from `step_lo` to `step_hi` of full load, and back (not saved).
    pub step_lo: f64,
    pub step_hi: f64,
}

impl Default for PfcControl {
    fn default() -> Self {
        PfcControl { build: None, follow: true, step_lo: 0.5, step_hi: 1.0 }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::NoCrossoverCurrent { l } => format!("Current loop: no crossover found at L = {} (loop gain below 1 everywhere)", eng(*l, "H")),
        Problem::CurrentPm { l, pm } => format!("Current loop: phase margin {pm:.0}° at L = {} (at least {PM_MIN:.0}°)", eng(*l, "H")),
        Problem::CurrentGm { l, gm } => format!("Current loop: gain margin {gm:.1} dB at L = {} (at least {GM_MIN:.0} dB)", eng(*l, "H")),
        Problem::NoCrossoverVoltage { load } => format!("Voltage loop: no crossover found at {:.0} % load", load * 100.0),
        Problem::FilterCurrentPm { l, pm, pm_ideal } => format!(
            "Current loop behind the line filter: phase margin {pm:.0}° at L = {} ({pm_ideal:.0}° with an ideal source; at least {PM_MIN:.0}°): the filter's output impedance is not small against the boost inductor near the crossover. Raise the film capacitor, lower the DM inductance or damp the filter (tab 8)",
            eng(*l, "H")
        ),
        Problem::FilterCurrentGm { l, gm } => format!("Current loop behind the line filter: gain margin {gm:.1} dB at L = {} (at least {GM_MIN:.0} dB)", eng(*l, "H")),
        Problem::FilterPeak { l, f, db } => format!(
            "Current loop behind the line filter: the filter's resonance lifts the loop gain to {db:+.1} dB at {} (L = {}; it must stay {:.0} dB below 0 dB, phase margins at a narrow peak are not reliable). Damp the filter or move its resonance (tab 8: larger film capacitor, lower DM inductance, damping), or slow the current loop",
            eng(*f, "Hz"),
            eng(*l, "H"),
            pc::PEAK_MARGIN_DB
        ),
        Problem::VoltagePm { load, pm } => format!("Voltage loop: phase margin {pm:.0}° at {:.0} % load (at least {PM_MIN:.0}°)", load * 100.0),
        Problem::VoltageGm { load, gm } => format!("Voltage loop: gain margin {gm:.1} dB at {:.0} % load (at least {GM_MIN:.0} dB)", load * 100.0),
        Problem::Thd { pct, limit } => format!("The 2 × line-frequency bus ripple distorts the line current by {pct:.1} % (third harmonic; at most {limit:.1} %): slower voltage loop"),
        Problem::LineCurrent { vac, thd, pf } => format!(
            "Line current at {vac:.0} V: the current loop is too slow to follow the line, distortion {thd:.0} % (power factor {pf:.3}; at most {:.0} %): raise its crossover",
            pc::TRACKING_THD_MAX
        ),
        Problem::SenseLimit { v, limit } => format!("Current-sense peak {v:.3} V reaches the {limit:.3} V input limit: smaller R_s"),
        Problem::Setpoint { v, target } => format!(
            "The divider regulates the bus to {} instead of {} ({:+.1} %): change R_FBT / R_FBB",
            eng(*v, "V"),
            eng(*target, "V"),
            100.0 * (v / target - 1.0)
        ),
    }
}

/// The line-current problem with the numbers: the crossover in use and the one that would be enough (D15).
fn line_current_text(vac: f64, thd: f64, pf: f64, fc_used: Option<f64>, need: Option<f64>) -> String {
    let used = fc_used.map_or("the current one".to_string(), |f| eng(f, "Hz"));
    let tail = match need {
        Some(n) => format!("about {} would do (it is {used} now); the line filter's resonance (tab 8) is what keeps the suggestion lower: move it up (two filter stages, a smaller DM inductance, damping) or accept the distortion", eng(n, "Hz")),
        None => format!("even f_sw/10 would not do (it is {used} now): a larger sense signal (R_s), a smaller inductance or a lower line range"),
    };
    format!(
        "Line current at {vac:.0} V: the current loop is too slow to follow the line, distortion {thd:.0} % (power factor {pf:.3}; at most {:.0} %): {tail}",
        pc::TRACKING_THD_MAX
    )
}

impl App {
    /// Line-current distortion and power factor with the loop in use at both ends of the line range (D15), cached.
    pub(crate) fn pfc_tracking(&self, st: &Stage, b: &Build) -> Vec<pc::Tracking> {
        self.memo.get("pfc_tracking", crate::memo::fingerprint(&(st, b)), || pc::tracking_ends(st).into_iter().map(|v| pc::tracking(st, b, v)).collect())
    }

    /// The power stage as the loops see it: the used L (tab 2) and the bus bank (tab 5).
    pub(crate) fn pfc_ctl_stage(&self) -> Stage {
        Stage::new(&self.pfc_spec(), self.pfc.l, &self.pfc_caps_models(), self.pfc.req.vmin_holdup)
    }

    /// The loop parts in use: the maintainer's, or the suggestion.
    pub(crate) fn pfc_ctl_build(&self) -> Build {
        self.pfc_ctl.build.clone().unwrap_or_else(|| self.pfc_ctl_suggestion().build)
    }

    fn pfc_ctl_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.pfc_spec(), self.pfc.l, self.pfc_caps_models(), self.pfc.req.vmin_holdup, &self.pfc_ctl.build, self.pfc_ctl.follow, self.pfc_emi_build()))
    }

    /// The suggestion for the stage as it stands (the maintainer's fixed settings kept), cached.
    fn pfc_ctl_suggestion(&self) -> pc::Suggestion {
        self.memo.get("pfc_ctl_suggestion", self.pfc_ctl_key(), || {
            let base = self.pfc_ctl.build.clone().unwrap_or_else(|| Build::new(self.pfc.req.vout));
            let filter = self.pfc_emi_build();
            pc::suggest_behind(&self.pfc_ctl_stage(), &base, &|f| opd_core::pfc_emi::z_out(&filter, f))
        })
    }

    /// Follow the suggestions while `follow` is on (called every frame).
    pub(crate) fn sync_pfc_control(&mut self) {
        if !self.pfc_ctl.follow || !self.pfc_requirement_problems().is_empty() || self.pfc_spec().problem().is_some() {
            return;
        }
        let s = self.pfc_ctl_suggestion().build;
        if self.pfc_ctl.build.as_ref() != Some(&s) {
            self.pfc_ctl.build = Some(s);
        }
    }

    pub(crate) fn pfc_control_problems(&self) -> Vec<String> {
        if !self.pfc_requirement_problems().is_empty() || self.pfc_spec().problem().is_some() {
            return Vec::new();
        }
        self.memo.get("pfc_control_problems", self.pfc_ctl_key(), || {
            let (st, b) = (self.pfc_ctl_stage(), self.pfc_ctl_build());
            let filter = self.pfc_emi_build();
            let mut p = pc::check(&st, &b);
            p.extend(pc::check_filter(&st, &b, &|f| opd_core::pfc_emi::z_out(&filter, f)));
            let fc_used = pc::current_loop(&st, &b, st.l, 200).1.fc;
            let needed = if p.iter().any(|q| matches!(q, Problem::LineCurrent { .. })) { Some(pc::crossover_for_tracking(&st, &b)) } else { None };
            p.iter()
                .map(|q| match (q, needed) {
                    (Problem::LineCurrent { vac, thd, pf }, Some(need)) => line_current_text(*vac, *thd, *pf, fc_used, need),
                    _ => problem_text(q),
                })
                .collect()
        })
    }

    pub(crate) fn pfc_control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC: control loops");
        if !self.pfc_requirement_problems().is_empty() || self.pfc_spec().problem().is_some() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.sync_pfc_control();
        let st = self.pfc_ctl_stage();
        let sugg = self.pfc_ctl_suggestion();
        let mut b = self.pfc_ctl_build();
        let load = self.load.clamp(0.1, 1.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.pfc_ctl.follow, "Follow the suggestions");
            if ui.button("Use the suggestions").clicked() {
                self.pfc_ctl.build = Some(sugg.build.clone());
                self.pfc_ctl.follow = true;
                b = sugg.build.clone();
            }
            ui.separator();
            ui.label("Voltage-loop load");
            ui.add(egui::Slider::new(&mut self.load, 0.1..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
        });
        let (ipts, im) = pc::current_loop(&st, &b, st.l, 400);
        let (vpts, vm) = pc::voltage_loop(&st, &b, load, 400);
        let s = &sugg.build;
        let mut edited = false;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("pctl-in").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                ui.strong("Current loop");
                ui.end_row();
                edited |= row(ui, "Sense resistor R_s", Some(s.rs), &mut b.rs, 1e3, "mΩ");
                row(ui, "Current-sense input limit", None, &mut b.v_cs_max, 1e3, "mV");
                row(ui, "PWM ramp amplitude V_m", None, &mut b.v_ramp, 1.0, "V");
                edited |= row(ui, "R_CI (input)", Some(s.current.r_in), &mut b.current.r_in, 1e-3, "kΩ");
                edited |= row(ui, "R_CZ", Some(s.current.r_z), &mut b.current.r_z, 1e-3, "kΩ");
                edited |= row(ui, "C_CZ", Some(s.current.c_z), &mut b.current.c_z, 1e9, "nF");
                edited |= row(ui, "C_CP", Some(s.current.c_p), &mut b.current.c_p, 1e12, "pF");
                ui.strong("Voltage loop");
                ui.end_row();
                row(ui, "Reference V_ref", None, &mut b.v_ref, 1.0, "V");
                edited |= row(ui, "R_FBT (top)", Some(s.r_fbt), &mut b.r_fbt, 1e-3, "kΩ");
                edited |= row(ui, "R_FBB (bottom)", Some(s.r_fbb), &mut b.r_fbb, 1e-3, "kΩ");
                row(ui, "Amplifier g_m", None, &mut b.voltage.gm, 1e6, "µS");
                row(ui, "Amplifier output at full load", None, &mut b.v_ea_full, 1.0, "V");
                edited |= row(ui, "R_VZ", Some(s.voltage.r_z), &mut b.voltage.r_z, 1e-3, "kΩ");
                edited |= row(ui, "C_VZ", Some(s.voltage.c_z), &mut b.voltage.c_z, 1e9, "nF");
                edited |= row(ui, "C_VP", Some(s.voltage.c_p), &mut b.voltage.c_p, 1e9, "nF");
                row(ui, "Allowed distortion (3rd harmonic)", None, &mut b.thd_max, 1.0, "%");
            });
            ui.small(format!(
                "Suggested from the used L ({}) and the bus bank ({}): current loop crossover {} ({}) with the zero a fifth below it \
                 and the pole at f_sw/2; voltage loop crossover {} (set by the distortion budget, {}-{} Hz), zero a quarter below it, pole \
                 at 2 × line frequency; standard values (E24 / E96). Starting values (reference 3 V, ramp 5 V, input limit 1 V, amplifier \
                 100 µS and 4 V at full load) are guesses: enter your controller's (D8).",
                eng(st.l, "H"),
                eng(st.c, "F"),
                eng(sugg.fci, "Hz"),
                if sugg.filter_limited { "lowered from f_sw/10 to stay clear of the line filter's resonance, D13" } else { "f_sw/10" },
                eng(sugg.fcv, "Hz"),
                pc::FCV_RANGE.0,
                pc::FCV_RANGE.1
            ));

            let ui = &mut cols[1];
            egui::Grid::new("pctl-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                let sp = b.setpoint();
                r(ui, "Regulated bus (divider)", format!("{} ({:+.2} % of {} V)", eng(sp, "V"), 100.0 * (sp / st.spec.vout - 1.0), st.spec.vout));
                r(ui, "Sense peak / limit", format!("{:.3} / {:.3} V", pc::v_cs_peak(&st, &b), b.v_cs_max));
                r(ui, "Sense resistor loss (low line, full load)", eng(pc::sense_loss(&st, &b), "W"));
                r(ui, "Current amplifier mid-band gain", format!("{:.1}", b.current.mid_gain()));
                r(ui, "Voltage amplifier mid-band gain", format!("{:.1} V/V", b.voltage.mid_gain()));
                r(ui, "Bus ripple at 2 × line frequency (pp)", eng(st.ripple_pp, "V"));
                r(ui, "Ripple on the amplifier output (peak)", eng(pc::ea_ripple_pk(&st, &b), "V"));
                let t = pc::thd3(&st, &b);
                ui.label("Third harmonic of the line current");
                let text = format!("{t:.2} % (limit {:.1} %)", b.thd_max);
                if t > b.thd_max { ui.colored_label(egui::Color32::RED, text) } else { ui.monospace(text) };
                ui.end_row();
                for t in self.pfc_tracking(&st, &b) {
                    ui.label(format!("Line current at {:.0} V: distortion / PF", t.vac));
                    let text = format!("{:.1} % / {:.3} (limit {:.0} %)", t.thd, t.pf, pc::TRACKING_THD_MAX);
                    if t.thd > pc::TRACKING_THD_MAX { ui.colored_label(egui::Color32::RED, text) } else { ui.monospace(text) };
                    ui.end_row();
                }
                r(ui, "Current loop: crossover", im.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Current loop: phase margin", im.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Current loop: gain margin", im.gm.map_or("> sweep".into(), |g| format!("{g:.1} dB")));
                r(ui, &format!("Voltage loop at {:.0} %: crossover", load * 100.0), vm.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Voltage loop: phase margin", vm.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Voltage loop: gain margin", vm.gm.map_or("> sweep".into(), |g| format!("{g:.1} dB")));
            });
            ui.add_space(6.0);
            ui.strong("Checks");
            egui::Grid::new("pctl-corners").num_columns(4).striped(true).show(ui, |ui| {
                for h in ["Loop and corner", "Crossover", "Phase margin", "Gain margin"] {
                    ui.strong(h);
                }
                ui.end_row();
                let line = |ui: &mut egui::Ui, name: String, m: pc::Margins| {
                    ui.label(name);
                    ui.monospace(m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                    let pm = m.pm.map_or("–".into(), |p| format!("{p:.0}°"));
                    if m.pm.is_some_and(|p| p < PM_MIN) { ui.colored_label(egui::Color32::RED, pm) } else { ui.monospace(pm) };
                    let gm = m.gm.map_or("–".into(), |g| format!("{g:.1} dB"));
                    if m.gm.is_some_and(|g| g < GM_MIN) { ui.colored_label(egui::Color32::RED, gm) } else { ui.monospace(gm) };
                    ui.end_row();
                };
                line(ui, format!("Current, L = {}", eng(st.l, "H")), im);
                if st.l_min < st.l * 0.999 {
                    line(ui, format!("Current, L = {}", eng(st.l_min, "H")), pc::current_loop(&st, &b, st.l_min, 400).1);
                }
                for ld in pc::LOADS {
                    line(ui, format!("Voltage, {:.0} % load", ld * 100.0), pc::voltage_loop(&st, &b, ld, 400).1);
                }
            });
            ui.add_space(6.0);
            ui.strong("Load step (bus voltage, numbers only)");
            ui.horizontal_wrapped(|ui| {
                let pct = |v: f64, _: std::ops::RangeInclusive<usize>| format!("{:.0} %", v * 100.0);
                ui.label("Load from");
                ui.add(egui::Slider::new(&mut self.pfc_ctl.step_lo, 0.05..=0.95).custom_formatter(pct));
                ui.label("to");
                ui.add(egui::Slider::new(&mut self.pfc_ctl.step_hi, 0.1..=1.0).custom_formatter(pct));
            });
            self.pfc_ctl.step_hi = self.pfc_ctl.step_hi.max(self.pfc_ctl.step_lo + 0.05).min(1.0);
            self.pfc_ctl.step_lo = self.pfc_ctl.step_lo.min(self.pfc_ctl.step_hi - 0.05);
            match pc::load_step(&st, &b, self.pfc_ctl.step_lo, self.pfc_ctl.step_hi) {
                None => {
                    ui.label("No step response for these parts.");
                }
                Some(r) => {
                    let rec = |t: Option<f64>| t.map_or(format!("not within ±{:.0} % in {}", pc::RECOVER_BAND * 100.0, eng(r.segment, "s")), |t| eng(t, "s"));
                    egui::Grid::new("pctl-step").num_columns(2).striped(true).show(ui, |ui| {
                        let r2 = |ui: &mut egui::Ui, a: &str, v: String| {
                            ui.label(a);
                            ui.monospace(v);
                            ui.end_row();
                        };
                        r2(ui, "Step up: lowest bus voltage", format!("{} (−{:.1} %) after {}", eng(r.dip_v, "V"), r.dip_pct, eng(r.t_dip, "s")));
                        r2(ui, "Step up: back within ±2 %", rec(r.t_recover_up));
                        r2(ui, "Step down: highest bus voltage", format!("{} (+{:.1} %) after {}", eng(r.over_v, "V"), r.over_pct, eng(r.t_over, "s")));
                        r2(ui, "Step down: back within ±2 %", rec(r.t_recover_down));
                        if r.clamped_hi || r.clamped_lo {
                            r2(ui, "Amplifier output", "reaches its limit during the steps".into());
                        }
                    });
                    ui.small(
                        "Averaged model (D11): the bus bank and a resistive load, the line current set by the amplifier output, the gm                          amplifier with its network and limits. The over- and under-voltage comparators real controllers add are not                          modelled, so the excursions are those of the slow loop alone.",
                    );
                }
            }
        });
        if edited {
            self.pfc_ctl.follow = false;
        }
        self.pfc_ctl.build = Some(b);

        ui.separator();
        let c_loop = ui.visuals().text_color();
        let x = |f: f64| f.log10();
        let plots = |ui: &mut egui::Ui, id: &str, title: &str, pts: &[BodePoint], fc: Option<f64>| {
            ui.strong(title);
            let link = egui::Id::unique(id.to_string());
            let lines = |sel: fn(&BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
            bode_frame(&format!("{id}-gain"), link, "Gain (dB)").show(ui, |pl| {
                pl.line(Line::new("Loop", lines(|b| b.loop_db)).color(c_loop).width(2.0));
                pl.line(Line::new("Power stage", lines(|b| b.plant_db)).color(winding_colour(1)).width(1.2));
                pl.line(Line::new("Compensator", lines(|b| b.comp_db)).color(winding_colour(2)).width(1.2));
                pl.hline(HLine::new("0 dB", 0.0).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
                if let Some(f) = fc {
                    pl.vline(VLine::new("Crossover", x(f)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
                }
            });
            bode_frame(&format!("{id}-phase"), link, "Phase (°)").show(ui, |pl| {
                pl.line(Line::new("Loop", lines(|b| b.loop_deg)).color(c_loop).width(2.0));
                pl.line(Line::new("Power stage", lines(|b| b.plant_deg)).color(winding_colour(1)).width(1.2));
                pl.line(Line::new("Compensator", lines(|b| b.comp_deg)).color(winding_colour(2)).width(1.2));
                pl.hline(HLine::new("−180°", -180.0).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
                if let Some(f) = fc {
                    pl.vline(VLine::new("Crossover", x(f)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
                }
            });
        };
        plots(ui, "pctl-i", "Current loop (inner)", &ipts, im.fc);
        plots(ui, "pctl-v", &format!("Voltage loop (outer), {:.0} % load", load * 100.0), &vpts, vm.fc);
        ui.small(
            "Model: current loop = PWM modulator 1/V_m, boost inductor V_out/(sL), sense resistor and half a switching period of \
             delay, op-amp type II. Voltage loop = line-current amplitude proportional to the amplifier output (input feed-forward, \
             so independent of the line voltage), bus capacitor into a resistive load, gm amplifier type II. Phase without the −1 of \
             the negative feedback (margin = 180° + phase). The line-current distortion rows come from a line-cycle averaged simulation of this current loop (D15). Not modelled: the current loop's response near the line zero crossings \
             (DCM), the voltage amplifier's own limits (clamps, soft start), start-up (D1-D11 in the design note).",
        );

        ui.separator();
        let problems = self.pfc_control_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (both loops, corners checked)");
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

    /// The tab draws headless for a new project and follows the suggestion into a clean design.
    #[test]
    fn tab_draws() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.pfc_control_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        assert!(app.pfc_ctl.build.is_some());
        // D12/D13/D15 (finding 44, fixed 2026-11-23): the plain suggestion (crossover lowered to 1.03 kHz for the 470 nF filter)
        // cannot follow the line (distortion 20 % / 92 %), so while both follow, the film capacitor is raised to the smallest
        // value at which the filter's inductors and the loop's suggestion pass every check together: the default design has no
        // problem on tabs 7 and 8, and the loop keeps a crossover that tracks the line.
        assert!(app.pfc_joint_c_hf() > 470e-9 * 1.01, "{}", app.pfc_joint_c_hf());
        let p = app.pfc_control_problems();
        assert!(p.is_empty(), "{p:?}");
        assert!(app.pfc_emi_problems().is_empty(), "{:?}", app.pfc_emi_problems());
        let tr = app.pfc_tracking(&app.pfc_ctl_stage(), &app.pfc_ctl_build());
        assert!(tr.iter().all(|x| x.thd <= opd_core::pfc_control::TRACKING_THD_MAX), "{tr:?}");
        // A film capacitor typed larger is kept, and with the loop typed (not following) the capacitor is left alone.
        app.pfc_ctl.follow = false;
        assert_eq!(app.pfc_emi_build().c_hf, app.pfc_emi.build.c_hf);
    }

    /// The default design's load step has a dip and an overshoot and recovers (D11).
    #[test]
    fn load_step_default_design() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        app.sync_pfc();
        app.sync_pfc_control();
        let r = pc::load_step(&app.pfc_ctl_stage(), &app.pfc_ctl_build(), 0.5, 1.0).unwrap();
        assert!(r.dip_pct > 1.0 && r.dip_pct < 30.0 && r.over_pct > 1.0 && r.over_pct < 30.0, "{r:?}");
        assert!(r.t_recover_up.is_some() && r.t_recover_down.is_some(), "{r:?}");
    }
}
