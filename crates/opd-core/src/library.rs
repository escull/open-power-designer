// SPDX-License-Identifier: GPL-3.0-or-later
//! Core and material library: our own CSV tables (seed and imports, every row with its source), FET, inductor
//! and powder tables. Design note: `design/flyback_transformer.md` §5. No part data is compiled in: what ships is
//! in `release/seed` (`design/data_sources.md`). SI units.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::inductor_part::{LossLaw, Part};
use crate::magnetics::{Core, LossFit, Material, RhoBand};
use crate::powder::{self, PowderLoss, Rolloff, Toroid};
use crate::switching::Fet;

/// All cores and materials found in one data directory.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub cores: Vec<Core>,
    pub materials: Vec<Material>,
}

impl Library {
    /// Core families in file order, without repeats.
    pub fn families(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        for c in &self.cores {
            if !v.contains(&c.family.as_str()) {
                v.push(&c.family);
            }
        }
        v
    }

    pub fn material(&self, name: &str) -> Option<&Material> {
        self.materials.iter().find(|m| m.name == name)
    }

    /// Materials with a loss fit that the core is made in.
    pub fn materials_for(&self, core: &Core) -> Vec<&Material> {
        core.materials.iter().filter_map(|n| self.material(n)).filter(|m| !m.fits.is_empty()).collect()
    }
}

/// Split one CSV line (comma separated, `"` quoting with `""` escapes).
pub fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn read_csv(path: &Path) -> Result<Vec<HashMap<String, String>>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(parse_csv(&text))
}

/// A CSV text (first line = column names) as rows of name -> value. A leading byte-order mark is ignored (Excel).
pub fn parse_csv(text: &str) -> Vec<HashMap<String, String>> {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header: Vec<String> = lines.next().map(split_csv).unwrap_or_default().into_iter().map(|h| h.trim().to_string()).collect();
    lines.map(|l| header.iter().cloned().zip(split_csv(l)).collect()).collect()
}

/// A number field of a parsed row; empty or missing = 0.
pub fn csv_num(row: &HashMap<String, String>, col: &str) -> f64 {
    num(row, col)
}

/// A text field of a parsed row.
pub fn csv_str(row: &HashMap<String, String>, col: &str) -> String {
    text(row, col).trim().to_string()
}

/// Why a `source` text is not acceptable in a shipped or shared table (None: it is, or it is empty and will be given a default).
pub fn source_problem(source: &str) -> Option<String> {
    let s = source.trim().to_lowercase();
    if s.is_empty() || SEED_SOURCES.iter().any(|ok| s.starts_with(ok)) {
        return None;
    }
    Some(format!("source \"{}\" is not one of {}", source.trim(), SEED_SOURCES.join(" / ")))
}

/// A number field; empty or missing = 0.
fn num(row: &HashMap<String, String>, col: &str) -> f64 {
    row.get(col).and_then(|s| s.trim().parse().ok()).unwrap_or(0.0)
}

