// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 8 for the SEPIC (slice 6): conducted emissions against CISPR 32 or CISPR 25 and the DC input filter with suggestions and the
//! Middlebrook check. The panel, filter model and suggestions are the non-isolated family's (`ni_emi_tab::emi_panel`, `opd_core::ni_emi`); the
//! sources are the SEPIC's (`opd_core::sepic_emi`, `design/sepic_emi.md`).

use eframe::egui;
use opd_core::emi::Sources;
use opd_core::ni_emi::{self as ne, Problem};
use opd_core::sepic;
use opd_core::sepic_emi as se;
use opd_core::sepic_switching as ssw;

use crate::ni_emi_tab::{emi_panel, problem_text, EmiView, NiEmi};
use crate::App;

impl App {
    /// [`App::sepic_ctl_key`] plus the tab 8 build.
    pub(crate) fn sepic_emi_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.sepic_ctl_key(), &self.sepic_emi.build))
    }

    /// Noise sources at (vin, load) on the fed-back stage, edges from the tab 4 switching time.
    fn sepic_emi_sources(&self, vin: f64, load: f64) -> Sources {
        let (s, parts) = (self.sepic_spec(), self.sepic_run_parts());
        let p = sepic::operate(&s, &parts, vin, load);
        let t_edge = ssw::evaluate(&s, &self.sepic_sw.build, &p).times.map_or(0.0, |t| 0.5 * (t.t_rise + t.t_fall));
        se::sources(&s, &p, t_edge, self.sepic_emi.build.standard.f_max())
    }

    /// Sources at Vin min and max, full load, and the converter's input resistance V²/P at Vin min, full load (the input power from the
    /// tab 6 budget).
    pub(crate) fn sepic_emi_inputs(&self) -> (Vec<(f64, Sources)>, f64) {
        self.memo.get("sepic_emi_inputs", self.sepic_emi_key(), || {
            let s = self.sepic_spec();
            let corners = [s.vin_min, s.vin_max].iter().map(|&v| (v, self.sepic_emi_sources(v, 1.0))).collect();
            let b = self.sepic_budget_at(s.vin_min, 1.0);
            (corners, s.vin_min * s.vin_min / (b.p_out + b.p_loss).max(1e-9))
        })
    }

    /// While following, apply the suggested inductors, Y capacitors and damping (they do not change the losses).
    pub(crate) fn sync_sepic_emi(&mut self) {
        if !self.sepic_emi.follow || !self.sepic_ind_ready() {
            return;
        }
        if !self.memo.changed("sync_sepic_emi", self.sepic_emi_key()) {
            return;
        }
        let g = self.sepic_emi_suggestion();
        let b = &mut self.sepic_emi.build;
        (b.l_dm, b.l_cm, b.cy, b.rd, b.cd) = (g.l_dm, g.l_cm, g.cy, g.rd, g.cd);
        self.memo.changed("sync_sepic_emi", self.sepic_emi_key());
    }

    /// The tab 8 suggestion for the design as it stands, cached (it re-runs the spectra for every ladder step).
    fn sepic_emi_suggestion(&self) -> ne::Suggestion {
        self.memo.get("sepic_emi_suggestion", self.sepic_emi_key(), || {
            let (corners, r_in) = self.sepic_emi_inputs();
            let src: Vec<Sources> = corners.into_iter().map(|c| c.1).collect();
            ne::suggest(&src, &self.sepic_caps_models().input.parts, &self.sepic_emi.build, r_in)
        })
    }

    pub(crate) fn sepic_emi_problems(&self) -> Vec<String> {
        self.memo.get("sepic_emi_problems", self.sepic_emi_key(), || self.sepic_emi_problems_now())
    }

    fn sepic_emi_problems_now(&self) -> Vec<String> {
        if !self.sepic_ind_ready() {
            return Vec::new();
        }
        let (corners, r_in) = self.sepic_emi_inputs();
        let b = &self.sepic_emi.build;
        let none = if b.filter { "" } else { " (no filter fitted: choose Fitted, the suggestion shows what it needs)" };
        ne::check(&corners, &self.sepic_caps_models().input.parts, b, r_in)
            .iter()
            .map(|p| match p {
                Problem::Emission { .. } => format!("{}{none}", problem_text(p)),
                _ => problem_text(p),
            })
            .collect()
    }

    pub(crate) fn sepic_emi_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: conducted emissions and input filter", self.topology.name()));
        if !self.sepic_ind_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let (corners, r_in) = self.sepic_emi_inputs();
        let bank = self.sepic_caps_models().input.parts;
        let sugg = self.sepic_emi_suggestion();
        let here = self.memo.get("sepic_emi_here", crate::memo::with_point(self.sepic_emi_key(), vin, load), || self.sepic_emi_sources(vin, load));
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
            converter: self.topology.name().to_lowercase().replace('ć', "c"),
            c_par_info: "Switch node to chassis".into(),
            note: match self.topology {
                opd_core::topology::Topology::Zeta => "Zeta sources: the series switch carries the source current, so the DM current is the AC part of the switch current (pulsed: a noisy input, like a buck's); the CM source is the node after the switch (Vin / −Vo', 0 while idle in DCM). The diode node's own swing is not counted as a second CM source, and a coupled inductor's winding capacitance is not modelled.",
                opd_core::topology::Topology::Cuk => "Ćuk sources: the DM current is the AC part of L1's current (continuous: a quiet input, like a boost's); the CM source is the switch node (0 / Vin + Vo', Vin while idle in DCM). The diode node's own swing is not counted as a second CM source, and a coupled inductor's winding capacitance is not modelled.",
                _ => "SEPIC sources: the DM current is the AC part of L1's current (continuous: a quiet input, like a boost's); the CM source is the switch node (0 / Vin + Vo', Vin while idle in DCM). The diode node's own swing (−Vin / Vo') is not counted as a second CM source, and a coupled inductor's winding capacitance is not modelled.",
            },
        };
        emi_panel(ui, &mut self.sepic_emi, &view);

        ui.separator();
        let problems = self.sepic_emi_problems();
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
    use super::NiEmi;
    use crate::App;
    use eframe::egui;
    use opd_core::topology::Topology;

    /// Tab 8 draws, follows its suggestions to a design with no emission problem, and the build survives a project round trip.
    #[test]
    fn tab_8_draws_and_saves() {
        let mut app = App::new(None);
        app.topology = Topology::Sepic;
        app.spec.vin_min = 24.0;
        app.spec.vin_max = 48.0;
        app.spec.outputs[0].vout = 12.0;
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.sync_sepic();
                app.sync_sepic_ind();
                app.sync_sepic_control();
                app.sync_sepic_emi();
                egui::CentralPanel::default().show(ui, |ui| app.sepic_emi_tab(ui));
            });
            out.textures_delta.clear();
        }
        assert!(app.sepic_emi.build.l_dm > 0.0 || app.sepic_emi.build.l_cm > 0.0, "the filter follows its suggestion");
        let problems = app.sepic_emi_problems();
        assert!(problems.is_empty(), "{problems:?}");
        app.sepic_emi.build.cy = 2.2e-9;
        app.sepic_emi.follow = false;
        let proj = app.to_project();
        let mut other = App::new(None);
        other.apply_project(proj);
        assert_eq!(other.sepic_emi.build, app.sepic_emi.build);
        assert!(!other.sepic_emi.follow);
        let _ = NiEmi::default();
    }
}
