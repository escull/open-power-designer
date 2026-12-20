// SPDX-License-Identifier: GPL-3.0-or-later
//! CSV in and out for the library tables that had none (Beta, 2026-11-15): diodes, capacitors and wires, so the team can
//! load its own approved parts. One neutral format per table, units in the column names, a `source` column on every
//! row. A blank source becomes "company (import <file>)"; a source that is not one of the allowed kinds
//! (`opd_core::library::SEED_SOURCES`) refuses the row, so nothing without provenance enters the shared library.
//! "Export first to get a template" works for every table.

use opd_core::capacitors::{Bias, CapPart};
use opd_core::library::{csv_num, csv_number, csv_str, csv_text, parse_csv, source_problem};
use opd_core::rectifier::Diode;

use crate::{CapRow, WireKind, WireRow};

pub const DIODE_HEADER: &str = "name,vf_V,rd_mohm,qrr_nC,v_rrm_V,package,source";
pub const CAP_HEADER: &str = "name,kind,c_uF,esr_mohm,esr_lf_mohm,esl_nH,i_rms_A,v_rated_V,dc_bias,source";
pub const WIRE_HEADER: &str = "name,kind,grade,d_bare_mm,d_outer_mm,strands,v_insulation_V,source";

/// What an import found: the rows accepted and why others were refused.
#[derive(Debug, Clone)]
pub struct Parsed<T> {
    pub rows: Vec<T>,
    pub refused: Vec<String>,
}

impl<T> Default for Parsed<T> {
    fn default() -> Self {
        Parsed { rows: Vec::new(), refused: Vec::new() }
    }
}

fn row_source(row: &std::collections::HashMap<String, String>, default: &str) -> Result<String, String> {
    let s = csv_str(row, "source");
    match source_problem(&s) {
        Some(why) => Err(why),
        None if s.is_empty() => Ok(default.to_string()),
        None => Ok(s),
    }
}

pub fn diodes_to_csv(rows: &[(Diode, String, String)]) -> String {
    let mut out = format!("{DIODE_HEADER}\n");
    for (d, package, source) in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            csv_text(&d.name),
            csv_number(d.vf),
            csv_number(d.rd * 1e3),
            csv_number(d.qrr * 1e9),
            csv_number(d.v_rrm),
            csv_text(package),
            csv_text(source)
        ));
    }
    out
}

/// Diodes as (diode, package, source).
pub fn diodes_from_csv(text: &str, default_source: &str) -> Parsed<(Diode, String, String)> {
    let mut p = Parsed::default();
    for r in parse_csv(text) {
        let name = csv_str(&r, "name");
        let source = match row_source(&r, default_source) {
            Ok(s) => s,
            Err(why) => {
                p.refused.push(format!("{name}: {why}"));
                continue;
            }
        };
        let d = Diode { name: name.clone(), vf: csv_num(&r, "vf_V"), rd: csv_num(&r, "rd_mohm") * 1e-3, qrr: csv_num(&r, "qrr_nC") * 1e-9, v_rrm: csv_num(&r, "v_rrm_V") };
        if name.is_empty() || d.v_rrm <= 0.0 || d.vf < 0.0 || d.rd < 0.0 || d.qrr < 0.0 {
            p.refused.push(format!("{name}: a name and a positive v_rrm_V are needed (vf, rd, qrr not negative)"));
            continue;
        }
        p.rows.push((d, csv_str(&r, "package"), source));
    }
    p
}

fn bias_name(b: Bias) -> &'static str {
    match b {
        Bias::Off => "off",
        Bias::X7R => "x7r",
        Bias::X5R => "x5r",
        Bias::C0G => "c0g",
    }
}

fn bias_parse(s: &str) -> Option<Bias> {
    match s.trim().to_lowercase().as_str() {
        "" | "off" => Some(Bias::Off),
        "x7r" => Some(Bias::X7R),
        "x5r" => Some(Bias::X5R),
        "c0g" | "np0" => Some(Bias::C0G),
        _ => None,
    }
}

pub fn caps_to_csv(rows: &[CapRow]) -> String {
    let mut out = format!("{CAP_HEADER}\n");
    for c in rows {
        let p = &c.part;
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            csv_text(&p.name),
            csv_text(&c.kind),
            csv_number(p.c * 1e6),
            csv_number(p.esr * 1e3),
            csv_number(p.esr_lf * 1e3),
            csv_number(p.esl * 1e9),
            csv_number(p.i_rms_max),
            csv_number(c.v_rated),
            bias_name(p.bias),
            csv_text(&c.source)
        ));
    }
    out
}

