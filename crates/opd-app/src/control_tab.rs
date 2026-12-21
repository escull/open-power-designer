// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 7: the control loop (opd-core::control): current sense and slope compensation, the feedback (TL431 +
//! optocoupler, or the controller's error amplifier fed from a take-over winding or on the secondary side) with
//! suggestions, the Bode plots at the operating point and the margins at Vin min / max, full and 10 % load.

use eframe::egui;

use crate::help::Help;
use egui_plot::{GridMark, HLine, Line, LineStyle, VLine};
use opd_core::capacitors::CapPart;
use opd_core::control::{self as ctl, Build, Problem, Suggestion};
use opd_core::flyback::{Design, Spec};
use opd_core::settle::Settle;

use crate::{eng, plot_frame_auto, winding_colour, App};

/// What the control suggestion depends on besides the fed-back losses: the ideal stage, the user's own loop
/// inputs (the suggested parts zeroed) and the output banks.
type SettleKey = (Spec, Design, Build, Vec<Vec<CapPart>>);

/// Tab 7 state: the loop parts, whether they follow the suggestions, and the guard for that.
pub struct Control {
    pub build: Build,
    /// The suggested parts track the suggestions; editing one switches this off.
    pub follow: bool,
    settle: Settle<SettleKey, Suggestion>,
}

impl Control {
    pub fn new(v_main: f64) -> Self {
        Control { build: Build::new(v_main), follow: true, settle: Settle::default() }
    }
}

pub fn problem_text(p: &Problem) -> String {
    let at = |vin: &f64, load: &f64| format!("Vin {vin} V, {:.0} % load", load * 100.0);
    match p {
        Problem::NoCrossover { vin, load } => format!("No crossover found at {} (loop gain below 1 everywhere)", at(vin, load)),
        Problem::PhaseMargin { vin, load, pm } => format!("Phase margin {}° at {} (at least {:.0}°)", opd_core::ni_control::pm_text(*pm), at(vin, load), ctl::PM_MIN),
        Problem::GainMargin { vin, load, gm } => format!("Gain margin {gm:.1} dB at {} (at least {:.0} dB)", at(vin, load), ctl::GM_MIN),
        Problem::Subharmonic { vin, load } => {
            format!("Subharmonic oscillation at {}: more slope compensation (Mc·(1 − D) must exceed 0.5)", at(vin, load))
        }
        Problem::CurrentLimit { vin, v_cs, limit } => format!(
            "Current-sense peak {v_cs:.2} V reaches the {limit:.2} V limit at Vin {vin} V, full load: smaller Rs"
        ),
        Problem::LedHeadroom { r_d, r_d_max } if *r_d_max <= 0.0 => format!(
            "No headroom for the optocoupler LED (R_D {}): raise the LED supply or use the fast lane",
            eng(*r_d, "Ω")
        ),
        Problem::LedHeadroom { r_d, r_d_max } => format!(
            "R_D {} above {}: the optocoupler cannot pull COMP through its range",
            eng(*r_d, "Ω"),
            eng(*r_d_max, "Ω")
        ),
        Problem::Setpoint { v, target } => format!(
            "The divider regulates the main output to {} instead of {} ({:+.1} %): change R_FBT / R_FBB",
            eng(*v, "V"),
            eng(*target, "V"),
            100.0 * (v / target - 1.0)
        ),
    }
}

/// One input row: label, suggested value (if any) and the value used.
pub(crate) fn row(ui: &mut egui::Ui, label: &str, sugg: Option<f64>, value: &mut f64, scale: f64, unit: &str) -> bool {
    let hint = crate::help::field(label).unwrap_or("");
    ui.label(label).help(hint);
    match sugg {
        Some(s) => ui.monospace(format!("{} {unit}", trim(s * scale))),
        None => ui.label(""),
    };
    let mut shown = *value * scale;
    let changed = ui
        .add(crate::typed(&mut shown).suffix(format!(" {unit}")).range(0.0..=f64::MAX).max_decimals(4))
        .help(hint)
        .changed();
    if changed {
        *value = shown / scale;
    }
    ui.end_row();
    changed
}

