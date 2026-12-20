// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 for the forward family (slice 3): the input and output capacitor banks and, in the active clamp, the clamp
//! capacitor: what they need, their currents, losses, ripple and ratings (`opd_core::fwd_capacitors`,
//! `design/forward_capacitors.md`).

use eframe::egui;
use egui_plot::Line;
use opd_core::forward::{self as fw, Spec, Variant};
use opd_core::fwd_capacitors::{self as fc, Build, Problem};

use crate::caps_tab::bank_editor;
use crate::ni_caps_tab::{bank_header, rating_after_add};
use crate::{eng, plot_frame, winding_colour, App};

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::EmptyBank { side } => format!("{} bank has no capacitors", side.name()),
        Problem::PartCurrent { side, part, i, limit } => {
            format!("{} bank, {part}: {} RMS per part above its rating {}", side.name(), eng(*i, "A"), eng(*limit, "A"))
        }
        Problem::Ripple { side, vin, ripple, limit } => {
            format!("{} ripple {} p-p at Vin {vin} V, full load (limit {})", side.name(), eng(*ripple, "V"), eng(*limit, "V"))
        }
        Problem::Voltage { side, v, limit } => {
            format!("{} bank: {} DC above {} (the derated voltage rating)", side.name(), eng(*v, "V"), eng(*limit, "V"))
        }
    }
}

impl App {
    /// The stage as built and the output inductance it runs at (tab 3's choice).
    fn fwd_caps_inputs(&self) -> (Spec, f64) {
        (self.fwd_fed(), self.ni_l_eff())
    }

    /// The banks in use: the user's, or the starting banks for this stage until the tab is first opened (sized on
    /// the ideal stage, so they do not move with the fed-back losses).
    /// The banks as the control loop, the input filter and the LTspice files should see them (DC bias at the highest DC voltage).
    pub(crate) fn fwd_caps_models(&self) -> Build {
        let (s, l) = self.fwd_caps_inputs();
        self.fwd_caps_build().effective_worst(&s, l)
    }

    pub(crate) fn fwd_caps_build(&self) -> Build {
        self.fwd_caps.clone().unwrap_or_else(|| {
            let s = self.fwd_built();
            let mut b = Build::new(&s, self.out_l());
            // With the losses fed back the turns ratio aims at the tab 1 max duty at Vin min (E10), above the ideal
            // stage's: rate the starting clamp capacitor for V_c = Vin·D/(1 − D) there (K8).
            let d = self.spec.dmax.clamp(0.0, 0.95);
            if s.variant == Variant::ActiveClamp {
                let v_c = s.vin_min * d / (1.0 - d);
                b.clamp.v_rated = b.clamp.v_rated.max(opd_core::ni_capacitors::standard_rating(v_c, b.derating));
            }
            b
        })
    }

    pub(crate) fn fwd_caps_problems(&self) -> Vec<String> {
        if !self.fwd_xf_ready() {
            return Vec::new();
        }
        let (s, l) = self.fwd_caps_inputs();
        let b = self.fwd_caps_build();
        let key = crate::memo::fingerprint(&(&s, l, &b));
        self.memo.get("fwd_caps_problems", key, || fc::check(&s, l, &b).iter().map(problem_text).collect())
    }

    pub(crate) fn fwd_caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: input, output and clamp capacitors", self.topology.name()));
        if !self.fwd_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        ui.label(
            "The tables are the parts you use (they start as typical parts: type your datasheet values, with the \
             capacitance a ceramic keeps at its DC voltage). What the design needs is shown above each bank.",
        );
        self.op_sliders(ui);
        let (s, l) = self.fwd_caps_inputs();
        let v = s.variant;
        let (vin, load) = (self.vin, self.load);
        let p = fw::operate(&s, l, vin, load);
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        if self.fwd_caps.is_none() {
            self.fwd_caps = Some(self.fwd_caps_build());
        }
        let b = self.fwd_caps.as_mut().unwrap();
        let r = fc::evaluate(&s, b, &p);
        let [need_in, need_out, need_clamp] = fc::needs(&s, l, b);
        let derating = b.derating;

        ui.add_space(4.0);
        ui.strong("Input capacitors");
        ui.small(match v {
            Variant::ActiveClamp => "They carry the AC part of the primary current, drawn while the switch is on; the source supplies only its average (K1).",
            _ => "They carry the AC part of the primary current while the switch is on and take back the magnetising current the reset returns; the source supplies only the average (K1).",
        });
        bank_header(ui, "fwd-in", &mut b.input, &mut b.ripple_in, s.vin_min, s.vin_max, "Vin min", derating, &need_in, r.ripple_in, r.i_in, s.fsw);
        if let Some(x) = bank_editor(ui, "fwd-bank-in", &mut b.input.parts, false, true, Some(&r.input), &lib) {
            b.input.v_rated = rating_after_add(b.input.v_rated, x);
        }

        ui.separator();
        ui.strong("Output capacitors");
        ui.small("They carry the AC part of the output inductor current (a triangle); the load draws a constant current (K2).");
        bank_header(ui, "fwd-out", &mut b.output, &mut b.ripple_out, s.vout, s.vout, "Vout", derating, &need_out, r.ripple_out, r.i_out, s.fsw);
        if let Some(x) = bank_editor(ui, "fwd-bank-out", &mut b.output.parts, false, true, Some(&r.output), &lib) {
            b.output.v_rated = rating_after_add(b.output.v_rated, x);
        }

