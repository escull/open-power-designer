// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 2 for the LLC family (slice 9): the turns ratio and the resonant tank (Lr, Cr, Lm) suggested or chosen; the corners (the operating frequency,
//! gain and soft-switching at the ends of the input and load ranges); the operating point with every part's current and voltage, the frequency over the
//! input range and the waveforms (`opd_core::llc`, `design/llc_stage.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::flyback::Current;
use opd_core::llc::{self, Point, Secondary, Spec, Variant};

use crate::help::Help;
use crate::stage_ni_tab::rate;
use crate::{eng, plot_frame, winding_colour, App};

/// The LLC design the user owns. The resonant frequency is the tab 1 "switching frequency".
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LlcDesign {
    pub secondary: Secondary,
    /// Turns ratio N1/N2 (N2: one half of a centre-tapped secondary, else the whole secondary).
    pub n: f64,
    /// Resonant inductor and capacitor, magnetising inductance (SI).
    pub lr: f64,
    pub cr: f64,
    pub lm: f64,
    /// The highest frequency the controller allows (Hz), the dead time (s) and the effective Coss of one switch with its strays (F).
    pub f_max: f64,
    pub dead_time: f64,
    pub c_eq: f64,
    /// Inductance ratio Ln = Lm/Lr the suggestion aims at, the margin on the peak gain at Vin min, and the lightest load (share of full load) that must stay regulated.
    pub ln: f64,
    pub margin: f64,
    pub min_load: f64,
    /// n, Lr, Cr, Lm and the frequency limit follow the suggestions.
    pub follow: bool,
}

impl Default for LlcDesign {
    fn default() -> Self {
        let s = Spec::starter(Variant::Half, Secondary::CenterTap);
        LlcDesign { secondary: s.secondary, n: s.n, lr: s.lr, cr: s.cr, lm: s.lm, f_max: s.f_max, dead_time: 250e-9, c_eq: s.c_eq, ln: 5.0, margin: 1.1, min_load: 0.2, follow: true }
    }
}

/// What the suggestions give for the requirements and the targets.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LlcSuggestion {
    pub n: f64,
    pub lr: f64,
    pub cr: f64,
    pub lm: f64,
    pub f_max: f64,
}

/// The controller's frequency limit as a multiple of the resonant frequency (a rule of thumb: light loads and the top of the input range need it).
const F_MAX_RATIO: f64 = 1.5;

/// The frequency (against the resonance) and the margin the suggested Lm is capped for: the light-load operating frequency of the top of the input range.
const ZVS_FREQUENCY_RATIO: f64 = 1.4;
const ZVS_MARGIN: f64 = 1.5;

/// One corner of the input and load ranges.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Corner {
    pub label: String,
    pub p: Point,
}

impl App {
    pub(crate) fn llc_variant(&self) -> Variant {
        self.topology.llc_variant().unwrap_or_default()
    }

    /// The requirements (the main output) and the tab 2 design as an LLC spec.
    pub(crate) fn llc_spec(&self) -> Spec {
        let o = &self.spec.outputs[self.spec.main.min(self.spec.outputs.len().saturating_sub(1))];
        let d = &self.llc;
        Spec {
            variant: self.llc_variant(),
            secondary: d.secondary,
            vin_min: self.spec.vin_min,
            vin_max: self.spec.vin_max,
            vout: o.vout.abs(),
            iout: o.iout.abs(),
            vf: o.vf,
            n: d.n,
            lr: d.lr,
            cr: d.cr,
            lm: d.lm,
            f_max: d.f_max,
            dead_time: d.dead_time,
            c_eq: d.c_eq,
            extra: None,
            r_series: 0.0,
        }
    }

