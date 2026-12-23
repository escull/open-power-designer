// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the non-isolated topologies (slice 2): the power inductor on a library core (`opd_core::inductor`):
//! core and material, flux limit, turns, gap and wire (suggested or the user's), losses and temperature.

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::inductor as ind;
use opd_core::magnetics::{self as mag, Build, Wire};
use opd_core::nonisolated as ni;

use crate::help::Help;
use crate::{eng, number, number_hint, plot_frame, winding_colour, App, Magnetics};

/// Help on the "Smallest core that fits" buttons.
pub(crate) const SMALLEST_HELP: &str = "Tries the sizes of this family from the smallest up and takes the first whose suggested turns, gap and wires pass every check (window, flux, temperature, ...). Keeps the material when the size is made in it. Uses the core-loss budget and flux limit above.";

/// Help on the margin box next to the "Smallest core that fits" buttons.
pub(crate) const STRANDS_HELP: &str = "Most parallel strands the primary may have in the search (1 = never add strands). A size that fails with one thick wire is retried with 2, 3, ... thinner strands side by side (less proximity loss) before the next size is tried; the strand count found is set on the primary. Transformers and inductors (the primary or the one winding). Not saved with the project.";
pub(crate) const LITZ_HELP: &str = "After the parallel strands, a size that still fails is retried with a litz primary of 10, 20, 40 ... 300 strands (strand diameter chosen by the suggestion). Only when the primary is enamelled or litz already, never in place of TIW / FIW wire. Litz costs more and fills the window less well than the model assumes (the bundle is round, packing 1.155 sqrt(n) strand diameters). Transformers and inductors (the primary or the one winding). Not saved with the project.";
pub(crate) const MARGIN_HELP: &str = "Headroom the search keeps: it looks for a size that still passes with the allowed temperature rise, the window height and the flux limit each reduced by this percentage (0 = the smallest size that just passes). The tab afterwards shows the normal limits. Not saved with the project.";

/// Help on the "all families" box.
pub(crate) const ALL_FAMILIES_HELP: &str = "Search every core family of the library (E, ETD, EC, PQ, RM, ...; rings excluded), smallest core volume first, and switch the tab to the family found. The window is judged by its height and mean turn length, so a very different shape (pot, planar) is only as good as that model; read the result.";

/// The inductor build the user owns (one winding: the build's `primary`).
#[derive(Debug, Clone)]
pub struct Inductor {
    pub family: String,
    pub build: Build,
    /// Turns, gap and wire track the suggestions; editing one switches this off.
    pub follow: bool,
    /// The B peak limit follows `ind::bpk_limit`; typing one switches it off.
    pub bpk_auto: bool,
    /// Core-loss budget for that limit, as a share of the output power.
    pub core_of_power: f64,
    /// Result of the last "Smallest core that fits" search (not saved).
    pub core_note: String,
    /// Headroom the "Smallest core that fits" search keeps (%); not saved.
    pub margin_pct: f64,
    /// "Smallest core that fits" searches every family of the library, not just the current one; not saved.
    pub all_families: bool,
    /// Most parallel strands the search may use (1 = it adds none); not saved.
    pub max_strands: u32,
    /// The search may also try litz bundles; not saved.
    pub litz: bool,
}

impl Inductor {
    /// Starts on the transformer's core and material (the user picks a size to suit).
    pub fn new(m: &Magnetics) -> Self {
        let mut build = m.build.clone();
        build.primary = Wire::new(1, 0.5e-3, 1);
        build.secondaries.clear();
        build.split = false;
        build.creepage = 0.0;
        build.gap = 0.0;
        Inductor { family: m.family.clone(), build, follow: true, bpk_auto: true, core_of_power: mag::CORE_LOSS_OF_POWER, core_note: String::new(), margin_pct: 0.0, all_families: false, max_strands: 1, litz: false }
    }

    /// Apply the suggestions (limit, then turns, gap and wire) while following them.
    fn sync(&mut self, spec: &ni::Spec, l: f64) {
        let b = &mut self.build;
        if self.bpk_auto {
            b.bpk_max = ind::bpk_limit(spec, l, b, self.core_of_power).value();
        }
        if self.follow {
            let g = ind::suggest(spec, l, b);
            b.primary.turns = g.n;
            b.primary.d = g.d;
            b.gap = g.gap.unwrap_or(0.0);
        }
    }

