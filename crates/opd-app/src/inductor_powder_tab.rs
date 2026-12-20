// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3, "Design on a powder core" (slice 2): a toroid in a powder material from the library
//! (`opd_core::powder`): every core × material with the turns for tab 2's inductance at full load, ranked; the
//! chosen build (turns and wire suggested or the user's) at the operating point, its L(I) curve and its checks.
//! The build is kept in the project with the core's and material's values (like the parts).

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::inductor_part::Swing;
use opd_core::magnetics::Wire;
use opd_core::nonisolated as ni;
use opd_core::powder::{self, Build, Candidate, Problem, Toroid, OE};

use crate::help::Help;
use crate::{eng, plot_frame, winding_colour, App};

fn one() -> u32 {
    1
}

pub(crate) const SMALLEST_HELP: &str = "Takes the toroid with the smallest volume whose suggested turns and wire pass every check below (fit, fill, inductance, µ at the peak, Bsat, rise, temperature); of the materials that work on it, the one with the lower loss. Applies it and follows the suggestion. The list below shows the same, ranked.";
pub(crate) const MARGIN_HELP: &str = "Headroom the search keeps: it looks for a toroid that still passes with the allowed rise, the window fill and Bsat each reduced by this percentage (0 = the smallest that just passes). The tab afterwards shows the normal limits. Not saved with the project.";
pub(crate) const STRANDS_HELP: &str = "Most parallel strands the search may use (1 = never add strands). A toroid that fails is retried with 2, 3, ... strands before the next one is tried; the count found goes into the Strands box. Not saved with the project.";

/// What the list and the checks depend on (recomputed only when it changes).
#[derive(Debug, Clone, PartialEq)]
struct Key {
    spec: ni::Spec,
    l: f64,
    template: (f64, f64, f64, f64, u32),
    build: Option<Build>,
}

/// The user's powder-core design.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PowderChoice {
    pub on: bool,
    pub build: Option<Build>,
    /// Turns and wire follow the suggestion for the chosen core and material; editing one switches this off.
    pub follow: bool,
    pub ambient: f64,
    pub rise_max: f64,
    /// Lowest µ/µi at the peak current, largest window fill (fractions).
    pub min_mu: f64,
    pub max_fill: f64,
    pub strands: u32,
    /// Search settings and its outcome (not saved).
    #[serde(skip)]
    pub margin_pct: f64,
    #[serde(skip, default = "one")]
    pub max_strands: u32,
    #[serde(skip)]
    pub note: String,
    #[serde(skip)]
    pub cores: Vec<Toroid>,
    #[serde(skip)]
    pub materials: Vec<powder::Material>,
    #[serde(skip)]
    list: Option<(Key, Vec<Candidate>)>,
    #[serde(skip)]
    problems: Option<(Key, Vec<String>)>,
    /// What the suggestion was last applied for (while following).
    #[serde(skip)]
    followed: Option<Key>,
}

impl Default for PowderChoice {
    fn default() -> Self {
        PowderChoice {
            on: false,
            build: None,
            follow: true,
            ambient: 40.0,
            rise_max: 40.0,
            min_mu: powder::DEFAULT_MIN_MU,
            max_fill: powder::DEFAULT_MAX_FILL,
            strands: 1,
            margin_pct: 0.0,
            max_strands: 1,
            note: String::new(),
            cores: Vec::new(),
            materials: Vec::new(),
            list: None,
            problems: None,
            followed: None,
        }
    }
}

impl PowderChoice {
    /// The choice as saved (without the library and the caches).
    pub fn saved(&self) -> PowderChoice {
        PowderChoice { cores: Vec::new(), materials: Vec::new(), list: None, problems: None, followed: None, ..self.clone() }
    }

    /// A saved choice with this session's library (the caches start empty).
    pub fn restored(saved: PowderChoice, cores: Vec<Toroid>, materials: Vec<powder::Material>) -> PowderChoice {
        PowderChoice { cores, materials, ..saved.saved() }
    }

    /// The user's settings on a core and material (turns and wire set by the suggestion).
    fn template(&self, core: Toroid, material: powder::Material) -> Build {
        Build {
            core,
            material,
            wire: Wire::new(1, 0.5e-3, self.strands.max(1)),
            ambient: self.ambient,
            rise_max: self.rise_max,
            min_mu: self.min_mu,
            max_fill: self.max_fill,
        }
    }

