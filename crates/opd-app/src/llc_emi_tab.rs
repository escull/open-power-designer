// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8 for the LLC family (slice 9): conducted emissions against CISPR 32 or CISPR 25 and the DC input filter, the shared filter and screen with the LLC's noise sources (`opd_core::llc_emi`, `design/llc_emi.md`).

use eframe::egui;
use opd_core::emi::Sources;
use opd_core::llc::Variant;
use opd_core::llc_control as lctl;
use opd_core::llc_emi as le;
use opd_core::llc_switching as lsw;
use opd_core::ni_emi::{self as ne, Problem};

use crate::ni_emi_tab::{emi_panel, problem_text, EmiView};
use crate::App;

impl App {
    /// Fingerprint of everything tab 8 depends on, except the sliders.
    fn llc_emi_key(&self) -> u64 {
        let table = self.llc_extra_table().map(|t| crate::memo::table_key(&t));
        crate::memo::fingerprint(&(self.llc_feed_key_all(), table, &self.llc_emi.build, &self.llc_ctl.build, self.llc.min_load))
    }

    /// Noise sources at (vin, load) on the fed-back stage, hard edges from the tab 4 switching time.
    fn llc_emi_sources(&self, vin: f64, load: f64) -> Sources {
        let s = self.llc_fed();
        let p = opd_core::llc::operate(&s, vin, load);
        let t_hard = lsw::evaluate(&s, &self.llc_sw.build, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        le::sources(&s, &p, t_hard, self.llc_emi.build.standard.f_max())
    }

    /// Sources at Vin min and max, full load, and the converter's input resistance V²/P at Vin min, full load (the input power from the tab 6 budget), cached.
    pub(crate) fn llc_emi_inputs(&self) -> (Vec<(f64, Sources)>, f64) {
        self.memo.get("llc_emi_inputs", self.llc_emi_key(), || {
            let s = self.llc_fed();
            let corners = [s.vin_min, s.vin_max].iter().map(|&v| (v, self.llc_emi_sources(v, 1.0))).collect();
            let b = self.llc_budget_at(s.vin_min, 1.0);
            (corners, s.vin_min * s.vin_min / (b.p_out + b.p_loss).max(1e-9))
        })
    }

    /// The plants of tab 7's corners: Vin min and max at full and the lightest load, the loop closed by tab 7's parts, cached.
    fn llc_emi_plants(&self) -> Vec<lctl::Plant> {
        let table = self.llc_extra_table().map(|t| crate::memo::table_key(&t));
        let key = crate::memo::fingerprint(&(self.llc_feed_key_all(), table, &self.llc_ctl.build, self.llc.min_load));
        self.memo.get("llc_emi_plants", key, || {
            let (s, parts) = (self.llc_built(), self.llc_caps_models().output.parts);
            self.llc_ctl_corners_cached().iter().map(|&(v, x, r)| lctl::Plant::new(&s, &self.llc_ctl.build, &parts, r, v, x)).collect()
        })
    }

    /// The filter against the stage at each corner: (Vin, load, loop).
    pub(crate) fn llc_emi_loops(&self) -> Vec<(f64, f64, le::FilterLoop)> {
        self.memo.get("llc_emi_loops", self.llc_emi_key(), || {
            let bank = self.llc_caps_models().input.parts;
            self.llc_emi_plants().iter().filter(|p| !p.point.no_solution).map(|p| (p.point.vin, p.point.load, le::stage_filter_loop(p, &self.llc_ctl.build, &bank, &self.llc_emi.build))).collect()
        })
    }

    /// The shared suggestion, with the damping raised until the filter keeps its margin against the stage at every corner: its check of V²/P does not describe an LLC.
    fn llc_emi_suggestion(&self) -> ne::Suggestion {
        self.memo.get("llc_emi_suggestion", self.llc_emi_key(), || {
            let (corners, r_in) = self.llc_emi_inputs();
            let src: Vec<Sources> = corners.into_iter().map(|c| c.1).collect();
            let bank = self.llc_caps_models().input.parts;
            let mut g = ne::suggest(&src, &bank, &self.llc_emi.build, r_in);
            let t = ne::Build { l_dm: g.l_dm, l_cm: g.l_cm, cy: g.cy, rd: g.rd, cd: g.cd, ..self.llc_emi.build.clone() };
            let plants = self.llc_emi_plants();
            if !le::filter_loops_pass(&plants, &self.llc_ctl.build, &bank, &t) {
                if let Some((rd, cd)) = le::damping_for_loop(&plants, &self.llc_ctl.build, &bank, &t) {
                    (g.rd, g.cd) = (rd, cd);
                }
            }
            g
        })
    }

    /// While following, apply the suggested inductors, Y capacitors and damping (they do not change the losses).
    pub(crate) fn sync_llc_emi(&mut self) {
        if !self.llc_emi.follow || !self.llc_xf_ready() || !self.memo.changed("sync_llc_emi", self.llc_emi_key()) {
            return;
        }
        let g = self.llc_emi_suggestion();
        let b = &mut self.llc_emi.build;
        (b.l_dm, b.l_cm, b.cy, b.rd, b.cd) = (g.l_dm, g.l_cm, g.cy, g.rd, g.cd);
        // Applying changed the build: record that key too, so the next frame does not repeat the work.
        self.memo.changed("sync_llc_emi", self.llc_emi_key());
    }

    pub(crate) fn llc_emi_problems(&self) -> Vec<String> {
        if !self.llc_xf_ready() {
            return Vec::new();
        }
        self.memo.get("llc_emi_problems", self.llc_emi_key(), || {
            let (corners, r_in) = self.llc_emi_inputs();
            let b = &self.llc_emi.build;
            let none = if b.filter { "" } else { " (no filter fitted: choose Fitted, the suggestion shows what it needs)" };
            let mut v: Vec<String> = ne::check(&corners, &self.llc_caps_models().input.parts, b, r_in)
                .iter()
                .filter(|p| !matches!(p, Problem::Interaction { .. }))
                .map(|p| match p {
                    Problem::Emission { .. } => format!("{}{none}", problem_text(p)),
                    _ => problem_text(p),
                })
                .collect();
            for (vin, load, l) in self.llc_emi_loops() {
                if !l.stable {
                    v.push(format!("The input filter and the stage are unstable together at Vin {vin} V, {:.0} % load: they would oscillate: more damping across the input bank, a larger input bank or a smaller DM inductor", load * 100.0));
                } else if l.margin < le::FILTER_MARGIN {
                    v.push(format!("The input filter comes close to oscillating with the stage at Vin {vin} V, {:.0} % load: |1 + Z·Y| falls to {:.2} at {} (at least {:.1}): more damping across the input bank, a larger input bank or a smaller DM inductor", load * 100.0, l.margin, crate::eng(l.f, "Hz"), le::FILTER_MARGIN));
                }
            }
            v
        })
    }

    pub(crate) fn llc_emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: conducted emissions and input filter", self.topology.name()));
        if !self.llc_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (corners, r_in) = self.llc_emi_inputs();
        let bank = self.llc_caps_models().input.parts;
        let sugg = self.llc_emi_suggestion();
        let here = self.memo.get("llc_emi_here", crate::memo::with_point(self.llc_emi_key(), vin, load), || self.llc_emi_sources(vin, load));
        let fs = self.llc_point().fs;
        let view = EmiView {
            corners: &corners,
            r_in,
            bank: &bank,
            sugg: &sugg,
            here: &here,
            vin,
            load,
            vin_min: self.spec.vin_min,
            fsw: fs,
            converter: self.topology.name().to_lowercase(),
            c_par_info: "One bridge leg's switching node to chassis".into(),
            note: match self.llc_variant() {
                Variant::Half => "LLC half bridge: DM from the current the upper switch draws in its half period (tab 5's input trace, nearly a half sine, so it holds the fundamental and falls fast); CM from the leg's mid-point, a 50 % square wave between the rails, with edges as slow as the node's zero-voltage swing. The harmonics move with the operating frequency: at the bottom of the frequency range the fundamental can fall below the standard's band, or into it. The corners are Vin min and max at full load. Not modelled: the transformer's primary-to-secondary capacitance, a large common-mode path when the output is earthed, ringing at the rectifier's turn-off. The V²/P line on the impedance plot is the ordinary converter's rule of thumb: it does not describe an LLC, so the check below decides.",
                Variant::Full => "LLC full bridge: DM from the tank's current rectified by the bridge (tab 5's input trace: at twice the operating frequency, so the fundamental is small); CM from one leg's mid-point, a 50 % square wave between the rails, with edges as slow as the node's zero-voltage swing. The two legs swing in antiphase and cancel as far as their capacitances match: enter the unbalance as the node capacitance. The harmonics move with the operating frequency. The corners are Vin min and max at full load. Not modelled: the transformer's primary-to-secondary capacitance, a large common-mode path when the output is earthed, ringing at the rectifier's turn-off. The V²/P line on the impedance plot is the ordinary converter's rule of thumb: it does not describe an LLC, so the check below decides.",
            },
        };
        emi_panel(ui, &mut self.llc_emi, &view);

        ui.separator();
        ui.strong("The filter with the stage");
        ui.small("The filter's output impedance Z against the stage's input admittance Y from the linearised tank, with tab 7's loop closed. Both are stable alone, so together they are stable while 1 + Z·Y does not wind round the origin; |1 + Z·Y| shows how near. In its loop's bandwidth the stage is a negative resistance, and above it the tank carries the output capacitor to the bus.");
        egui::Grid::new("llc-emi-loop").num_columns(5).striped(true).show(ui, |ui| {
            for h in ["Vin", "Load", "Together", "|1 + Z·Y| smallest", "at"] {
                ui.strong(h);
            }
            ui.end_row();
            for (v, x, l) in self.llc_emi_loops() {
                ui.label(format!("{v} V"));
                ui.label(format!("{:.0} %", x * 100.0));
                if l.stable { ui.label("stable") } else { ui.colored_label(egui::Color32::RED, "unstable") };
                let m = format!("{:.2}", l.margin);
                if l.margin < le::FILTER_MARGIN { ui.colored_label(egui::Color32::RED, m) } else { ui.monospace(m) };
                ui.monospace(crate::eng(l.f, "Hz"));
                ui.end_row();
            }
        });

        ui.separator();
        let problems = self.llc_emi_problems();
        if problems.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔ No problems (emissions at Vin min and max, full load; the filter with the loop at full and lightest load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Status, Tab};
    use opd_core::llc::Secondary;
    use opd_core::ni_emi::Standard;
    use opd_core::topology::Topology;

    /// The filter against the stage: the half bridge's CISPR 32 class B filter as the shared suggestion left it (5.6 mH, 109 Ω + 1 µF on the 1 µF bank), which rang in LTspice, is flagged; the suggestion with the raised damping clears every corner.
    #[test]
    fn llc_filter_loop() {
        let t = Topology::LlcHalfBridge;
        let Some(mut app) = crate::xfmr_llc_tab::tests::app(t, "ETD39") else { return };
        app.vin = app.spec.vin_min;
        crate::llc_losses_tab::tests::solved(&mut app, t);
        app.sync_llc_control();
        app.llc_emi.follow = true;
        app.sync_llc_emi();
        assert!(app.llc_emi_problems().is_empty(), "{:?}", app.llc_emi_problems());
        assert!(app.llc_emi_loops().iter().all(|x| x.2.stable && x.2.margin >= le::FILTER_MARGIN), "{:?}", app.llc_emi_loops());
        assert_eq!(app.llc_emi_loops().len(), 4);
        let b = app.llc_emi.build.clone();
        assert!(b.l_dm > 1e-3 && b.cd > 1e-6, "the case the test is for: {b:?}");
        app.llc_emi.follow = false;
        (app.llc_emi.build.l_dm, app.llc_emi.build.rd, app.llc_emi.build.cd) = (5.6e-3, 109.41, 1e-6);
        let p = app.llc_emi_problems();
        assert!(p.iter().any(|x| x.contains("oscillat")), "{p:?}");
        // Near the frequency it rang at.
        let worst = app.llc_emi_loops().into_iter().map(|x| x.2).fold(None::<le::FilterLoop>, |a, l| if a.is_none_or(|a| l.margin < a.margin) { Some(l) } else { a }).unwrap();
        assert!(worst.f > 1000.0 && worst.f < 1500.0, "{worst:?}");
    }

    /// 360-420 V → 24 V / 12.5 A in both bridges, losses fed back: the suggested filter clears both standards; no filter is flagged; the filter survives save and open; the tab draws.
    #[test]
    fn llc_tab_8() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            let mut app = crate::stage_llc_tab::tests::design(t);
            app.llc.secondary = Secondary::CenterTap;
            app.vin = app.spec.vin_min;
            crate::llc_losses_tab::tests::solved(&mut app, t);
            for std in [Standard::Cispr32(opd_core::emi::Class::B), Standard::Cispr25(3)] {
                app.llc_emi.build.standard = std;
                app.sync_llc_emi();
                assert!(app.llc_emi_problems().is_empty(), "{t:?} {std:?}: {:?}", app.llc_emi_problems());
                assert_eq!(app.status(Tab::Emi), Status::Done, "{t:?}");
                assert!(app.llc_emi.build.l_dm > 0.0, "{t:?}");
            }
            let ctx = eframe::egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
                    eframe::egui::CentralPanel::default().show(ui, |ui| app.llc_emi_tab(ui));
                });
                out.textures_delta.clear();
            }
            app.llc_emi.build.filter = false;
            let p = app.llc_emi_problems();
            assert!(p.iter().any(|x| x.starts_with("Conducted emission") && x.contains("no filter fitted")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Emi), Status::Problems);
            app.llc_emi.follow = false;
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.llc_emi.build, app.llc_emi.build, "{t:?}");
            assert!(!other.llc_emi.follow);
        }
    }
}
