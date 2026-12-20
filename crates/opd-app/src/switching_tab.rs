// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 "Switching": main FET, gate drive, RCD clamp and their losses (`design/flyback_switching.md`); the
//! output rectifiers below them are in `rectifier_tab.rs`.

use std::path::PathBuf;

use eframe::egui;

use crate::help::Help;
use egui_plot::{HLine, Line, LineStyle, VLine};
use opd_core::flyback::{operate, Design, Spec};
use opd_core::library::load_fets;
use opd_core::switching::{self as sw, Fet};

use crate::components::Shared;
use crate::{eng, number, plot_frame, winding_colour, App};

/// Where the leakage inductance for the clamp comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LeakSource {
    /// `magnetics::leakage` on the tab 3 winding build (falls back to % of Lp without magnetics).
    Estimate,
    PercentOfLp,
    Measured,
}

/// Switching-step state: the build, the FET lists to pick from and the leakage inputs.
pub struct Switching {
    pub build: sw::Build,
    /// Library FETs (imports and examples) and the user's own, from the component library.
    pub fets: Vec<Fet>,
    pub source: String,
    pub my_fets: Vec<Fet>,
    /// The component library (`None`: it could not be opened; then the examples and the `--fets` table, read only).
    pub db: Option<Shared>,
    pub message: String,
    pub filter: String,
    pub leak_source: LeakSource,
    pub leak_pct: f64,
    pub leak_measured: f64,
}

impl Switching {
    pub fn new(lp: f64, db: Option<Shared>) -> Self {
        let mut s = Switching {
            build: sw::Build::new(Fet::example(), lp),
            fets: Vec::new(),
            source: String::new(),
            my_fets: Vec::new(),
            db,
            message: String::new(),
            filter: String::new(),
            leak_source: LeakSource::Estimate,
            leak_pct: 1.0,
            leak_measured: 10e-6,
        };
        s.reload();
        s
    }

    /// Read the FET lists again (after an edit here or in the library window).
    pub fn reload(&mut self) {
        let Some(db) = &self.db else {
            self.fets = vec![Fet::example(), opd_core::rectifier::example_sr_fet()];
            self.source = match fets_file().map(|p| load_fets(&p).map(|v| (p, v))) {
                Some(Ok((_, v))) => {
                    let s = format!("{} FETs from the FET table", v.len());
                    self.fets.extend(v);
                    s
                }
                Some(Err(e)) => e,
                None => "No FET table found (--fets <file> or OPD_FETS)".into(),
            };
            self.message = "No component library: your FETs cannot be saved.".into();
            return;
        };
        match db.borrow().fets() {
            Ok(all) => {
                let (mine, lib): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, src)| src == opd_db::SOURCE_USER);
                self.my_fets = mine.into_iter().map(|(f, _)| f).collect();
                self.fets = lib.into_iter().map(|(f, _)| f).collect();
                self.source = format!("{} library FETs (Library window to edit or import)", self.fets.len());
                self.message = format!("{} FET(s) in your list", self.my_fets.len());
            }
            Err(e) => self.message = format!("Library: {e}"),
        }
    }

    fn save_current(&mut self) {
        let fet = self.build.fet.clone();
        self.save_fet(fet);
    }

    /// Saves `fet` to the user's list (the non-isolated and forward tab 4s keep their own build).
    pub(crate) fn save_fet(&mut self, fet: Fet) {
        let Some(db) = self.db.clone() else { return };
        let name = fet.name.trim().to_string();
        if name.is_empty() {
            self.message = "Give the FET a name first.".into();
            return;
        }
        if self.fets.iter().any(|f| f.name == name) {
            self.message = format!("\"{name}\" is a library part: give your copy its own name.");
            return;
        }
        let replaced = self.my_fets.iter().any(|f| f.name == name);
        let result = db.borrow_mut().put_fet(&Fet { name: name.clone(), ..fet }, opd_db::SOURCE_USER);
        self.reload();
        self.message = match result {
            Ok(()) if replaced => format!("Replaced \"{name}\" in your list"),
            Ok(()) => format!("Added \"{name}\" to your list"),
            Err(e) => format!("Not saved: {e}"),
        };
    }

    fn delete_current(&mut self) {
        let Some(db) = self.db.clone() else { return };
        let name = self.build.fet.name.clone();
        let result = db.borrow_mut().delete_fet(&name);
        self.reload();
        self.message = match result {
            Ok(()) => format!("Deleted \"{name}\" from your list"),
            Err(e) => format!("Not deleted: {e}"),
        };
    }
}