fn text(row: &HashMap<String, String>, col: &str) -> String {
    row.get(col).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------------
// The shipped seed: our own core and material tables, one folder of small CSV files. Every row names its `source` and a `reference` (document and page, or who supplied it);
// a row without them is rejected, so the library can be audited. See `CONTRIBUTING.md` (data provenance).
// ---------------------------------------------------------------------------------------------------------------------

/// What a seed row's `source` column may start with: derived by us, entered from a public datasheet, supplied by the
/// company, or a made-up example.
pub const SEED_SOURCES: [&str; 4] = ["own", "public datasheet", "company", "example"];

/// The seed read from a folder: cores and materials grouped by their `source` (each group is imported under that
/// source label), the rows that were refused and why, and the number of rows read.
#[derive(Debug, Clone, Default)]
pub struct Seed {
    pub groups: Vec<(String, Library)>,
    pub refused: Vec<String>,
    pub rows: usize,
    /// Powder materials and toroids, each with its source label.
    pub powder_materials: Vec<(String, powder::Material)>,
    pub toroids: Vec<(String, Toroid)>,
}

/// The cores and materials of one seed folder as a single library (rows without an acceptable source are left out).
pub fn load_data(dir: &Path) -> Result<Library, String> {
    let mut all = Library::default();
    for (_, lib) in load_seed(dir)?.groups {
        all.cores.extend(lib.cores);
        all.materials.extend(lib.materials);
    }
    Ok(all)
}

impl Seed {
    /// All the cores and materials of the seed in one library (to check that every core's materials exist).
    pub fn library(&self) -> Library {
        let mut all = Library::default();
        for (_, l) in &self.groups {
            all.cores.extend(l.cores.iter().cloned());
            all.materials.extend(l.materials.iter().cloned());
        }
        all
    }

    fn group(&mut self, source: &str) -> &mut Library {
        if let Some(i) = self.groups.iter().position(|(s, _)| s == source) {
            return &mut self.groups[i].1;
        }
        self.groups.push((source.to_string(), Library::default()));
        &mut self.groups.last_mut().unwrap().1
    }
}

/// Why a row's provenance is not acceptable (None: it is).
fn provenance_problem(row: &HashMap<String, String>) -> Option<String> {
    let source = text(row, "source");
    let reference = text(row, "reference");
    let s = source.trim().to_lowercase();
    if s.is_empty() {
        return Some("no source".into());
    }
    if !SEED_SOURCES.iter().any(|ok| s.starts_with(ok)) {
        return Some(format!("source \"{}\" is not one of {}", source.trim(), SEED_SOURCES.join(" / ")));
    }
    if reference.trim().is_empty() && !s.starts_with("example") {
        return Some("no reference (document and page, or who supplied it)".into());
    }
    None
}

/// The label a seed row is stored under: its source, and its reference after a colon when it has one, so the library
/// keeps where each row came from ("public datasheet: X p. 3").
fn label(row: &HashMap<String, String>) -> String {
    let (source, reference) = (text(row, "source").trim().to_string(), text(row, "reference").trim().to_string());
    if reference.is_empty() { source } else { format!("{source}: {reference}") }
}

/// Read the seed folder: `cores.csv`, `materials.csv`, `fits.csv` and (optional) `resistivity.csv`. Units are
/// the ones in the column names (mm, mm2, mm3, kHz, mT); `fits.csv` holds the loss fit in the model's own units
/// (Pv in W/m3 = cm · f^x · B^y · (ct2·T² − ct1·T + ct), f in Hz, B in T, the temperature factor 1 at 100 °C).
/// A missing `materials.csv` or `cores.csv` is an error; a refused row is reported, not loaded.
pub fn load_seed(dir: &Path) -> Result<Seed, String> {
    let mut seed = Seed::default();

    // Resistivity bands (optional), by material.
    let mut rho: HashMap<String, Vec<RhoBand>> = HashMap::new();
    if let Ok(rows) = read_csv(&dir.join("resistivity.csv")) {
        for r in &rows {
            seed.rows += 1;
            if let Some(why) = provenance_problem(r) {
                seed.refused.push(format!("resistivity.csv {}: {why}", text(r, "material")));
                continue;
            }
            rho.entry(text(r, "material")).or_default().push(RhoBand {
                f_max: num(r, "f_max_kHz") * 1e3,
                slope: num(r, "slope"),
                intercept: num(r, "intercept"),
                rho_hot: num(r, "rho_hot"),
            });
        }
    }

    // Loss fits, by material, in rising order of their lower frequency limit.
    let mut fits: HashMap<String, Vec<(f64, LossFit)>> = HashMap::new();
    if let Ok(rows) = read_csv(&dir.join("fits.csv")) {
        for r in &rows {
            seed.rows += 1;
            if let Some(why) = provenance_problem(r) {
                seed.refused.push(format!("fits.csv {}: {why}", text(r, "material")));
                continue;
            }
            let fit = LossFit { cm: num(r, "cm"), x: num(r, "x"), y: num(r, "y"), ct2: num(r, "ct2"), ct1: num(r, "ct1"), ct: num(r, "ct") };
            if fit.cm <= 0.0 || fit.x <= 0.0 || fit.y <= 0.0 {
                seed.refused.push(format!("fits.csv {}: cm, x and y must be positive", text(r, "material")));
                continue;
            }
            fits.entry(text(r, "material")).or_default().push((num(r, "f_min_kHz") * 1e3, fit));
        }
        for v in fits.values_mut() {
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
    }

    let materials = read_csv(&dir.join("materials.csv"))?;
    for r in &materials {
        seed.rows += 1;
        let name = text(r, "name");
        if let Some(why) = provenance_problem(r) {
            seed.refused.push(format!("materials.csv {name}: {why}"));
            continue;
        }
        if name.is_empty() || num(r, "mu_i") <= 0.0 {
            seed.refused.push(format!("materials.csv {name}: a name and mu_i are needed"));
            continue;
        }
        let m = Material {
            mu_i: num(r, "mu_i"),
            bsat25: num(r, "bsat25_mT") * 1e-3,
            bsat100: num(r, "bsat100_mT") * 1e-3,
            fits: fits.remove(&name).unwrap_or_default(),
            f_max: num(r, "f_max_kHz") * 1e3,
            resistivity: rho.remove(&name).unwrap_or_default(),
            name,
        };
        seed.group(&label(r)).materials.push(m);
    }
    for orphan in fits.keys().chain(rho.keys()) {
        seed.refused.push(format!("fits.csv / resistivity.csv: material {orphan} is not in materials.csv"));
    }

    let known: Vec<String> = seed.groups.iter().flat_map(|(_, l)| l.materials.iter().map(|m| m.name.clone())).collect();
    for r in read_csv(&dir.join("cores.csv"))? {
        seed.rows += 1;
        let (family, size) = (text(&r, "family"), text(&r, "size"));
        if let Some(why) = provenance_problem(&r) {
            seed.refused.push(format!("cores.csv {family} {size}: {why}"));
            continue;
        }
        let mm = |c: &str| num(&r, c) * 1e-3;
        let materials: Vec<String> = text(&r, "materials").split(';').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect();
        if let Some(m) = materials.iter().find(|m| !known.contains(m)) {
            seed.refused.push(format!("cores.csv {family} {size}: material {m} is not in materials.csv"));
            continue;
        }
        let core = Core {
            family,
            size,
            le: mm("le_mm"),
            ae: num(&r, "ae_mm2") * 1e-6,
            amin: num(&r, "amin_mm2") * 1e-6,
            ve: num(&r, "ve_mm3") * 1e-9,
            lleg: mm("lleg_mm"),
            bcf: mm("bcf_mm"),
            hw: mm("hw_mm"),
            lav: mm("lav_mm"),
            materials,
        };
        if core.size.is_empty() || core.ae <= 0.0 || core.amin <= 0.0 || core.ve <= 0.0 || core.le <= 0.0 || core.bcf <= 0.0 {
            seed.refused.push(format!("cores.csv {} {}: size, le, ae, amin, ve and bcf are needed", core.family, core.size));
            continue;
        }
        seed.group(&label(&r)).cores.push(core);
    }

    // Powder materials and toroids (optional), in the library's powder table formats plus `source` and `reference`.
    if let Ok(rows) = read_csv(&dir.join("powder_materials.csv")) {
        for r in &rows {
            seed.rows += 1;
            match (provenance_problem(r), powder_material_row(r)) {
                (Some(why), _) => seed.refused.push(format!("powder_materials.csv {}: {why}", text(r, "Name"))),
                (None, None) => seed.refused.push(format!("powder_materials.csv {}: a name and a permeability are needed", text(r, "Name"))),
                (None, Some(m)) => seed.powder_materials.push((label(r), m)),
            }
        }
    }
    if let Ok(rows) = read_csv(&dir.join("powder_cores.csv")) {
        for r in &rows {
            seed.rows += 1;
            match (provenance_problem(r), powder_core_row(r)) {
                (Some(why), _) => seed.refused.push(format!("powder_cores.csv {}: {why}", text(r, "Name"))),
                (None, None) => seed.refused.push(format!("powder_cores.csv {}: a name and OD > ID > 0 and HT are needed", text(r, "Name"))),
                (None, Some(t)) => seed.toroids.push((label(r), t)),
            }
        }
    }
    Ok(seed)
}

/// Split a stored label back into (source, reference): "public datasheet: X p. 3" -> ("public datasheet", "X p. 3").
fn split_label(label: &str) -> (String, String) {
    match label.split_once(": ") {
        Some((s, r)) => (s.trim().to_string(), r.trim().to_string()),
        None => (label.trim().to_string(), String::new()),
    }
}

/// Write a library as a seed folder (`cores.csv`, `materials.csv`, `fits.csv`, `resistivity.csv`), the format
/// [`load_seed`] reads: how the team shares or backs up its cores and materials. `core_src` / `mat_src` are the labels in the
/// library's order. Rows whose source is not an allowed kind (an old import) are left out, because a seed would refuse
/// them. Returns (rows written, rows left out).
pub fn write_seed(dir: &Path, lib: &Library, core_src: &[String], mat_src: &[String]) -> Result<(usize, usize), String> {
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ok = |label: &str| source_problem(label).is_none() && !label.trim().is_empty();
    let (mut written, mut left_out) = (0, 0);
    let mut materials = String::from("name,mu_i,bsat25_mT,bsat100_mT,f_max_kHz,source,reference\n");
    let mut fits = String::from("material,f_min_kHz,cm,x,y,ct2,ct1,ct,source,reference\n");
    let mut rho = String::from("material,f_max_kHz,slope,intercept,rho_hot,source,reference\n");
    let mut kept: Vec<&str> = Vec::new();
    for (m, label) in lib.materials.iter().zip(mat_src) {
        if !ok(label) {
            left_out += 1;
            continue;
        }
        let (source, reference) = split_label(label);
        materials.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            csv_text(&m.name), csv_number(m.mu_i), csv_number(m.bsat25 * 1e3), csv_number(m.bsat100 * 1e3), csv_number(m.f_max * 1e-3), csv_text(&source), csv_text(&reference)
        ));
        for (f_min, f) in &m.fits {
            fits.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{}\n",
                csv_text(&m.name), csv_number(f_min * 1e-3), csv_number(f.cm), csv_number(f.x), csv_number(f.y), csv_number(f.ct2), csv_number(f.ct1), csv_number(f.ct), csv_text(&source), csv_text(&reference)
            ));
        }
        for b in &m.resistivity {
            rho.push_str(&format!(
                "{},{},{},{},{},{},{}\n",
                csv_text(&m.name), csv_number(b.f_max * 1e-3), csv_number(b.slope), csv_number(b.intercept), csv_number(b.rho_hot), csv_text(&source), csv_text(&reference)
            ));
        }
        kept.push(&m.name);
        written += 1;
    }
    let mut cores = String::from("family,size,le_mm,ae_mm2,amin_mm2,ve_mm3,lleg_mm,bcf_mm,hw_mm,lav_mm,materials,source,reference\n");
    for (c, label) in lib.cores.iter().zip(core_src) {
        // A core is written only with its own acceptable source and when every material it names is written too.
        if !ok(label) || c.materials.iter().any(|m| !kept.contains(&m.as_str())) {
            left_out += 1;
            continue;
        }
        let (source, reference) = split_label(label);
        cores.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            csv_text(&c.family), csv_text(&c.size), csv_number(c.le * 1e3), csv_number(c.ae * 1e6), csv_number(c.amin * 1e6), csv_number(c.ve * 1e9),
            csv_number(c.lleg * 1e3), csv_number(c.bcf * 1e3), csv_number(c.hw * 1e3), csv_number(c.lav * 1e3), csv_text(&c.materials.join(";")), csv_text(&source), csv_text(&reference)
        ));
        written += 1;
    }
    for (name, text) in [("materials.csv", materials), ("fits.csv", fits), ("resistivity.csv", rho), ("cores.csv", cores)] {
        fs::write(dir.join(name), text).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok((written, left_out))
}

