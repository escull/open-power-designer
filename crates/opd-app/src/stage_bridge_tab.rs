// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 2 for the bridge family (slice 5): the secondary type, turns ratio, magnetising inductance, output inductance and the
//! bridge's own parameters (dead time, leakage, flux balance, blocking capacitors), suggested or chosen; the corners; the
//! operating point with every part's current and voltage, and the waveforms (`opd_core::bridge`, `design/bridge_stage.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::bridge::{self as br, Point, Secondary, Variant};
use opd_core::flyback::Current;

use crate::help::Help;
use crate::stage_ni_tab::rate;
use crate::{eng, plot_frame, winding_colour, App};

/// The bridge design the user owns.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BridgeDesign {
    pub secondary: Secondary,
    /// Turns ratio N1/N2 (N2: one half of a centre-tapped secondary, else the whole secondary).
    pub n: f64,
    /// Magnetising inductance (H) and the magnetising current it is suggested for (share of the reflected pulse current).
    pub lm: f64,
    pub k_m: f64,
    /// Output inductance (H; each inductor of a current doubler).
    pub l: f64,
    /// Dead time (s), leakage inductance (H), switch-node capacitance (F), body-diode drop (V).
    pub dead_time: f64,
    pub l_leak: f64,
    pub c_node: f64,
    pub v_body: f64,
    /// Pulse-width mismatch (share of the pulse), primary loop resistance (Ω), full-bridge blocking capacitor (F), each
    /// half-bridge capacitor (F).
    pub vs_mismatch: f64,
    pub r_loop: f64,
    pub c_block: Option<f64>,
    pub c_split: f64,
    /// Phase-shifted bridge: the load (share of full load) down to which the lagging leg should keep zero-voltage switching; sets the suggested Lk.
    pub zvs_load: f64,
    /// n, Lm and L follow the suggestions.
    pub follow: bool,
}

impl Default for BridgeDesign {
    fn default() -> Self {
        let s = br::Spec::starter(Variant::PushPull, Secondary::CenterTap);
        BridgeDesign {
            secondary: Secondary::CenterTap,
            n: 1.0,
            lm: 500e-6,
            k_m: 0.1,
            l: 10e-6,
            dead_time: s.dead_time,
            l_leak: s.l_leak,
            c_node: s.c_node,
            v_body: s.v_body,
            vs_mismatch: s.vs_mismatch,
            r_loop: s.r_loop,
            c_block: None,
            c_split: s.c_split,
            zvs_load: 0.4,
            follow: true,
        }
    }
}

/// The suggestions for the design as it stands (Lm and L for the turns ratio in use).
#[derive(Debug, Clone, Copy)]
pub(crate) struct BridgeSuggestion {
    pub n: f64,
    pub lm: f64,
    pub l: f64,
    /// Phase-shifted bridge only: the series inductance that gives the lagging leg its zero-voltage energy down to `zvs_load`.
    pub lk: Option<f64>,
}

/// Margin on the energy the lagging leg needs (the suggested Lk): 30 % covers the Coss tolerance and the slow dead-time transition.
const LK_MARGIN: f64 = 1.3;

/// Duty-loss budget of the suggested Lk (share of the half period at Vin min, full load): 10 % keeps the turns ratio and the primary current sensible.
const DUTY_LOSS_MAX: f64 = 0.10;

impl App {
    pub(crate) fn bridge_variant(&self) -> Variant {
        self.topology.bridge_variant().unwrap_or_default()
    }

    /// Phase-shifted bridge with synchronous rectifiers (tab 4): the loop the circulating current decays through in the freewheel, primary referred: the two bridge FETs in series plus
    /// n² times the rectifier path (one device for a centre tap or full-bridge rectifier, both for the current doubler), at their hot R_DS(on).
    pub(crate) fn bridge_r_fw(&self) -> Option<f64> {
        let b = &self.bridge_sw.build;
        if self.bridge_variant() != Variant::PhaseShifted || b.rectifier.kind != opd_core::rectifier::Kind::Sync {
            return None;
        }
        let r_sr = b.rectifier.sync.fet.rds_on * b.rectifier.sync.rds_hot_factor;
        let k = if self.bridge.secondary == Secondary::CurrentDoubler { 2.0 } else { 1.0 };
        Some(2.0 * b.fet.rds_on * b.rds_hot_factor + k * self.bridge.n * self.bridge.n * r_sr)
    }

    /// The requirements and the tab 2 design as a bridge spec (the main output), without fed-back losses.
    pub(crate) fn bridge_spec(&self) -> br::Spec {
        let o = &self.spec.outputs[self.spec.main.min(self.spec.outputs.len().saturating_sub(1))];
        let d = &self.bridge;
        // Peak current mode balances the push-pull's two pulses cycle by cycle, so no DC bias builds up from a pulse
        // mismatch (B11 said "would remove it in the real push-pull; not modelled": the walk-through of 2026-11-10 found
        // the default design, in current mode, flagged for a bias its own controller removes). Voltage mode keeps it.
        let balanced = self.bridge_variant() == Variant::PushPull && self.bridge_ctl.build.mode == opd_core::ni_control::Mode::PeakCurrent;
        br::Spec {
            variant: self.bridge_variant(),
            secondary: d.secondary,
            vin_min: self.spec.vin_min,
            vin_max: self.spec.vin_max,
            vout: o.vout.abs(),
            iout: o.iout.abs(),
            fsw: self.spec.fsw,
            vf: o.vf,
            ripple: self.spec.ripple,
            n: d.n,
            lm: d.lm,
            dead_time: d.dead_time,
            l_leak: d.l_leak,
            c_node: d.c_node,
            v_body: d.v_body,
            vs_mismatch: if balanced { 0.0 } else { d.vs_mismatch },
            r_loop: d.r_loop,
            c_block: if self.bridge_variant() == Variant::FullBridge { d.c_block } else { None },
            c_split: d.c_split,
            extra: None,
            r_fw: self.bridge_r_fw(),
        }
    }

