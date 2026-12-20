// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the bridge family (slice 5, step 3): the transformer on top (`opd_core::bridge_transformer`: core and material,
//! flux limit, turns N1 / N2, wires, losses, temperature, Lm from the core and the DC bias flux of a pulse mismatch), the
//! output inductor below (the buck family's three choices at the secondary side: `inductor_tab::inductor_body`; the current
//! doubler has two identical inductors). Design note `design/bridge_transformer.md`.

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::bridge::{self as br, Secondary, Variant};
use opd_core::bridge_transformer::{self as bx, Problem};
use opd_core::magnetics::{self as mag, Build, Wire};

use crate::help::Help;
use crate::inductor_tab::{core_note, core_rows, search_candidates, search_label, ALL_FAMILIES_HELP, LITZ_HELP, MARGIN_HELP, SMALLEST_HELP, STRANDS_HELP};
use crate::{eng, number, plot_frame, winding_colour, App, Magnetics};

/// The bridge transformer build the user owns: `primary` = N1 (one half for the push-pull), `secondaries` = [N2].
#[derive(Debug, Clone)]
pub struct BridgeXfmr {
    pub family: String,
    pub build: Build,
    /// Turns, wires and gap track the suggestions; editing one switches this off.
    pub follow: bool,
    /// The B peak limit follows `bx::bpk_limit`; typing one switches it off.
    pub bpk_auto: bool,
    /// Core-loss budget for that limit, as a share of the output power.
    pub core_of_power: f64,
    /// Result of the last "Smallest core that fits" search (not saved).
    pub core_note: String,
    pub margin_pct: f64,
    pub all_families: bool,
    pub max_strands: u32,
    pub litz: bool,
}

impl BridgeXfmr {
    /// Starts on the flyback transformer's core, material and insulation (the user picks a size to suit).
    pub fn new(m: &Magnetics) -> Self {
        let mut build = m.build.clone();
        build.primary = Wire::new(1, 0.5e-3, 1);
        build.secondaries = vec![Wire::new(1, 0.5e-3, 1)];
        build.split = false;
        build.gap = 0.0;
        build.min_gap = 0.0;
        BridgeXfmr { family: m.family.clone(), build, follow: true, bpk_auto: true, core_of_power: mag::CORE_LOSS_OF_POWER, core_note: String::new(), margin_pct: 0.0, all_families: false, max_strands: 1, litz: false }
    }

    fn shape(&self) -> Build {
        shape_of(&self.build)
    }