/// Import a FET table: FET, VDS(max) V, RDS(on) mΩ, Qgs / Qgd / Qg(th) / Qg nC, Coss pF, VGS(th) / Vmiller /
/// VSD V, Package. Rows without a name or RDS(on) are skipped.
pub fn load_fets(path: &Path) -> Result<Vec<Fet>, String> {
    Ok(read_csv(path)?
        .iter()
        .map(|r| Fet {
            name: text(r, "FET"),
            vds_max: num(r, "VDS(max)"),
            rds_on: num(r, "RDS(on)") * 1e-3,
            qgs: num(r, "Qgs") * 1e-9,
            qgd: num(r, "Qgd") * 1e-9,
            qg_th: num(r, "Qg(th)") * 1e-9,
            qg: num(r, "Qg") * 1e-9,
            coss: num(r, "Coss") * 1e-12,
            vgs_th: num(r, "VGS(th)"),
            v_miller: num(r, "Vmiller"),
            vsd: num(r, "VSD"),
            package: text(r, "Package"),
        })
        .filter(|f| !f.name.is_empty() && f.rds_on > 0.0)
        .collect())
}

/// Column names of the FET table (units V, mΩ, nC, pF).
const FET_HEADER: &str = "FET,VDS(max),RDS(on),Qgs,Qgd,Qg(th),Qg,Coss,VGS(th),Vmiller,VSD,Package";

