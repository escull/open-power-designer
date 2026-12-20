// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7 for the bridge family (slice 5): the buck family's loop on the output side, with the current sensed on the primary (the
//! magnetising current as natural slope compensation) and the controller's largest duty (`opd_core::bridge_control`,
//! `design/bridge_control.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::bridge::{self as br, Secondary};
use opd_core::bridge_budget::Group;
use opd_core::bridge_control::{self as bctl, Problem};
use opd_core::bridge_switching as bsw;
use opd_core::control::{BodePoint, GM_MIN, PM_MIN};
use opd_core::ni_control::{self as nctl, Amp, Build, Mode};
use opd_core::rectifier::Kind;

use crate::control_tab::{bode_frame, row};
use crate::{eng, winding_colour, App};

/// Tab 7 state for the bridge family: the loop parts, whether they follow the suggestions, and whether the controller's largest duty
/// and the mode were chosen (else they follow the stage: H4, H5).
#[derive(Debug, Clone)]
pub struct BridgeControl {
    pub build: Build,
    pub follow: bool,
    pub own_d_max: bool,
    pub own_mode: bool,
}

impl Default for BridgeControl {
    fn default() -> Self {
        BridgeControl { build: Build::new(5.0), follow: true, own_d_max: false, own_mode: false }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Loop(x) => crate::ni_control_tab::problem_text(x),
        Problem::BlockedCurrentMode => "Peak current mode with a blocking capacitor: the capacitor's voltage is not held. A higher voltage on it shortens one \
             polarity's pulse, and the load current's share of the charge then pushes it further (LTspice: half the supply within 5-12 ms for \
             10-22 µF, still growing at 30 ms for 47 µF, whatever the slope ramp). Use voltage mode, or no blocking capacitor (then the \
             current mode balances the flux itself)."
            .into(),
        Problem::MaxDuty { vin, duty, limit } => format!(
            "Duty {:.1} % per switch at Vin {vin} V, full load is above the controller's largest {:.0} %: a controller with a higher \
             limit, or a smaller turns ratio (tab 1 max duty)",
            duty * 100.0,
            limit * 100.0
        ),
    }
}

impl App {
    /// The sense resistor the budget counts (current mode only).
    pub(crate) fn bridge_sense(&self) -> f64 {
        if self.bridge_ctl.build.mode == Mode::PeakCurrent { self.bridge_ctl.build.rs } else { 0.0 }
    }

    /// Fingerprint of everything tab 7 depends on, except the sliders.
    fn bridge_ctl_key(&self) -> u64 {
        let table = self.bridge_extra_table().map(|t| crate::memo::table_key(&t));
        crate::memo::fingerprint(&(self.bridge_feed_key_all(), table, &self.bridge_ctl.build, self.ni_l_eff()))
    }

    /// Series loss resistance at a point, for the voltage-mode damping (H6): transformer and output inductor copper, main FET
    /// conduction and the synchronous rectifiers' channels, over the equivalent inductor's RMS current squared.
    pub(crate) fn bridge_r_s(&self, vin: f64, load: f64) -> f64 {
        let b = self.bridge_budget_at(vin, load);
        let named = |g: Group, n: &str| b.items.iter().filter(|i| i.group == g && i.name == n).map(|i| i.p).sum::<f64>();
        let sw = &self.bridge_sw.build;
        let s = self.bridge_fed();
        let r = bsw::evaluate(&s, sw, &b.point);
        let channels = if sw.rectifier.kind == Kind::Sync { r.n_rect as f64 * r.rect.fitted.conduction } else { 0.0 };
        let (_, pe, _) = bctl::equivalent(&s, self.ni_l_eff(), &b.point);
        let i2 = pe.inductor.rms.powi(2);
        let copper = named(Group::Transformer, "Copper") + named(Group::Inductor, "Copper");
        if i2 > 0.0 { (copper + named(Group::Switch, "Conduction") + channels) / i2 } else { 0.0 }
    }

    /// The series loss resistance at Vin min, full load (the suggestion's and the checks'), cached.
    pub(crate) fn bridge_r_s_design(&self) -> f64 {
        let s = self.bridge_built();
        self.memo.get("bridge_r_s_design", self.bridge_ctl_key(), || self.bridge_r_s(s.vin_min, 1.0))
    }