    /// The suggested turns ratio and tank for the requirements (tab 1 resonant frequency) and the targets. Lm is capped so the node still swings within the dead time at
    /// the top of the input range and the light-load frequency (`Lm ≤ lm_for_zvs`): where the gain-limited tank wants more, Lm is held at the cap and Lr, Cr are
    /// scaled down to the Lm/Lr target at the same resonance (a lower Q, so the peak gain only rises).
    pub(crate) fn llc_suggestion(&self) -> Option<LlcSuggestion> {
        let mut s = self.llc_spec();
        s.n = llc::suggest_n(&s);
        let fr = self.spec.fsw;
        let cap = llc::lm_for_zvs(&s, s.vin_max, ZVS_FREQUENCY_RATIO * fr, ZVS_MARGIN);
        let (mut lr, mut cr, mut lm) = llc::suggest_tank(&s, fr, self.llc.ln, self.llc.margin)?;
        if lm > cap {
            lm = cap;
            lr = lm / self.llc.ln;
            cr = 1.0 / (4.0 * std::f64::consts::PI * std::f64::consts::PI * fr * fr * lr);
        }
        // The controller's limit: 1.5 x the resonance, or 15 % above the highest frequency the tank itself needs at the top of the input
        // range, at full and at the minimum load (finding 48, 2026-11-22: the full bridge's default needed 156 kHz against 150 kHz),
        // at most 3 x the resonance.
        let tank = Spec { n: s.n, lr, cr, lm, f_max: 1e9, ..s };
        let needed = [1.0, self.llc.min_load]
            .iter()
            .map(|&l| llc::operate(&tank, tank.vin_max, l))
            .filter(|p| p.fs.is_finite() && !p.no_solution)
            .map(|p| p.fs)
            .fold(0.0, f64::max);
        let f_max = (F_MAX_RATIO * fr).max((1.15 * needed).min(3.0 * fr));
        Some(LlcSuggestion { n: s.n, lr, cr, lm, f_max })
    }

    /// Follow the suggestions while `follow` is on (called every frame).
    pub(crate) fn sync_llc(&mut self) {
        if !(self.llc.follow && self.requirements_ok()) {
            return;
        }
        let Some(g) = self.llc_suggestion() else { return };
        let d = &mut self.llc;
        if [g.n, g.lr, g.cr, g.lm, g.f_max].iter().all(|x| x.is_finite() && *x > 0.0) {
            (d.n, d.lr, d.cr, d.lm, d.f_max) = (g.n, g.lr, g.cr, g.lm, g.f_max);
        }
    }

    fn llc_key(&self) -> u64 {
        crate::memo::fingerprint(&(self.llc_fed(), self.llc.min_load, self.spec.fsw))
    }

    /// Vin min and max at full load and at the lightest load that must stay regulated, cached.
    pub(crate) fn llc_corners(&self) -> Vec<Corner> {
        self.memo.get("llc_corners", self.llc_key(), || {
            let s = self.llc_fed();
            let mut v = Vec::new();
            for load in [1.0, self.llc.min_load] {
                for vin in [s.vin_min, s.vin_max] {
                    v.push(Corner { label: format!("{vin} V, {:.0} % load", load * 100.0), p: llc::operate(&s, vin, load) });
                }
            }
            v
        })
    }