pub fn caps_from_csv(text: &str, default_source: &str) -> Parsed<CapRow> {
    let mut p = Parsed::default();
    for r in parse_csv(text) {
        let name = csv_str(&r, "name");
        let source = match row_source(&r, default_source) {
            Ok(s) => s,
            Err(why) => {
                p.refused.push(format!("{name}: {why}"));
                continue;
            }
        };
        let Some(bias) = bias_parse(&csv_str(&r, "dc_bias")) else {
            p.refused.push(format!("{name}: dc_bias must be off, x7r, x5r or c0g"));
            continue;
        };
        let part = CapPart {
            name: name.clone(),
            count: 1,
            c: csv_num(&r, "c_uF") * 1e-6,
            esr: csv_num(&r, "esr_mohm") * 1e-3,
            esr_lf: csv_num(&r, "esr_lf_mohm") * 1e-3,
            esl: csv_num(&r, "esl_nH") * 1e-9,
            bias,
            i_rms_max: csv_num(&r, "i_rms_A"),
        };
        if name.is_empty() || part.c <= 0.0 || part.esr < 0.0 {
            p.refused.push(format!("{name}: a name and a positive c_uF are needed"));
            continue;
        }
        p.rows.push(CapRow { part, kind: csv_str(&r, "kind"), v_rated: csv_num(&r, "v_rated_V"), source });
    }
    p
}

pub fn wires_to_csv(rows: &[WireRow]) -> String {
    let mut out = format!("{WIRE_HEADER}\n");
    for w in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            csv_text(&w.name),
            w.kind.name(),
            csv_text(&w.grade),
            csv_number(w.d_bare * 1e3),
            csv_number(w.d_outer * 1e3),
            w.strands,
            csv_number(w.v_insulation),
            csv_text(&w.source)
        ));
    }
    out
}

pub fn wires_from_csv(text: &str, default_source: &str) -> Parsed<WireRow> {
    let mut p = Parsed::default();
    for r in parse_csv(text) {
        let name = csv_str(&r, "name");
        let source = match row_source(&r, default_source) {
            Ok(s) => s,
            Err(why) => {
                p.refused.push(format!("{name}: {why}"));
                continue;
            }
        };
        let Some(kind) = WireKind::parse(&csv_str(&r, "kind")) else {
            p.refused.push(format!("{name}: kind must be one of {}", WireKind::ALL.map(|k| k.name()).join(", ")));
            continue;
        };
        let w = WireRow {
            name: name.clone(),
            kind,
            grade: csv_str(&r, "grade"),
            d_bare: csv_num(&r, "d_bare_mm") * 1e-3,
            d_outer: csv_num(&r, "d_outer_mm") * 1e-3,
            strands: (csv_num(&r, "strands").round() as i64).max(1) as u32,
            v_insulation: csv_num(&r, "v_insulation_V"),
            source,
        };
        if name.is_empty() || w.d_bare <= 0.0 || w.d_outer < w.d_bare {
            p.refused.push(format!("{name}: a name, d_bare_mm > 0 and d_outer_mm >= d_bare_mm are needed"));
            continue;
        }
        p.rows.push(w);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diodes_round_trip_and_refusals() {
        let rows = vec![(Diode { name: "D1".into(), vf: 0.5, rd: 0.01, qrr: 20e-9, v_rrm: 100.0 }, "SMA".to_string(), "example (made-up values)".to_string())];
        let text = diodes_to_csv(&rows);
        let back = diodes_from_csv(&text, "company (import t.csv)");
        assert_eq!(back.rows, rows, "{:?}", back.refused);
        let bad = "name,vf_V,rd_mohm,qrr_nC,v_rrm_V,package,source\nA,0.5,1,0,100,SMA,\nB,0.5,1,0,100,SMA,from a program\nC,0.5,1,0,0,SMA,own: datasheet p.1\n";
        let p = diodes_from_csv(bad, "company (import t.csv)");
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].2, "company (import t.csv)");
        assert_eq!(p.refused.len(), 2, "{:?}", p.refused);
    }

    #[test]
    fn caps_and_wires_round_trip() {
        let caps = vec![CapRow {
            part: CapPart { name: "C 4.7u X7R".into(), count: 1, c: 4.7e-6, esr: 0.003, esr_lf: 0.0, esl: 1e-9, bias: Bias::X7R, i_rms_max: 2.0 },
            kind: "ceramic".into(),
            v_rated: 250.0,
            source: "public datasheet: X p. 4".into(),
        }];
        let back = caps_from_csv(&caps_to_csv(&caps), "company (import t.csv)");
        assert_eq!(back.rows, caps, "{:?}", back.refused);
        assert!(caps_from_csv("name,kind,c_uF,esr_mohm,esr_lf_mohm,esl_nH,i_rms_A,v_rated_V,dc_bias,source\nX,ceramic,1,1,0,1,0,50,weird,\n", "c").refused[0].contains("dc_bias"));
        let wires = vec![WireRow { name: "Enamelled 0.5".into(), kind: WireKind::Enamelled, grade: "2".into(), d_bare: 0.5e-3, d_outer: 0.55e-3, strands: 1, v_insulation: 0.0, source: "own: caliper".into() }];
        let back = wires_from_csv(&wires_to_csv(&wires), "company (import t.csv)");
        assert_eq!(back.rows, wires, "{:?}", back.refused);
        assert!(wires_from_csv("name,kind,grade,d_bare_mm,d_outer_mm,strands,v_insulation_V,source\nW,rope,1,0.5,0.6,1,0,\n", "c").refused[0].contains("kind"));
    }
}
