// SPDX-License-Identifier: GPL-3.0-or-later
//! Tabs 1 and 2 for the boost PFC (slice 4): the line and bus requirements, and the power stage with the inductance,
//! the currents over the line cycle and the waveforms (`opd_core::pfc`, `design/pfc_stage.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle};
use opd_core::pfc;

use crate::help::Help;
use crate::{eng, number_hint, plot_frame, winding_colour, App};

/// The boost PFC's requirements (tab 1; kept apart from the DC-input requirements of the other families).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PfcReq {
    pub vac_min: f64,
    pub vac_max: f64,
    pub f_line: f64,
    pub vout: f64,
    pub pout: f64,
    pub fsw: f64,
    /// Peak-to-peak inductor ripple as a share of the peak line current.
    pub ripple: f64,
    /// Boost diode forward drop, and the bridge's total drop (V).
    pub vf: f64,
    pub v_bridge: f64,
    /// Hold-up: the bus may sag to `vmin_holdup` for `holdup_time` after the line drops out (tab 5).
    pub holdup_time: f64,
    pub vmin_holdup: f64,
    /// Hold the ripple target at the lowest line voltage only (smaller inductance, more ripple at high line).
    #[serde(default)]
    pub size_low_line: bool,
}

impl Default for PfcReq {
    fn default() -> Self {
        PfcReq {
            vac_min: 85.0,
            vac_max: 265.0,
            f_line: 50.0,
            vout: 400.0,
            pout: 300.0,
            fsw: 100e3,
            ripple: 0.3,
            vf: 1.5,
            v_bridge: 1.8,
            holdup_time: 20e-3,
            vmin_holdup: 300.0,
            size_low_line: false,
        }
    }
}

/// The PFC design the user owns: the requirements, the inductance and whether it follows the suggestion.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PfcDesign {
    pub req: PfcReq,
    /// Inductance (H).
    pub l: f64,
    pub follow: bool,
    /// Line voltage the tab 2 plot shows (V; 0 = the lowest line). Not a design value.
    #[serde(default, skip_serializing)]
    pub view_vac: f64,
}

impl Default for PfcDesign {
    fn default() -> Self {
        PfcDesign { req: PfcReq::default(), l: 1e-3, follow: true, view_vac: 0.0 }
    }
}

impl PfcDesign {
    /// The stage the tabs work on (ideal until the losses tab feeds a loss back).
    pub(crate) fn spec(&self) -> pfc::Spec {
        let r = &self.req;
        pfc::Spec {
            vac_min: r.vac_min,
            vac_max: r.vac_max,
            f_line: r.f_line,
            vout: r.vout,
            pout: r.pout,
            fsw: r.fsw,
            vf: r.vf,
            v_bridge: r.v_bridge,
            ripple: r.ripple,
            p_loss: 0.0,
        }
    }
}

impl App {
    pub(crate) fn pfc_spec(&self) -> pfc::Spec {
        self.pfc.spec()
    }

    /// The inductance the ripple target asks for, over the whole line range or at the lowest line only (tab 1 choice).
    pub(crate) fn pfc_suggest_l(&self) -> f64 {
        pfc::suggest_l_at(&self.pfc_spec(), self.pfc.req.size_low_line)
    }

    pub(crate) fn pfc_requirements_ok(&self) -> bool {
        let r = &self.pfc.req;
        r.vac_min > 0.0 && r.vac_min <= r.vac_max && r.f_line > 0.0 && r.vout > 0.0 && r.pout > 0.0 && r.fsw > 0.0 && r.ripple > 0.0
    }

    /// Follow the suggested inductance while `follow` is on (called every frame).
    pub(crate) fn sync_pfc(&mut self) {
        if self.pfc.follow && self.pfc_requirements_ok() && self.pfc_spec().problem().is_none() {
            let l = self.pfc_suggest_l();
            if l.is_finite() && l > 0.0 {
                self.pfc.l = l;
            }
        }
    }