/// The FET list: a search box, your saved parts first, then the library (example + imported table).
fn fet_picker(ui: &mut egui::Ui, s: &mut Switching) {
    let current = s.build.fet.name.clone();
    let mut pick: Option<Fet> = None;
    egui::ComboBox::from_id_salt("fet").width(320.0).selected_text(&current).show_ui(ui, |ui| {
        ui.add(egui::TextEdit::singleline(&mut s.filter).hint_text("Search name or package"));
        let q = s.filter.to_lowercase();
        let shown = |f: &&Fet| q.is_empty() || f.name.to_lowercase().contains(&q) || f.package.to_lowercase().contains(&q);
        for (title, list) in [("Your FETs", &s.my_fets), ("Library", &s.fets)] {
            ui.separator();
            ui.weak(title);
            for f in list.iter().filter(shown) {
                let label = format!("{}  ({} V, {}, {})", f.name, f.vds_max, eng(f.rds_on, "Ω"), f.package);
                if ui.selectable_label(current == f.name, label).clicked() {
                    pick = Some(f.clone());
                }
            }
        }
    });
    if let Some(f) = pick {
        s.build.fet = f;
    }
    ui.small(&s.source);
}

/// The FET's datasheet values, editable. Library parts stay as they are: editing one starts a custom copy under a
/// new name.
pub(crate) fn fet_fields(ui: &mut egui::Ui, id: &str, f: &mut Fet, library: &[Fet]) {
    let mut edited = false;
    egui::Grid::new(id).num_columns(2).striped(true).show(ui, |ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut f.name);
        ui.end_row();
        ui.label("Package");
        ui.text_edit_singleline(&mut f.package);
        ui.end_row();
        edited |= number(ui, "V_DS(max)", &mut f.vds_max, 1.0, "V");
        edited |= number(ui, "R_DS(on) at 25 °C", &mut f.rds_on, 1e3, "mΩ");
        edited |= number(ui, "Q_gs", &mut f.qgs, 1e9, "nC");
        edited |= number(ui, "Q_gd", &mut f.qgd, 1e9, "nC");
        edited |= number(ui, "Q_g(th)", &mut f.qg_th, 1e9, "nC");
        edited |= number(ui, "Q_g (total)", &mut f.qg, 1e9, "nC");
        edited |= number(ui, "C_oss (effective)", &mut f.coss, 1e12, "pF");
        edited |= number(ui, "V_GS(th)", &mut f.vgs_th, 1.0, "V");
        edited |= number(ui, "V_miller (plateau)", &mut f.v_miller, 1.0, "V");
        edited |= number(ui, "V_SD (body diode)", &mut f.vsd, 1.0, "V");
    });
    if edited && library.iter().any(|x| x.name == f.name) {
        f.name = format!("Custom (from {})", f.name);
    }
}

/// The user's old FET list (before the component library): `--my-fets <file>`, `OPD_MY_FETS`, or
/// `%APPDATA%\OpenPowerDesigner\my_fets.csv`; imported into a new library as the user's parts.
pub(crate) fn my_fets_file() -> Option<PathBuf> {
    let arg = std::env::args().skip_while(|a| a != "--my-fets").nth(1).map(PathBuf::from);
    let env = std::env::var_os("OPD_MY_FETS").map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("OpenPowerDesigner").join("my_fets.csv"));
    let home = std::env::var_os("HOME").map(|d| PathBuf::from(d).join(".config/open-power-designer/my_fets.csv"));
    arg.or(env).or(appdata).or(home)
}

/// A FET table to import: `--fets <file>` or `OPD_FETS`.
pub(crate) fn fets_file() -> Option<PathBuf> {
    let arg = std::env::args().skip_while(|a| a != "--fets").nth(1).map(PathBuf::from);
    arg.or_else(|| std::env::var_os("OPD_FETS").map(PathBuf::from))
}

