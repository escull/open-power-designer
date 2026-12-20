// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 3 for the boost PFC, "Design on a powder core" and "Use a part" (slice 4): the buck family's two choices
//! (`inductor_powder_tab`, `inductor_part_tab`) with the PFC's line-cycle current (`opd_core::pfc_powder`,
//! `opd_core::pfc_part`). The choices themselves (`ind_powder`, `ind_part`) are the buck family's and are saved with the
//! project; the lists and checks are cached here because one evaluation runs the swinging inductance over the whole
//! half line cycle.

use eframe::egui;
use egui_plot::{HLine, Line, LineStyle, Points, VLine};
use opd_core::inductor_part::{Part, Swing};
use opd_core::magnetics::Wire;
use opd_core::pfc;
use opd_core::pfc_part as ppart;
use opd_core::pfc_powder as ppow;
use opd_core::powder::{self, Build, Toroid, OE};

use crate::help::Help;
use crate::{eng, plot_frame, winding_colour, App};

/// What a cached result depends on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Key {
    spec: pfc::Spec,
    l: f64,
    template: (f64, f64, f64, f64, u32),
    build: Option<Build>,
    part: Option<Part>,
    range: (f64, f64),
    n_parts: usize,
}

/// The cached lists and checks of the two choices (not saved).
#[derive(Debug, Clone, Default)]
pub(crate) struct Cache {
    powder_list: Option<(Key, Vec<ppow::Candidate>)>,
    powder_problems: Option<(Key, Vec<String>)>,
    powder_followed: Option<Key>,
    part_list: Option<(Key, Vec<ppart::Candidate>)>,
    part_problems: Option<(Key, Vec<String>)>,
}

fn powder_problem_text(p: &ppow::Problem) -> String {
    use ppow::Problem as P;
    match p {
        P::NoFit => "The turns do not fit through the core's hole (thinner wire or a larger core)".into(),
        P::Overfull { fill, max } => format!("Window fill {:.0} % above the {:.0} % limit", fill * 100.0, max * 100.0),
        P::RippleHigh { vac, ripple, target } => format!(
            "Inductor ripple {:.0} % of the peak line current at line {vac} V, above the target {:.0} % (the inductance falls with the current: more turns, or another material)",
            ripple * 100.0,
            target * 100.0
        ),
        P::LowPermeability { vac, mu, min } => format!(
            "Permeability at the peak current {:.0} % of µi at line {vac} V (AL at its tolerance minimum), below {:.0} %: a lower-µ material or a larger core",
            mu * 100.0,
            min * 100.0
        ),
        P::Saturation { vac, b_pk, bsat } => format!("B peak {:.0} mT above Bsat {:.0} mT at line {vac} V", b_pk * 1e3, bsat * 1e3),
        P::NoThermalEquilibrium { vac } => format!("No thermal equilibrium at line {vac} V (runaway)"),
        P::TooHot { vac, rise, max } => format!("Too hot at line {vac} V: rise {rise:.0} K, {max:.0} K allowed"),
        P::AboveTmax { vac, t, t_max } => format!("{t:.0} °C at line {vac} V, above the material's {t_max:.0} °C"),
    }
}

fn part_problem_text(p: &ppart::Problem) -> String {
    use ppart::Problem as P;
    match p {
        P::AboveIsat { vac, i_pk, isat } => {
            format!("Peak current {} above Isat {} at line {vac} V (with the inductance at its tolerance minimum)", eng(*i_pk, "A"), eng(*isat, "A"))
        }
        P::AboveIrms { vac, i_rms, irms } => format!("RMS current {} above the rated {} at line {vac} V", eng(*i_rms, "A"), eng(*irms, "A")),
        P::TooHot { vac, t, t_max } => format!("{t:.0} °C at line {vac} V, above the part's {t_max:.0} °C"),
        P::LowSrf { srf } => format!("Self-resonance {} below {:.0} × the switching frequency (rule of thumb)", eng(*srf, "Hz"), opd_core::inductor_part::SRF_MARGIN),
    }
}

