// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 2 for the forward family (slice 3): the turns ratio, magnetising inductance, output inductance and (single-
//! switch) reset winding ratio, suggested or chosen; the corners; the operating point with every part's current and
//! voltage, and the waveforms (`opd_core::forward`, `design/forward_stage.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::flyback::Current;
use opd_core::forward::{self as fw, Point, Variant};

use opd_core::topology::Family;

use crate::help::Help;
use crate::stage_ni_tab::rate;
use crate::{eng, plot_frame, winding_colour, App};

/// The forward design the user owns.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FwdDesign {
    /// Turns ratio N1/N2.
    pub n: f64,
    /// Magnetising inductance (H) and the magnetising current it is suggested for (share of Iout/n).
    pub lm: f64,
    pub k_m: f64,
    /// Output inductance (H).
    pub l: f64,
    /// Reset winding N3/N1 (single-switch).
    pub n_reset: f64,
    /// n, Lm and L follow the suggestions.
    pub follow: bool,
}

impl Default for FwdDesign {
    fn default() -> Self {
        FwdDesign { n: 1.0, lm: 200e-6, k_m: 0.1, l: 20e-6, n_reset: 1.0, follow: true }
    }
}

/// The suggestions for the design as it stands (Lm and L for the turns ratio in use).
#[derive(Debug, Clone, Copy)]
pub(crate) struct FwdSuggestion {
    pub n: f64,
    pub lm: f64,
    pub l: f64,
}

impl App {
    pub(crate) fn fwd_variant(&self) -> Variant {
        self.topology.forward_variant().unwrap_or_default()
    }

    /// The requirements and the tab 2 design as a forward spec (the main output), without fed-back losses.
    pub(crate) fn fwd_spec(&self) -> fw::Spec {
        let o = &self.spec.outputs[self.spec.main.min(self.spec.outputs.len().saturating_sub(1))];
        fw::Spec {
            variant: self.fwd_variant(),
            vin_min: self.spec.vin_min,
            vin_max: self.spec.vin_max,
            vout: o.vout.abs(),
            iout: o.iout.abs(),
            fsw: self.spec.fsw,
            vf: o.vf,
            ripple: self.spec.ripple,
            n: self.fwd.n,
            lm: self.fwd.lm,
            n_reset: if self.fwd_variant() == Variant::SingleSwitch { self.fwd.n_reset } else { 1.0 },
            extra: None,
        }
    }

    /// The tab 2 design with the transformer's turns ratios and Lm as built (tab 3), when it has the windings the
    /// variant needs.
    pub(crate) fn fwd_built(&self) -> fw::Spec {
        let s = self.fwd_spec();
        match &self.fwd_xf {
            Some(x) if self.fwd_xf_ready() && x.fits(s.variant) => opd_core::fwd_transformer::as_built(&s, &x.build),
            _ => s,
        }
    }

    /// The inductance the output inductor is designed for: tab 2's (the forward family's output inductor, or the buck
    /// family's power inductor).
    pub(crate) fn out_l(&self) -> f64 {
        match self.topology.family() {
            Family::Forward => self.fwd.l,
            Family::Bridge => self.bridge.l,
            _ => self.ni.l,
        }
    }

    /// Set that inductance (an off-the-shelf part's) and stop tab 2 following its suggestions.
    pub(crate) fn set_out_l(&mut self, l: f64) {
        if self.topology.family() == Family::Forward {
            (self.fwd.l, self.fwd.follow) = (l, false);
        } else if self.topology.family() == Family::Bridge {
            (self.bridge.l, self.bridge.follow) = (l, false);
        } else {
            (self.ni.l, self.ni.follow) = (l, false);
        }
    }

    /// The inductor stage's input at the converter's input `vin`: Vin/n − Vf for the forward family (ratio as built).
    pub(crate) fn out_vin(&self, vin: f64) -> f64 {
        if self.topology.family() == Family::Bridge {
            return self.bridge_built().unit_vin(vin);
        }
        if self.topology.family() != Family::Forward {
            return vin;
        }
        let s = self.fwd_built();
        vin / s.n - s.vf
    }

