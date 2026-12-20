// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 5 for the bridge family (slice 5): the input and output capacitor banks and, for the half bridge, the split capacitor or,
//! for the full bridge with one, the blocking capacitor: what they need, their currents, losses, ripple and ratings
//! (`opd_core::bridge_capacitors`, `design/bridge_capacitors.md`).

use eframe::egui;
use egui_plot::Line;
use opd_core::bridge::{self as br, Spec, Variant};
use opd_core::bridge_capacitors::{self as bc, Build, Problem};

use crate::caps_tab::bank_editor;
use crate::ni_caps_tab::{bank_header, rating_after_add};
use crate::{eng, plot_frame, winding_colour, App};

pub fn problem_text(p: &Problem, v: Variant) -> String {
    match p {
        Problem::EmptyBank { side } => format!("{} bank has no capacitors", side.name(v)),
        Problem::PartCurrent { side, part, i, limit } => {
            format!("{} bank, {part}: {} RMS per part above its rating {}", side.name(v), eng(*i, "A"), eng(*limit, "A"))
        }
        Problem::Ripple { side, vin, ripple, limit } => {
            format!("{} ripple {} p-p at Vin {vin} V, full load (limit {})", side.name(v), eng(*ripple, "V"), eng(*limit, "V"))
        }
        Problem::Voltage { side, v: x, limit } => {
            format!("{} bank: {} DC above {} (the derated voltage rating)", side.name(v), eng(*x, "V"), eng(*limit, "V"))
        }
    }
}

impl App {
    /// The stage as built and the output inductance it runs at (tab 3's choice).
    fn bridge_caps_inputs(&self) -> (Spec, f64) {
        (self.bridge_fed(), self.ni_l_eff())
    }

    /// The banks in use: the user's, or the starting banks for this stage until the tab is first opened.
    /// The banks as the control loop, the input filter and the LTspice files should see them (DC bias at the highest DC voltage).
    pub(crate) fn bridge_caps_models(&self) -> Build {
        let (s, _) = self.bridge_caps_inputs();
        self.bridge_caps_build().effective_worst(&s)
    }

    pub(crate) fn bridge_caps_build(&self) -> Build {
        self.bridge_caps.clone().unwrap_or_else(|| {
            // Sized on the ideal stage, so the starting banks do not move with the fed-back losses.
            Build::new(&self.bridge_built(), self.ni_l_eff())
        })
    }

    pub(crate) fn bridge_caps_problems(&self) -> Vec<String> {
        if !self.bridge_xf_ready() {
            return Vec::new();
        }
        let (s, l) = self.bridge_caps_inputs();
        let b = self.bridge_caps_build();
        let key = crate::memo::fingerprint(&(&s, l, &b));
        let v = s.variant;
        self.memo.get("bridge_caps_problems", key, || bc::check(&s, l, &b).iter().map(|p| problem_text(p, v)).collect())
    }

    pub(crate) fn bridge_caps_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: capacitors", self.topology.name()));
        if !self.bridge_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        ui.label(
            "The tables are the parts you use (they start as typical parts: type your datasheet values, with the \
             capacitance a ceramic keeps at its DC voltage). What the design needs is shown above each bank.",
        );
        self.op_sliders(ui);
        let (s, l) = self.bridge_caps_inputs();
        let v = s.variant;
        let (vin, load) = (self.vin, self.load);
        let p = br::operate(&s, l, vin, load);
        let lib = self.db.as_ref().and_then(|d| d.borrow().capacitors().ok()).unwrap_or_default();
        if self.bridge_caps.is_none() {
            self.bridge_caps = Some(self.bridge_caps_build());
        }
        let b = self.bridge_caps.as_mut().unwrap();
        let r = bc::evaluate(&s, l, b, &p);
        let [need_in, need_out, need_mid] = bc::needs(&s, l, b);
        let derating = b.derating;
        let mid = bc::has_mid(&s);