    /// The turns ratio for the tab 1 max duty at Vin min; Lm for the magnetising-current target and L for the ripple
    /// target, both with the turns ratio `n`.
    pub(crate) fn bridge_suggestion_for(&self, n: f64) -> BridgeSuggestion {
        let mut s = self.bridge_spec();
        // With the losses fed back (tab 6) the turns ratio leaves room for what the stage carries at Vin min, full load: on the
        // output side it acts as a larger rectifier drop, v_x = P_x/Iout (L7); the full-bridge rectifier's two diodes count twice.
        let v_x = self.bridge_extra_table().map_or(0.0, |t| t.at(s.vin_min, 1.0) / s.iout.max(1e-12));
        let per_drop = if s.secondary == Secondary::FullBridgeRect { 2.0 } else { 1.0 };
        let s_x = br::Spec { vf: s.vf + v_x / per_drop, ..s.clone() };
        let mut n_s = br::suggest_n(&s_x, self.spec.dmax);
        let ps = s.variant == Variant::PhaseShifted;
        if ps {
            // The phase-shift duty (of the half period) is twice the duty per switch; the commutation through Lk costs part of it.
            if let Some(x) = opd_core::psfb::suggest_n(&opd_core::psfb::Spec::from_bridge(&s_x), 2.0 * self.spec.dmax, 0.0) {
                n_s = x;
            }
        }
        s.n = n;
        let mut lm = br::suggest_lm(&s, self.bridge.k_m);
        let mut lk = None;
        if ps {
            // Lk for the lagging leg's energy, within the duty-loss budget; where the budget caps it, a smaller Lm adds magnetising current to the leg.
            let mut p = opd_core::psfb::Spec::from_bridge(&s);
            p.bridge.lm = lm;
            lk = opd_core::psfb::suggest_lk_capped(&p, self.bridge.zvs_load, LK_MARGIN, DUTY_LOSS_MAX);
            p.lk = lk.unwrap_or(p.lk);
            lm = opd_core::psfb::suggest_lm_for_zvs(&p, self.bridge.zvs_load, LK_MARGIN).unwrap_or(lm);
        }
        BridgeSuggestion { n: n_s, lm, l: br::suggest_l(&s), lk }
    }

    /// Follow the suggestions while `follow` is on (called every frame).
    pub(crate) fn sync_bridge(&mut self) {
        if !(self.bridge.follow && self.requirements_ok()) {
            return;
        }
        let mut n = self.bridge_suggestion_for(self.bridge.n).n;
        if !(n.is_finite() && n > 0.0) {
            return;
        }
        // A deadband, so the suggestion and the fed-back losses (which follow the ratio) settle instead of re-solving each other
        // for ever.
        if self.bridge.n > 0.0 && (n / self.bridge.n - 1.0).abs() < 1e-4 {
            n = self.bridge.n;
        }
        let g = self.bridge_suggestion_for(n);
        if g.lm.is_finite() && g.lm > 0.0 && g.l.is_finite() && g.l > 0.0 {
            (self.bridge.n, self.bridge.lm, self.bridge.l) = (n, g.lm, g.l);
        }
        // Lk and the turns ratio depend on each other (the duty loss): settle over the frames, with a deadband.
        if let Some(lk) = g.lk.filter(|x| x.is_finite() && *x > 0.0) {
            if (lk / self.bridge.l_leak - 1.0).abs() > 2e-3 {
                self.bridge.l_leak = lk;
            }
        }
    }

