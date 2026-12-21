// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the LLC family (slice 9): the transformer on top (`opd_core::llc_transformer`: core and material, flux limit, turns N1 / N2, wires, the gap that gives Lm, losses,
//! temperature, the leakage), the separate resonant inductor below (what Lr needs beyond the leakage). Design note `design/llc_transformer.md`.

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::llc::{self, Secondary, Spec};
use opd_core::llc_transformer::{self as lx, Problem};
use opd_core::magnetics::{self as mag, Build, Insulation, Wire};

use crate::help::Help;
use crate::inductor_tab::{core_note, core_rows, search_candidates, search_label, ALL_FAMILIES_HELP, LITZ_HELP, MARGIN_HELP, SMALLEST_HELP, STRANDS_HELP};
use crate::{eng, number, plot_frame, winding_colour, App, Magnetics};

/// The LLC transformer and inductor builds the user owns: `build.primary` = N1, `build.secondaries` = [N2]; `res.primary` = the inductor's winding (0 turns: none fitted), no secondaries.
#[derive(Debug, Clone)]
pub struct LlcXfmr {
    pub family: String,
    pub build: Build,
    /// Turns, wires and gap track the suggestions; editing one switches this off.
    pub follow: bool,
    /// The B peak limit follows `lx::bpk_limit`; typing one switches it off.
    pub bpk_auto: bool,
    /// Core-loss budget for that limit, as a share of the output power.
    pub core_of_power: f64,
    /// Result of the last "Smallest core that fits" search (not saved).
    pub core_note: String,
    pub margin_pct: f64,
    pub all_families: bool,
    pub max_strands: u32,
    pub litz: bool,
    /// The leakage as measured or specified (a sectioned bobbin, which the estimate does not cover); `None`: the estimate.
    pub leak_measured: Option<f64>,
    /// A separate inductor makes up Lr beyond the leakage.
    pub res_on: bool,
    pub res_family: String,
    pub res: Build,
    pub res_follow: bool,
    pub res_bpk_auto: bool,
    pub res_core_of_power: f64,
    pub res_note: String,
}

/// A litz winding: at the LLC's frequency and currents a solid wire is rarely the answer.
fn litz_wire(strands: u32) -> Wire {
    let mut w = Wire::new(1, 0.1e-3, strands);
    w.insulation = Insulation::Litz;
    w.coat = Insulation::Litz.default_coat();
    w
}

impl LlcXfmr {
    /// Starts on the flyback transformer's core, material and insulation (the user picks a size to suit), with litz windings.
    pub fn new(m: &Magnetics) -> Self {
        let mut build = m.build.clone();
        build.primary = litz_wire(40);
        build.secondaries = vec![litz_wire(200)];
        build.split = false;
        build.gap = 0.0;
        build.min_gap = 0.0;
        let mut res = build.clone();
        res.secondaries.clear();
        res.creepage = 0.0;
        LlcXfmr {
            family: m.family.clone(),
            res_family: m.family.clone(),
            build,
            res,
            follow: true,
            bpk_auto: true,
            core_of_power: mag::CORE_LOSS_OF_POWER,
            core_note: String::new(),
            margin_pct: 0.0,
            all_families: false,
            max_strands: 1,
            litz: false,
            leak_measured: None,
            res_on: true,
            res_follow: true,
            res_bpk_auto: true,
            res_core_of_power: mag::CORE_LOSS_OF_POWER,
            res_note: String::new(),
        }
    }

    /// The smallest size of the current family whose suggested turns and wires pass every check at the tab 2 tank (Lr as designed: the inductor makes up what the leakage lacks), applied while following.
    pub(crate) fn smallest_core(&mut self, lib: &opd_core::library::Library, s: &Spec) {
        let cands = search_candidates(lib, &self.family, self.all_families);
        let (auto, share, measured) = (self.bpk_auto, self.core_of_power, self.leak_measured);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.build, &cands, s.fr(), margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = lx::bpk_limit(s, b, share).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            apply_suggestion(b, &lx::suggest(s, &shape_of(b), Some(s.lr)));
            (lx::leakage_used(s, b, measured) <= lx::LEAKAGE_LIMIT * s.lr && lx::check(s, b, None, Some(s.lr)).is_empty()).then(|| lx::worst_loss(s, b, None, Some(s.lr)))
        });
        self.core_note = core_note(found.as_ref(), cands.len(), search_label(&self.family, self.all_families));
        if let Some(f) = found {
            self.family = f.core.family.clone();
            (self.build.core, self.build.material) = (f.core, f.material);
            self.build.primary.strands = f.strands;
            if self.build.primary.insulation != f.insulation {
                (self.build.primary.insulation, self.build.primary.coat) = (f.insulation, f.insulation.default_coat());
            }
            self.follow = true;
        }
    }

    /// The smallest size of the inductor's family that passes for inductance `l` at the point `p`.
    pub(crate) fn smallest_res_core(&mut self, lib: &opd_core::library::Library, s: &Spec, l: f64, p: &llc::Point) {
        let cands = search_candidates(lib, &self.res_family, self.all_families);
        let (auto, share) = (self.res_bpk_auto, self.res_core_of_power);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.res, &cands, s.fr(), margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = lx::bpk_limit(s, b, share).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            apply_res_suggestion(b, &lx::res_suggest(l, p, &shape_of(b)));
            lx::res_check(b, l, p).is_empty().then(|| lx::res_evaluate(b, p).p_total)
        });
        self.res_note = core_note(found.as_ref(), cands.len(), search_label(&self.res_family, self.all_families));
        if let Some(f) = found {
            self.res_family = f.core.family.clone();
            (self.res.core, self.res.material) = (f.core, f.material);
            self.res.primary.strands = f.strands;
            if self.res.primary.insulation != f.insulation {
                (self.res.primary.insulation, self.res.primary.coat) = (f.insulation, f.insulation.default_coat());
            }
            self.res_follow = true;
        }
    }
}