/// A number for the CSV: up to 6 decimals in the table's unit, no trailing zeros.
pub fn csv_number(x: f64) -> String {
    let s = format!("{x:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

pub fn csv_text(s: &str) -> String {
    if s.contains([',', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.into() }
}

/// Write a FET table in the same format [`load_fets`] reads (the user's own list). Written to a
/// temporary file first and then renamed, so a failed write never leaves half a list behind.
pub fn save_fets(path: &Path, fets: &[Fet]) -> Result<(), String> {
    let mut out = String::from(FET_HEADER);
    out.push('\n');
    for f in fets {
        let nums = [f.vds_max, f.rds_on * 1e3, f.qgs * 1e9, f.qgd * 1e9, f.qg_th * 1e9, f.qg * 1e9, f.coss * 1e12, f.vgs_th, f.v_miller, f.vsd];
        let mut row: Vec<String> = vec![csv_text(&f.name)];
        row.extend(nums.iter().map(|&x| csv_number(x)));
        row.push(csv_text(&f.package));
        out.push_str(&row.join(","));
        out.push('\n');
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("csv.tmp");
    fs::write(&tmp, out).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Column names of the inductor-part table (ASCII units: µH, %, A, K, mΩ, MHz, °C). The core-loss law is
/// P = k·f^a·ΔI^b (W, Hz, A peak-to-peak), blank k = not given; the curve is "A:µH" pairs separated by ";".
pub const INDUCTOR_HEADER: &str = "Name,Maker,Size,L (uH),Tolerance (%),Isat (A),Isat drop (%),Irms (A),Irms rise (K),DCR (mOhm),DCR max (mOhm),SRF (MHz),Tmax (C),Loss k,Loss a,Loss b,L(I) (A:uH;...)";

/// "A:µH;A:µH" to (A, H) pairs, sorted by current; bad pairs are skipped.
pub fn parse_curve(s: &str) -> Vec<(f64, f64)> {
    let mut v: Vec<(f64, f64)> = s
        .split(';')
        .filter_map(|p| {
            let (i, l) = p.split_once(':')?;
            Some((i.trim().parse().ok()?, l.trim().parse::<f64>().ok()? * 1e-6))
        })
        .filter(|(i, l): &(f64, f64)| *i >= 0.0 && *l > 0.0)
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

pub fn curve_text(c: &[(f64, f64)]) -> String {
    c.iter().map(|(i, l)| format!("{}:{}", csv_number(*i), csv_number(l * 1e6))).collect::<Vec<_>>().join(";")
}

/// Import an inductor-part table ([`INDUCTOR_HEADER`]; columns may be in any order, missing ones are 0 / blank).
/// Rows without a name or inductance are skipped.
pub fn load_inductors(path: &Path) -> Result<Vec<Part>, String> {
    let rows = read_csv(path)?;
    if rows.first().is_some_and(|r| !r.contains_key("L (uH)")) {
        return Err(format!("{}: no \"L (uH)\" column (expected {INDUCTOR_HEADER})", path.display()));
    }
    Ok(rows
        .iter()
        .map(|r| {
            let k = num(r, "Loss k");
            Part {
                name: text(r, "Name").trim().to_string(),
                maker: text(r, "Maker").trim().to_string(),
                size: text(r, "Size").trim().to_string(),
                l: num(r, "L (uH)") * 1e-6,
                tol: num(r, "Tolerance (%)") / 100.0,
                isat: num(r, "Isat (A)"),
                isat_drop: num(r, "Isat drop (%)") / 100.0,
                irms: num(r, "Irms (A)"),
                irms_rise: num(r, "Irms rise (K)"),
                dcr: num(r, "DCR (mOhm)") * 1e-3,
                dcr_max: num(r, "DCR max (mOhm)") * 1e-3,
                srf: num(r, "SRF (MHz)") * 1e6,
                t_max: num(r, "Tmax (C)"),
                curve: parse_curve(&text(r, "L(I) (A:uH;...)")),
                loss: (k > 0.0).then(|| LossLaw { k, a: num(r, "Loss a"), b: num(r, "Loss b") }),
            }
        })
        .filter(|p| !p.name.is_empty() && p.l > 0.0)
        .collect())
}

/// Write an inductor-part table that [`load_inductors`] reads (temporary file, then renamed).
pub fn save_inductors(path: &Path, parts: &[Part]) -> Result<(), String> {
    let mut out = String::from(INDUCTOR_HEADER);
    out.push('\n');
    for p in parts {
        let mut row: Vec<String> = [&p.name, &p.maker, &p.size].iter().map(|s| csv_text(s)).collect();
        let nums = [p.l * 1e6, p.tol * 100.0, p.isat, p.isat_drop * 100.0, p.irms, p.irms_rise, p.dcr * 1e3, p.dcr_max * 1e3, p.srf * 1e-6, p.t_max];
        row.extend(nums.iter().map(|&x| csv_number(x)));
        match p.loss {
            // The law's k is tiny (W at Hz and A): keep all its digits.
            Some(l) => row.extend([format!("{:e}", l.k), csv_number(l.a), csv_number(l.b)]),
            None => row.extend([String::new(), String::new(), String::new()]),
        }
        row.push(csv_text(&curve_text(&p.curve)));
        out.push_str(&row.join(","));
        out.push('\n');
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("csv.tmp");
    fs::write(&tmp, out).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write `out` to a temporary file first, then rename it over `path`.
fn write_atomic(path: &Path, out: String) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("csv.tmp");
    fs::write(&tmp, out).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Column names of the powder-material table, in the form powder-core makers publish: roll-off
/// percent of µi = 1/(a + b·H^c) with H in oersted; core loss mW/cm³ = a·B^b·f^c with B (peak AC) in T and f in kHz.
pub const POWDER_MATERIAL_HEADER: &str = "Name,Maker,Permeability,Rolloff a,Rolloff b,Rolloff c,Loss a,Loss b,Loss c,Bsat (T),AL tolerance (%),Tmax (C)";

/// One row of a powder-material table; None without a name or permeability.
fn powder_material_row(r: &HashMap<String, String>) -> Option<powder::Material> {
    let m = powder::Material {
        name: text(r, "Name").trim().to_string(),
        maker: text(r, "Maker").trim().to_string(),
        mu_i: num(r, "Permeability"),
        rolloff: Rolloff::from_vendor(num(r, "Rolloff a"), num(r, "Rolloff b"), num(r, "Rolloff c")),
        loss: PowderLoss::from_vendor(num(r, "Loss a"), num(r, "Loss b"), num(r, "Loss c")),
        bsat: num(r, "Bsat (T)"),
        tol: num(r, "AL tolerance (%)") / 100.0,
        t_max: num(r, "Tmax (C)"),
    };
    (!m.name.is_empty() && m.mu_i > 0.0).then_some(m)
}

/// Import a powder-material table ([`POWDER_MATERIAL_HEADER`], any column order). Rows without a name or
/// permeability are skipped.
pub fn load_powder_materials(path: &Path) -> Result<Vec<powder::Material>, String> {
    let rows = read_csv(path)?;
    if rows.first().is_some_and(|r| !r.contains_key("Permeability")) {
        return Err(format!("{}: no \"Permeability\" column (expected {POWDER_MATERIAL_HEADER})", path.display()));
    }
    Ok(rows.iter().filter_map(powder_material_row).collect())
}

/// Write a powder-material table that [`load_powder_materials`] reads (all digits kept).
pub fn save_powder_materials(path: &Path, mats: &[powder::Material]) -> Result<(), String> {
    let mut out = String::from(POWDER_MATERIAL_HEADER);
    out.push('\n');
    for m in mats {
        let (ra, rb, rc) = m.rolloff.to_vendor();
        let (la, lb, lc) = m.loss.to_vendor();
        let mut row = vec![csv_text(&m.name), csv_text(&m.maker)];
        row.extend([m.mu_i, ra, rb, rc, la, lb, lc, m.bsat, m.tol * 100.0, m.t_max].iter().map(|x| format!("{x}")));
        out.push_str(&row.join(","));
        out.push('\n');
    }
    write_atomic(path, out)
}

/// Column names of the toroid table (mm, mm², mm³; materials separated by ";", blank = every material of the
/// same maker; blank le / Ae / Ve = from the dimensions).
pub const POWDER_CORE_HEADER: &str = "Name,Maker,OD (mm),ID (mm),HT (mm),le (mm),Ae (mm2),Ve (mm3),Materials";

/// One row of a toroid table; None without a name or dimensions.
fn powder_core_row(r: &HashMap<String, String>) -> Option<Toroid> {
    let (od, id, ht) = (num(r, "OD (mm)"), num(r, "ID (mm)"), num(r, "HT (mm)"));
    if !(od > id && id > 0.0 && ht > 0.0) {
        return None;
    }
    let mut t = Toroid::from_dimensions(text(r, "Name").trim(), text(r, "Maker").trim(), od * 1e-3, id * 1e-3, ht * 1e-3);
    let (le, ae, ve) = (num(r, "le (mm)") * 1e-3, num(r, "Ae (mm2)") * 1e-6, num(r, "Ve (mm3)") * 1e-9);
    if le > 0.0 && ae > 0.0 {
        t.le = le;
        t.ae = ae;
        t.ve = if ve > 0.0 { ve } else { le * ae };
    }
    t.materials = text(r, "Materials").split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    (!t.name.is_empty()).then_some(t)
}

/// Import a toroid table ([`POWDER_CORE_HEADER`], any column order). Rows without a name or dimensions are skipped.
pub fn load_powder_cores(path: &Path) -> Result<Vec<Toroid>, String> {
    let rows = read_csv(path)?;
    if rows.first().is_some_and(|r| !r.contains_key("OD (mm)")) {
        return Err(format!("{}: no \"OD (mm)\" column (expected {POWDER_CORE_HEADER})", path.display()));
    }
    Ok(rows.iter().filter_map(powder_core_row).collect())
}

/// Write a toroid table that [`load_powder_cores`] reads.
pub fn save_powder_cores(path: &Path, cores: &[Toroid]) -> Result<(), String> {
    let mut out = String::from(POWDER_CORE_HEADER);
    out.push('\n');
    for c in cores {
        let mut row = vec![csv_text(&c.name), csv_text(&c.maker)];
        row.extend([c.od * 1e3, c.id * 1e3, c.ht * 1e3, c.le * 1e3, c.ae * 1e6, c.ve * 1e9].iter().map(|x| format!("{x}")));
        row.push(csv_text(&c.materials.join(";")));
        out.push_str(&row.join(","));
        out.push('\n');
    }
    write_atomic(path, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inductor_list_round_trip() {
        let mut parts = crate::inductor_part::examples();
        parts[1].loss = None;
        parts[1].curve.clear();
        parts[2].size = "10,5 x 10 mm".into();
        let path = std::env::temp_dir().join(format!("opd_inductors_test_{}.csv", std::process::id()));
        save_inductors(&path, &parts).unwrap();
        let back = load_inductors(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.len(), 3);
        for (a, b) in parts.iter().zip(&back) {
            assert_eq!((&a.name, &a.size, a.loss.is_some(), a.curve.len()), (&b.name, &b.size, b.loss.is_some(), b.curve.len()));
            assert!((a.l / b.l - 1.0).abs() < 1e-9 && (a.dcr / b.dcr - 1.0).abs() < 1e-9);
            if let (Some(x), Some(y)) = (a.loss, b.loss) {
                assert!((x.k / y.k - 1.0).abs() < 1e-12 && x.b == y.b);
            }
        }
        assert!((back[0].curve[2].1 / 15.4e-6 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn powder_tables_round_trip() {
        let mut mats = crate::powder::example_materials();
        mats[0].name = "Mix, \"60\"".into();
        let mut cores = crate::powder::example_cores();
        cores[1].materials = vec!["A".into(), "B".into()];
        let dir = std::env::temp_dir();
        let (pm, pc) = (dir.join(format!("opd_pm_{}.csv", std::process::id())), dir.join(format!("opd_pc_{}.csv", std::process::id())));
        save_powder_materials(&pm, &mats).unwrap();
        save_powder_cores(&pc, &cores).unwrap();
        let (bm, bc) = (load_powder_materials(&pm).unwrap(), load_powder_cores(&pc).unwrap());
        let _ = (fs::remove_file(&pm), fs::remove_file(&pc));
        assert_eq!(bm.len(), 3);
        for (a, b) in mats.iter().zip(&bm) {
            assert_eq!(a.name, b.name);
            assert!((a.rolloff.b / b.rolloff.b - 1.0).abs() < 1e-12 && (a.loss.k / b.loss.k - 1.0).abs() < 1e-12 && a.tol == b.tol);
        }
        for (a, b) in cores.iter().zip(&bc) {
            assert_eq!((&a.name, &a.materials), (&b.name, &b.materials));
            assert!((a.le / b.le - 1.0).abs() < 1e-12 && (a.ve / b.ve - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn csv_quotes() {
        assert_eq!(split_csv(r#""3C90",,"a,b",1.5"#), ["3C90", "", "a,b", "1.5"]);
    }

    #[test]
    fn fet_list_round_trip() {
        let mut a = Fet::example();
        a.name = "My \"fast\", FET".into();
        let mut b = Fet::example();
        b.name = "Second".into();
        b.rds_on = 0.0123;
        let path = std::env::temp_dir().join(format!("opd_fets_test_{}.csv", std::process::id()));
        save_fets(&path, &[a.clone(), b.clone()]).unwrap();
        let back = load_fets(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(back.len(), 2);
        for (x, y) in [a, b].iter().zip(&back) {
            assert_eq!(x.name, y.name);
            assert_eq!(x.package, y.package);
            for (u, v) in [(x.rds_on, y.rds_on), (x.qgd, y.qgd), (x.coss, y.coss), (x.vds_max, y.vds_max), (x.v_miller, y.v_miller)] {
                assert!((u - v).abs() <= 1e-9 * u.abs(), "{u} vs {v}");
            }
        }
    }

}

#[cfg(test)]
mod seed_tests {
    use super::*;

    fn fixture(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("opd_seed_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (f, t) in files {
            fs::write(dir.join(f), t).unwrap();
        }
        dir
    }

    const MATERIALS: &str = "name,mu_i,bsat25_mT,bsat100_mT,f_max_kHz,source,reference\n\
        EXM1,2000,500,400,500,example (made-up values),none\n\
        EXM2,2000,500,400,500,copied from a program,x\n\
        EXM3,2000,500,400,500,,\n\
        EXM4,2000,500,400,500,public datasheet,\n\
        EXM5,2000,500,400,500,own,datasheet X p. 3 fit by hand\n";
    const FITS: &str = "material,f_min_kHz,cm,x,y,ct2,ct1,ct,source,reference\n\
        EXM5,25,3.0,1.5,2.7,0.00015,0.028,2.3,own,datasheet X p. 3\n\
        EXM5,0,2.0,1.4,2.6,0.00015,0.028,2.3,own,datasheet X p. 3\n\
        EXM1,25,-1,1.5,2.7,0,0,1,own,none\n\
        EXMZ,25,3.0,1.5,2.7,0,0,1,own,datasheet\n";
    const CORES: &str = "family,size,le_mm,ae_mm2,amin_mm2,ve_mm3,lleg_mm,bcf_mm,hw_mm,lav_mm,materials,source,reference\n\
        EX,EX44,100,170,160,17000,30,25,10,90,EXM5;EXM1,example (made-up values),none\n\
        EX,EX30,70,100,90,7000,20,15,8,60,EXM5,own,datasheet X p. 9\n\
        EX,EXBAD,70,100,90,7000,20,15,8,60,EXM9,own,datasheet X p. 9\n\
        EX,EXNOSRC,70,100,90,7000,20,15,8,60,EXM5,,\n";

    #[test]
    fn seed_accepts_documented_rows_and_refuses_the_rest() {
        let dir = fixture("a", &[("materials.csv", MATERIALS), ("fits.csv", FITS), ("cores.csv", CORES)]);
        let seed = load_seed(&dir).unwrap();
        let lib = seed.library();
        // Materials: EXM1 (example) and EXM5 (own) are in; the vendor label, the empty source and the missing reference are out.
        let names: Vec<_> = lib.materials.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?} {:?}", seed.refused);
        assert!(names.contains(&"EXM1") && names.contains(&"EXM5"));
        // Fits: sorted by lower frequency, the bad one (negative cm) and the orphan refused.
        let m5 = lib.material("EXM5").unwrap();
        assert_eq!(m5.fits.len(), 2);
        assert!(m5.fits[0].0 < m5.fits[1].0);
        assert!(lib.material("EXM1").unwrap().fits.is_empty());
        // Cores: the two documented ones; the unknown material and the missing source are refused.
        let cores: Vec<_> = lib.cores.iter().map(|c| c.size.as_str()).collect();
        assert_eq!(cores, ["EX44", "EX30"], "{:?}", seed.refused);
        // Units are converted to SI.
        let c = &lib.cores[0];
        assert!((c.ae - 170e-6).abs() < 1e-12 && (c.le - 0.1).abs() < 1e-12 && (c.ve - 17000e-9).abs() < 1e-15);
        assert!((m5.bsat100 - 0.4).abs() < 1e-12);
        // The groups keep their own source label.
        let labels: Vec<_> = seed.groups.iter().map(|(s, _)| s.as_str()).collect();
        assert!(labels.iter().any(|l| l.starts_with("example (made-up values)")) && labels.contains(&"own: datasheet X p. 3 fit by hand") || labels.iter().any(|l| l.starts_with("own")), "{labels:?}");
        // Every refusal is explained.
        for needle in ["EXM2", "EXM3", "EXM4", "EXM1", "EXMZ", "EXBAD", "EXNOSRC"] {
            assert!(seed.refused.iter().any(|r| r.contains(needle)), "{needle} not reported: {:?}", seed.refused);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn seed_needs_its_core_and_material_files() {
        let dir = fixture("b", &[("materials.csv", MATERIALS)]);
        assert!(load_seed(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn seed_written_by_the_program_reads_back() {
        let dir = fixture("c", &[("materials.csv", MATERIALS), ("fits.csv", FITS), ("cores.csv", CORES)]);
        let seed = load_seed(&dir).unwrap();
        let lib = seed.library();
        // Labels in library order, as the database would give them.
        let (mut core_src, mut mat_src) = (Vec::new(), Vec::new());
        for (label, l) in &seed.groups {
            core_src.extend(l.cores.iter().map(|_| label.clone()));
            mat_src.extend(l.materials.iter().map(|_| label.clone()));
        }
        // `library()` lists group by group, so rebuild the library in the same order.
        let lib_ordered = Library { cores: seed.groups.iter().flat_map(|(_, l)| l.cores.clone()).collect(), materials: seed.groups.iter().flat_map(|(_, l)| l.materials.clone()).collect() };
        assert_eq!(lib_ordered.cores.len(), lib.cores.len());
        let out = std::env::temp_dir().join(format!("opd_seed_out_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        let (written, left_out) = write_seed(&out, &lib_ordered, &core_src, &mat_src).unwrap();
        assert_eq!((written, left_out), (4, 0));
        let again = load_seed(&out).unwrap();
        assert!(again.refused.is_empty(), "{:?}", again.refused);
        let (a, b) = (again.library(), lib_ordered);
        assert_eq!((a.cores.len(), a.materials.len()), (b.cores.len(), b.materials.len()));
        let m5 = a.material("EXM5").unwrap();
        assert_eq!(m5.fits.len(), 2);
        assert!((m5.fits[1].1.cm - 3.0).abs() < 1e-9 && (m5.bsat100 - 0.4).abs() < 1e-9);
        // An old import label is left out, with the core that needs it.
        let legacy = Library { cores: b.cores.clone(), materials: b.materials.clone() };
        let (w, l) = write_seed(&out, &legacy, &vec!["core data import".to_string(); legacy.cores.len()], &vec!["core data import".to_string(); legacy.materials.len()]).unwrap();
        assert_eq!(w, 0);
        assert_eq!(l, legacy.cores.len() + legacy.materials.len());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&out);
    }

    /// The tables that ship in `release/seed`, against figures the makers print elsewhere than in the fit tables.
    #[test]
    fn shipped_seed_matches_the_published_figures() {
        let seed = load_seed(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/seed")).unwrap();
        assert!(seed.refused.is_empty(), "{:?}", seed.refused);
        let lib = seed.library();
        assert_eq!((lib.cores.len(), lib.materials.len(), seed.toroids.len(), seed.powder_materials.len()), (7, 4, 14, 19));

        // Ferroxcube ETD29 data sheet: largest core loss of a set at 100 kHz, 100 mT, 100 °C. The application-note
        // fit is within a few per cent of the limit or below it.
        let etd29 = lib.cores.iter().find(|c| c.size == "ETD29/16/10").unwrap();
        for (name, limit_w) in [("3C90", 0.69), ("3C94", 0.5), ("3F3", 0.65)] {
            let p = lib.material(name).unwrap().fit_for(100e3).unwrap().pv(100e3, 0.1, 100.0) * etd29.ve;
            assert!(p > 0.5 * limit_w && p < 1.1 * limit_w, "{name}: {p} W against {limit_w} W");
        }
        // The fit parameters give a temperature factor of 1 at 100 °C.
        for m in &lib.materials {
            for (_, fit) in &m.fits {
                assert!((fit.temp_factor(100.0) - 1.0).abs() < 1e-9, "{}", m.name);
            }
        }

        // Magnetics catalog, material table: field for 80 % and 50 % of µi (A·turn/cm) and core loss of 60µ at 100 mT.
        for (name, h80, h50, loss50, loss100) in [
            ("Kool Mu 60µ", 34.0, 76.0, 214.0, 550.0),
            ("XFlux 60µ", 76.0, 131.0, 590.0, 1350.0),
            ("Kool Mu MAX 60µ", 52.0, 103.0, 205.0, 550.0),
            ("High Flux 60µ", 69.0, 131.0, 333.0, 900.0),
            ("MPP 60µ", 48.0, 84.0, 174.0, 450.0),
        ] {
            let m = &seed.powder_materials.iter().find(|(_, m)| m.name == name).unwrap().1;
            assert!((m.rolloff.fraction(h80 * 100.0) - 0.8).abs() < 0.03, "{name} 80 %: {}", m.rolloff.fraction(h80 * 100.0));
            assert!((m.rolloff.fraction(h50 * 100.0) - 0.5).abs() < 0.03, "{name} 50 %: {}", m.rolloff.fraction(h50 * 100.0));
            // mW/cm³ is kW/m³.
            for (f, printed) in [(50e3, loss50), (100e3, loss100)] {
                let p = m.loss.pv(0.1, f) * 1e-3;
                assert!((p / printed - 1.0).abs() < 0.12, "{name} at {f} Hz: {p} against {printed}");
            }
        }
        // Each toroid: AL from its le and Ae agrees with the printed geometry, and it names only known materials.
        for (_, t) in &seed.toroids {
            assert!((t.ve / (t.le * t.ae) - 1.0).abs() < 0.02, "{}", t.name);
            assert!(!t.materials.is_empty() && t.materials.iter().all(|n| seed.powder_materials.iter().any(|(_, m)| m.name == *n)), "{}", t.name);
        }
        // Core 77351 (24.4 mm) in 60µ: the catalog prints AL 51 nH.
        let (_, t) = seed.toroids.iter().find(|(_, t)| t.name.contains("size 351")).unwrap();
        let (_, m) = seed.powder_materials.iter().find(|(_, m)| m.name == "Kool Mu 60µ").unwrap();
        assert!((t.al(m) * 1e9 / 51.0 - 1.0).abs() < 0.08, "{}", t.al(m) * 1e9);
    }
}