    /// Problems of the bridge stage at the corners (Vin min / max; full load, and the load range the magnetising current allows).
    pub(crate) fn bridge_problems(&self) -> Vec<String> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let s = self.bridge_spec_fed();
        let l = self.bridge.l;
        let mut v = Vec::new();
        if !(s.n > 0.0 && s.lm > 0.0 && l > 0.0) {
            v.push("Turns ratio and inductances must be above zero".into());
            return v;
        }
        for vin in [s.vin_min, s.vin_max] {
            let p = br::operate(&s, l, vin, 1.0);
            // A secondary that cannot reach the output gives no pulse at all (duty 0), one that needs too long a pulse a duty of 0.5 or more.
            if !(p.duty.is_finite() && p.duty > 0.0 && p.duty < 0.5) {
                v.push(format!(
                    "At Vin {vin} V the secondary ({} across the conducting section) cannot reach the output with a pulse under half a period: a smaller turns ratio",
                    eng(p.v_sec, "V")
                ));
                continue;
            }
            if s.variant == Variant::PhaseShifted {
                if let Some(ps) = p.ps.as_ref().filter(|x| !x.valid) {
                    v.push(format!(
                        "At Vin {vin} V the phase shift would be {}: the pulse ({}) and the commutation through Lk ({}) do not fit in half a period: a smaller turns ratio or a smaller Lk",
                        eng(ps.t_shift, "s"),
                        eng(ps.t_eff, "s"),
                        eng(ps.t_c, "s")
                    ));
                }
            } else if p.dead_margin < 0.0 {
                v.push(format!(
                    "At Vin {vin} V the pulse ({:.1} % of the period) leaves {} of zero voltage, less than the dead time {}: shoot-through risk, a smaller turns ratio or a shorter dead time",
                    p.duty * 100.0,
                    eng(0.5 / s.fsw - p.t_on, "s"),
                    eng(s.dead_time, "s")
                ));
            }
            // The magnetising current does not fall with the load: so the lowest load that still gives a valid point is searched for.
            let low = br::min_valid_load(&s, l, vin);
            if low > 0.5 {
                v.push(format!(
                    "At Vin {vin} V the magnetising current ({}) is too large for the load current below {:.0} % load: the secondary diode would have to carry negative current: a larger Lm",
                    eng(p.i_mag, "A"),
                    low * 100.0
                ));
            }
        }
        let p = br::operate(&s, l, s.vin_min, 1.0);
        if p.duty.is_finite() && p.duty > self.spec.dmax * (1.0 + 1e-3) {
            v.push(format!("Duty {:.1} % at Vin min, full load is above the tab 1 max duty {:.0} %", p.duty * 100.0, self.spec.dmax * 100.0));
        }
        if s.variant == Variant::PhaseShifted {
            let ps = opd_core::psfb::Spec::from_bridge(&s);
            for vin in [s.vin_min, s.vin_max] {
                let (lead, lag) = opd_core::psfb::min_zvs_load(&ps, l, vin);
                let target = self.bridge.zvs_load;
                if lead > target * 1.02 {
                    v.push(format!("At Vin {vin} V the leading leg keeps zero-voltage switching only down to {:.0} % load (target {:.0} %): its transition outlasts the dead time at light load: a longer dead time or a smaller C_eq", lead * 100.0, target * 100.0));
                }
                if lag > target * 1.02 {
                    v.push(format!("At Vin {vin} V the lagging leg keeps zero-voltage switching only down to {:.0} % load (target {:.0} %): a larger Lk (costs duty), a smaller Lm (more magnetising current) or a longer dead time", lag * 100.0, target * 100.0));
                }
            }
        }
        let hi = br::operate(&s, l, s.vin_max, 1.0);
        if hi.i_dc > 0.5 * hi.i_mag.max(1e-12) {
            v.push(format!(
                "A {:.1} % pulse mismatch drives {} of DC bias (the magnetising peak becomes {} against {}): current-mode control, a blocking capacitor or a larger core",
                s.vs_mismatch * 100.0,
                eng(hi.i_dc, "A"),
                eng(hi.i_mag_peak, "A"),
                eng(0.5 * hi.i_mag, "A")
            ));
        }
        v
    }

    pub(crate) fn bridge_stage_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} power stage", self.topology.name()));
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let variant = self.bridge_variant();
        let g = self.bridge_suggestion_for(self.bridge.n);
        {
            let s = self.bridge_spec_fed();
            let p = br::operate(&s, self.bridge.l, self.vin, self.load);
            bridge_schematic(ui, &s, &p, self.bridge.l);
            ui.separator();
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Secondary, transformer and output inductor");
            let d = &mut self.bridge;
            let mut edited = false;
            ui.horizontal(|ui| {
                ui.label("Secondary").help("Centre-tapped full wave: two diodes, N2 is one half of the secondary. Full-bridge rectifier: one winding, four diodes, N2 the whole winding. Current doubler: one winding, two diodes and two output inductors that each carry half the current.");
                egui::ComboBox::from_id_salt("bridge-secondary").selected_text(d.secondary.name()).show_ui(ui, |ui| {
                    for s in Secondary::ALL {
                        edited |= ui.selectable_value(&mut d.secondary, s, s.name()).changed();
                    }
                });
            });
            egui::Grid::new("bridge-design").num_columns(3).striped(true).show(ui, |ui| {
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
                    if ui.add(crate::typed(&mut shown).suffix(format!(" {unit}")).range(1e-9..=1e9).max_decimals(4)).help(hint).changed() {
                        *value = shown / scale;
                        true
                    } else {
                        false
                    }
                };
                edited |= row(ui, "Turns ratio N1/N2", "Primary over secondary turns (N2 as chosen above). Suggested for the tab 1 max duty (per switch) at Vin min.", Some(g.n), &mut d.n, 1.0, "");
                ui.end_row();
                edited |= row(ui, "Magnetising inductance Lm", "Primary inductance of the ungapped transformer (tab 3 gives it from the core). Suggested for the magnetising-current target below.", Some(g.lm), &mut d.lm, 1e6, "µH");
                ui.end_row();
                row(ui, "Magnetising current target", "Magnetising current (peak to peak) as a share of the reflected pulse current; sets the suggested Lm.", None, &mut d.k_m, 100.0, "%");
                ui.end_row();
                edited |= row(ui, if d.secondary == Secondary::CurrentDoubler { "Output inductance L (each)" } else { "Output inductance L" }, "Suggested for the tab 1 ripple target at Vin max (the buck rule on the output side; a current doubler's two inductors each carry half the current at the switching frequency).", Some(g.l), &mut d.l, 1e6, "µH");
                ui.end_row();
                if variant == Variant::PhaseShifted {
                    edited |= row(ui, "Series inductance Lk", "The transformer's leakage plus any resonant inductor, referred to the primary. The lagging leg switches with ½·Lk·I² only, so Lk sets how far down in load it keeps zero-voltage switching; the primary current reverses through it at the start of every power interval, which costs duty (the phase-shift duty loss). Suggested for the lagging-leg target below, with 30 % energy margin. Tab 3 estimates the transformer's leakage from the winding build and shows the resonant inductor to add to reach this Lk.", g.lk, &mut d.l_leak, 1e6, "µH");
                    ui.end_row();
                    row(ui, "Lagging-leg ZVS down to", "Load (share of full load) down to which the lagging leg should still turn on at zero voltage; sets the suggested Lk. The leading leg has the output inductor's energy and normally keeps it lower still.", None, &mut d.zvs_load, 100.0, "%");
                    ui.end_row();
                }
            });
            if edited {
                d.follow = false;
                // A change of secondary re-suggests (the turns ratio means something else).
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.follow, "Follow the suggestions");
                if ui.button("Use the suggestions").clicked() {
                    d.follow = true;
                }
            });
            egui::CollapsingHeader::new("Bridge details (our own assumptions, design/bridge_stage.md B9-B12)").default_open(false).show(ui, |ui| {
                egui::Grid::new("bridge-extras").num_columns(2).striped(true).show(ui, |ui| {
                    let row = |ui: &mut egui::Ui, label: &str, hint: &str, value: &mut f64, scale: f64, unit: &str| {
                        ui.label(label).help(hint);
                        let mut shown = *value * scale;
                        if ui.add(crate::typed(&mut shown).suffix(format!(" {unit}")).range(0.0..=1e9).max_decimals(4)).help(hint).changed() {
                            *value = shown / scale;
                        }
                        ui.end_row();
                    };
                    let ps = variant == Variant::PhaseShifted;
                    row(ui, "Dead time", if ps { "Between the two switches of a leg: the node must swing the full input voltage within it for zero-voltage turn-on (the transition time is shown at the operating point)." } else { "Both switches of a pair are off for this long between the pulses; the zero-voltage interval T/2 − t_on must hold it." }, &mut d.dead_time, 1e9, "ns");
                    if !ps {
                    row(ui, "Leakage inductance (primary)", "Rings against the switch-node capacitance when a push-pull switch turns off; the bridges' body diodes clamp it.", &mut d.l_leak, 1e6, "µH");
                    }
                    row(ui, if ps { "Effective Coss of one switch" } else { "Switch-node capacitance" }, if ps { "Charge-equivalent output capacitance of one FET at the bus voltage plus stray capacitance: two of them are swung in every leg transition." } else { "Switch output capacitance plus the winding's, for the push-pull turn-off spike." }, &mut d.c_node, 1e12, "pF");
                    row(ui, "Body-diode drop", "Clamps the bridges' turn-off spike to the rail.", &mut d.v_body, 1.0, "V");
                    if !ps {
                    row(ui, "Pulse-width mismatch", "Relative difference between the two pulses' widths (volt-seconds): drives a DC voltage across the primary loop.", &mut d.vs_mismatch, 100.0, "%");
                    row(ui, "Primary loop resistance", "Switch on-resistance plus winding resistance in the primary loop: limits the DC bias current where nothing blocks it.", &mut d.r_loop, 1e3, "mΩ");
                    }
                    if variant == Variant::HalfBridge {
                        row(ui, "Split capacitor (each)", "The two capacitors of the half-bridge leg: they block the DC and carry the primary current.", &mut d.c_split, 1e6, "µF");
                    }
                    if variant == Variant::FullBridge {
                        ui.label("Series blocking capacitor").help("Optional capacitor in series with the primary: blocks the DC bias, takes its voltage, rings with the magnetising inductance.");
                        let mut on = d.c_block.is_some();
                        if ui.checkbox(&mut on, "").changed() {
                            d.c_block = if on { Some(2e-6) } else { None };
                        }
                        ui.end_row();
                        if let Some(c) = d.c_block.as_mut() {
                            ui.label("Blocking capacitor");
                            let mut shown = *c * 1e6;
                            if ui.add(crate::typed(&mut shown).suffix(" µF").range(1e-3..=1e6).max_decimals(4)).changed() {
                                *c = shown / 1e6;
                            }
                            ui.end_row();
                        }
                    }
                });
            });
            let s = self.bridge_spec_fed();
            ui.add_space(6.0);
            if variant == Variant::PhaseShifted {
                ps_corners(ui, &s, self.bridge.l);
            } else {
            egui::Grid::new("bridge-corners").num_columns(9).striped(true).show(ui, |ui| {
                for h in ["Vin", "Mode", "Duty", "Dead margin", "Switch V", "Switch I peak", "I_m", "DC bias", "Valid down to"] {
                    ui.strong(h);
                }
                ui.end_row();
                for vin in [s.vin_min, s.vin_max] {
                    let p = br::operate(&s, self.bridge.l, vin, 1.0);
                    ui.label(format!("{vin} V"));
                    ui.label(if p.ccm { "CCM" } else { "DCM" });
                    ui.monospace(format!("{:.1} %", p.duty * 100.0));
                    let m = eng(p.dead_margin, "s");
                    if p.dead_margin >= 0.0 { ui.monospace(m) } else { ui.colored_label(egui::Color32::RED, m) };
                    ui.monospace(eng(p.v_switch, "V"));
                    ui.monospace(eng(p.switch.max, "A"));
                    ui.monospace(eng(p.i_mag, "A"));
                    ui.monospace(eng(p.i_dc, "A"));
                    ui.monospace(format!("{:.0} % load", br::min_valid_load(&s, self.bridge.l, vin) * 100.0));
                    ui.end_row();
                }
            });
            }
            if variant != Variant::PhaseShifted {
            ui.small("Dead margin: the zero-voltage interval T/2 − t_on less the dead time (negative: shoot-through). DC bias: from the pulse mismatch, where nothing blocks it. Valid down to: the magnetising current does not fall with the load, so below this load the secondary cannot carry it (the reference restricts its load to 50-100 %).");
            }

            let ui = &mut cols[1];
            ui.strong("Requirements");
            let o = &self.spec.outputs[self.spec.main];
            ui.label(format!(
                "{}–{} V in, {} out at {}, {} switching per switch. Rectifier drop {} (tab 1 Vf).",
                s.vin_min,
                s.vin_max,
                eng(s.vout, "V"),
                eng(s.iout, "A"),
                eng(s.fsw, "Hz"),
                eng(s.vf, "V")
            ));
            ui.small(format!("Output {} (the main output of tab 1). Max duty per switch for the turns ratio: {:.0} % (tab 1; at most 50 % less the dead time).", o.name, self.spec.dmax * 100.0));
            ui.add_space(4.0);
            ui.small(match variant {
                Variant::PushPull => "Two switches to the input return and a centre-tapped primary: each switch blocks twice the input voltage plus the leakage spike. Nothing blocks the DC from a pulse mismatch: it needs current-mode control or a gapped, larger core.",
                Variant::HalfBridge => "Two switches and a split capacitor leg: the primary sees half the input voltage, so each switch blocks only Vin, and the capacitors block the DC bias. Suits higher input voltages and moderate power.",
                Variant::FullBridge => "Four switches, the primary sees the full input voltage, each switch blocks Vin. A series capacitor can block the DC bias. Highest power for a given switch current.",
                Variant::PhaseShifted => "Four switches in two legs, the lagging leg's gating delayed by the phase shift: the leakage (series) inductance Lk and the switches' output capacitance swing each leg's node during the dead time, so the switches turn on at zero voltage. The leading leg uses the output inductor's energy and keeps it to light load; the lagging leg has only Lk's and loses it first. The cost is duty: the primary current reverses through Lk at the start of every power interval. Max duty here is the duty per switch (the phase-shift duty is twice it).",
            });
        });

        ui.separator();
        ui.heading("Operating point (design target)").help("The values chosen on this tab, the target design. The tabs after this one use the parts as built (whole turns, the gap, the real core), so their currents can differ a little.");
        self.op_sliders(ui);
        let s = self.bridge_spec_fed();
        let p = br::operate(&s, self.bridge.l, self.vin, self.load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            parts_table(ui, &p, &s);
            let ui = &mut cols[1];
            egui::Grid::new("bridge-summary").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Mode (output inductor)", if p.ccm { "CCM".into() } else { "DCM".into() });
                r(ui, "Duty per switch", format!("{:.2} %", p.duty * 100.0));
                r(ui, if s.variant == Variant::PhaseShifted { "Power interval / freewheel" } else { "Pulse / zero-voltage interval" }, format!("{} / {}", eng(p.t_on, "s"), eng(0.5 / s.fsw - p.t_on, "s")));
                r(ui, "Secondary voltage across the conducting section", eng(p.v_sec, "V"));
                if let Some(ps) = p.ps.as_ref() {
                    r(ui, "Effective duty / phase-shift duty", format!("{:.1} % / {:.1} % (duty loss {:.1} %)", ps.d_eff * 100.0, ps.d_ps * 100.0, ps.delta_d * 100.0));
                    r(ui, "Commutation through Lk", eng(ps.t_c, "s"));
                    r(ui, "Phase shift", format!("{} ({:.1}° of the half period)", eng(ps.t_shift, "s"), ps.t_shift / ps.half * 180.0));
                    for (name, z, i_off) in [("Leading leg", &ps.zvs_lead, ps.i_off_lead), ("Lagging leg", &ps.zvs_lag, ps.i_off_lag)] {
                        r(
                            ui,
                            &format!("{name}: turn-off current / transition"),
                            match z.t_tr {
                                Some(t) if z.ok => format!("{} / {} of {} dead time: ZVS", eng(i_off, "A"), eng(t, "s"), eng(s.dead_time, "s")),
                                Some(t) => format!("{} / {} against {} dead time: hard turn-on at {}", eng(i_off, "A"), eng(t, "s"), eng(s.dead_time, "s"), eng(z.v_ds_on, "V")),
                                None => format!("{} / not enough energy ({} of {}): hard turn-on at {}", eng(i_off, "A"), eng(z.e_avail, "J"), eng(z.e_req, "J"), eng(z.v_ds_on, "V")),
                            },
                        );
                    }
                }
                r(ui, "Magnetising current (peak to peak)", eng(p.i_mag, "A"));
                if p.i_dc > 0.0 {
                    r(ui, "DC bias from the pulse mismatch", format!("{} (magnetising peak {})", eng(p.i_dc, "A"), eng(p.i_mag_peak, "A")));
                }
                if p.v_block_dc > 0.0 {
                    r(ui, "Blocking capacitor: DC / ripple", format!("{} / {} peak to peak", eng(p.v_block_dc, "V"), eng(p.v_block_ripple, "V")));
                }
                r(ui, "Output power", eng(p.p_out, "W"));
                r(ui, "Rectifier drop losses", eng(p.p_rectifier, "W"));
                r(ui, "Input power / current", format!("{} / {}", eng(p.p_in, "W"), eng(p.i_source, "A")));
                if !p.mag_ok {
                    ui.colored_label(egui::Color32::RED, "Invalid point: the magnetising current is too large for the load current");
                    ui.end_row();
                }
            });
            ui.small(if s.variant == Variant::PhaseShifted {
                "Ideal apart from the rectifier drops, the commutation through Lk with its duty loss and the zero-voltage transitions (design/psfb_stage.md); the loop resistances are tab 6's."
            } else {
                "Ideal apart from the rectifier drops (design/bridge_stage.md B1); the leakage inductance is only in the switch voltage (B10)."
            });
        });
        waveforms(ui, &s, self.bridge.l, self.vin, self.load, &p);
        ui.separator();
        let problems = self.bridge_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full and light load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// The phase-shifted bridge's corners: timing, duty loss and how far down in load each leg keeps zero-voltage switching.
