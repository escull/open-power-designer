// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7 for the forward family (slice 3): the buck family's loop on the output side, with the current sensed in the
//! main switch (the magnetising current as natural slope compensation) and the controller's largest duty
//! (`opd_core::fwd_control`, `design/forward_control.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::control::{BodePoint, GM_MIN, PM_MIN};
use opd_core::forward::{self as fw, Variant};
use opd_core::fwd_budget::Group;
use opd_core::fwd_control::{self as fctl, Problem};
use opd_core::fwd_switching as fsw;
use opd_core::ni_control::{self as nctl, Amp, Build, Mode};
use opd_core::rectifier::Kind;

use crate::control_tab::{bode_frame, row};
use crate::{eng, winding_colour, App};

/// Tab 7 state for the forward family: the loop parts, whether they follow the suggestions, whether the
/// controller's largest duty and the mode were chosen (else they follow the stage: G6, G9), and whether the
/// controller has a volt-second clamp of the duty (G10).
#[derive(Debug, Clone)]
pub struct FwdControl {
    pub build: Build,
    pub follow: bool,
    pub own_d_max: bool,
    pub own_mode: bool,
    pub vs_clamp: bool,
}

impl Default for FwdControl {
    fn default() -> Self {
        FwdControl { build: Build::new(5.0), follow: true, own_d_max: false, own_mode: false, vs_clamp: true }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Loop(x) => crate::ni_control_tab::problem_text(x),
        Problem::MaxDuty { vin, duty, limit } => format!(
            "Duty {:.1} % at Vin {vin} V, full load is above the controller's largest {:.0} %: a controller with a higher \
             limit, or a smaller turns ratio (tab 1 max duty)",
            duty * 100.0,
            limit * 100.0
        ),
        Problem::ClampCurrentMode => "Active clamp in peak current mode without the clamp's parts (tab 5): its dynamics reach the current loop \
             through the sensed magnetising current and cannot be checked (G9). Use voltage mode, or add the clamp capacitor."
            .into(),
        Problem::ClampInnerLoop { vin, load, pm, f } => format!(
            "Active clamp in current mode: the clamp's inner loop (Lm–C_clamp through the sensed magnetising current, G11) has \
             {pm:.0}° phase margin at {} (Vin {vin} V, {:.0} % load): it oscillates. Use voltage mode, or move the clamp \
             resonance well above the crossover (a smaller clamp capacitor, within its ripple limit); check in LTspice",
            eng(*f, "Hz"),
            load * 100.0
        ),
        Problem::ClampAtDutyLimit { vin, duty, v, limit, clamp_fet } => format!(
            "At Vin {vin} V a load step can drive the duty to {:.1} %: the clamp then charges to Vin·D/(1 − D) and the drain \
             (and clamp FET) reaches {} against the {} derated {} (G10): a lower controller max duty{}",
            duty * 100.0,
            eng(*v, "V"),
            if *clamp_fet { "clamp FET's" } else { "main FET's" },
            eng(*limit, "V"),
            ", or a volt-second clamp"
        ),
    }
}

impl App {
    /// The sense resistor the budget counts (current mode only).
    pub(crate) fn fwd_sense(&self) -> f64 {
        if self.fwd_ctl.build.mode == Mode::PeakCurrent { self.fwd_ctl.build.rs } else { 0.0 }
    }

    /// The active clamp's parts for the loop (G11): the tab 5 clamp bank, the tab 4 clamp FET, the tab 3 primary's
    /// copper and core-loss resistances at Vin min, full load; empty (no inner loop) for the other stages.
    pub(crate) fn fwd_clamp(&self) -> fctl::Clamp {
        if self.fwd_variant() != Variant::ActiveClamp {
            return fctl::Clamp::default();
        }
        let caps = self.fwd_caps_models();
        let n = |p: &opd_core::capacitors::CapPart| p.count.max(1) as f64;
        let c: f64 = caps.clamp.parts.iter().map(|p| p.c * n(p)).sum();
        let g: f64 = caps.clamp.parts.iter().map(|p| n(p) / p.esr.max(1e-6)).sum();
        let b = &self.fwd_sw.build;
        let (bank, emi_build) = (caps.input.parts.clone(), self.fwd_emi.build.clone());
        let z_in = nctl::ZSource::new(move |f| opd_core::ni_emi::z_bus(&bank, &emi_build, f));
        let mut cl = fctl::Clamp { c, r: b.clamp.fet.rds_on * b.clamp.rds_hot_factor + if g > 0.0 { 1.0 / g } else { 0.0 }, r_pri: 0.0, r_core: None, z_in: Some(z_in) };
        if let Some((xb, b_rem)) = self.fwd_transformer() {
            let s = self.fwd_fed();
            let p = fw::operate(&s, self.ni_l_eff(), s.vin_min, 1.0);
            let r = opd_core::fwd_transformer::evaluate(xb, &s, &p, b_rem);
            cl.r_pri = r.windings.first().map_or(0.0, |w| w.rac);
            let v_r = if p.t_reset > 0.0 { s.vin_min * p.t_on / p.t_reset } else { 0.0 };
            let v2 = (s.vin_min * s.vin_min * p.t_on + v_r * v_r * p.t_reset) * s.fsw;
            cl.r_core = (r.p_core > 1e-9 && v2 > 0.0).then(|| v2 / r.p_core);
        }
        cl
    }