        if v == Variant::ActiveClamp {
            ui.separator();
            ui.strong("Clamp capacitor");
            ui.small(
                "It sits across the primary with the clamp FET and carries the magnetising current, +I_m/2 to −I_m/2, over \
                 the off-time (K3). Its ripple limit is a share of the clamp voltage at the same point; a small ripple also \
                 keeps the Lm–C resonance slow against the off-time (K4).",
            );
            let vc_dc = fc::clamp_dc(&s, l);
            bank_header(ui, "fwd-clamp", &mut b.clamp, &mut b.ripple_clamp, p.v_clamp, vc_dc, "V_c", derating, &need_clamp, r.ripple_clamp, r.i_clamp, s.fsw);
            if let Some(x) = bank_editor(ui, "fwd-bank-clamp", &mut b.clamp.parts, false, true, r.clamp.as_ref(), &lib) {
                b.clamp.v_rated = rating_after_add(b.clamp.v_rated, x);
            }
            let c = b.clamp.capacitance();
            if c > 0.0 && s.lm > 0.0 {
                let t_res = 2.0 * std::f64::consts::PI * (s.lm * c).sqrt();
                let t_off = 1.0 / s.fsw - p.t_on;
                ui.small(format!(
                    "Clamp voltage {} at this point (highest {} at Vin min). Lm–C resonant period {} = {:.1} × the off-time.",
                    eng(p.v_clamp, "V"),
                    eng(vc_dc, "V"),
                    eng(t_res, "s"),
                    t_res / t_off
                ));
            }
        }

        ui.horizontal(|ui| {
            ui.label("Voltage derating (all banks)");
            let mut pct = b.derating * 100.0;
            if ui.add(crate::typed(&mut pct).range(10.0..=100.0).suffix(" % of the rating")).changed() {
                b.derating = pct / 100.0;
            }
            ui.separator();
            let clamp = r.clamp.as_ref().map_or(String::new(), |c| format!(", clamp {}", eng(c.loss, "W")));
            ui.label(format!("ESR losses at this point: input {}, output {}{clamp}", eng(r.input.loss, "W"), eng(r.output.loss, "W")));
        });
        ui.small(
            "Currents shared over the harmonics of the real waveform (each part by its impedance); ripple from ESR and C \
             without the ESL edge spikes. Not modelled: the leakage inductance's current steps (K6), ceramic capacitance \
             loss with DC bias and temperature (enter the effective value), ageing, the load step (K7).",
        );

        ui.separator();
        ui.strong(format!("Ripple over one period at Vin {vin} V, {:.0} % load", load * 100.0));
        let mv = |tr: &opd_core::waveform::Trace| -> Vec<[f64; 2]> { tr.iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect() };
        let cols = if v == Variant::ActiveClamp { 3 } else { 2 };
        ui.columns(cols, |c| {
            let link = egui::Id::unique("fwd-ripple");
            c[0].label("Input");
            plot_frame("fwd-rip-in", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[0], |pl| {
                pl.line(Line::new("Input ripple", mv(&r.v_in)).color(winding_colour(0)).width(1.5).allow_band(false));
            });
            c[1].label("Output");
            plot_frame("fwd-rip-out", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[1], |pl| {
                pl.line(Line::new("Output ripple", mv(&r.v_out)).color(winding_colour(1)).width(1.5).allow_band(false));
            });
            if cols == 3 {
                c[2].label("Clamp");
                plot_frame("fwd-rip-clamp", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[2], |pl| {
                    pl.line(Line::new("Clamp ripple", mv(&r.v_clamp)).color(winding_colour(2)).width(1.5).allow_band(false));
                });
            }
        });

        ui.separator();
        let problems = self.fwd_caps_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::fwd_switching_tab::tests::app;
    use crate::{App, Status, Tab};
    use opd_core::topology::Topology;

    /// 36-75 V → 12 V / 4 A in each forward stage with the starting banks: tab 5 has no problems and is done; an
    /// 80 V input rating is flagged (75 V above 64 V); the active clamp's clamp bank is checked; the banks survive
    /// save and open.
    #[test]
    fn forward_tab_5() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = app(t);
            assert_eq!(app.status(Tab::Capacitors), Status::Done, "{t:?}: {:?}", app.fwd_caps_problems());
            let mut b = app.fwd_caps_build();
            b.input.v_rated = 80.0;
            app.fwd_caps = Some(b);
            let p = app.fwd_caps_problems();
            assert!(p.iter().any(|x| x.starts_with("Input bank: 75.00 V DC")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Capacitors), Status::Problems);
            let b = app.fwd_caps.as_mut().unwrap();
            b.input.v_rated = 100.0;
            b.clamp.parts.clear();
            let clamp = app.fwd_caps_problems().iter().any(|x| x.starts_with("Clamp bank has no capacitors"));
            assert_eq!(clamp, t == Topology::ForwardActiveClamp, "{t:?}");
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.fwd_caps, app.fwd_caps, "{t:?}");
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 5 for each forward stage draws without a panic (headless).
    #[test]
    fn tab_5_draws() {
        for t in [opd_core::topology::Topology::ForwardSingle, opd_core::topology::Topology::ForwardTwoSwitch, opd_core::topology::Topology::ForwardActiveClamp] {
            let mut app = crate::fwd_switching_tab::tests::app(t);
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.fwd_caps_tab(ui));
                });
                out.textures_delta.clear();
            }
            assert!(app.fwd_caps.is_some(), "{t:?}");
        }
    }
}
