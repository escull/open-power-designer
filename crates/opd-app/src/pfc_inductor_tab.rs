// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the boost PFC (slice 4): the PFC inductor on a ferrite library core (`opd_core::pfc_inductor`): core and
//! material, flux limit, turns, gap and wire (suggested or the user's), line-cycle losses and temperature. Powder
//! cores and off-the-shelf parts are not offered yet. The build is the app's `ind` (unused by the PFC otherwise).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::magnetics::{self as mag, Wire};
use opd_core::pfc;
use opd_core::pfc_inductor as pind;

use crate::help::Help;
use crate::inductor_tab::{core_note, core_rows, Inductor, search_candidates, search_label, ALL_FAMILIES_HELP, MARGIN_HELP, SMALLEST_HELP};
use crate::{eng, number, number_hint, plot_frame, winding_colour, App};

impl Inductor {
    /// Apply the suggestions (limit, then turns, gap and wire) while following them.
    fn sync_pfc(&mut self, spec: &pfc::Spec, l: f64) {
        let b = &mut self.build;
        if self.bpk_auto {
            b.bpk_max = pind::bpk_limit(spec, l, b, self.core_of_power).value();
        }
        if self.follow {
            let g = pind::suggest(spec, l, b);
            b.primary.turns = g.n;
            b.primary.d = g.d;
            b.gap = g.gap.unwrap_or(0.0);
        }
    }

    /// The smallest size of the current family whose suggested turns, gap and wire pass every check.
    fn smallest_core_pfc(&mut self, lib: &opd_core::library::Library, spec: &pfc::Spec, l: f64) {
        let cands = search_candidates(lib, &self.family, self.all_families);
        let (auto, share) = (self.bpk_auto, self.core_of_power);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.build, &cands, spec.fsw, margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = pind::bpk_limit(spec, l, b, share).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            let g = pind::suggest(spec, l, b);
            (b.primary.turns, b.primary.d, b.gap) = (g.n, g.d, g.gap.unwrap_or(0.0));
            pind::check(spec, l, b).is_empty().then(|| [spec.vac_min, spec.vac_max].iter().map(|&v| pind::evaluate(b, spec, v).p_total).fold(0.0, f64::max))
        });
        self.core_note = core_note(found.as_ref(), cands.len(), search_label(&self.family, self.all_families));
        if let Some(f) = found {
            self.family = f.core.family.clone();
            self.set_winding(&f);
            (self.build.core, self.build.material) = (f.core, f.material);
            self.follow = true;
            self.sync_pfc(spec, l);
        }
    }
}

/// The problem in words; the line voltage replaces the converter input voltage.
fn problem_text(p: &mag::Problem) -> String {
    match p {
        mag::Problem::NoLossFit => "The material has no loss data".into(),
        mag::Problem::FrequencyOutsideFit => "The switching frequency is outside the material's loss-fit range".into(),
        mag::Problem::LpNotReachable { lp_max } => {
            format!("Inductance not reachable: {} even without a gap (more turns or another core)", eng(*lp_max, "H"))
        }
        mag::Problem::InductanceOffTarget { l, target } => format!("As built the inductance is {} but the stage needs {}", eng(*l, "H"), eng(*target, "H")),
        mag::Problem::GapTooSmall { gap, min } => format!(
            "Gap {:.3} mm below the {:.3} mm minimum: L depends on the grinding tolerance (more turns, or a smaller core)",
            gap * 1e3,
            min * 1e3
        ),
        mag::Problem::WireTooWide { .. } => "Wire wider than the winding breadth".into(),
        mag::Problem::WindowOverfull { height, hw } => format!("Window overfull: build {:.2} mm, {:.2} mm available", height * 1e3, hw * 1e3),
        mag::Problem::Saturation { vin, b_pk, bsat } => format!("Saturation at line {vin} V: B peak {:.0} mT > Bsat {:.0} mT", b_pk * 1e3, bsat * 1e3),
        mag::Problem::AboveBLimit { vin, b_pk, limit } => {
            format!("B peak {:.0} mT above the limit {:.0} mT at line {vin} V: add turns and widen the gap to keep L, or raise the limit", b_pk * 1e3, limit * 1e3)
        }
        mag::Problem::TooHot { vin, rise } => format!("Too hot at line {vin} V: rise {rise:.0} K"),
        mag::Problem::NoThermalEquilibrium { vin } => format!("No thermal equilibrium at line {vin} V (runaway)"),
        mag::Problem::SecondariesMismatch | mag::Problem::OutputVoltage { .. } => String::new(),
    }
}