fn ps_corners(ui: &mut egui::Ui, s: &br::Spec, l: f64) {
    let ps = opd_core::psfb::Spec::from_bridge(s);
    egui::Grid::new("bridge-corners").num_columns(9).striped(true).show(ui, |ui| {
        for h in ["Vin", "Mode", "D eff", "Duty loss", "Phase shift", "Leading ZVS to", "Lagging ZVS to", "Switch V", "Switch I peak"] {
            ui.strong(h);
        }
        ui.end_row();
        for vin in [s.vin_min, s.vin_max] {
            let p = br::operate(s, l, vin, 1.0);
            let Some(x) = p.ps.as_ref() else { continue };
            let (lead, lag) = opd_core::psfb::min_zvs_load(&ps, l, vin);
            ui.label(format!("{vin} V"));
            ui.label(if p.ccm { "CCM" } else { "DCM" });
            ui.monospace(format!("{:.1} %", x.d_eff * 100.0));
            ui.monospace(format!("{:.1} %", x.delta_d * 100.0));
            let sh = format!("{} ({:.0}°)", eng(x.t_shift, "s"), x.t_shift / x.half * 180.0);
            if x.valid { ui.monospace(sh) } else { ui.colored_label(egui::Color32::RED, sh) };
            let z = |v: f64| if v >= 1.0 { "none".to_string() } else if v <= 0.0 { "no load".to_string() } else { format!("{:.0} % load", v * 100.0) };
            ui.monospace(z(lead));
            ui.monospace(z(lag));
            ui.monospace(eng(p.v_switch, "V"));
            ui.monospace(eng(p.switch.max, "A"));
            ui.end_row();
        }
    });
    ui.small("D eff: the secondary pulse over the half period. Duty loss: the share of the half period the primary current needs to reverse through Lk. Phase shift: what is left of the half period (negative: the output cannot be reached). ZVS to: the lowest load at which that leg's node still swings the full input voltage within the dead time.");
}