    /// The tab 7 suggestion for the design as it stands (the ideal stage as built), cached.
    fn bridge_ctl_suggestion(&self) -> nctl::Suggestion {
        self.memo.get("bridge_ctl_suggestion", self.bridge_ctl_key(), || {
            let caps = self.bridge_caps_models().output.parts;
            bctl::suggest(&self.bridge_built(), self.ni_l_eff(), &self.bridge_ctl.build, &caps, self.bridge_r_s_design())
        })
    }

    /// The controller's largest duty follows the stage until typed; the parts follow the suggestions while `follow` is on, once per
    /// change of the design (called every frame).
    pub(crate) fn sync_bridge_control(&mut self) {
        if !self.bridge_xf_ready() {
            return;
        }
        if !self.bridge_ctl.own_d_max {
            self.bridge_ctl.build.d_max = bctl::controller_d_max(self.spec.dmax);
        }
        if !self.bridge_ctl.own_mode {
            self.bridge_ctl.build.mode = bctl::starting_mode_for(&self.bridge_fed());
        }
        if !self.bridge_ctl.follow || !self.memo.changed("sync_bridge_control", self.bridge_ctl_key()) {
            return;
        }
        self.bridge_ctl_suggestion().apply(&mut self.bridge_ctl.build);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_bridge_control", self.bridge_ctl_key());
    }

    pub(crate) fn bridge_control_problems(&self) -> Vec<String> {
        if !self.bridge_xf_ready() {
            return Vec::new();
        }
        self.memo.get("bridge_control_problems", self.bridge_ctl_key(), || {
            let caps = self.bridge_caps_models().output.parts;
            let v = bctl::check(&self.bridge_fed(), self.ni_l_eff(), &self.bridge_ctl.build, &caps, self.bridge_r_s_design());
            v.iter().map(problem_text).collect()
        })
    }