    /// The smallest size of the current family whose suggested turns and wires pass every check (material kept when the
    /// size offers it), applied while following; the outcome goes to `core_note`.
    pub(crate) fn smallest_core(&mut self, lib: &opd_core::library::Library, s: &br::Spec, fed: &br::Spec, l: f64, dmax: f64) {
        let cands = search_candidates(lib, &self.family, self.all_families);
        // The size search judges the flux of balanced pulses: the DC bias of a mismatch is removed by a gap, a blocking
        // capacitor or current-mode control, not by a bigger core.
        let balanced = br::Spec { vs_mismatch: 0.0, ..fed.clone() };
        let (auto, share) = (self.bpk_auto, self.core_of_power);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.build, &cands, s.fsw, margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = bx::bpk_limit(s, b, share).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            // The turns for the flux of the stage that carries the fed-back losses, not only of the ideal one.
            apply_suggestion(b, &bx::suggest_fed(s, &balanced, l, &shape_of(b), dmax));
            // The phase-shifted bridge needs the magnetising current of tab 2's Lm for the lagging leg: gap each candidate to it,
            // as the follow step does (without it every size was judged ungapped and none passed: found 2026-11-21).
            if s.variant == Variant::PhaseShifted {
                if let Some(gap) = mag::gap_for(&b.core, b.material.mu_i, b.primary.turns, s.lm) {
                    b.gap = gap.min(5e-3);
                }
            }
            bx::check(&balanced, l, b, dmax).is_empty().then(|| bx::worst_loss(&balanced, l, b))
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

fn apply_suggestion(b: &mut Build, g: &bx::Suggestion) {
    b.gap = 0.0;
    (b.primary.turns, b.primary.d, b.primary.strands) = (g.n1, g.d[0], g.strands[0]);
    if let Some(w) = b.secondaries.get_mut(0) {
        (w.turns, w.d, w.strands) = (g.n2, g.d[1], g.strands[1]);
    }
}

fn names(v: Variant, s: Secondary) -> [String; 2] {
    [
        if v == Variant::PushPull { "Primary N1 (each half)".into() } else { "Primary N1".into() },
        if s == Secondary::CenterTap { "Secondary N2 (each half)".into() } else { "Secondary N2".into() },
    ]
}

fn problem_text(p: &Problem, nm: &[String; 2]) -> String {
    match p {
        Problem::Windings => "The transformer does not have a primary and a secondary".into(),
        Problem::CannotReach { vin } => format!("As built, the secondary cannot reach the output with a pulse under half a period at Vin {vin} V: fewer primary or more secondary turns"),
        Problem::DeadTime { vin, margin } => format!("As built, the pulse leaves less than the dead time at Vin {vin} V (short by {}): more secondary turns", eng(-margin, "s")),
        Problem::DutyAboveMax { vin, duty, max } => format!("As built, the duty at Vin {vin} V is {:.1} %, above the tab 1 max {:.0} % (more secondary turns)", duty * 100.0, max * 100.0),
        Problem::MagnetisingTooLarge { vin } => format!("As built, the magnetising current is too large for the load current at Vin {vin} V (a gap-free core with these turns has too much Lm current: fewer turns or a smaller core)"),
        Problem::WireAtScanLimit { winding } => format!("{} solid wire is at the 3 mm end of the suggestion's scan: one thicker wire is no answer at this frequency (skin and proximity), raise the strands or use litz", nm.get(*winding).map_or("Winding", |s| s.as_str())),
        Problem::Core(c) => match c {
            mag::Problem::NoLossFit => "The material has no loss data".into(),
            mag::Problem::FrequencyOutsideFit => "The switching frequency is outside the material's loss-fit range".into(),
            mag::Problem::WireTooWide { winding } => format!("{} wire wider than the winding breadth", nm.get(*winding).map_or("Winding", |s| s.as_str())),
            mag::Problem::WindowOverfull { height, hw } => format!("Window overfull: build {:.2} mm, {:.2} mm available", height * 1e3, hw * 1e3),
            mag::Problem::Saturation { vin, b_pk, bsat } => format!("Saturation at Vin {vin} V: B peak {:.0} mT > Bsat {:.0} mT (with the DC bias of the pulse mismatch: a gap, a blocking capacitor or current-mode control)", b_pk * 1e3, bsat * 1e3),
            mag::Problem::AboveBLimit { vin, b_pk, limit } => format!("B peak {:.0} mT above the limit {:.0} mT at Vin {vin} V: add primary turns, raise the limit or remove the DC bias", b_pk * 1e3, limit * 1e3),
            mag::Problem::TooHot { vin, rise } => format!("Transformer too hot at Vin {vin} V: rise {rise:.0} K"),
            mag::Problem::NoThermalEquilibrium { vin } => format!("Transformer: no thermal equilibrium at Vin {vin} V (runaway)"),
            _ => String::new(),
        },
    }
}

impl App {
    /// The transformer applies: requirements complete and a usable tab 2 design.
    pub(crate) fn bridge_xf_ready(&self) -> bool {
        self.requirements_ok() && self.bridge.n > 0.0 && self.bridge.l > 0.0 && self.bridge.lm > 0.0
    }

    /// The transformer of tab 3 (when ready and it has its windings).
    pub(crate) fn bridge_transformer(&self) -> Option<&Build> {
        self.bridge_xf.as_ref().filter(|x| self.bridge_xf_ready() && x.build.secondaries.len() == 1).map(|x| &x.build)
    }

    /// The stage as built (tab 3): n = N1/N2 and Lm from the transformer; tab 2's design while there is none.
    pub(crate) fn bridge_built(&self) -> br::Spec {
        let s = self.bridge_spec();
        let mut s = match self.bridge_transformer() {
            Some(b) => bx::as_built(&s, b),
            None => s,
        };
        // The capacitance entered on tab 5 is the stage's (B12): the half bridge's split capacitor, the full bridge's blocking capacitor.
        if let Some(c) = self.bridge_caps.as_ref().map(|c| c.mid.capacitance()).filter(|c| *c > 0.0) {
            match s.variant {
                Variant::HalfBridge => s.c_split = c,
                Variant::FullBridge if s.c_block.is_some() => s.c_block = Some(c),
                _ => {}
            }
        }
        s
    }

    /// Follow the suggestions (called every frame for the bridge family).
    pub(crate) fn sync_bridge_xf(&mut self) {
        if !self.bridge_xf_ready() {
            return;
        }
        let (s, l) = (self.bridge_spec(), self.bridge.l);
        let (fed, dmax) = (self.bridge_spec_fed(), self.spec.dmax);
        let Some(x) = self.bridge_xf.as_mut() else { return };
        x.build.secondaries.truncate(1);
        if x.build.secondaries.is_empty() {
            x.build.secondaries.push(Wire::new(1, 0.5e-3, 1));
        }
        if x.bpk_auto {
            x.build.bpk_max = bx::bpk_limit(&s, &x.build, x.core_of_power).value();
        }
        if !x.follow {
            return;
        }
        let shape = x.shape();
        let key = crate::memo::fingerprint(&(&s, &fed, l, &shape, dmax));
        let g = self.memo.get("bridge_xf_suggest", key, || bx::suggest_fed(&s, &fed, l, &shape, dmax));
        if let Some(x) = self.bridge_xf.as_mut() {
            apply_suggestion(&mut x.build, &g);
            // The phase-shifted bridge needs the magnetising current of its Lm for the lagging leg: gap the core to it (to 5 mm, the field's range).
            if s.variant == Variant::PhaseShifted {
                if let Some(gap) = mag::gap_for(&x.build.core, x.build.material.mu_i, x.build.primary.turns, s.lm) {
                    x.build.gap = gap.min(5e-3);
                }
            }
        }
    }

    /// Problems of the transformer at Vin min and max, full load.
    pub(crate) fn bridge_xf_problems(&self) -> Vec<String> {
        let Some(b) = self.bridge_transformer() else { return Vec::new() };
        let (s, l) = (self.bridge_spec_fed(), self.bridge.l);
        let nm = names(s.variant, s.secondary);
        let key = crate::memo::fingerprint(&(&s, l, b, self.spec.dmax));
        self.memo.get("bridge_xf_problems", key, || bx::check(&s, l, b, self.spec.dmax).iter().map(|p| problem_text(p, &nm)).collect())
    }

    /// Everything tab 3 reports for the bridge family: the transformer's and the output inductor's problems.
    pub(crate) fn bridge_magnetics_problems(&self) -> Vec<String> {
        let mut v = self.bridge_xf_problems();
        if let (Some(b), true) = (self.bridge_transformer(), self.bridge_variant() == Variant::PhaseShifted) {
            let s = self.bridge_spec_fed();
            if let Some(x) = bx::leakage(&bx::as_built(&s, b), b).filter(|x| *x > 1.2 * s.l_leak) {
                v.push(format!("Estimated transformer leakage {} is above the series inductance Lk {} of tab 2: the duty loss and the zero-voltage energy will differ from the design: raise Lk on tab 2 or wind for less leakage (split primary)", eng(x, "H"), eng(s.l_leak, "H")));
            }
        }
        if let (Some(b), true) = (self.bridge_transformer(), self.bridge_variant() == Variant::PhaseShifted) {
            let s = self.bridge_spec_fed();
            let a = bx::as_built(&s, b);
            let (_, lag) = opd_core::psfb::min_zvs_load(&opd_core::psfb::Spec::from_bridge(&a), self.bridge.l, s.vin_max);
            if lag > self.bridge.zvs_load * 1.02 && a.lm > 1.2 * s.lm {
                let gap = mag::gap_for(&b.core, b.material.mu_i, b.primary.turns, s.lm).map_or(String::new(), |g| format!(" (about {:.2} mm of gap gives Lm {})", g * 1e3, eng(s.lm, "H")));
                v.push(format!("As built, Lm is {} against {} on tab 2: the lagging leg keeps zero-voltage switching only down to {:.0} % load (target {:.0} %): gap the core{}", eng(a.lm, "H"), eng(s.lm, "H"), lag * 100.0, self.bridge.zvs_load * 100.0, gap));
            }
        }
        v.extend(self.ind_problems().into_iter().map(|t| format!("Output inductor: {t}")));
        v
    }

    pub(crate) fn bridge_magnetics_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: transformer and output inductor", self.topology.name()));
        if !self.bridge_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        ui.heading("Transformer");
        self.bridge_xf_section(ui);
        let problems = self.bridge_xf_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ Transformer: no problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
        ui.separator();
        ui.heading(if self.bridge.secondary == Secondary::CurrentDoubler { "Output inductors (two, identical)" } else { "Output inductor" });
        ui.small(if self.bridge.secondary == Secondary::CurrentDoubler {
            "Each of the two inductors is designed as the buck family's inductor at the secondary side: a buck fed from the secondary \
             voltage less the diode drop (the ratio as built above), carrying half the output current at the switching frequency, for \
             tab 2's inductance. Build two."
        } else {
            "Designed as the buck family's inductor at the secondary side: a buck fed from the secondary voltage less the diode \
             drops (the ratio as built above) at twice the switching frequency, for tab 2's output inductance."
        });
        if self.ind_ready() {
            self.inductor_body(ui);
        }
    }

    fn bridge_xf_section(&mut self, ui: &mut egui::Ui) {
        if self.mag.is_err() || self.bridge_xf.is_none() {
            ui.colored_label(egui::Color32::RED, "No core library: the transformer needs cores and materials.");
            return;
        }
        let s = self.bridge_spec();
        let fed = self.bridge_extra_table();
        let l = self.bridge.l;
        let (vin, load) = (self.vin, self.load);
        let dmax = self.spec.dmax;
        let fed_spec = self.bridge_spec_fed();
        let nm = names(s.variant, s.secondary);
        let (Ok(mg), Some(x)) = (&self.mag, &mut self.bridge_xf) else { return };
        let lib = &mg.lib;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("bx-core").num_columns(2).striped(true).show(ui, |ui| {
                core_rows(ui, lib, &mut x.family, &mut x.build, "bx");
                let lim = bx::bpk_limit(&s, &x.build, x.core_of_power);
                let b = &mut x.build;
                number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
                let why = format!(
                    "Sets the primary turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed \
                     rise) and core loss ({}: the peak flux whose swing gives a core loss of {} at ambient + allowed rise; the \
                     budget is the lower of {:.0} % of the output power and {:.0} % of the allowed loss rise / Rth, here the {}). \
                     The flux swings both ways around zero (±ΔB/2); the DC bias of a pulse mismatch is not in the suggestion, it is checked.",
                    lim.saturation * 1e3,
                    lim.loss.map_or("no loss fit".to_string(), |b| format!("{:.0} mT", b * 1e3)),
                    eng(lim.budget, "W"),
                    x.core_of_power * 100.0,
                    mag::CORE_LOSS_SHARE * 100.0,
                    if lim.by_power { "output power share" } else { "thermal share" }
                );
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
                ui.label("Split primary").help("Half the primary, the secondary, the other half: lower AC resistance and leakage");
                ui.checkbox(&mut b.split, "½ P, S, ½ P").help("Half the primary, the secondary, the other half: lower AC resistance and leakage");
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
                    x.smallest_core(lib, &s, &fed_spec, l, dmax);
                }
                ui.checkbox(&mut x.all_families, "all families").on_hover_text(ALL_FAMILIES_HELP);
                ui.add(crate::typed(&mut x.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
                ui.add(crate::typed(&mut x.max_strands).range(1..=12).prefix("strands up to ")).on_hover_text(STRANDS_HELP);
                ui.checkbox(&mut x.litz, "litz").on_hover_text(LITZ_HELP);
                if !x.core_note.is_empty() {
                    crate::inductor_tab::show_note(ui, &x.core_note);
                }
            });
            let g = bx::suggest_fed(&s, &fed_spec, l, &x.shape(), dmax);
            let mut edited = false;
            egui::Grid::new("bx-winding").num_columns(3).striped(true).show(ui, |ui| {
                for h in ["", "Suggested", "Used"] {
                    ui.strong(h);
                }
                ui.end_row();
                let sugg_turns = [g.n1, g.n2];
                let b = &mut x.build;
                for k in 0..2 {
                    let w = if k == 0 { &mut b.primary } else { &mut b.secondaries[0] };
                    ui.strong(&nm[k]);
                    ui.monospace(format!("{} turns", sugg_turns[k]));
                    edited |= ui.add(crate::typed(&mut w.turns).range(1..=10_000).suffix(" turns")).changed();
                    ui.end_row();
                    ui.label("  Ø bare");
                    ui.monospace(format!("{:.2} mm", g.d[k] * 1e3));
                    let mut mm = w.d * 1e3;
                    if ui.add(crate::typed(&mut mm).fixed_decimals(2).suffix(" mm").range(0.02..=5.0)).changed() {
                        w.d = mm * 1e-3;
                        edited = true;
                    }
                    ui.end_row();
                    ui.label("  Strands");
                    ui.label("");
                    edited |= ui.add(crate::typed(&mut w.strands).range(1..=200)).changed();
                    ui.end_row();
                    ui.label("  Wire");
                    egui::ComboBox::from_id_salt(("bx-insulation", k)).selected_text(w.insulation.name()).width(170.0).show_ui(ui, |ui| {
                        for i in mag::Insulation::ALL {
                            if ui.selectable_label(w.insulation == i, i.name()).clicked() && w.insulation != i {
                                w.insulation = i;
                                w.coat = i.default_coat();
                            }
                        }
                    });
                    ui.monospace(format!("outer Ø {:.3} mm", w.outer() * 1e3));
                    ui.end_row();
                }
                ui.label("Airgap (centre leg)").help("None suggested: the transformer stores no energy. A gap lowers Lm (more magnetising current) and the flux a DC bias produces, which is the usual cure for a push-pull's pulse mismatch besides current-mode control.");
                let gap_lm = (s.variant == Variant::PhaseShifted).then(|| mag::gap_for(&b.core, b.material.mu_i, b.primary.turns, s.lm)).flatten();
                ui.monospace(gap_lm.map_or("none".to_string(), |g| format!("{:.3} mm (Lm of tab 2)", g * 1e3)));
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
            if s.variant == Variant::PhaseShifted {
                if let Some(g) = mag::gap_for(&x.build.core, x.build.material.mu_i, x.build.primary.turns, s.lm) {
                    if ui.button("Gap the core for the Lm of tab 2").on_hover_text("The phase-shifted bridge's lagging leg uses the magnetising current as part of its zero-voltage energy: an ungapped transformer has far too little.").clicked() {
                        x.build.gap = g.min(5e-3);
                        x.follow = false;
                    }
                }
            }
            let (hp, hs) = bx::halves(s.variant, s.secondary);
            ui.small(format!(
                "N1 from the peak flux ≤ limit at the largest volt-seconds per pulse ({:.1} µV·s, V_p·t_on at Vin min or max, full load); \
                 N2 = ⌈N1/n⌉ (the ratio as built at most tab 2's, so the duty stays within the max); wires: lowest loss that fits the \
                 window at the corner with the largest primary RMS current.{}",
                g.volt_seconds * 1e6,
                if hp > 1 || hs > 1 { " Series half-windings are wound in pairs; the wire and loss numbers are per half, the layers and height count both." } else { "" }
            ));

            // Results at the operating point, as built.
            let b = &x.build;
            if b.secondaries.len() != 1 {
                return;
            }
            let a = br::Spec { extra: fed.clone(), ..bx::as_built(&s, b) };
            let p = br::operate(&a, l, vin, load);
            let r = bx::evaluate(b, &a, &p);
            let lm_low = r.lm < 0.5 * s.lm;
            let ui = &mut cols[1];
            ui.strong(format!("At Vin {} V, {:.0} % load (as built)", vin, load * 100.0));
            egui::Grid::new("bx-res").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                        None => ui.monospace(v),
                    };
                    ui.end_row();
                };
                row("Turns ratio n as built (tab 2)", format!("{:.3} ({:.3})", a.n, s.n));
                if lm_low {
                    flag.set(Some(crate::derating_ui::AMBER));
                }
                row("Lm as built (tab 2)", format!("{} ({})", eng(r.lm, "H"), eng(s.lm, "H")));
                if lm_low {
                    flag.set(Some(crate::derating_ui::AMBER));
                }
                row("Magnetising current, peak to peak", eng(p.i_mag, "A"));
                row("Duty per switch", format!("{:.1} %", p.duty * 100.0));
                row("Volt-seconds per pulse", format!("{:.2} µV·s", r.volt_seconds * 1e6));
                row("Flux swing ΔB (in Ae)", format!("{:.0} mT", r.delta_b * 1e3));
                row("DC bias current / flux", format!("{} / {:.0} mT", eng(p.i_dc, "A"), (r.b_pk - r.b_pk_ac) * 1e3));
                flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                for (k, w) in r.windings.iter().enumerate() {
                    row(&format!("{}: copper loss", nm[k]), eng(w.loss, "W"));
                    row("  Rdc / FR / Rac", format!("{} / {:.2} / {}", eng(w.rdc, "Ω"), w.fr, eng(w.rac, "Ω")));
                    row("  I avg / I rms (per half)", format!("{} / {}", eng(w.i_avg, "A"), eng(w.i_rms, "A")));
                    row("  Layers", w.layers.map_or("wire too wide".into(), |n| n.to_string()));
                }
                row("Total loss", eng(r.p_total, "W"));
                row("Thermal resistance", format!("{:.1} K/W", r.rth));
                let t = if r.converged { format!("{:.0} °C (rise {:.0} K)", r.t, r.t - b.ambient) } else { "runaway".into() };
                if r.converged {
                    flag.set(crate::derating_ui::limit_line(r.t - b.ambient, b.rise_max).1);
                }
                row("Temperature", t);
                row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3));
                let leak = bx::leakage(&a, b);
                row("Leakage inductance (estimate, primary)", leak.map_or("wire too wide".into(), |x| eng(x, "H")));
                match (s.variant, leak) {
                    (Variant::PhaseShifted, Some(x)) => row(
                        "Series inductance Lk (tab 2) / to add",
                        format!("{} / {}", eng(s.l_leak, "H"), if x < s.l_leak { format!("{} resonant inductor", eng(s.l_leak - x, "H")) } else { "none: the leakage alone reaches Lk".into() }),
                    ),
                    (Variant::PushPull, Some(_)) => row("Leakage used on tab 2", eng(s.l_leak, "H")),
                    _ => {}
                }
            });
            if lm_low {
                ui.colored_label(
                    crate::derating_ui::AMBER,
                    format!(
                        "⚠ Lm as built {} is under half of tab 2's target {}: the magnetising current is {} peak to peak against {} in tab 2's operating point (more core loss and primary current). Add a gap or turns, or a larger core. Not counted as a problem.",
                        eng(r.lm, "H"),
                        eng(s.lm, "H"),
                        eng(p.i_mag, "A"),
                        eng(br::operate(&s, l, vin, load).i_mag, "A")
                    ),
                );
            }
            ui.add_space(6.0);
            ui.strong("Flux density in Amin, two periods");
            flux_plot(ui, &s, &p, b.primary.turns, b.core.amin, r.b_pk - r.b_pk_ac, r.bsat, r.t, b.bpk_max);
        });
    }
}

