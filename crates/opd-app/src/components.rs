// SPDX-License-Identifier: GPL-3.0-or-later
//! The component library file (`opd-db`): where it lives, and building it on the first start from the shipped
//! seed, the user's own `my_fets.csv`, anything named on the command line and the made-up example rows. Shared
//! by the tabs and the library window.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use opd_db::{Db, SOURCE_USER};

pub type Shared = Rc<RefCell<Db>>;

/// `--db <file>`, `OPD_DB`, `library=` in `settings.txt` (a network share after the Beta), or `components.sqlite` in
/// the program's folder (the portable `data` folder, or `Documents\OpenPowerDesigner`).
pub fn path() -> PathBuf {
    let arg = std::env::args().skip_while(|a| a != "--db").nth(1).map(PathBuf::from);
    let env = std::env::var_os("OPD_DB").map(PathBuf::from);
    let setting = crate::paths::setting("library").map(PathBuf::from);
    arg.or(env).or(setting).unwrap_or_else(|| crate::paths::root().join("components.sqlite"))
}

/// Open the library; an empty one is filled from the sources found. Returns it with a note for the status line.
pub fn open(data: Option<&Path>) -> Result<(Shared, String), String> {
    let path = path();
    let mut db = Db::open(&path)?;
    let note = if db.is_empty()? { fill(&mut db, data) } else { String::new() };
    let [cores, materials, wires, fets, diodes, caps, inductors, pm, pc] = db.counts()?;
    let summary = format!(
        "{}: {cores} cores, {materials} materials, {wires} wires, {fets} FETs, {diodes} diodes, {caps} capacitors, {inductors} inductors, \
         {pm} powder materials, {pc} toroids{note}",
        path.display()
    );
    Ok((Rc::new(RefCell::new(db)), summary))
}

/// First start: the shipped seed (core and material tables with their sources), anything
/// `--data` / `--fets` points at, then the examples. Returns what was imported, for the note.
fn fill(db: &mut Db, data: Option<&Path>) -> String {
    let mut done = Vec::new();
    if let Some(dir) = crate::paths::seed_dir() {
        match opd_core::library::load_seed(&dir) {
            Ok(seed) => {
                let mut n = 0;
                for (source, lib) in &seed.groups {
                    if db.import_library(lib, source).is_ok() {
                        n += lib.cores.len() + lib.materials.len();
                    }
                }
                done.push(format!("{n} seed cores / materials"));
                let mut powder = 0;
                for (source, m) in &seed.powder_materials {
                    powder += db.put_powder_material(m, source).is_ok() as usize;
                }
                for (source, t) in &seed.toroids {
                    powder += db.put_powder_core(t, source).is_ok() as usize;
                }
                done.push(format!("{powder} powder materials / toroids"));
                if !seed.refused.is_empty() {
                    done.push(format!("{} seed rows refused (no acceptable source): {}", seed.refused.len(), seed.refused.join("; ")));
                }
            }
            Err(e) => done.push(format!("seed not read: {e}")),
        }
    }
    if let Some(dir) = data {
        if let Ok(lib) = opd_core::library::load_data(dir) {
            if db.import_library(&lib, opd_db::SOURCE_CORE_IMPORT).is_ok() {
                done.push(format!("{} cores / materials", lib.cores.len() + lib.materials.len()));
            }
        }
        if let Ok(n) = db.import_wire_table(&dir.join("Wires.csv")) {
            done.push(format!("{n} wires"));
        }
    }
    if let Some(p) = crate::switching_tab::fets_file() {
        if let Ok(v) = opd_core::library::load_fets(&p) {
            if db.import_fets(&v, opd_db::SOURCE_FET_IMPORT).is_ok() {
                done.push(format!("{} FETs", v.len()));
            }
        }
    }
    if let Some(p) = crate::switching_tab::my_fets_file().filter(|p| p.exists()) {
        if let Ok(v) = opd_core::library::load_fets(&p) {
            if db.import_fets(&v, SOURCE_USER).is_ok() {
                done.push(format!("{} of your FETs", v.len()));
            }
        }
    }
    let _ = db.seed_examples();
    if done.is_empty() { " (new: examples only)".into() } else { format!(" (new, imported: {})", done.join(", ")) }
}
