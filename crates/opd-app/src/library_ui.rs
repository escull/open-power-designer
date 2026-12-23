// SPDX-License-Identifier: GPL-3.0-or-later
//! The component library window (maintainer's review 2026-10-24: "a helper app or tab for the user"): browse, search,
//! edit, add and delete cores, materials, wires, FETs, diodes, capacitors, inductors, powder materials and toroids in
//! the SQLite library
//! (`opd-db`, `components.rs`), and import a FET table. Values are shown in engineering units and stored in SI;
//! a saved row is marked as the user's.

use eframe::egui;
use opd_core::capacitors::CapPart;
use opd_core::inductor_part::{LossLaw, Part};
use opd_core::library::Library;
use opd_core::magnetics::{Core, Material};
use opd_core::powder::{self, Toroid};
use opd_core::rectifier::Diode;
use opd_core::switching::Fet;
use opd_db::{CapRow, WireKind, WireRow, SOURCE_USER};

use crate::help::Help;
use crate::{eng, App};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Table {
    Cores,
    Materials,
    Wires,
    Fets,
    Diodes,
    Capacitors,
    Inductors,
    PowderMaterials,
    Toroids,
}

impl Table {
    const ALL: [Table; 9] = [
        Table::Cores,
        Table::Materials,
        Table::Wires,
        Table::Fets,
        Table::Diodes,
        Table::Capacitors,
        Table::Inductors,
        Table::PowderMaterials,
        Table::Toroids,
    ];

    fn title(self) -> &'static str {
        match self {
            Table::Cores => "Cores",
            Table::Materials => "Materials",
            Table::Wires => "Wires",
            Table::Fets => "FETs",
            Table::Diodes => "Diodes",
            Table::Capacitors => "Capacitors",
            Table::Inductors => "Inductors",
            Table::PowderMaterials => "Powder materials",
            Table::Toroids => "Toroids",
        }
    }
}

/// Everything read from the file, refreshed after each change.
#[derive(Default)]
struct Cache {
    lib: Library,
    core_src: Vec<(String, String)>,
    mat_src: Vec<(String, String)>,
    wires: Vec<WireRow>,
    fets: Vec<(Fet, String)>,
    diodes: Vec<(Diode, String, String)>,
    caps: Vec<CapRow>,
    inductors: Vec<(Part, String)>,
    powder_mats: Vec<(powder::Material, String)>,
    toroids: Vec<(Toroid, String)>,
}

/// The row being edited (a copy; saved with the Save button).
enum Edit {
    None,
    Core(Core, String),
    Material(Material),
    Wire(WireRow),
    Fet(Fet),
    Diode(Diode, String),
    Cap(CapRow),
    /// The part, its L(I) curve as text ("A:µH;…") and whether it has a core-loss law.
    Inductor(Part, String, bool),
    /// The material with its roll-off and loss fits in the makers' units (a, b, c each).
    PowderMaterial(powder::Material, [f64; 3], [f64; 3]),
    /// The toroid and its material list as text.
    Toroid(Toroid, String),
}

pub struct LibraryUi {
    pub open: bool,
    table: Table,
    filter: String,
    msg: String,
    cache: Option<Cache>,
    edit: Edit,
}

impl Default for LibraryUi {
    fn default() -> Self {
        LibraryUi { open: false, table: Table::Fets, filter: String::new(), msg: String::new(), cache: None, edit: Edit::None }
    }
}

/// A number row in display units.
fn num(ui: &mut egui::Ui, label: &str, v: &mut f64, scale: f64, unit: &str) {
    ui.label(label);
    let mut shown = *v * scale;
    if ui.add(crate::typed(&mut shown).suffix(format!(" {unit}")).max_decimals(6)).changed() {
        *v = shown / scale;
    }
    ui.end_row();
}

fn text(ui: &mut egui::Ui, label: &str, v: &mut String) {
    ui.label(label);
    ui.text_edit_singleline(v);
    ui.end_row();
}

impl App {
    fn library_cache(&self) -> Result<Cache, String> {
        let Some(db) = &self.db else { return Err("No component library file.".into()) };
        let db = db.borrow();
        Ok(Cache {
            lib: db.library()?,
            core_src: db.sources("cores")?,
            mat_src: db.sources("materials")?,
            wires: db.wires()?,
            fets: db.fets()?,
            diodes: db.diodes()?,
            caps: db.capacitors()?,
            inductors: db.inductors()?,
            powder_mats: db.powder_materials()?,
            toroids: db.powder_cores()?,
        })
    }

    /// After a change in the file: the window's lists, tab 3's library (the current core and material take their
    /// new values) and tab 4's FET lists.
    pub(crate) fn reload_components(&mut self) {
        let Some(db) = self.db.clone() else { return };
        if let Ok(lib) = db.borrow().library() {
            match &mut self.mag {
                Ok(m) => {
                    if let Some(c) = lib.cores.iter().find(|c| c.family == m.build.core.family && c.size == m.build.core.size) {
                        m.build.core = c.clone();
                    }
                    if let Some(x) = lib.material(&m.build.material.name) {
                        m.build.material = x.clone();
                    }
                    m.lib = lib;
                }
                Err(_) => {
                    if let Some(m) = crate::Magnetics::new(lib, self.spec.outputs.len()) {
                        self.mag = Ok(m);
                    }
                }
            }
        }
        match (&self.mag, &mut self.ind) {
            (Ok(m), None) => self.ind = Some(crate::inductor_tab::Inductor::new(m)),
            (Ok(m), Some(i)) => {
                if let Some(c) = m.lib.cores.iter().find(|c| c.family == i.build.core.family && c.size == i.build.core.size) {
                    i.build.core = c.clone();
                }
                if let Some(x) = m.lib.material(&i.build.material.name) {
                    i.build.material = x.clone();
                }
            }
            _ => {}
        }
        match (&self.mag, &mut self.fwd_xf) {
            (Ok(m), None) => self.fwd_xf = Some(crate::xfmr_fwd_tab::FwdXfmr::new(m)),
            (Ok(m), Some(x)) => {
                if let Some(c) = m.lib.cores.iter().find(|c| c.family == x.build.core.family && c.size == x.build.core.size) {
                    x.build.core = c.clone();
                }
                if let Some(mat) = m.lib.material(&x.build.material.name) {
                    x.build.material = mat.clone();
                }
            }
            _ => {}
        }
        self.sw.reload();
        self.reload_parts();
        self.reload_powder();
        self.library.cache = self.library_cache().ok();
    }

