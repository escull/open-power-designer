// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 6 "Losses & thermal": the whole-converter loss budget, efficiency and part temperatures
//! (`opd_core::budget`, `design/flyback_losses.md`).

use eframe::egui;

use crate::help::Help;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::budget::{self, Budget, Part, Parts};
use opd_core::capacitors as caps;
use opd_core::flyback::{Design, ExtraPower, Spec};
use opd_core::magnetics as mag;
use opd_core::rectifier::Rectifier;
use opd_core::switching as sw;

/// How long the inputs must stay unchanged before the fed-back losses are solved again (GUI).
pub const FEED_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// Everything the fed-back losses depend on (the ideal as-built stage and the parts).
#[derive(Debug, Clone, PartialEq)]
pub struct FeedKey {
    spec: Spec,
    design: Design,
    transformer: Option<mag::Build>,
    switching: sw::Build,
    rectifiers: Vec<Rectifier>,
    capacitors: caps::Build,
    thermal: budget::Thermal,
    sense: f64,
}

/// The solved losses (`budget::extra_power`): exact at Vin min / max full load and at the sliders (the last
/// point, re-solved alone when only the sliders move), interpolated elsewhere.
#[derive(Debug, Clone)]
pub struct Feedback {
    key: FeedKey,
    pub table: ExtraPower,
}

use crate::{eng, number, plot_frame, plot_frame_auto, winding_colour, App};

const PARTS: [(Part, &str); 7] = [
    (Part::Transformer, "Transformer"),
    (Part::Fet, "Main FET"),
    (Part::Clamp, "Clamp"),
    (Part::Rectifier, "Output rectifiers"),
    (Part::Capacitors, "Capacitors (ESR)"),
    (Part::Driver, "Gate drive"),
    (Part::Sense, "Current sense"),
];

fn part_colour(part: Part) -> egui::Color32 {
    match part {
        Part::Transformer => winding_colour(0),
        Part::Fet => winding_colour(1),
        Part::Clamp => winding_colour(4),
        Part::Rectifier => winding_colour(2),
        Part::Driver => winding_colour(3),
        Part::Capacitors => winding_colour(5),
        Part::Sense => winding_colour(6),
    }
}

pub fn problem_text(p: &budget::Problem, app: &App) -> String {
    match p {
        budget::Problem::FetTooHot { vin, tj, limit } => format!("Main FET junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)"),
        budget::Problem::DiodeTooHot { output, vin, tj, limit } => format!(
            "{} rectifier junction {tj:.0} °C at Vin {vin} V, full load (limit {limit:.0} °C)",
            app.spec.outputs.get(*output).map_or("?", |o| o.name.as_str())
        ),
        budget::Problem::NoLossBalance { vin } => {
            format!("Losses do not settle at Vin {vin} V, full load (fed back into the currents they keep growing)")
        }
    }
}

impl App {
    /// The transformer build the budget uses: only when it matches the outputs (as built).
    pub(crate) fn transformer_build(&self) -> Option<&mag::Build> {
        self.as_built()?;
        self.mag.as_ref().ok().map(|m| &m.build)
    }

    pub(crate) fn budget_at(&self, vin: f64, load: f64) -> Budget {
        let (spec, design) = self.stage();
        budget::budget(&spec, &design, &self.parts(), vin, load)
    }

