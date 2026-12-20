// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8 for the forward family (slice 3): conducted emissions against CISPR 32 or CISPR 25 and the DC input filter,
//! the buck family's filter and screen with the forward's noise sources (`opd_core::fwd_emi`, `design/forward_emi.md`).

use eframe::egui;
use opd_core::emi::Sources;
use opd_core::forward::{self as fw, Variant};
use opd_core::fwd_emi as fe;
use opd_core::fwd_switching as fsw;
use opd_core::ni_emi::{self as ne, Problem};

use crate::ni_emi_tab::{emi_panel, problem_text, EmiView};
use crate::App;

impl App {
    /// Fingerprint of everything tab 8 depends on, except the sliders.
    fn fwd_emi_key(&self) -> u64 {
        let table = self.fwd_extra_table().map(|t| crate::memo::table_key(&t));
        crate::memo::fingerprint(&(self.fwd_feed_key_all(), table, &self.fwd_emi.build, self.ni_l_eff()))
    }

    /// Noise sources at (vin, load) on the fed-back stage, edges from the tab 4 switching time.
    fn fwd_emi_sources(&self, vin: f64, load: f64) -> Sources {
        let (s, l) = (self.fwd_fed(), self.ni_l_eff());
        let p = fw::operate(&s, l, vin, load);
        let t_edge = fsw::evaluate(&s, &self.fwd_sw.build, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        fe::sources(&s, &p, t_edge, self.fwd_emi.build.standard.f_max())
    }

    /// Sources at Vin min and max, full load, and the converter's input resistance V²/P at Vin min, full load (the
    /// input power from the tab 6 budget), cached.
    pub(crate) fn fwd_emi_inputs(&self) -> (Vec<(f64, Sources)>, f64) {
        self.memo.get("fwd_emi_inputs", self.fwd_emi_key(), || {
            let s = self.fwd_fed();
            let corners = [s.vin_min, s.vin_max].iter().map(|&v| (v, self.fwd_emi_sources(v, 1.0))).collect();
            let b = self.fwd_budget_at(s.vin_min, 1.0);
            (corners, s.vin_min * s.vin_min / (b.p_out + b.p_loss).max(1e-9))
        })
    }

    fn fwd_emi_suggestion(&self) -> ne::Suggestion {
        self.memo.get("fwd_emi_suggestion", self.fwd_emi_key(), || {
            let (corners, r_in) = self.fwd_emi_inputs();
            let src: Vec<Sources> = corners.into_iter().map(|c| c.1).collect();
            ne::suggest(&src, &self.fwd_caps_models().input.parts, &self.fwd_emi.build, r_in)
        })
    }

    /// While following, apply the suggested inductors, Y capacitors and damping (they do not change the losses).
    pub(crate) fn sync_fwd_emi(&mut self) {
        if !self.fwd_emi.follow || !self.fwd_xf_ready() || !self.memo.changed("sync_fwd_emi", self.fwd_emi_key()) {
            return;
        }
        let g = self.fwd_emi_suggestion();
        let b = &mut self.fwd_emi.build;
        (b.l_dm, b.l_cm, b.cy, b.rd, b.cd) = (g.l_dm, g.l_cm, g.cy, g.rd, g.cd);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_fwd_emi", self.fwd_emi_key());
    }

    pub(crate) fn fwd_emi_problems(&self) -> Vec<String> {
        if !self.fwd_xf_ready() {
            return Vec::new();
        }
        self.memo.get("fwd_emi_problems", self.fwd_emi_key(), || {
            let (corners, r_in) = self.fwd_emi_inputs();
            let b = &self.fwd_emi.build;
            let none = if b.filter { "" } else { " (no filter fitted: choose Fitted, the suggestion shows what it needs)" };
            ne::check(&corners, &self.fwd_caps_models().input.parts, b, r_in)
                .iter()
                .map(|p| match p {
                    Problem::Emission { .. } => format!("{}{none}", problem_text(p)),
                    _ => problem_text(p),
                })
                .collect()
        })
    }

    pub(crate) fn fwd_emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: conducted emissions and input filter", self.topology.name()));
        if !self.fwd_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (corners, r_in) = self.fwd_emi_inputs();
        let bank = self.fwd_caps_models().input.parts;
        let sugg = self.fwd_emi_suggestion();
        let here = self.memo.get("fwd_emi_here", crate::memo::with_point(self.fwd_emi_key(), vin, load), || self.fwd_emi_sources(vin, load));
        let drain = if self.fwd_variant() == Variant::TwoSwitch { "Low-side switch drain to chassis" } else { "Main switch drain to chassis" };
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
            note: "Forward family: DM from the primary current, the magnetising current returned during the reset included \
                   (tab 5's input trace); CM from the main switch's drain (the two-switch stage's low-side switch: the other \
                   switch's tab sits at Vin). Not modelled: the transformer's primary-to-secondary capacitance, a large common-mode \
                   path when the output is earthed: add it to the drain capacitance as an estimate (H1-H6).",
        };
        emi_panel(ui, &mut self.fwd_emi, &view);

        ui.separator();
        let problems = self.fwd_emi_problems();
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
    use crate::fwd_switching_tab::tests::app;
    use crate::{Status, Tab};
    use opd_core::ni_emi::Standard;
    use opd_core::topology::Topology;

    /// 36-75 V → 12 V / 4 A in each forward stage, losses fed back: the suggested filter clears both standards; no
    /// filter is flagged; the filter survives save and open.
    #[test]
    fn forward_tab_8() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = app(t);
            crate::fwd_losses_tab::tests::solved(&mut app, t);
            for std in [Standard::Cispr32(opd_core::emi::Class::B), Standard::Cispr25(3)] {
                app.fwd_emi.build.standard = std;
                app.sync_fwd_emi();
                assert!(app.fwd_emi_problems().is_empty(), "{t:?} {std:?}: {:?}", app.fwd_emi_problems());
                assert_eq!(app.status(Tab::Emi), Status::Done, "{t:?}");
                assert!(app.fwd_emi.build.l_dm > 0.0, "{t:?}");
            }
            app.fwd_emi.build.filter = false;
            let p = app.fwd_emi_problems();
            assert!(p.iter().any(|x| x.starts_with("Conducted emission") && x.contains("no filter fitted")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Emi), Status::Problems);
            app.fwd_emi.follow = false;
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.fwd_emi.build, app.fwd_emi.build, "{t:?}");
            assert!(!other.fwd_emi.follow);
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 8 for each forward stage draws without a panic (headless).
    #[test]
    fn tab_8_draws() {
        for t in [opd_core::topology::Topology::ForwardSingle, opd_core::topology::Topology::ForwardTwoSwitch, opd_core::topology::Topology::ForwardActiveClamp] {
            let mut app = crate::fwd_switching_tab::tests::app(t);
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.fwd_emi_tab(ui));
                });
                out.textures_delta.clear();
            }
        }
    }
}