    /// The converter's input for the inductor stage's input `v` (the corners map back exactly).
    pub(crate) fn real_vin(&self, v: f64) -> f64 {
        if self.topology.family() == Family::Bridge {
            let s = self.bridge_built();
            let o = s.unit_spec();
            return if v == o.vin_min {
                s.vin_min
            } else if v == o.vin_max {
                s.vin_max
            } else {
                s.vin_for_unit(v)
            };
        }
        if self.topology.family() != Family::Forward {
            return v;
        }
        let s = self.fwd_built();
        let o = s.output_stage();
        if v == o.vin_min {
            s.vin_min
        } else if v == o.vin_max {
            s.vin_max
        } else {
            (v + s.vf) * s.n
        }
    }

    /// A problem text of the inductor checks with the corners' "Vin … V" in the converter's input voltage (the
    /// checks run on the forward family's output side, whose input is Vin/n − Vf).
    pub(crate) fn real_vin_text(&self, t: String) -> String {
        if self.topology.family() == Family::Bridge {
            let s = self.bridge_built();
            let o = s.unit_spec();
            return t.replace(&format!("Vin {} V", o.vin_min), &format!("Vin {} V", s.vin_min)).replace(&format!("Vin {} V", o.vin_max), &format!("Vin {} V", s.vin_max));
        }
        if self.topology.family() != Family::Forward {
            return t;
        }
        let s = self.fwd_built();
        let o = s.output_stage();
        t.replace(&format!("Vin {} V", o.vin_min), &format!("Vin {} V", s.vin_min)).replace(&format!("Vin {} V", o.vin_max), &format!("Vin {} V", s.vin_max))
    }

    /// The turns ratio for the tab 1 max duty at Vin min; Lm for the magnetising-current target and L for the ripple
    /// target, both with the turns ratio `n`.
    /// With the losses fed back (tab 6), the turns ratio leaves room for what the stage carries at Vin min, full load:
    /// on the output side it acts as a larger rectifier drop, v_x = P_x/Iout (E10).
    pub(crate) fn fwd_suggestion_for(&self, n: f64) -> FwdSuggestion {
        let mut s = self.fwd_spec();
        let v_x = self.fwd_extra_table().map_or(0.0, |t| t.at(s.vin_min, 1.0) / s.iout.max(1e-12));
        let n_s = fw::suggest_n(&fw::Spec { vf: s.vf + v_x, ..s.clone() }, self.spec.dmax);
        s.n = n;
        FwdSuggestion { n: n_s, lm: fw::suggest_lm(&s, self.fwd.k_m), l: fw::suggest_l(&s) }
    }

    /// Follow the suggestions while `follow` is on (called every frame).
    pub(crate) fn sync_fwd(&mut self) {
        if !(self.fwd.follow && self.requirements_ok()) {
            return;
        }
        let mut n = self.fwd_suggestion_for(self.fwd.n).n;
        if !(n.is_finite() && n > 0.0) {
            return;
        }
        // A deadband, so the suggestion and the fed-back losses (which follow the ratio) settle instead of re-solving
        // each other for ever.
        if self.fwd.n > 0.0 && (n / self.fwd.n - 1.0).abs() < 1e-4 {
            n = self.fwd.n;
        }
        let g = self.fwd_suggestion_for(n);
        if g.lm.is_finite() && g.lm > 0.0 && g.l.is_finite() && g.l > 0.0 {
            (self.fwd.n, self.fwd.lm, self.fwd.l) = (n, g.lm, g.l);
        }
    }