        ui.add_space(4.0);
        ui.strong("Input capacitors");
        ui.small(match v {
            Variant::HalfBridge => "They carry the AC part of the current the upper switch draws from the source in its pulse; the source supplies only the average (C1).",
            _ => "They carry the AC part of the primary current, drawn in both pulses; the source supplies only the average (C1).",
        });
        bank_header(ui, "br-in", &mut b.input, &mut b.ripple_in, s.vin_min, s.vin_max, "Vin min", derating, &need_in, r.ripple_in, r.i_in, s.fsw);
        if let Some(x) = bank_editor(ui, "br-bank-in", &mut b.input.parts, false, true, Some(&r.input), &lib) {
            b.input.v_rated = rating_after_add(b.input.v_rated, x);
        }

        ui.separator();
        ui.strong("Output capacitors");
        ui.small(if s.secondary == br::Secondary::CurrentDoubler {
            "They carry the AC part of the sum of the two interleaved inductor currents (the ripple partly cancels); the load draws a constant current (C2)."
        } else {
            "They carry the AC part of the output inductor current (a triangle at twice the switching frequency); the load draws a constant current (C2)."
        });
        bank_header(ui, "br-out", &mut b.output, &mut b.ripple_out, s.vout, s.vout, "Vout", derating, &need_out, r.ripple_out, r.i_out, s.fsw);
        if let Some(x) = bank_editor(ui, "br-bank-out", &mut b.output.parts, false, true, Some(&r.output), &lib) {
            b.output.v_rated = rating_after_add(b.output.v_rated, x);
        }

        if mid {
            ui.separator();
            let name = if v == Variant::HalfBridge { "Split capacitor (two identical: this table is one of them)" } else { "Blocking capacitor (in series with the primary)" };
            ui.strong(name);
            ui.small(if v == Variant::HalfBridge {
                "Two capacitors across the input; the mid-point between them is one end of the primary. Each holds Vin/2 and carries half the primary current (C3). Their ripple moves the mid-point and unbalances the pulses' volt-seconds (C4); the stage (tab 2) takes the capacitance you enter here."
            } else {
                "In series with the primary: it holds the DC bias of a pulse mismatch and the ripple of the pulse charge (C3, C4); the stage (tab 2) takes the capacitance you enter here. Remove it on tab 2 to run without."
            });
            let ref_name = if v == Variant::HalfBridge { "Vin min / 2" } else { "Vin min" };
            let dc = bc::mid_dc(&s, l);
            bank_header(ui, "br-mid", &mut b.mid, &mut b.ripple_mid, bc::mid_ref(&s), dc, ref_name, derating, &need_mid, r.ripple_mid, r.i_mid, s.fsw);
            if let Some(x) = bank_editor(ui, "br-bank-mid", &mut b.mid.parts, false, true, r.mid.as_ref(), &lib) {
                b.mid.v_rated = rating_after_add(b.mid.v_rated, x);
            }
        } else if v == Variant::FullBridge {
            ui.separator();
            ui.small("No blocking capacitor (tab 2): a pulse mismatch drives a DC bias current through the primary (B11).");
        }

        ui.horizontal(|ui| {
            ui.label("Voltage derating (all banks)");
            let mut pct = b.derating * 100.0;
            if ui.add(crate::typed(&mut pct).range(10.0..=100.0).suffix(" % of the rating")).changed() {
                b.derating = pct / 100.0;
            }
            ui.separator();
            let m = r.mid.as_ref().map_or(String::new(), |c| format!(", {} {}", if v == Variant::HalfBridge { "split (both)" } else { "blocking" }, eng(if v == Variant::HalfBridge { 2.0 * c.loss } else { c.loss }, "W")));
            ui.label(format!("ESR losses at this point: input {}, output {}{m}", eng(r.input.loss, "W"), eng(r.output.loss, "W")));
        });
        ui.small(
            "Currents shared over the harmonics of the real waveform (each part by its impedance); ripple from ESR and C \
             without the ESL edge spikes. Not modelled: the leakage inductance's current steps (the phase-shifted bridge's commutation is in the input current), ceramic capacitance loss with \
             DC bias and temperature (enter the effective value), ageing, the load step (C7).",
        );