impl App {
    fn pfc_powder_key(&self, with_build: bool) -> Key {
        let p = &self.ind_powder;
        Key {
            spec: self.pfc_spec(),
            l: self.pfc.l,
            template: (p.ambient, p.rise_max, p.min_mu, p.max_fill, p.strands),
            build: if with_build { p.build.clone() } else { None },
            part: None,
            range: (0.0, 0.0),
            n_parts: 0,
        }
    }

    pub(crate) fn pfc_powder_template(&self, core: Toroid, material: powder::Material) -> Build {
        let p = &self.ind_powder;
        Build { core, material, wire: Wire::new(1, 0.5e-3, p.strands.max(1)), ambient: p.ambient, rise_max: p.rise_max, min_mu: p.min_mu, max_fill: p.max_fill }
    }

    /// Follow the suggestion for the chosen powder core while following, and refresh the checks, when anything they
    /// depend on changed (called every frame in powder mode).
    pub(crate) fn sync_pfc_powder(&mut self) {
        let fk = self.pfc_powder_key(false);
        let (s, l, r) = (self.pfc_spec(), self.pfc.l, self.pfc_spec().ripple);
        let Some(b) = self.ind_powder.build.clone() else {
            self.pfc_cache.powder_problems = None;
            return;
        };
        if self.ind_powder.follow && self.pfc_cache.powder_followed.as_ref() != Some(&fk) {
            let t = self.pfc_powder_template(b.core.clone(), b.material.clone());
            if let Some(nb) = ppow::suggest(&s, &t, &b.core, &b.material, l, r) {
                self.ind_powder.build = Some(nb);
            }
            self.pfc_cache.powder_followed = Some(fk);
        }
        let key = self.pfc_powder_key(true);
        if self.pfc_cache.powder_problems.as_ref().is_none_or(|(k, _)| *k != key) {
            let v = self.ind_powder.build.as_ref().map(|b| ppow::check(&s, b, r).iter().map(powder_problem_text).collect()).unwrap_or_default();
            self.pfc_cache.powder_problems = Some((key, v));
        }
    }

    /// The smallest toroid whose suggested turns and wire pass every check (ripple target included), applied while
    /// following; the outcome goes to the note.
    pub(crate) fn pfc_smallest_powder(&mut self, s: &pfc::Spec, l: f64, ripple: f64) {
        let first = self.ind_powder.materials.first().cloned().unwrap_or_else(|| powder::example_materials().remove(0));
        let t = self.pfc_powder_template(Toroid::from_dimensions("", "", 2.0, 1.0, 1.0), first);
        let p = &self.ind_powder;
        let found = ppow::smallest(s, &t, &p.cores, &p.materials, l, ripple, p.margin_pct / 100.0, p.max_strands);
        let n = p.cores.len();
        match found {
            Some(f) => {
                self.ind_powder.note = f.note(n);
                self.ind_powder.strands = f.strands;
                self.ind_powder.build = Some(f.build);
                self.ind_powder.follow = true;
                self.pfc_cache.powder_followed = Some(self.pfc_powder_key(false));
            }
            None => self.ind_powder.note = "No toroid and material in the library passes every check; add cores, relax the limits or change the requirements".into(),
        }
    }

    pub(crate) fn pfc_powder_problems(&self) -> Vec<String> {
        match (&self.ind_powder.build, &self.pfc_cache.powder_problems) {
            (None, _) => vec!["No powder core chosen".into()],
            (Some(_), Some((_, v))) => v.clone(),
            (Some(b), None) => ppow::check(&self.pfc_spec(), b, self.pfc_spec().ripple).iter().map(powder_problem_text).collect(),
        }
    }

    fn pfc_part_key(&self) -> Key {
        let c = &self.ind_part;
        let sugg = self.pfc_suggest_l();
        Key {
            spec: self.pfc_spec(),
            l: sugg,
            template: (c.ambient, 0.0, 0.0, 0.0, 0),
            build: None,
            part: c.part.clone(),
            range: (c.l_lo, c.l_hi),
            n_parts: c.list.len(),
        }
    }