    pub(crate) fn parts(&self) -> Parts<'_> {
        Parts {
            transformer: self.transformer_build(),
            switching: &self.sw.build,
            rectifiers: &self.rects,
            capacitors: Some(&self.caps),
            thermal: &self.thermal,
            sense: self.ctl.build.rs,
        }
    }

    /// Solve the fed-back losses again when anything they depend on changed (only the slider point when only
    /// the sliders moved). Returns whether something was solved.
    /// What the fed-back losses depend on now (`None` when the feedback is off or the requirements incomplete).
    fn feed_key(&self) -> Option<FeedKey> {
        if !self.feedback || !self.requirements_ok() {
            return None;
        }
        let (spec, design) = self.as_built_ideal().unwrap_or_else(|| (self.spec.clone(), self.design));
        Some(FeedKey {
            spec,
            design,
            transformer: self.transformer_build().cloned(),
            switching: self.sw.build.clone(),
            rectifiers: self.rects.clone(),
            capacitors: self.caps.clone(),
            thermal: self.thermal.clone(),
            sense: self.ctl.build.rs,
        })
    }

    /// The GUI's refresh (maintainer's review 2026-10-24: typing or dragging Vin re-solved the losses every frame and the
    /// UI slowed): while the inputs keep changing, keep the last solution; re-solve once they have been still for
    /// `FEED_SETTLE`. The sliders (one point) still follow at once.
    pub(crate) fn refresh_feedback_settled(&mut self, ctx: &egui::Context) -> bool {
        if let (Some(f), Some(key)) = (&self.extra, self.feed_key()) {
            if f.key != key {
                let now = std::time::Instant::now();
                let since = match &self.feed_wait {
                    Some((k, t)) if *k == key => now - *t,
                    _ => {
                        self.feed_wait = Some((key, now));
                        std::time::Duration::ZERO
                    }
                };
                if since < FEED_SETTLE {
                    ctx.request_repaint_after(FEED_SETTLE - since);
                    return false;
                }
            }
        }
        self.feed_wait = None;
        self.refresh_feedback()
    }

    pub(crate) fn refresh_feedback(&mut self) -> bool {
        let Some(key) = self.feed_key() else { return false };
        let (spec, design) = (key.spec.clone(), key.design);
        let slider = (self.vin, self.load);
        let solve = |p: (f64, f64)| {
            let (b, _) = budget::solve(&spec, &design, &self.parts(), p.0, p.1);
            [p.0, p.1, if budget::balanced(&b) { b.p_extra_used } else { 0.0 }]
        };
        match &self.extra {
            Some(f) if f.key == key => {
                let last = f.table.points.last().map(|q| (q[0], q[1]));
                if last == Some(slider) {
                    return false;
                }
                let q = solve(slider);
                if let Some(f) = &mut self.extra {
                    *f.table.points.last_mut().unwrap() = q;
                }
            }
            _ => {
                let points = [(spec.vin_min, 1.0), (spec.vin_max, 1.0), slider];
                let table = budget::extra_power(&spec, &design, &self.parts(), &points);
                self.extra = Some(Feedback { key, table });
            }
        }
        true
    }

    pub(crate) fn losses_problems(&self) -> Vec<budget::Problem> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let (spec, design) = self.stage();
        budget::check(&spec, &design, &self.parts())
    }

    pub(crate) fn losses_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Losses and efficiency");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        self.op_sliders(ui);
        let (vin, load) = (self.vin, self.load);
        let b = self.budget_at(vin, load);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("Efficiency {:.1} %", b.efficiency * 100.0)).heading());
            ui.separator();
            ui.label(format!("P out {}", eng(b.p_out, "W")));
            ui.separator();
            ui.label(format!("Losses {}", eng(b.p_loss, "W")));
            ui.separator();
            ui.label(format!("P in {}", eng(b.p_out + b.p_loss, "W")));
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.feedback, "Feed the losses back into the currents").help(
                "The FET and the transformer also carry the losses (all except the Vf·I drops already in the power stage \
                 and the input capacitors): every tab then uses the larger currents. Off: one pass on the ideal currents.",
            );
            if self.feedback {
                ui.small(format!(
                    "The currents carry {} of losses on top of the outputs and drops (ideal power stage: none).",
                    eng(b.p_extra_used, "W")
                ));
            } else {
                ui.small("One pass: the losses are added to the output power, not fed back into the currents.");
            }
        });
        ui.add_space(4.0);

        let transformer_ambient = self.transformer_build().map(|t| (t.ambient, t.ambient + t.rise_max));
        let th = &mut self.thermal;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Losses at Vin {vin} V, {:.0} % load", load * 100.0));
            egui::Grid::new("budget").num_columns(4).striped(true).show(ui, |ui| {
                for h in ["", "Loss", "Share", ""] {
                    ui.strong(h);
                }
                ui.end_row();
                for (part, title) in PARTS {
                    let items: Vec<_> = b.items.iter().filter(|i| i.part == part).collect();
                    if items.is_empty() {
                        continue;
                    }
                    let total = b.part(part);
                    ui.colored_label(part_colour(part), egui::RichText::new(title).strong());
                    ui.monospace(eng(total, "W"));
                    share_cells(ui, total, b.p_loss, part_colour(part));
                    ui.end_row();
                    if items.len() > 1 {
                        for i in items {
                            ui.label(format!("    {}", i.name));
                            ui.monospace(eng(i.p, "W"));
                            share_cells(ui, i.p, b.p_loss, part_colour(part).gamma_multiply(0.5));
                            ui.end_row();
                        }
                    }
                }
                ui.strong("Total");
                ui.monospace(eng(b.p_loss, "W"));
                ui.end_row();
            });
            if transformer_ambient.is_none() {
                ui.colored_label(egui::Color32::RED, "No transformer build (tab 3): its losses are left out.");
            }
            ui.small(
                "Not included yet: input bridge and EMI filter, controller supply, \
                 rectifier snubbers, SR body-diode recovery.",
            );

            let ui = &mut cols[1];
            ui.strong("Temperatures");
            let ambient = transformer_ambient.map_or(th.ambient, |a| a.0);
            egui::Grid::new("temps").num_columns(5).striped(true).show(ui, |ui| {
                for h in ["", "Loss", "Junction", "Case", "Limit"] {
                    ui.strong(h);
                }
                ui.end_row();
                let row = |ui: &mut egui::Ui, name: &str, p: Option<f64>, t: Option<f64>, tc: Option<f64>, limit: f64| {
                    ui.label(name);
                    ui.monospace(p.map_or(String::new(), |p| eng(p, "W")));
                    match t {
                        Some(t) => {
                            let colour = if t > limit { egui::Color32::RED } else { ui.visuals().text_color() };
                            ui.colored_label(colour, egui::RichText::new(format!("{t:.0} °C")).monospace());
                        }
                        None => {
                            ui.colored_label(egui::Color32::RED, "runs away");
                        }
                    }
                    ui.monospace(tc.map_or("–".into(), |c| format!("{c:.0} °C")));
                    ui.monospace(format!("{limit:.0} °C"));
                    ui.end_row();
                };
                if let Some((_, t_max)) = transformer_ambient {
                    row(ui, "Transformer (tab 3)", Some(b.part(Part::Transformer)), b.t_transformer, None, t_max);
                }
                row(ui, "Main FET", Some(b.part(Part::Fet)), Some(b.tj_fet), b.tc_fet, th.fet.tj_max);
                for (k, o) in self.spec.outputs.iter().enumerate() {
                    let (Some(tj), Some(l)) = (b.tj_diodes.get(k), b.rect_losses.get(k)) else { continue };
                    let kind = if self.rects.get(k).is_some_and(|r| r.kind == opd_core::rectifier::Kind::Sync) { "SR" } else { "diode" };
                    row(ui, &format!("{} {kind}", o.name), Some(l.device()), Some(*tj), b.tc_diodes.get(k).copied().flatten(), th.rectifier(k).tj_max);
                }
            });
            ui.add_space(6.0);
            ui.strong("Rectifier losses");
            egui::Grid::new("rect-losses").num_columns(7).striped(true).show(ui, |ui| {
                for h in ["", "Conduction", "Dead times", "Recovery", "SR Coss", "SR drive", "Total"] {
                    ui.strong(h).help(match h {
                        "Dead times" => "SR: its body diode conducts in the dead times at turn-on and turn-off",
                        "Recovery" => "Diode reverse recovery (CCM only; Q_rr from tab 4)",
                        "SR Coss" => "SR output capacitance: ½·C_oss·V²·f, charged every cycle and dissipated in the rectifier",
                        "SR drive" => "SR gate drive and controller: dissipated in the controller, not the FET",
                        _ => "",
                    });
                }
                ui.end_row();
                for (o, l) in self.spec.outputs.iter().zip(&b.rect_losses) {
                    ui.label(&o.name);
                    for v in [l.conduction, l.body_diode, l.recovery, l.coss, l.drive, l.total()] {
                        ui.monospace(if v > 0.0 { eng(v, "W") } else { "–".into() });
                    }
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.strong("Thermal paths");
            if transformer_ambient.is_some() {
                ui.label(format!("Ambient {ambient:.0} °C (from tab 3)"));
            } else {
                egui::Grid::new("amb").show(ui, |ui| {
                    number(ui, "Ambient", &mut th.ambient, 1.0, "°C");
                });
            }
            let n = self.spec.outputs.len();
            while th.rectifiers.len() < n {
                let next = th.rectifier(th.rectifiers.len());
                th.rectifiers.push(next);
            }
            th.rectifiers.truncate(n.max(1));
            egui::CollapsingHeader::new(format!("Main FET: {}", th.fet.mount.name())).id_salt("path-fet").show(ui, |ui| Self::path_editor(ui, "fet", &mut th.fet));
            for (k, o) in self.spec.outputs.iter().enumerate() {
                let path = &mut th.rectifiers[k];
                egui::CollapsingHeader::new(format!("{} rectifier: {}", o.name, path.mount.name()))
                    .id_salt(("path-rect", k))
                    .show(ui, |ui| Self::path_editor(ui, &format!("rect{k}"), path));
            }
            ui.small("Starting values are guesses (free air 30 K/W, 125 °C limit): enter your own.");
        });

        ui.separator();
        self.loss_sweeps(ui);
        ui.separator();
        self.design_sweep(ui);
        ui.separator();
        let problems = self.losses_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for p in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", problem_text(p, self)));
        }
    }

    /// One device's thermal path: mount, its resistances, the limit, and a pad calculator for the interface.