/// B(t) in Amin over two periods: −B → +B during one pulse, held, back during the next (shifted up by the DC bias flux).
#[allow(clippy::too_many_arguments)]
fn flux_plot(ui: &mut egui::Ui, s: &br::Spec, p: &br::Point, n1: u32, amin: f64, bias: f64, bsat: f64, t_c: f64, limit: f64) {
    let t = 1.0 / s.fsw;
    let half = s.variant.vp_share() * p.vin * p.t_on / (2.0 * n1.max(1) as f64 * amin);
    let mut pts = Vec::new();
    for k in 0..2 {
        let t0 = k as f64 * t;
        pts.extend([
            [t0, -half + bias],
            [t0 + p.t_on, half + bias],
            [t0 + 0.5 * t, half + bias],
            [t0 + 0.5 * t + p.t_on, -half + bias],
            [t0 + t, -half + bias],
        ]);
    }
    let pts: Vec<[f64; 2]> = pts.into_iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect();
    plot_frame("bx-flux", egui::Id::unique("bx-flux-link"), 170.0, "t (µs)", "B (mT)").show(ui, |pl| {
        pl.line(Line::new("B", pts).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.hline(HLine::new(format!("Bsat at {t_c:.0} °C"), bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        pl.hline(HLine::new("B peak limit", limit * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
    });
}

#[cfg(test)]
mod tests {
    use crate::{App, Status, Tab};
    use opd_core::bridge::Secondary;
    use opd_core::topology::Topology;

    /// A 36-60 V → 12 V / 20 A, 100 kHz design in each bridge on an ETD39 (when the core library is there): the transformer
    /// follows its suggestions with no problems for the flux and window, the output inductor sees the secondary voltage less the
    /// drops with the ratio as built, tab 3 is started, and the transformer survives a save and open.
    #[test]
    fn bridge_tab_3() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                let Some(dir) = crate::data_dir() else { return };
                let mut app = App::new(Some(dir.clone()));
                let Ok(m) = &app.mag else { return };
                let Some(core) = m.lib.cores.iter().find(|c| c.size.starts_with("ETD39") && !m.lib.materials_for(c).is_empty()).cloned() else { return };
                let material = m.lib.materials_for(&core).iter().find(|x| x.fit_covers(100e3)).copied().cloned();
                let Some(material) = material else { return };
                app.topology = t;
                app.spec.vin_min = 36.0;
                app.spec.vin_max = 60.0;
                app.spec.fsw = 100e3;
                app.spec.ripple = 0.3;
                app.spec.dmax = t.bridge_variant().unwrap().default_dmax();
                app.spec.outputs.truncate(1);
                app.spec.outputs[0].vout = 12.0;
                app.spec.outputs[0].iout = 20.0;
                app.spec.outputs[0].vf = 0.5;
                app.spec.main = 0;
                app.bridge.secondary = sec;
                app.bridge.vs_mismatch = 0.0;
                {
                    let x = app.bridge_xf.as_mut().unwrap();
                    x.family = core.family.clone();
                    x.build.core = core.clone();
                    x.build.material = material.clone();
                }
                app.sync_bridge();
                app.sync_bridge_xf();
                app.sync_ind();
                let x = app.bridge_xf.as_ref().unwrap();
                let n = x.build.primary.turns as f64 / x.build.secondaries[0].turns as f64;
                let built = app.bridge_built();
                assert!(built.n == n && n <= app.bridge.n * (1.0 + 1e-12), "{t:?}/{sec:?}: {n} vs {}", app.bridge.n);
                let p = app.bridge_xf_problems();
                assert!(p.iter().all(|p| !p.contains("Saturation") && !p.contains("Window overfull") && !p.contains("cannot reach")), "{t:?}/{sec:?}: {p:?}");
                // The phase-shifted bridge: Lk and Lm divide the primary voltage (P11).
                let k = if t == Topology::PhaseShiftedFullBridge { built.lm / (built.lm + built.l_leak) } else { 1.0 };
                assert!((app.out_vin(48.0) - (k * built.variant.vp_share() * 48.0 / n - app.spec.outputs[0].vf * if sec == Secondary::FullBridgeRect { 2.0 } else { 1.0 })).abs() < 1e-12);
                assert_eq!(app.out_l(), app.bridge.l);
                assert!((app.real_vin(app.ni_spec_ideal().vin_min) - 36.0).abs() < 1e-9 && (app.real_vin(app.ni_spec_ideal().vin_max) - 60.0).abs() < 1e-9);
                assert_ne!(app.status(Tab::Magnetics), Status::NotStarted, "{t:?}/{sec:?}");
                if t == Topology::PhaseShiftedFullBridge {
                    // The leakage estimate against Lk: a Lk far below it is flagged, one far above is not.
                    let leak = opd_core::bridge_transformer::leakage(&app.bridge_built(), &app.bridge_xf.as_ref().unwrap().build).expect("fits");
                    assert!(leak > 0.0, "{sec:?}");
                    app.bridge.l_leak = 0.1 * leak;
                    assert!(app.bridge_magnetics_problems().iter().any(|p| p.starts_with("Estimated transformer leakage")), "{sec:?}");
                    app.bridge.l_leak = 10.0 * leak;
                    assert!(!app.bridge_magnetics_problems().iter().any(|p| p.starts_with("Estimated transformer leakage")), "{sec:?}");
                }
                // Save and open.
                let saved = app.to_project();
                let mut other = App::new(Some(dir));
                let notes = other.apply_project(saved);
                assert!(notes.is_empty(), "{notes:?}");
                let y = other.bridge_xf.as_ref().unwrap();
                assert_eq!((&y.build, y.follow), (&x.build, x.follow), "{t:?}/{sec:?}");
            }
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 3 for each bridge draws without a panic (headless, with the user's library; skipped without it), in each output
    /// inductor choice and secondary.
    #[test]
    fn tab_3_draws() {
        let Some(dir) = crate::data_dir() else { return };
        for t in [opd_core::topology::Topology::PushPull, opd_core::topology::Topology::HalfBridge, opd_core::topology::Topology::FullBridge] {
            for sec in opd_core::bridge::Secondary::ALL {
                let mut app = crate::App::new(Some(dir.clone()));
                if app.mag.is_err() {
                    return;
                }
                app.topology = t;
                app.spec.vin_min = 36.0;
                app.spec.vin_max = 60.0;
                app.spec.fsw = 100e3;
                app.spec.outputs.truncate(1);
                app.spec.outputs[0].vout = 12.0;
                app.spec.outputs[0].iout = 20.0;
                app.spec.main = 0;
                app.bridge.secondary = sec;
                for mode in 0..3 {
                    app.ind_part.use_part = mode == 1;
                    app.ind_powder.on = mode == 2;
                    let ctx = egui::Context::default();
                    for _ in 0..2 {
                        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                            app.sync_bridge();
                            app.sync_bridge_xf();
                            app.sync_ind();
                            egui::CentralPanel::default().show(ui, |ui| app.bridge_magnetics_tab(ui));
                        });
                        out.textures_delta.clear();
                    }
                }
            }
        }
    }
}