    /// Things that stop the design (tab 1) or are probably mistakes.
    pub(crate) fn pfc_requirement_problems(&self) -> Vec<String> {
        let r = &self.pfc.req;
        let mut v = Vec::new();
        if !self.pfc_requirements_ok() {
            v.push("Enter a positive line range, line frequency, bus voltage, power, switching frequency and ripple.".into());
        } else if let Some(p) = self.pfc_spec().problem() {
            v.push(p);
        }
        if r.vmin_holdup >= r.vout {
            v.push("The hold-up minimum bus voltage must be below the bus voltage.".into());
        }
        v
    }

    /// Problems of the power stage at the ends of the line range, full load.
    pub(crate) fn pfc_problems(&self) -> Vec<String> {
        let mut v = self.pfc_requirement_problems();
        if !v.is_empty() {
            return v;
        }
        let s = self.pfc_spec();
        for vac in [s.vac_min, s.vac_max] {
            let o = pfc::operate(&s, self.pfc.l, vac);
            if o.ccm_fraction < 0.8 {
                v.push(format!("Only {:.0} % of the line cycle is in CCM at {vac} V, full load (inductance too small for this ripple target)", o.ccm_fraction * 100.0));
            }
            if o.ripple_pp > 0.5 * o.ipk {
                v.push(format!("Inductor ripple {:.0} % of the peak line current at {vac} V (above 50 %)", 100.0 * o.ripple_pp / o.ipk));
            }
        }
        v
    }

    pub(crate) fn pfc_requirements(&mut self, ui: &mut egui::Ui) {
        ui.heading("Requirements");
        ui.strong("AC line");
        egui::Grid::new("pfc_line").num_columns(2).striped(true).show(ui, |ui| {
            let r = &mut self.pfc.req;
            number_hint(ui, "Line voltage min (RMS)", &mut r.vac_min, 1.0, "V", "Lowest line voltage the PFC must work from at full load (85 V for a universal input).");
            number_hint(ui, "Line voltage max (RMS)", &mut r.vac_max, 1.0, "V", "Highest line voltage (265 V for a universal input). The bus must stay above its peak.");
            number_hint(ui, "Line frequency", &mut r.f_line, 1.0, "Hz", "50 or 60 Hz. Sets the bus ripple (twice this) and the hold-up capacitor.");
            number_hint(ui, "Bridge drop (total)", &mut r.v_bridge, 1.0, "V", "Two bridge diodes in series at the peak current. Makes a short dead zone around the line zero crossings.");
        });
        ui.add_space(6.0);
        ui.strong("DC bus (output)");
        egui::Grid::new("pfc_bus").num_columns(2).striped(true).show(ui, |ui| {
            let r = &mut self.pfc.req;
            number_hint(ui, "Bus voltage", &mut r.vout, 1.0, "V", "Regulated output of the PFC, above the highest line peak (about 380–400 V for a universal input).");
            number_hint(ui, "Output power", &mut r.pout, 1.0, "W", "Full load, drawn by the stage after the PFC (a constant-power load).");
            number_hint(ui, "Boost diode drop", &mut r.vf, 1.0, "V", "Forward drop of the boost diode at the peak current.");
            number_hint(ui, "Hold-up time", &mut r.holdup_time, 1e3, "ms", "How long the bus must hold up at full load after the line drops out; sizes the bus capacitor (tab 5).");
            number_hint(ui, "Bus minimum at hold-up", &mut r.vmin_holdup, 1.0, "V", "Lowest bus voltage the downstream stage accepts at the end of the hold-up time.");
        });
        ui.add_space(6.0);
        ui.strong("Converter");
        egui::Grid::new("pfc_conv").num_columns(2).striped(true).show(ui, |ui| {
            let r = &mut self.pfc.req;
            number_hint(ui, "Switching frequency", &mut r.fsw, 1e-3, "kHz", "Fixed-frequency continuous-conduction PFC: 65–130 kHz is common.");
            number_hint(ui, "Inductor ripple target", &mut r.ripple, 100.0, "%",
                "Peak-to-peak inductor current ripple as a share of the peak line current, at the worst line angle over the line range; sets the inductance.");
        });
        ui.checkbox(&mut self.pfc.req.size_low_line, "Size the inductance at the lowest line only").help(
            "Off: the ripple target holds at the worst line angle over the whole line range (usually set by the high end).              On: it holds at the lowest line voltage only, which gives a smaller inductor; the ripple is then larger at high line              (shown in the tab 2 line-range table) and the converter spends more of the cycle in DCM there.",
        );
        ui.small("Suggested: ripple 20–40 % of the peak line current. Continuous conduction mode, single phase (interleaved and critical-conduction versions are planned).");
        for p in self.pfc_requirement_problems() {
            ui.colored_label(crate::Status::Problems.mark().1, format!("⚠ {p}"));
        }
    }