pub fn problem_text(p: &sw::Problem) -> String {
    match p {
        sw::Problem::DriveCannotSwitch => "Gate drive cannot switch the FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        sw::Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        sw::Problem::NoClamp => "No clamp: needs k > 1, leakage and ripple > 0 (the leakage spike is not limited)".into(),
        sw::Problem::VdsOverRating { vin, v, limit } => format!("V_DS peak {} at Vin {vin} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
    }
}

impl App {
    /// The winding-build leakage estimate (as built), when the magnetics exist.
    pub(crate) fn leakage_estimate(&self) -> Option<f64> {
        let m = self.mag.as_ref().ok()?;
        self.as_built()?;
        opd_core::magnetics::leakage(&m.build, &self.spec)
    }

    /// The leakage the clamp uses and where it comes from.
    pub(crate) fn leakage_now(&self) -> (f64, String) {
        let lp = self.stage().1.lp;
        let pct = |p: f64| (p / 100.0 * lp, format!("{p} % of Lp"));
        match self.sw.leak_source {
            LeakSource::Estimate => match self.leakage_estimate() {
                Some(l) => (l, "estimated from the winding build".into()),
                None => (pct(self.sw.leak_pct).0, format!("no transformer yet: {} % of Lp", self.sw.leak_pct)),
            },
            LeakSource::PercentOfLp => pct(self.sw.leak_pct),
            LeakSource::Measured => (self.sw.leak_measured, "measured".into()),
        }
    }

    /// Called every frame, so the checks and tab marks use the current leakage on every tab.
    pub(crate) fn sync_leakage(&mut self) {
        self.sw.build.leakage = self.leakage_now().0;
    }

    /// The power stage the switching step works on: as built when the magnetics exist, else the target.
    pub(crate) fn stage(&self) -> (Spec, Design) {
        self.as_built().unwrap_or_else(|| (self.fed(self.spec.clone()), self.design))
    }

    pub(crate) fn switching_problems(&self) -> Vec<sw::Problem> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let (spec, design) = self.stage();
        sw::check(&spec, &design, &self.sw.build)
    }

    pub(crate) fn switching_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Main FET, gate drive, clamp and rectifiers");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        let (spec, design) = self.stage();
        self.sync_leakage();
        let (leak_note, estimate) = (self.leakage_now().1, self.leakage_estimate());
        let (vin, load) = (self.vin, self.load);
        let s = &mut self.sw;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("FET");
            fet_picker(ui, s);
            fet_fields(ui, "fetdata", &mut s.build.fet, &s.fets);
            ui.horizontal(|ui| {
                let saved = s.my_fets.iter().any(|f| f.name == s.build.fet.name);
                let can_save = s.db.is_some();
                if ui.add_enabled(can_save, egui::Button::new(if saved { "Replace in my list" } else { "Save to my list" })).clicked() {
                    s.save_current();
                }
                if ui.add_enabled(saved, egui::Button::new("Delete from my list")).clicked() {
                    s.delete_current();
                }
                if ui.button("Reload").help("Read the FET lists from the component library again").clicked() {
                    s.reload();
                }
            });
            ui.small(&s.message);
            if s.db.is_some() {
                ui.small(format!("Your FETs are kept in the component library ({}).", crate::components::path().display()));
            }
            let b = &mut s.build;
            ui.add_space(6.0);
            ui.strong("Gate drive and ratings");
            egui::Grid::new("drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "V_DS derating", &mut b.derating, 100.0, "%");
            });
            ui.add_space(6.0);
            ui.strong("RCD clamp");
            egui::Grid::new("clamp").num_columns(2).striped(true).show(ui, |ui| {
                ui.label("Leakage");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.leak_source, LeakSource::Estimate, "From the winding build")
                        .help("Energy (MMF) estimate from the tab 3 build: design/flyback_transformer.md §7");
                    ui.radio_value(&mut s.leak_source, LeakSource::PercentOfLp, "% of Lp");
                    ui.radio_value(&mut s.leak_source, LeakSource::Measured, "Measured");
                });
                ui.end_row();
                match s.leak_source {
                    LeakSource::Estimate => {
                        ui.label("Estimate");
                        ui.monospace(estimate.map_or("needs the transformer (tab 3)".into(), |l| {
                            format!("{} ({:.2} % of Lp)", eng(l, "H"), 100.0 * l / design.lp)
                        }));
                    }
                    LeakSource::PercentOfLp => {
                        ui.label("Share of Lp");
                        ui.add(crate::typed(&mut s.leak_pct).range(0.0..=50.0).suffix(" %"));
                    }
                    LeakSource::Measured => {
                        let mut uh = s.leak_measured * 1e6;
                        ui.label("Measured (secondaries shorted)");
                        if ui.add(crate::typed(&mut uh).range(0.0..=1e6).suffix(" µH")).changed() {
                            s.leak_measured = uh * 1e-6;
                        }
                    }
                }
                ui.end_row();
                ui.label("Leakage used");
                ui.monospace(format!("{} ({})", eng(b.leakage, "H"), leak_note));
                ui.end_row();
                number(ui, "Clamp voltage / V_R (k)", &mut b.clamp_k, 1.0, "×");
                number(ui, "Clamp capacitor ripple", &mut b.clamp_ripple, 100.0, "%");
            });
            match sw::clamp_for(&spec, &design, b) {
                Some(c) => ui.label(format!(
                    "Designed for I_pk {}: V_clamp {}, R {}, C {} (V_R {}).",
                    eng(c.i_pk, "A"), eng(c.v_design, "V"), eng(c.r, "Ω"), eng(c.c, "F"), eng(design.v_r, "V")
                )),
                None => ui.colored_label(egui::Color32::RED, "No clamp design (k must be above 1)."),
            };
            ui.small("The estimate leaves out terminations, the bulge and layout: real leakage is often higher. Measure it when you can.");

            // Results at the operating point.
            let ui = &mut cols[1];
            ui.strong(format!("At Vin {} V, {:.0} % load", vin, load * 100.0));
            let op = operate(&spec, &design, vin, load);
            let r = sw::evaluate(&spec, &design, b, &op);
            egui::Grid::new("swres").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                        None => ui.monospace(v),
                    };
                    ui.end_row();
                };
                match r.times {
                    Some(t) => {
                        row("Rise / fall time", format!("{} / {}", eng(t.t_rise, "s"), eng(t.t_fall, "s")));
                        row("Peak gate current", eng(t.i_gate_peak, "A"));
                    }
                    None => row("Switching times", "drive cannot switch".into()),
                }
                row("I at turn-on / turn-off", format!("{} / {}", eng(op.primary.min, "A"), eng(op.primary.max, "A")));
                row("V_DS at turn-on", format!("{}{}", eng(r.v_on, "V"), if op.ccm { "" } else { " (DCM: ringing around Vin)" }));
                let (t, c) = crate::derating_ui::limit_line(r.v_off, b.derating * b.fet.vds_max);
                flag.set(c);
                row("V_DS peak (turn-off, clamped)", t);
                row("Clamp voltage", eng(r.v_clamp, "V"));
            });
            ui.add_space(6.0);
            egui::Grid::new("swloss").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, p: f64, strong: bool| {
                    if strong { ui.strong(a) } else { ui.label(a) };
                    ui.monospace(eng(p, "W"));
                    ui.end_row();
                };
                row("FET conduction", r.p_cond, false);
                row("FET turn-on", r.p_on, false);
                row("FET turn-off", r.p_off, false);
                row("FET C_oss", r.p_coss, false);
                row("FET total", r.p_fet, true);
                row("Gate drive (in the driver)", r.p_driver, false);
                row("Clamp resistor", r.p_clamp, false);
                row("FET + drive + clamp", r.total(), true);
            });
        });

        ui.separator();
        switching_plots(ui, &spec, &design, &self.sw.build, vin, load);
        ui.separator();
        self.rectifiers_section(ui);
        ui.separator();
        let problems = self.switching_problems();
        let rect_problems = self.rect_problems();
        if problems.is_empty() && rect_problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for p in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", problem_text(p)));
        }
        for p in &rect_problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", crate::rectifier_tab::problem_text(p, self)));
        }
    }
}

