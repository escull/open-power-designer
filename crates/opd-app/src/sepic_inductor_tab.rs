// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the SEPIC (slice 6): the inductors on gapped ferrite cores from the library: L1 and L2 as two separate
//! inductors, or one coupled inductor with two windings (`opd_core::sepic_inductor`, `design/sepic_inductor.md`).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::magnetics::{self as mag, Build};
use opd_core::sepic;
use opd_core::sepic_inductor::{self as si, Stage, Which};

use crate::help::Help;
use crate::inductor_tab::{core_note, core_rows, problem_text, search_candidates, search_label, Inductor, ALL_FAMILIES_HELP, MARGIN_HELP, SMALLEST_HELP};
use crate::{eng, number, number_hint, plot_frame, winding_colour, App};

/// Winding 2 of a coupled inductor takes winding 1's strands and insulation (the search sets them on winding 1).
fn match_winding_2(b: &mut Build) {
    let p = b.primary;
    if let Some(w) = b.secondaries.first_mut() {
        (w.strands, w.insulation, w.coat, w.turns) = (p.strands, p.insulation, p.coat, p.turns);
    }
}

impl Inductor {
    /// Apply the suggestions (limit, then turns, gap and wires) while following them.
    /// `ideal` is the stage without the fed-back losses, `fed` the one the checks use; the turns satisfy both
    /// (`si::suggest_fed`), so every caller of this gets the same winding.
    fn sepic_sync(&mut self, ideal: &Stage, fed: &Stage) {
        let b = &mut self.build;
        if self.bpk_auto {
            b.bpk_max = si::bpk_limit(ideal, b, self.core_of_power).value();
        }
        if self.follow {
            match_winding_2(b);
            si::suggest_fed(ideal, fed, b).apply(b);
        }
    }

    /// The smallest size of the current family whose suggested turns, gap and wires pass every check.
    fn sepic_smallest_core(&mut self, lib: &opd_core::library::Library, ideal: &Stage, fed: &Stage) {
        let cands = search_candidates(lib, &self.family, self.all_families);
        let (auto, share) = (self.bpk_auto, self.core_of_power);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.build, &cands, fed.spec.fsw, margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = si::bpk_limit(ideal, b, share).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            match_winding_2(b);
            si::suggest_fed(ideal, fed, b).apply(b);
            si::check(fed, b).is_empty().then(|| fed.corners().iter().map(|&v| si::evaluate(b, fed.spec.fsw, &fed.op(v, 1.0)).p_total).fold(0.0, f64::max))
        });
        self.core_note = core_note(found.as_ref(), cands.len(), search_label(&self.family, self.all_families));
        if let Some(f) = found {
            self.family = f.core.family.clone();
            self.set_winding(&f);
            (self.build.core, self.build.material) = (f.core, f.material);
            self.follow = true;
            self.sepic_sync(ideal, fed);
        }
    }
}

impl App {
    /// The inductors the tab designs: L1 and L2, or the one coupled inductor.
    pub(crate) fn sepic_whiches(&self) -> Vec<Which> {
        if self.sepic.coupled { vec![Which::Coupled] } else { vec![Which::L1, Which::L2] }
    }

    /// Make `sepic_ind` match the arrangement (one coupled inductor with two windings, or two single-winding inductors).
    pub(crate) fn ensure_sepic_ind(&mut self) {
        let n = self.sepic_whiches().len();
        if self.sepic_ind.is_empty() {
            if let Ok(m) = &self.mag {
                let mut i = Inductor::new(m);
                // Start on a material whose loss fit covers the switching frequency (the flyback's may not).
                let f = self.spec.fsw;
                if !i.build.material.fit_covers(f) {
                    if let Some(x) = m.lib.materials_for(&i.build.core).into_iter().find(|x| x.fit_covers(f)) {
                        i.build.material = x.clone();
                    }
                }
                self.sepic_ind.push(i);
            }
        }
        if self.sepic_ind.is_empty() {
            return;
        }
        while self.sepic_ind.len() < n {
            let c = self.sepic_ind[0].clone();
            self.sepic_ind.push(c);
        }
        self.sepic_ind.truncate(n);
        let coupled = self.sepic.coupled;
        for i in &mut self.sepic_ind {
            if coupled && i.build.secondaries.is_empty() {
                i.build.secondaries.push(i.build.primary);
            } else if !coupled {
                i.build.secondaries.clear();
            }
        }
    }

    /// The tab 3 design applies: requirements complete and the tab 2 parts valid.
    pub(crate) fn sepic_ind_ready(&self) -> bool {
        self.requirements_ok() && self.sepic_problems().iter().all(|p| !p.starts_with("Enter"))
    }