pub(crate) fn path_editor(ui: &mut egui::Ui, id: &str, p: &mut budget::Path) {
    egui::Grid::new(("path", id)).num_columns(2).striped(true).show(ui, |ui| {
        ui.label("Mount").help("Free air: on its own copper. Heatsink: junction-case, pad, heatsink to ambient. Cold wall: junction-case, pad, to a wall at a fixed temperature.");
        egui::ComboBox::from_id_salt(("mount", id)).selected_text(p.mount.name()).show_ui(ui, |ui| {
            for m in budget::Mount::ALL {
                ui.selectable_value(&mut p.mount, m, m.name());
            }
        });
        ui.end_row();
        match p.mount {
            budget::Mount::FreeAir => {
                number(ui, "R_th junction to ambient", &mut p.r_ja, 1.0, "K/W");
            }
            budget::Mount::Heatsink | budget::Mount::ColdWall => {
                number(ui, "R_th junction to case", &mut p.r_jc, 1.0, "K/W");
                number(ui, "R_th case to sink (pad)", &mut p.r_cs, 1.0, "K/W");
                if p.mount == budget::Mount::Heatsink {
                    number(ui, "R_th heatsink to ambient", &mut p.r_sa, 1.0, "K/W");
                } else {
                    number(ui, "Cold wall temperature", &mut p.t_wall, 1.0, "°C");
                }
            }
        }
        number(ui, "T_j limit", &mut p.tj_max, 1.0, "°C");
    });
    if p.mount != budget::Mount::FreeAir {
        // Pad calculator (kept per device in the UI memory): thickness, conductivity, contact area.
        let key = egui::Id::unique(("pad", id));
        let mut pad: [f64; 3] = ui.data(|d| d.get_temp(key)).unwrap_or([0.5, 3.0, 150.0]);
        ui.horizontal_wrapped(|ui| {
            ui.weak("Pad:");
            ui.add(crate::typed(&mut pad[0]).suffix(" mm").range(0.01..=10.0));
            ui.add(crate::typed(&mut pad[1]).suffix(" W/(m·K)").range(0.05..=50.0));
            ui.add(crate::typed(&mut pad[2]).suffix(" mm²").range(1.0..=10000.0));
            let r = budget::pad_rth(pad[0] * 1e-3, pad[1], pad[2] * 1e-6);
            if ui.small_button(format!("Use {r:.2} K/W")).help("Set the case-to-sink resistance from the pad: thickness / (conductivity × area)").clicked() {
                p.r_cs = r;
            }
        });
        ui.data_mut(|d| d.insert_temp(key, pad));
    }
}