    /// Problems of the forward stage at the corners (Vin min / max, full load).
    pub(crate) fn fwd_problems(&self) -> Vec<String> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let s = self.fwd_spec_fed();
        let mut v = Vec::new();
        if !(s.n > 0.0 && s.lm > 0.0 && self.fwd.l > 0.0 && s.n_reset > 0.0) {
            v.push("Turns ratio, inductances and reset ratio must be above zero".into());
            return v;
        }
        for vin in [s.vin_min, s.vin_max] {
            let p = fw::operate(&s, self.fwd.l, vin, 1.0);
            // Duty 0: a secondary that cannot reach the output gives no pulse at all.
            if !(p.duty.is_finite() && p.duty > 0.0 && p.duty < 1.0) {
                v.push(format!(
                    "At Vin {vin} V the secondary (Vin/n − Vf = {}) cannot reach the output: a smaller turns ratio",
                    eng(vin / s.n - s.vf, "V")
                ));
                continue;
            }
            if !p.reset_ok {
                v.push(format!(
                    "The core does not reset at Vin {vin} V: duty {:.1} % leaves too little time (reset limit {:.1} %): a smaller turns ratio{}",
                    p.duty * 100.0,
                    s.reset_duty_max(vin) * 100.0,
                    if s.variant == Variant::SingleSwitch { " or fewer reset turns" } else { "" }
                ));
            }
        }
        let p = fw::operate(&s, self.fwd.l, s.vin_min, 1.0);
        // 0.1 % slack: the suggestion follows the fed-back losses within its deadband.
        if p.duty.is_finite() && p.duty > self.spec.dmax * (1.0 + 1e-3) {
            v.push(format!("Duty {:.1} % at Vin min, full load is above the tab 1 max duty {:.0} %", p.duty * 100.0, self.spec.dmax * 100.0));
        }
        v
    }

    pub(crate) fn fwd_stage_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} power stage", self.topology.name()));
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let variant = self.fwd_variant();
        let g = self.fwd_suggestion_for(self.fwd.n);
        {
            let s = self.fwd_spec_fed();
            let p = fw::operate(&s, self.fwd.l, self.vin, self.load);
            ui.columns(2, |cols| {
                fwd_schematic(&mut cols[0], variant, &s, &p, self.fwd.l);
                let ui = &mut cols[1];
                ui.strong("Requirements");
                let o = &self.spec.outputs[self.spec.main];
                ui.label(format!(
                    "{}–{} V in, {} out at {}, {} switching. Rectifier and freewheeling diode drop {} (tab 1 Vf).",
                    s.vin_min,
                    s.vin_max,
                    eng(s.vout, "V"),
                    eng(s.iout, "A"),
                    eng(s.fsw, "Hz"),
                    eng(s.vf, "V")
                ));
                ui.small(format!("Output {} (the main output of tab 1). Max duty for the turns ratio: {:.0} % (tab 1).", o.name, self.spec.dmax * 100.0));
                ui.add_space(4.0);
                ui.small(match variant {
                    Variant::SingleSwitch => "One switch; the reset winding N3 and its diode return the magnetising energy to the input while the switch is off.",
                    Variant::TwoSwitch => "Two switches (high and low side) turn on and off together; two diodes return the magnetising current to the input. Each switch blocks only Vin.",
                    Variant::ActiveClamp => "One main switch; the clamp switch and capacitor hold the reset voltage Vin·D/(1 − D) for the whole off-time, so the duty may exceed 50 %.",
                });
            });
            ui.separator();
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Transformer and output inductor");
            let d = &mut self.fwd;
            let mut edited = false;
            egui::Grid::new("fwd-design").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested");
                ui.strong("Used");
                ui.end_row();
                let row = |ui: &mut egui::Ui, label: &str, hint: &str, sugg: Option<f64>, value: &mut f64, scale: f64, unit: &str| {
                    ui.label(label).help(hint);
                    match sugg {
                        Some(x) => ui.monospace(format!("{} {unit}", trim(x * scale))),
                        None => ui.label(""),
                    };
                    let mut shown = *value * scale;
                    if ui.add(crate::typed(&mut shown).suffix(format!(" {unit}")).range(1e-6..=1e9).max_decimals(4)).help(hint).changed() {
                        *value = shown / scale;
                        true
                    } else {
                        false
                    }
                };
                edited |= row(ui, "Turns ratio N1/N2", "Primary over secondary turns. Suggested for the tab 1 max duty at Vin min: n = D_max·Vin_min/(Vout + Vf).", Some(g.n), &mut d.n, 1.0, "");
                ui.end_row();
                edited |= row(ui, "Magnetising inductance Lm", "Primary inductance of the ungapped transformer (tab 3 gives it from the core). Suggested for the magnetising-current target below: Lm = n²·(Vout + Vf)/(k_m·Iout·f).", Some(g.lm), &mut d.lm, 1e6, "µH");
                ui.end_row();
                row(ui, "Magnetising current target", "Peak magnetising current as a share of the reflected load current Iout/n (sets the suggested Lm; more Lm: more turns or a larger core).", None, &mut d.k_m, 100.0, "%");
                ui.end_row();
                edited |= row(ui, "Output inductance L", "Suggested for the tab 1 ripple target at Vin max (the buck rule at the secondary, V' = Vin/n − Vf).", Some(g.l), &mut d.l, 1e6, "µH");
                ui.end_row();
                if variant == Variant::SingleSwitch {
                    row(ui, "Reset winding N3/N1", "Reset turns over primary turns. 1 (the usual bifilar 1:1): the switch blocks about 2·Vin, the duty must stay below about 50 %. Fewer reset turns: shorter reset, more duty allowed, more switch voltage.", None, &mut d.n_reset, 1.0, "");
                    ui.end_row();
                }
            });
            if edited {
                d.follow = false;
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.follow, "Follow the suggestions");
                if ui.button("Use the suggestions").clicked() {
                    d.follow = true;
                }
            });
            // The corners run on the stage with the fed-back losses, like the checks and the operating point below, so
            // this table shows the duty the checks judge (the ideal stage ran a different duty for the same Vin).
            let s = self.fwd_spec_fed();
            let dmax = self.spec.dmax;
            ui.add_space(6.0);
            egui::Grid::new("fwd-corners").num_columns(7).striped(true).show(ui, |ui| {
                for h in ["Vin", "Mode", "Duty", "Reset", "Switch V", "Switch I peak", "I_m"] {
                    ui.strong(h);
                }
                ui.end_row();
                for vin in [s.vin_min, s.vin_max] {
                    let p = fw::operate(&s, self.fwd.l, vin, 1.0);
                    ui.label(format!("{vin} V"));
                    ui.label(if p.out.ccm { "CCM" } else { "DCM" });
                    let duty = format!("{:.1} %", p.duty * 100.0);
                    if p.duty > dmax * (1.0 + 1e-3) {
                        ui.colored_label(egui::Color32::RED, duty).on_hover_text("Above the tab 1 max duty");
                    } else {
                        ui.monospace(duty);
                    }
                    let reset = match variant {
                        Variant::ActiveClamp => format!("V_c {}", eng(p.v_clamp, "V")),
                        _ => format!("{:.0} % of T", (p.t_on + p.t_reset) * s.fsw * 100.0),
                    };
                    if p.reset_ok { ui.monospace(reset) } else { ui.colored_label(egui::Color32::RED, reset) };
                    ui.monospace(eng(p.v_switch, "V"));
                    ui.monospace(eng(p.switch.max, "A"));
                    ui.monospace(eng(p.i_mag, "A"));
                    ui.end_row();
                }
            });
            for m in self.fwd_problems().into_iter().filter(|m| m.starts_with("Duty ")) {
                ui.colored_label(egui::Color32::RED, format!("⚠ {m}"));
            }
            ui.small("Reset: on-time plus reset time as a share of the period (must stay below 100 %); the active clamp's clamp capacitor voltage.");

        });

        ui.separator();
        ui.heading("Operating point (design target)").help("The values chosen on this tab, the target design. The tabs after this one use the parts as built (whole turns, the gap, the real core), so their currents can differ a little.");
        self.op_sliders(ui);
        let s = self.fwd_spec_fed();
        let p = fw::operate(&s, self.fwd.l, self.vin, self.load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            parts_table(ui, &p, variant);
            let ui = &mut cols[1];
            egui::Grid::new("fwd-summary").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Mode (output inductor)", if p.out.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Duty", format!("{:.2} %", p.duty * 100.0));
                r(ui, "On / freewheel / zero time", format!("{} / {} / {}", eng(p.t_on, "s"), eng(p.out.t_off, "s"), eng(p.out.t_zero, "s")));
                r(ui, if variant == Variant::ActiveClamp { "Clamp time" } else { "Reset time" }, format!("{}{}", eng(p.t_reset, "s"), if p.reset_ok { "" } else { " (does not fit the period)" }));
                r(ui, "Secondary while on, less Vf (V')", eng(p.vin / s.n - s.vf, "V"));
                r(ui, "Magnetising current (peak to peak)", eng(p.i_mag, "A"));
                if variant == Variant::ActiveClamp {
                    r(ui, "Clamp capacitor voltage", eng(p.v_clamp, "V"));
                }
                r(ui, "Output power", eng(p.p_out, "W"));
                r(ui, "Diode drop losses (rectifier / freewheel / reset)", format!("{} / {} / {}", eng(p.p_rectifier, "W"), eng(p.p_freewheel, "W"), eng(p.p_reset, "W")));
                r(ui, "Input power / current", format!("{} / {}", eng(p.p_in, "W"), eng(p.i_source, "A")));
            });
            ui.small("Ideal apart from the diode drops (design/forward_stage.md F2); no leakage inductance (F5): the real switch sees a spike above the voltages shown.");
        });
        waveforms(ui, &p, s.fsw, s.n, variant);
        ui.separator();
        let problems = self.fwd_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// The power-stage drawing with each part's rating at the operating point on its label and in the hover text.