/// A number without trailing zeros (4 significant decimals at most).
/// The power-stage drawing with each part's rating at the operating point on its label and in the hover text. Only the
/// first switch, diode and inductor carry the numbers on their labels; every part gives them when pointed at.
fn bridge_schematic(ui: &mut egui::Ui, s: &br::Spec, p: &Point, l: f64) {
    use crate::schematic::{BrPart as P, BrSec, BrVariant};
    let variant = match s.variant {
        Variant::PushPull => BrVariant::PushPull,
        Variant::HalfBridge => BrVariant::Half,
        Variant::FullBridge => BrVariant::Full,
        Variant::PhaseShifted => BrVariant::Phase,
    };
    let sec = match s.secondary {
        Secondary::CenterTap => BrSec::CenterTap,
        Secondary::FullBridgeRect => BrSec::FullBridge,
        Secondary::CurrentDoubler => BrSec::Doubler,
    };
    let n_sw = if matches!(s.variant, Variant::FullBridge | Variant::PhaseShifted) { 4 } else { 2 };
    let doubler = s.secondary == Secondary::CurrentDoubler;
    let label = |part: P| match part {
        P::Source => format!("Vin\n{}", rate(p.vin, "V")),
        P::InputCap => format!("C_in\n{} rms", rate(p.i_cin_rms, "A")),
        P::Switch(0) => format!("Q1\n{}\n{} pk", rate(p.v_switch, "V"), rate(p.switch.max, "A")),
        P::Switch(k) => format!("Q{}", k + 1),
        P::SplitCap => format!("Ca, Cb\n{}\n{} DC", rate(s.c_split, "F"), rate(p.vin / 2.0, "V")),
        P::BlockCap => format!("C_blk\n{} DC", rate(p.v_block_dc, "V")),
        P::Lk => format!("Lk {}", rate(s.l_leak, "H")),
        P::Transformer => format!("T1\nn = {:.2}", s.n),
        P::Rect(0) => format!("D1\n{}\n{} pk", rate(p.v_rectifier, "V"), rate(p.rectifier.max, "A")),
        P::Rect(k) => format!("D{}", k + 1),
        P::Inductor(0) => format!("{} {}\n{} pk\n{} rms", if doubler { "L1" } else { "L" }, rate(l, "H"), rate(p.out.inductor.max, "A"), rate(p.out.inductor.rms, "A")),
        P::Inductor(_) => "L2".to_string(),
        P::OutputCap => format!("C_out\n{} rms", rate(p.i_cout_rms, "A")),
        P::Output => format!("Vout\n{}\n{}", rate(s.vout, "V"), rate(s.iout * p.load, "A")),
    };
    let info = |part: P| match part {
        P::Source => format!("Source: Vin {}, delivers {} on average ({}) at {:.0} % load.", eng(p.vin, "V"), eng(p.i_source, "A"), eng(p.p_in, "W"), p.load * 100.0),
        P::InputCap => format!("C_in: RMS ripple current {} at Vin {}.", eng(p.i_cin_rms, "A"), eng(p.vin, "V")),
        P::Switch(k) => format!(
            "Q{} (all {n_sw} switches carry the same ratings): blocks {} when off ({} plus the turn-off spike or clamp); current {} peak, {} RMS, {} average; duty {:.1} % each.",
            k + 1,
            eng(p.v_switch, "V"),
            eng(p.v_switch_dc, "V"),
            eng(p.switch.max, "A"),
            eng(p.switch.rms, "A"),
            eng(p.switch.avg, "A"),
            p.duty * 100.0
        ),
        P::SplitCap => format!("Ca, Cb: the half bridge's split capacitors, {} each; each holds {} and blocks the DC bias of a pulse mismatch.", eng(s.c_split, "F"), eng(p.vin / 2.0, "V")),
        P::BlockCap => format!("Series blocking capacitor {}: holds {} DC and {} peak to peak of ripple; it removes the DC bias a pulse mismatch would drive into the primary.", eng(s.c_block.unwrap_or(0.0), "F"), eng(p.v_block_dc, "V"), eng(p.v_block_ripple, "V")),
        P::Lk => format!("Lk = {}: the series (leakage) inductance that swings the leg nodes during the dead time for zero-voltage turn-on; it costs duty (tab 2 numbers below).", eng(s.l_leak, "H")),
        P::Transformer => format!(
            "T1: turns ratio N1/N2 = {:.3}; magnetising inductance {} (current {} p-p); primary {} peak, {} RMS; secondary {} across the conducting section. Designed on tab 3.",
            s.n,
            eng(s.lm, "H"),
            eng(p.i_mag, "A"),
            eng(p.primary.max, "A"),
            eng(p.primary.rms, "A"),
            eng(p.v_sec, "V")
        ),
        P::Rect(k) => format!(
            "D{} (all {} diodes carry the same ratings): {} reverse; current {} peak, {} RMS, {} average.",
            k + 1,
            s.secondary.diodes(),
            eng(p.v_rectifier, "V"),
            eng(p.rectifier.max, "A"),
            eng(p.rectifier.rms, "A"),
            eng(p.rectifier.avg, "A")
        ),
        P::Inductor(k) => format!(
            "{} = {}: current {} to {} ({} average, {} RMS), {}{}.",
            if doubler { format!("L{}", k + 1) } else { "L".to_string() },
            eng(l, "H"),
            eng(p.out.inductor.min, "A"),
            eng(p.out.inductor.max, "A"),
            eng(p.out.inductor.avg, "A"),
            eng(p.out.inductor.rms, "A"),
            if p.ccm { "continuous (CCM)" } else { "discontinuous (DCM)" },
            if doubler { "; the two inductors are identical and each carries half the output current" } else { "" }
        ),
        P::OutputCap => format!("C_out: RMS ripple current {}.", eng(p.i_cout_rms, "A")),
        P::Output => format!("Output: {} at {} ({}).", eng(s.vout, "V"), eng(s.iout * p.load, "A"), eng(p.p_out, "W")),
    };
    crate::schematic::bridge(ui, variant, sec, s.c_block.is_some() && s.variant == Variant::FullBridge, label, info);
}