/// Up to four significant figures without trailing zeros.
fn trim(x: f64) -> String {
    let s = format!("{:.*}", (3 - x.abs().max(1e-12).log10().floor() as i32).clamp(0, 6) as usize, x);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// Plot frame with a log-frequency axis (x = log10 f, decades labelled).
pub(crate) fn bode_frame(id: &str, link: egui::Id, y_label: &str) -> egui_plot::Plot<'static> {
    plot_frame_auto(id, link, 190.0, "f (Hz)", y_label)
        .x_grid_spacer(|input| {
            let (a, b) = input.bounds;
            let mut marks = Vec::new();
            for d in (a.floor() as i32)..=(b.ceil() as i32) {
                marks.push(GridMark { value: d as f64, step_size: 1.0 });
                for k in 2..10 {
                    marks.push(GridMark { value: d as f64 + (k as f64).log10(), step_size: 0.1 });
                }
            }
            marks
        })
        .x_axis_formatter(|mark, _| if (mark.value - mark.value.round()).abs() < 1e-6 { decade(mark.value.round() as i32) } else { String::new() })
        .legend(egui_plot::Legend::default().position(egui_plot::Corner::LeftBottom))
}

/// "10 Hz", "1 kHz", "100 kHz" for the decade 10^d.
fn decade(d: i32) -> String {
    let (k, unit) = match d {
        i32::MIN..=2 => (d, "Hz"),
        3..=5 => (d - 3, "kHz"),
        _ => (d - 6, "MHz"),
    };
    if k < 0 { format!("{} {unit}", 10f64.powi(k)) } else { format!("{} {unit}", 10i64.pow(k as u32)) }
}

impl App {
    /// While following, apply the suggestions (made on the stage with the fed-back losses, through the guard).
    /// Called every frame, before the losses are solved again.
    pub(crate) fn sync_control(&mut self) {
        if !self.ctl.follow || !self.requirements_ok() {
            return;
        }
        let (spec, design) = self.stage();
        let banks = &self.caps.outputs;
        let g = ctl::suggest(&spec, &design, &self.ctl.build, banks);
        let mut ideal = spec.clone();
        ideal.extra = None;
        let mut inputs = self.ctl.build.clone();
        Suggestion { rs: 0.0, se: 0.0, r_fbb: 0.0, r_fbt: 0.0, r_d: 0.0, r_comp: 0.0, c_comp: 0.0, c_hf: 0.0, fc: 0.0, f_zero: 0.0, f_pole: 0.0 }
            .apply(&mut inputs);
        // On a cycle keep the smallest sense resistor (most current-limit headroom).
        let g = self.ctl.settle.pick((ideal, design, inputs, banks.clone()), g, Suggestion::same_parts, |a, b| b.rs.total_cmp(&a.rs));
        g.apply(&mut self.ctl.build);
    }