/// `b` without its turns, diameters and gap.
fn shape_of(b: &Build) -> Build {
    let mut b = b.clone();
    b.gap = 0.0;
    for w in std::iter::once(&mut b.primary).chain(b.secondaries.iter_mut()) {
        (w.turns, w.d) = (0, 0.0);
    }
    b
}

fn apply_suggestion(b: &mut Build, g: &lx::Suggestion) {
    b.gap = g.gap.unwrap_or(0.0);
    (b.primary.turns, b.primary.d, b.primary.strands) = (g.n1, g.d[0], g.strands[0]);
    if let Some(w) = b.secondaries.get_mut(0) {
        (w.turns, w.d, w.strands) = (g.n2, g.d[1], g.strands[1]);
    }
}

fn apply_res_suggestion(b: &mut Build, g: &lx::ResSuggestion) {
    b.gap = g.gap.unwrap_or(0.0);
    (b.primary.turns, b.primary.d) = (g.turns, g.d);
}

fn names(s: Secondary) -> [&'static str; 2] {
    ["Primary N1", if s == Secondary::CenterTap { "Secondary N2 (each half)" } else { "Secondary N2" }]
}

fn core_problem_text(c: &mag::Problem, name: impl Fn(usize) -> String) -> String {
    match c {
        mag::Problem::NoLossFit => "The material has no loss data".into(),
        mag::Problem::FrequencyOutsideFit => "The operating frequency is outside the material's loss-fit range".into(),
        mag::Problem::WireTooWide { winding } => format!("{} wire wider than the winding breadth", name(*winding)),
        mag::Problem::WindowOverfull { height, hw } => format!("Window overfull: build {:.2} mm, {:.2} mm available", height * 1e3, hw * 1e3),
        mag::Problem::Saturation { vin, b_pk, bsat } => format!("Saturation at Vin {vin} V: B peak {:.0} mT > Bsat {:.0} mT: more turns", b_pk * 1e3, bsat * 1e3),
        mag::Problem::AboveBLimit { vin, b_pk, limit } => format!("B peak {:.0} mT above the limit {:.0} mT at Vin {vin} V: add turns or raise the limit", b_pk * 1e3, limit * 1e3),
        mag::Problem::TooHot { vin, rise } => format!("Too hot at Vin {vin} V: rise {rise:.0} K"),
        mag::Problem::NoThermalEquilibrium { vin } => format!("No thermal equilibrium at Vin {vin} V (runaway)"),
        mag::Problem::LpNotReachable { lp_max } => format!("Only {} reachable on this core with these turns: more turns or a larger core", eng(*lp_max, "H")),
        _ => String::new(),
    }
}

fn problem_text(p: &Problem, nm: &[&str; 2]) -> String {
    match p {
        Problem::Windings => "The transformer does not have a primary and a secondary".into(),
        Problem::CannotDeliver { vin } => format!("As built, the tank cannot deliver the full load at Vin {vin} V: its peak gain is too low"),
        Problem::FrequencyOutsideFit { vin, fs } => format!("The operating frequency {} at Vin {vin} V is outside the material's loss-fit range", eng(*fs, "Hz")),
        Problem::WireAtScanLimit { winding } => format!("{} solid wire is at the 3 mm end of the suggestion's scan: one thicker wire is no answer at this frequency (skin and proximity), raise the strands or use litz", nm.get(*winding).copied().unwrap_or("Winding")),
        Problem::RatioOff { built, target } => format!("The whole-turns ratio {built:.2} is more than {:.0} % from tab 2's {target:.2}: the operating frequencies move: more turns or another core", lx::RATIO_LIMIT * 100.0),
        Problem::LmOff { built, target } => format!("Lm as built is {} against {} on tab 2: this core and these turns cannot reach it, or the gap was changed: more turns, a larger core or the suggested gap", eng(*built, "H"), eng(*target, "H")),
        Problem::LeakageAboveLr { leak, lr } => format!("The leakage {} is above Lr {} of tab 2: wind for less leakage (split primary, fewer layers) or raise Lr on tab 2", eng(*leak, "H"), eng(*lr, "H")),
        Problem::ResonanceOff { built, target } => format!("The tank as built resonates at {} against {} on tab 2: Lr is the leakage plus the separate inductor below, and they do not reach tab 2's Lr", eng(*built, "Hz"), eng(*target, "Hz")),
        Problem::Core(c) => format!("Transformer: {}", core_problem_text(c, |k| nm.get(k).copied().unwrap_or("Winding").to_string())),
    }
}