fn fwd_schematic(ui: &mut egui::Ui, variant: Variant, s: &fw::Spec, p: &Point, l: f64) {
    use crate::schematic::{FwdKind, FwdPart as P};
    let kind = match variant {
        Variant::SingleSwitch => FwdKind::Single,
        Variant::TwoSwitch => FwdKind::Two,
        Variant::ActiveClamp => FwdKind::Clamp,
    };
    let two = variant == Variant::TwoSwitch;
    let label = |part: P| match part {
        P::Source => format!("Vin\n{}", rate(p.vin, "V")),
        P::InputCap => format!("C_in\n{} rms", rate(p.i_cin_rms, "A")),
        P::Switch => format!("Q1\n{}\n{} pk", rate(p.v_switch, "V"), rate(p.switch.max, "A")),
        P::Switch2 if two => format!("Q2\n{}\n{} pk", rate(p.v_switch, "V"), rate(p.switch.max, "A")),
        P::Switch2 => format!("Q2 clamp\n{}\n{} pk", rate(p.v_reset, "V"), rate(p.reset.max, "A")),
        P::Transformer => format!("T1\nn = {:.2}", s.n),
        P::Reset if two => format!("D3\n{}\n{} pk", rate(p.v_reset, "V"), rate(p.reset.max, "A")),
        P::Reset2 => format!("D4\n{}\n{} pk", rate(p.v_reset, "V"), rate(p.reset.max, "A")),
        P::Reset => format!("D3 (N3)\n{}\n{} pk", rate(p.v_reset, "V"), rate(p.reset.max, "A")),
        P::ClampCap => format!("Cc  {}", rate(p.v_clamp, "V")),
        P::Rectifier => format!("D1\n{}\n{} pk", rate(p.v_rectifier, "V"), rate(p.out.switch.max, "A")),
        P::Freewheel => format!("D2\n{}\n{} pk", rate(p.v_freewheel, "V"), rate(p.out.rectifier.max, "A")),
        P::Inductor => format!("L {}\n{} pk\n{} rms", rate(l, "H"), rate(p.out.inductor.max, "A"), rate(p.out.inductor.rms, "A")),
        P::OutputCap => format!("C_out\n{} rms", rate(p.out.i_cout_rms, "A")),
        P::Output => format!("Vout\n{}\n{}", rate(s.vout, "V"), rate(s.iout * p.load, "A")),
    };
    let info = |part: P| match part {
        P::Source => format!("Source: Vin {}, delivers {} on average ({}) at {:.0} % load.", eng(p.vin, "V"), eng(p.i_source, "A"), eng(p.p_in, "W"), p.load * 100.0),
        P::InputCap => format!("C_in: RMS ripple current {} at Vin {}.", eng(p.i_cin_rms, "A"), eng(p.vin, "V")),
        P::Switch => format!(
            "{}: blocks {} when off; current {} peak, {} RMS, {} average; duty {:.1} %{}.",
            if two { "Q1 (high side; Q2 switches with it, same ratings)" } else { "Q1" },
            eng(p.v_switch, "V"),
            eng(p.switch.max, "A"),
            eng(p.switch.rms, "A"),
            eng(p.switch.avg, "A"),
            p.duty * 100.0,
            if two { "" } else { "; the leakage spike is not modelled (spec F5)" }
        ),
        P::Switch2 if two => format!("Q2 (low side, switches with Q1): blocks {} when off; current {} peak, {} RMS.", eng(p.v_switch, "V"), eng(p.switch.max, "A"), eng(p.switch.rms, "A")),
        P::Switch2 => format!(
            "Q2 clamp switch: blocks {} when off; current {} peak, {} RMS; on while the main switch is off.",
            eng(p.v_reset, "V"),
            eng(p.reset.max, "A"),
            eng(p.reset.rms, "A")
        ),
        P::Transformer => format!(
            "T1: turns ratio N1/N2 = {}; magnetising inductance {} (current {} p-p); primary {} peak, {} RMS. Designed on tab 3.{}",
            trim(s.n),
            eng(s.lm, "H"),
            eng(p.i_mag, "A"),
            eng(p.primary.max, "A"),
            eng(p.primary.rms, "A"),
            if variant == Variant::SingleSwitch { format!(" Reset winding N3/N1 = {}.", trim(s.n_reset)) } else { String::new() }
        ),
        P::Reset if two => format!("D3: from the 0 V rail to Q1's source; returns the magnetising current to the input; {} reverse, {} peak.", eng(p.v_reset, "V"), eng(p.reset.max, "A")),
        P::Reset2 => format!("D4: from Q2's drain to the input rail; returns the magnetising current to the input; {} reverse, {} peak.", eng(p.v_reset, "V"), eng(p.reset.max, "A")),
        P::Reset => format!(
            "D3 with the reset winding N3: returns the magnetising energy to the input during the reset time ({}); {} reverse, {} peak; drop loss {}.",
            eng(p.t_reset, "s"),
            eng(p.v_reset, "V"),
            eng(p.reset.max, "A"),
            eng(p.p_reset, "W")
        ),
        P::ClampCap => format!("Cc: holds {} (Vin·D/(1 − D)) while the main switch is off, so the core resets symmetrically.", eng(p.v_clamp, "V")),
        P::Rectifier => format!(
            "D1 (rectifier): {} reverse; current {} peak, {} RMS, {} average; drop loss {}.",
            eng(p.v_rectifier, "V"),
            eng(p.out.switch.max, "A"),
            eng(p.out.switch.rms, "A"),
            eng(p.out.switch.avg, "A"),
            eng(p.p_rectifier, "W")
        ),
        P::Freewheel => format!(
            "D2 (freewheeling): {} reverse; current {} peak, {} RMS, {} average; drop loss {}.",
            eng(p.v_freewheel, "V"),
            eng(p.out.rectifier.max, "A"),
            eng(p.out.rectifier.rms, "A"),
            eng(p.out.rectifier.avg, "A"),
            eng(p.p_freewheel, "W")
        ),
        P::Inductor => format!(
            "L = {}: current {} to {} ({} average, {} RMS), {}.",
            eng(l, "H"),
            eng(p.out.inductor.min, "A"),
            eng(p.out.inductor.max, "A"),
            eng(p.out.inductor.avg, "A"),
            eng(p.out.inductor.rms, "A"),
            if p.out.ccm { "continuous (CCM)" } else { "discontinuous (DCM)" }
        ),
        P::OutputCap => format!("C_out: RMS ripple current {}.", eng(p.out.i_cout_rms, "A")),
        P::Output => format!("Output: {} at {} ({}).", eng(s.vout, "V"), eng(s.iout * p.load, "A"), eng(p.p_out, "W")),
    };
    crate::schematic::forward(ui, kind, label, info);
}