    pub(crate) fn bridge_control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: control loop", self.topology.name()));
        if !self.bridge_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let s = self.bridge_fed();
        let l = self.ni_l_eff();
        let caps = self.bridge_caps_models().output.parts;
        let key = self.bridge_ctl_key();
        let r_s = self.memo.get("bridge_r_s_point", crate::memo::with_point(key, vin, load), || self.bridge_r_s(vin, load));
        let r_s_design = self.bridge_r_s_design();
        let sugg = self.bridge_ctl_suggestion();
        let corners: Vec<(f64, f64, bool, opd_core::control::Margins)> = self.memo.get("bridge_ctl_corners", key, || {
            [s.vin_min, s.vin_max]
                .iter()
                .flat_map(|&v| nctl::CHECK_LOADS.iter().map(move |&x| (v, x)))
                .map(|(v, x)| {
                    let (pl, _, mm) = bctl::analyse(&s, l, &self.bridge_ctl.build, &caps, r_s_design, v, x, nctl::CHECK_POINTS);
                    (v, x, pl.ccm, mm)
                })
                .collect()
        });
        let point = self.memo.get("bridge_ctl_point", crate::memo::with_point(key, vin, load), || bctl::analyse(&s, l, &self.bridge_ctl.build, &caps, r_s, vin, load, 600));
        let p = br::operate(&s, l, vin, load);
        let self_dmax = self.spec.dmax;
        let doubler = s.secondary == Secondary::CurrentDoubler;
        let c = &mut self.bridge_ctl;
        ui.horizontal_wrapped(|ui| {
            ui.label("Mode");
            for m in Mode::ALL {
                if ui.radio_value(&mut c.build.mode, m, m.name()).clicked() {
                    c.own_mode = true;
                }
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
        ui.small(
            "The controller sits on the primary; the output voltage reaches it through an isolated feedback (optocoupler, not modelled: \
             H7). Current mode senses the primary current in the bridge's common return: the reflected output inductor current plus the \
             magnetising current, whose ramp is natural slope compensation; it also balances the pulses' volt-seconds cycle by cycle.",
        );
        let (plant, pts, m) = point;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let b = &mut c.build;
            let mut edited = false;
            egui::Grid::new("bctl-in").num_columns(3).striped(true).show(ui, |ui| {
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
                if row(ui, "Max duty per switch (controller)", Some(bctl::controller_d_max(self_dmax)), &mut b.d_max, 100.0, "%") {
                    c.own_d_max = true;
                }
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
            if c.own_d_max && ui.small_button("Max duty: back to the stage's starting value").clicked() {
                c.own_d_max = false;
            }
            if c.own_mode && ui.small_button("Mode: back to the stage's starting mode").clicked() {
                c.own_mode = false;
            }
            let type3 = sugg.fz2.is_some();
            ui.small(format!(
                "Suggested from the ideal stage at full load, Vin {} V{}: crossover {} (a tenth of the output stage's frequency; no RHP \
                 zero, the output side is a buck); {}. R_C for unity loop gain at the crossover; standard values (E24 / E96 / E12). \
                 Starting values (reference 0.8 V, g_m 1 mS, ramp 1 V, current limit 0.2 V; max duty {:.0} % per switch, min on-time 100 \
                 ns, min off-time 200 ns) are guesses: enter your controller's (C11, C13, H5).",
                sugg.vin,
                if type3 { " (voltage mode: where its gain is highest, H5)" } else { "" },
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
                    format!("type II: zero {} on the stage pole, pole {} (lower of ESR zero and the sampling frequency/2)", eng(sugg.fz1, "Hz"), eng(sugg.fp2, "Hz"))
                },
                bctl::controller_d_max(self_dmax) * 100.0
            ));

            let ui = &mut cols[1];
            ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let b = &c.build;
            egui::Grid::new("bctl-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Regulated setpoint (divider)", format!("{} ({:+.2} % of {} V)", eng(b.setpoint(), "V"), 100.0 * (b.setpoint() / s.vout - 1.0), s.vout));
                r(ui, "Output inductor", if plant.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Power stage DC gain", crate::db_text(plant.at(1e-3).abs()));
                if plant.canonical() {
                    r(ui, "LC resonance (L, C)", eng(plant.f0(), "Hz"));
                    r(ui, "Series loss resistance", eng(r_s, "Ω"));
                } else {
                    r(ui, "Power stage pole", eng(plant.f_pole(), "Hz"));
                }
                r(ui, "Output capacitor ESR zero", eng(plant.f_esr(), "Hz"));
                if b.mode == Mode::PeakCurrent {
                    r(ui, "Magnetising ramp at the sense input", format!("{:.2} V/ms", b.rs * s.variant.vp_share() * vin / s.lm * 1e-3));
                    r(ui, "Slope factor m_c", format!("{:.2}", plant.mc));
                    r(ui, "Q at the sampling frequency/2", match (plant.ccm, plant.q_p()) {
                        (false, _) => "– (DCM)".into(),
                        (true, Some(q)) => format!("{q:.2}"),
                        (true, None) => "unstable (subharmonic)".into(),
                    });
                    r(ui, "Sense peak / limit", format!("{:.3} / {:.3} V", bctl::v_cs_peak(b, &p), b.v_cs_max));
                    r(ui, "Sense resistor loss", eng(bctl::sense_loss(b.rs, &p), "W"));
                }
                r(ui, "Duty per switch / controller max", format!("{:.1} % / {:.0} %", p.duty * 100.0, b.d_max * 100.0));
                r(ui, if s.variant == opd_core::bridge::Variant::PhaseShifted { "Power interval / freewheel" } else { "On-time / zero-voltage interval" }, format!("{} / {}", eng(p.t_on, "s"), eng(0.5 / s.fsw - p.t_on, "s")));
                r(ui, "Crossover", m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Phase margin", m.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Gain margin", m.gm.map_or("> sweep (phase stays above −180°)".into(), |g| format!("{g:.1} dB")));
            });
            ui.add_space(6.0);
            ui.strong("Checks (Vin min and max, full and 10 % load)");
            egui::Grid::new("bctl-corners").num_columns(6).striped(true).show(ui, |ui| {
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
        let link = egui::Id::unique("br-bode");
        let x = |f: f64| f.log10();
        let lines = |sel: fn(&BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
        let (c_loop, c_plant, c_comp) = (ui.visuals().text_color(), winding_colour(1), winding_colour(2));
        bode_frame("br-bode-gain", link, "Gain (dB)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_db)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_db)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_db)).color(c_comp).width(1.2));
            pl.hline(HLine::new("0 dB", 0.0).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        bode_frame("br-bode-phase", link, "Phase (°)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_deg)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_deg)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_deg)).color(c_comp).width(1.2));
            pl.hline(HLine::new("−180°", -180.0).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        ui.small(format!(
            "Model: the buck family's loop on the output side (the secondary voltage less the diode drops): voltage mode CCM by the \
             canonical averaged circuit with the real output bank; current mode and DCM as a current source, with the sampling double \
             pole at half the output stage's frequency in current mode CCM. Sense resistor referred to the output inductor current (R_s/n{}), \
             the magnetising ramp added to the slope (the operating point sees half of it: it starts at −I_m/2). Amplifier ideal apart from \
             g_m; phase without the −1 of the negative feedback (margin = 180° + phase). The phase-shifted bridge adds the duty lost to the commutation through Lk as a series resistance 4·Lk·f/n² (Lk·f/n² for the current doubler). Not modelled: the optocoupler, the amplifier's own \
             poles, the leakage inductance, the input filter (H1-H8 in the design note).",
            if doubler { ", R_s/(2n) for the doubler's two inductors as one buck with L/2 at twice the frequency" } else { "" }
        ));

        ui.separator();
        let problems = self.bridge_control_problems();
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
    use super::*;
    use crate::bridge_switching_tab::tests::app;
    use crate::{Status, Tab};
    use opd_core::topology::Topology;

    /// 36-60 V → 12 V / 20 A in every bridge and secondary with synchronous rectifiers, losses fed back: the suggestions settle with the
    /// losses; tab 7 is done in both modes and both amplifiers; the controller's largest duty follows the stage until typed; a low limit
    /// is flagged; the loop survives save and open; the sense resistor is in tab 6's budget.
    #[test]
    fn bridge_tab_7() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in [Secondary::CenterTap, Secondary::CurrentDoubler] {
                let mut app = app(t, sec);
                app.bridge_sw.build.rectifier.kind = Kind::Sync;
                app.thermal.rectifiers = vec![opd_core::budget::Path::free_air(10.0, 125.0)];
                app.thermal.fet = opd_core::budget::Path::free_air(10.0, 125.0);
                crate::bridge_losses_tab::tests::solved(&mut app, t);
                app.sync_bridge_control();
                assert_eq!(app.bridge_ctl.build.d_max, bctl::controller_d_max(app.spec.dmax), "{t:?}");
                assert_eq!(app.bridge_ctl.build.mode, Mode::PeakCurrent);
                app.bridge_ctl.own_mode = true;
                for mode in Mode::ALL {
                    for amp in Amp::ALL {
                        (app.bridge_ctl.build.mode, app.bridge_ctl.build.amp) = (mode, amp);
                        crate::bridge_losses_tab::tests::solved(&mut app, t);
                        app.sync_bridge_control();
                        let p = app.bridge_control_problems();
                        assert!(p.is_empty(), "{t:?}/{sec:?} {mode:?} {amp:?}: {p:?}");
                        assert_eq!(app.status(Tab::Control), Status::Done, "{t:?}");
                        let sense = app.bridge_budget_at(48.0, 1.0).group(Group::Sense);
                        assert_eq!(sense > 0.0, mode == Mode::PeakCurrent, "{t:?} {mode:?}");
                    }
                }
                app.bridge_ctl.build.d_max = 0.2;
                app.bridge_ctl.own_d_max = true;
                app.sync_bridge_control();
                let p = app.bridge_control_problems();
                assert!(p.iter().any(|x| x.contains("above the controller's largest 20 %")), "{t:?}: {p:?}");
                assert_eq!(app.status(Tab::Control), Status::Problems);
                let mut other = App::new(None);
                let notes = other.apply_project(app.to_project());
                assert!(notes.is_empty(), "{notes:?}");
                assert_eq!(other.bridge_ctl.build, app.bridge_ctl.build, "{t:?}");
                assert!(other.bridge_ctl.own_d_max && other.bridge_ctl.own_mode && other.bridge_ctl.follow == app.bridge_ctl.follow);
            }
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 7 for each bridge draws without a panic (headless), in both modes.
    #[test]
    fn tab_7_draws() {
        for t in [opd_core::topology::Topology::PushPull, opd_core::topology::Topology::HalfBridge, opd_core::topology::Topology::FullBridge] {
            for sec in opd_core::bridge::Secondary::ALL {
                let mut app = crate::bridge_switching_tab::tests::app(t, sec);
                for mode in opd_core::ni_control::Mode::ALL {
                    app.bridge_ctl.build.mode = mode;
                    let ctx = egui::Context::default();
                    for _ in 0..2 {
                        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                            egui::CentralPanel::default().show(ui, |ui| app.bridge_control_tab(ui));
                        });
                        out.textures_delta.clear();
                    }
                }
            }
        }
    }
}