impl App {
    /// The transformer applies: requirements complete and a usable tab 2 design.
    pub(crate) fn llc_xf_ready(&self) -> bool {
        self.requirements_ok() && self.llc.n > 0.0 && self.llc.lr > 0.0 && self.llc.cr > 0.0 && self.llc.lm > 0.0
    }

    /// The transformer of tab 3 (when ready and it has its windings).
    pub(crate) fn llc_transformer(&self) -> Option<&LlcXfmr> {
        self.llc_xf.as_ref().filter(|x| self.llc_xf_ready() && x.build.secondaries.len() == 1)
    }

    /// The stage as built: n, Lm and Lr from the transformer and the inductor (tab 3), Cr from its parts (tab 5); tab 2's design while there are none.
    pub(crate) fn llc_built(&self) -> Spec {
        let s = self.llc_spec();
        let mut a = match self.llc_transformer() {
            Some(x) => lx::as_built(&s, &x.build, x.res_on.then_some(&x.res), x.leak_measured),
            None => s,
        };
        // The capacitance entered on tab 5 is the tank's Cr.
        if let Some(c) = self.llc_caps.as_ref().map(|c| c.cr.capacitance()).filter(|c| *c > 0.0) {
            a.cr = c;
        }
        a
    }

    /// The inductance the separate inductor must add on the tab 2 tank (H).
    pub(crate) fn llc_ext_needed(&self) -> f64 {
        let s = self.llc_spec();
        self.llc_transformer().map_or(0.0, |x| lx::ext_needed(s.lr, lx::leakage_used(&s, &x.build, x.leak_measured)))
    }

    /// Follow the suggestions (called every frame for the LLC family).
    pub(crate) fn sync_llc_xf(&mut self) {
        if !self.llc_xf_ready() {
            return;
        }
        let s = self.llc_spec();
        // The resonant inductor's turns are set for the current of the stage that carries the fed-back losses, which its checks use
        // (finding 49, 2026-11-22: sized on the ideal stage it was 1 mT over the limit on the full bridge's default).
        let fed = self.llc_fed();
        let Some(x) = self.llc_xf.as_mut() else { return };
        x.build.secondaries.truncate(1);
        if x.build.secondaries.is_empty() {
            x.build.secondaries.push(litz_wire(200));
        }
        x.res.secondaries.clear();
        if x.bpk_auto {
            x.build.bpk_max = lx::bpk_limit(&s, &x.build, x.core_of_power).value();
        }
        if x.res_bpk_auto {
            x.res.bpk_max = lx::bpk_limit(&s, &x.res, x.res_core_of_power).value();
        }
        let m = x.leak_measured;
        if x.follow {
            let shape = shape_of(&x.build);
            let key = crate::memo::fingerprint(&(&s, &shape, m));
            let g = self.memo.get("llc_xf_suggest", key, || lx::suggest(&s, &shape, m));
            apply_suggestion(&mut x.build, &g);
        }
        if x.res_on && x.res_follow {
            let shape = shape_of(&x.res);
            let needed = lx::ext_needed(s.lr, lx::leakage_used(&s, &x.build, m));
            let key = crate::memo::fingerprint(&(&s, &fed, &shape, needed));
            let g = self.memo.get("llc_res_suggest", key, || lx::res_suggest(needed, &lx::res_point(&fed), &shape));
            apply_res_suggestion(&mut x.res, &g);
        }
    }

    /// Problems of the transformer at Vin min and max, full load.
    pub(crate) fn llc_xf_problems(&self) -> Vec<String> {
        let Some(x) = self.llc_transformer() else { return Vec::new() };
        let s = self.llc_spec_fed();
        let nm = names(s.secondary);
        let res = x.res_on.then_some(&x.res);
        let key = crate::memo::fingerprint(&(&s, &x.build, res, x.leak_measured));
        self.memo.get("llc_xf_problems", key, || lx::check(&s, &x.build, res, x.leak_measured).iter().map(|p| problem_text(p, &nm)).collect())
    }