/// A number without trailing zeros (4 significant decimals at most).
fn trim(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

fn reset_name(v: Variant) -> &'static str {
    match v {
        Variant::SingleSwitch => "Reset diode",
        Variant::TwoSwitch => "Reset diodes (each)",
        Variant::ActiveClamp => "Clamp switch",
    }
}

/// Current and voltage of every part at the operating point.
fn parts_table(ui: &mut egui::Ui, p: &Point, v: Variant) {
    egui::Grid::new("fwd-parts").num_columns(6).striped(true).show(ui, |ui| {
        for h in ["Part", "I min", "I max", "I avg", "I rms", "Voltage"] {
            ui.strong(h);
        }
        ui.end_row();
        let row = |ui: &mut egui::Ui, name: &str, c: Option<&Current>, rms: f64, volts: String| {
            ui.label(name);
            match c {
                Some(c) => {
                    ui.monospace(eng(c.min, "A"));
                    ui.monospace(eng(c.max, "A"));
                    ui.monospace(eng(c.avg, "A"));
                }
                None => {
                    for _ in 0..3 {
                        ui.label("");
                    }
                }
            }
            ui.monospace(eng(rms, "A"));
            ui.monospace(volts);
            ui.end_row();
        };
        let switch = if v == Variant::TwoSwitch { "Switches (each)" } else { "Main switch" };
        row(ui, switch, Some(&p.switch), p.switch.rms, format!("{} off-state", eng(p.v_switch, "V")));
        row(ui, "Primary winding", Some(&p.primary), p.primary.rms, String::new());
        let rv = if v == Variant::ActiveClamp { "off-state" } else { "reverse" };
        row(ui, reset_name(v), Some(&p.reset), p.reset.rms, format!("{} {rv}", eng(p.v_reset, "V")));
        row(ui, "Rectifier diode (secondary)", Some(&p.out.switch), p.out.switch.rms, format!("{} reverse", eng(p.v_rectifier, "V")));
        row(ui, "Freewheeling diode", Some(&p.out.rectifier), p.out.rectifier.rms, format!("{} reverse", eng(p.v_freewheel, "V")));
        row(ui, "Output inductor", Some(&p.out.inductor), p.out.inductor.rms, String::new());
        row(ui, "Input capacitor", None, p.i_cin_rms, eng(p.vin, "V"));
        row(ui, "Output capacitor", None, p.out.i_cout_rms, String::new());
    });
}