        ui.separator();
        ui.strong(format!("Ripple over one period at Vin {vin} V, {:.0} % load", load * 100.0));
        let mv = |tr: &opd_core::waveform::Trace| -> Vec<[f64; 2]> { tr.iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect() };
        let cols = if mid { 3 } else { 2 };
        ui.columns(cols, |c| {
            let link = egui::Id::unique("br-ripple");
            c[0].label("Input");
            plot_frame("br-rip-in", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[0], |pl| {
                pl.line(Line::new("Input ripple", mv(&r.v_in)).color(winding_colour(0)).width(1.5).allow_band(false));
            });
            c[1].label("Output");
            plot_frame("br-rip-out", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[1], |pl| {
                pl.line(Line::new("Output ripple", mv(&r.v_out)).color(winding_colour(1)).width(1.5).allow_band(false));
            });
            if cols == 3 {
                c[2].label(if v == Variant::HalfBridge { "Split capacitor" } else { "Blocking capacitor" });
                plot_frame("br-rip-mid", link, 170.0, "t (µs)", "ΔV (mV)").show(&mut c[2], |pl| {
                    pl.line(Line::new("Mid ripple", mv(&r.v_mid)).color(winding_colour(2)).width(1.5).allow_band(false));
                });
            }
        });

        ui.separator();
        let problems = self.bridge_caps_problems();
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
    use crate::bridge_switching_tab::tests::app;
    use crate::{App, Status, Tab};
    use opd_core::bridge::Secondary;
    use opd_core::topology::Topology;

    /// 36-60 V → 12 V / 20 A in every bridge with the starting banks: tab 5 has no problems and is done; a 50 V input rating is
    /// flagged; the half bridge's capacitor and the full bridge's blocking capacitor are checked and fed back to the stage; the banks
    /// survive save and open.
    #[test]
    fn bridge_tab_5() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            let mut app = app(t, Secondary::CenterTap);
            if t == Topology::FullBridge {
                app.bridge.c_block = Some(4.7e-6);
            }
            assert_eq!(app.status(Tab::Capacitors), Status::Done, "{t:?}: {:?}", app.bridge_caps_problems());
            let mut b = app.bridge_caps_build();
            b.input.v_rated = 50.0;
            app.bridge_caps = Some(b);
            let p = app.bridge_caps_problems();
            assert!(p.iter().any(|x| x.starts_with("Input bank: 60.00 V DC")), "{t:?}: {p:?}");
            assert_eq!(app.status(Tab::Capacitors), Status::Problems);
            let b = app.bridge_caps.as_mut().unwrap();
            b.input.v_rated = 100.0;
            if !matches!(t, Topology::PushPull | Topology::PhaseShiftedFullBridge) {
                // The capacitance entered here is the stage's.
                b.mid.parts[0].c = 3.3e-6;
                let built = app.bridge_built();
                match t {
                    Topology::HalfBridge => assert_eq!(built.c_split, 3.3e-6),
                    _ => assert_eq!(built.c_block, Some(3.3e-6)),
                }
                app.bridge_caps.as_mut().unwrap().mid.parts.clear();
                assert!(app.bridge_caps_problems().iter().any(|x| x.ends_with("bank has no capacitors")), "{t:?}");
            } else {
                assert!(app.bridge_caps.as_ref().unwrap().mid.parts.is_empty());
            }
            let mut other = App::new(None);
            let notes = other.apply_project(app.to_project());
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(other.bridge_caps, app.bridge_caps, "{t:?}");
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 5 for each bridge draws without a panic (headless).
    #[test]
    fn tab_5_draws() {
        for t in [opd_core::topology::Topology::PushPull, opd_core::topology::Topology::HalfBridge, opd_core::topology::Topology::FullBridge] {
            for sec in opd_core::bridge::Secondary::ALL {
                let mut app = crate::bridge_switching_tab::tests::app(t, sec);
                if t == opd_core::topology::Topology::FullBridge {
                    app.bridge.c_block = Some(4.7e-6);
                }
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| app.bridge_caps_tab(ui));
                    });
                    out.textures_delta.clear();
                }
                assert!(app.bridge_caps.is_some(), "{t:?}");
            }
        }
    }
}