    pub(crate) fn pfc_part_problems(&mut self) -> Vec<String> {
        let Some(p) = self.ind_part.part.clone() else { return vec!["No inductor part chosen".into()] };
        let key = self.pfc_part_key();
        if self.pfc_cache.part_problems.as_ref().is_none_or(|(k, _)| *k != key) {
            let v = ppart::check(&self.pfc_spec(), &p, self.ind_part.ambient).iter().map(part_problem_text).collect();
            self.pfc_cache.part_problems = Some((key, v));
        }
        self.pfc_cache.part_problems.as_ref().map(|(_, v)| v.clone()).unwrap_or_default()
    }

    /// Cached problems of the part for the read-only callers (status, summary): empty until the tab computed them.
    pub(crate) fn pfc_part_problems_cached(&self) -> Vec<String> {
        match (&self.ind_part.part, &self.pfc_cache.part_problems) {
            (None, _) => vec!["No inductor part chosen".into()],
            (Some(_), Some((_, v))) => v.clone(),
            (Some(p), None) => ppart::check(&self.pfc_spec(), p, self.ind_part.ambient).iter().map(part_problem_text).collect(),
        }
    }

    pub(crate) fn pfc_powder_tab(&mut self, ui: &mut egui::Ui) {
        if self.ind_powder.cores.is_empty() || self.ind_powder.materials.is_empty() {
            self.reload_powder();
        }
        ui.add_space(4.0);
        let s = self.pfc_spec();
        let (l, ripple) = (self.pfc.l, s.ripple);
        let vac = self.pfc.view_vac;
        {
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
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Smallest core that fits").help(format!("{} Searches by the ripple target; each size is evaluated over the line cycle, so it can take a few seconds.", crate::inductor_powder_tab::SMALLEST_HELP)).clicked() {
                self.pfc_smallest_powder(&s, l, ripple);
            }
            let p = &mut self.ind_powder;
            ui.add(crate::typed(&mut p.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(crate::inductor_powder_tab::MARGIN_HELP);
            ui.add(crate::typed(&mut p.max_strands).range(1..=12).prefix("strands up to ")).on_hover_text(crate::inductor_powder_tab::STRANDS_HELP);
            if !p.note.is_empty() {
                crate::inductor_tab::show_note(ui, &p.note);
            }
        });
        let key = self.pfc_powder_key(false);
        let have = self.pfc_cache.powder_list.as_ref().is_some_and(|(k, _)| *k == key);
        ui.horizontal(|ui| {
            let label = if have { "Rank the library's cores again" } else { "Rank the library's cores" };
            if ui.button(label).help("Finds the turns and wire of every toroid × powder material for the ripple target and checks each: takes a few seconds").clicked() {
                let p = &self.ind_powder;
                let first = p.materials.first().cloned().unwrap_or_else(|| powder::example_materials().remove(0));
                let t = self.pfc_powder_template(Toroid::from_dimensions("", "", 2.0, 1.0, 1.0), first);
                let v = ppow::candidates(&s, &t, &self.ind_powder.cores, &self.ind_powder.materials, l, ripple);
                self.pfc_cache.powder_list = Some((key.clone(), v));
            } else if !have && self.pfc_cache.powder_list.is_some() {
                ui.weak("(the list is out of date: requirements or settings changed)");
            } else if !have {
                ui.weak("(not ranked yet)");
            }
        });
        let list = self.pfc_cache.powder_list.as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
        let mut chosen: Option<Build> = None;
        ui.label(format!(
            "Cores for the ripple target ({:.0} % of the peak line current, tab 1), turns and wire suggested; tab 2's {} sets the turns to start from:",
            ripple * 100.0,
            eng(l, "H")
        ));
        if list.is_empty() && self.pfc_cache.powder_list.is_none() {
            ui.label("Press \"Rank the library's cores\" for the whole list, or \"Smallest core that fits\" for the first that passes.");
        } else if list.is_empty() {
            ui.label("No toroid and powder material in the library reaches it. Add them in File → Component library… → Powder materials / Toroids (by hand or from CSV files).");
        } else {
            ui.small("Ranked: without problems first, then the smallest core, then the lower loss of the two line ends at full load.");
            egui::ScrollArea::vertical().id_salt("pfc-powder-list").max_height(220.0).show(ui, |ui| {
                egui::Grid::new("pfc-powder-list-grid").striped(true).show(ui, |ui| {
                    for h in ["", "Core", "Material", "Turns", "Wire", "µ at peak", "Loss", "Rise", "Fill", "Checks"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for c in &list {
                        let b = &c.build;
                        let is_used = self.ind_powder.build.as_ref().is_some_and(|u| u.core.name == b.core.name && u.material.name == b.material.name);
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
                            let text: Vec<String> = c.problems.iter().map(powder_problem_text).collect();
                            ui.colored_label(egui::Color32::RED, format!("⚠ {}", c.problems.len())).help(text.join("\n"));
                        }
                        ui.end_row();
                    }
                });
            });
        }
        if let Some(b) = chosen {
            self.ind_powder.build = Some(b);
            self.ind_powder.follow = true;
            self.pfc_cache.powder_followed = Some(self.pfc_powder_key(false));
        }
        ui.separator();
        let Some(mut b) = self.ind_powder.build.clone() else {
            ui.label("Pick a core with Use.");
            return;
        };
        ui.heading(format!("{} in {}", b.core.name, b.material.name));
        let mut edited = false;
        let mut refollow = false;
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
            let was = self.ind_powder.follow;
            ui.checkbox(&mut self.ind_powder.follow, "Follow the suggestion").help("Turns and wire track the suggestion for this core and material; editing one switches this off");
            refollow = self.ind_powder.follow && !was;
        });
        if edited {
            self.ind_powder.follow = false;
        }
        if refollow {
            let t = self.pfc_powder_template(b.core.clone(), b.material.clone());
            if let Some(nb) = ppow::suggest(&s, &t, &b.core, &b.material, l, ripple) {
                b = nb;
            }
            self.pfc_cache.powder_followed = Some(self.pfc_powder_key(false));
        }
        let p = &self.ind_powder;
        (b.ambient, b.rise_max, b.min_mu, b.max_fill) = (p.ambient, p.rise_max, p.min_mu, p.max_fill);
        self.ind_powder.build = Some(b.clone());
        let e = ppow::evaluate(&s, &b, vac);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("At line {vac:.0} V, full load"));
            egui::Grid::new("pfc-powder-res").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, v: String, h: &str| {
                    ui.label(a).help(h);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("L without bias", eng(e.l0, "H"), "AL·N², AL = µ0·µi·Ae/le");
                row("L at the peak current", eng(e.l_min, "H"), "The smallest chord inductance of the line cycle");
                row("I peak / ripple pp", format!("{} / {} ({:.0} %)", eng(e.op.inductor.max, "A"), eng(e.op.ripple_pp, "A"), 100.0 * e.op.ripple_pp / e.op.ipk), "Ripple as a share of the peak line current (largest of the cycle)");
                row("H at the peak", format!("{:.0} A/m ({:.1} Oe)", e.h_pk, e.h_pk / OE), "N·I/le");
                row("µ at the peak", format!("{:.0} % of µi", e.mu_pk * 100.0), "From the material's roll-off fit");
                row("B peak / largest swing", format!("{:.0} / {:.0} mT", e.b_pk * 1e3, e.delta_b * 1e3), "Flux linkage over N·Ae");
                row("Core loss (line-cycle mean)", eng(e.p_core, "W"), "Material fit k·B^x·f^y at half the swing of each period, times Ve, averaged over the half cycle");
                row("Copper loss", format!("{} (Rdc {}, FR {:.2})", eng(e.p_cu, "W"), eng(e.rdc, "Ω"), e.fr), "Line-frequency current at Rdc, ripple at FR·Rdc (FR from Dowell's formula for the layers on the toroid), at the winding temperature");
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
            powder_curve_plot(ui, &b, e.op.inductor.max, l);
        });
        ui.separator();
        let problems = self.pfc_powder_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (line min and max, full load)");
        }
        for t in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }

    pub(crate) fn pfc_part_tab(&mut self, ui: &mut egui::Ui) {
        if self.ind_part.list.is_empty() {
            self.reload_parts();
        }
        ui.add_space(4.0);
        let s = self.pfc_spec();
        let sugg = self.pfc_suggest_l();
        let vac = self.pfc.view_vac;
        {
            let c = &mut self.ind_part;
            ui.horizontal(|ui| {
                ui.label("Nominal L from");
                let mut lo = c.l_lo * 100.0;
                if ui.add(crate::typed(&mut lo).suffix(" %").range(10.0..=100.0)).changed() {
                    c.l_lo = lo / 100.0;
                }
                ui.label("to");
                let mut hi = c.l_hi * 100.0;
                if ui.add(crate::typed(&mut hi).suffix(" %").range(100.0..=1000.0)).changed() {
                    c.l_hi = hi / 100.0;
                }
                ui.label(format!("of the suggested {} (tab 2).", eng(sugg, "H")));
                ui.separator();
                ui.label("Ambient");
                ui.add(crate::typed(&mut c.ambient).suffix(" °C"));
            });
        }
        let key = self.pfc_part_key();
        if self.pfc_cache.part_list.as_ref().is_none_or(|(k, _)| *k != key) {
            let c = &self.ind_part;
            let v = ppart::candidates(&s, &c.list, (c.l_lo * sugg, c.l_hi * sugg), c.ambient);
            self.pfc_cache.part_list = Some((key, v));
        }
        let list = self.pfc_cache.part_list.as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
        let mut best: Option<Part> = None;
        ui.horizontal_wrapped(|ui| {
            let c = &mut self.ind_part;
            let range = (c.l_lo * sugg, c.l_hi * sugg);
            if ui.button("Best part that fits").on_hover_text(crate::inductor_part_tab::BEST_HELP).clicked() {
                match ppart::best_part(&s, &c.list, range, c.ambient, c.margin_pct / 100.0) {
                    Some(i) => {
                        c.note = format!("{}: lowest loss of the parts in range that pass", c.list[i].name);
                        best = Some(c.list[i].clone());
                    }
                    None => c.note = "No part in the range passes every check; widen the range or lower the margin".into(),
                }
            }
            ui.add(crate::typed(&mut c.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(crate::inductor_part_tab::MARGIN_HELP);
            if !c.note.is_empty() {
                crate::inductor_tab::show_note(ui, &c.note);
            }
        });
        let c = &self.ind_part;
        let mut chosen: Option<Part> = best;
        if list.is_empty() {
            ui.label(format!(
                "No part in the library between {} and {}. Add parts in File → Component library… → Inductors (by hand or from a CSV file), or widen the range.",
                eng(c.l_lo * sugg, "H"),
                eng(c.l_hi * sugg, "H")
            ));
        } else {
            ui.small("Ranked: parts without problems first, then by the larger loss of the two line ends at full load.");
            egui::ScrollArea::vertical().id_salt("pfc-part-list").max_height(220.0).show(ui, |ui| {
                egui::Grid::new("pfc-part-list-grid").striped(true).show(ui, |ui| {
                    for h in ["", "Part", "Maker", "L", "Isat", "Irms", "DCR", "Loss", "Temp.", "Checks"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for cand in &list {
                        let p = &c.list[cand.index];
                        let is_used = c.part.as_ref().is_some_and(|u| u.name == p.name);
                        if ui.add_enabled(!is_used, egui::Button::new(if is_used { "Used" } else { "Use" })).clicked() {
                            chosen = Some(p.clone());
                        }
                        ui.label(&p.name).help(&p.size);
                        ui.label(&p.maker);
                        ui.monospace(eng(p.l, "H"));
                        ui.monospace(eng(p.isat, "A"));
                        ui.monospace(eng(p.irms, "A"));
                        ui.monospace(eng(p.dcr, "Ω"));
                        let w = &cand.worst;
                        ui.monospace(if w.p_core.is_some() { eng(w.p_total, "W") } else { format!("{} + core?", eng(w.p_total, "W")) });
                        ui.monospace(w.t.map_or("–".into(), |t| format!("{t:.0} °C")));
                        if cand.problems.is_empty() {
                            ui.colored_label(crate::ok_green(ui), "✔");
                        } else {
                            let text: Vec<String> = cand.problems.iter().map(part_problem_text).collect();
                            ui.colored_label(egui::Color32::RED, format!("⚠ {}", cand.problems.len())).help(text.join("\n"));
                        }
                        ui.end_row();
                    }
                });
            });
        }
        if let Some(p) = chosen {
            // Tab 2 follows the part's nominal inductance.
            (self.pfc.l, self.pfc.follow) = (p.l, false);
            self.ind_part.part = Some(p);
        }
        ui.separator();
        let Some(p) = self.ind_part.part.clone() else {
            ui.label("Pick a part with Use.");
            return;
        };
        let ambient = self.ind_part.ambient;
        let e = ppart::evaluate(&s, &p, vac, ambient);
        ui.heading(&p.name);
        ui.small(format!("{} {} · tab 2 uses its nominal {}", p.maker, p.size, eng(p.l, "H")));
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("At line {vac:.0} V, full load"));
            egui::Grid::new("pfc-part-res").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, v: String, h: &str| {
                    ui.label(a).help(h);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("L at the peak current", eng(e.op.l_min, "H"), "The smallest chord of the part's L(I) curve over the line cycle (nominal part)");
                row("I peak / ripple pp", format!("{} / {} ({:.0} %)", eng(e.i_pk, "A"), eng(e.ripple, "A"), 100.0 * e.ripple / e.op.ipk), "Ripple as a share of the peak line current (largest of the cycle)");
                row("I rms", eng(e.i_rms, "A"), "");
                row("Copper loss (DC, hot)", eng(e.p_cu, "W"), "DCR typical, raised with the copper temperature; AC winding loss is not in datasheets and is left out");
                row("Core loss", e.p_core.map_or("not given".into(), |x| eng(x, "W")), "From the part's loss law P = k·f^a·ΔI^b, averaged over the line cycle with each period's ripple");
                row("Total loss", eng(e.p_total, "W"), "");
                row("Thermal resistance", e.rth.map_or("–".into(), |r| format!("{r:.1} K/W")), "Estimate (GUESS): the rated rise over the DC loss at the rated Irms");
                row("Temperature", e.t.map_or("–".into(), |t| format!("{t:.0} °C (rise {:.0} K)", t - ambient)), "Ambient plus loss × the thermal resistance above");
            });
            ui.add_space(6.0);
            egui::Grid::new("pfc-part-corners").num_columns(4).striped(true).show(ui, |ui| {
                for h in ["Line (full load)", "I peak (L −tol)", "Isat", "I rms / Irms"] {
                    ui.strong(h);
                }
                ui.end_row();
                for v in [s.vac_min, s.vac_max] {
                    let low = pfc::operate_swing(&s, &p, 1.0 - p.tol.clamp(0.0, 0.9), v);
                    let nom = ppart::evaluate(&s, &p, v, ambient);
                    ui.label(format!("{v} V"));
                    let pk = eng(low.inductor.max, "A");
                    if p.isat > 0.0 && low.inductor.max > p.isat { ui.colored_label(egui::Color32::RED, pk) } else { ui.monospace(pk) };
                    ui.monospace(eng(p.isat, "A"));
                    ui.monospace(format!("{} / {}", eng(nom.i_rms, "A"), eng(p.irms, "A")));
                    ui.end_row();
                }
            });
            let ui = &mut cols[1];
            ui.strong("Inductance against current");
            part_curve_plot(ui, &p, e.i_pk);
        });
        ui.separator();
        let problems = self.pfc_part_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (line min and max, full load)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

