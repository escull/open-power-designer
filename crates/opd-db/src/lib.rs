// SPDX-License-Identifier: GPL-3.0-or-later
//! Component library in one SQLite file (maintainer's review 2026-10-24, items X2, M4, M5, S1, K3): cores, materials
//! (with their loss fits and resistivity bands), wires (enamelled, triple-insulated, fully insulated, litz), FETs,
//! diodes and capacitors. SQLite rather than CSV so the file cannot be broken by hand editing; the app edits it.
//! Everything is in SI units. Every row records where it came from (`source`): an import ("core data import", "FET
//! FETS_DB"), "user", or "example (made-up values)". The file holds vendor-derived data, so it lives with the
//! user's documents, never in the repository.

pub mod csv_io;

use std::path::Path;

use opd_core::capacitors::CapPart;
use opd_core::inductor_part::{LossLaw, Part};
use opd_core::library::Library;
use opd_core::magnetics::{Core, LossFit, Material, RhoBand};
use opd_core::powder::{self, PowderLoss, Rolloff, Toroid};
use opd_core::rectifier::Diode;
use opd_core::switching::Fet;
use rusqlite::{params, Connection, OptionalExtension};

/// Schema version (`PRAGMA user_version`); a newer file is refused. 2 (2026-10-24): neutral import labels.
/// 3 (2026-10-24): off-the-shelf inductors (a version-2 file gets the table and the example parts).
/// 4 (2026-10-25): powder materials and toroids (older files get the tables and the examples).
pub const SCHEMA_VERSION: i32 = 4;