    /// Problems of the separate inductor, at the worst point of the stage as built.
    pub(crate) fn llc_res_problems(&self) -> Vec<String> {
        let Some(x) = self.llc_transformer().filter(|x| x.res_on) else { return Vec::new() };
        let a = self.llc_fed();
        let needed = self.llc_ext_needed();
        let key = crate::memo::fingerprint(&(&a, &x.res, needed));
        self.memo.get("llc_res_problems", key, || {
            let p = lx::res_point(&a);
            lx::res_check(&x.res, needed, &p).iter().map(|c| format!("Resonant inductor: {}", core_problem_text(c, |_| "Its".to_string()))).collect()
        })
    }

    /// Everything tab 3 reports for the LLC family.
    pub(crate) fn llc_magnetics_problems(&self) -> Vec<String> {
        let mut v = self.llc_xf_problems();
        v.extend(self.llc_res_problems());
        v
    }

    pub(crate) fn llc_magnetics_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: transformer and resonant inductor", self.topology.name()));
        if !self.llc_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        if self.mag.is_err() || self.llc_xf.is_none() {
            ui.colored_label(egui::Color32::RED, "No core library: the transformer needs cores and materials.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        ui.heading("Transformer");
        self.llc_xf_section(ui);
        let problems = self.llc_xf_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ Transformer: no problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
        ui.separator();
        ui.heading("Series inductance Lr");
        self.llc_res_section(ui);
        for t in self.llc_res_problems() {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    fn llc_xf_section(&mut self, ui: &mut egui::Ui) {
        let s = self.llc_spec();
        let a = self.llc_fed();
        let (vin, load) = (self.vin, self.load);
        let nm = names(s.secondary);
        let p = self.llc_point();
        let (Ok(mg), Some(x)) = (&self.mag, &mut self.llc_xf) else { return };
        let lib = &mg.lib;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("lx-core").num_columns(2).striped(true).show(ui, |ui| {
                core_rows(ui, lib, &mut x.family, &mut x.build, "lx");
                let lim = lx::bpk_limit(&s, &x.build, x.core_of_power);
                let b = &mut x.build;
                number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
                let why = limit_help(&lim, x.core_of_power, "The flux swings both ways around zero with the magnetising current; it is largest at the lowest operating frequency.");
                ui.label("Core loss budget").help(&why);
                ui.horizontal(|ui| {
                    let mut pct = x.core_of_power * 100.0;
                    if ui.add(crate::typed(&mut pct).suffix(" % of output").range(0.1..=100.0)).help(&why).changed() {
                        x.core_of_power = pct / 100.0;
                    }
                    ui.weak(format!("= {}", eng(lim.budget, "W"))).help(&why);
                });
                ui.end_row();
                ui.label("B peak limit (turns)").help(&why);
                ui.horizontal(|ui| {
                    let mut mt = x.build.bpk_max * 1e3;
                    if ui.add(crate::typed(&mut mt).suffix(" mT").range(10.0..=1000.0)).help(&why).changed() {
                        x.build.bpk_max = mt * 1e-3;
                        x.bpk_auto = false;
                    }
                    if x.bpk_auto {
                        let by = if lim.by_loss() { "core loss" } else { "saturation" };
                        ui.weak(format!("suggested (by {by})")).help(&why);
                    } else if ui.small_button("Suggest").help(&why).clicked() {
                        x.bpk_auto = true;
                        x.build.bpk_max = lim.value();
                    }
                });
                ui.end_row();
                let b = &mut x.build;
                crate::number_hint(ui, "Creepage margins", &mut b.creepage, 1e3, "mm",
                    "Breadth lost to margin tape at both ends of the winding (total): the primary-secondary isolation with enamelled wire. 0 with triple-insulated wire.");
                crate::number_hint(ui, "Insulation per layer", &mut b.insulation, 1e3, "mm", "Tape after every winding section (m), counted in the build height.");
                ui.label("Split primary").help("Half the primary, the secondary, the other half: lower AC resistance and about a quarter of the leakage");
                ui.checkbox(&mut b.split, "½ P, S, ½ P").help("Half the primary, the secondary, the other half: lower AC resistance and about a quarter of the leakage");
                ui.end_row();
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.checkbox(&mut x.follow, "Follow suggestions").help("Turns, wires and gap track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    x.follow = true;
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Smallest core that fits").help(SMALLEST_HELP).clicked() {
                    x.smallest_core(lib, &s);
                }
                ui.checkbox(&mut x.all_families, "all families").on_hover_text(ALL_FAMILIES_HELP);
                ui.add(crate::typed(&mut x.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
                ui.add(crate::typed(&mut x.max_strands).range(1..=12).prefix("strands up to ")).on_hover_text(STRANDS_HELP);
                ui.checkbox(&mut x.litz, "litz").on_hover_text(LITZ_HELP);
                if !x.core_note.is_empty() {
                    crate::inductor_tab::show_note(ui, &x.core_note);
                }
            });
            let g = lx::suggest(&s, &shape_of(&x.build), x.leak_measured);
            let mut edited = false;
            egui::Grid::new("lx-winding").num_columns(3).striped(true).show(ui, |ui| {
                for h in ["", "Suggested", "Used"] {
                    ui.strong(h);
                }
                ui.end_row();
                let sugg_turns = [g.n1, g.n2];
                let b = &mut x.build;
                for k in 0..2 {
                    let w = if k == 0 { &mut b.primary } else { &mut b.secondaries[0] };
                    ui.strong(nm[k]);
                    ui.monospace(format!("{} turns", sugg_turns[k]));
                    edited |= ui.add(crate::typed(&mut w.turns).range(1..=10_000).suffix(" turns")).changed();
                    ui.end_row();
                    edited |= wire_rows(ui, w, g.d[k], ("lx-insulation", k));
                }
                ui.label("Airgap (centre leg)").help("Sets the primary inductance to Lm plus the leakage. An LLC transformer needs the magnetising current for its zero-voltage switching, so it is nearly always gapped. The fringing field around a large gap adds copper loss the model does not include: keep the winding clear of it or split the gap.");
                ui.monospace(g.gap.map_or("not reachable".to_string(), |g| format!("{:.3} mm", g * 1e3)));
                let mut mm = b.gap * 1e3;
                if ui.add(crate::typed(&mut mm).fixed_decimals(3).suffix(" mm").range(0.0..=5.0)).changed() {
                    b.gap = mm * 1e-3;
                    edited = true;
                }
                ui.end_row();
            });
            if edited {
                x.follow = false;
            }
            ui.small(format!(
                "N1 from the peak flux ≤ limit at the largest flux linkage Lm·I_m,pk ({:.1} µV·s, at the lowest frequency of Vin min or max, full load); N2 = N1/n rounded, the turns raised (up to 1.5×) until the ratio is within {:.0} % of tab 2's; wires: lowest loss that fits the window at the corner with the largest primary RMS current.{}",
                g.linkage * 1e6,
                lx::RATIO_TOLERANCE * 100.0,
                if s.secondary == Secondary::CenterTap { " The secondary's two halves are wound as a pair: the wire and loss numbers are per half for the current, the layers and height count both." } else { "" }
            ));

            // Results at the operating point, as built.
            let b = &x.build;
            if b.secondaries.len() != 1 {
                return;
            }
            let r = lx::evaluate(b, &a, &p);
            let ui = &mut cols[1];
            ui.strong(format!("At Vin {} V, {:.0} % load (as built)", vin, load * 100.0));
            egui::Grid::new("lx-res").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |t: &str, v: String| {
                    ui.label(t);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                        None => ui.monospace(v),
                    };
                    ui.end_row();
                };
                row("Turns ratio n as built (tab 2)", format!("{:.3} ({:.3})", a.n, s.n));
                row("Lm as built (tab 2)", format!("{} ({})", eng(a.lm, "H"), eng(s.lm, "H")));
                row("Lr as built (tab 2)", format!("{} ({})", eng(a.lr, "H"), eng(s.lr, "H")));
                row("Resonance as built (tab 2)", format!("{} ({})", eng(a.fr(), "Hz"), eng(s.fr(), "Hz")));
                row("Operating frequency", eng(p.fs, "Hz"));
                row("Magnetising current, peak", eng(p.im.max.abs().max(p.im.min.abs()), "A"));
                row("Flux linkage Lm·I_m,pk", format!("{:.2} µV·s", r.linkage * 1e6));
                row("Flux swing ΔB (in Ae)", format!("{:.0} mT", r.delta_b * 1e3));
                flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                for (k, w) in r.windings.iter().enumerate() {
                    row(&format!("{}: copper loss", nm[k]), eng(w.loss, "W"));
                    row("  Rdc / FR / Rac", format!("{} / {:.2} / {}", eng(w.rdc, "Ω"), w.fr, eng(w.rac, "Ω")));
                    row("  I avg / I rms", format!("{} / {}", eng(w.i_avg, "A"), eng(w.i_rms, "A")));
                    row("  Layers", w.layers.map_or("wire too wide".into(), |n| n.to_string()));
                }
                row("Total loss", eng(r.p_total, "W"));
                row("Thermal resistance", format!("{:.1} K/W", r.rth));
                if r.converged {
                    flag.set(crate::derating_ui::limit_line(r.t - b.ambient, b.rise_max).1);
                }
                row("Temperature", if r.converged { format!("{:.0} °C (rise {:.0} K)", r.t, r.t - b.ambient) } else { "runaway".into() });
                row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3));
            });
            ui.add_space(6.0);
            ui.strong("Flux density in Amin, two periods");
            let tr = llc::trace(&a, &p, 100);
            let k = a.lm / (b.primary.turns.max(1) as f64 * b.core.amin) * 1e3;
            let pts: Vec<[f64; 2]> = tr.t.iter().zip(&tr.im).map(|(t, i)| [t * 1e6, i * k]).collect();
            plot_frame("lx-flux", egui::Id::unique("lx-flux-link"), 170.0, "t (µs)", "B (mT)").show(ui, |pl| {
                pl.line(Line::new("B", pts).color(winding_colour(0)).width(2.0).allow_band(false));
                pl.hline(HLine::new(format!("Bsat at {:.0} °C", r.t), r.bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
                pl.hline(HLine::new("B peak limit", b.bpk_max * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            });
        });
    }

    fn llc_res_section(&mut self, ui: &mut egui::Ui) {
        let s = self.llc_spec();
        let a = self.llc_fed();
        let needed = self.llc_ext_needed();
        let est = self.llc_transformer().and_then(|x| lx::leakage(&s, &x.build));
        let worst = lx::res_point(&a);
        let (Ok(mg), Some(x)) = (&self.mag, &mut self.llc_xf) else { return };
        let lib = &mg.lib;
        let used = lx::leakage_used(&s, &x.build, x.leak_measured);
        ui.small("Lr is the transformer's leakage plus a separate inductor. Concentric windings have little leakage, so most designs add the inductor; a sectioned bobbin (primary and secondary side by side) makes the leakage itself the Lr: enter its measured value and turn the inductor off.");
        egui::Grid::new("lx-lr").num_columns(2).striped(true).show(ui, |ui| {
            ui.label("Lr of tab 2");
            ui.monospace(eng(s.lr, "H"));
            ui.end_row();
            ui.label("Leakage estimate (concentric windings)").help("From the winding build: the field energy between primary and secondary. Layer-wound, uniform along the breadth; it does not cover a sectioned bobbin.");
            ui.monospace(est.map_or("wire too wide".into(), |l| eng(l, "H")));
            ui.end_row();
            ui.label("Measured leakage").help("Measured with the secondary shorted, or the bobbin maker's figure; takes the estimate's place.");
            ui.horizontal(|ui| {
                let mut on = x.leak_measured.is_some();
                if ui.checkbox(&mut on, "").changed() {
                    x.leak_measured = on.then_some(used.max(1e-6));
                }
                if let Some(l) = x.leak_measured.as_mut() {
                    let mut uh = *l * 1e6;
                    if ui.add(crate::typed(&mut uh).suffix(" µH").range(0.001..=1e6).max_decimals(3)).changed() {
                        *l = uh * 1e-6;
                    }
                }
            });
            ui.end_row();
            ui.label("Separate inductor to add");
            ui.monospace(if needed > 0.0 { eng(needed, "H") } else { "none: the leakage is Lr".into() });
            ui.end_row();
            ui.label("Separate inductor").help("Off: Lr as built is the leakage alone. The check above reports it when the resonance moves.");
            ui.checkbox(&mut x.res_on, "fitted");
            ui.end_row();
        });
        if !x.res_on {
            return;
        }
        if needed <= 0.0 && x.res.primary.turns == 0 {
            return;
        }
        ui.add_space(4.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("lr-core").num_columns(2).striped(true).show(ui, |ui| {
                core_rows(ui, lib, &mut x.res_family, &mut x.res, "lr");
                let lim = lx::bpk_limit(&s, &x.res, x.res_core_of_power);
                number(ui, "Ambient", &mut x.res.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut x.res.rise_max, 1.0, "K");
                let why = limit_help(&lim, x.res_core_of_power, "The flux swings both ways around zero with the resonant current.");
                ui.label("B peak limit (turns)").help(&why);
                ui.horizontal(|ui| {
                    let mut mt = x.res.bpk_max * 1e3;
                    if ui.add(crate::typed(&mut mt).suffix(" mT").range(10.0..=1000.0)).help(&why).changed() {
                        x.res.bpk_max = mt * 1e-3;
                        x.res_bpk_auto = false;
                    }
                    if x.res_bpk_auto {
                        let by = if lim.by_loss() { "core loss" } else { "saturation" };
                        ui.weak(format!("suggested (by {by})")).help(&why);
                    } else if ui.small_button("Suggest").help(&why).clicked() {
                        x.res_bpk_auto = true;
                        x.res.bpk_max = lim.value();
                    }
                });
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut x.res_follow, "Follow suggestions").help("Turns, wire and gap track the suggestions; editing one switches this off");
                if ui.button("Smallest core that fits").help(SMALLEST_HELP).clicked() {
                    x.smallest_res_core(lib, &s, needed, &worst);
                }
                if !x.res_note.is_empty() {
                    ui.weak(&x.res_note);
                }
            });
            let g = lx::res_suggest(needed, &worst, &shape_of(&x.res));
            let mut edited = false;
            egui::Grid::new("lr-winding").num_columns(3).striped(true).show(ui, |ui| {
                for h in ["", "Suggested", "Used"] {
                    ui.strong(h);
                }
                ui.end_row();
                ui.strong("Winding");
                ui.monospace(format!("{} turns", g.turns));
                edited |= ui.add(crate::typed(&mut x.res.primary.turns).range(0..=10_000).suffix(" turns")).changed();
                ui.end_row();
                edited |= wire_rows(ui, &mut x.res.primary, g.d, ("lr-insulation", 0));
                ui.label("Airgap (centre leg)");
                ui.monospace(g.gap.map_or("not reachable".to_string(), |g| format!("{:.3} mm", g * 1e3)));
                let mut mm = x.res.gap * 1e3;
                if ui.add(crate::typed(&mut mm).fixed_decimals(3).suffix(" mm").range(0.0..=5.0)).changed() {
                    x.res.gap = mm * 1e-3;
                    edited = true;
                }
                ui.end_row();
            });
            if edited {
                x.res_follow = false;
            }
            if x.res.primary.turns == 0 {
                return;
            }
            let r = lx::res_evaluate(&x.res, &worst);
            let ui = &mut cols[1];
            ui.strong(format!("At the largest resonant current (Vin {} V, full load)", worst.vin));
            egui::Grid::new("lr-res").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |t: &str, v: String| {
                    ui.label(t);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("Inductance as built / to add", format!("{} / {}", eng(r.l, "H"), eng(needed, "H")));
                row("Current rms / peak", format!("{} / {}", eng(worst.ir.rms, "A"), eng(worst.ir.max.abs().max(worst.ir.min.abs()), "A")));
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                row("Copper loss", eng(r.winding.loss, "W"));
                row("  Rdc / FR / Rac", format!("{} / {:.2} / {}", eng(r.winding.rdc, "Ω"), r.winding.fr, eng(r.winding.rac, "Ω")));
                row("  Layers", r.winding.layers.map_or("wire too wide".into(), |n| n.to_string()));
                row("Total loss", eng(r.p_total, "W"));
                row("Temperature", if r.converged { format!("{:.0} °C (rise {:.0} K)", r.t, r.t - x.res.ambient) } else { "runaway".into() });
                row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, x.res.core.hw * 1e3));
            });
        });
    }
}