/// Main switch, reset / clamp and output inductor currents over two periods.
fn waveforms(ui: &mut egui::Ui, p: &Point, fsw: f64, n: f64, v: Variant) {
    let t = 1.0 / fsw;
    let (lo, hi) = if p.out.ccm { (p.out.inductor.min, p.out.inductor.max) } else { (0.0, p.out.inductor.max) };
    let clamp = v == Variant::ActiveClamp;
    let (m0, m1) = if clamp { (-p.i_mag / 2.0, p.i_mag / 2.0) } else { (0.0, p.i_mag) };
    let (mut il, mut isw, mut ir) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..2 {
        let t0 = k as f64 * t;
        let (a, b, c) = (t0, t0 + p.t_on, t0 + p.t_on + p.out.t_off);
        il.extend([[a, lo], [b, hi], [c, lo], [t0 + t, lo]]);
        isw.extend([[a, 0.0], [a, lo / n + m0], [b, hi / n + m1], [b, 0.0], [t0 + t, 0.0]]);
        if clamp {
            ir.extend([[a, 0.0], [b, 0.0], [b, p.i_mag / 2.0], [t0 + t, -p.i_mag / 2.0], [t0 + t, 0.0]]);
        } else {
            ir.extend([[a, 0.0], [b, 0.0], [b, p.reset.max], [b + p.t_reset, 0.0], [t0 + t, 0.0]]);
        }
    }
    let us = |w: Vec<[f64; 2]>| w.into_iter().map(|q| [q[0] * 1e6, q[1]]).collect::<Vec<_>>();
    ui.strong("Currents over two periods");
    plot_frame("fwd-waves", egui::Id::unique("fwd-waves-link"), 200.0, "t (µs)", "I (A)").show(ui, |pl| {
        pl.line(Line::new("Output inductor", us(il)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("Main switch", us(isw)).color(winding_colour(1)).width(1.4).allow_band(false));
        pl.line(Line::new(reset_name(v), us(ir)).color(winding_colour(2)).width(1.4).allow_band(false).style(LineStyle::dashed_loose()));
        pl.vline(VLine::new("t_on", p.t_on * 1e6).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    });
}

#[cfg(test)]
mod tests {
    use crate::{App, Status, Tab};
    use opd_core::topology::Topology;

    /// A 36-75 V → 12 V / 4 A design in each forward stage: the suggestions are followed, tab 2 has no problems, the
    /// later tabs are not started; a turns ratio too large for the reset is reported (not for the active clamp).
    #[test]
    fn forward_tab_2() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = App::new(None);
            app.topology = t;
            app.spec.vin_min = 36.0;
            app.spec.vin_max = 75.0;
            app.spec.fsw = 200e3;
            app.spec.ripple = 0.3;
            app.spec.dmax = t.forward_variant().unwrap().default_dmax();
            app.spec.outputs.truncate(1);
            app.spec.outputs[0].vout = 12.0;
            app.spec.outputs[0].iout = 4.0;
            app.spec.outputs[0].vf = 0.5;
            app.spec.main = 0;
            app.sync_fwd();
            assert!((app.fwd.n - app.spec.dmax * 36.0 / 12.5).abs() < 1e-12, "{t:?}: n {}", app.fwd.n);
            assert!(app.fwd_problems().is_empty(), "{t:?}: {:?}", app.fwd_problems());
            assert_eq!(app.status(Tab::PowerStage), Status::Done, "{t:?}");
            assert_eq!(app.status(Tab::Magnetics), Status::NotStarted);
            assert!(app.requirement_warnings().is_empty(), "{t:?}: {:?}", app.requirement_warnings());
            // A turns ratio for 60 % duty (active clamp: 75 %, above its 65 %): the 1:1 reset and the two-switch reset
            // cannot finish; the duty is above the tab 1 maximum.
            app.fwd.follow = false;
            app.fwd.n = if t == Topology::ForwardActiveClamp { 0.75 } else { 0.6 } * 36.0 / 12.5;
            let p = app.fwd_problems();
            if t == Topology::ForwardActiveClamp {
                assert!(p.iter().all(|x| !x.contains("does not reset")), "{p:?}");
            } else {
                assert!(p.iter().any(|x| x.contains("does not reset")), "{t:?}: {p:?}");
            }
            assert!(p.iter().any(|x| x.contains("above the tab 1 max duty")), "{t:?}: {p:?}");
        }
    }
}