impl App {
    pub(crate) fn pfc_ind_ready(&self) -> bool {
        self.pfc_requirement_problems().is_empty()
    }

    /// Follow the suggestions (called every frame for the PFC).
    pub(crate) fn sync_pfc_ind(&mut self) {
        if !self.pfc_ind_ready() {
            return;
        }
        if self.ind_part.use_part {
            if self.ind_part.part.is_some() {
                let _ = self.pfc_part_problems();
            }
            return;
        }
        if self.ind_powder.on {
            self.sync_pfc_powder();
            return;
        }
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        if let Some(i) = &mut self.ind {
            i.sync_pfc(&s, l);
        }
    }

    pub(crate) fn pfc_ind_started(&self) -> bool {
        self.pfc_ind_ready()
            && if self.ind_part.use_part {
                self.ind_part.part.is_some()
            } else if self.ind_powder.on {
                self.ind_powder.build.is_some()
            } else {
                self.ind.is_some()
            }
    }

    /// Problems of the inductor at the ends of the line range, full load.
    pub(crate) fn pfc_ind_problems(&self) -> Vec<String> {
        if self.ind_part.use_part {
            return if self.pfc_ind_ready() && self.ind_part.part.is_some() { self.pfc_part_problems_cached() } else { Vec::new() };
        }
        if self.ind_powder.on {
            return if self.pfc_ind_ready() && self.ind_powder.build.is_some() { self.pfc_powder_problems() } else { Vec::new() };
        }
        match &self.ind {
            Some(i) if self.pfc_ind_ready() => pind::check(&self.pfc_spec(), self.pfc.l, &i.build).iter().map(problem_text).collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn pfc_inductor_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Boost PFC inductor");
        if !self.pfc_ind_ready() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        // 0 = ferrite core, 1 = part, 2 = powder core (the buck family's choices, saved with the project).
        let mut mode = if self.ind_part.use_part { 1 } else if self.ind_powder.on { 2 } else { 0 };
        ui.horizontal(|ui| {
            ui.radio_value(&mut mode, 0, "Design on a ferrite core").help("Turns, gap and wire on a gapped ferrite core from the library");
            ui.radio_value(&mut mode, 2, "Design on a powder core")
                .help("Turns and wire on a powder toroid (distributed gap, the inductance swings with the current) from the library (File → Component library… → Powder materials / Toroids)");
            ui.radio_value(&mut mode, 1, "Use a part").help("An off-the-shelf inductor from the library (File → Component library… → Inductors), checked against its ratings");
        });
        self.ind_part.use_part = mode == 1;
        self.ind_powder.on = mode == 2;
        let s = self.pfc_spec();
        let l = self.pfc.l;
        let (lo, hi) = (s.vac_min, s.vac_max);
        if self.pfc.view_vac < lo || self.pfc.view_vac > hi {
            self.pfc.view_vac = lo;
        }
        ui.add(egui::Slider::new(&mut self.pfc.view_vac, lo..=hi).text("Line voltage (V RMS)"));
        let vac = self.pfc.view_vac;
        if mode == 1 {
            self.pfc_part_tab(ui);
            return;
        }
        if mode == 2 {
            self.pfc_powder_tab(ui);
            return;
        }
        if self.mag.is_err() || self.ind.is_none() {
            ui.colored_label(egui::Color32::RED, "No core library: the inductor needs cores and materials.");
            return;
        }
        let (Ok(mg), Some(m)) = (&self.mag, &mut self.ind) else { return };
        let lib = &mg.lib;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let mut core_changed = false;
            egui::Grid::new("pfc-ind-core").num_columns(2).striped(true).show(ui, |ui| {
                core_changed = core_rows(ui, lib, &mut m.family, &mut m.build, "pfc-ind");
                let b = &mut m.build;
                number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
                let lim = pind::bpk_limit(&s, l, b, m.core_of_power);
                let why = format!(
                    "Sets the turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed rise) and core \
                     loss ({}: the peak flux whose line-cycle-mean core loss is {} at ambient + allowed rise; the budget is the lower \
                     of {:.0} % of the output power and {:.0} % of the allowed loss rise / Rth, here the {}).",
                    lim.saturation * 1e3,
                    lim.loss.map_or("no loss fit".to_string(), |x| format!("{:.0} mT", x * 1e3)),
                    eng(lim.budget, "W"),
                    m.core_of_power * 100.0,
                    mag::CORE_LOSS_SHARE * 100.0,
                    if lim.by_power { "output power share" } else { "thermal share" }
                );
                ui.label("Core loss budget").help(&why);
                ui.horizontal(|ui| {
                    let mut pct = m.core_of_power * 100.0;
                    if ui.add(crate::typed(&mut pct).suffix(" % of output").range(0.1..=100.0)).help(&why).changed() {
                        m.core_of_power = pct / 100.0;
                    }
                    ui.weak(format!("= {}", eng(lim.budget, "W"))).help(&why);
                });
                ui.end_row();
                ui.label("B peak limit (turns)").help(&why);
                ui.horizontal(|ui| {
                    let mut mt = b.bpk_max * 1e3;
                    if ui.add(crate::typed(&mut mt).suffix(" mT").range(10.0..=1000.0)).help(&why).changed() {
                        b.bpk_max = mt * 1e-3;
                        m.bpk_auto = false;
                    }
                    if m.bpk_auto {
                        let by = if lim.by_loss() { "core loss" } else { "saturation" };
                        ui.weak(format!("suggested (by {by})")).help(&why);
                    } else if ui.small_button("Suggest").help(&why).clicked() {
                        m.bpk_auto = true;
                        b.bpk_max = lim.value();
                    }
                });
                ui.end_row();
                number_hint(ui, "Minimum gap", &mut b.min_gap, 1e3, "mm",
                    "Smallest gap you will accept (0 = none). The suggestion adds turns (lower flux) until the gap reaches it: \
                     below about 0.05 mm the grinding tolerance makes L uncertain (GUESS).");
            });
            if core_changed {
                m.sync_pfc(&s, l);
            }

            ui.separator();
            ui.horizontal(|ui| {
                ui.checkbox(&mut m.follow, "Follow suggestions").help("Turns, gap and wire track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    m.follow = true;
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Smallest core that fits").help(SMALLEST_HELP).clicked() {
                    m.smallest_core_pfc(lib, &s, l);
                }
                ui.checkbox(&mut m.all_families, "all families").on_hover_text(ALL_FAMILIES_HELP);
                ui.add(crate::typed(&mut m.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
                m.strands_boxes(ui);
                if !m.core_note.is_empty() {
                    crate::inductor_tab::show_note(ui, &m.core_note);
                }
            });
            m.sync_pfc(&s, l);
            let g = pind::suggest(&s, l, &m.build);
            let mut edited = false;
            egui::Grid::new("pfc-ind-winding").num_columns(3).striped(true).show(ui, |ui| {
                for h in ["", "Suggested", "Used"] {
                    ui.strong(h);
                }
                ui.end_row();
                let b = &mut m.build;
                ui.label("Turns");
                ui.monospace(g.n.to_string());
                edited |= ui.add(crate::typed(&mut b.primary.turns).range(1..=100_000)).changed();
                ui.end_row();
                ui.label("Ø bare");
                ui.monospace(format!("{:.2} mm", g.d * 1e3));
                let mut mm = b.primary.d * 1e3;
                if ui.add(crate::typed(&mut mm).fixed_decimals(2).suffix(" mm").range(0.02..=5.0)).changed() {
                    b.primary.d = mm * 1e-3;
                    edited = true;
                }
                ui.end_row();
                ui.label("Strands");
                ui.label("");
                edited |= ui.add(crate::typed(&mut b.primary.strands).range(1..=200)).changed();
                ui.end_row();
                ui.label("Airgap (centre leg)");
                ui.monospace(g.gap.map_or("none needed".into(), |x| format!("{:.3} mm", x * 1e3)));
                let mut mm = b.gap * 1e3;
                if ui.add(crate::typed(&mut mm).fixed_decimals(3).suffix(" mm").range(0.0..=20.0)).changed() {
                    b.gap = mm * 1e-3;
                    edited = true;
                }
                ui.end_row();
                ui.label("Wire");
                let w: &mut Wire = &mut b.primary;
                egui::ComboBox::from_id_salt("pfc-ind-insulation").selected_text(w.insulation.name()).width(170.0).show_ui(ui, |ui| {
                    for i in mag::Insulation::ALL {
                        if ui.selectable_label(w.insulation == i, i.name()).clicked() && w.insulation != i {
                            w.insulation = i;
                            w.coat = i.default_coat();
                        }
                    }
                });
                ui.monospace(format!("outer Ø {:.3} mm", w.outer() * 1e3));
                ui.end_row();
            });
            if edited {
                m.follow = false;
            }
            ui.small(format!(
                "Turns from B peak ≤ limit at the largest inductor peak current ({}, line min or max, full load); then more \
                 turns until the gap reaches the minimum. Wire: lowest loss that fits the window, at the line end with the \
                 largest RMS current (line-frequency current at R_dc, switching ripple at R_ac).",
                eng(g.i_pk, "A")
            ));

            let b = &m.build;
            let r = pind::evaluate(b, &s, vac);
            let op = pfc::operate(&s, r.l, vac);
            let ui = &mut cols[1];
            ui.strong(format!("At line {vac:.0} V, full load (as built)"));
            egui::Grid::new("pfc-ind-res").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                        None => ui.monospace(v),
                    };
                    ui.end_row();
                };
                row("L as built (tab 2)", format!("{} ({})", eng(r.l, "H"), eng(l, "H")));
                row("I peak / ripple pp", format!("{} / {}", eng(op.inductor.max, "A"), eng(op.ripple_pp, "A")));
                flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Largest flux swing ΔB", format!("{:.0} mT", r.delta_b * 1e3));
                row("Core loss, line-cycle mean (eddy)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                let (dc, ac) = opd_core::inductor::copper_split(&r.winding);
                row("Copper loss (line + ripple)", format!("{} ({} + {})", eng(r.winding.loss, "W"), eng(dc, "W"), eng(ac, "W")));
                row("Total loss", eng(r.p_total, "W"));
                row("Thermal resistance", format!("{:.1} K/W", r.rth));
                let t = if r.converged { format!("{:.0} °C (rise {:.0} K)", r.t, r.t - b.ambient) } else { "runaway".into() };
                if r.converged {
                    flag.set(crate::derating_ui::limit_line(r.t - b.ambient, b.rise_max).1);
                }
                row("Temperature", t);
                let w = &r.winding;
                row("Layers", w.layers.map_or("wire too wide".into(), |n| n.to_string()));
                row("Rdc / FR / Rac", format!("{} / {:.2} / {}", eng(w.rdc, "Ω"), w.fr, eng(w.rac, "Ω")));
                row("I line rms / I rms", format!("{} / {}", eng(w.i_avg, "A"), eng(w.i_rms, "A")));
                row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3));
            });
            ui.add_space(6.0);
            ui.strong("Peak flux in Amin over half a line cycle");
            flux_plot(ui, &s, r.l, vac, r.l / (b.primary.turns.max(1) as f64 * b.core.amin) * 1e3, r.bsat, r.t, b.bpk_max);
        });
        ui.separator();
        let problems = self.pfc_ind_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (line min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// B_pk(θ) = L·i_max(θ)/(N·Amin) over half a line cycle (`scale` = mT per A).
#[allow(clippy::too_many_arguments)]
fn flux_plot(ui: &mut egui::Ui, s: &pfc::Spec, l: f64, vac: f64, scale: f64, bsat: f64, t_c: f64, limit: f64) {
    let pts: Vec<[f64; 2]> = pfc::line_points(s, l, vac, 200)
        .into_iter()
        .map(|p| [p.theta / (2.0 * std::f64::consts::PI * s.f_line) * 1e3, p.il_max * scale])
        .collect();
    plot_frame("pfc-ind-flux", egui::Id::unique("pfc-ind-flux-link"), 170.0, "t (ms)", "B (mT)").show(ui, |pl| {
        pl.line(Line::new("B peak", pts).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.hline(HLine::new(format!("Bsat at {t_c:.0} °C"), bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        pl.hline(HLine::new("B peak limit", limit * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    /// Tab 3 for the PFC draws headless and, with the suggestions followed, ends without flux or inductance problems.
    #[test]
    fn tab_3_draws() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        app.topology = Topology::BoostPfc;
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_pfc();
                    app.sync_pfc_ind();
                    app.pfc_inductor_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
        let Some(i) = &app.ind else { return };
        eprintln!("IND core={} turns={} gap={} d={} problems={:?}", i.build.core.size, i.build.primary.turns, i.build.gap, i.build.primary.d, app.pfc_ind_problems());
        // The default ETD44 is too small for 2 mH at 5 A peak: it is flagged.
        assert!(!app.pfc_ind_problems().is_empty());
        // The smallest core that fits is found for a 300 W PFC and passes every check.
        let (s, l) = (app.pfc_spec(), app.pfc.l);
        let lib = app.mag.as_ref().ok().map(|m| m.lib.clone()).unwrap();
        let i = app.ind.as_mut().unwrap();
        i.smallest_core_pfc(&lib, &s, l);
        eprintln!("SMALLEST {} -> {} turns={} gap={}", i.core_note, i.build.core.size, i.build.primary.turns, i.build.gap);
        assert!(pind::check(&s, l, &i.build).is_empty(), "{:?}", pind::check(&s, l, &i.build));
    }

    /// Tab 3 in powder-core and part mode draws headless, with the example library rows, and the checks respond.
    #[test]
    fn powder_and_part_modes_draw() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        // Powder: the example materials and a toroid large enough for 2 mH, the suggested turns and wire.
        app.ind_powder.materials = opd_core::powder::example_materials();
        app.ind_powder.cores = vec![opd_core::powder::Toroid::from_dimensions("big", "example", 63e-3, 38e-3, 25e-3)];
        let (s, l) = (app.pfc_spec(), app.pfc.l);
        let c = opd_core::pfc_powder::candidates(&s, &app.pfc_powder_template(app.ind_powder.cores[0].clone(), app.ind_powder.materials[1].clone()), &app.ind_powder.cores, &app.ind_powder.materials, l, s.ripple);
        assert!(!c.is_empty());
        app.ind_powder.build = Some(c[0].build.clone());
        app.ind_powder.on = true;
        // Part: an example part.
        app.ind_part.list = opd_core::inductor_part::examples();
        app.ind_part.part = Some(app.ind_part.list[0].clone());
        let ctx = egui::Context::default();
        for part_mode in [false, true] {
            app.ind_powder.on = !part_mode;
            app.ind_part.use_part = part_mode;
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        app.sync_pfc();
                        app.sync_pfc_ind();
                        app.pfc_inductor_tab(ui);
                    });
                });
                out.textures_delta.clear();
            }
            assert!(app.pfc_ind_started());
        }
        // The 22 µH example part is far from 2 mH and saturates: it is flagged.
        assert!(!app.pfc_ind_problems().is_empty());
    }
}