    /// Problems of the LLC stage at the corners.
    pub(crate) fn llc_problems(&self) -> Vec<String> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let s = self.llc_fed();
        if !(s.n > 0.0 && s.lr > 0.0 && s.cr > 0.0 && s.lm > 0.0 && s.f_max > 0.0) {
            return vec!["Turns ratio, tank values and frequency limit must be above zero".into()];
        }
        self.memo.get("llc_problems", self.llc_key(), || {
            let mut v = Vec::new();
            for c in self.llc_corners() {
                let p = &c.p;
                if p.no_solution {
                    v.push(format!(
                        "At {} the tank cannot deliver the load current at any frequency: its peak gain is too low: a smaller turns ratio, a smaller Lm/Lr or a lower Q (smaller Lr, larger Cr) raise the peak",
                        c.label
                    ));
                } else if p.above_fmax {
                    v.push(format!(
                        "At {} the frequency needed ({}) is above the controller's limit {}: raise the limit, or accept a higher minimum load",
                        c.label,
                        eng(p.fs, "Hz"),
                        eng(s.f_max, "Hz")
                    ));
                } else if !p.zvs.ok {
                    v.push(if p.i_off <= 0.0 {
                        format!("At {} the tank is capacitive ({} through the bridge at the switching instant): the switches would turn on hard and the body diodes recover; raise the load frequency range or lower the peak gain demand", c.label, eng(p.i_off, "A"))
                    } else {
                        format!(
                            "At {} the node needs {} to swing the input voltage with {} of current, longer than the dead time {}: a smaller Lm (more magnetising current), a longer dead time or a smaller C_eq",
                            c.label,
                            eng(p.zvs.t_tr, "s"),
                            eng(p.i_off, "A"),
                            eng(s.dead_time, "s")
                        )
                    });
                }
            }
            v
        })
    }

    /// The operating point at the sliders, cached.
    pub(crate) fn llc_point(&self) -> Point {
        let key = crate::memo::with_point(self.llc_key(), self.vin, self.load);
        self.memo.get("llc_point", key, || llc::operate(&self.llc_fed(), self.vin, self.load))
    }

    /// Operating frequency over the input range at three loads, cached: (load, [(vin, f)]).
    fn llc_sweep(&self) -> Vec<(f64, Vec<[f64; 2]>)> {
        self.memo.get("llc_sweep", self.llc_key(), || {
            let s = self.llc_fed();
            [1.0, 0.5, self.llc.min_load]
                .into_iter()
                .map(|load| {
                    let pts = (0..=10)
                        .filter_map(|k| {
                            let vin = s.vin_min + (s.vin_max - s.vin_min) * k as f64 / 10.0;
                            let p = llc::operate(&s, vin, load);
                            (!p.no_solution).then_some([vin, p.fs * 1e-3])
                        })
                        .collect();
                    (load, pts)
                })
                .collect()
        })
    }

    pub(crate) fn llc_stage_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} power stage", self.topology.name()));
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let g = self.llc_suggestion();
        {
            let s = self.llc_spec();
            let p = self.llc_point();
            llc_schematic(ui, &s, &p);
            ui.separator();
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Transformer and resonant tank");
            let d = &mut self.llc;
            let mut edited = false;
            ui.horizontal(|ui| {
                ui.label("Secondary").help("Centre-tapped full wave: two diodes, N2 is one half of the secondary. Full-bridge rectifier: one winding, four diodes (two drops), N2 the whole winding.");
                egui::ComboBox::from_id_salt("llc-secondary").selected_text(d.secondary.name()).show_ui(ui, |ui| {
                    for s in Secondary::ALL {
                        edited |= ui.selectable_value(&mut d.secondary, s, s.name()).changed();
                    }
                });
            });
            egui::Grid::new("llc-design").num_columns(3).striped(true).show(ui, |ui| {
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
                edited |= row(ui, "Turns ratio N1/N2", "Primary over secondary turns. Suggested for unity gain at the middle of the input range: the converter then works at the resonance there, the most efficient point.", g.map(|g| g.n), &mut d.n, 1.0, "");
                ui.end_row();
                edited |= row(ui, "Resonant inductor Lr", "In series with the primary: usually the transformer's leakage inductance (tab 3 estimates it from the winding build) or leakage plus a separate inductor. Suggested for the targets below.", g.map(|g| g.lr), &mut d.lr, 1e6, "µH");
                ui.end_row();
                edited |= row(ui, "Resonant capacitor Cr", "In series with the primary: carries the full resonant current and a large AC voltage (tab 5 chooses film or C0G parts). Suggested so Lr and Cr resonate at the tab 1 frequency.", g.map(|g| g.cr), &mut d.cr, 1e9, "nF");
                ui.end_row();
                edited |= row(ui, "Magnetising inductance Lm", "Primary inductance of the transformer (tab 3 gaps the core to it). It sets the gain peak and the magnetising current that swings the nodes during the dead time.", g.map(|g| g.lm), &mut d.lm, 1e6, "µH");
                ui.end_row();
                edited |= row(ui, "Frequency limit", "The highest frequency the controller can run at: the light-load and top-of-range operating frequencies must stay below it. Suggested 1.5 times the resonance.", g.map(|g| g.f_max), &mut d.f_max, 1e-3, "kHz");
                ui.end_row();
                row(ui, "Lm / Lr target", "Inductance ratio Ln the suggestion aims at: a small ratio gives a large gain range but more circulating magnetising current; 4-7 is usual.", None, &mut d.ln, 1.0, "");
                ui.end_row();
                row(ui, "Peak-gain margin", "The tank's peak gain at Vin min and full load is suggested at this multiple of the gain the output needs there: the margin covers the tolerance and the first-harmonic approximation.", None, &mut d.margin, 1.0, "");
                ui.end_row();
                row(ui, "Lightest load to regulate", "Share of full load down to which the output must stay in regulation: lighter, and the frequency would run past the controller's limit (the converter then bursts).", None, &mut d.min_load, 100.0, "%");
                ui.end_row();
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
            egui::CollapsingHeader::new("Bridge details (our own assumptions, design/llc_stage.md)").default_open(false).show(ui, |ui| {
                egui::Grid::new("llc-extras").num_columns(2).striped(true).show(ui, |ui| {
                    let row = |ui: &mut egui::Ui, label: &str, hint: &str, value: &mut f64, scale: f64, unit: &str| {
                        ui.label(label).help(hint);
                        let mut shown = *value * scale;
                        if ui.add(crate::typed(&mut shown).suffix(format!(" {unit}")).range(0.0..=1e9).max_decimals(4)).help(hint).changed() {
                            *value = shown / scale;
                        }
                        ui.end_row();
                    };
                    row(ui, "Dead time", "Both switches of a leg are off for this long: the magnetising and resonant current must swing the node the full input voltage within it for zero-voltage turn-on.", &mut d.dead_time, 1e9, "ns");
                    row(ui, "Effective Coss of one switch", "Charge-equivalent output capacitance of one FET at the bus voltage plus stray capacitance: two of them are swung in every transition.", &mut d.c_eq, 1e12, "pF");
                });
            });
            let s = self.llc_fed();
            ui.add_space(6.0);
            egui::Grid::new("llc-derived").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Resonant frequency fr", eng(s.fr(), "Hz"));
                r(ui, "Second resonance (Lr + Lm)", eng(s.f_crit(), "Hz"));
                r(ui, "Lm / Lr", format!("{:.2}", s.ln()));
                r(ui, "Characteristic impedance √(Lr/Cr)", eng(s.z0(), "Ω"));
                r(ui, "Q at full load", format!("{:.3}", s.q_at(s.iout)));
                r(ui, "Output clamp seen by the primary", eng(s.clamp(), "V"));
            });

            let ui = &mut cols[1];
            ui.strong("Requirements");
            let o = &self.spec.outputs[self.spec.main];
            ui.label(format!(
                "{}–{} V in, {} out at {}, resonance at {}. Rectifier drop {} (tab 1 Vf).",
                s.vin_min,
                s.vin_max,
                eng(s.vout, "V"),
                eng(s.iout, "A"),
                eng(self.spec.fsw, "Hz"),
                eng(s.vf, "V")
            ));
            ui.small(format!("Output {} (the main output of tab 1).", o.name));
            ui.add_space(4.0);
            ui.small(match s.variant {
                Variant::Half => "Two switches and a split capacitor leg, 50 % duty each: the tank sees half the input voltage, Cr also blocks the DC. The output voltage is regulated by the frequency: at the resonance the gain is one; below it the tank boosts (the magnetising inductance joins in), above it the gain falls. Suits a regulated bus (400 V after a PFC) and moderate power.",
                Variant::Full => "Four switches in two legs, the tank sees the full input voltage: twice the half bridge's drive for the same switch stress, so the power per switch doubles. The output voltage is regulated by the frequency as for the half bridge.",
            });
            ui.small("Soft switching: the switches turn on at zero voltage while the tank is inductive (above the gain peak, the current lags the voltage). Below the resonance the rectifier turns off by itself at zero current; above it, the rectifier is cut off and recovers.");
        });

        ui.separator();
        ui.strong("Corners");
        let s = self.llc_fed();
        corners_table(ui, &s, &self.llc_corners());
        ui.small("f / fr: the operating frequency against the resonance (below 1: boost, above: buck). Gain M: the primary-referred output voltage over the input drive, the gain the tank must provide. Conduction: the share of the half period the rectifier carries current (below the resonance it is less than 1). ZVS: whether the switching-instant current swings the node within the dead time.");

        ui.separator();
        ui.heading("Operating point (design target)").help("The values chosen on this tab, the target design. The tabs after this one use the parts as built (whole turns, the gap, the real core), so their currents can differ a little.");
        self.op_sliders(ui);
        let p = self.llc_point();
        ui.columns(2, |cols| {
            parts_table(&mut cols[0], &p, &s);
            let ui = &mut cols[1];
            egui::Grid::new("llc-summary").num_columns(2).striped(true).show(ui, |ui| {
                let r = |ui: &mut egui::Ui, a: &str, v: String| {
                    ui.label(a);
                    ui.monospace(v);
                    ui.end_row();
                };
                r(ui, "Operating frequency", format!("{} ({:.3} × fr)", eng(p.fs, "Hz"), p.fn_));
                r(ui, "Gain M", format!("{:.3}", p.gain));
                r(ui, "Rectifier conduction", format!("{} ({:.0} % of the half period)", eng(p.t_cond, "s"), p.cond * 100.0));
                r(ui, "Current at the switching instant", format!("{} ({})", eng(p.i_off, "A"), if p.i_off > 0.0 { "inductive" } else { "capacitive" }));
                match (p.zvs.ok, p.i_off > 0.0) {
                    (true, _) => r(ui, "Zero-voltage turn-on", format!("yes: node swing {} of {} dead time", eng(p.zvs.t_tr, "s"), eng(s.dead_time, "s"))),
                    (false, true) => r(ui, "Zero-voltage turn-on", format!("no: needs {} against {} dead time, {} left", eng(p.zvs.t_tr, "s"), eng(s.dead_time, "s"), eng(p.zvs.v_ds_on, "V"))),
                    (false, false) => r(ui, "Zero-voltage turn-on", "no: capacitive tank".into()),
                }
                r(ui, "Rectifier current when the half period ends", if p.i_rect_off < 1e-3 * s.iout.max(1.0) { "0 (turns off by itself)".into() } else { eng(p.i_rect_off, "A") });
                r(ui, "Resonant capacitor: AC / peak", format!("{} / {}", eng(p.vcr_ac, "V"), eng(p.vcr_pk, "V")));
                r(ui, "Resonant inductor peak voltage", eng(p.vlr_pk, "V"));
                r(ui, "Output power", eng(p.p_out, "W"));
                r(ui, "Rectifier drop losses", eng(p.p_rect, "W"));
                if p.p_extra != 0.0 || p.p_input != 0.0 {
                    r(ui, "Losses on the tank's path / from the source (tab 6)", format!("{} / {}", eng(p.p_extra, "W"), eng(p.p_input, "W")));
                }
                r(ui, "Input power / mean current", format!("{} / {}", eng(p.p_in, "W"), eng(p.i_source, "A")));
                if p.no_solution {
                    ui.colored_label(egui::Color32::RED, "No operating frequency delivers this load: the peak gain is too low");
                    ui.end_row();
                } else if p.above_fmax {
                    ui.colored_label(egui::Color32::RED, format!("The frequency needed is above the limit {}", eng(s.f_max, "Hz")));
                    ui.end_row();
                }
            });
            ui.small("The tank solved exactly into a stiff output (the output capacitor's ripple is not part of the model), design/llc_stage.md. With tabs 3 and 5 the corners and the operating point use the turns ratio, Lm, Lr and Cr as built; with tab 6 the tank carries its losses as a drop at the output.");
        });
        let tr = llc::trace(&s, &p, 200);
        let col = |v: &[f64]| tr.t.iter().zip(v).map(|(t, x)| [t * 1e6, *x]).collect::<Vec<_>>();
        ui.strong("Tank currents over two periods");
        plot_frame("llc-waves", egui::Id::unique("llc-waves-link"), 200.0, "t (µs)", "I (A)").show(ui, |pl| {
            pl.line(Line::new("Resonant current i_r", col(&tr.ir)).color(winding_colour(0)).width(2.0).allow_band(false));
            pl.line(Line::new("Magnetising current i_m", col(&tr.im)).color(winding_colour(1)).width(1.4).allow_band(false));
            pl.line(Line::new("Rectified output current (secondary)", col(&tr.io)).color(winding_colour(2)).width(1.4).allow_band(false).style(LineStyle::dashed_loose()));
        });
        ui.strong("Resonant capacitor voltage");
        plot_frame("llc-vcr", egui::Id::unique("llc-vcr-link"), 150.0, "t (µs)", "V (V)").show(ui, |pl| {
            pl.line(Line::new("Cr", col(&tr.vcr)).color(winding_colour(3)).width(1.6).allow_band(false));
        });
        ui.strong("Operating frequency over the input range");
        let sweep = self.llc_sweep();
        plot_frame("llc-sweep", egui::Id::unique("llc-sweep-link"), 170.0, "Vin (V)", "f (kHz)").show(ui, |pl| {
            for (k, (load, pts)) in sweep.iter().enumerate() {
                pl.line(Line::new(format!("{:.0} % load", load * 100.0), pts.clone()).color(winding_colour(k)).width(1.6).allow_band(false));
            }
            pl.hline(HLine::new("fr", s.fr() * 1e-3).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            pl.hline(HLine::new("f max", s.f_max * 1e-3).color(egui::Color32::from_rgb(200, 60, 60)).style(LineStyle::dotted_loose()));
        });

        ui.separator();
        let problems = self.llc_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full and light load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// A number without trailing zeros (4 significant decimals at most).
/// The power-stage drawing with each part's rating at the operating point on its label and in the hover text.
fn llc_schematic(ui: &mut egui::Ui, s: &Spec, p: &Point) {
    use crate::schematic::LlcPart as P;
    let full = s.variant == Variant::Full;
    let ct = s.secondary == Secondary::CenterTap;
    let n_sw = if full { 4 } else { 2 };
    let diodes = if ct { 2 } else { 4 };
    let label = |part: P| match part {
        P::Source => format!("Vin\n{}", rate(p.vin, "V")),
        P::InputCap => format!("C_in\n{} rms", rate(p.i_cin_rms, "A")),
        P::Switch(0) => format!("Q1\n{}\n{} pk", rate(p.vin, "V"), rate(p.fet.max, "A")),
        P::Switch(k) => format!("Q{}", k + 1),
        P::Cr => format!("Cr {}\n{} pk", rate(s.cr, "F"), rate(p.vcr_pk, "V")),
        P::Lr => format!("Lr {}\n{} pk\n{} rms", rate(s.lr, "H"), rate(p.ir.max, "A"), rate(p.ir.rms, "A")),
        P::Lm => format!("Lm {}", rate(s.lm, "H")),
        P::Transformer => format!("T1\nn = {:.2}", s.n),
        P::Rect(0) => format!("D1\n{}\n{} pk", rate(s.rectifier_voltage(), "V"), rate(p.rect.max, "A")),
        P::Rect(k) => format!("D{}", k + 1),
        P::OutputCap => format!("C_out\n{} rms", rate(p.i_cout_rms, "A")),
        P::Output => format!("Vout\n{}\n{}", rate(s.vout, "V"), rate(p.iout, "A")),
    };
    let info = |part: P| match part {
        P::Source => format!("Source: Vin {}, delivers {} on average ({}) at {:.0} % load.", eng(p.vin, "V"), eng(p.i_source, "A"), eng(p.p_in, "W"), p.load * 100.0),
        P::InputCap => format!("C_in: RMS ripple current {} at Vin {}.", eng(p.i_cin_rms, "A"), eng(p.vin, "V")),
        P::Switch(k) => format!(
            "Q{} (all {n_sw} switches carry the same ratings): blocks {} when off; current {} peak, {} RMS, one half period each; {}.",
            k + 1,
            eng(p.vin, "V"),
            eng(p.fet.max, "A"),
            eng(p.fet.rms, "A"),
            if p.zvs.ok { "turns on at zero voltage".to_string() } else { format!("hard turn-on at {}", eng(p.zvs.v_ds_on, "V")) }
        ),
        P::Cr => format!("Cr = {}: peak voltage {} ({} of it AC); carries the resonant current, {} RMS.{}", eng(s.cr, "F"), eng(p.vcr_pk, "V"), eng(p.vcr_ac, "V"), eng(p.ir.rms, "A"), if s.variant == Variant::Half { " Also blocks the half-bridge's DC." } else { "" }),
        P::Lr => format!("Lr = {}: peak voltage {}; resonant current {} peak, {} RMS. The leakage inductance, or a separate inductor (tab 3).", eng(s.lr, "H"), eng(p.vlr_pk, "V"), eng(p.ir.max, "A"), eng(p.ir.rms, "A")),
        P::Lm => format!("Lm = {}: magnetising current {} peak, {} RMS; clamped to {} while a rectifier conducts. Its current gives the zero-voltage turn-on.", eng(s.lm, "H"), eng(p.im.max, "A"), eng(p.im.rms, "A"), eng(p.vcl, "V")),
        P::Transformer => format!("T1: turns ratio N1/N2 = {:.3}; operating frequency {} ({:.2} × resonance); secondary {} RMS. Designed on tab 3.", s.n, eng(p.fs, "Hz"), p.fn_, eng(p.sec.rms, "A")),
        P::Rect(k) => format!(
            "D{} (all {diodes} diodes carry the same ratings): {} reverse; current {} peak, {} RMS, {} average.",
            k + 1,
            eng(s.rectifier_voltage(), "V"),
            eng(p.rect.max, "A"),
            eng(p.rect.rms, "A"),
            eng(p.rect.avg, "A")
        ),
        P::OutputCap => format!("C_out: RMS ripple current {} (the rectified current feeds it directly; there is no output inductor).", eng(p.i_cout_rms, "A")),
        P::Output => format!("Output: {} at {} ({}).", eng(s.vout, "V"), eng(p.iout, "A"), eng(p.p_out, "W")),
    };
    crate::schematic::llc(ui, full, ct, label, info);
}

fn trim(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// The corners: frequency, gain, soft switching, currents.
fn corners_table(ui: &mut egui::Ui, s: &Spec, corners: &[Corner]) {
    egui::Grid::new("llc-corners").num_columns(9).striped(true).show(ui, |ui| {
        for h in ["Corner", "f", "f / fr", "Gain M", "Conduction", "I_r rms", "I_r peak", "Switching current", "ZVS"] {
            ui.strong(h);
        }
        ui.end_row();
        for c in corners {
            let p = &c.p;
            ui.label(&c.label);
            let f = eng(p.fs, "Hz");
            if p.valid { ui.monospace(f) } else { ui.colored_label(egui::Color32::RED, f) };
            ui.monospace(format!("{:.3}", p.fn_));
            ui.monospace(format!("{:.3}", p.gain));
            ui.monospace(format!("{:.0} %", p.cond * 100.0));
            ui.monospace(eng(p.ir.rms, "A"));
            ui.monospace(eng(p.ir.max.max(-p.ir.min), "A"));
            ui.monospace(eng(p.i_off, "A"));
            if p.zvs.ok { ui.monospace("yes") } else { ui.colored_label(egui::Color32::RED, "no") };
            ui.end_row();
        }
    });
    let _ = s;
}

/// Current and voltage of every part at the operating point.
fn parts_table(ui: &mut egui::Ui, p: &Point, s: &Spec) {
    egui::Grid::new("llc-parts").num_columns(6).striped(true).show(ui, |ui| {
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
        row(ui, "Resonant tank (primary)", Some(&p.ir), p.ir.rms, format!("Cr {} peak, Lr {} peak", eng(p.vcr_pk, "V"), eng(p.vlr_pk, "V")));
        row(ui, "Magnetising inductance", Some(&p.im), p.im.rms, format!("{} clamped", eng(p.vcl, "V")));
        row(
            ui,
            if s.variant == Variant::Half { "Switches (each of 2)" } else { "Switches (each of 4)" },
            Some(&p.fet),
            p.fet.rms,
            format!("{} off-state", eng(p.vin, "V")),
        );
        row(ui, if s.secondary == Secondary::CenterTap { "Secondary half winding" } else { "Secondary winding" }, Some(&p.sec), p.sec.rms, String::new());
        let diodes = if s.secondary == Secondary::CenterTap { 2 } else { 4 };
        row(ui, &format!("Rectifier diode (each of {diodes})"), Some(&p.rect), p.rect.rms, format!("{} reverse", eng(s.rectifier_voltage(), "V")));
        row(ui, "Input capacitor", None, p.i_cin_rms, eng(p.vin, "V"));
        row(ui, "Output capacitor", None, p.i_cout_rms, eng(s.vout, "V"));
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Status, Tab};
    use opd_core::topology::Topology;

    pub(crate) fn design(t: Topology) -> App {
        let mut app = App::new(None);
        app.topology = t;
        app.spec.vin_min = 360.0;
        app.spec.vin_max = 420.0;
        app.spec.fsw = 200e3;
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 24.0;
        app.spec.outputs[0].iout = 12.5;
        app.spec.outputs[0].vf = 0.5;
        app.spec.main = 0;
        app.llc.follow = true;
        for _ in 0..3 {
            app.sync_llc();
        }
        app
    }

    /// Both bridges with both rectifiers: the suggestions are followed, tab 2 has no problems at its own design, a turns ratio far too small is reported.
    #[test]
    fn llc_tab_2() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let mut app = design(t);
                app.llc.secondary = sec;
                app.sync_llc();
                let s = app.llc_spec();
                let want = llc::suggest_n(&s);
                assert!((app.llc.n - want).abs() < 1e-9, "{t:?} {sec:?}: n {} vs {want}", app.llc.n);
                assert!((s.fr() / app.spec.fsw - 1.0).abs() < 1e-6, "{t:?} {sec:?}: fr {}", s.fr());
                let problems = app.llc_problems();
                assert!(problems.is_empty(), "{t:?} {sec:?}: {problems:?}");
                assert_eq!(app.status(Tab::Magnetics), Status::NotStarted);
                app.llc.follow = false;
                app.llc.n *= 0.4;
                assert!(!app.llc_problems().is_empty(), "{t:?} {sec:?}: n far too small (the frequency runs away) is a problem");
            }
        }
    }

    /// The tab draws headless for both bridges, with the sliders' operating point.
    #[test]
    fn llc_tab_draws() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            let mut app = design(t);
            app.vin = app.spec.vin_min;
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        app.sync_llc();
                        app.llc_stage_tab(ui);
                    });
                });
                out.textures_delta.clear();
            }
        }
    }
}