/// Losses by part and efficiency against Vin (at the slider's load) and against load (at the slider's Vin).
    /// The design redone over a range of switching frequencies or maximum duties (maintainer's review R3, P3).
    fn design_sweep(&mut self, ui: &mut egui::Ui) {
        use opd_core::sweep::{self, Leak, Param};
        egui::CollapsingHeader::new("Design sweep: switching frequency or max duty").id_salt("design-sweep").show(ui, |ui| {
            ui.label(
                "Redoes the whole design at each value (power stage suggestion, turns, gap and wires on this core, leakage, \
                 clamp) and compares efficiency and stresses at Vin min and max, full load. One pass (no fed-back losses).",
            );
            ui.horizontal(|ui| {
                for p in [Param::Fsw, Param::Dmax] {
                    if ui.radio(self.sweep.param == p, p.name()).clicked() && self.sweep.param != p {
                        self.sweep.param = p;
                        self.sweep.points.clear();
                    }
                }
                if ui.button("Run sweep").clicked() {
                    let mut ideal = self.spec.clone();
                    ideal.extra = None;
                    let leak = match self.sw.leak_source {
                        crate::switching_tab::LeakSource::Estimate => Leak::Estimate,
                        crate::switching_tab::LeakSource::PercentOfLp => Leak::PercentOfLp(self.sw.leak_pct),
                        crate::switching_tab::LeakSource::Measured => Leak::Fixed(self.sw.leak_measured),
                    };
                    let m = self.mag.as_ref().ok();
                    let inputs = sweep::Inputs {
                        spec: &ideal,
                        transformer: m.map(|m| &m.build),
                        bpk_auto: m.filter(|m| m.bpk_auto).map(|m| m.core_of_power),
                        switching: &self.sw.build,
                        rectifiers: &self.rects,
                        capacitors: Some(&self.caps),
                        thermal: &self.thermal,
                        sense: self.ctl.build.rs,
                        leak,
                    };
                    self.sweep.points = sweep::run(&inputs, self.sweep.param);
                    self.sweep.made_for = Some(ideal);
                }
            });
            if self.sweep.points.is_empty() {
                ui.weak("Press Run sweep.");
                return;
            }
            let fresh = self.sweep.made_for.as_ref().is_some_and(|s| {
                let mut now = self.spec.clone();
                now.extra = None;
                *s == now
            });
            if !fresh {
                ui.colored_label(egui::Color32::from_rgb(200, 140, 0), "The requirements changed since this sweep: run it again.");
            }
            let param = self.sweep.param;
            let (scale, unit) = match param {
                Param::Fsw => (1e-3, "kHz"),
                Param::Dmax => (100.0, "%"),
            };
            let current = match param {
                Param::Fsw => self.spec.fsw,
                Param::Dmax => self.spec.dmax,
            };
            let pts = &self.sweep.points;
            let link = egui::Id::unique("design-sweep-plot");
            plot_frame_auto("design-sweep-eff", link, 180.0, &format!("{} ({unit})", param.name()), "η (%)").show(ui, |p| {
                for (k, name) in [(0, "η at Vin min"), (1, "η at Vin max")] {
                    let line: Vec<[f64; 2]> = pts.iter().map(|q| [q.x * scale, q.eff[k] * 100.0]).collect();
                    p.line(Line::new(name, line).color(winding_colour(k + 1)).width(2.0).allow_band(false));
                    let bad: Vec<[f64; 2]> = pts.iter().filter(|q| !q.issues.is_empty()).map(|q| [q.x * scale, q.eff[k] * 100.0]).collect();
                    if !bad.is_empty() {
                        p.points(egui_plot::Points::new(format!("{name}: check fails"), bad).color(egui::Color32::RED).radius(4.0));
                    }
                }
                p.vline(VLine::new("This design", current * scale).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
            });
            let mut chosen = None;
            egui::ScrollArea::horizontal().id_salt("design-sweep-table").show(ui, |ui| {
                egui::Grid::new("design-sweep-grid").striped(true).show(ui, |ui| {
                    for h in [param.name(), "V_R", "Turns", "Gap", "B peak", "η min / max", "Loss min / max", "V_DS / limit", "V_rev", "T transf.", "T_j FET", "Checks", ""] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for q in pts {
                        let here = (q.x / current - 1.0).abs() < 1e-6;
                        let x = format!("{:.1} {unit}{}", q.x * scale, if here { " (this)" } else { "" });
                        if here { ui.strong(x) } else { ui.label(x) };
                        ui.monospace(eng(q.v_r, "V"));
                        ui.monospace(if q.n1 > 0 { format!("{}:{}", q.n1, q.ns.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(":")) } else { "–".into() });
                        ui.monospace(if q.n1 > 0 { format!("{:.3} mm", q.gap * 1e3) } else { "–".into() });
                        ui.monospace(if q.b_pk > 0.0 { format!("{:.0} mT", q.b_pk * 1e3) } else { "–".into() });
                        ui.monospace(format!("{:.1} / {:.1} %", q.eff[0] * 100.0, q.eff[1] * 100.0));
                        ui.monospace(format!("{} / {}", eng(q.p_loss[0], "W"), eng(q.p_loss[1], "W")));
                        let vds = format!("{:.0} / {:.0} V", q.v_ds, q.v_ds_limit);
                        if q.v_ds > q.v_ds_limit { ui.colored_label(egui::Color32::RED, vds) } else { ui.monospace(vds) };
                        ui.monospace(format!("{:.0} V", q.v_rev));
                        ui.monospace(q.t_transformer.map_or("runs away".into(), |t| if q.n1 > 0 { format!("{t:.0} °C") } else { "–".into() }));
                        ui.monospace(format!("{:.0} °C", q.tj_fet));
                        if q.issues.is_empty() {
                            ui.colored_label(egui::Color32::from_rgb(0, 140, 60), "✔");
                        } else {
                            ui.colored_label(egui::Color32::RED, q.issues.join(", "));
                        }
                        if !here && ui.small_button("Use").help("Set this value on tab 1 and take the power stage suggestion on tab 2 (as the sweep did)").clicked() {
                            chosen = Some(q.x);
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(x) = chosen {
                match param {
                    Param::Fsw => self.spec.fsw = x,
                    Param::Dmax => self.spec.dmax = x,
                }
                self.design = opd_core::flyback::suggest(&self.spec);
                self.sweep.points.clear();
            }
            ui.small("Turns, gap and wires as the suggestions would make them on this core; your hand edits on tab 3 are not used. A red check: the power stage, transformer, switching or temperature checks fail at that point.");
        });
    }

    fn loss_sweeps(&self, ui: &mut egui::Ui) {
        const N: usize = 41;
        let (vin, load) = (self.vin, self.load);
        let s = &self.spec;
        let by_vin: Vec<(f64, Budget)> =
            (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, self.budget_at(v, load))).collect();
        let by_load: Vec<(f64, Budget)> = (0..N).map(|i| 0.05 + 0.95 * i as f64 / (N - 1) as f64).map(|l| (l * 100.0, self.budget_at(vin, l))).collect();
        let text = ui.visuals().text_color();
        let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, Budget)], mark: f64| {
            p.line(Line::new("Total", pts.iter().map(|(x, b)| [*x, b.p_loss]).collect::<Vec<_>>()).color(text).width(2.0).allow_band(false));
            for (part, title) in PARTS {
                let v: Vec<[f64; 2]> = pts.iter().map(|(x, b)| [*x, b.part(part)]).collect();
                p.line(Line::new(title, v).color(part_colour(part)).width(1.5).allow_band(false));
            }
            p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        };
        let eff = |p: &mut egui_plot::PlotUi, pts: &[(f64, Budget)], mark: f64| {
            let v: Vec<[f64; 2]> = pts.iter().map(|(x, b)| [*x, b.efficiency * 100.0]).collect();
            p.line(Line::new("Efficiency", v).color(egui::Color32::from_rgb(60, 150, 90)).width(2.0).allow_band(false));
            p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        };
        let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
        ui.strong("Losses and efficiency against Vin and load");
        ui.columns(2, |cols| {
            let (ui, link) = (&mut cols[0], egui::Id::unique("bud-vin"));
            ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
            plot_frame("bud-loss-vin", link, 180.0, "Vin (V)", "P (W)").show(ui, |p| losses(p, &by_vin, vin));
            plot_frame_auto("bud-eff-vin", link, 140.0, "Vin (V)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_vin, vin));
            let (ui, link) = (&mut cols[1], egui::Id::unique("bud-load"));
            ui.label(format!("Against load, at Vin {vin} V"));
            plot_frame("bud-loss-load", link, 180.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
            plot_frame_auto("bud-eff-load", link, 140.0, "Load (%)", "η (%)").legend(left_legend()).show(ui, |p| eff(p, &by_load, load * 100.0));
        });
    }
}

/// "12.3 %" and a bar of that share.
pub(crate) fn share_cells(ui: &mut egui::Ui, p: f64, total: f64, colour: egui::Color32) {
    let frac = if total > 0.0 { (p / total).clamp(0.0, 1.0) } else { 0.0 };
    ui.monospace(format!("{:5.1} %", frac * 100.0));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(140.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, ui.visuals().faint_bg_color);
    let bar = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac as f32, rect.height()));
    ui.painter().rect_filled(bar, 2.0, colour);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the core data (skipped without it): the solve settles, every tab's currents carry it, and a
    /// slider move re-solves only its point.
    #[test]
    fn feedback_with_the_default_design() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        if app.mag.is_err() {
            return;
        }
        let fed = app.fed(app.spec.clone());
        if let Ok(m) = &mut app.mag {
            m.sync(&fed, &app.design);
        }
        app.sync_leakage();
        app.sync_rectifiers();
        let t = std::time::Instant::now();
        assert!(app.refresh_feedback());
        let full = t.elapsed();
        assert!(!app.refresh_feedback(), "nothing changed");
        app.load = 0.5;
        let t = std::time::Instant::now();
        assert!(app.refresh_feedback());
        let one = t.elapsed();
        eprintln!("full solve {full:?}, slider point {one:?}");
        app.load = 1.0;
        app.refresh_feedback();
        let on = app.budget_at(app.spec.vin_min, 1.0);
        assert!(budget::balanced(&on), "{} vs {}", on.p_extra_used, on.p_extra_needed);
        app.feedback = false;
        let off = app.budget_at(app.spec.vin_min, 1.0);
        assert_eq!(off.p_extra_used, 0.0);
        assert!(on.p_loss > off.p_loss);
        eprintln!("85 V full load: one pass {:.3} W, η {:.2} %; fed back {:.3} W, η {:.2} %, extra {:.3} W",
            off.p_loss, off.efficiency * 100.0, on.p_loss, on.efficiency * 100.0, on.p_extra_used);
    }

    /// Following the suggestions with the losses fed back: frame after frame the build and the losses settle
    /// (suggestion -> build -> losses -> suggestion). The default example then passes every check.
    #[test]
    fn suggestions_follow_the_fed_back_losses_and_settle() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        if app.mag.is_err() {
            return;
        }
        let frame = |app: &mut App| {
            let fed = app.fed(app.spec.clone());
            if let Ok(m) = &mut app.mag {
                m.sync(&fed, &app.design);
            }
            app.sync_leakage();
            app.sync_rectifiers();
            app.sync_control();
            let changed = app.refresh_feedback();
            app.sync_emi();
            changed
        };
        let mut n = 0;
        while frame(&mut app) {
            n += 1;
            assert!(n < 10, "still changing after {n} frames");
        }
        let b = &app.mag.as_ref().unwrap().build;
        eprintln!("settled after {n} re-solves: N1 {}, gap {:.3} mm", b.primary.turns, b.gap * 1e3);
        assert!(app.stage_problems().is_empty(), "{:?}", app.stage_problems());
        assert!(app.mag_problems().is_empty(), "{:?}", app.mag_problems());
        assert!(app.switching_problems().is_empty(), "{:?}", app.switching_problems());
        assert!(app.rect_problems().is_empty(), "{:?}", app.rect_problems());
        assert!(app.caps_problems().is_empty(), "{:?}", app.caps_problems());
        assert!(app.losses_problems().is_empty(), "{:?}", app.losses_problems());
        assert!(app.control_problems().is_empty(), "{:?}", app.control_problems());
        assert!(app.emi_problems().is_empty(), "{:?}", app.emi_problems());
        let e = &app.emi.build;
        eprintln!("filter: L_DM {:.0} µH, L_CM {:.1} mH, damping {} Ω / {} µF", e.l_dm * 1e6, e.l_cm * 1e3, e.rd, e.cd * 1e6);
    }
}