    /// The strands and insulation a search found, on the winding.
    pub(crate) fn set_winding(&mut self, f: &mag::CoreFit) {
        self.build.primary.strands = f.strands;
        if self.build.primary.insulation != f.insulation {
            (self.build.primary.insulation, self.build.primary.coat) = (f.insulation, f.insulation.default_coat());
        }
    }

    /// The strands boxes next to a "Smallest core that fits" button.
    pub(crate) fn strands_boxes(&mut self, ui: &mut egui::Ui) {
        ui.add(crate::typed(&mut self.max_strands).range(1..=12).prefix("strands up to ")).on_hover_text(STRANDS_HELP);
        ui.checkbox(&mut self.litz, "litz").on_hover_text(LITZ_HELP);
    }

    /// The smallest size of the current family whose suggested turns, gap and wire pass every check (material kept
    /// when the size offers it), applied while following; the outcome goes to `core_note`.
    pub(crate) fn smallest_core(&mut self, lib: &opd_core::library::Library, spec: &ni::Spec, l: f64) {
        let cands = search_candidates(lib, &self.family, self.all_families);
        let (auto, share) = (self.bpk_auto, self.core_of_power);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.build, &cands, spec.fsw, margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = ind::bpk_limit(spec, l, b, share).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            let g = ind::suggest(spec, l, b);
            (b.primary.turns, b.primary.d, b.gap) = (g.n, g.d, g.gap.unwrap_or(0.0));
            ind::check(spec, l, b).is_empty().then(|| {
                [spec.vin_min, spec.vin_max].iter().map(|&v| ind::evaluate(b, spec, &ni::operate(spec, l, v, 1.0)).p_total).fold(0.0, f64::max)
            })
        });
        self.core_note = core_note(found.as_ref(), cands.len(), search_label(&self.family, self.all_families));
        if let Some(f) = found {
            self.family = f.core.family.clone();
            self.set_winding(&f);
            (self.build.core, self.build.material) = (f.core, f.material);
            self.follow = true;
            self.sync(spec, l);
        }
    }
}

/// The sizes of `family` that are made in at least one material with a loss fit, with those materials.
pub(crate) fn family_candidates(lib: &opd_core::library::Library, family: &str) -> Vec<(mag::Core, Vec<mag::Material>)> {
    lib.cores
        .iter()
        .filter(|c| c.family == family)
        .map(|c| (c.clone(), lib.materials_for(c).into_iter().cloned().collect::<Vec<_>>()))
        .filter(|(_, m)| !m.is_empty())
        .collect()
}

/// The candidates of a search: the family's sizes, or every family's.
pub(crate) fn search_candidates(lib: &opd_core::library::Library, family: &str, all: bool) -> Vec<(mag::Core, Vec<mag::Material>)> {
    if !all {
        return family_candidates(lib, family);
    }
    lib.families().into_iter().flat_map(|f| family_candidates(lib, f)).collect()
}

/// What the result line calls the searched set.
pub(crate) fn search_label(family: &str, all: bool) -> &str {
    if all { "library" } else { family }
}

/// The line shown next to a "Smallest core that fits" button.
pub(crate) fn core_note(found: Option<&mag::CoreFit>, sizes: usize, family: &str) -> String {
    match found {
        Some(f) => {
            let strands = match (f.insulation, f.strands) {
                (mag::Insulation::Litz, n) => format!(", primary litz of {n} strands"),
                (_, n) if n > 1 => format!(", primary {n} strands in parallel"),
                _ => String::new(),
            };
            format!("{} with {}{strands}: smallest of {sizes} {family} sizes that passes", f.core.name(), f.material.name)
        }
        None if family == "library" => "No core in the library passes every check: change the material, the margin or the requirements".to_string(),
        None => format!("No {family} size passes every check. Tick \"all families\" to search every family, or change the material, the margin or the requirements"),
    }
}

/// Show the result line of a core search: a failed search ("No ... passes every check") in red so it cannot be taken for
/// a button that does nothing (maintainer 2026-11-15), the rest in the quiet style.
pub(crate) fn show_note(ui: &mut egui::Ui, note: &str) {
    if note.starts_with("No ") {
        ui.colored_label(egui::Color32::RED, note);
    } else {
        ui.weak(note);
    }
}