    /// Fingerprint of everything tab 7 depends on, except the sliders.
    fn fwd_ctl_key(&self) -> u64 {
        let table = self.fwd_extra_table().map(|t| crate::memo::table_key(&t));
        crate::memo::fingerprint(&(self.fwd_feed_key_all(), table, &self.fwd_ctl.build, self.fwd_ctl.vs_clamp, &self.fwd_emi.build, self.ni_l_eff()))
    }

    /// Series loss resistance at a point, for the voltage-mode damping (C5, G5): transformer and output inductor
    /// copper, main FET conduction and the synchronous rectifiers' channels, over the output inductor's RMS current
    /// squared.
    pub(crate) fn fwd_r_s(&self, vin: f64, load: f64) -> f64 {
        let b = self.fwd_budget_at(vin, load);
        let named = |g: Group, n: &str| b.items.iter().filter(|i| i.group == g && i.name == n).map(|i| i.p).sum::<f64>();
        let sw = &self.fwd_sw.build;
        let r = fsw::evaluate(&self.fwd_fed(), sw, &b.point);
        let sync = |k: Kind, c: f64| if k == Kind::Sync { c } else { 0.0 };
        let channels = sync(sw.rectifier.kind, r.rect.fitted.conduction) + sync(sw.freewheel.kind, r.free.fitted.conduction);
        let i2 = b.point.out.inductor.rms.powi(2);
        let copper = named(Group::Transformer, "Copper") + named(Group::Inductor, "Copper");
        if i2 > 0.0 { (copper + named(Group::Switch, "Conduction") + channels) / i2 } else { 0.0 }
    }

    /// The series loss resistance at Vin min, full load (the suggestion's and the checks'), cached.
    pub(crate) fn fwd_r_s_design(&self) -> f64 {
        let s = self.fwd_built();
        self.memo.get("fwd_r_s_design", self.fwd_ctl_key(), || self.fwd_r_s(s.vin_min, 1.0))
    }

    /// The tab 7 suggestion for the design as it stands (the ideal stage as built, C8), cached.
    fn fwd_ctl_suggestion(&self) -> nctl::Suggestion {
        self.memo.get("fwd_ctl_suggestion", self.fwd_ctl_key(), || {
            let caps = self.fwd_caps_models().output.parts;
            fctl::suggest(&self.fwd_built(), self.ni_l_eff(), &self.fwd_ctl.build, &caps, self.fwd_r_s_design(), &self.fwd_clamp())
        })
    }

    /// The controller's largest duty follows the stage until typed; the parts follow the suggestions while `follow`
    /// is on, once per change of the design (called every frame).
    pub(crate) fn sync_fwd_control(&mut self) {
        if !self.fwd_xf_ready() {
            return;
        }
        if !self.fwd_ctl.own_d_max {
            self.fwd_ctl.build.d_max = fctl::controller_d_max(self.fwd_variant(), self.spec.dmax);
        }
        if !self.fwd_ctl.own_mode {
            self.fwd_ctl.build.mode = fctl::starting_mode(self.fwd_variant());
        }
        if !self.fwd_ctl.follow || !self.memo.changed("sync_fwd_control", self.fwd_ctl_key()) {
            return;
        }
        self.fwd_ctl_suggestion().apply(&mut self.fwd_ctl.build);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_fwd_control", self.fwd_ctl_key());
    }