    pub(crate) fn control_problems(&self) -> Vec<Problem> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let (spec, design) = self.stage();
        ctl::check(&spec, &design, &self.ctl.build, &self.caps.outputs)
    }

    pub(crate) fn control_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Control loop: peak current mode");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (spec, design) = self.stage();
        let v_main = spec.outputs[spec.main].vout;
        let banks = self.caps.outputs.clone();
        let sugg = ctl::suggest(&spec, &design, &self.ctl.build, &banks);
        let (plant, pts, m) = ctl::analyse(&spec, &design, &self.ctl.build, &banks, vin, load, 500);
        let op = opd_core::flyback::operate(&spec, &design, vin, load);

        ui.add_space(4.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let c = &mut self.ctl;
            ui.horizontal(|ui| {
                ui.checkbox(&mut c.follow, "Follow suggestions")
                    .help("Rs, slope, R_FBT, R_D and the network track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    c.follow = true;
                }
            });
            let b = &mut c.build;
            let mut edited = false;
            ui.horizontal(|ui| {
                ui.label("Feedback").help(
                    "Optocoupler: TL431 on the secondary pulls COMP through an optocoupler. Take-over winding: the main (regulated) \
                     output is a winding on the primary 0 V (it also supplies the controller once running); its divider goes straight \
                     into the controller's error amplifier, and the other outputs follow by their turns. Secondary-side controller: the \
                     same divider and amplifier on the secondary, the gate drive crosses the barrier. The main output (tab 1) is the \
                     regulated one.",
                );
                egui::ComboBox::from_id_salt("ctl-mode").selected_text(b.mode.name()).show_ui(ui, |ui| {
                    for m in ctl::Mode::ALL {
                        if ui.selectable_label(b.mode == m, m.name()).clicked() && b.mode != m {
                            b.mode = m;
                            b.v_ref = m.v_ref();
                        }
                    }
                });
            });
            if b.mode == ctl::Mode::TakeOver {
                ui.small(format!(
                    "Regulated: {} (tab 1 main output), on the primary 0 V. Isolated outputs are not regulated directly.",
                    spec.outputs[spec.main].name
                ));
            }
            let opto = b.mode == ctl::Mode::Opto;
            egui::Grid::new("ctl").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("Current sense");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                edited |= row(ui, "Sense resistor Rs", Some(sugg.rs), &mut b.rs, 1.0, "Ω");
                row(ui, "COMP / sense gain", None, &mut b.a_cs, 1.0, "×");
                row(ui, "Sense limit", None, &mut b.v_cs_max, 1.0, "V");
                edited |= row(ui, "Slope comp. Se (at sense pin)", Some(sugg.se), &mut b.se, 1e-6, "V/µs");
                if opto {
                    ui.strong("Optocoupler");
                    ui.end_row();
                    row(ui, "CTR", None, &mut b.ctr, 100.0, "%");
                    row(ui, "Optocoupler pole", None, &mut b.f_opto, 1e-3, "kHz");
                    row(ui, "Pull-up at COMP", None, &mut b.r_pull, 1e-3, "kΩ");
                    row(ui, "COMP range", None, &mut b.v_comp, 1.0, "V");
                    ui.strong("TL431 and network");
                } else {
                    ui.strong("Error amplifier and network");
                }
                ui.end_row();
                row(ui, if opto { "V_ref (TL431)" } else { "V_ref (error amplifier)" }, None, &mut b.v_ref, 1.0, "V");
                edited |= row(ui, "R_FBB", Some(sugg.r_fbb), &mut b.r_fbb, 1e-3, "kΩ");
                edited |= row(ui, "R_FBT", Some(sugg.r_fbt), &mut b.r_fbt, 1e-3, "kΩ");
                if opto {
                    ui.label("LED supply");
                    ui.label("");
                    ui.checkbox(&mut b.fast_lane, "from Vout (fast lane)")
                        .help("LED resistor from the output: adds a path around the TL431 (gain CTR·R_pull/R_D). Off: from a zener-clamped supply");
                    ui.end_row();
                    if !b.fast_lane {
                        row(ui, "Clamped LED supply", None, &mut b.v_led_supply, 1.0, "V");
                    }
                    row(ui, "LED V_F", None, &mut b.v_led, 1.0, "V");
                    edited |= row(ui, "R_D (LED)", Some(sugg.r_d), &mut b.r_d, 1e-3, "kΩ");
                }
                edited |= row(ui, "R_COMP", Some(sugg.r_comp), &mut b.r_comp, 1e-3, "kΩ");
                edited |= row(ui, "C_COMP", Some(sugg.c_comp), &mut b.c_comp, 1e9, "nF");
                edited |= row(ui, "C_HF", Some(sugg.c_hf), &mut b.c_hf, 1e12, "pF");
            });
            if edited {
                c.follow = false;
            }
            ui.small(format!(
                "Designed at Vin {} V, full load: crossover {} (lowest of RHPZ/5, fsw/10 and, with an optocoupler, its pole/2), zero {} on the \
                 power stage pole, pole {} (lower of ESR zero and RHPZ). Slope for Q = 1; Rs for 80 % of the sense limit. \
                 Standard values (E24 / E96 / E12). Starting values are guesses: enter your controller's and optocoupler's \
                 (error amplifier reference: 2.5 V typical of 384x-type controllers, GUESS).",
                spec.vin_min,
                eng(sugg.fc, "Hz"),
                eng(sugg.f_zero, "Hz"),
                eng(sugg.f_pole, "Hz")
            ));

            let ui = &mut cols[1];
            ui.label(format!("At Vin {vin} V, {:.0} % load", load * 100.0));
            let b = &self.ctl.build;
            egui::Grid::new("ctl-res").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Regulated setpoint (divider)", format!("{} ({:+.2} % of {} V)", eng(b.setpoint(), "V"), 100.0 * (b.setpoint() / v_main - 1.0), v_main));
                r(ui, "Conduction", if plant.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Power stage DC gain", crate::db_text(plant.dc_gain()));
                r(ui, "Power stage pole", eng(plant.f_pole(), "Hz"));
                r(ui, "Output capacitor ESR zero", eng(plant.f_esr(), "Hz"));
                r(ui, "RHP zero", plant.f_rhpz.map_or("- (DCM)".into(), |f| eng(f, "Hz")));
                r(ui, "Slope factor Mc", format!("{:.2}", plant.mc));
                r(ui, "Q at fsw/2", match (plant.ccm, plant.q_p()) {
                    (false, _) => "- (DCM)".into(),
                    (true, Some(q)) => format!("{q:.2}"),
                    (true, None) => "unstable (subharmonic)".into(),
                });
                r(ui, "Crossover", m.fc.map_or("none".into(), |f| eng(f, "Hz")));
                r(ui, "Phase margin", m.pm.map_or("-".into(), |p| format!("{p:.0}°")));
                r(ui, "Gain margin", m.gm.map_or("> sweep (phase stays above −180°)".into(), |g| format!("{g:.1} dB")));
                r(ui, "Sense peak / limit", format!("{:.3} / {:.2} V", ctl::v_cs_peak(b, &op), b.v_cs_max));
                r(ui, "Sense resistor loss", eng(ctl::sense_loss(b.rs, &op), "W"));
                if b.mode == ctl::Mode::Opto {
                    r(ui, "R_D limit (LED headroom)", eng(b.r_d_max(v_main), "Ω"));
                }
            });
            ui.add_space(6.0);
            ui.strong("Checks (Vin min and max, full and 10 % load)");
            egui::Grid::new("ctl-corners").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Vin", "Load", "Mode", "Crossover", "Phase margin", "Gain margin"] {
                    ui.strong(h);
                }
                ui.end_row();
                for v in [spec.vin_min, spec.vin_max] {
                    for l in ctl::CHECK_LOADS {
                        let (p, _, mm) = ctl::analyse(&spec, &design, b, &banks, v, l, ctl::CHECK_POINTS);
                        ui.label(format!("{v} V"));
                        ui.label(format!("{:.0} %", l * 100.0));
                        ui.label(if p.ccm { "CCM" } else { "DCM" });
                        ui.monospace(mm.fc.map_or("none".into(), |f| eng(f, "Hz")));
                        let pm = mm.pm.map_or("-".into(), |p| format!("{p:.0}°"));
                        if mm.pm.is_some_and(|p| p < ctl::PM_MIN) { ui.colored_label(egui::Color32::RED, pm) } else { ui.monospace(pm) };
                        let gm = mm.gm.map_or("-".into(), |g| format!("{g:.1} dB"));
                        if mm.gm.is_some_and(|g| g < ctl::GM_MIN) { ui.colored_label(egui::Color32::RED, gm) } else { ui.monospace(gm) };
                        ui.end_row();
                    }
                }
            });
        });

        ui.separator();
        ui.strong(format!("Loop gain at Vin {vin} V, {:.0} % load", load * 100.0));
        let link = egui::Id::unique("bode");
        let x = |f: f64| f.log10();
        let lines = |sel: fn(&ctl::BodePoint) -> f64| pts.iter().map(|p| [x(p.f), sel(p)]).collect::<Vec<[f64; 2]>>();
        let (c_loop, c_plant, c_comp) = (ui.visuals().text_color(), winding_colour(1), winding_colour(2));
        bode_frame("bode-gain", link, "Gain (dB)").show(ui, |p| {
            p.line(Line::new("Loop", lines(|b| b.loop_db)).color(c_loop).width(2.0));
            p.line(Line::new("Power stage", lines(|b| b.plant_db)).color(c_plant).width(1.2));
            p.line(Line::new("Compensator", lines(|b| b.comp_db)).color(c_comp).width(1.2));
            p.hline(HLine::new("0 dB", 0.0).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                p.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        bode_frame("bode-phase", link, "Phase (°)").show(ui, |p| {
            p.line(Line::new("Loop", lines(|b| b.loop_deg)).color(c_loop).width(2.0));
            p.line(Line::new("Power stage", lines(|b| b.plant_deg)).color(c_plant).width(1.2));
            p.line(Line::new("Compensator", lines(|b| b.comp_deg)).color(c_comp).width(1.2));
            p.hline(HLine::new("−180°", -180.0).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
            if let Some(fc) = m.fc {
                p.vline(VLine::new("Crossover", x(fc)).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            }
        });
        ui.small(
            "Model: power stage as a current source (gain and output conductance from the averaged steady state), RHP zero and \
             the sampling double pole at fsw/2 in CCM (Ridley), all outputs referred to the main one; TL431 or error amplifier \
             gain taken as ideal; phase without the −1 of the negative feedback (margin = 180° + phase). Not modelled: the RHP \
             zero and the high pole in DCM, the amplifier's own pole, the input filter, cross-regulation of the other outputs.",
        );

        ui.separator();
        let problems = self.control_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full and 10 % load)");
        }
        for p in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", problem_text(p)));
        }
    }
}