fn trim(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// Current and voltage of every part at the operating point.
fn parts_table(ui: &mut egui::Ui, p: &Point, s: &br::Spec) {
    egui::Grid::new("bridge-parts").num_columns(6).striped(true).show(ui, |ui| {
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
        let switch = match s.variant {
            Variant::PhaseShifted => "Switches (each of 4)",
            Variant::FullBridge => "Switches (each of 4)",
            _ => "Switches (each of 2)",
        };
        row(ui, switch, Some(&p.switch), p.switch.rms, format!("{} off-state ({} + spike / clamp)", eng(p.v_switch, "V"), eng(p.v_switch_dc, "V")));
        row(ui, if s.variant == Variant::PushPull { "Primary half winding" } else { "Primary winding" }, Some(&p.primary), p.primary.rms, String::new());
        let sec = match s.secondary {
            Secondary::CenterTap => "Secondary half winding",
            _ => "Secondary winding",
        };
        row(ui, sec, Some(&p.secondary), p.secondary.rms, format!("{} across", eng(p.v_sec, "V")));
        row(ui, &format!("Rectifier diode (each of {})", s.secondary.diodes()), Some(&p.rectifier), p.rectifier.rms, format!("{} reverse", eng(p.v_rectifier, "V")));
        row(ui, if s.secondary == Secondary::CurrentDoubler { "Output inductor (each of 2)" } else { "Output inductor" }, Some(&p.out.inductor), p.out.inductor.rms, String::new());
        row(ui, "Input capacitor", None, p.i_cin_rms, eng(p.vin, "V"));
        row(ui, "Output capacitor", None, p.i_cout_rms, String::new());
    });
}

/// Output inductor, primary and rectifier currents over two periods.
fn waveforms(ui: &mut egui::Ui, s: &br::Spec, l: f64, vin: f64, load: f64, p: &Point) {
    let tr = br::trace(s, l, vin, load);
    let col = |v: &[f64]| tr.t.iter().zip(v).map(|(t, x)| [t * 1e6, *x]).collect::<Vec<_>>();
    ui.strong("Currents over two periods");
    plot_frame("bridge-waves", egui::Id::unique("bridge-waves-link"), 200.0, "t (µs)", "I (A)").show(ui, |pl| {
        pl.line(Line::new("Output inductor(s)", col(&tr.il_total)).color(winding_colour(0)).width(2.0).allow_band(false));
        if s.secondary == Secondary::CurrentDoubler {
            pl.line(Line::new("Inductor 1", col(&tr.il1)).color(winding_colour(0)).width(1.0).allow_band(false).style(LineStyle::dashed_loose()));
            pl.line(Line::new("Inductor 2", col(&tr.il2)).color(winding_colour(3)).width(1.0).allow_band(false).style(LineStyle::dashed_loose()));
        }
        pl.line(Line::new("Primary (signed)", col(&tr.ip)).color(winding_colour(1)).width(1.4).allow_band(false));
        pl.line(Line::new("Rectifier diode", col(&tr.diode)).color(winding_colour(2)).width(1.4).allow_band(false).style(LineStyle::dashed_loose()));
        pl.vline(VLine::new("t_on", p.t_on * 1e6).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Status, Tab};
    use opd_core::topology::Topology;

    fn design(t: Topology, sec: Secondary) -> App {
        let mut app = App::new(None);
        app.topology = t;
        app.spec.vin_min = if t == Topology::PushPull { 36.0 } else { 300.0 };
        app.spec.vin_max = if t == Topology::PushPull { 60.0 } else { 400.0 };
        app.spec.fsw = 100e3;
        app.spec.ripple = 0.3;
        app.spec.dmax = t.bridge_variant().unwrap().default_dmax();
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 20.0;
        app.spec.outputs[0].vf = 0.5;
        app.spec.main = 0;
        app.bridge.secondary = sec;
        app.bridge.follow = true;
        for _ in 0..30 {
            app.sync_bridge();
        }
        app
    }

    /// Every primary with every secondary: the suggestions are followed, tab 2 has no problems (apart from the push-pull's
    /// bias with the default mismatch), later tabs are not started; a turns ratio that is too large is reported.
    #[test]
    fn bridge_tab_2() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                let mut app = design(t, sec);
                let s = app.bridge_spec();
                // The phase-shifted bridge takes the commutation through Lk into account: a smaller turns ratio than the hard-switched rule.
                let want = br::suggest_n(&s, app.spec.dmax);
                if t == Topology::PhaseShiftedFullBridge {
                    assert!(app.bridge.n <= want + 1e-9, "{t:?} {sec:?}: n {} against {want}", app.bridge.n);
                } else {
                    assert!((app.bridge.n - want).abs() < 1e-12, "{t:?} {sec:?}: n {}", app.bridge.n);
                }
                let problems = app.bridge_problems();
                // The push-pull has nothing to block a 1 % pulse mismatch at 0.1 ohm: the check says so.
                let unexpected: Vec<_> = problems.iter().filter(|p| !p.contains("DC bias") && !(t == Topology::PhaseShiftedFullBridge && p.contains("zero-voltage switching only"))).collect();
                assert!(unexpected.is_empty(), "{t:?} {sec:?}: {problems:?}");
                assert_eq!(app.status(Tab::Magnetics), Status::NotStarted);
                // A turns ratio 1.5 times too large asks for a pulse longer than half a period.
                app.bridge.follow = false;
                app.bridge.n *= if t == Topology::PhaseShiftedFullBridge { 2.0 } else { 1.5 };
                let p = app.bridge_problems();
                assert!(p.iter().any(|x| x.contains("pulse under half a period") || x.contains("phase shift would be") || x.contains("above the tab 1 max duty")), "{t:?} {sec:?}: {p:?}");
            }
        }
    }

    /// Walk-through 2026-11-10: the push-pull's default controller is peak current mode, which balances the pulses; the stage
    /// no longer flags (or adds to the core flux) a DC bias there, and voltage mode still does.
    #[test]
    fn push_pull_current_mode_balances_the_pulses() {
        use opd_core::ni_control::Mode;
        let mut app = design(Topology::PushPull, Secondary::ALL[0]);
        assert_eq!(app.bridge_ctl.build.mode, Mode::PeakCurrent);
        assert_eq!(app.bridge_spec().vs_mismatch, 0.0);
        assert!(!app.bridge_problems().iter().any(|p| p.contains("DC bias")), "{:?}", app.bridge_problems());
        app.bridge_ctl.build.mode = Mode::Voltage;
        assert!(app.bridge_spec().vs_mismatch > 0.0);
        assert!(app.bridge_problems().iter().any(|p| p.contains("DC bias")), "{:?}", app.bridge_problems());
    }

    /// The tab draws headless for every pairing and the sliders' operating point.
    #[test]
    fn tab_draws() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                let mut app = design(t, sec);
                app.vin = app.spec.vin_min;
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            app.sync_bridge();
                            app.bridge_stage_tab(ui);
                        });
                    });
                    out.textures_delta.clear();
                }
            }
        }
    }

    /// The phase-shifted bridge: the suggestions settle (n with the duty loss, Lk for the lagging-leg target), tab 2 reports no problem at
    /// its own design and draws for both secondaries.
    #[test]
    fn phase_shifted_tab_2() {
        for sec in [Secondary::CenterTap, Secondary::FullBridgeRect, Secondary::CurrentDoubler] {
            let mut app = design(Topology::PhaseShiftedFullBridge, sec);
            app.spec.vin_min = 380.0;
            app.spec.vin_max = 420.0;
            app.spec.outputs[0].iout = 100.0;
            app.spec.outputs[0].vf = 0.1;
            let st = br::Spec::starter(Variant::PhaseShifted, sec);
            (app.bridge.dead_time, app.bridge.l_leak, app.bridge.c_node) = (st.dead_time, st.l_leak, st.c_node);
            for _ in 0..30 {
                app.sync_bridge();
            }
            let (lk, n) = (app.bridge.l_leak, app.bridge.n);
            app.sync_bridge();
            assert!((app.bridge.l_leak / lk - 1.0).abs() < 5e-3 && (app.bridge.n / n - 1.0).abs() < 1e-3, "{sec:?}: settles");
            let s = app.bridge_spec_fed();
            let p = br::operate(&s, app.bridge.l, s.vin_min, 1.0);
            let ps = p.ps.as_ref().expect("phase-shifted numbers");
            assert!(ps.valid && ps.zvs_lead.ok && ps.zvs_lag.ok, "{sec:?}: full load switches softly: valid {} lead {:?} lag {:?} n {} lk {} lm {} l {}", ps.valid, ps.zvs_lead, ps.zvs_lag, app.bridge.n, app.bridge.l_leak, app.bridge.lm, app.bridge.l);
            assert!(ps.d_ps <= 2.0 * app.spec.dmax + 1e-3, "{sec:?}: d_ps {} against {} (d_eff {} loss {} n {} lk {} lm {} l {})", ps.d_ps, 2.0 * app.spec.dmax, ps.d_eff, ps.delta_d, app.bridge.n, app.bridge.l_leak, app.bridge.lm, app.bridge.l);
            assert!(app.bridge_problems().is_empty(), "{sec:?}: {:?}", app.bridge_problems());
            let (_, lag) = opd_core::psfb::min_zvs_load(&opd_core::psfb::Spec::from_bridge(&s), app.bridge.l, s.vin_max);
            assert!(lag <= app.bridge.zvs_load * 1.02, "{sec:?}: lagging ZVS to {lag}");
            app.vin = app.spec.vin_min;
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        app.sync_bridge();
                        app.bridge_stage_tab(ui);
                    });
                });
                out.textures_delta.clear();
            }
        }
    }

    /// The traces cover two periods and the inductor current averages to the load current.
    #[test]
    fn traces_are_consistent() {
        let app = design(Topology::FullBridge, Secondary::CurrentDoubler);
        let s = app.bridge_spec();
        let tr = br::trace(&s, app.bridge.l, s.vin_min, 1.0);
        assert!(tr.t.len() > 8 && tr.t.len() == tr.ip.len() && tr.t.len() == tr.il_total.len());
        assert!((tr.t.last().unwrap() - 2.0 / s.fsw).abs() < 1e-9 / s.fsw);
        let (mut sum, mut tt) = (0.0, 0.0);
        for w in tr.t.windows(2).zip(tr.il_total.windows(2)) {
            let dt = w.0[1] - w.0[0];
            sum += dt * 0.5 * (w.1[0] + w.1[1]);
            tt += dt;
        }
        // Gaps between the segment ends (jumps) are tiny; the mean is the load current.
        assert!((sum / tt / s.iout - 1.0).abs() < 1e-3, "mean {}", sum / tt);
    }
}