    /// Follow the suggestions (called every frame).
    pub(crate) fn sync_sepic_ind(&mut self) {
        if !self.sepic_ind_ready() {
            return;
        }
        self.ensure_sepic_ind();
        let (ideal_spec, fed_spec, parts) = (self.sepic_spec_ideal(), self.sepic_spec(), self.sepic.parts());
        for (i, which) in self.sepic_whiches().into_iter().enumerate() {
            if let Some(ind) = self.sepic_ind.get_mut(i) {
                let (ideal, fed) = (Stage { spec: &ideal_spec, parts: &parts, which }, Stage { spec: &fed_spec, parts: &parts, which });
                ind.sepic_sync(&ideal, &fed);
            }
        }
    }

    pub(crate) fn sepic_ind_started(&self) -> bool {
        self.sepic_ind_ready() && !self.sepic_ind.is_empty()
    }

    /// Problems of the inductors at Vin min and max, full load.
    pub(crate) fn sepic_ind_problems(&self) -> Vec<String> {
        if !self.sepic_ind_started() {
            return Vec::new();
        }
        let (spec, parts) = (self.sepic_spec(), self.sepic.parts());
        let mut v = Vec::new();
        for (which, ind) in self.sepic_whiches().into_iter().zip(&self.sepic_ind) {
            let st = Stage { spec: &spec, parts: &parts, which };
            for p in si::check(&st, &ind.build) {
                v.push(format!("{}: {}", which_name(which), problem_text(&p)));
            }
        }
        v
    }

    pub(crate) fn sepic_inductor_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} inductors", self.topology.name()));
        if !self.sepic_ind_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.ensure_sepic_ind();
        if self.sepic_ind.is_empty() {
            ui.colored_label(egui::Color32::RED, "No core library: the inductors need cores and materials.");
            return;
        }
        self.op_sliders(ui);
        let (spec, ideal_spec, parts) = (self.sepic_spec(), self.sepic_spec_ideal(), self.sepic.parts());
        let (vin, load) = (self.vin, self.load);
        let Ok(mg) = &self.mag else { return };
        let lib = &mg.lib;
        let whiches = self.sepic_whiches();
        for (k, (which, ind)) in whiches.iter().zip(self.sepic_ind.iter_mut()).enumerate() {
            ui.separator();
            let st = Stage { spec: &spec, parts: &parts, which: *which };
            let ideal = Stage { spec: &ideal_spec, parts: &parts, which: *which };
            panel(ui, lib, ind, &ideal, &st, k, vin, load);
        }
        ui.separator();
        let problems = self.sepic_ind_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
        if self.sepic.coupled {
            ui.small(
                "Coupled inductor: both windings have the same turns on one core; the gap sets the winding inductance L_w (tab 2). The flux common to both is k·L_w·(i1 + i2)/N. \
                 The windings are stacked, winding 1 next to the core (GUESS: no interleaving).",
            );
        }
    }
}

fn which_name(w: Which) -> &'static str {
    match w {
        Which::L1 => "L1",
        Which::L2 => "L2",
        Which::Coupled => "Coupled inductor",
    }
}