/// The problem in words (one winding; L instead of the transformer's Lp).
pub(crate) fn problem_text(p: &mag::Problem) -> String {
    match p {
        mag::Problem::NoLossFit => "The material has no loss data".into(),
        mag::Problem::FrequencyOutsideFit => "The switching frequency is outside the material's loss-fit range".into(),
        mag::Problem::LpNotReachable { lp_max } => {
            format!("Inductance not reachable: {} even without a gap (more turns or another core)", eng(*lp_max, "H"))
        }
        mag::Problem::InductanceOffTarget { l, target } => format!(
            "As built the inductance is {} but the power stage (tab 2) needs {} (±{:.0} %): change the turns or the gap, or use the suggestions",
            eng(*l, "H"),
            eng(*target, "H"),
            mag::L_TOLERANCE * 100.0
        ),
        mag::Problem::GapTooSmall { gap, min } => format!(
            "Gap {:.3} mm below the {:.3} mm minimum: L depends on the grinding tolerance (more turns, or a smaller core)",
            gap * 1e3,
            min * 1e3
        ),
        mag::Problem::WireTooWide { .. } => "Wire wider than the winding breadth".into(),
        mag::Problem::WindowOverfull { height, hw } => format!("Window overfull: build {:.2} mm, {:.2} mm available", height * 1e3, hw * 1e3),
        mag::Problem::Saturation { vin, b_pk, bsat } => format!("Saturation at Vin {vin} V: B peak {:.0} mT > Bsat {:.0} mT", b_pk * 1e3, bsat * 1e3),
        mag::Problem::AboveBLimit { vin, b_pk, limit } => {
            format!("B peak {:.0} mT above the limit {:.0} mT at Vin {vin} V: add turns and widen the gap to keep L (\"Gap to suit the turns\"), or raise the limit", b_pk * 1e3, limit * 1e3)
        }
        mag::Problem::TooHot { vin, rise } => format!("Too hot at Vin {vin} V: rise {rise:.0} K"),
        mag::Problem::NoThermalEquilibrium { vin } => format!("No thermal equilibrium at Vin {vin} V (runaway)"),
        mag::Problem::SecondariesMismatch | mag::Problem::OutputVoltage { .. } => String::new(),
    }
}

impl App {
    /// The inductor design applies: requirements complete and the voltages suit the topology.
    pub(crate) fn ind_ready(&self) -> bool {
        self.requirements_ok() && self.topology.voltage_problem(self.spec.vin_min, self.spec.vin_max, self.ni_spec().vout).is_none()
    }

    /// Follow the suggestions (called every frame for the non-isolated topologies).
    pub(crate) fn sync_ind(&mut self) {
        if !self.ind_ready() || self.ind_part.use_part {
            return;
        }
        if self.ind_powder.on {
            self.sync_powder();
            return;
        }
        let (s, l) = (self.ni_spec_ideal(), self.out_l());
        if let Some(i) = &mut self.ind {
            i.sync(&s, l);
        }
    }

    /// Problems of the inductor at Vin min and max, full load.
    pub(crate) fn ind_problems(&self) -> Vec<String> {
        self.memo.get("ind_problems", self.ni_key(), || self.ind_problems_now())
    }