/// Losses and the peak drain voltage against Vin (at the slider's load) and against load (at the slider's Vin).
fn switching_plots(ui: &mut egui::Ui, spec: &Spec, design: &Design, b: &sw::Build, vin: f64, load: f64) {
    const N: usize = 41;
    let at = |v: f64, l: f64| sw::evaluate(spec, design, b, &operate(spec, design, v, l));
    let by_vin: Vec<(f64, sw::Result)> =
        (0..N).map(|i| spec.vin_min + (spec.vin_max - spec.vin_min) * i as f64 / (N - 1) as f64).map(|v| (v, at(v, load))).collect();
    let by_load: Vec<(f64, sw::Result)> = (0..N).map(|i| 0.05 + 0.95 * i as f64 / (N - 1) as f64).map(|l| (l * 100.0, at(vin, l))).collect();
    let curve = |pts: &[(f64, sw::Result)], f: &dyn Fn(&sw::Result) -> f64| -> Vec<[f64; 2]> { pts.iter().map(|(x, r)| [*x, f(r)]).collect() };
    let text = ui.visuals().text_color();
    let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, sw::Result)], mark: f64| {
        let line = |name: &str, f: &dyn Fn(&sw::Result) -> f64| Line::new(name, curve(pts, f)).allow_band(false);
        p.line(line("FET total", &|r| r.p_fet).color(text).width(2.0));
        p.line(line("Conduction", &|r| r.p_cond).color(winding_colour(0)).width(1.5));
        p.line(line("Switching (on + off)", &|r| r.p_on + r.p_off).color(winding_colour(1)).width(1.5));
        p.line(line("C_oss", &|r| r.p_coss).color(winding_colour(3)).width(1.5));
        p.line(line("Clamp", &|r| r.p_clamp).color(winding_colour(4)).width(1.5));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let limit = b.derating * b.fet.vds_max;
    let volts = |p: &mut egui_plot::PlotUi, pts: &[(f64, sw::Result)], mark: f64| {
        p.line(Line::new("V_DS peak", curve(pts, &|r| r.v_off)).color(egui::Color32::from_rgb(200, 90, 40)).width(2.0).allow_band(false));
        p.hline(HLine::new("Derated rating", limit).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
    ui.strong("Switching losses and peak drain voltage");
    ui.columns(2, |cols| {
        let (ui, link) = (&mut cols[0], egui::Id::unique("sw-vin"));
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("sw-loss-vin", link, 170.0, "Vin (V)", "P (W)").show(ui, |p| losses(p, &by_vin, vin));
        plot_frame("sw-v-vin", link, 140.0, "Vin (V)", "V (V)").legend(left_legend()).show(ui, |p| volts(p, &by_vin, vin));
        let (ui, link) = (&mut cols[1], egui::Id::unique("sw-load"));
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("sw-loss-load", link, 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
        plot_frame("sw-v-load", link, 140.0, "Load (%)", "V (V)").legend(left_legend()).show(ui, |p| volts(p, &by_load, load * 100.0));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_replace_delete_and_reload() {
        let mut db = opd_db::Db::in_memory().unwrap();
        db.seed_examples().unwrap();
        let db: Shared = std::rc::Rc::new(std::cell::RefCell::new(db));
        let mut s = Switching::new(1e-3, Some(db.clone()));
        assert!(s.my_fets.is_empty() && s.fets.iter().any(|f| f.name == Fet::example().name));

        // A library part cannot be saved under its own name.
        s.save_current();
        assert!(s.my_fets.is_empty() && s.message.contains("library part"), "{}", s.message);

        s.build.fet.name = "My 650 V".into();
        s.build.fet.rds_on = 0.5;
        s.save_current();
        s.build.fet.rds_on = 0.4;
        s.save_current();
        assert_eq!(s.my_fets.len(), 1);
        assert!(s.message.starts_with("Replaced"), "{}", s.message);

        // A fresh start reads the same list back.
        let again = Switching::new(1e-3, Some(db.clone()));
        assert_eq!(again.my_fets.len(), 1);
        assert!((again.my_fets[0].rds_on - 0.4).abs() < 1e-12);

        s.delete_current();
        assert!(Switching::new(1e-3, Some(db)).my_fets.is_empty());
    }
}
