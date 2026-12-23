// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the forward family (slice 3, step 3; maintainer's choice 2026-10-25: two sections): the transformer on top
//! (`opd_core::fwd_transformer`: core and material, flux limit from the remanence, turns N1 / N2 / N3, wires, losses,
//! temperature, Lm from the core), the output inductor below (the buck family's three choices at the secondary side:
//! `inductor_tab::inductor_body`). Design note `design/forward_transformer.md`.

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle};
use opd_core::forward::{self as fw, Variant};
use opd_core::fwd_transformer::{self as fx, Problem};
use opd_core::magnetics::{self as mag, Build, Wire};

use crate::help::Help;
use crate::inductor_tab::{core_note, core_rows, search_candidates, search_label, ALL_FAMILIES_HELP, LITZ_HELP, MARGIN_HELP, SMALLEST_HELP, STRANDS_HELP};
use crate::{eng, number, number_hint, plot_frame, winding_colour, App, Magnetics};

/// Winding names: primary, secondary, reset.
const NAMES: [&str; 3] = ["Primary N1", "Secondary N2", "Reset N3"];

/// The forward transformer build the user owns: `primary` = N1, `secondaries` = [N2] or [N2, N3] (single-switch).
#[derive(Debug, Clone)]
pub struct FwdXfmr {
    pub family: String,
    pub build: Build,
    /// Turns, wires and gap track the suggestions; editing one switches this off.
    pub follow: bool,
    /// The B peak limit follows `fx::bpk_limit`; typing one switches it off.
    pub bpk_auto: bool,
    /// Core-loss budget for that limit, as a share of the output power.
    pub core_of_power: f64,
    /// Remanence after the reset (T, single- and two-switch).
    pub b_rem: f64,
    /// Result of the last "Smallest core that fits" search (not saved).
    pub core_note: String,
    /// Headroom the "Smallest core that fits" search keeps (%); not saved.
    pub margin_pct: f64,
    /// "Smallest core that fits" searches every family of the library, not just the current one; not saved.
    pub all_families: bool,
    /// Most parallel primary strands the search may use (1 = it adds none); not saved.
    pub max_strands: u32,
    /// The search may also try litz bundles for the primary; not saved.
    pub litz: bool,
}

impl FwdXfmr {
    /// Starts on the flyback transformer's core, material and insulation (the user picks a size to suit).
    pub fn new(m: &Magnetics) -> Self {
        let mut build = m.build.clone();
        build.primary = Wire::new(1, 0.5e-3, 1);
        build.secondaries = vec![Wire::new(1, 0.5e-3, 1)];
        build.split = false;
        build.gap = 0.0;
        build.min_gap = 0.0;
        FwdXfmr { family: m.family.clone(), build, follow: true, bpk_auto: true, core_of_power: mag::CORE_LOSS_OF_POWER, b_rem: fx::DEFAULT_B_REM, core_note: String::new(), margin_pct: 0.0, all_families: false, max_strands: 1, litz: false }
    }

    fn need(v: Variant) -> usize {
        1 + fx::has_reset_winding(v) as usize
    }

    /// Whether the build has the windings variant `v` needs.
    pub fn fits(&self, v: Variant) -> bool {
        self.build.secondaries.len() == Self::need(v)
    }

    /// Add or drop the reset winding for variant `v`.
    fn fit_windings(&mut self, v: Variant) {
        let w = self.build.secondaries.first().copied().unwrap_or(Wire::new(1, 0.5e-3, 1));
        self.build.secondaries.resize(Self::need(v), Wire { strands: 1, ..w });
    }

    /// The build without its turns, diameters and gap (what the suggestion depends on).
    fn shape(&self) -> Build {
        shape_of(&self.build)
    }

    fn apply(&mut self, g: &fx::Suggestion) {
        apply_suggestion(&mut self.build, g);
    }