    fn ind_problems_now(&self) -> Vec<String> {
        if self.ind_part.use_part {
            return if self.ind_ready() && self.ind_part.part.is_some() { self.part_problems().into_iter().map(|t| self.real_vin_text(t)).collect() } else { Vec::new() };
        }
        if self.ind_powder.on {
            return if self.ind_ready() && self.ind_powder.build.is_some() { self.powder_problems().into_iter().map(|t| self.real_vin_text(t)).collect() } else { Vec::new() };
        }
        match &self.ind {
            Some(i) if self.ind_ready() => ind::check(&self.ni_spec(), self.out_l(), &i.build).iter().map(|p| self.real_vin_text(problem_text(p))).collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn ind_started(&self) -> bool {
        self.ind_ready()
            && if self.ind_part.use_part {
                self.ind_part.part.is_some()
            } else if self.ind_powder.on {
                self.ind_powder.build.is_some()
            } else {
                self.ind.is_some()
            }
    }

    pub(crate) fn inductor_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} inductor", self.topology.name()));
        if !self.ind_ready() {
            ui.label("Complete the requirements (tab 1) with voltages that suit the topology first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        self.inductor_body(ui);
    }

    /// The inductor choice and its design (below the operating-point sliders): the buck family's tab 3, and the
    /// forward family's output inductor.
    pub(crate) fn inductor_body(&mut self, ui: &mut egui::Ui) {
        // 0 = ferrite core, 1 = part, 2 = powder core.
        let mut mode = if self.ind_part.use_part { 1 } else if self.ind_powder.on { 2 } else { 0 };
        ui.horizontal(|ui| {
            ui.radio_value(&mut mode, 0, "Design on a ferrite core").help("Turns, gap and wire on a gapped ferrite core from the library");
            ui.radio_value(&mut mode, 2, "Design on a powder core")
                .help("Turns and wire on a powder toroid (distributed gap, the inductance swings with the current) from the library (File → Component library… → Powder materials / Toroids)");
            ui.radio_value(&mut mode, 1, "Use a part")
                .help("An off-the-shelf inductor from the library (File → Component library… → Inductors), checked against its ratings");
        });
        self.ind_part.use_part = mode == 1;
        self.ind_powder.on = mode == 2;
        if self.ind_part.use_part {
            self.part_tab(ui);
            return;
        }
        if self.ind_powder.on {
            self.powder_tab(ui);
            return;
        }
        if self.mag.is_err() || self.ind.is_none() {
            ui.colored_label(egui::Color32::RED, "No core library: the inductor needs cores and materials.");
            return;
        }
        let s = self.ni_spec();
        let l = self.out_l();
        let (vin, load) = (self.vin, self.load);
        let v_stage = self.out_vin(vin);
        let (Ok(mg), Some(m)) = (&self.mag, &mut self.ind) else { return };
        let lib = &mg.lib;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let mut core_changed = false;
            egui::Grid::new("ind-core").num_columns(2).striped(true).show(ui, |ui| {
                core_changed = core_rows(ui, lib, &mut m.family, &mut m.build, "ind");
                let b = &mut m.build;
                number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
                let lim = ind::bpk_limit(&s, l, b, m.core_of_power);
                let why = format!(
                    "Sets the turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed rise) and core \
                     loss ({}: the peak flux whose swing gives a core loss of {} at ambient + allowed rise; the budget is the lower \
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
                m.sync(&s, l);
            }

            ui.separator();
            ui.horizontal(|ui| {
                ui.checkbox(&mut m.follow, "Follow suggestions").help("Turns, gap and wire track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    m.follow = true;
                }
                if ui
                    .button("Gap to suit the turns")
                    .help("Keeps your turns and sets the gap that gives the inductance tab 2 needs (so the flux follows the turns: more turns, lower flux).")
                    .clicked()
                {
                    match mag::gap_for(&m.build.core, m.build.material.mu_i, m.build.primary.turns, l) {
                        Some(g) => {
                            m.build.gap = g;
                            m.core_note.clear();
                        }
                        None => {
                            m.core_note = format!(
                                "{} turns give less than {} even without a gap: more turns are needed.",
                                m.build.primary.turns,
                                eng(l, "H")
                            );
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Smallest core that fits").help(SMALLEST_HELP).clicked() {
                    m.smallest_core(lib, &s, l);
                }
                ui.checkbox(&mut m.all_families, "all families").on_hover_text(ALL_FAMILIES_HELP);
                ui.add(crate::typed(&mut m.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
                m.strands_boxes(ui);
                if !m.core_note.is_empty() {
                    crate::inductor_tab::show_note(ui, &m.core_note);
                }
            });
            m.sync(&s, l);
            let g = ind::suggest(&s, l, &m.build);
            let mut edited = false;
            egui::Grid::new("ind-winding").num_columns(3).striped(true).show(ui, |ui| {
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
                let w = &mut b.primary;
                egui::ComboBox::from_id_salt("ind-insulation").selected_text(w.insulation.name()).width(170.0).show_ui(ui, |ui| {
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
                "Turns from B peak ≤ limit at the largest inductor peak current ({}, Vin min or max, full load); then more \
                 turns until the gap reaches the minimum. Wire: lowest loss that fits the window, at the corner with the \
                 largest RMS current.",
                eng(g.i_pk, "A")
            ));

            // Results at the operating point.
            let b = &m.build;
            let op = ni::operate(&s, l, v_stage, load);
            let r = ind::evaluate(b, &s, &op);
            let ui = &mut cols[1];
            ui.strong(format!("At Vin {} V, {:.0} % load (as built)", vin, load * 100.0));
            egui::Grid::new("ind-res").num_columns(2).striped(true).show(ui, |ui| {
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
                if v_stage != vin {
                    row("Secondary side Vin/n − Vf", eng(v_stage, "V"));
                }
                row("I peak / ripple", format!("{} / {}", eng(op.inductor.max, "A"), eng(op.inductor.max - op.inductor.min.max(0.0), "A")));
                flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Flux swing ΔB", format!("{:.0} mT", r.delta_b * 1e3));
                row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                let (dc, ac) = ind::copper_split(&r.winding);
                row("Copper loss (DC + AC)", format!("{} ({} + {})", eng(r.winding.loss, "W"), eng(dc, "W"), eng(ac, "W")));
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
                row("I avg / I rms", format!("{} / {}", eng(w.i_avg, "A"), eng(w.i_rms, "A")));
                row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3));
            });
            ui.add_space(6.0);
            ui.strong("Flux density in Amin, two periods");
            flux_plot(ui, &op, s.fsw, r.l / (b.primary.turns.max(1) as f64 * b.core.amin) * 1e3, r.bsat, r.t, b.bpk_max);
        });
        ui.separator();
        let problems = self.ind_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// Core family, size and material rows (in a two-column grid) for a ferrite build from the library; ids salted with
/// `salt`. Returns whether the core changed (the material follows when the new core is not made in it).
pub(crate) fn core_rows(ui: &mut egui::Ui, lib: &opd_core::library::Library, family: &mut String, build: &mut Build, salt: &str) -> bool {
    let mut core_changed = false;
    let usable = |c: &&mag::Core| !lib.materials_for(c).is_empty();
    ui.label("Core family");
    egui::ComboBox::from_id_salt(format!("{salt}-family")).selected_text(family.as_str()).show_ui(ui, |ui| {
        for f in lib.families() {
            if lib.cores.iter().filter(usable).any(|c| c.family == f) && ui.selectable_label(*family == f, f).clicked() && *family != f {
                *family = f.to_string();
                if let Some(c) = lib.cores.iter().filter(usable).find(|c| c.family == f) {
                    build.core = c.clone();
                    core_changed = true;
                }
            }
        }
    });
    ui.end_row();
    ui.label("Size");
    egui::ComboBox::from_id_salt(format!("{salt}-size")).selected_text(&build.core.size).show_ui(ui, |ui| {
        for c in lib.cores.iter().filter(usable).filter(|c| c.family == *family) {
            if ui.selectable_label(build.core.size == c.size, &c.size).clicked() && build.core.size != c.size {
                build.core = c.clone();
                core_changed = true;
            }
        }
    });
    ui.end_row();
    let materials = lib.materials_for(&build.core);
    if core_changed && !materials.iter().any(|x| x.name == build.material.name) {
        build.material = materials[0].clone();
    }
    ui.label("Material");
    egui::ComboBox::from_id_salt(format!("{salt}-material")).selected_text(&build.material.name).show_ui(ui, |ui| {
        for x in materials {
            if ui.selectable_label(build.material.name == x.name, &x.name).clicked() && build.material.name != x.name {
                build.material = x.clone();
            }
        }
    });
    ui.end_row();
    core_changed
}

/// B(t) = L·i(t)/(N·Amin) over two periods (`scale` = mT per A).
fn flux_plot(ui: &mut egui::Ui, p: &ni::Point, fsw: f64, scale: f64, bsat: f64, t_c: f64, limit: f64) {
    let t = 1.0 / fsw;
    let (lo, hi) = if p.ccm { (p.inductor.min, p.inductor.max) } else { (0.0, p.inductor.max) };
    let mut pts = Vec::new();
    for k in 0..2 {
        let t0 = k as f64 * t;
        pts.extend([[t0, lo], [t0 + p.t_on, hi], [t0 + p.t_on + p.t_off, lo], [t0 + t, lo]]);
    }
    let pts: Vec<[f64; 2]> = pts.into_iter().map(|q| [q[0] * 1e6, q[1] * scale]).collect();
    plot_frame("ind-flux", egui::Id::unique("ind-flux-link"), 170.0, "t (µs)", "B (mT)").show(ui, |pl| {
        pl.line(Line::new("B", pts).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.hline(HLine::new(format!("Bsat at {t_c:.0} °C"), bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        pl.hline(HLine::new("B peak limit", limit * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
    });
}