pub const SOURCE_USER: &str = "user";
/// Labels of the first-start imports.
pub const SOURCE_CORE_IMPORT: &str = "core data import";
pub const SOURCE_WIRE_IMPORT: &str = "wire table import";
pub const SOURCE_FET_IMPORT: &str = "FET table import";
pub const SOURCE_EXAMPLE: &str = "example (made-up values)";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS materials (
    name TEXT PRIMARY KEY, mu_i REAL NOT NULL, bsat25 REAL NOT NULL, bsat100 REAL NOT NULL, f_max REAL NOT NULL,
    source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS material_fits (
    material TEXT NOT NULL REFERENCES materials(name) ON DELETE CASCADE ON UPDATE CASCADE, seq INTEGER NOT NULL,
    f_min REAL NOT NULL, cm REAL NOT NULL, x REAL NOT NULL, y REAL NOT NULL, ct REAL NOT NULL, ct1 REAL NOT NULL,
    ct2 REAL NOT NULL, PRIMARY KEY (material, seq));
CREATE TABLE IF NOT EXISTS material_rho (
    material TEXT NOT NULL REFERENCES materials(name) ON DELETE CASCADE ON UPDATE CASCADE, seq INTEGER NOT NULL,
    f_max REAL NOT NULL, slope REAL NOT NULL, intercept REAL NOT NULL, rho_hot REAL NOT NULL,
    PRIMARY KEY (material, seq));
CREATE TABLE IF NOT EXISTS cores (
    family TEXT NOT NULL, size TEXT NOT NULL, le REAL NOT NULL, ae REAL NOT NULL, amin REAL NOT NULL, ve REAL NOT NULL,
    lleg REAL NOT NULL, bcf REAL NOT NULL, hw REAL NOT NULL, lav REAL NOT NULL, materials TEXT NOT NULL,
    source TEXT NOT NULL, PRIMARY KEY (family, size));
CREATE TABLE IF NOT EXISTS wires (
    name TEXT PRIMARY KEY, kind TEXT NOT NULL, grade TEXT NOT NULL, d_bare REAL NOT NULL, d_outer REAL NOT NULL,
    strands INTEGER NOT NULL, v_insulation REAL NOT NULL, source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS fets (
    name TEXT PRIMARY KEY, vds_max REAL NOT NULL, rds_on REAL NOT NULL, qgs REAL NOT NULL, qgd REAL NOT NULL,
    qg_th REAL NOT NULL, qg REAL NOT NULL, coss REAL NOT NULL, vgs_th REAL NOT NULL, v_miller REAL NOT NULL,
    vsd REAL NOT NULL, package TEXT NOT NULL, source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS diodes (
    name TEXT PRIMARY KEY, vf REAL NOT NULL, rd REAL NOT NULL, qrr REAL NOT NULL, v_rrm REAL NOT NULL,
    package TEXT NOT NULL, source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS capacitors (
    name TEXT PRIMARY KEY, kind TEXT NOT NULL, c REAL NOT NULL, v_rated REAL NOT NULL, esr REAL NOT NULL,
    esr_lf REAL NOT NULL, esl REAL NOT NULL, i_rms_max REAL NOT NULL, source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS inductors (
    name TEXT PRIMARY KEY, maker TEXT NOT NULL, size TEXT NOT NULL, l REAL NOT NULL, tol REAL NOT NULL,
    isat REAL NOT NULL, isat_drop REAL NOT NULL, irms REAL NOT NULL, irms_rise REAL NOT NULL, dcr REAL NOT NULL,
    dcr_max REAL NOT NULL, srf REAL NOT NULL, t_max REAL NOT NULL, loss_k REAL, loss_a REAL, loss_b REAL,
    curve TEXT NOT NULL, source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS powder_materials (
    name TEXT PRIMARY KEY, maker TEXT NOT NULL, mu_i REAL NOT NULL, roll_a REAL NOT NULL, roll_b REAL NOT NULL,
    roll_c REAL NOT NULL, loss_k REAL NOT NULL, loss_x REAL NOT NULL, loss_y REAL NOT NULL, bsat REAL NOT NULL,
    tol REAL NOT NULL, t_max REAL NOT NULL, source TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS powder_cores (
    name TEXT PRIMARY KEY, maker TEXT NOT NULL, od REAL NOT NULL, id REAL NOT NULL, ht REAL NOT NULL, le REAL NOT NULL,
    ae REAL NOT NULL, ve REAL NOT NULL, materials TEXT NOT NULL, source TEXT NOT NULL);
";

/// Wire construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireKind {
    /// Enamelled magnet wire (grade 1 / 2 / 3: insulation build).
    Enamelled,
    /// Triple-insulated wire: reinforced insulation on its own, no margin tape needed.
    Tiw,
    /// Fully insulated wire (IEC 60317-56): thicker enamel, rated by its grade.
    Fiw,
    /// Litz: `strands` enamelled strands of `d_bare` each.
    Litz,
}

impl WireKind {
    pub const ALL: [WireKind; 4] = [WireKind::Enamelled, WireKind::Tiw, WireKind::Fiw, WireKind::Litz];

    pub fn name(self) -> &'static str {
        match self {
            WireKind::Enamelled => "Enamelled",
            WireKind::Tiw => "TIW",
            WireKind::Fiw => "FIW",
            WireKind::Litz => "Litz",
        }
    }

    pub fn parse(s: &str) -> Option<WireKind> {
        WireKind::ALL.into_iter().find(|k| k.name() == s)
    }
}

/// One wire: bare copper diameter (per strand for litz), outer diameter over the insulation (whole bundle for
/// litz), and the insulation's rated voltage (V, 0 = not rated).
#[derive(Debug, Clone, PartialEq)]
pub struct WireRow {
    pub name: String,
    pub kind: WireKind,
    pub grade: String,
    pub d_bare: f64,
    pub d_outer: f64,
    pub strands: u32,
    pub v_insulation: f64,
    pub source: String,
}

/// One capacitor part (a bank row with count 1) with its type and voltage rating.
#[derive(Debug, Clone, PartialEq)]
pub struct CapRow {
    pub part: CapPart,
    pub kind: String,
    pub v_rated: f64,
    pub source: String,
}

/// The library file.
pub struct Db {
    conn: Connection,
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Db {
    /// Open (or create) the library file.
    pub fn open(path: &Path) -> Result<Db, String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Db::init(conn).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// An empty library in memory (tests).
    pub fn in_memory() -> Result<Db, String> {
        Db::init(Connection::open_in_memory().map_err(err)?)
    }

    fn init(conn: Connection) -> Result<Db, String> {
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
        if version > SCHEMA_VERSION {
            return Err(format!("made by a newer version (library version {version}, this app {SCHEMA_VERSION})"));
        }
        conn.execute_batch("PRAGMA foreign_keys = ON;").map_err(err)?;
        conn.execute_batch(SCHEMA).map_err(err)?;
        let mut db = Db { conn };
        if (1..3).contains(&version) {
            // Older libraries had no inductor parts: start the new table with the examples, as a new file does.
            db.seed_inductors()?;
        }
        if (1..4).contains(&version) {
            db.seed_powder()?;
        }
        db.conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};")).map_err(err)?;
        Ok(db)
    }

    /// Rows per table: cores, materials, wires, FETs, diodes, capacitors, inductors, powder materials, toroids.
    pub fn counts(&self) -> Result<[usize; 9], String> {
        let mut out = [0; 9];
        for (k, t) in ["cores", "materials", "wires", "fets", "diodes", "capacitors", "inductors", "powder_materials", "powder_cores"].iter().enumerate() {
            out[k] = self.conn.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).map_err(err)? as usize;
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> Result<bool, String> {
        Ok(self.counts()?.iter().all(|&n| n == 0))
    }

    // ---------------------------------------------------------------- cores and materials

    /// Run bulk writes as one transaction (one disk sync, all or nothing). The writers inside must not open their own.
    fn batched<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.conn.execute_batch("BEGIN").map_err(err)?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT").map_err(err)?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn put_material(&mut self, m: &Material, source: &str) -> Result<(), String> {
        let tx = self.conn.savepoint().map_err(err)?;
        tx.execute(
            "INSERT INTO materials (name, mu_i, bsat25, bsat100, f_max, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(name) DO UPDATE SET mu_i = ?2, bsat25 = ?3, bsat100 = ?4, f_max = ?5, source = ?6",
            params![m.name, m.mu_i, m.bsat25, m.bsat100, m.f_max, source],
        )
        .map_err(err)?;
        tx.execute("DELETE FROM material_fits WHERE material = ?1", params![m.name]).map_err(err)?;
        tx.execute("DELETE FROM material_rho WHERE material = ?1", params![m.name]).map_err(err)?;
        // In their order (the model takes the last set whose lower limit is at or below f; limits can repeat).
        for (k, (f_min, f)) in m.fits.iter().enumerate() {
            tx.execute(
                "INSERT INTO material_fits (material, seq, f_min, cm, x, y, ct, ct1, ct2) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![m.name, k as i64, f_min, f.cm, f.x, f.y, f.ct, f.ct1, f.ct2],
            )
            .map_err(err)?;
        }
        for (k, b) in m.resistivity.iter().enumerate() {
            tx.execute(
                "INSERT INTO material_rho (material, seq, f_max, slope, intercept, rho_hot) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![m.name, k as i64, b.f_max, b.slope, b.intercept, b.rho_hot],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }

    pub fn delete_material(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM materials WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    pub fn put_core(&mut self, c: &Core, source: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO cores (family, size, le, ae, amin, ve, lleg, bcf, hw, lav, materials, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(family, size) DO UPDATE SET le = ?3, ae = ?4, amin = ?5, ve = ?6, lleg = ?7, bcf = ?8,
                 hw = ?9, lav = ?10, materials = ?11, source = ?12",
                params![c.family, c.size, c.le, c.ae, c.amin, c.ve, c.lleg, c.bcf, c.hw, c.lav, c.materials.join(","), source],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn delete_core(&mut self, family: &str, size: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM cores WHERE family = ?1 AND size = ?2", params![family, size]).map(|_| ()).map_err(err)
    }

    /// Add a whole core / material library (e.g. a seed folder) in one transaction-sized step each.
    pub fn import_library(&mut self, lib: &Library, source: &str) -> Result<usize, String> {
        for m in &lib.materials {
            self.put_material(m, source)?;
        }
        let tx = self.conn.transaction().map_err(err)?;
        for c in &lib.cores {
            tx.execute(
                "INSERT INTO cores (family, size, le, ae, amin, ve, lleg, bcf, hw, lav, materials, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(family, size) DO UPDATE SET le = ?3, ae = ?4, amin = ?5, ve = ?6, lleg = ?7, bcf = ?8,
                 hw = ?9, lav = ?10, materials = ?11, source = ?12",
                params![c.family, c.size, c.le, c.ae, c.amin, c.ve, c.lleg, c.bcf, c.hw, c.lav, c.materials.join(","), source],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(lib.cores.len() + lib.materials.len())
    }

    /// Cores (in the order they were added) and materials, as the transformer tab uses them.
    pub fn library(&self) -> Result<Library, String> {
        let mut materials = Vec::new();
        {
            let mut q = self.conn.prepare("SELECT name, mu_i, bsat25, bsat100, f_max FROM materials ORDER BY rowid").map_err(err)?;
            let rows = q
                .query_map([], |r| {
                    Ok(Material {
                        name: r.get(0)?,
                        mu_i: r.get(1)?,
                        bsat25: r.get(2)?,
                        bsat100: r.get(3)?,
                        f_max: r.get(4)?,
                        fits: Vec::new(),
                        resistivity: Vec::new(),
                    })
                })
                .map_err(err)?;
            for m in rows {
                materials.push(m.map_err(err)?);
            }
        }
        let mut fits = self.conn.prepare("SELECT f_min, cm, x, y, ct, ct1, ct2 FROM material_fits WHERE material = ?1 ORDER BY seq").map_err(err)?;
        let mut rho = self.conn.prepare("SELECT f_max, slope, intercept, rho_hot FROM material_rho WHERE material = ?1 ORDER BY seq").map_err(err)?;
        for m in &mut materials {
            m.fits = fits
                .query_map(params![m.name], |r| Ok((r.get(0)?, LossFit { cm: r.get(1)?, x: r.get(2)?, y: r.get(3)?, ct: r.get(4)?, ct1: r.get(5)?, ct2: r.get(6)? })))
                .map_err(err)?
                .collect::<Result<_, _>>()
                .map_err(err)?;
            m.resistivity = rho
                .query_map(params![m.name], |r| Ok(RhoBand { f_max: r.get(0)?, slope: r.get(1)?, intercept: r.get(2)?, rho_hot: r.get(3)? }))
                .map_err(err)?
                .collect::<Result<_, _>>()
                .map_err(err)?;
        }
        let mut q = self.conn.prepare("SELECT family, size, le, ae, amin, ve, lleg, bcf, hw, lav, materials FROM cores ORDER BY rowid").map_err(err)?;
        let cores = q
            .query_map([], |r| {
                let mats: String = r.get(10)?;
                Ok(Core {
                    family: r.get(0)?,
                    size: r.get(1)?,
                    le: r.get(2)?,
                    ae: r.get(3)?,
                    amin: r.get(4)?,
                    ve: r.get(5)?,
                    lleg: r.get(6)?,
                    bcf: r.get(7)?,
                    hw: r.get(8)?,
                    lav: r.get(9)?,
                    materials: mats.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
                })
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(Library { cores, materials })
    }

    /// Where each core (by family and size) and material (by name) came from.
    pub fn sources(&self, table: &str) -> Result<Vec<(String, String)>, String> {
        let key = match table {
            "cores" => "family || ' ' || size",
            "materials" => "name",
            _ => return Err(format!("no table {table}")),
        };
        let mut q = self.conn.prepare(&format!("SELECT {key}, source FROM {table} ORDER BY rowid")).map_err(err)?;
        let v = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
        Ok(v)
    }

    // ---------------------------------------------------------------- wires

    pub fn put_wire(&mut self, w: &WireRow) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO wires (name, kind, grade, d_bare, d_outer, strands, v_insulation, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(name) DO UPDATE SET kind = ?2, grade = ?3, d_bare = ?4, d_outer = ?5, strands = ?6, v_insulation = ?7, source = ?8",
                params![w.name, w.kind.name(), w.grade, w.d_bare, w.d_outer, w.strands, w.v_insulation, w.source],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn delete_wire(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM wires WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    pub fn wires(&self) -> Result<Vec<WireRow>, String> {
        let mut q = self.conn.prepare("SELECT name, kind, grade, d_bare, d_outer, strands, v_insulation, source FROM wires ORDER BY kind, d_bare, name").map_err(err)?;
        let v = q
            .query_map([], |r| {
                let kind: String = r.get(1)?;
                Ok(WireRow {
                    name: r.get(0)?,
                    kind: WireKind::parse(&kind).unwrap_or(WireKind::Enamelled),
                    grade: r.get(2)?,
                    d_bare: r.get(3)?,
                    d_outer: r.get(4)?,
                    strands: r.get(5)?,
                    v_insulation: r.get(6)?,
                    source: r.get(7)?,
                })
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    /// A wire table (`Wires.csv`: Dcoat, Dcu in mm) as enamelled wires.
    pub fn import_wire_table(&mut self, path: &Path) -> Result<usize, String> {
        self.batched(|db| db.import_wire_table_rows(path))
    }

    fn import_wire_table_rows(&mut self, path: &Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut n = 0;
        for line in text.lines().skip(1) {
            let cols: Vec<f64> = line.split(',').filter_map(|s| s.trim().trim_matches('"').parse().ok()).collect();
            if let [d_coat, d_cu] = cols[..] {
                if d_cu > 0.0 && d_coat >= d_cu {
                    let w = WireRow {
                        name: format!("Enamelled {d_cu} mm"),
                        kind: WireKind::Enamelled,
                        grade: String::new(),
                        d_bare: d_cu * 1e-3,
                        d_outer: d_coat * 1e-3,
                        strands: 1,
                        v_insulation: 0.0,
                        source: SOURCE_WIRE_IMPORT.into(),
                    };
                    self.put_wire(&w)?;
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    // ---------------------------------------------------------------- FETs

    pub fn put_fet(&mut self, f: &Fet, source: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO fets (name, vds_max, rds_on, qgs, qgd, qg_th, qg, coss, vgs_th, v_miller, vsd, package, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(name) DO UPDATE SET vds_max = ?2, rds_on = ?3, qgs = ?4, qgd = ?5, qg_th = ?6, qg = ?7, coss = ?8,
                 vgs_th = ?9, v_miller = ?10, vsd = ?11, package = ?12, source = ?13",
                params![f.name, f.vds_max, f.rds_on, f.qgs, f.qgd, f.qg_th, f.qg, f.coss, f.vgs_th, f.v_miller, f.vsd, f.package, source],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn import_fets(&mut self, fets: &[Fet], source: &str) -> Result<usize, String> {
        let tx = self.conn.savepoint().map_err(err)?;
        for f in fets {
            tx.execute(
                "INSERT INTO fets (name, vds_max, rds_on, qgs, qgd, qg_th, qg, coss, vgs_th, v_miller, vsd, package, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(name) DO UPDATE SET vds_max = ?2, rds_on = ?3, qgs = ?4, qgd = ?5, qg_th = ?6, qg = ?7, coss = ?8,
                 vgs_th = ?9, v_miller = ?10, vsd = ?11, package = ?12, source = ?13",
                params![f.name, f.vds_max, f.rds_on, f.qgs, f.qgd, f.qg_th, f.qg, f.coss, f.vgs_th, f.v_miller, f.vsd, f.package, source],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(fets.len())
    }

    pub fn delete_fet(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM fets WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    /// FETs with their source, the user's first, then by name.
    pub fn fets(&self) -> Result<Vec<(Fet, String)>, String> {
        let mut q = self
            .conn
            .prepare(
                "SELECT name, vds_max, rds_on, qgs, qgd, qg_th, qg, coss, vgs_th, v_miller, vsd, package, source FROM fets
                 ORDER BY source <> 'user', name",
            )
            .map_err(err)?;
        let v = q
            .query_map([], |r| {
                Ok((
                    Fet {
                        name: r.get(0)?,
                        vds_max: r.get(1)?,
                        rds_on: r.get(2)?,
                        qgs: r.get(3)?,
                        qgd: r.get(4)?,
                        qg_th: r.get(5)?,
                        qg: r.get(6)?,
                        coss: r.get(7)?,
                        vgs_th: r.get(8)?,
                        v_miller: r.get(9)?,
                        vsd: r.get(10)?,
                        package: r.get(11)?,
                    },
                    r.get(12)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    pub fn fet_source(&self, name: &str) -> Result<Option<String>, String> {
        self.conn.query_row("SELECT source FROM fets WHERE name = ?1", params![name], |r| r.get(0)).optional().map_err(err)
    }

    // ---------------------------------------------------------------- diodes

    pub fn put_diode(&mut self, d: &Diode, package: &str, source: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO diodes (name, vf, rd, qrr, v_rrm, package, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(name) DO UPDATE SET vf = ?2, rd = ?3, qrr = ?4, v_rrm = ?5, package = ?6, source = ?7",
                params![d.name, d.vf, d.rd, d.qrr, d.v_rrm, package, source],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// Keep a diode as the user's own: values and source are replaced, an existing package is kept.
    pub fn save_user_diode(&mut self, d: &Diode) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO diodes (name, vf, rd, qrr, v_rrm, package, source) VALUES (?1, ?2, ?3, ?4, ?5, '', ?6)
                 ON CONFLICT(name) DO UPDATE SET vf = ?2, rd = ?3, qrr = ?4, v_rrm = ?5, source = ?6",
                params![d.name, d.vf, d.rd, d.qrr, d.v_rrm, SOURCE_USER],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn delete_diode(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM diodes WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    /// Diodes with their package and source, the user's first.
    pub fn diodes(&self) -> Result<Vec<(Diode, String, String)>, String> {
        let mut q = self.conn.prepare("SELECT name, vf, rd, qrr, v_rrm, package, source FROM diodes ORDER BY source <> 'user', name").map_err(err)?;
        let v = q
            .query_map([], |r| Ok((Diode { name: r.get(0)?, vf: r.get(1)?, rd: r.get(2)?, qrr: r.get(3)?, v_rrm: r.get(4)? }, r.get(5)?, r.get(6)?)))
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    // ---------------------------------------------------------------- capacitors

    pub fn put_capacitor(&mut self, c: &CapRow) -> Result<(), String> {
        let p = &c.part;
        self.conn
            .execute(
                "INSERT INTO capacitors (name, kind, c, v_rated, esr, esr_lf, esl, i_rms_max, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(name) DO UPDATE SET kind = ?2, c = ?3, v_rated = ?4, esr = ?5, esr_lf = ?6, esl = ?7, i_rms_max = ?8, source = ?9",
                params![p.name, c.kind, p.c, c.v_rated, p.esr, p.esr_lf, p.esl, p.i_rms_max, c.source],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn delete_capacitor(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM capacitors WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    /// Capacitors (count 1 each), the user's first.
    pub fn capacitors(&self) -> Result<Vec<CapRow>, String> {
        let mut q = self
            .conn
            .prepare("SELECT name, kind, c, v_rated, esr, esr_lf, esl, i_rms_max, source FROM capacitors ORDER BY source <> 'user', kind, c, name")
            .map_err(err)?;
        let v = q
            .query_map([], |r| {
                Ok(CapRow {
                    part: CapPart { name: r.get(0)?, count: 1, c: r.get(2)?, esr: r.get(4)?, esr_lf: r.get(5)?, esl: r.get(6)?, bias: Default::default(), i_rms_max: r.get(7)? },
                    kind: r.get(1)?,
                    v_rated: r.get(3)?,
                    source: r.get(8)?,
                })
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    // ---------------------------------------------------------------- inductors

    pub fn put_inductor(&mut self, p: &Part, source: &str) -> Result<(), String> {
        let (k, a, b) = p.loss.map_or((None, None, None), |l| (Some(l.k), Some(l.a), Some(l.b)));
        self.conn
            .execute(
                "INSERT INTO inductors (name, maker, size, l, tol, isat, isat_drop, irms, irms_rise, dcr, dcr_max, srf, t_max,
                 loss_k, loss_a, loss_b, curve, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                 ON CONFLICT(name) DO UPDATE SET maker = ?2, size = ?3, l = ?4, tol = ?5, isat = ?6, isat_drop = ?7, irms = ?8,
                 irms_rise = ?9, dcr = ?10, dcr_max = ?11, srf = ?12, t_max = ?13, loss_k = ?14, loss_a = ?15, loss_b = ?16,
                 curve = ?17, source = ?18",
                params![
                    p.name, p.maker, p.size, p.l, p.tol, p.isat, p.isat_drop, p.irms, p.irms_rise, p.dcr, p.dcr_max, p.srf, p.t_max, k, a, b,
                    opd_core::library::curve_text(&p.curve),
                    source
                ],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn import_inductors(&mut self, parts: &[Part], source: &str) -> Result<usize, String> {
        self.batched(|db| db.import_inductors_rows(parts, source))
    }

    fn import_inductors_rows(&mut self, parts: &[Part], source: &str) -> Result<usize, String> {
        for p in parts {
            self.put_inductor(p, source)?;
        }
        Ok(parts.len())
    }

    pub fn delete_inductor(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM inductors WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    /// Inductor parts with their source, by inductance then name.
    pub fn inductors(&self) -> Result<Vec<(Part, String)>, String> {
        let mut q = self
            .conn
            .prepare(
                "SELECT name, maker, size, l, tol, isat, isat_drop, irms, irms_rise, dcr, dcr_max, srf, t_max, loss_k, loss_a, loss_b,
                 curve, source FROM inductors ORDER BY l, name",
            )
            .map_err(err)?;
        let v = q
            .query_map([], |r| {
                let k: Option<f64> = r.get(13)?;
                let a: Option<f64> = r.get(14)?;
                let b: Option<f64> = r.get(15)?;
                let curve: String = r.get(16)?;
                Ok((
                    Part {
                        name: r.get(0)?,
                        maker: r.get(1)?,
                        size: r.get(2)?,
                        l: r.get(3)?,
                        tol: r.get(4)?,
                        isat: r.get(5)?,
                        isat_drop: r.get(6)?,
                        irms: r.get(7)?,
                        irms_rise: r.get(8)?,
                        dcr: r.get(9)?,
                        dcr_max: r.get(10)?,
                        srf: r.get(11)?,
                        t_max: r.get(12)?,
                        loss: k.map(|k| LossLaw { k, a: a.unwrap_or(0.0), b: b.unwrap_or(0.0) }),
                        curve: opd_core::library::parse_curve(&curve),
                    },
                    r.get(17)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    /// The made-up example inductors.
    pub fn seed_inductors(&mut self) -> Result<(), String> {
        self.batched(|db| db.seed_inductors_rows())
    }

    fn seed_inductors_rows(&mut self) -> Result<(), String> {
        for p in opd_core::inductor_part::examples() {
            self.put_inductor(&p, SOURCE_EXAMPLE)?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------- powder cores

    pub fn put_powder_material(&mut self, m: &powder::Material, source: &str) -> Result<(), String> {
        let (r, l) = (m.rolloff, m.loss);
        self.conn
            .execute(
                "INSERT INTO powder_materials (name, maker, mu_i, roll_a, roll_b, roll_c, loss_k, loss_x, loss_y, bsat, tol, t_max, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(name) DO UPDATE SET maker = ?2, mu_i = ?3, roll_a = ?4, roll_b = ?5, roll_c = ?6, loss_k = ?7, loss_x = ?8,
                 loss_y = ?9, bsat = ?10, tol = ?11, t_max = ?12, source = ?13",
                params![m.name, m.maker, m.mu_i, r.a, r.b, r.c, l.k, l.x, l.y, m.bsat, m.tol, m.t_max, source],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn import_powder_materials(&mut self, mats: &[powder::Material], source: &str) -> Result<usize, String> {
        self.batched(|db| db.import_powder_materials_rows(mats, source))
    }

    fn import_powder_materials_rows(&mut self, mats: &[powder::Material], source: &str) -> Result<usize, String> {
        for m in mats {
            self.put_powder_material(m, source)?;
        }
        Ok(mats.len())
    }

    pub fn delete_powder_material(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM powder_materials WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    /// Powder materials with their source, by maker, permeability and name.
    pub fn powder_materials(&self) -> Result<Vec<(powder::Material, String)>, String> {
        let mut q = self
            .conn
            .prepare(
                "SELECT name, maker, mu_i, roll_a, roll_b, roll_c, loss_k, loss_x, loss_y, bsat, tol, t_max, source FROM powder_materials
                 ORDER BY maker, mu_i, name",
            )
            .map_err(err)?;
        let v = q
            .query_map([], |r| {
                Ok((
                    powder::Material {
                        name: r.get(0)?,
                        maker: r.get(1)?,
                        mu_i: r.get(2)?,
                        rolloff: Rolloff { a: r.get(3)?, b: r.get(4)?, c: r.get(5)? },
                        loss: PowderLoss { k: r.get(6)?, x: r.get(7)?, y: r.get(8)? },
                        bsat: r.get(9)?,
                        tol: r.get(10)?,
                        t_max: r.get(11)?,
                    },
                    r.get(12)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    pub fn put_powder_core(&mut self, c: &Toroid, source: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO powder_cores (name, maker, od, id, ht, le, ae, ve, materials, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(name) DO UPDATE SET maker = ?2, od = ?3, id = ?4, ht = ?5, le = ?6, ae = ?7, ve = ?8, materials = ?9, source = ?10",
                params![c.name, c.maker, c.od, c.id, c.ht, c.le, c.ae, c.ve, c.materials.join(";"), source],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn import_powder_cores(&mut self, cores: &[Toroid], source: &str) -> Result<usize, String> {
        self.batched(|db| db.import_powder_cores_rows(cores, source))
    }

    fn import_powder_cores_rows(&mut self, cores: &[Toroid], source: &str) -> Result<usize, String> {
        for c in cores {
            self.put_powder_core(c, source)?;
        }
        Ok(cores.len())
    }

    pub fn delete_powder_core(&mut self, name: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM powder_cores WHERE name = ?1", params![name]).map(|_| ()).map_err(err)
    }

    /// Toroids with their source, by volume then name.
    pub fn powder_cores(&self) -> Result<Vec<(Toroid, String)>, String> {
        let mut q = self.conn.prepare("SELECT name, maker, od, id, ht, le, ae, ve, materials, source FROM powder_cores ORDER BY ve, name").map_err(err)?;
        let v = q
            .query_map([], |r| {
                let mats: String = r.get(8)?;
                Ok((
                    Toroid {
                        name: r.get(0)?,
                        maker: r.get(1)?,
                        od: r.get(2)?,
                        id: r.get(3)?,
                        ht: r.get(4)?,
                        le: r.get(5)?,
                        ae: r.get(6)?,
                        ve: r.get(7)?,
                        materials: mats.split([';', ',']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
                    },
                    r.get(9)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(v)
    }

    /// The made-up example powder materials and toroids.
    pub fn seed_powder(&mut self) -> Result<(), String> {
        self.batched(|db| db.seed_powder_rows())
    }

    fn seed_powder_rows(&mut self) -> Result<(), String> {
        for m in powder::example_materials() {
            self.put_powder_material(&m, SOURCE_EXAMPLE)?;
        }
        for c in powder::example_cores() {
            self.put_powder_core(&c, SOURCE_EXAMPLE)?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------- examples

    /// Starting rows for the tables no import fills, all marked as made-up (replace them with datasheet values):
    /// the app's example FET, SR FET, Schottky and capacitors, and one wire of each insulated kind.
    pub fn seed_examples(&mut self) -> Result<(), String> {
        self.batched(|db| db.seed_examples_rows())
    }

    fn seed_examples_rows(&mut self) -> Result<(), String> {
        let ex = SOURCE_EXAMPLE;
        self.put_fet(&Fet::example(), ex)?;
        self.put_fet(&opd_core::rectifier::example_sr_fet(), ex)?;
        self.put_diode(&Diode { name: "Schottky 150 V (made-up values)".into(), vf: 0.5, rd: 0.02, qrr: 0.0, v_rrm: 150.0 }, "SMA", ex)?;
        self.put_diode(&Diode { name: "Ultrafast 600 V (made-up values)".into(), vf: 0.9, rd: 0.05, qrr: 30e-9, v_rrm: 600.0 }, "SMB", ex)?;
        let cap = |name: &str, kind: &str, c: f64, v: f64, esr: f64, esr_lf: f64, esl: f64| CapRow {
            part: CapPart { name: name.into(), count: 1, c, esr, esr_lf, esl, bias: Default::default(), i_rms_max: 0.0 },
            kind: kind.into(),
            v_rated: v,
            source: ex.into(),
        };
        self.put_capacitor(&cap("Electrolytic 220 µF 400 V (made-up values)", "Electrolytic", 220e-6, 400.0, 0.15, 0.6, 20e-9))?;
        self.put_capacitor(&cap("Polymer 470 µF 25 V (made-up values)", "Polymer", 470e-6, 25.0, 0.008, 0.0, 5e-9))?;
        self.put_capacitor(&cap("Ceramic 10 µF 25 V (made-up values)", "Ceramic", 10e-6, 25.0, 0.003, 0.0, 2e-9))?;
        let wire = |name: &str, kind: WireKind, grade: &str, d_bare: f64, d_outer: f64, strands: u32, v: f64| WireRow {
            name: name.into(),
            kind,
            grade: grade.into(),
            d_bare,
            d_outer,
            strands,
            v_insulation: v,
            source: ex.into(),
        };
        self.put_wire(&wire("TIW 0.25 mm (made-up values)", WireKind::Tiw, "3 layers", 0.25e-3, 0.45e-3, 1, 3000.0))?;
        self.put_wire(&wire("FIW 0.25 mm (made-up values)", WireKind::Fiw, "FIW 6", 0.25e-3, 0.32e-3, 1, 0.0))?;
        self.put_wire(&wire("Litz 30 x 0.1 mm (made-up values)", WireKind::Litz, "", 0.1e-3, 0.75e-3, 30, 0.0))?;
        self.seed_inductors_rows()?;
        self.seed_powder_rows()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn material() -> Material {
        Material {
            name: "M1".into(),
            mu_i: 2000.0,
            bsat25: 0.47,
            bsat100: 0.38,
            fits: vec![(10e3, LossFit { cm: 2e-3, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 }), (200e3, LossFit { cm: 1e-3, x: 1.5, y: 2.7, ct: 1.9, ct1: 0.019, ct2: 9e-5 })],
            f_max: 400e3,
            resistivity: vec![RhoBand { f_max: 400e3, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        }
    }

    fn core(size: &str) -> Core {
        Core {
            family: "E".into(),
            size: size.into(),
            le: 70e-3,
            ae: 80e-6,
            amin: 75e-6,
            ve: 5.6e-6,
            lleg: 22e-3,
            bcf: 19e-3,
            hw: 5e-3,
            lav: 55e-3,
            materials: vec!["M1".into(), "M2".into()],
        }
    }

    #[test]
    fn saving_a_user_diode_keeps_its_package() {
        let mut db = Db::in_memory().unwrap();
        let d = Diode { name: "D1".into(), vf: 0.5, rd: 0.02, qrr: 0.0, v_rrm: 100.0 };
        db.put_diode(&d, "SMA", SOURCE_CORE_IMPORT).unwrap();
        db.save_user_diode(&Diode { vf: 0.6, ..d }).unwrap();
        let got = db.diodes().unwrap().into_iter().find(|x| x.0.name == "D1").unwrap();
        assert_eq!((got.0.vf, got.1.as_str(), got.2.as_str()), (0.6, "SMA", SOURCE_USER));
    }

    #[test]
    fn library_round_trip_keeps_order_and_fits() {
        let mut db = Db::in_memory().unwrap();
        assert!(db.is_empty().unwrap());
        let lib = Library { cores: vec![core("E30"), core("E20")], materials: vec![material()] };
        db.import_library(&lib, "test").unwrap();
        let back = db.library().unwrap();
        assert_eq!(back.cores, lib.cores, "same cores in the same order");
        assert_eq!(back.materials, lib.materials, "fits and resistivity bands come back");
        // Editing a core keeps its place; deleting a material removes its fits too.
        let mut c = core("E30");
        c.hw = 6e-3;
        db.put_core(&c, SOURCE_USER).unwrap();
        let back = db.library().unwrap();
        assert_eq!(back.cores[0].hw, 6e-3);
        assert_eq!(db.sources("cores").unwrap()[0], ("E E30".to_string(), SOURCE_USER.to_string()));
        db.delete_material("M1").unwrap();
        assert!(db.library().unwrap().materials.is_empty());
        let fits: i64 = db.conn.query_row("SELECT COUNT(*) FROM material_fits", [], |r| r.get(0)).unwrap();
        assert_eq!(fits, 0);
    }

    #[test]
    fn parts_put_list_delete() {
        let mut db = Db::in_memory().unwrap();
        db.seed_examples().unwrap();
        let [cores, materials, wires, fets, diodes, caps, inductors, pm, pc] = db.counts().unwrap();
        assert_eq!((cores, materials, wires, fets, diodes, caps, inductors, pm, pc), (0, 0, 3, 2, 2, 3, 3, 3, 3));
        // Powder materials and toroids come back as written.
        let mut mats: Vec<_> = db.powder_materials().unwrap().into_iter().map(|(m, _)| m).collect();
        mats.sort_by(|a, b| a.mu_i.total_cmp(&b.mu_i));
        assert_eq!(mats, powder::example_materials());
        let mut cores_back: Vec<_> = db.powder_cores().unwrap().into_iter().map(|(c, _)| c).collect();
        cores_back.sort_by(|a, b| a.name.cmp(&b.name));
        let mut ex_cores = powder::example_cores();
        ex_cores.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(cores_back, ex_cores);
        let mut t = ex_cores[0].clone();
        t.name = "Mine".into();
        t.materials = vec!["A".into(), "B".into()];
        db.put_powder_core(&t, SOURCE_USER).unwrap();
        assert!(db.powder_cores().unwrap().iter().any(|(c, s)| *c == t && s == SOURCE_USER));
        db.delete_powder_core("Mine").unwrap();
        db.delete_powder_material(&mats[0].name).unwrap();
        assert_eq!(db.powder_materials().unwrap().len(), 2);
        // Inductors come back with their curve and loss law; a part without a law stays without.
        let ex = opd_core::inductor_part::examples();
        let back: Vec<Part> = db.inductors().unwrap().into_iter().map(|(p, _)| p).collect();
        assert_eq!(back.len(), 3);
        for p in &ex {
            let b = back.iter().find(|b| b.name == p.name).unwrap();
            assert_eq!((b.l, b.loss, b.curve.len()), (p.l, p.loss, p.curve.len()));
        }
        let mut bare = ex[0].clone();
        bare.name = "Bare".into();
        bare.loss = None;
        db.put_inductor(&bare, SOURCE_USER).unwrap();
        assert!(db.inductors().unwrap().iter().any(|(p, s)| p.name == "Bare" && p.loss.is_none() && s == SOURCE_USER));
        db.delete_inductor("Bare").unwrap();
        let mut mine = Fet::example();
        mine.name = "Mine".into();
        mine.rds_on = 0.123;
        db.put_fet(&mine, SOURCE_USER).unwrap();
        let fets = db.fets().unwrap();
        assert_eq!(fets[0], (mine.clone(), SOURCE_USER.to_string()), "the user's parts first");
        assert_eq!(db.fet_source("Mine").unwrap().as_deref(), Some(SOURCE_USER));
        db.delete_fet("Mine").unwrap();
        assert_eq!(db.fet_source("Mine").unwrap(), None);
        let w = db.wires().unwrap();
        assert!(w.iter().any(|w| w.kind == WireKind::Tiw && w.v_insulation > 0.0));
        let c = db.capacitors().unwrap();
        assert!(c.iter().all(|c| c.part.count == 1 && c.v_rated > 0.0));
        let d = db.diodes().unwrap();
        assert!(d.iter().any(|(d, _, _)| d.qrr > 0.0));
    }

    #[test]
    fn file_reopens_and_newer_versions_are_refused() {
        let path = std::env::temp_dir().join(format!("opd_db_test_{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut db = Db::open(&path).unwrap();
            db.seed_examples().unwrap();
        }
        assert_eq!(Db::open(&path).unwrap().counts().unwrap()[3], 2);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&format!("PRAGMA user_version = {};", SCHEMA_VERSION + 1)).unwrap();
        }
        assert!(Db::open(&path).err().unwrap().contains("newer version"));
        let _ = std::fs::remove_file(&path);
    }

}