    pub(crate) fn fwd_control_problems(&self) -> Vec<String> {
        if !self.fwd_xf_ready() {
            return Vec::new();
        }
        self.memo.get("fwd_control_problems", self.fwd_ctl_key(), || {
            let caps = self.fwd_caps_models().output.parts;
            let s = self.fwd_fed();
            let b = &self.fwd_sw.build;
            let mut v = fctl::check(&s, self.ni_l_eff(), &self.fwd_ctl.build, &caps, self.fwd_r_s_design(), &self.fwd_clamp());
            v.extend(fctl::clamp_problems(&s, &self.fwd_ctl.build, self.fwd_ctl.vs_clamp, b.fet.vds_max * b.derating, b.clamp.fet.vds_max * b.reset_derating));
            v.iter().map(problem_text).collect()
        })
    }

    pub(crate) fn fwd_control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: control loop", self.topology.name()));
        if !self.fwd_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let s = self.fwd_fed();
        let l = self.ni_l_eff();
        let caps = self.fwd_caps_models().output.parts;
        let key = self.fwd_ctl_key();
        let r_s = self.memo.get("fwd_r_s_point", crate::memo::with_point(key, vin, load), || self.fwd_r_s(vin, load));
        let r_s_design = self.fwd_r_s_design();
        let sugg = self.fwd_ctl_suggestion();
        let cl = self.fwd_clamp();
        let corners: Vec<(f64, f64, bool, opd_core::control::Margins)> = self.memo.get("fwd_ctl_corners", key, || {
            [s.vin_min, s.vin_max]
                .iter()
                .flat_map(|&v| nctl::CHECK_LOADS.iter().map(move |&x| (v, x)))
                .map(|(v, x)| {
                    let (pl, _, mm) = fctl::analyse(&s, l, &self.fwd_ctl.build, &caps, r_s_design, &cl, v, x, nctl::CHECK_POINTS);
                    (v, x, pl.ccm, mm)
                })
                .collect()
        });
        let point = self.memo.get("fwd_ctl_point", crate::memo::with_point(key, vin, load), || fctl::analyse(&s, l, &self.fwd_ctl.build, &caps, r_s, &cl, vin, load, 600));
        let p = fw::operate(&s, l, vin, load);
        let variant = s.variant;
        let self_dmax = self.spec.dmax;
        let c = &mut self.fwd_ctl;
        ui.horizontal_wrapped(|ui| {
            ui.label("Mode");
            for m in Mode::ALL {
                if ui.radio_value(&mut c.build.mode, m, m.name()).clicked() {
                    c.own_mode = true;
                }
            }
            if variant == Variant::ActiveClamp {
                ui.separator();
                ui.checkbox(&mut c.vs_clamp, "Volt-second clamp (D·Vin ≤ max duty·Vin min)")
                    .on_hover_text("The controller limits the duty in proportion to 1/Vin (most active-clamp controllers): a load step then cannot charge the clamp far above its working voltage (G10).");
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
            "The controller sits on the primary; the output voltage reaches it through an isolated feedback (optocoupler, \
             not modelled: G8). Current mode senses the main switch's current: the reflected output inductor current plus \
             the magnetising current, whose ramp is natural slope compensation.",
        );
        let (plant, pts, m) = point;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let b = &mut c.build;
            let mut edited = false;
            egui::Grid::new("fctl-in").num_columns(3).striped(true).show(ui, |ui| {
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
                if row(ui, "Max duty (controller)", Some(fctl::controller_d_max(variant, self_dmax)), &mut b.d_max, 100.0, "%") {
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
                "Suggested from the ideal stage at full load, Vin {} V{}: crossover {} (fsw/10; no RHP zero, the output side is \
                 a buck); {}. R_C for unity loop gain at the crossover; standard values (E24 / E96 / E12). Starting values \
                 (reference 0.8 V, g_m 1 mS, ramp 1 V, current limit 0.2 V; max duty {:.0} % for this stage, min on-time \
                 100 ns, min off-time 200 ns) are guesses: enter your controller's (C11, C13, G6).",
                sugg.vin,
                if type3 { " (voltage mode: where its gain is highest, G7)" } else { "" },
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
                    format!("type II: zero {} on the stage pole, pole {} (lower of ESR zero and fsw/2)", eng(sugg.fz1, "Hz"), eng(sugg.fp2, "Hz"))
                },
                fctl::controller_d_max(variant, self_dmax) * 100.0
            ));
            if variant == Variant::ActiveClamp && c.build.mode == nctl::Mode::PeakCurrent && sugg.fc < 0.99 * self.spec.fsw / 10.0 {
                ui.colored_label(
                    crate::derating_ui::AMBER,
                    format!(
                        "⚠ Crossover lowered to {} (from fsw/10 = {}): with the clamp's Lm–C resonance in the loop (G9, G11) a faster current-mode loop fails the phase and gain margins; this is the fastest that passes them at every corner, so the compensator values are extreme. Voltage mode crosses at fsw/10 with a safe margin.",
                        eng(sugg.fc, "Hz"),
                        eng(self.spec.fsw / 10.0, "Hz")
                    ),
                );
            }

            let ui = &mut cols[1];
            ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let b = &c.build;
            egui::Grid::new("fctl-res").num_columns(2).striped(true).show(ui, |ui| {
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
                if variant == Variant::ActiveClamp && cl.c > 0.0 {
                    r(ui, "Clamp resonance (1 − D)/(2π√(Lm·C))", eng(fctl::clamp_resonance(&s, &cl, p.duty), "Hz"));
                    if b.mode == Mode::PeakCurrent {
                        r(ui, "Clamp inner loop (G11)", fctl::inner_pm(&plant, s.fsw, 400).map_or("no crossover (stable)".into(), |(f, pm)| format!("{} crossover, {pm:.0}° margin", eng(f, "Hz"))));
                    }
                }
                if b.mode == Mode::PeakCurrent {
                    r(ui, "Magnetising ramp at the sense input", format!("{:.2} V/ms", b.rs * vin / s.lm * 1e-3));
                    r(ui, "Slope factor m_c", format!("{:.2}", plant.mc));
                    r(ui, "Q at fsw/2", match (plant.ccm, plant.q_p()) {
                        (false, _) => "– (DCM)".into(),
                        (true, Some(q)) => format!("{q:.2}"),
                        (true, None) => "unstable (subharmonic)".into(),
                    });
                    r(ui, "Sense peak / limit", format!("{:.3} / {:.3} V", fctl::v_cs_peak(b, &p), b.v_cs_max));
                    r(ui, "Sense resistor loss", eng(fctl::sense_loss(b.rs, &p), "W"));
                }
                r(ui, "Duty / controller max", format!("{:.1} % / {:.0} %", p.duty * 100.0, b.d_max * 100.0));
                r(ui, "On-time / off-time (switch)", format!("{} / {}", eng(p.t_on, "s"), eng(1.0 / s.fsw - p.t_on, "s")));
                r(ui, "Crossover", m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Phase margin", m.pm.map_or("–".into(), |p| format!("{p:.0}°")));
                r(ui, "Gain margin", m.gm.map_or("> sweep (phase stays above −180°)".into(), |g| format!("{g:.1} dB")));
            });
            ui.add_space(6.0);
            ui.strong("Checks (Vin min and max, full and 10 % load)");
            egui::Grid::new("fctl-corners").num_columns(6).striped(true).show(ui, |ui| {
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
        let link = egui::Id::unique("fwd-bode");
        let x = |f: f64| f.log10();
        let lines = |sel: fn(&BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
        let (c_loop, c_plant, c_comp) = (ui.visuals().text_color(), winding_colour(1), winding_colour(2));
        bode_frame("fwd-bode-gain", link, "Gain (dB)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_db)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_db)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_db)).color(c_comp).width(1.2));
            pl.hline(HLine::new("0 dB", 0.0).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        bode_frame("fwd-bode-phase", link, "Phase (°)").show(ui, |pl| {
            pl.line(Line::new("Loop", lines(|b| b.loop_deg)).color(c_loop).width(2.0));
            pl.line(Line::new("Power stage", lines(|b| b.plant_deg)).color(c_plant).width(1.2));
            pl.line(Line::new("Compensator", lines(|b| b.comp_deg)).color(c_comp).width(1.2));
            pl.hline(HLine::new("−180°", -180.0).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                pl.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        ui.small(format!(
            "Model: the buck family's loop on the output side (Vin/n − Vf): voltage mode CCM by the canonical averaged \
             circuit with the real output bank; current mode and DCM as a current source, with the sampling double pole \
             at fsw/2 in current mode CCM. Sense resistor referred to the output inductor current (R_s/n), the magnetising \
             ramp added to the slope{}. Amplifier ideal apart from g_m; phase without the −1 of the negative feedback \
             (margin = 180° + phase). Not modelled: the optocoupler, the amplifier's own poles, the leakage inductance, the \
             input filter (C1-C13, G1-G8 in the design note), except for the active clamp in voltage mode, where the \
             clamp's resonance couples through the filter's output impedance into the bus (G13).",
            if variant == Variant::ActiveClamp { " (its operating point sees half the ramp: it starts at −I_m/2)" } else { "" }
        ));

        ui.separator();
        let problems = self.fwd_control_problems();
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
    use crate::fwd_switching_tab::tests::app;
    use crate::{Status, Tab};
    use opd_core::topology::Topology;

    /// 36-75 V → 12 V / 4 A in each forward stage, losses fed back: the suggestions settle with the losses; tab 7 is
    /// done in both modes and both amplifiers; the controller's largest duty follows the stage until typed; a low limit
    /// is flagged; the loop survives save and open; the sense resistor is in tab 6's budget.
    #[test]
    fn forward_tab_7() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = app(t);
            crate::fwd_losses_tab::tests::solved(&mut app, t);
            let d_max = fctl::controller_d_max(app.fwd_variant(), app.spec.dmax);
            assert_eq!(app.fwd_ctl.build.d_max, d_max, "{t:?}");
            assert_eq!(app.fwd_ctl.build.mode, fctl::starting_mode(app.fwd_variant()), "{t:?}");
            let clamp = t == Topology::ForwardActiveClamp;
            app.fwd_ctl.own_mode = true;
            for mode in Mode::ALL {
                for amp in Amp::ALL {
                    (app.fwd_ctl.build.mode, app.fwd_ctl.build.amp) = (mode, amp);
                    crate::fwd_losses_tab::tests::solved(&mut app, t);
                    let p = app.fwd_control_problems();
                    // G11: the starting active clamp in current mode (68 nF clamp, resonance near the crossover) is
                    // unstable with the clamp's inner loop at a crossover of fsw/10, as the LTspice check showed; the
                    // suggestion now lowers the crossover until the full-load margins pass (light-load DCM margins may
                    // still be flagged).
                    if clamp && mode == Mode::PeakCurrent {
                        assert!(!p.iter().any(|x| x.starts_with("Phase margin -") || x.starts_with("Gain margin -") || x.contains("inner loop")), "{t:?} {amp:?}: {p:?}");
                        assert!(app.fwd_ctl_suggestion().fc < app.spec.fsw / 10.0, "{t:?} {amp:?}: crossover lowered");
                        continue;
                    }
                    assert!(p.is_empty(), "{t:?} {mode:?} {amp:?}: {p:?}");
                    assert_eq!(app.status(Tab::Control), Status::Done, "{t:?}");
                    let sense = app.fwd_budget_at(48.0, 1.0).group(Group::Sense);
                    assert_eq!(sense > 0.0, mode == Mode::PeakCurrent, "{t:?} {mode:?}");
                }
            }
            app.fwd_ctl.build.d_max = 0.3;
            app.fwd_ctl.own_d_max = true;
            app.sync_fwd_control();
            let p = app.fwd_control_problems();
            assert!(p.iter().any(|x| x.contains("above the controller's largest 30 %")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Control), Status::Problems);
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.fwd_ctl.build, app.fwd_ctl.build, "{t:?}");
            assert!(other.fwd_ctl.own_d_max && other.fwd_ctl.own_mode && other.fwd_ctl.follow == app.fwd_ctl.follow && other.fwd_ctl.vs_clamp);
            // G10: without the volt-second clamp a 90 % limit lets the active clamp's drain far above its FETs' ratings.
            if clamp {
                app.fwd_ctl.build.d_max = 0.9;
                app.fwd_ctl.vs_clamp = false;
                let p = app.fwd_control_problems();
                assert!(p.iter().any(|x| x.contains("clamp FET's derated")) && p.iter().any(|x| x.contains("main FET's derated")), "{p:?}");
                assert!(p.iter().all(|x| !x.contains("load step") || x.starts_with("At Vin 75 V")), "{p:?}");
                // The volt-second clamp protects the top of the range; Vin min keeps the full limit.
                app.fwd_ctl.vs_clamp = true;
                let p = app.fwd_control_problems();
                assert!(p.iter().any(|x| x.starts_with("At Vin 36 V a load step")) && !p.iter().any(|x| x.starts_with("At Vin 75 V")), "{p:?}");
            }
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 7 for each forward stage draws without a panic (headless), in both modes.
    #[test]
    fn tab_7_draws() {
        for t in [opd_core::topology::Topology::ForwardSingle, opd_core::topology::Topology::ForwardTwoSwitch, opd_core::topology::Topology::ForwardActiveClamp] {
            let mut app = crate::fwd_switching_tab::tests::app(t);
            for mode in opd_core::ni_control::Mode::ALL {
                app.fwd_ctl.build.mode = mode;
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| app.fwd_control_tab(ui));
                    });
                    out.textures_delta.clear();
                }
            }
        }
    }
}