    /// The smallest toroid (any allowed material) whose suggested turns and wire pass every check, applied while
    /// following; the outcome goes to `note`. `spec` checks, `ideal` suggests (as the tab does).
    fn smallest(&mut self, spec: &ni::Spec, ideal: &ni::Spec, l: f64) {
        let fallback = self.materials.first().cloned().unwrap_or_else(|| powder::example_materials().remove(0));
        let t = self.template(Toroid::from_dimensions("", "", 2.0, 1.0, 1.0), fallback);
        let found = powder::smallest(spec, ideal, &t, &self.cores, &self.materials, l, self.margin_pct / 100.0, self.max_strands);
        match found {
            Some(f) => {
                self.note = f.note(self.cores.len());
                self.strands = f.strands;
                self.build = Some(f.build);
                self.follow = true;
                self.followed = Some(self.key(ideal, l, false));
            }
            None => self.note = "No toroid and material in the library passes every check; add cores, relax the limits or change tab 2's inductance".into(),
        }
    }

    fn key(&self, spec: &ni::Spec, l: f64, with_build: bool) -> Key {
        Key {
            spec: spec.clone(),
            l,
            template: (self.ambient, self.rise_max, self.min_mu, self.max_fill, self.strands),
            build: if with_build { self.build.clone() } else { None },
        }
    }
}

fn problem_text(p: &Problem) -> String {
    match p {
        Problem::NoFit => "The turns do not fit through the core's hole (thinner wire or a larger core)".into(),
        Problem::Overfull { fill, max } => format!("Window fill {:.0} % above the {:.0} % limit", fill * 100.0, max * 100.0),
        Problem::LowInductance { vin, l, target } => {
            format!("Inductance at full load {} below the target {} at Vin {vin} V (more turns)", eng(*l, "H"), eng(*target, "H"))
        }
        Problem::LowPermeability { vin, mu, min } => format!(
            "Permeability at the peak current {:.0} % of µi at Vin {vin} V (AL at its tolerance minimum), below {:.0} %: a lower-µ material or a larger core",
            mu * 100.0,
            min * 100.0
        ),
        Problem::Saturation { vin, b_pk, bsat } => format!("B peak {:.0} mT above Bsat {:.0} mT at Vin {vin} V", b_pk * 1e3, bsat * 1e3),
        Problem::NoThermalEquilibrium { vin } => format!("No thermal equilibrium at Vin {vin} V (runaway)"),
        Problem::TooHot { vin, rise, max } => format!("Too hot at Vin {vin} V: rise {rise:.0} K, {max:.0} K allowed"),
        Problem::AboveTmax { vin, t, t_max } => format!("{t:.0} °C at Vin {vin} V, above the material's {t_max:.0} °C"),
    }
}

impl App {
    /// The library's powder materials and toroids, again (after a library change).
    pub(crate) fn reload_powder(&mut self) {
        let db = self.db.as_ref().map(|d| d.borrow());
        let p = &mut self.ind_powder;
        p.materials = db.as_ref().and_then(|d| d.powder_materials().ok()).map(|v| v.into_iter().map(|(m, _)| m).collect()).unwrap_or_default();
        p.cores = db.as_ref().and_then(|d| d.powder_cores().ok()).map(|v| v.into_iter().map(|(c, _)| c).collect()).unwrap_or_default();
        p.list = None;
        p.problems = None;
    }

    /// Follow the suggestion for the chosen core and material, and refresh the checks, when anything they depend on
    /// changed (called every frame).
    pub(crate) fn sync_powder(&mut self) {
        let (s, ideal, l) = (self.ni_spec(), self.ni_spec_ideal(), self.out_l());
        let p = &mut self.ind_powder;
        let Some(b) = &p.build else {
            p.problems = None;
            return;
        };
        let fk = p.key(&ideal, l, false);
        if p.follow && p.followed.as_ref() != Some(&fk) {
            // Turns and wire for the new requirements or settings (from the ideal stage, L5).
            let t = p.template(b.core.clone(), b.material.clone());
            if let Some(nb) = powder::suggest(&ideal, &t, &b.core, &b.material, l) {
                p.build = Some(nb);
            }
            p.followed = Some(fk);
        }
        let key = p.key(&s, l, true);
        if p.problems.as_ref().is_none_or(|(k, _)| *k != key) {
            let v = p.build.as_ref().map(|b| powder::check(&s, b, l).iter().map(problem_text).collect()).unwrap_or_default();
            p.problems = Some((key, v));
        }
    }