    pub(crate) fn pfc_stage_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC power stage");
        if !self.pfc_requirement_problems().is_empty() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let s = self.pfc_spec();
        let sugg = self.pfc_suggest_l();
        {
            let vv = if self.pfc.view_vac < s.vac_min || self.pfc.view_vac > s.vac_max { s.vac_min } else { self.pfc.view_vac };
            let o = pfc::operate(&s, self.pfc.l, vv);
            pfc_schematic(ui, &s, self.pfc.l, &o);
            ui.separator();
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Inductance");
            egui::Grid::new("pfc-design").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong("");
                ui.strong("Suggested").help("Keeps the peak-to-peak ripple at the tab 1 target (a share of the peak line current) at the worst line angle over the whole line range.");
                ui.strong("Used");
                ui.end_row();
                ui.label("Inductance L");
                ui.monospace(eng(sugg, "H"));
                let mut uh = self.pfc.l * 1e6;
                if ui.add(crate::typed(&mut uh).suffix(" µH").range(1.0..=1e6).max_decimals(1)).changed() {
                    self.pfc.l = uh * 1e-6;
                    self.pfc.follow = false;
                }
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.pfc.follow, "Follow the suggestion");
                if ui.button("Use the suggestion").clicked() {
                    self.pfc.l = sugg;
                    self.pfc.follow = true;
                }
            });
            ui.add_space(6.0);
            egui::Grid::new("pfc-corners").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Line", "I line peak", "I line rms", "CCM share", "Duty range", "Ripple pp"] {
                    ui.strong(h);
                }
                ui.end_row();
                for vac in [s.vac_min, s.vac_max] {
                    let o = pfc::operate(&s, self.pfc.l, vac);
                    ui.label(format!("{vac} V"));
                    ui.monospace(eng(o.ipk, "A"));
                    ui.monospace(eng(o.iin_rms, "A"));
                    ui.monospace(format!("{:.0} %", o.ccm_fraction * 100.0));
                    ui.monospace(format!("{:.0}–{:.0} %", o.duty_min * 100.0, o.duty_max * 100.0));
                    ui.monospace(format!("{} ({:.0} %)", eng(o.ripple_pp, "A"), 100.0 * o.ripple_pp / o.ipk));
                    ui.end_row();
                }
            });
        });
        ui.separator();
        ui.heading("Operating point (design target)").help("The values chosen on this tab, the target design. The tabs after this one use the parts as built (whole turns, the gap, the real core), so their currents can differ a little.");
        let (lo, hi) = (s.vac_min, s.vac_max);
        if self.pfc.view_vac < lo || self.pfc.view_vac > hi {
            self.pfc.view_vac = lo;
        }
        ui.add(egui::Slider::new(&mut self.pfc.view_vac, lo..=hi).text("Line voltage (V RMS)"));
        let o = pfc::operate(&s, self.pfc.l, self.pfc.view_vac);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("pfc-parts").num_columns(5).striped(true).show(ui, |ui| {
                for h in ["Part", "I max", "I avg", "I rms", "Voltage"] {
                    ui.strong(h);
                }
                ui.end_row();
                let mut row = |name: &str, c: &opd_core::flyback::Current, v: String| {
                    ui.label(name);
                    ui.monospace(eng(c.max, "A"));
                    ui.monospace(eng(c.avg, "A"));
                    ui.monospace(eng(c.rms, "A"));
                    ui.monospace(v);
                    ui.end_row();
                };
                row("Inductor", &o.inductor, String::new());
                row("Switch (FET)", &o.switch, format!("{} off-state", eng(o.v_switch, "V")));
                row("Boost diode", &o.diode, format!("{} reverse", eng(o.v_switch, "V")));
                row("Bridge diode (each)", &o.bridge, format!("{} reverse", eng(2f64.sqrt() * o.vac, "V")));
                ui.label("Bus capacitor");
                ui.label("");
                ui.label("");
                ui.monospace(format!("{} + {} (2f / fsw)", eng(o.c_lf_rms, "A"), eng(o.c_hf_rms, "A")));
                ui.label("");
                ui.end_row();
            });
            let ui = &mut cols[1];
            egui::Grid::new("pfc-summary").num_columns(2).striped(true).show(ui, |ui| {
                let mut r = |a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r("Line power", eng(o.p_in, "W"));
                r("Power factor (ideal current control)", format!("{:.4}", o.pf));
                r("Line current peak / rms", format!("{} / {}", eng(o.ipk, "A"), eng(o.iin_rms, "A")));
                r("CCM share of the line cycle", format!("{:.0} %", o.ccm_fraction * 100.0));
                r("Bus ripple at 2 × line (per µF of bus)", format!("{:.2} V pp at 100 µF", pfc::bus_ripple_pp(s.pout / s.vout, s.f_line, 100e-6)));
            });
            ui.small("Ideal average-current control and an ideal boost cell apart from the diode and bridge drops; losses follow on the next tabs (design/pfc_stage.md).");
        });
        line_plot(ui, &s, self.pfc.l, self.pfc.view_vac);
        ui.separator();
        let problems = self.pfc_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (line min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// The power-stage drawing with each part's rating at the line voltage of the slider, on its label and in the hover text.
fn pfc_schematic(ui: &mut egui::Ui, s: &pfc::Spec, l: f64, o: &pfc::Operation) {
    use crate::schematic::PfcPart as P;
    let rate = crate::stage_ni_tab::rate;
    let iout = s.pout / s.vout;
    let vbr = 2f64.sqrt() * o.vac;
    let label = |part: P| match part {
        P::Source => format!("Vac\n{}", rate(o.vac, "V")),
        P::Bridge => format!("D1–D4\n{}\n{} avg", rate(vbr, "V"), rate(o.bridge.avg, "A")),
        P::Inductor => format!("L {}\n{} pk\n{} rms", rate(l, "H"), rate(o.inductor.max, "A"), rate(o.inductor.rms, "A")),
        P::Switch => format!("Q1\n{}\n{} pk", rate(o.v_switch, "V"), rate(o.switch.max, "A")),
        P::Diode => format!("D5\n{}\n{} pk", rate(o.v_switch, "V"), rate(o.diode.max, "A")),
        P::BusCap => format!("C_bus\n{} rms", rate((o.c_lf_rms.powi(2) + o.c_hf_rms.powi(2)).sqrt(), "A")),
        P::Output => format!("Vbus\n{}\n{}", rate(s.vout, "V"), rate(iout, "A")),
    };
    let info = |part: P| match part {
        P::Source => format!(
            "AC line {} RMS at {} Hz: line current {} peak, {} RMS, line power {}, power factor {:.3} with ideal current control. The input filter is on tab 8.",
            eng(o.vac, "V"),
            s.f_line,
            eng(o.ipk, "A"),
            eng(o.iin_rms, "A"),
            eng(o.p_in, "W"),
            o.pf
        ),
        P::Bridge => format!(
            "Input bridge D1–D4 (all four carry the same ratings): {} reverse (the line peak); each diode carries the line current for half a cycle: {} peak, {} average, {} RMS; total drop {}.",
            eng(vbr, "V"),
            eng(o.bridge.max, "A"),
            eng(o.bridge.avg, "A"),
            eng(o.bridge.rms, "A"),
            eng(s.v_bridge, "V")
        ),
        P::Inductor => format!(
            "L = {}: current {} peak, {} average over the line cycle, {} RMS; switching ripple up to {} peak to peak; in CCM for {:.0} % of the line cycle.",
            eng(l, "H"),
            eng(o.inductor.max, "A"),
            eng(o.inductor.avg, "A"),
            eng(o.inductor.rms, "A"),
            eng(o.ripple_pp, "A"),
            o.ccm_fraction * 100.0
        ),
        P::Switch => format!(
            "Q1: blocks {} (bus plus the diode drop); current {} peak, {} RMS, {} average over the line cycle; duty {:.0} % to {:.0} %.",
            eng(o.v_switch, "V"),
            eng(o.switch.max, "A"),
            eng(o.switch.rms, "A"),
            eng(o.switch.avg, "A"),
            o.duty_min * 100.0,
            o.duty_max * 100.0
        ),
        P::Diode => format!("D5 (boost diode): {} reverse; current {} peak, {} RMS, {} average.", eng(o.v_switch, "V"), eng(o.diode.max, "A"), eng(o.diode.rms, "A"), eng(o.diode.avg, "A")),
        P::BusCap => format!("C_bus: {} RMS at twice the line frequency plus {} RMS at the switching frequency.", eng(o.c_lf_rms, "A"), eng(o.c_hf_rms, "A")),
        P::Output => format!("Bus: {} at {} ({}).", eng(s.vout, "V"), eng(iout, "A"), eng(s.pout, "W")),
    };
    crate::schematic::pfc(ui, label, info);
}

/// Inductor current (average, and the minimum and maximum within each switching period) and duty over half a line cycle.
fn line_plot(ui: &mut egui::Ui, s: &pfc::Spec, l: f64, vac: f64) {
    let pts = pfc::line_points(s, l, vac, 400);
    let ms = |th: f64| th / (2.0 * std::f64::consts::PI * s.f_line) * 1e3;
    let series = |f: &dyn Fn(&pfc::LinePoint) -> f64| pts.iter().map(|p| [ms(p.theta), f(p)]).collect::<Vec<_>>();
    ui.strong("Inductor current over half a line cycle");
    plot_frame("pfc-line", egui::Id::unique("pfc-line-link"), 200.0, "t (ms)", "I (A)").show(ui, |pl| {
        pl.line(Line::new("max", series(&|p| p.il_max)).color(winding_colour(1)).width(1.2).allow_band(false));
        pl.line(Line::new("average", series(&|p| p.il_avg)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("min", series(&|p| p.il_min)).color(winding_colour(2)).width(1.2).allow_band(false).style(LineStyle::dashed_loose()));
    });
    ui.strong("Duty over half a line cycle");
    plot_frame("pfc-duty", egui::Id::unique("pfc-duty-link"), 140.0, "t (ms)", "duty (%)").show(ui, |pl| {
        pl.line(Line::new("duty", series(&|p| p.duty * 100.0)).color(winding_colour(3)).width(1.6).allow_band(false));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// Tabs 1 and 2 for the PFC draw without a panic (headless), and the design survives a project round trip.
    #[test]
    fn tabs_1_and_2_draw() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.pfc_requirements(ui);
                    app.pfc_stage_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        assert!(app.pfc_problems().is_empty(), "{:?}", app.pfc_problems());
        assert!((app.pfc.l - app.pfc_suggest_l()).abs() < 1e-12);
        let p = app.to_project();
        let text = serde_json::to_string(&p).unwrap();
        let back: crate::project::Project = serde_json::from_str(&text).unwrap();
        assert_eq!(back.pfc.req, app.pfc.req);
        assert_eq!(back.topology, Topology::BoostPfc);
    }

    #[test]
    fn a_bus_below_the_line_peak_is_a_problem() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        app.pfc.req.vout = 300.0;
        assert!(!app.pfc_requirement_problems().is_empty());
    }
}