/// The hover text of a peak-flux limit.
fn limit_help(lim: &mag::BpkLimit, share: f64, tail: &str) -> String {
    format!(
        "Sets the turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed rise) and core loss ({}: the peak flux whose swing gives a core loss of {} at the resonance, ambient + allowed rise; the budget is the lower of {:.0} % of the output power and {:.0} % of the allowed loss rise / Rth, here the {}). {tail}",
        lim.saturation * 1e3,
        lim.loss.map_or("no loss fit".to_string(), |b| format!("{:.0} mT", b * 1e3)),
        eng(lim.budget, "W"),
        share * 100.0,
        mag::CORE_LOSS_SHARE * 100.0,
        if lim.by_power { "output power share" } else { "thermal share" }
    )
}

/// The rows of one wire: diameter, strands, insulation. True when edited.
fn wire_rows(ui: &mut egui::Ui, w: &mut Wire, d_sugg: f64, salt: (&str, usize)) -> bool {
    let mut edited = false;
    ui.label("  Ø bare");
    ui.monospace(format!("{:.2} mm", d_sugg * 1e3));
    let mut mm = w.d * 1e3;
    if ui.add(crate::typed(&mut mm).fixed_decimals(2).suffix(" mm").range(0.02..=5.0)).changed() {
        w.d = mm * 1e-3;
        edited = true;
    }
    ui.end_row();
    ui.label("  Strands");
    ui.label("");
    edited |= ui.add(crate::typed(&mut w.strands).range(1..=2000)).changed();
    ui.end_row();
    ui.label("  Wire");
    egui::ComboBox::from_id_salt(salt).selected_text(w.insulation.name()).width(170.0).show_ui(ui, |ui| {
        for i in mag::Insulation::ALL {
            if ui.selectable_label(w.insulation == i, i.name()).clicked() && w.insulation != i {
                w.insulation = i;
                w.coat = i.default_coat();
            }
        }
    });
    ui.monospace(format!("outer Ø {:.3} mm", w.outer() * 1e3));
    ui.end_row();
    edited
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::{App, Status, Tab};
    use opd_core::llc_transformer as lx;
    use opd_core::topology::Topology;

    /// A 360-420 V → 24 V / 12.5 A, 200 kHz design on the size `size`, when the core library is there.
    pub(crate) fn app(t: Topology, size: &str) -> Option<App> {
        let dir = crate::data_dir()?;
        let mut app = crate::stage_llc_tab::tests::design(t);
        let mut with = App::new(Some(dir));
        with.topology = t;
        with.spec = app.spec.clone();
        with.llc = app.llc.clone();
        app = with;
        let Ok(m) = &app.mag else { return None };
        let core = m.lib.cores.iter().find(|c| c.size.starts_with(size) && !m.lib.materials_for(c).is_empty()).cloned()?;
        let material = m.lib.materials_for(&core).iter().find(|x| x.fit_covers(250e3)).copied().cloned()?;
        let x = app.llc_xf.as_mut()?;
        x.family = core.family.clone();
        x.res_family = core.family.clone();
        x.build.core = core.clone();
        x.build.material = material.clone();
        x.res.core = core;
        x.res.material = material;
        for _ in 0..3 {
            app.sync_llc();
            app.sync_llc_xf();
        }
        Some(app)
    }

    /// Both bridges (half on an ETD39, full on an ETD44): the transformer and inductor follow their suggestions, the as-built tank is tab 2's within the limits and has no flux, window or heat problems; the
    /// measured leakage replaces the inductor; the builds survive a save and open.
    #[test]
    fn llc_tab_3() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            // The full bridge runs 0.1 K over its 40 K rise on an ETD39 with the starting litz, so it gets the next size.
            let size = if t == Topology::LlcFullBridge { "ETD44" } else { "ETD39" };
            let Some(mut app) = app(t, size) else { return };
            let s = app.llc_spec();
            let a = app.llc_built();
            assert!((a.n / s.n - 1.0).abs() <= lx::RATIO_LIMIT, "{t:?}: n {} vs {}", a.n, s.n);
            assert!((a.lm / s.lm - 1.0).abs() < 1e-3, "{t:?}: Lm {} vs {}", a.lm, s.lm);
            assert!((a.lr / s.lr - 1.0).abs() < 1e-3, "{t:?}: Lr {} vs {}", a.lr, s.lr);
            let problems = app.llc_magnetics_problems();
            assert!(problems.is_empty(), "{t:?}: {problems:?}");
            assert_eq!(app.status(Tab::Magnetics), Status::Done, "{t:?}");
            assert!(app.llc_problems().is_empty(), "{t:?}: {:?}", app.llc_problems());

            // A sectioned bobbin: its measured leakage is the whole Lr, no inductor needed.
            {
                let x = app.llc_xf.as_mut().unwrap();
                x.leak_measured = Some(s.lr);
            }
            app.sync_llc_xf();
            assert_eq!(app.llc_ext_needed(), 0.0, "{t:?}");
            assert_eq!(app.llc_xf.as_ref().unwrap().res.primary.turns, 0, "{t:?}");
            assert!((app.llc_built().lr / s.lr - 1.0).abs() < 1e-9, "{t:?}");
            assert!(app.llc_res_problems().is_empty(), "{t:?}");
            // More leakage than Lr is reported.
            app.llc_xf.as_mut().unwrap().leak_measured = Some(2.0 * s.lr);
            assert!(app.llc_xf_problems().iter().any(|p| p.contains("above Lr")), "{t:?}");
            app.llc_xf.as_mut().unwrap().leak_measured = None;
            app.sync_llc_xf();

            // Save and open.
            let saved = app.to_project();
            let mut other = App::new(crate::data_dir());
            let notes = other.apply_project(saved);
            assert!(notes.is_empty(), "{notes:?}");
            let (x, y) = (app.llc_xf.as_ref().unwrap(), other.llc_xf.as_ref().unwrap());
            assert_eq!((&y.build, y.follow, y.leak_measured, y.res_on), (&x.build, x.follow, x.leak_measured, x.res_on), "{t:?}");
            assert_eq!((&y.res, y.res_follow), (&x.res, x.res_follow), "{t:?}");
        }
    }

    /// Without the inductor the resonance moves up and the check says so.
    #[test]
    fn no_inductor_moves_the_resonance() {
        let Some(mut app) = app(Topology::LlcHalfBridge, "ETD39") else { return };
        app.llc_xf.as_mut().unwrap().res_on = false;
        assert!(app.llc_built().fr() > 1.05 * app.llc_spec().fr());
        assert!(app.llc_xf_problems().iter().any(|p| p.contains("resonates at")), "{:?}", app.llc_xf_problems());
    }

    /// Tab 3 draws without a panic (headless, with the user's library; skipped without it), for both bridges and both rectifiers, with and without the inductor.
    #[test]
    fn tab_3_draws() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in opd_core::llc::Secondary::ALL {
                for on in [true, false] {
                    let Some(mut app) = app(t, "ETD39") else { return };
                    app.llc.secondary = sec;
                    app.llc_xf.as_mut().unwrap().res_on = on;
                    let ctx = eframe::egui::Context::default();
                    for _ in 0..2 {
                        let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
                            app.sync_llc();
                            app.sync_llc_xf();
                            eframe::egui::CentralPanel::default().show(ui, |ui| app.llc_magnetics_tab(ui));
                        });
                        out.textures_delta.clear();
                    }
                }
            }
        }
    }
}