    pub(crate) fn powder_problems(&self) -> Vec<String> {
        match (&self.ind_powder.build, &self.ind_powder.problems) {
            (None, _) => vec!["No powder core chosen".into()],
            (Some(_), Some((_, v))) => v.clone(),
            (Some(b), None) => powder::check(&self.ni_spec(), b, self.out_l()).iter().map(problem_text).collect(),
        }
    }

    pub(crate) fn powder_tab(&mut self, ui: &mut egui::Ui) {
        if self.ind_powder.cores.is_empty() || self.ind_powder.materials.is_empty() {
            self.reload_powder();
        }
        ui.add_space(4.0);
        // Suggestions and the candidate list come from the ideal stage, as in `sync_powder` (L5); `s` (with the
        // fed-back losses) only evaluates the chosen build.
        let (s, ideal) = (self.ni_spec(), self.ni_spec_ideal());
        let l = self.out_l();
        let p = &mut self.ind_powder;
        ui.horizontal_wrapped(|ui| {
            ui.label("Ambient");
            ui.add(crate::typed(&mut p.ambient).suffix(" °C"));
            ui.label("Max. rise");
            ui.add(crate::typed(&mut p.rise_max).range(1.0..=200.0).suffix(" K"));
            ui.separator();
            let mut mu = p.min_mu * 100.0;
            ui.label("Lowest µ at the peak").help("Permeability at the peak current (AL at its tolerance minimum) as a share of µi; about half is a common rule (GUESS)");
            if ui.add(crate::typed(&mut mu).range(5.0..=100.0).suffix(" %")).changed() {
                p.min_mu = mu / 100.0;
            }
            let mut fill = p.max_fill * 100.0;
            ui.label("Max. window fill").help("Insulated wire area over the hole area; about 40-50 % is what toroid winding reaches (GUESS)");
            if ui.add(crate::typed(&mut fill).range(5.0..=90.0).suffix(" %")).changed() {
                p.max_fill = fill / 100.0;
            }
            ui.label("Strands");
            ui.add(crate::typed(&mut p.strands).range(1..=50));
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Smallest core that fits").help(SMALLEST_HELP).clicked() {
                p.smallest(&s, &ideal, l);
            }
            ui.add(crate::typed(&mut p.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(MARGIN_HELP);
            ui.add(crate::typed(&mut p.max_strands).range(1..=12).prefix("strands up to ")).on_hover_text(STRANDS_HELP);
            if !p.note.is_empty() {
                ui.weak(&p.note);
            }
        });
        let key = p.key(&ideal, l, false);
        if p.list.as_ref().is_none_or(|(k, _)| *k != key) {
            let t = p.template(Toroid::from_dimensions("", "", 2.0, 1.0, 1.0), p.materials.first().cloned().unwrap_or_else(|| powder::example_materials().remove(0)));
            let v = powder::candidates(&ideal, &t, &p.cores, &p.materials, l);
            p.list = Some((key, v));
        }
        let list = p.list.as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
        let mut chosen: Option<Build> = None;
        ui.label(format!("Cores for {} at full load (tab 2's inductance), turns and wire suggested:", eng(l, "H")));
        if list.is_empty() {
            ui.label("No toroid and powder material in the library reaches it. Add them in File → Component library… → Powder materials / Toroids (by hand or from CSV files).");
        } else {
            ui.small("Ranked: without problems first, then the smallest core, then the lower loss of Vin min and Vin max at full load.");
            egui::ScrollArea::vertical().id_salt("powder-list").max_height(220.0).show(ui, |ui| {
                egui::Grid::new("powder-list-grid").striped(true).show(ui, |ui| {
                    for h in ["", "Core", "Material", "Turns", "Wire", "µ at peak", "Loss", "Rise", "Fill", "Checks"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for c in &list {
                        let b = &c.build;
                        let is_used = p.build.as_ref().is_some_and(|u| u.core.name == b.core.name && u.material.name == b.material.name);
                        if ui.add_enabled(!is_used, egui::Button::new(if is_used { "Used" } else { "Use" })).clicked() {
                            chosen = Some(b.clone());
                        }
                        ui.label(&b.core.name).help(format!("{} · OD {:.1} × ID {:.1} × HT {:.1} mm", b.core.maker, b.core.od * 1e3, b.core.id * 1e3, b.core.ht * 1e3));
                        ui.label(&b.material.name);
                        ui.monospace(b.wire.turns.to_string());
                        ui.monospace(wire_text(&b.wire));
                        let w = &c.worst;
                        ui.monospace(format!("{:.0} %", w.mu_pk * 100.0));
                        ui.monospace(eng(w.p_total, "W"));
                        ui.monospace(format!("{:.0} K", w.t - b.ambient));
                        ui.monospace(format!("{:.0} %", w.winding.fill * 100.0));
                        if c.problems.is_empty() {
                            ui.colored_label(crate::ok_green(ui), "✔");
                        } else {
                            let text: Vec<String> = c.problems.iter().map(problem_text).collect();
                            ui.colored_label(egui::Color32::RED, format!("⚠ {}", c.problems.len())).help(text.join("\n"));
                        }
                        ui.end_row();
                    }
                });
            });
        }
        if let Some(b) = chosen {
            p.build = Some(b);
            p.follow = true;
            p.followed = Some(p.key(&ideal, l, false));
        }
        ui.separator();
        let Some(mut b) = p.build.clone() else {
            ui.label("Pick a core with Use.");
            return;
        };
        ui.heading(format!("{} in {}", b.core.name, b.material.name));
        let mut edited = false;
        ui.horizontal(|ui| {
            ui.label("Turns");
            edited |= ui.add(crate::typed(&mut b.wire.turns).range(1..=2000)).changed();
            ui.label("Wire Ø");
            let mut d = b.wire.d * 1e3;
            if ui.add(crate::typed(&mut d).range(0.05..=6.0).suffix(" mm").max_decimals(3)).changed() {
                b.wire.d = d * 1e-3;
                edited = true;
            }
            ui.label("Strands");
            edited |= ui.add(crate::typed(&mut b.wire.strands).range(1..=50)).changed();
            let was = p.follow;
            ui.checkbox(&mut p.follow, "Follow the suggestion").help("Turns and wire track the suggestion for this core and material; editing one switches this off");
            if p.follow && !was {
                let t = p.template(b.core.clone(), b.material.clone());
                if let Some(nb) = powder::suggest(&ideal, &t, &b.core, &b.material, l) {
                    b = nb;
                }
                p.followed = Some(p.key(&ideal, l, false));
            }
        });
        if edited {
            p.follow = false;
        }
        // The user's settings apply to the chosen build too.
        b.ambient = p.ambient;
        b.rise_max = p.rise_max;
        b.min_mu = p.min_mu;
        b.max_fill = p.max_fill;
        p.build = Some(b.clone());
        let e = powder::evaluate(&s, &b, self.out_vin(self.vin), self.load);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("At Vin {} V, {:.0} % load", self.vin, self.load * 100.0));
            egui::Grid::new("powder-res").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, v: String, h: &str| {
                    ui.label(a).help(h);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("L without bias", eng(e.l0, "H"), "AL·N², AL = µ0·µi·Ae/le");
                row("L the stage sees", eng(e.l, "H"), "The chord of L(I) over the current swing");
                row("I peak / ripple", format!("{} / {}", eng(e.point.inductor.max, "A"), eng(e.point.inductor.max - if e.point.ccm { e.point.inductor.min } else { 0.0 }, "A")), "");
                row("H at the peak", format!("{:.0} A/m ({:.1} Oe)", e.h_pk, e.h_pk / OE), "N·I/le");
                row("µ at the peak", format!("{:.0} % of µi", e.mu_pk * 100.0), "From the material's roll-off fit");
                row("B peak / swing", format!("{:.0} / {:.0} mT", e.b_pk * 1e3, e.delta_b * 1e3), "Flux linkage over N·Ae");
                row("Core loss", eng(e.p_core, "W"), "Material fit k·B^x·f^y at half the swing, times Ve");
                row("Copper loss", format!("{} (Rdc {}, FR {:.2})", eng(e.p_cu, "W"), eng(e.rdc, "Ω"), e.fr), "DC with Rdc, ripple with FR·Rdc (FR from Dowell's formula for the layers on the toroid), at the winding temperature");
                row("Total loss", eng(e.p_total, "W"), "");
                row(
                    "Temperature",
                    if e.converged { format!("{:.0} °C (rise {:.0} K)", e.t, e.t - b.ambient) } else { "runaway".into() },
                    "Rise = (P[mW] / A[cm²])^0.833 with the wound surface area (natural convection; estimate)",
                );
                let wd = &e.winding;
                row("Window fill / layers", format!("{:.0} % / {}", wd.fill * 100.0, wd.layers.map_or("does not fit".into(), |n| n.to_string())), "Insulated wire area over the hole; layers on the inside");
                row("Wound OD × height", format!("{:.1} × {:.1} mm", wd.od * 1e3, wd.ht * 1e3), "Own winding model (estimate)");
                row("Wire length", format!("{:.2} m", wd.length), "");
            });
            let ui = &mut cols[1];
            ui.strong("Inductance against current");
            curve_plot(ui, &b, e.point.inductor.max, l);
        });
        ui.separator();
        let problems = powder::check(&s, &b, l);
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for t in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", problem_text(t)));
        }
    }
}