    /// The smallest size of the current family whose suggested turns and wires pass every check (material kept when
    /// the size offers it), applied while following; the outcome goes to `core_note`. The suggestions use the ideal
    /// spec `s`, the checks the spec with the fed-back losses `fed`, as the tab does.
    pub(crate) fn smallest_core(&mut self, lib: &opd_core::library::Library, s: &fw::Spec, fed: &fw::Spec, l: f64, dmax: f64) {
        let cands = search_candidates(lib, &self.family, self.all_families);
        let (auto, share, b_rem) = (self.bpk_auto, self.core_of_power, self.b_rem);
        let margin = self.margin_pct / 100.0;
        let found = mag::find_core_by_loss(&self.build, &cands, s.fsw, margin, self.max_strands, self.litz, |b| {
            if auto {
                b.bpk_max = fx::bpk_limit(s, b, share, b_rem).value();
            }
            b.bpk_max = mag::tighten_bpk(b.bpk_max, margin);
            apply_suggestion(b, &fx::suggest_fed(s, fed, l, &shape_of(b), b_rem, dmax));
            fx::check(fed, l, b, b_rem, dmax).is_empty().then(|| fx::worst_loss(fed, l, b, b_rem))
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

/// Put the suggested turns, wire diameters (and no gap) into `b`.
fn apply_suggestion(b: &mut Build, g: &fx::Suggestion) {
    b.gap = 0.0;
    (b.primary.turns, b.primary.d) = (g.n1, g.d[0]);
    if let Some(w) = b.secondaries.get_mut(0) {
        (w.turns, w.d) = (g.n2, g.d[1]);
    }
    if let (Some(n3), Some(w), Some(&d)) = (g.n3, b.secondaries.get_mut(1), g.d.get(2)) {
        (w.turns, w.d) = (n3, d);
    }
}

fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Windings => "The transformer does not have the windings this stage needs".into(),
        Problem::CannotReach { vin } => format!("As built, the secondary cannot reach the output at Vin {vin} V: fewer primary or more secondary turns"),
        Problem::NotReset { vin, duty, limit } => format!(
            "As built, the core does not reset at Vin {vin} V: duty {:.1} %, reset limit {:.1} % (more secondary turns, or fewer reset turns)",
            duty * 100.0,
            limit * 100.0
        ),
        Problem::DutyAboveMax { vin, duty, max } => format!(
            "As built, the duty at Vin {vin} V is {:.1} %, above the tab 1 max {:.0} % (more secondary turns)",
            duty * 100.0,
            max * 100.0
        ),
        Problem::Core(c) => match c {
            mag::Problem::NoLossFit => "The material has no loss data".into(),
            mag::Problem::FrequencyOutsideFit => "The switching frequency is outside the material's loss-fit range".into(),
            mag::Problem::WireTooWide { winding } => format!("{} wire wider than the winding breadth", NAMES.get(*winding).unwrap_or(&"Winding")),
            mag::Problem::WindowOverfull { height, hw } => format!("Window overfull: build {:.2} mm, {:.2} mm available", height * 1e3, hw * 1e3),
            mag::Problem::Saturation { vin, b_pk, bsat } => format!("Saturation at Vin {vin} V: B peak {:.0} mT > Bsat {:.0} mT", b_pk * 1e3, bsat * 1e3),
            mag::Problem::AboveBLimit { vin, b_pk, limit } => {
                format!("B peak {:.0} mT above the limit {:.0} mT at Vin {vin} V: add primary turns or raise the limit", b_pk * 1e3, limit * 1e3)
            }
            mag::Problem::TooHot { vin, rise } => format!("Transformer too hot at Vin {vin} V: rise {rise:.0} K"),
            mag::Problem::NoThermalEquilibrium { vin } => format!("Transformer: no thermal equilibrium at Vin {vin} V (runaway)"),
            _ => String::new(),
        },
    }
}

impl App {
    /// The transformer applies: requirements complete and a usable tab 2 design.
    pub(crate) fn fwd_xf_ready(&self) -> bool {
        self.requirements_ok() && self.fwd.n > 0.0 && self.fwd.l > 0.0 && self.fwd.lm > 0.0 && self.fwd.n_reset > 0.0
    }

    /// Fit the windings to the variant and follow the suggestions (called every frame for the forward family).
    pub(crate) fn sync_fwd_xf(&mut self) {
        if !self.fwd_xf_ready() {
            return;
        }
        let (v, s, l) = (self.fwd_variant(), self.fwd_spec(), self.out_l());
        let (fed, dmax) = (self.fwd_spec_fed(), self.spec.dmax);
        let Some(x) = self.fwd_xf.as_mut() else { return };
        x.fit_windings(v);
        if x.bpk_auto {
            x.build.bpk_max = fx::bpk_limit(&s, &x.build, x.core_of_power, x.b_rem).value();
        }
        if !x.follow {
            return;
        }
        let (shape, b_rem) = (x.shape(), x.b_rem);
        // Turns for the flux of the stage that carries the fed-back losses, not only of the ideal one (`suggest_fed`).
        let key = crate::memo::fingerprint(&(&s, &fed, l, &shape, b_rem, dmax));
        let g = self.memo.get("fwd_xf_suggest", key, || fx::suggest_fed(&s, &fed, l, &shape, b_rem, dmax));
        if let Some(x) = self.fwd_xf.as_mut() {
            x.apply(&g);
        }
    }

    /// Problems of the transformer at Vin min and max, full load.
    pub(crate) fn fwd_xf_problems(&self) -> Vec<String> {
        let Some(x) = self.fwd_xf.as_ref().filter(|_| self.fwd_xf_ready()) else { return Vec::new() };
        let (s, l) = (self.fwd_spec_fed(), self.out_l());
        let key = crate::memo::fingerprint(&(&s, l, &x.build, x.b_rem, self.spec.dmax));
        self.memo.get("fwd_xf_problems", key, || fx::check(&s, l, &x.build, x.b_rem, self.spec.dmax).iter().map(problem_text).collect())
    }

    /// Everything tab 3 reports for the forward family: the transformer's and the output inductor's problems.
    pub(crate) fn fwd_magnetics_problems(&self) -> Vec<String> {
        let mut v = self.fwd_xf_problems();
        v.extend(self.ind_problems().into_iter().map(|t| format!("Output inductor: {t}")));
        v
    }

    pub(crate) fn fwd_magnetics_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: transformer and output inductor", self.topology.name()));
        if !self.fwd_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        ui.heading("Transformer");
        self.fwd_xf_section(ui);
        let problems = self.fwd_xf_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ Transformer: no problems (Vin min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
        ui.separator();
        ui.heading("Output inductor");
        ui.small(
            "Designed as the buck family's inductor at the secondary side: a buck fed from Vin/n − Vf (the ratio as built \
             above), for tab 2's output inductance.",
        );
        if self.ind_ready() {
            self.inductor_body(ui);
        }
    }

    fn fwd_xf_section(&mut self, ui: &mut egui::Ui) {
        if self.mag.is_err() || self.fwd_xf.is_none() {
            ui.colored_label(egui::Color32::RED, "No core library: the transformer needs cores and materials.");
            return;
        }
        let variant = self.fwd_variant();
        let s = self.fwd_spec();
        let fed = self.fwd_extra_table();
        let l = self.out_l();
        let (vin, load) = (self.vin, self.load);
        let (fed_spec, dmax) = (self.fwd_spec_fed(), self.spec.dmax);
        let (Ok(mg), Some(x)) = (&self.mag, &mut self.fwd_xf) else { return };
        let lib = &mg.lib;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::Grid::new("fx-core").num_columns(2).striped(true).show(ui, |ui| {
                core_rows(ui, lib, &mut x.family, &mut x.build, "fx");
                let lim = fx::bpk_limit(&s, &x.build, x.core_of_power, x.b_rem);
                let b = &mut x.build;
                number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
                if fx::unipolar(variant) {
                    number_hint(ui, "Remanence after reset", &mut x.b_rem, 1e3, "mT",
                        "The flux the core starts each period from: the reset takes the magnetising current (H) back to zero, \
                         which leaves an ungapped ferrite at its remanence B_r, so the flux runs B_r → B_r + ΔB. GUESS 100 mT \
                         (power ferrites at 80-100 °C); take it from the material's B-H loop. A small gap lowers it.");
                }
                let why = format!(
                    "Sets the primary turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed \
                     rise) and core loss ({}: the peak flux{} whose swing gives a core loss of {} at ambient + allowed rise; \
                     the budget is the lower of {:.0} % of the output power and {:.0} % of the allowed loss rise / Rth, here \
                     the {}).",
                    lim.saturation * 1e3,
                    lim.loss.map_or("no loss fit".to_string(), |b| format!("{:.0} mT", b * 1e3)),
                    if fx::unipolar(variant) { ", from the remanence," } else { " (the flux swings ±ΔB/2)" },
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
                number_hint(ui, "Creepage margins", &mut b.creepage, 1e3, "mm",
                    "Breadth lost to margin tape at both ends of the winding (total): the primary-secondary isolation with \
                     enamelled wire. 0 with triple-insulated wire.");
                number_hint(ui, "Insulation per layer", &mut b.insulation, 1e3, "mm", "Tape after every winding section (m), counted in the build height.");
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
            let g = fx::suggest_fed(&s, &fed_spec, l, &x.shape(), x.b_rem, dmax);
            let mut edited = false;
            egui::Grid::new("fx-winding").num_columns(3).striped(true).show(ui, |ui| {
                for h in ["", "Suggested", "Used"] {
                    ui.strong(h);
                }
                ui.end_row();
                let sugg_turns = [Some(g.n1), Some(g.n2), g.n3];
                let b = &mut x.build;
                let n_w = 1 + b.secondaries.len();
                for k in 0..n_w {
                    let w = if k == 0 { &mut b.primary } else { &mut b.secondaries[k - 1] };
                    ui.strong(NAMES[k]);
                    ui.monospace(sugg_turns[k].map_or(String::new(), |n| format!("{n} turns")));
                    edited |= ui.add(crate::typed(&mut w.turns).range(1..=10_000).suffix(" turns")).changed();
                    ui.end_row();
                    ui.label("  Ø bare");
                    ui.monospace(g.d.get(k).map_or(String::new(), |d| format!("{:.2} mm", d * 1e3)));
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
                    egui::ComboBox::from_id_salt(("fx-insulation", k)).selected_text(w.insulation.name()).width(170.0).show_ui(ui, |ui| {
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
                ui.label("Airgap (centre leg)").help("None suggested: a forward transformer stores no energy. A small gap lowers the remanence and Lm (more magnetising current).");
                ui.monospace("none");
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
                "N1 from the peak flux ≤ limit at the largest volt-seconds ({:.1} µV·s, Vin·t_on at Vin min or max, full load); \
                 N2 = ⌈N1/n⌉ (the ratio as built at most tab 2's, so the duty stays within the max); {}wires: lowest loss \
                 that fits the window at the corner with the largest primary RMS current.",
                g.volt_seconds * 1e6,
                if fx::has_reset_winding(variant) { "N3 = N1·(N3/N1 of tab 2); " } else { "" }
            ));

            // Results at the operating point, as built.
            let b = &x.build;
            if !x.fits(variant) {
                return;
            }
            let a = fw::Spec { extra: fed.clone(), ..fx::as_built(&s, b) };
            let p = fw::operate(&a, l, vin, load);
            let r = fx::evaluate(b, &a, &p, x.b_rem);
            let lm_low = r.lm < 0.5 * s.lm;
            let ui = &mut cols[1];
            ui.strong(format!("At Vin {} V, {:.0} % load (as built)", vin, load * 100.0));
            egui::Grid::new("fx-res").num_columns(2).striped(true).show(ui, |ui| {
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
                if fx::has_reset_winding(variant) {
                    row("Reset ratio N3/N1 (tab 2)", format!("{:.3} ({:.3})", a.n_reset, s.n_reset));
                }
                if lm_low {
                    flag.set(Some(crate::derating_ui::AMBER));
                }
                row("Lm as built (tab 2)", format!("{} ({})", eng(r.lm, "H"), eng(s.lm, "H")));
                if lm_low {
                    flag.set(Some(crate::derating_ui::AMBER));
                }
                row("Magnetising current, peak to peak", eng(p.i_mag, "A"));
                let limit = a.reset_duty_max(vin);
                row(
                    "Duty (reset limit)",
                    if variant == Variant::ActiveClamp { format!("{:.1} %", p.duty * 100.0) } else { format!("{:.1} % ({:.1} %)", p.duty * 100.0, limit * 100.0) },
                );
                row("Volt-seconds Vin·t_on", format!("{:.2} µV·s", r.volt_seconds * 1e6));
                row("Flux swing ΔB (in Ae)", format!("{:.0} mT", r.delta_b * 1e3));
                flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                for (k, w) in r.windings.iter().enumerate() {
                    row(&format!("{}: copper loss", NAMES[k]), eng(w.loss, "W"));
                    row("  Rdc / FR / Rac", format!("{} / {:.2} / {}", eng(w.rdc, "Ω"), w.fr, eng(w.rac, "Ω")));
                    row("  I avg / I rms", format!("{} / {}", eng(w.i_avg, "A"), eng(w.i_rms, "A")));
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
            });
            if lm_low {
                ui.colored_label(
                    crate::derating_ui::AMBER,
                    format!(
                        "⚠ Lm as built {} is under half of tab 2's target {}: the magnetising current is {} peak to peak against {} in tab 2's operating point (more core loss and primary current). Add a gap or turns, or a larger core. Not counted as a problem.",
                        eng(r.lm, "H"),
                        eng(s.lm, "H"),
                        eng(p.i_mag, "A"),
                        eng(fw::operate(&fed_spec, l, vin, load).i_mag, "A")
                    ),
                );
            }
            ui.add_space(6.0);
            ui.strong("Flux density in Amin, two periods");
            flux_plot(ui, variant, &p, s.fsw, b.primary.turns, b.core.amin, x.b_rem, r.bsat, r.t, b.bpk_max);
        });
    }
}

/// B(t) in Amin over two periods: B_r → B_r + ΔB during t_on, back during the reset (single-, two-switch); −ΔB/2 →
/// +ΔB/2 and back over the off-time (active clamp).
#[allow(clippy::too_many_arguments)]
fn flux_plot(ui: &mut egui::Ui, v: Variant, p: &fw::Point, fsw: f64, n1: u32, amin: f64, b_rem: f64, bsat: f64, t_c: f64, limit: f64) {
    let t = 1.0 / fsw;
    let swing = p.vin * p.t_on / (n1.max(1) as f64 * amin);
    let mut pts = Vec::new();
    for k in 0..2 {
        let t0 = k as f64 * t;
        if fx::unipolar(v) {
            pts.extend([[t0, b_rem], [t0 + p.t_on, b_rem + swing], [t0 + p.t_on + p.t_reset.min(t - p.t_on), b_rem], [t0 + t, b_rem]]);
        } else {
            pts.extend([[t0, -swing / 2.0], [t0 + p.t_on, swing / 2.0], [t0 + t, -swing / 2.0]]);
        }
    }
    let pts: Vec<[f64; 2]> = pts.into_iter().map(|q| [q[0] * 1e6, q[1] * 1e3]).collect();
    plot_frame("fx-flux", egui::Id::unique("fx-flux-link"), 170.0, "t (µs)", "B (mT)").show(ui, |pl| {
        pl.line(Line::new("B", pts).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.hline(HLine::new(format!("Bsat at {t_c:.0} °C"), bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        pl.hline(HLine::new("B peak limit", limit * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
    });
}

#[cfg(test)]
mod tests {
    use crate::{App, Status, Tab};
    use opd_core::topology::Topology;

    /// A 36-75 V → 12 V / 4 A, 200 kHz design in each forward stage on an ETD29 (when the core library is there): the
    /// transformer follows its suggestions with no problems, the output inductor sees Vin/n − Vf with the ratio as
    /// built, tab 3 is started, and the transformer survives a save and open.
    #[test]
    fn forward_tab_3() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let Some(dir) = crate::data_dir() else { return };
            let mut app = App::new(Some(dir.clone()));
            let Ok(m) = &app.mag else { return };
            let Some(core) = m.lib.cores.iter().find(|c| c.size == "ETD29/16/10" && !m.lib.materials_for(c).is_empty()).cloned() else { return };
            let material = m.lib.materials_for(&core).iter().find(|x| x.fit_covers(200e3)).copied().cloned();
            let Some(material) = material else { return };
            app.topology = t;
            app.spec.vin_min = 36.0;
            app.spec.vin_max = 75.0;
            app.spec.fsw = 200e3;
            app.spec.ripple = 0.3;
            app.spec.dmax = t.forward_variant().unwrap().default_dmax();
            app.spec.outputs.truncate(1);
            app.spec.outputs[0].vout = 12.0;
            app.spec.outputs[0].iout = 4.0;
            app.spec.outputs[0].vf = 0.5;
            app.spec.main = 0;
            {
                let x = app.fwd_xf.as_mut().unwrap();
                x.family = core.family.clone();
                x.build.core = core.clone();
                x.build.material = material.clone();
            }
            app.sync_fwd();
            app.sync_fwd_xf();
            app.sync_ind();
            let v = app.fwd_variant();
            let x = app.fwd_xf.as_ref().unwrap();
            assert!(x.fits(v), "{t:?}");
            let p = app.fwd_xf_problems();
            assert!(p.is_empty(), "{t:?}: {p:?}");
            let built = app.fwd_built();
            let n = x.build.primary.turns as f64 / x.build.secondaries[0].turns as f64;
            assert!(built.n == n && n <= app.fwd.n, "{t:?}: {n} vs {}", app.fwd.n);
            assert!((app.out_vin(48.0) - (48.0 / n - 0.5)).abs() < 1e-12);
            assert_eq!(app.ni_spec_ideal().vin_min, 36.0 / n - 0.5);
            assert_eq!(app.real_vin(app.ni_spec_ideal().vin_max), 75.0);
            assert_eq!(app.out_l(), app.fwd.l);
            assert_ne!(app.status(Tab::Magnetics), Status::NotStarted, "{t:?}");
            for p in app.fwd_magnetics_problems() {
                assert!(!p.contains(&format!("Vin {} V", app.ni_spec_ideal().vin_min)), "{t:?}: {p}");
            }
            // Save and open.
            let saved = app.to_project();
            let mut other = App::new(Some(dir));
            let notes = other.apply_project(saved);
            assert!(notes.is_empty(), "{notes:?}");
            let y = other.fwd_xf.as_ref().unwrap();
            assert_eq!((&y.build, y.follow, y.b_rem), (&x.build, x.follow, x.b_rem), "{t:?}");
        }
    }
}

#[cfg(test)]
mod render {
    use eframe::egui;
    /// Tab 3 for each forward stage draws without a panic (headless, with the user's library; skipped without it),
    /// in each output inductor choice.
    #[test]
    fn tab_3_draws() {
        let Some(dir) = crate::data_dir() else { return };
        for t in [opd_core::topology::Topology::ForwardSingle, opd_core::topology::Topology::ForwardTwoSwitch, opd_core::topology::Topology::ForwardActiveClamp] {
            let mut app = crate::App::new(Some(dir.clone()));
            if app.mag.is_err() {
                return;
            }
            app.topology = t;
            app.spec.vin_min = 36.0;
            app.spec.vin_max = 75.0;
            app.spec.fsw = 200e3;
            app.spec.outputs.truncate(1);
            app.spec.outputs[0].vout = 12.0;
            app.spec.outputs[0].iout = 4.0;
            app.spec.main = 0;
            for mode in 0..3 {
                app.ind_part.use_part = mode == 1;
                app.ind_powder.on = mode == 2;
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        app.sync_fwd();
                        app.sync_fwd_xf();
                        app.sync_ind();
                        egui::CentralPanel::default().show(ui, |ui| app.fwd_magnetics_tab(ui));
                    });
                    out.textures_delta.clear();
                }
            }
        }
    }
}