    /// The window (shown while `library.open`).
    pub(crate) fn library_window(&mut self, ctx: &egui::Context) {
        if !self.library.open {
            return;
        }
        if self.library.cache.is_none() {
            match self.library_cache() {
                Ok(c) => self.library.cache = Some(c),
                Err(e) => self.library.msg = e,
            }
        }
        let mut open = true;
        let mut changed = false;
        egui::Window::new("Component library").open(&mut open).default_size([980.0, 520.0]).resizable(true).show(ctx, |ui| {
            changed = self.library_body(ui);
        });
        self.library.open = open;
        if changed {
            self.reload_components();
        }
    }

    /// Returns whether the file changed.
    fn library_body(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let path = crate::components::path();
        ui.horizontal_wrapped(|ui| {
            for t in Table::ALL {
                if ui.selectable_label(self.library.table == t, t.title()).clicked() && self.library.table != t {
                    self.library.table = t;
                    self.library.edit = Edit::None;
                }
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.library.filter).hint_text("Search").desired_width(160.0));
            if ui.button("New").help("Start a new row from empty values").clicked() {
                self.library.edit = match self.library.table {
                    Table::Cores => Edit::Core(
                        Core { family: "New".into(), size: "new core".into(), le: 0.0, ae: 0.0, amin: 0.0, ve: 0.0, lleg: 0.0, bcf: 0.0, hw: 0.0, lav: 0.0, materials: vec![] },
                        String::new(),
                    ),
                    Table::Materials => Edit::Material(Material {
                        name: "New material".into(),
                        mu_i: 2000.0,
                        bsat25: 0.45,
                        bsat100: 0.35,
                        fits: vec![(0.0, opd_core::magnetics::LossFit { cm: 1.0, x: 1.5, y: 2.5, ct: 1.0, ct1: 0.0, ct2: 0.0 })],
                        f_max: 0.0,
                        resistivity: vec![],
                    }),
                    Table::Wires => Edit::Wire(WireRow {
                        name: "New wire".into(),
                        kind: WireKind::Enamelled,
                        grade: String::new(),
                        d_bare: 0.3e-3,
                        d_outer: 0.33e-3,
                        strands: 1,
                        v_insulation: 0.0,
                        source: SOURCE_USER.into(),
                    }),
                    Table::Fets => Edit::Fet(Fet { name: "New FET".into(), ..Fet::example() }),
                    Table::Diodes => Edit::Diode(Diode { name: "New diode".into(), vf: 0.5, rd: 0.0, qrr: 0.0, v_rrm: 100.0 }, String::new()),
                    Table::Capacitors => Edit::Cap(CapRow {
                        part: CapPart { name: "New capacitor".into(), count: 1, c: 10e-6, esr: 0.01, esr_lf: 0.0, esl: 2e-9, bias: Default::default(), i_rms_max: 0.0 },
                        kind: "Ceramic".into(),
                        v_rated: 25.0,
                        source: SOURCE_USER.into(),
                    }),
                    Table::Inductors => {
                        let mut p = opd_core::inductor_part::examples().remove(0);
                        p.name = "New inductor".into();
                        p.maker = String::new();
                        p.curve.clear();
                        p.loss = None;
                        Edit::Inductor(p, String::new(), false)
                    }
                    Table::PowderMaterials => {
                        let mut m = powder::example_materials().remove(1);
                        m.name = "New powder material".into();
                        m.maker = String::new();
                        let (r, l) = (m.rolloff.to_vendor(), m.loss.to_vendor());
                        Edit::PowderMaterial(m, [r.0, r.1, r.2], [l.0, l.1, l.2])
                    }
                    Table::Toroids => Edit::Toroid(Toroid::from_dimensions("New toroid", "", 27e-3, 15e-3, 11e-3), String::new()),
                };
            }
            if self.library.table == Table::PowderMaterials {
                if ui.button("Export powder CSV…").help("Every powder material, in the CSV format the import reads").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("powder_materials.csv").set_title("Export powder materials").save_file() {
                        let v: Vec<powder::Material> = self.library.cache.as_ref().map(|c| c.powder_mats.iter().map(|(m, _)| m.clone()).collect()).unwrap_or_default();
                        self.library.msg = match opd_core::library::save_powder_materials(&p, &v) {
                            Ok(()) => format!("Exported {} powder materials to {}", v.len(), p.display()),
                            Err(e) => format!("Not exported: {e}"),
                        };
                    }
                }
                if ui
                    .button("Import powder CSV…")
                    .help(format!(
                        "A CSV table with the columns {} (any order). As the makers publish them: roll-off percent of µi = 1/(a + b·H^c) with H in oersted; \
                         core loss mW/cm³ = a·B^b·f^c with B (peak AC) in T and f in kHz. Existing names are replaced. Tip: export first to get a template.",
                        opd_core::library::POWDER_MATERIAL_HEADER
                    ))
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_title("Import powder materials").pick_file() {
                        let source = format!("import {}", p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()));
                        self.library.msg = match (opd_core::library::load_powder_materials(&p), &self.db) {
                            (Ok(v), Some(db)) => match db.borrow_mut().import_powder_materials(&v, &source) {
                                Ok(n) => {
                                    changed = true;
                                    format!("Imported {n} powder materials from {}", p.display())
                                }
                                Err(e) => format!("Not imported: {e}"),
                            },
                            (Err(e), _) => format!("Not imported: {e}"),
                            (_, None) => "No library file.".into(),
                        };
                    }
                }
            }
            if self.library.table == Table::Toroids {
                if ui.button("Export toroid CSV…").help("Every toroid, in the CSV format the import reads").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("toroids.csv").set_title("Export toroids").save_file() {
                        let v: Vec<Toroid> = self.library.cache.as_ref().map(|c| c.toroids.iter().map(|(t, _)| t.clone()).collect()).unwrap_or_default();
                        self.library.msg = match opd_core::library::save_powder_cores(&p, &v) {
                            Ok(()) => format!("Exported {} toroids to {}", v.len(), p.display()),
                            Err(e) => format!("Not exported: {e}"),
                        };
                    }
                }
                if ui
                    .button("Import toroid CSV…")
                    .help(format!(
                        "A CSV table with the columns {} (any order; dimensions over the coating; blank le / Ae / Ve = from the dimensions; \
                         materials separated by ';', blank = every powder material of the same maker). Existing names are replaced.",
                        opd_core::library::POWDER_CORE_HEADER
                    ))
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_title("Import toroids").pick_file() {
                        let source = format!("import {}", p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()));
                        self.library.msg = match (opd_core::library::load_powder_cores(&p), &self.db) {
                            (Ok(v), Some(db)) => match db.borrow_mut().import_powder_cores(&v, &source) {
                                Ok(n) => {
                                    changed = true;
                                    format!("Imported {n} toroids from {}", p.display())
                                }
                                Err(e) => format!("Not imported: {e}"),
                            },
                            (Err(e), _) => format!("Not imported: {e}"),
                            (_, None) => "No library file.".into(),
                        };
                    }
                }
            }
            if self.library.table == Table::Inductors && ui.button("Export inductor CSV…").help("Every inductor in the library, in the CSV format the import reads").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("inductors.csv").set_title("Export inductors").save_file() {
                    let parts: Vec<Part> = self.library.cache.as_ref().map(|c| c.inductors.iter().map(|(p, _)| p.clone()).collect()).unwrap_or_default();
                    self.library.msg = match opd_core::library::save_inductors(&p, &parts) {
                        Ok(()) => format!("Exported {} inductors to {}", parts.len(), p.display()),
                        Err(e) => format!("Not exported: {e}"),
                    };
                }
            }
            if self.library.table == Table::Inductors
                && ui.button("Import inductor CSV…").help(format!(
                    "A CSV table with the columns {} (any order; blank = not given). Loss law P = k·f^a·ΔI^b (W, Hz, A peak-to-peak); \
                     curve = current:inductance pairs in A and µH separated by ';'. Existing names are replaced. Tip: export first to get a template.",
                    opd_core::library::INDUCTOR_HEADER
                )).clicked()
            {
                if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_title("Import inductors").pick_file() {
                    let source = format!("import {}", p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()));
                    self.library.msg = match (opd_core::library::load_inductors(&p), &self.db) {
                        (Ok(v), Some(db)) => match db.borrow_mut().import_inductors(&v, &source) {
                            Ok(n) => {
                                changed = true;
                                format!("Imported {n} inductors from {}", p.display())
                            }
                            Err(e) => format!("Not imported: {e}"),
                        },
                        (Err(e), _) => format!("Not imported: {e}"),
                        (_, None) => "No library file.".into(),
                    };
                }
            }
            if self.library.table == Table::Fets && ui.button("Export FET CSV…").help("Every FET in the library, in the same CSV format the import reads").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("fets.csv").set_title("Export FETs").save_file() {
                    let fets: Vec<Fet> = self.library.cache.as_ref().map(|c| c.fets.iter().map(|(f, _)| f.clone()).collect()).unwrap_or_default();
                    self.library.msg = match opd_core::library::save_fets(&p, &fets) {
                        Ok(()) => format!("Exported {} FETs to {}", fets.len(), p.display()),
                        Err(e) => format!("Not exported: {e}"),
                    };
                }
            }
            if self.library.table == Table::Fets
                && ui.button("Import FET CSV…").help("A CSV table with the columns FET, VDS(max) (V), RDS(on) (mΩ), Qgs, Qgd, Qg(th), Qg (nC), Coss (pF), VGS(th), Vmiller, VSD (V), Package; existing names are replaced").clicked()
            {
                if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_title("Import FETs").pick_file() {
                    let source = format!("import {}", p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()));
                    self.library.msg = match (opd_core::library::load_fets(&p), &self.db) {
                        (Ok(v), Some(db)) => match db.borrow_mut().import_fets(&v, &source) {
                            Ok(n) => {
                                changed = true;
                                format!("Imported {n} FETs from {}", p.display())
                            }
                            Err(e) => format!("Not imported: {e}"),
                        },
                        (Err(e), _) => format!("Not imported: {e}"),
                        (_, None) => "No library file.".into(),
                    };
                }
            }
            // Wires, diodes, capacitors: CSV in and out (Beta). A blank source becomes "company (import <file>)"; a source
            // that is not own / public datasheet / company / example refuses the row. Export first to get a template.
            if matches!(self.library.table, Table::Wires | Table::Diodes | Table::Capacitors) {
                let (what, file) = match self.library.table {
                    Table::Wires => ("wire", "wires.csv"),
                    Table::Diodes => ("diode", "diodes.csv"),
                    _ => ("capacitor", "capacitors.csv"),
                };
                if ui.button(format!("Export {what} CSV…")).help("Every row of this table in the CSV format the import reads (a template for your own list)").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(file).set_title("Export").save_file() {
                        let text = self.library.cache.as_ref().map(|c| match self.library.table {
                            Table::Wires => opd_db::csv_io::wires_to_csv(&c.wires),
                            Table::Diodes => opd_db::csv_io::diodes_to_csv(&c.diodes),
                            _ => opd_db::csv_io::caps_to_csv(&c.caps),
                        });
                        self.library.msg = match text.map(|t| std::fs::write(&p, t)) {
                            Some(Ok(())) => format!("Exported to {}", p.display()),
                            Some(Err(e)) => format!("Not exported: {e}"),
                            None => "Nothing to export.".into(),
                        };
                    }
                }
                if ui.button(format!("Import {what} CSV…")).help(format!(
                    "A CSV in the exported format (units in the column names, a source column). A blank source becomes \"company (import <file>)\"; a source that is not own, public datasheet, company or example refuses that row. Existing names are replaced. Tip: export first to get a template."
                )).clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_title("Import").pick_file() {
                        let default = format!("company (import {})", p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()));
                        self.library.msg = match (std::fs::read_to_string(&p), &self.db) {
                            (Ok(text), Some(db)) => {
                                use opd_db::csv_io as io;
                                let mut db = db.borrow_mut();
                                let (n, refused) = match self.library.table {
                                    Table::Wires => {
                                        let r = io::wires_from_csv(&text, &default);
                                        (r.rows.iter().filter(|w| db.put_wire(w).is_ok()).count(), r.refused)
                                    }
                                    Table::Diodes => {
                                        let r = io::diodes_from_csv(&text, &default);
                                        (r.rows.iter().filter(|(d, pk, src)| db.put_diode(d, pk, src).is_ok()).count(), r.refused)
                                    }
                                    _ => {
                                        let r = io::caps_from_csv(&text, &default);
                                        (r.rows.iter().filter(|c| db.put_capacitor(c).is_ok()).count(), r.refused)
                                    }
                                };
                                changed = true;
                                if refused.is_empty() { format!("Imported {n} from {}", p.display()) } else { format!("Imported {n} from {}; {} refused: {}", p.display(), refused.len(), refused.join("; ")) }
                            }
                            (Err(e), _) => format!("Not imported: {e}"),
                            (_, None) => "No library file.".into(),
                        };
                    }
                }
            }
            // Ferrite cores and materials: a folder of CSV files (cores, materials, fits, resistivity), the format of the shipped seed.
            if matches!(self.library.table, Table::Cores | Table::Materials) {
                if ui.button("Export cores + materials folder…").help("Writes cores.csv, materials.csv, fits.csv and resistivity.csv (the seed format) for every row whose source is own, public datasheet, company or example").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title("Export cores and materials to a folder").pick_folder() {
                        self.library.msg = match &self.library.cache {
                            Some(c) => {
                                let (cs, ms): (Vec<String>, Vec<String>) = (c.core_src.iter().map(|x| x.1.clone()).collect(), c.mat_src.iter().map(|x| x.1.clone()).collect());
                                match opd_core::library::write_seed(&dir, &c.lib, &cs, &ms) {
                                    Ok((w, l)) => format!("Exported {w} rows to {}{}", dir.display(), if l > 0 { format!("; {l} left out (old import, no acceptable source)") } else { String::new() }),
                                    Err(e) => format!("Not exported: {e}"),
                                }
                            }
                            None => "Nothing to export.".into(),
                        };
                    }
                }
                if ui.button("Import cores + materials folder…").help("Reads cores.csv, materials.csv, fits.csv and (optional) resistivity.csv from a folder. Every row needs a source (own, public datasheet, company or example) and a reference; rows without are refused and listed. Existing names are replaced.").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title("Import cores and materials from a folder").pick_folder() {
                        self.library.msg = match (opd_core::library::load_seed(&dir), &self.db) {
                            (Ok(seed), Some(db)) => {
                                let mut n = 0;
                                for (source, lib) in &seed.groups {
                                    if let Ok(k) = db.borrow_mut().import_library(lib, source) {
                                        n += k;
                                    }
                                }
                                changed = true;
                                if seed.refused.is_empty() { format!("Imported {n} rows from {}", dir.display()) } else { format!("Imported {n} rows from {}; {} refused: {}", dir.display(), seed.refused.len(), seed.refused.join("; ")) }
                            }
                            (Err(e), _) => format!("Not imported: {e}"),
                            (_, None) => "No library file.".into(),
                        };
                    }
                }
            }
        });
        ui.small(format!("{}. Rows from imports keep their source; a saved row becomes yours (\"user\").", path.display()));
        ui.separator();
        let Some(cache) = &self.library.cache else {
            ui.colored_label(egui::Color32::RED, &self.library.msg);
            return changed;
        };
        let q = self.library.filter.to_lowercase();
        let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
        let mut pick: Option<Edit> = None;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            egui::ScrollArea::both().id_salt("lib-list").max_height(440.0).show(ui, |ui| {
                egui::Grid::new("lib-rows").striped(true).show(ui, |ui| {
                    let head = |ui: &mut egui::Ui, h: &[&str]| {
                        for x in h {
                            ui.strong(*x);
                        }
                        ui.end_row();
                    };
                    match self.library.table {
                        Table::Cores => {
                            head(ui, &["Core", "Ae", "Ve", "Window", "Source"]);
                            for (c, (_, src)) in cache.lib.cores.iter().zip(&cache.core_src) {
                                let key = format!("{} {}", c.family, c.size);
                                if !hit(&key) {
                                    continue;
                                }
                                if ui.selectable_label(false, &key).clicked() {
                                    pick = Some(Edit::Core(c.clone(), c.materials.join(", ")));
                                }
                                ui.label(format!("{:.1} mm²", c.ae * 1e6));
                                ui.label(format!("{:.0} mm³", c.ve * 1e9));
                                ui.label(format!("{:.1} × {:.2} mm", c.bcf * 1e3, c.hw * 1e3));
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                        Table::Materials => {
                            head(ui, &["Material", "µi", "Bsat 25 / 100 °C", "Loss fits", "Source"]);
                            for (m, (_, src)) in cache.lib.materials.iter().zip(&cache.mat_src) {
                                if !hit(&m.name) {
                                    continue;
                                }
                                if ui.selectable_label(false, &m.name).clicked() {
                                    pick = Some(Edit::Material(m.clone()));
                                }
                                ui.label(format!("{:.0}", m.mu_i));
                                ui.label(format!("{:.0} / {:.0} mT", m.bsat25 * 1e3, m.bsat100 * 1e3));
                                ui.label(if m.fits.is_empty() { "none".to_string() } else { m.fits.len().to_string() });
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                        Table::Wires => {
                            head(ui, &["Wire", "Kind", "Bare", "Outer", "Source"]);
                            for w in cache.wires.iter().filter(|w| hit(&w.name) || hit(w.kind.name())) {
                                if ui.selectable_label(false, &w.name).clicked() {
                                    pick = Some(Edit::Wire(w.clone()));
                                }
                                ui.label(w.kind.name());
                                ui.label(if w.strands > 1 { format!("{} × {:.3} mm", w.strands, w.d_bare * 1e3) } else { format!("{:.3} mm", w.d_bare * 1e3) });
                                ui.label(format!("{:.3} mm", w.d_outer * 1e3));
                                ui.weak(&w.source);
                                ui.end_row();
                            }
                        }
                        Table::Fets => {
                            head(ui, &["FET", "V_DS", "R_DS(on)", "Q_g", "Package", "Source"]);
                            for (f, src) in cache.fets.iter().filter(|(f, _)| hit(&f.name) || hit(&f.package)) {
                                if ui.selectable_label(false, &f.name).clicked() {
                                    pick = Some(Edit::Fet(f.clone()));
                                }
                                ui.label(format!("{:.0} V", f.vds_max));
                                ui.label(eng(f.rds_on, "Ω"));
                                ui.label(eng(f.qg, "C"));
                                ui.label(&f.package);
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                        Table::Diodes => {
                            head(ui, &["Diode", "V_F", "V_RRM", "Q_rr", "Package", "Source"]);
                            for (d, pkg, src) in cache.diodes.iter().filter(|(d, p, _)| hit(&d.name) || hit(p)) {
                                if ui.selectable_label(false, &d.name).clicked() {
                                    pick = Some(Edit::Diode(d.clone(), pkg.clone()));
                                }
                                ui.label(eng(d.vf, "V"));
                                ui.label(format!("{:.0} V", d.v_rrm));
                                ui.label(eng(d.qrr, "C"));
                                ui.label(pkg);
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                        Table::Capacitors => {
                            head(ui, &["Capacitor", "Kind", "C", "V", "ESR", "Source"]);
                            for c in cache.caps.iter().filter(|c| hit(&c.part.name) || hit(&c.kind)) {
                                if ui.selectable_label(false, &c.part.name).clicked() {
                                    pick = Some(Edit::Cap(c.clone()));
                                }
                                ui.label(&c.kind);
                                ui.label(eng(c.part.c, "F"));
                                ui.label(format!("{:.0} V", c.v_rated));
                                ui.label(eng(c.part.esr, "Ω"));
                                ui.weak(&c.source);
                                ui.end_row();
                            }
                        }
                        Table::Inductors => {
                            head(ui, &["Inductor", "L", "Isat", "Irms", "DCR", "Source"]);
                            for (p, src) in cache.inductors.iter().filter(|(p, _)| hit(&p.name) || hit(&p.maker) || hit(&p.size)) {
                                if ui.selectable_label(false, &p.name).help(format!("{} {}", p.maker, p.size)).clicked() {
                                    pick = Some(Edit::Inductor(p.clone(), opd_core::library::curve_text(&p.curve), p.loss.is_some()));
                                }
                                ui.label(eng(p.l, "H"));
                                ui.label(eng(p.isat, "A"));
                                ui.label(eng(p.irms, "A"));
                                ui.label(eng(p.dcr, "Ω"));
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                        Table::PowderMaterials => {
                            head(ui, &["Material", "Maker", "µi", "50 % at", "Bsat", "Source"]);
                            for (m, src) in cache.powder_mats.iter().filter(|(m, _)| hit(&m.name) || hit(&m.maker)) {
                                if ui.selectable_label(false, &m.name).clicked() {
                                    let (r, l) = (m.rolloff.to_vendor(), m.loss.to_vendor());
                                    pick = Some(Edit::PowderMaterial(m.clone(), [r.0, r.1, r.2], [l.0, l.1, l.2]));
                                }
                                ui.label(&m.maker);
                                ui.label(format!("{:.0}", m.mu_i));
                                // Field where the roll-off reaches half the permeability.
                                let r = m.rolloff;
                                let h = if r.b > 0.0 && 2.0 > r.a { ((2.0 - r.a) / r.b).powf(1.0 / r.c) } else { f64::NAN };
                                ui.label(if h.is_finite() { format!("{:.0} Oe", h / powder::OE) } else { "–".into() });
                                ui.label(format!("{:.2} T", m.bsat));
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                        Table::Toroids => {
                            head(ui, &["Toroid", "OD × ID × HT", "Ae", "le", "Source"]);
                            for (t, src) in cache.toroids.iter().filter(|(t, _)| hit(&t.name) || hit(&t.maker)) {
                                if ui.selectable_label(false, &t.name).help(&t.maker).clicked() {
                                    pick = Some(Edit::Toroid(t.clone(), t.materials.join(", ")));
                                }
                                ui.label(format!("{:.1} × {:.1} × {:.1} mm", t.od * 1e3, t.id * 1e3, t.ht * 1e3));
                                ui.label(format!("{:.1} mm²", t.ae * 1e6));
                                ui.label(format!("{:.1} mm", t.le * 1e3));
                                ui.weak(src);
                                ui.end_row();
                            }
                        }
                    }
                });
            });

            let ui = &mut cols[1];
            changed |= edit_form(ui, &mut self.library.edit, &self.db, &mut self.library.msg);
        });
        if let Some(e) = pick {
            self.library.edit = e;
        }
        changed
    }
}

/// The edit form of the selected row; returns whether the file changed.
fn edit_form(ui: &mut egui::Ui, edit: &mut Edit, db: &Option<crate::components::Shared>, msg: &mut String) -> bool {
    if matches!(edit, Edit::None) {
        ui.weak("Pick a row to edit it, or New.");
        ui.small(&*msg);
        return false;
    }
    egui::Grid::new("lib-edit").num_columns(2).striped(true).show(ui, |ui| match edit {
        Edit::None => {}
        Edit::Core(c, mats) => {
            text(ui, "Family", &mut c.family);
            text(ui, "Size", &mut c.size);
            num(ui, "le (effective length)", &mut c.le, 1e3, "mm");
            num(ui, "Ae (effective area)", &mut c.ae, 1e6, "mm²");
            num(ui, "Amin (minimum area)", &mut c.amin, 1e6, "mm²");
            num(ui, "Ve (effective volume)", &mut c.ve, 1e9, "mm³");
            num(ui, "Lleg (window length)", &mut c.lleg, 1e3, "mm");
            num(ui, "Bcf (winding breadth)", &mut c.bcf, 1e3, "mm");
            num(ui, "Hw (build height)", &mut c.hw, 1e3, "mm");
            num(ui, "Lav (mean turn)", &mut c.lav, 1e3, "mm");
            text(ui, "Materials (comma list)", mats);
        }
        Edit::Material(m) => {
            text(ui, "Name", &mut m.name);
            num(ui, "µi", &mut m.mu_i, 1.0, "");
            num(ui, "Bsat at 25 °C", &mut m.bsat25, 1e3, "mT");
            num(ui, "Bsat at 100 °C", &mut m.bsat100, 1e3, "mT");
            num(ui, "Loss fit upper frequency", &mut m.f_max, 1e-3, "kHz");
            for (k, (f_min, f)) in m.fits.iter_mut().enumerate() {
                ui.strong(format!("Loss fit {} (Pv = Cm·f^x·B^y·(ct − ct1·T + ct2·T²), W/m³, Hz, T)", k + 1));
                ui.end_row();
                num(ui, "  from", f_min, 1e-3, "kHz");
                num(ui, "  Cm", &mut f.cm, 1.0, "");
                num(ui, "  x", &mut f.x, 1.0, "");
                num(ui, "  y", &mut f.y, 1.0, "");
                num(ui, "  ct", &mut f.ct, 1.0, "");
                num(ui, "  ct1", &mut f.ct1, 1.0, "");
                num(ui, "  ct2", &mut f.ct2, 1.0, "");
            }
            ui.horizontal(|ui| {
                if ui.button("Add loss fit").clicked() {
                    let last = m.fits.last().copied().unwrap_or((0.0, opd_core::magnetics::LossFit { cm: 1.0, x: 1.5, y: 2.5, ct: 1.0, ct1: 0.0, ct2: 0.0 }));
                    m.fits.push((last.0.max(m.f_max), last.1));
                }
                if ui.add_enabled(!m.fits.is_empty(), egui::Button::new("Remove last fit")).clicked() {
                    m.fits.pop();
                }
            });
            ui.end_row();
            for (k, b) in m.resistivity.iter_mut().enumerate() {
                ui.strong(format!("Resistivity band {} (up to the frequency, rho = slope·T + intercept, Ωm)", k + 1));
                ui.end_row();
                num(ui, "  up to", &mut b.f_max, 1e-3, "kHz");
                num(ui, "  slope", &mut b.slope, 1.0, "");
                num(ui, "  intercept", &mut b.intercept, 1.0, "");
                num(ui, "  rho hot", &mut b.rho_hot, 1.0, "");
            }
            ui.horizontal(|ui| {
                if ui.button("Add resistivity band").clicked() {
                    let f = m.resistivity.last().map_or(0.0, |b| b.f_max);
                    m.resistivity.push(opd_core::magnetics::RhoBand { f_max: f, slope: 0.0, intercept: 1.0, rho_hot: 1.0 });
                }
                if ui.add_enabled(!m.resistivity.is_empty(), egui::Button::new("Remove last band")).clicked() {
                    m.resistivity.pop();
                }
            });
            ui.end_row();
        }
        Edit::Wire(w) => {
            text(ui, "Name", &mut w.name);
            ui.label("Kind");
            egui::ComboBox::from_id_salt("wire-kind").selected_text(w.kind.name()).show_ui(ui, |ui| {
                for k in WireKind::ALL {
                    ui.selectable_value(&mut w.kind, k, k.name());
                }
            });
            ui.end_row();
            text(ui, "Grade / build", &mut w.grade);
            num(ui, "Bare diameter (per strand)", &mut w.d_bare, 1e3, "mm");
            num(ui, "Outer diameter", &mut w.d_outer, 1e3, "mm");
            ui.label("Strands");
            ui.add(crate::typed(&mut w.strands).range(1..=10000));
            ui.end_row();
            num(ui, "Insulation rating (0 = none)", &mut w.v_insulation, 1.0, "V");
        }
        Edit::Fet(f) => {
            text(ui, "Name", &mut f.name);
            text(ui, "Package", &mut f.package);
            num(ui, "V_DS(max)", &mut f.vds_max, 1.0, "V");
            num(ui, "R_DS(on) at 25 °C", &mut f.rds_on, 1e3, "mΩ");
            num(ui, "Q_gs", &mut f.qgs, 1e9, "nC");
            num(ui, "Q_gd", &mut f.qgd, 1e9, "nC");
            num(ui, "Q_g(th)", &mut f.qg_th, 1e9, "nC");
            num(ui, "Q_g (total)", &mut f.qg, 1e9, "nC");
            num(ui, "C_oss (effective)", &mut f.coss, 1e12, "pF");
            num(ui, "V_GS(th)", &mut f.vgs_th, 1.0, "V");
            num(ui, "V_miller (plateau)", &mut f.v_miller, 1.0, "V");
            num(ui, "V_SD (body diode)", &mut f.vsd, 1.0, "V");
        }
        Edit::Diode(d, pkg) => {
            text(ui, "Name", &mut d.name);
            text(ui, "Package", pkg);
            num(ui, "V_F (fixed part)", &mut d.vf, 1.0, "V");
            num(ui, "Slope resistance r_d", &mut d.rd, 1e3, "mΩ");
            num(ui, "Q_rr (0 = Schottky)", &mut d.qrr, 1e9, "nC");
            num(ui, "V_RRM", &mut d.v_rrm, 1.0, "V");
        }
        Edit::Cap(c) => {
            text(ui, "Name", &mut c.part.name);
            text(ui, "Kind", &mut c.kind);
            num(ui, "Capacitance", &mut c.part.c, 1e6, "µF");
            num(ui, "Rated voltage", &mut c.v_rated, 1.0, "V");
            num(ui, "ESR at fsw", &mut c.part.esr, 1e3, "mΩ");
            num(ui, "ESR at 100 Hz (0 = same)", &mut c.part.esr_lf, 1e3, "mΩ");
            num(ui, "ESL", &mut c.part.esl, 1e9, "nH");
            num(ui, "Ripple current rating (0 = none)", &mut c.part.i_rms_max, 1.0, "A");
        }
        Edit::Inductor(p, curve, has_loss) => {
            text(ui, "Name", &mut p.name);
            text(ui, "Maker", &mut p.maker);
            text(ui, "Size", &mut p.size);
            num(ui, "Inductance (nominal)", &mut p.l, 1e6, "µH");
            num(ui, "Tolerance", &mut p.tol, 100.0, "%");
            num(ui, "Isat", &mut p.isat, 1.0, "A");
            num(ui, "  at an inductance drop of", &mut p.isat_drop, 100.0, "%");
            num(ui, "Irms (rated)", &mut p.irms, 1.0, "A");
            num(ui, "  for a rise of", &mut p.irms_rise, 1.0, "K");
            num(ui, "DCR typical (25 °C)", &mut p.dcr, 1e3, "mΩ");
            num(ui, "DCR max (0 = not given)", &mut p.dcr_max, 1e3, "mΩ");
            num(ui, "SRF (0 = not given)", &mut p.srf, 1e-6, "MHz");
            num(ui, "Max. temperature (0 = not given)", &mut p.t_max, 1.0, "°C");
            ui.label("L(I) curve (A:µH;…)").help("Current and inductance pairs from the datasheet's L-versus-current graph, e.g. 0:22;4:20;6:15.4; empty = flat");
            ui.text_edit_singleline(curve);
            ui.end_row();
            ui.label("Core-loss law");
            ui.checkbox(has_loss, "P = k·f^a·ΔI^b (W, Hz, A p-p)").help("The maker's core-loss estimate, where given. A form K1·f^x·(K2·ΔI)^y converts with k = K1·K2^y");
            ui.end_row();
            if *has_loss {
                let law = p.loss.get_or_insert(LossLaw { k: 0.0, a: 1.0, b: 2.0 });
                ui.label("  k");
                ui.add(crate::typed(&mut law.k).custom_formatter(|x, _| format!("{x:e}")));
                ui.end_row();
                num(ui, "  a (frequency exponent)", &mut law.a, 1.0, "");
                num(ui, "  b (ripple exponent)", &mut law.b, 1.0, "");
            }
        }
        Edit::PowderMaterial(m, roll, loss) => {
            text(ui, "Name", &mut m.name);
            text(ui, "Maker", &mut m.maker);
            num(ui, "µi", &mut m.mu_i, 1.0, "");
            num(ui, "Bsat", &mut m.bsat, 1.0, "T");
            num(ui, "AL tolerance", &mut m.tol, 100.0, "%");
            num(ui, "Max. temperature (0 = not given)", &mut m.t_max, 1.0, "°C");
            ui.strong("Roll-off: % of µi = 1/(a + b·H^c), H in Oe");
            ui.end_row();
            for (k, n) in ["  a", "  b", "  c"].iter().enumerate() {
                ui.label(*n);
                ui.add(crate::typed(&mut roll[k]).custom_formatter(|x, _| format!("{x:e}")));
                ui.end_row();
            }
            ui.strong("Core loss: mW/cm³ = a·B^b·f^c, B in T (peak AC), f in kHz");
            ui.end_row();
            for (k, n) in ["  a", "  b", "  c"].iter().enumerate() {
                ui.label(*n);
                ui.add(crate::typed(&mut loss[k]).custom_formatter(|x, _| format!("{x:e}")));
                ui.end_row();
            }
        }
        Edit::Toroid(t, mats) => {
            text(ui, "Name", &mut t.name);
            text(ui, "Maker", &mut t.maker);
            num(ui, "OD (over the coating)", &mut t.od, 1e3, "mm");
            num(ui, "ID (over the coating)", &mut t.id, 1e3, "mm");
            num(ui, "Height (over the coating)", &mut t.ht, 1e3, "mm");
            num(ui, "le (effective length)", &mut t.le, 1e3, "mm");
            num(ui, "Ae (effective area)", &mut t.ae, 1e6, "mm²");
            num(ui, "Ve (effective volume)", &mut t.ve, 1e9, "mm³");
            ui.label("");
            if ui.button("le, Ae, Ve from the dimensions").help("Rectangular section: le = π(OD − ID)/ln(OD/ID), Ae = HT·(OD − ID)/2; the maker's values are a little lower").clicked() && t.od > t.id && t.id > 0.0 {
                let d = Toroid::from_dimensions(&t.name, &t.maker, t.od, t.id, t.ht);
                (t.le, t.ae, t.ve) = (d.le, d.ae, d.ve);
            }
            ui.end_row();
            text(ui, "Materials (comma list, empty = the maker's)", mats);
        }
    });
    let mut changed = false;
    ui.horizontal(|ui| {
        let Some(db) = db else { return };
        if ui.button("Save").help("Write this row (as yours); the same name replaces the existing row").clicked() {
            let mut db = db.borrow_mut();
            let r = match edit {
                Edit::None => Ok(()),
                Edit::Core(c, mats) => {
                    c.materials = mats.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                    db.put_core(c, SOURCE_USER)
                }
                Edit::Material(m) => db.put_material(m, SOURCE_USER),
                Edit::Wire(w) => {
                    w.source = SOURCE_USER.into();
                    db.put_wire(w)
                }
                Edit::Fet(f) => db.put_fet(f, SOURCE_USER),
                Edit::Diode(d, pkg) => db.put_diode(d, pkg, SOURCE_USER),
                Edit::Cap(c) => {
                    c.source = SOURCE_USER.into();
                    db.put_capacitor(c)
                }
                Edit::Inductor(p, curve, has_loss) => {
                    p.curve = opd_core::library::parse_curve(curve);
                    if !*has_loss {
                        p.loss = None;
                    }
                    db.put_inductor(p, SOURCE_USER)
                }
                Edit::PowderMaterial(m, r, l) => {
                    m.rolloff = powder::Rolloff::from_vendor(r[0], r[1], r[2]);
                    m.loss = powder::PowderLoss::from_vendor(l[0], l[1], l[2]);
                    db.put_powder_material(m, SOURCE_USER)
                }
                Edit::Toroid(t, mats) => {
                    t.materials = mats.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                    db.put_powder_core(t, SOURCE_USER)
                }
            };
            *msg = match r {
                Ok(()) => {
                    changed = true;
                    "Saved.".into()
                }
                Err(e) => format!("Not saved: {e}"),
            };
        }
        if ui.button("Delete").help("Remove this row from the library. Projects keep their FETs, diodes and capacitors with the values; cores and materials are stored by name, so a project using a deleted one opens without its transformer").clicked() {
            let mut db = db.borrow_mut();
            let r = match edit {
                Edit::None => Ok(()),
                Edit::Core(c, _) => db.delete_core(&c.family, &c.size),
                Edit::Material(m) => db.delete_material(&m.name),
                Edit::Wire(w) => db.delete_wire(&w.name),
                Edit::Fet(f) => db.delete_fet(&f.name),
                Edit::Diode(d, _) => db.delete_diode(&d.name),
                Edit::Cap(c) => db.delete_capacitor(&c.part.name),
                Edit::Inductor(p, _, _) => db.delete_inductor(&p.name),
                Edit::PowderMaterial(m, _, _) => db.delete_powder_material(&m.name),
                Edit::Toroid(t, _) => db.delete_powder_core(&t.name),
            };
            *msg = match r {
                Ok(()) => {
                    changed = true;
                    "Deleted.".into()
                }
                Err(e) => format!("Not deleted: {e}"),
            };
            if changed {
                *edit = Edit::None;
            }
        }
    });
    ui.small(&*msg);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changing the core library reaches the forward transformer too (skipped without the core data).
    #[test]
    fn reload_reaches_the_forward_transformer() {
        let Some(dir) = crate::data_dir() else { return };
        let Ok(lib) = opd_core::library::load_data(&dir) else { return };
        let mut db = opd_db::Db::in_memory().unwrap();
        db.import_library(&lib, opd_db::SOURCE_CORE_IMPORT).unwrap();
        let mut app = App::with_db(Some(dir), Some(std::rc::Rc::new(std::cell::RefCell::new(db))));
        if app.mag.is_err() {
            return;
        }
        app.fwd_xf = None;
        app.reload_components();
        assert!(app.fwd_xf.is_some(), "started from the library");
        app.fwd_xf.as_mut().unwrap().build.material.mu_i = 1.0;
        app.reload_components();
        assert!(app.fwd_xf.as_ref().unwrap().build.material.mu_i > 1.0, "the library's material replaces the stale one");
    }
}