fn wire_text(w: &Wire) -> String {
    if w.strands > 1 { format!("{} × {:.2} mm", w.strands, w.d * 1e3) } else { format!("{:.2} mm", w.d * 1e3) }
}

/// L(I) of the build (nominal and with the AL at its tolerance minimum), with the peak current and the target.
fn curve_plot(ui: &mut egui::Ui, b: &Build, i_pk: f64, target: f64) {
    let i_end = i_pk * 2.0 + 1e-3;
    let tol = b.material.tol.clamp(0.0, 0.9);
    let pts = |scale: f64| (0..=100).map(|k| i_end * k as f64 / 100.0).map(|i| [i, b.l_at(i) * scale * 1e6]).collect::<Vec<_>>();
    plot_frame("powder-curve", egui::Id::unique("powder-curve-link"), 200.0, "I (A)", "L (µH)").show(ui, |pl| {
        pl.line(Line::new("L nominal", pts(1.0)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("L at −tolerance", pts(1.0 - tol)).color(winding_colour(0)).width(1.0).style(LineStyle::dashed_loose()).allow_band(false));
        pl.hline(HLine::new("target (tab 2)", target * 1e6).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
        pl.vline(VLine::new("I peak", i_pk).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(app: &mut App, ctx: &egui::Context) {
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.sync_powder();
                    app.powder_tab(ui);
                });
            });
            out.textures_delta.clear();
        }
    }

    /// "Smallest core that fits": the pick passes every check, stays put while following (the suggestion is the
    /// search's own), and the strands box takes the count found.
    #[test]
    fn smallest_core_applies_and_stays() {
        let mut app = App::new(None);
        app.ind_powder.materials = powder::example_materials();
        app.ind_powder.cores = powder::example_cores();
        app.ind_powder.on = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx);
        let (s, ideal, l) = (app.ni_spec(), app.ni_spec_ideal(), app.out_l());
        app.ind_powder.smallest(&s, &ideal, l);
        assert!(app.ind_powder.build.is_some(), "{}", app.ind_powder.note);
        assert!(app.ind_powder.note.contains("smallest of 3"), "{}", app.ind_powder.note);
        let picked = app.ind_powder.build.clone();
        draw(&mut app, &ctx);
        assert_eq!(app.ind_powder.build, picked, "following the suggestion moved the pick");
        assert!(app.powder_problems().is_empty(), "{:?}", app.powder_problems());
        // An empty library finds nothing and leaves the build alone.
        app.ind_powder.cores.clear();
        app.ind_powder.smallest(&s, &ideal, l);
        assert!(app.ind_powder.note.starts_with("No toroid"), "{}", app.ind_powder.note);
        assert_eq!(app.ind_powder.build, picked);
    }
}