/// One inductor's design: core, limits, turns, gap and wires on the left, the results at the sliders' point on the right.
fn panel(ui: &mut egui::Ui, lib: &opd_core::library::Library, m: &mut Inductor, ideal: &Stage, st: &Stage, k: usize, vin: f64, load: f64) {
    let salt = format!("sepic-ind{k}");
    ui.heading(format!("{}  ({})", which_name(st.which), eng(st.target_l(), "H")));
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        let mut core_changed = false;
        egui::Grid::new(format!("{salt}-core")).num_columns(2).striped(true).show(ui, |ui| {
            core_changed = core_rows(ui, lib, &mut m.family, &mut m.build, &salt);
            let b = &mut m.build;
            number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
            number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
            let lim = si::bpk_limit(st, b, m.core_of_power);
            let why = format!(
                "Sets the turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed rise) and core loss ({}: the peak flux whose swing gives a core loss of {} at ambient + allowed rise; \
                 the budget is the lower of {:.0} % of the output power and {:.0} % of the allowed loss rise / Rth, here the {}).",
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
                "Smallest gap you will accept (0 = none). The suggestion adds turns (lower flux) until the gap reaches it: below about 0.05 mm the grinding tolerance makes L uncertain (GUESS).");
        });
        if core_changed {
            m.sepic_sync(ideal, st);
        }

        ui.separator();
        ui.horizontal(|ui| {
            ui.checkbox(&mut m.follow, "Follow suggestions").help("Turns, gap and wires track the suggestions; editing one switches this off");
            if ui.button("Use the suggestions").clicked() {
                m.follow = true;
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Smallest core that fits").help(SMALLEST_HELP).clicked() {
                m.sepic_smallest_core(lib, ideal, st);
            }
            ui.checkbox(&mut m.all_families, "all families").on_hover_text(ALL_FAMILIES_HELP);
            ui.add(crate::typed(&mut m.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
            m.strands_boxes(ui);
            if !m.core_note.is_empty() {
                crate::inductor_tab::show_note(ui, &m.core_note);
            }
        });
        m.sepic_sync(ideal, st);
        let g = si::suggest_fed(ideal, st, &m.build);
        let coupled = st.which == Which::Coupled;
        let mut edited = false;
        egui::Grid::new(format!("{salt}-winding")).num_columns(3).striped(true).show(ui, |ui| {
            for h in ["", "Suggested", "Used"] {
                ui.strong(h);
            }
            ui.end_row();
            let b = &mut m.build;
            ui.label(if coupled { "Turns (each winding)" } else { "Turns" });
            ui.monospace(g.n.to_string());
            edited |= ui.add(crate::typed(&mut b.primary.turns).range(1..=100_000)).changed();
            ui.end_row();
            for w in 0..st.n_windings() {
                ui.label(if coupled { format!("Ø bare, winding {}", w + 1) } else { "Ø bare".into() });
                ui.monospace(format!("{:.2} mm", g.d[w] * 1e3));
                let wire = if w == 0 { &mut b.primary } else { &mut b.secondaries[0] };
                let mut mm = wire.d * 1e3;
                if ui.add(crate::typed(&mut mm).fixed_decimals(2).suffix(" mm").range(0.02..=5.0)).changed() {
                    wire.d = mm * 1e-3;
                    edited = true;
                }
                ui.end_row();
            }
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
            let w = &mut b.primary;
            egui::ComboBox::from_id_salt(format!("{salt}-insulation")).selected_text(w.insulation.name()).width(170.0).show_ui(ui, |ui| {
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
        match_winding_2(&mut m.build);
        ui.small(format!(
            "Turns from B peak ≤ limit at the largest flux current ({}, Vin min or max, full load); then more turns until the gap reaches the minimum. \
             Wire: lowest loss that fits the window, at the corner with the largest RMS current.",
            eng(g.i_pk, "A")
        ));

        // Results at the operating point.
        let b = &m.build;
        let p = sepic::operate(st.spec, st.parts, vin, load);
        let op = st.op_of(&p);
        let r = si::evaluate(b, st.spec.fsw, &op);
        let ui = &mut cols[1];
        ui.strong(format!("At Vin {} V, {:.0} % load (as built)", vin, load * 100.0));
        egui::Grid::new(format!("{salt}-res")).num_columns(2).striped(true).show(ui, |ui| {
            let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
            let mut row = |a: &str, v: String| {
                ui.label(a);
                match flag.take() {
                    Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                    None => ui.monospace(v),
                };
                ui.end_row();
            };
            row("L as built (tab 2)", format!("{} ({})", eng(r.l, "H"), eng(st.target_l(), "H")));
            row(if coupled { "Flux current peak / swing" } else { "I peak / ripple" }, format!("{} / {}", eng(op.flux_peak(), "A"), eng(op.flux_swing(), "A")));
            flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
            row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
            row("Flux swing ΔB", format!("{:.0} mT", r.delta_b * 1e3));
            row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
            for (w, res) in r.windings.iter().enumerate() {
                let tag = if coupled { format!(" {}", w + 1) } else { String::new() };
                row(&format!("Copper loss{tag} (DC + AC)"), {
                    let (dc, ac) = opd_core::inductor::copper_split(res);
                    format!("{} ({} + {})", eng(res.loss, "W"), eng(dc, "W"), eng(ac, "W"))
                });
                row(&format!("Layers{tag}"), res.layers.map_or("wire too wide".into(), |n| n.to_string()));
                row(&format!("Rdc / FR / Rac{tag}"), format!("{} / {:.2} / {}", eng(res.rdc, "Ω"), res.fr, eng(res.rac, "Ω")));
                row(&format!("I avg / I rms{tag}"), format!("{} / {}", eng(res.i_avg, "A"), eng(res.i_rms, "A")));
            }
            row("Total loss", eng(r.p_total, "W"));
            row("Thermal resistance", format!("{:.1} K/W", r.rth));
            let t = if r.converged { format!("{:.0} °C (rise {:.0} K)", r.t, r.t - b.ambient) } else { "runaway".into() };
            if r.converged {
                flag.set(crate::derating_ui::limit_line(r.t - b.ambient, b.rise_max).1);
            }
            row("Temperature", t);
            row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3));
        });
        ui.add_space(6.0);
        ui.strong("Flux density in Amin, two periods");
        flux_plot(ui, &salt, &p, &op, st.spec.fsw, r.l / (b.primary.turns.max(1) as f64 * b.core.amin) * 1e3, r.bsat, r.t, b.bpk_max);
    });
}

/// B(t) = L·i_flux(t)/(N·Amin) over two periods (`scale` = mT per A).
#[allow(clippy::too_many_arguments)]
fn flux_plot(ui: &mut egui::Ui, salt: &str, p: &sepic::Point, op: &si::Op, fsw: f64, scale: f64, bsat: f64, t_c: f64, limit: f64) {
    let t = 1.0 / fsw;
    let (lo, hi) = (op.flux.min, op.flux.max);
    let mut pts = Vec::new();
    for k in 0..2 {
        let t0 = k as f64 * t;
        pts.extend([[t0, lo], [t0 + p.t_on, hi], [t0 + p.t_on + p.t_off, lo], [t0 + t, lo]]);
    }
    let pts: Vec<[f64; 2]> = pts.into_iter().map(|q| [q[0] * 1e6, q[1] * scale]).collect();
    plot_frame(&format!("{salt}-flux"), egui::Id::unique(&format!("{salt}-flux-link")), 170.0, "t (µs)", "B (mT)").show(ui, |pl| {
        pl.line(Line::new("B", pts).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.hline(HLine::new(format!("Bsat at {t_c:.0} °C"), bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        pl.hline(HLine::new("B peak limit", limit * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
    });
}

#[cfg(test)]
mod tests {
    use crate::App;
    use eframe::egui;
    use opd_core::topology::Topology;

    fn app() -> Option<App> {
        let dir = crate::data_dir()?;
        let mut app = App::new(Some(dir));
        app.mag.as_ref().ok()?;
        app.topology = Topology::Sepic;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.fsw = 300e3;
        app.spec.ripple = 0.3;
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 1.5;
        app.spec.outputs[0].vf = 0.5;
        app.spec.main = 0;
        Some(app)
    }

    fn draw(app: &mut App) {
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.sync_sepic();
                app.sync_sepic_ind();
                egui::CentralPanel::default().show(ui, |ui| app.sepic_inductor_tab(ui));
            });
            out.textures_delta.clear();
        }
    }

    /// Tab 3 draws for separate and coupled inductors; the smallest-core search finds a design without problems; the
    /// inductors survive a project round trip.
    #[test]
    fn tab_3_separate_and_coupled() {
        let Some(mut app) = app() else { return };
        for coupled in [false, true] {
            app.sepic.coupled = coupled;
            draw(&mut app);
            assert_eq!(app.sepic_ind.len(), if coupled { 1 } else { 2 });
            assert!(app.sepic_ind_started());
            let (spec, ideal_spec, parts) = (app.sepic_spec(), app.sepic_spec_ideal(), app.sepic.parts());
            let lib = app.mag.as_ref().ok().unwrap().lib.clone();
            for (i, which) in app.sepic_whiches().into_iter().enumerate() {
                let st = opd_core::sepic_inductor::Stage { spec: &spec, parts: &parts, which };
                let ideal = opd_core::sepic_inductor::Stage { spec: &ideal_spec, parts: &parts, which };
                app.sepic_ind[i].sepic_smallest_core(&lib, &ideal, &st);
            }
            draw(&mut app);
            let p = app.sepic_ind_problems();
            assert!(p.is_empty(), "coupled {coupled}: {p:?}");
            // The per-frame sync of the main loop (not only the tab's own) leaves the winding as the search made it:
            // finding 50 had the two apply different turns (ideal stage against the fed one) and the status flipped.
            let before: Vec<_> = app.sepic_ind.iter().map(|i| (i.build.primary.turns, i.build.gap)).collect();
            for _ in 0..3 {
                app.sync_sepic_ind();
                draw(&mut app);
            }
            let after: Vec<_> = app.sepic_ind.iter().map(|i| (i.build.primary.turns, i.build.gap)).collect();
            assert_eq!(before, after, "coupled {coupled}: the frame sync moved the winding");
            let p = app.sepic_ind_problems();
            assert!(p.is_empty(), "coupled {coupled} after syncs: {p:?}");
            assert_eq!(app.sepic_ind[0].build.secondaries.len(), usize::from(coupled));
            let proj = app.to_project();
            let mut other = App::new(crate::data_dir());
            other.apply_project(proj);
            assert_eq!(other.sepic_ind.len(), app.sepic_ind.len());
            for (a, b) in other.sepic_ind.iter().zip(&app.sepic_ind) {
                assert_eq!(a.build.core.size, b.build.core.size);
                assert_eq!(a.build.primary, b.build.primary);
                assert_eq!(a.build.secondaries, b.build.secondaries);
                assert_eq!(a.build.gap, b.build.gap);
            }
        }
    }
}