fn wire_text(w: &Wire) -> String {
    if w.strands > 1 { format!("{} × {:.2} mm", w.strands, w.d * 1e3) } else { format!("{:.2} mm", w.d * 1e3) }
}

/// L(I) of the build (nominal and with the AL at its tolerance minimum), with the peak current and tab 2's inductance.
fn powder_curve_plot(ui: &mut egui::Ui, b: &Build, i_pk: f64, target: f64) {
    let i_end = i_pk * 2.0 + 1e-3;
    let tol = b.material.tol.clamp(0.0, 0.9);
    let pts = |scale: f64| (0..=100).map(|k| i_end * k as f64 / 100.0).map(|i| [i, b.l_at(i) * scale * 1e6]).collect::<Vec<_>>();
    plot_frame("pfc-powder-curve", egui::Id::unique("pfc-powder-curve-link"), 200.0, "I (A)", "L (µH)").show(ui, |pl| {
        pl.line(Line::new("L nominal", pts(1.0)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("L at −tolerance", pts(1.0 - tol)).color(winding_colour(0)).width(1.0).style(LineStyle::dashed_loose()).allow_band(false));
        pl.hline(HLine::new("tab 2 inductance", target * 1e6).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
        pl.vline(VLine::new("I peak", i_pk).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    });
}

/// L(I) of the part (nominal and at the tolerance minimum), with the peak current and Isat.
fn part_curve_plot(ui: &mut egui::Ui, p: &Part, i_pk: f64) {
    let i_end = [p.isat, i_pk, p.curve.last().map_or(0.0, |c| c.0)].into_iter().fold(0.0, f64::max) * 1.3 + 1e-3;
    let pts = |scale: f64| (0..=100).map(|k| i_end * k as f64 / 100.0).map(|i| [i, p.l_at(i) * scale * 1e6]).collect::<Vec<_>>();
    plot_frame("pfc-part-curve", egui::Id::unique("pfc-part-curve-link"), 200.0, "I (A)", "L (µH)").show(ui, |pl| {
        pl.line(Line::new("L nominal", pts(1.0)).color(winding_colour(0)).width(2.0).allow_band(false));
        pl.line(Line::new("L at −tolerance", pts(1.0 - p.tol)).color(winding_colour(0)).width(1.0).style(LineStyle::dashed_loose()).allow_band(false));
        if !p.curve.is_empty() {
            pl.points(Points::new("datasheet points", p.curve.iter().map(|(i, l)| [*i, l * 1e6]).collect::<Vec<_>>()).radius(3.0).color(winding_colour(1)));
        }
        pl.vline(VLine::new("I peak", i_pk).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
        if p.isat > 0.0 {
            pl.vline(VLine::new("Isat", p.isat).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    fn draw(app: &mut App, ctx: &egui::Context, powder_tab: bool) {
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if powder_tab {
                        app.sync_pfc_powder();
                        app.pfc_powder_tab(ui);
                    } else {
                        app.pfc_part_tab(ui);
                    }
                });
            });
            out.textures_delta.clear();
        }
    }

    /// The PFC's "Smallest core that fits" applies a passing build that stays put while following; "Best part that
    /// fits" draws with its margin box.
    #[test]
    fn smallest_core_and_part_row() {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        app.ind_powder.materials = powder::example_materials();
        app.ind_powder.cores = vec![
            Toroid::from_dimensions("small", "example", 27e-3, 15e-3, 11e-3),
            Toroid::from_dimensions("mid", "example", 40e-3, 24e-3, 15e-3),
            Toroid::from_dimensions("big", "example", 63e-3, 38e-3, 25e-3),
        ];
        app.ind_powder.on = true;
        let ctx = egui::Context::default();
        let (s, l, r) = (app.pfc_spec(), app.pfc.l, app.pfc_spec().ripple);
        app.pfc_smallest_powder(&s, l, r);
        assert!(app.ind_powder.build.is_some(), "{}", app.ind_powder.note);
        assert!(app.ind_powder.note.contains("smallest of 3"), "{}", app.ind_powder.note);
        let picked = app.ind_powder.build.clone();
        draw(&mut app, &ctx, true);
        assert_eq!(app.ind_powder.build, picked, "following the suggestion moved the pick");
        assert!(app.pfc_powder_problems().is_empty(), "{:?}", app.pfc_powder_problems());
        // No library: nothing found, build kept.
        app.ind_powder.cores.clear();
        app.pfc_smallest_powder(&s, l, r);
        assert!(app.ind_powder.note.starts_with("No toroid"), "{}", app.ind_powder.note);
        assert_eq!(app.ind_powder.build, picked);
        // Part tab with the example parts draws.
        app.ind_part.list = opd_core::inductor_part::examples();
        app.ind_part.margin_pct = 10.0;
        app.ind_part.use_part = true;
        draw(&mut app, &ctx, false);
    }
}
