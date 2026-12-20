// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8 for the bridge family (slice 5): conducted emissions against CISPR 32 or CISPR 25 and the DC input filter, the buck family's
//! filter and screen with the bridge's noise sources (`opd_core::bridge_emi`, `design/bridge_emi.md`).

use eframe::egui;
use opd_core::bridge::{self as br, Variant};
use opd_core::bridge_emi as be;
use opd_core::bridge_switching as bsw;
use opd_core::emi::Sources;
use opd_core::ni_emi::{self as ne, Problem};

use crate::ni_emi_tab::{emi_panel, problem_text, EmiView};
use crate::App;

impl App {
    /// Fingerprint of everything tab 8 depends on, except the sliders.
    fn bridge_emi_key(&self) -> u64 {
        let table = self.bridge_extra_table().map(|t| crate::memo::table_key(&t));
        crate::memo::fingerprint(&(self.bridge_feed_key_all(), table, &self.bridge_emi.build, self.ni_l_eff()))
    }

    /// Noise sources at (vin, load) on the fed-back stage, edges from the tab 4 switching time.
    fn bridge_emi_sources(&self, vin: f64, load: f64) -> Sources {
        let (s, l) = (self.bridge_fed(), self.ni_l_eff());
        let p = br::operate(&s, l, vin, load);
        let t_edge = bsw::evaluate(&s, &self.bridge_sw.build, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        be::sources(&s, l, &p, t_edge, self.bridge_emi.build.standard.f_max())
    }

    /// Sources at Vin min and max, full load, and the converter's input resistance V²/P at Vin min, full load (the input power from the
    /// tab 6 budget), cached.
    pub(crate) fn bridge_emi_inputs(&self) -> (Vec<(f64, Sources)>, f64) {
        self.memo.get("bridge_emi_inputs", self.bridge_emi_key(), || {
            let s = self.bridge_fed();
            let corners = [s.vin_min, s.vin_max].iter().map(|&v| (v, self.bridge_emi_sources(v, 1.0))).collect();
            let b = self.bridge_budget_at(s.vin_min, 1.0);
            (corners, s.vin_min * s.vin_min / (b.p_out + b.p_loss).max(1e-9))
        })
    }

    fn bridge_emi_suggestion(&self) -> ne::Suggestion {
        self.memo.get("bridge_emi_suggestion", self.bridge_emi_key(), || {
            let (corners, r_in) = self.bridge_emi_inputs();
            let src: Vec<Sources> = corners.into_iter().map(|c| c.1).collect();
            ne::suggest(&src, &self.bridge_caps_models().input.parts, &self.bridge_emi.build, r_in)
        })
    }

    /// While following, apply the suggested inductors, Y capacitors and damping (they do not change the losses).
    pub(crate) fn sync_bridge_emi(&mut self) {
        if !self.bridge_emi.follow || !self.bridge_xf_ready() || !self.memo.changed("sync_bridge_emi", self.bridge_emi_key()) {
            return;
        }
        let g = self.bridge_emi_suggestion();
        let b = &mut self.bridge_emi.build;
        (b.l_dm, b.l_cm, b.cy, b.rd, b.cd) = (g.l_dm, g.l_cm, g.cy, g.rd, g.cd);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_bridge_emi", self.bridge_emi_key());
    }

    pub(crate) fn bridge_emi_problems(&self) -> Vec<String> {
        if !self.bridge_xf_ready() {
            return Vec::new();
        }
        self.memo.get("bridge_emi_problems", self.bridge_emi_key(), || {
            let (corners, r_in) = self.bridge_emi_inputs();
            let b = &self.bridge_emi.build;
            let none = if b.filter { "" } else { " (no filter fitted: choose Fitted, the suggestion shows what it needs)" };
            ne::check(&corners, &self.bridge_caps_models().input.parts, b, r_in)
                .iter()
                .map(|p| match p {
                    Problem::Emission { .. } => format!("{}{none}", problem_text(p)),
                    _ => problem_text(p),
                })
                .collect()
        })
    }

    pub(crate) fn bridge_emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: conducted emissions and input filter", self.topology.name()));
        if !self.bridge_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (corners, r_in) = self.bridge_emi_inputs();
        let bank = self.bridge_caps_models().input.parts;
        let sugg = self.bridge_emi_suggestion();
        let here = self.memo.get("bridge_emi_here", crate::memo::with_point(self.bridge_emi_key(), vin, load), || self.bridge_emi_sources(vin, load));
        let drain = if self.bridge_variant() == Variant::PushPull { "One switch's drain to chassis" } else { "One bridge leg's switching node to chassis" };
        let view = EmiView {
            corners: &corners,
            r_in,
            bank: &bank,
            sugg: &sugg,
            here: &here,
            vin,
            load,
            vin_min: self.spec.vin_min,
            fsw: self.spec.fsw,
            converter: self.topology.name().to_lowercase(),
            c_par_info: drain.into(),
            note: "Bridge family: DM from the primary current drawn in both pulses (tab 5's input trace: pulsed at twice the switching \
                   frequency, so the first harmonic is small); CM from one switching node (the push-pull's drain swings 0 / Vin / 2·Vin; \
                   a bridge leg's mid-point Vin / Vin/2 / 0). A full bridge's two legs swing in antiphase and cancel as far as their \
                   capacitances match: enter the unbalance as the drain capacitance. The phase-shifted bridge's legs swing 0 / Vin as 50 % square waves with \
                   zero-voltage edges (the resonant transition time sets the envelope) and its input current includes the commutation. Not modelled: the transformer's primary-to-secondary \
                   capacitance, a large common-mode path when the output is earthed, the leakage spike's ringing (J1-J6).",
        };
        emi_panel(ui, &mut self.bridge_emi, &view);

        ui.separator();
        let problems = self.bridge_emi_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (Vin min and max, full load)");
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
    use opd_core::bridge::Secondary;
    use opd_core::ni_emi::Standard;
    use opd_core::topology::Topology;

    /// 36-60 V → 12 V / 20 A in each bridge, losses fed back: the suggested filter clears both standards; no filter is flagged; the
    /// filter survives save and open.
    #[test]
    fn bridge_tab_8() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            let mut app = app(t, Secondary::CenterTap);
            app.bridge_sw.build.rectifier.kind = opd_core::rectifier::Kind::Sync;
            crate::bridge_losses_tab::tests::solved(&mut app, t);
            for std in [Standard::Cispr32(opd_core::emi::Class::B), Standard::Cispr25(3)] {
                app.bridge_emi.build.standard = std;
                app.sync_bridge_emi();
                assert!(app.bridge_emi_problems().is_empty(), "{t:?} {std:?}: {:?}", app.bridge_emi_problems());
                assert_eq!(app.status(Tab::Emi), Status::Done, "{t:?}");
                assert!(app.bridge_emi.build.l_dm > 0.0, "{t:?}");
            }
            app.bridge_emi.build.filter = false;
            let p = app.bridge_emi_problems();
            assert!(p.iter().any(|x| x.starts_with("Conducted emission") && x.contains("no filter fitted")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Emi), Status::Problems);
            app.bridge_emi.follow = false;
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.bridge_emi.build, app.bridge_emi.build, "{t:?}");
            assert!(!other.bridge_emi.follow);
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 8 for each bridge draws without a panic (headless).
    #[test]
    fn tab_8_draws() {
        for t in [opd_core::topology::Topology::PushPull, opd_core::topology::Topology::HalfBridge, opd_core::topology::Topology::FullBridge] {
            let mut app = crate::bridge_switching_tab::tests::app(t, opd_core::bridge::Secondary::CenterTap);
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.bridge_emi_tab(ui));
                });
                out.textures_delta.clear();
            }
        }
    }
}
