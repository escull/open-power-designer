// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9: the design report. Status and open problems of every tab, the key results and the bill of
//! materials in the app; a self-contained HTML report (tables and SVG plots; print it to PDF from a browser)
//! and a BOM as CSV, written next to the project file.

use std::fmt::Write as _;
use std::path::PathBuf;

use eframe::egui;

use crate::help::Help;
use opd_core::budget::Part;
use opd_core::control as ctl;
use opd_core::emi;
use opd_core::flyback::operate;
use opd_core::ltspice;
use opd_core::magnetics as mag;
use opd_core::rectifier::{self as rect, Kind};
use opd_core::switching as sw;
use opd_core::waveform::waveforms;

use crate::{caps_tab, control_tab, emi_tab, eng, losses_tab, mag_problem_text, rectifier_tab, switching_tab, App, Status, Tab};

/// Open a file in the system's default application (Windows `start`, macOS `open`, Linux `xdg-open`).
/// Fire and forget: the report buttons only need the browser to appear.
pub fn open_in_default_app(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    let child = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn();
    #[cfg(target_os = "macos")]
    let child = std::process::Command::new("open").arg(path).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let child = std::process::Command::new("xdg-open").arg(path).spawn();
    let _ = child;
}

/// One BOM line.
#[derive(Debug, Clone, PartialEq)]
pub struct BomLine {
    pub reference: String,
    pub part: String,
    pub value: String,
    pub rating: String,
    pub qty: u32,
    pub note: String,
}

/// Load step in the closed-loop LTspice file: the main output steps from (1 − this) × the slider load to the
/// slider load and back.
pub(crate) const LOAD_STEP: f64 = 0.5;

/// The report's state in the app: the last message (written / failed).
#[derive(Default)]
pub struct Report {
    pub msg: String,
}

/// Reference designators: R1, R2, … per prefix.
#[derive(Default)]
pub(crate) struct Refs(std::collections::HashMap<&'static str, u32>);

impl Refs {
    pub(crate) fn next(&mut self, prefix: &'static str) -> String {
        let n = self.0.entry(prefix).or_insert(0);
        *n += 1;
        format!("{prefix}{n}")
    }
    /// `count` designators, as "C3, C4" (or one).
    pub(crate) fn take(&mut self, prefix: &'static str, count: u32) -> String {
        (0..count.max(1)).map(|_| self.next(prefix)).collect::<Vec<_>>().join(", ")
    }
}

pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// Today's date (UTC) as YYYY-MM-DD, from the system clock (days-to-civil, H. Hinnant).
pub(crate) fn today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// One curve of an SVG plot.
pub(crate) struct Series {
    pub(crate) name: String,
    pub(crate) colour: &'static str,
    pub(crate) pts: Vec<[f64; 2]>,
    pub(crate) dashed: bool,
}

pub(crate) fn series(name: impl Into<String>, colour: &'static str, pts: Vec<[f64; 2]>) -> Series {
    Series { name: name.into(), colour, pts, dashed: false }
}

/// About five 1-2-5 steps over `lo..hi`.
fn nice_ticks(lo: f64, hi: f64) -> Vec<f64> {
    let span = (hi - lo).abs().max(1e-12);
    let target = span / 5.0;
    let p = 10f64.powf(target.log10().floor());
    let step = p * [1.0, 2.0, 5.0, 10.0].into_iter().find(|m| m * p >= target).unwrap_or(10.0);
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    (first..=last).map(|k| k as f64 * step).collect()
}

fn tick_label(v: f64, step: f64) -> String {
    let decimals = (-step.log10().floor()).max(0.0) as usize;
    format!("{v:.decimals$}")
}

/// A line plot as inline SVG; `log_x`: the x values are frequencies on a log axis (decades labelled);
/// `y_range`: fixed y limits, else from the data.
pub(crate) fn svg_plot(title: &str, x_label: &str, y_label: &str, log_x: bool, y_range: Option<(f64, f64)>, all: &[Series]) -> String {
    let (w, h, l, r, t, b) = (680.0, 260.0, 58.0, 150.0, 26.0, 40.0);
    let tx = |x: f64| if log_x { x.max(1e-30).log10() } else { x };
    let pts = || all.iter().flat_map(|s| s.pts.iter().copied());
    let (mut x0, mut x1) = pts().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(tx(p[0])), a.1.max(tx(p[0]))));
    let (mut y0, mut y1) = y_range.unwrap_or_else(|| pts().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1]))));
    if !(x1 > x0) {
        (x0, x1) = (x0 - 1.0, x0 + 1.0);
    }
    if !(y1 > y0) {
        (y0, y1) = (y0 - 1.0, y0 + 1.0);
    }
    if y_range.is_none() {
        let pad = 0.05 * (y1 - y0);
        (y0, y1) = (y0 - pad, y1 + pad);
    }
    let px = |x: f64| l + (tx(x) - x0) / (x1 - x0) * (w - l - r);
    let pxl = |xl: f64| l + (xl - x0) / (x1 - x0) * (w - l - r);
    let py = |y: f64| t + (1.0 - (y.clamp(y0, y1) - y0) / (y1 - y0)) * (h - t - b);
    let mut s = String::new();
    let _ = write!(s, r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="sans-serif" font-size="11">"#);
    let _ = write!(s, r#"<text x="{l}" y="16" font-weight="bold">{}</text>"#, esc(title));
    let _ = write!(s, r##"<rect x="{l}" y="{t}" width="{}" height="{}" fill="none" stroke="#999"/>"##, w - l - r, h - t - b);
    // Grid and labels.
    if log_x {
        for d in (x0.ceil() as i32)..=(x1.floor() as i32) {
            let x = pxl(d as f64);
            let label = match d {
                i32::MIN..=2 => format!("{} Hz", 10f64.powi(d)),
                3..=5 => format!("{} kHz", 10f64.powi(d - 3)),
                _ => format!("{} MHz", 10f64.powi(d - 6)),
            };
            let _ = write!(s, r##"<line x1="{x:.1}" y1="{t}" x2="{x:.1}" y2="{}" stroke="#ddd"/><text x="{x:.1}" y="{}" text-anchor="middle">{label}</text>"##, h - b, h - b + 14.0);
        }
    } else {
        let ticks = nice_ticks(x0, x1);
        let step = if ticks.len() > 1 { ticks[1] - ticks[0] } else { 1.0 };
        for v in ticks {
            let x = pxl(v);
            let _ = write!(s, r##"<line x1="{x:.1}" y1="{t}" x2="{x:.1}" y2="{}" stroke="#ddd"/><text x="{x:.1}" y="{}" text-anchor="middle">{}</text>"##, h - b, h - b + 14.0, tick_label(v, step));
        }
    }
    let ticks = nice_ticks(y0, y1);
    let step = if ticks.len() > 1 { ticks[1] - ticks[0] } else { 1.0 };
    for v in ticks {
        let y = py(v);
        let _ = write!(s, r##"<line x1="{l}" y1="{y:.1}" x2="{}" y2="{y:.1}" stroke="#ddd"/><text x="{}" y="{:.1}" text-anchor="end">{}</text>"##, w - r, l - 4.0, y + 4.0, tick_label(v, step));
    }
    let _ = write!(s, r#"<text x="{}" y="{}" text-anchor="middle">{}</text>"#, (l + w - r) / 2.0, h - 6.0, esc(x_label));
    let _ = write!(s, r#"<text x="12" y="{}" text-anchor="middle" transform="rotate(-90 12 {})">{}</text>"#, (t + h - b) / 2.0, (t + h - b) / 2.0, esc(y_label));
    // Curves and legend.
    for (k, se) in all.iter().enumerate() {
        let path: Vec<String> = se.pts.iter().filter(|p| p[1].is_finite()).map(|p| format!("{:.1},{:.1}", px(p[0]), py(p[1]))).collect();
        let dash = if se.dashed { r#" stroke-dasharray="5,3""# } else { "" };
        let _ = write!(s, r#"<polyline fill="none" stroke="{}" stroke-width="1.5"{dash} points="{}"/>"#, se.colour, path.join(" "));
        let ly = t + 10.0 + 16.0 * k as f64;
        let _ = write!(s, r#"<line x1="{}" y1="{ly}" x2="{}" y2="{ly}" stroke="{}" stroke-width="2"{dash}/><text x="{}" y="{}">{}</text>"#, w - r + 8.0, w - r + 26.0, se.colour, w - r + 30.0, ly + 4.0, esc(&se.name));
    }
    s.push_str("</svg>");
    s
}

/// An HTML table from a header and rows (cells already escaped where needed).
pub(crate) fn table(head: &[&str], rows: &[Vec<String>]) -> String {
    let mut s = String::from("<table><tr>");
    for h in head {
        let _ = write!(s, "<th>{}</th>", esc(h));
    }
    s.push_str("</tr>");
    for r in rows {
        s.push_str("<tr>");
        for c in r {
            let _ = write!(s, "<td>{}</td>", esc(c));
        }
        s.push_str("</tr>");
    }
    s.push_str("</table>");
    s
}

pub(crate) fn kv(rows: &[(&str, String)]) -> String {
    table(&["", ""], &rows.iter().map(|(a, b)| vec![a.to_string(), b.clone()]).collect::<Vec<_>>())
}

impl App {
    /// The open problems of every built tab, as text.
    pub(crate) fn tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        if self.topology.family() == opd_core::topology::Family::Llc {
            return self.llc_tab_problems();
        }
        if self.topology.family() == opd_core::topology::Family::Sepic {
            return self.sepic_tab_problems();
        }
        if self.topology.family() == opd_core::topology::Family::Pfc {
            return self.pfc_tab_problems();
        }
        if self.topology.family() == opd_core::topology::Family::Forward {
            return self.fwd_tab_problems();
        }
        if self.topology.family() == opd_core::topology::Family::Bridge {
            return self.bridge_tab_problems();
        }
        if !self.is_flyback() {
            return self.ni_tab_problems();
        }
        let spec = &self.spec;
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => check_texts(self),
                Tab::PowerStage => self.stage_problems(),
                Tab::Magnetics => self.mag_problems().iter().map(|p| mag_problem_text(p, spec)).collect(),
                Tab::Switching => self
                    .switching_problems()
                    .iter()
                    .map(switching_tab::problem_text)
                    .chain(self.rect_problems().iter().map(|p| rectifier_tab::problem_text(p, self)))
                    .collect(),
                Tab::Capacitors => self.caps_problems().iter().map(|p| caps_tab::problem_text(p, self)).collect(),
                Tab::Losses => self.losses_problems().iter().map(|p| losses_tab::problem_text(p, self)).collect(),
                Tab::Control => self.control_problems().iter().map(control_tab::problem_text).collect(),
                Tab::Emi => self.emi_problems().iter().map(emi_tab::problem_text).collect(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The bill of materials of the design as it stands (parts of tabs 3-8).
    pub(crate) fn bom(&self) -> Vec<BomLine> {
        if self.topology.family() == opd_core::topology::Family::Llc {
            return self.llc_bom();
        }
        if self.topology.family() == opd_core::topology::Family::Sepic {
            return self.sepic_bom();
        }
        if self.topology.family() == opd_core::topology::Family::Pfc {
            return self.pfc_bom();
        }
        if self.topology.family() == opd_core::topology::Family::Forward {
            return self.fwd_bom();
        }
        if self.topology.family() == opd_core::topology::Family::Bridge {
            return self.bridge_bom();
        }
        if !self.is_flyback() {
            return self.ni_bom();
        }
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let (spec, design) = self.stage();
        let vac_max = spec.vin_max / 2f64.sqrt();
        let e = &self.emi.build;
        // Input filter.
        if e.cx > 0.0 {
            add(refs.next("C"), "X capacitor (X2)", eng(e.cx, "F"), format!("≥ {:.0} V AC", vac_max.max(275.0)), 1, "across the line");
        }
        if e.l_cm > 0.0 {
            add(refs.next("L"), "Common-mode choke", eng(e.l_cm, "H"), "line current".into(), 1, "its leakage counts towards the DM inductance");
        }
        if e.l_dm > 0.0 {
            add(refs.next("L"), "DM inductance (loop)", eng(e.l_dm, "H"), "line current".into(), 1, "or the CM choke's leakage");
        }
        if e.cy > 0.0 {
            add(refs.take("C", 2), "Y capacitor (Y2)", eng(e.cy, "F"), format!("≥ {:.0} V AC", vac_max.max(250.0)), 2, "line and neutral to earth");
        }
        add(refs.next("BR"), "Bridge rectifier", "-".into(), format!("≥ {:.0} V", 1.6 * spec.vin_max), 1, "");
        for p in &self.caps.input {
            add(refs.take("C", p.count), &p.name, eng(p.c, "F"), format!("≥ {:.0} V DC, ESR {}", spec.vin_max, eng(p.esr, "Ω")), p.count, "bulk (a 400 V or 450 V part)");
        }
        if e.rd > 0.0 && e.cd > 0.0 {
            add(refs.next("R"), "Filter damping resistor", eng(e.rd, "Ω"), String::new(), 1, "in series with the damping capacitor");
            add(refs.next("C"), "Filter damping capacitor", eng(e.cd, "F"), format!("≥ {:.0} V", spec.vin_max / 0.8), 1, "across the bulk");
        }
        // Transformer.
        if let Ok(m) = &self.mag {
            let b = &m.build;
            let turns = std::iter::once(b.primary.turns.to_string()).chain(b.secondaries.iter().map(|w| w.turns.to_string())).collect::<Vec<_>>().join(" : ");
            add(refs.next("T"), "Flyback transformer", format!("{} {}, {turns}, gap {:.2} mm", b.core.size, b.material.name, b.gap * 1e3), format!("Lp {}", eng(b.lp(), "H")), 1, "build sheet in the report");
        }
        // Switch, drive, sense, clamp.
        let s = &self.sw.build;
        add(refs.next("Q"), &s.fet.name, format!("{}, {}", eng(s.fet.vds_max, "V"), eng(s.fet.rds_on, "Ω")), format!("peak {:.0} V", self.v_ds_peak()), 1, "main FET");
        add(refs.next("R"), "Gate resistor (total)", eng(s.rg, "Ω"), String::new(), 1, "driver + external + FET internal");
        let c = &self.ctl.build;
        let op_lo = operate(&spec, &design, spec.vin_min, 1.0);
        let p_rs = ctl::sense_loss(c.rs, &op_lo);
        add(refs.next("R"), "Current-sense resistor", eng(c.rs, "Ω"), format!("≥ {}", eng(2.0 * p_rs, "W")), 1, "in the FET source");
        if let Some(cl) = sw::clamp_for(&spec, &design, s) {
            let r_lo = sw::evaluate(&spec, &design, s, &op_lo);
            let v_clamp = [r_lo.v_clamp, sw::evaluate(&spec, &design, s, &operate(&spec, &design, spec.vin_max, 1.0)).v_clamp].into_iter().fold(cl.v_design, f64::max);
            add(refs.next("R"), "Clamp resistor", eng(cl.r, "Ω"), format!("≥ {}", eng(2.0 * r_lo.p_clamp, "W")), 1, "RCD clamp");
            add(refs.next("C"), "Clamp capacitor", eng(cl.c, "F"), format!("≥ {:.0} V", v_clamp / 0.8), 1, "RCD clamp");
            add(refs.next("D"), "Clamp diode (ultrafast)", "-".into(), format!("≥ {:.0} V", (spec.vin_max + v_clamp) / 0.8), 1, "RCD clamp");
        }
        // Outputs.
        let op_hi = operate(&spec, &design, spec.vin_max, 1.0);
        for (k, o) in spec.outputs.iter().enumerate() {
            let v_rev = op_hi.secondaries.get(k).map_or(0.0, |x| x.v_diode_reverse.abs());
            match self.rects.get(k) {
                Some(r) if r.kind == Kind::Sync => {
                    add(refs.next("Q"), &r.sync.fet.name, format!("{}, {}", eng(r.sync.fet.vds_max, "V"), eng(r.sync.fet.rds_on, "Ω")), format!("reverse {v_rev:.0} V"), 1, &format!("{} synchronous rectifier", o.name));
                    add(refs.next("U"), "SR controller", "-".into(), String::new(), 1, &format!("{} rectifier", o.name));
                }
                Some(r) => {
                    add(refs.next("D"), &r.diode.name, format!("V_F {}", eng(r.diode.vf, "V")), format!("V_RRM {}, reverse {v_rev:.0} V", eng(r.diode.v_rrm, "V")), 1, &format!("{} rectifier", o.name));
                }
                None => add(refs.next("D"), "Rectifier", "-".into(), format!("reverse {v_rev:.0} V"), 1, &o.name),
            }
            if let Some(bank) = self.caps.outputs.get(k) {
                for p in bank {
                    add(refs.take("C", p.count), &p.name, eng(p.c, "F"), format!("≥ {:.0} V, ESR {}", o.vout / 0.8, eng(p.esr, "Ω")), p.count, &format!("{} output", o.name));
                }
            }
        }
        // Control.
        add(refs.next("U"), "Current-mode PWM controller", "-".into(), String::new(), 1, &format!("COMP / sense gain {:.1}, sense limit {:.2} V, slope {:.3} V/µs at the sense pin", c.a_cs, c.v_cs_max, c.se * 1e-6));
        let opto = c.mode == ctl::Mode::Opto;
        if opto {
            add(refs.next("U"), "TL431 shunt reference", eng(c.v_ref, "V"), String::new(), 1, "");
            add(refs.next("U"), "Optocoupler", format!("CTR {:.0} %", c.ctr * 100.0), format!("pole {}", eng(c.f_opto, "Hz")), 1, &format!("pull-up {} at COMP", eng(c.r_pull, "Ω")));
        }
        let main = &spec.outputs[spec.main].name;
        let into = if opto { "TL431" } else { "error amplifier" };
        add(refs.next("R"), "R_FBT (divider top)", eng(c.r_fbt, "Ω"), "1 %".into(), 1, &format!("from {main} to the {into}"));
        add(refs.next("R"), "R_FBB (divider bottom)", eng(c.r_fbb, "Ω"), "1 %".into(), 1, "");
        if opto {
            add(refs.next("R"), "R_D (LED)", eng(c.r_d, "Ω"), String::new(), 1, if c.fast_lane { "from Vout (fast lane)" } else { "from the clamped LED supply" });
        }
        let net = format!("{into} network");
        add(refs.next("R"), "R_COMP", eng(c.r_comp, "Ω"), String::new(), 1, &net);
        add(refs.next("C"), "C_COMP", eng(c.c_comp, "F"), String::new(), 1, &net);
        add(refs.next("C"), "C_HF", eng(c.c_hf, "F"), String::new(), 1, &net);
        v
    }

    /// Peak drain voltage at Vin max, full load (clamped).
    fn v_ds_peak(&self) -> f64 {
        let (spec, design) = self.stage();
        let op = operate(&spec, &design, spec.vin_max, 1.0);
        sw::evaluate(&spec, &design, &self.sw.build, &op).v_off
    }

    /// A file next to the project file: its name without ".opd" (or the older ".opd.json"), then `suffix`.
    fn beside_project(&self, suffix: &str) -> PathBuf {
        let p = PathBuf::from(self.file_path.trim());
        let p = if p.as_os_str().is_empty() { crate::project::default_path() } else { p };
        let name = p.file_name().map_or("design".to_string(), |n| n.to_string_lossy().to_string());
        let stem = name.strip_suffix(".opd.json").or_else(|| name.rsplit_once('.').map(|x| x.0)).unwrap_or(&name).to_string();
        p.with_file_name(format!("{stem}{suffix}"))
    }

    /// Report and BOM paths next to the project file.
    fn report_paths(&self) -> (PathBuf, PathBuf) {
        (self.beside_project(".report.html"), self.beside_project(".bom.csv"))
    }

    /// The LTspice export of the stage as built, at the sliders' operating point.
    pub(crate) fn ltspice_export(&self) -> ltspice::Export {
        let (spec, design) = self.stage();
        ltspice::export(&ltspice::Inputs {
            spec: &spec,
            design: &design,
            magnetics: self.mag.as_ref().ok().filter(|_| self.as_built_ideal().is_some()).map(|m| &m.build),
            sw: &self.sw.build,
            rects: &self.rects,
            caps: &self.caps,
            emi: &self.emi.build,
            ctl: &self.ctl.build,
            vin: self.vin,
            load: self.load,
            step: LOAD_STEP,
        })
    }

    /// Write the open-loop and closed-loop schematics next to the project file, with their help page.
    fn write_ltspice(&self) -> Result<Vec<PathBuf>, String> {
        let (open, closed) = (self.beside_project(".open_loop.asc"), self.beside_project(".closed_loop.asc"));
        let file_name = |p: &PathBuf| p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string());
        let files = if self.topology.family() == opd_core::topology::Family::Llc {
            let e = self.llc_ltspice_export();
            let title = if self.name.trim().is_empty() { self.topology.name().to_string() } else { self.name.trim().to_string() };
            let help = opd_core::ltspice_llc::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, opd_core::ltspice_llc::open_loop(&e)), (closed, opd_core::ltspice_llc::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        } else if self.topology.family() == opd_core::topology::Family::Sepic {
            let e = self.sepic_ltspice_export();
            let title = if self.name.trim().is_empty() { self.topology.name().to_string() } else { self.name.trim().to_string() };
            let help = opd_core::ltspice_ni::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, opd_core::ltspice_ni::open_loop(&e)), (closed, opd_core::ltspice_ni::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        } else if self.topology.family() == opd_core::topology::Family::Pfc {
            let e = self.pfc_ltspice_export();
            let title = if self.name.trim().is_empty() { self.topology.name().to_string() } else { self.name.trim().to_string() };
            let help = opd_core::ltspice_pfc::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, opd_core::ltspice_pfc::open_loop(&e)), (closed, opd_core::ltspice_pfc::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        } else if self.topology.family() == opd_core::topology::Family::Bridge {
            let e = self.bridge_ltspice_export();
            let title = if self.name.trim().is_empty() { self.topology.name().to_string() } else { self.name.trim().to_string() };
            let help = opd_core::ltspice_bridge::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, opd_core::ltspice_bridge::open_loop(&e)), (closed, opd_core::ltspice_bridge::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        } else if self.topology.family() == opd_core::topology::Family::Forward {
            let e = self.fwd_ltspice_export();
            let title = if self.name.trim().is_empty() { self.topology.name().to_string() } else { self.name.trim().to_string() };
            let help = opd_core::ltspice_fwd::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, opd_core::ltspice_fwd::open_loop(&e)), (closed, opd_core::ltspice_fwd::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        } else if self.is_flyback() {
            let e = self.ltspice_export();
            let title = if self.name.trim().is_empty() { "Flyback".to_string() } else { self.name.trim().to_string() };
            let help = ltspice::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, ltspice::open_loop(&e)), (closed, ltspice::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        } else {
            let e = self.ni_ltspice_export();
            let title = if self.name.trim().is_empty() { self.topology.name().to_string() } else { self.name.trim().to_string() };
            let help = opd_core::ltspice_ni::help_html(&e, &title, &file_name(&open), &file_name(&closed));
            [(open, opd_core::ltspice_ni::open_loop(&e)), (closed, opd_core::ltspice_ni::closed_loop(&e)), (self.beside_project(".ltspice_help.html"), help)]
        };
        let mut done = Vec::new();
        for (p, text) in files {
            std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new("."))).and_then(|_| std::fs::write(&p, text)).map_err(|e| format!("{}: {e}", p.display()))?;
            done.push(p);
        }
        Ok(done)
    }

    pub(crate) fn bom_csv(&self) -> String {
        let mut s = String::from("Reference,Part,Value,Rating,Qty,Note\r\n");
        for b in self.bom() {
            let _ = write!(s, "{},{},{},{},{},{}\r\n", csv_field(&b.reference), csv_field(&b.part), csv_field(&b.value), csv_field(&b.rating), b.qty, csv_field(&b.note));
        }
        s
    }

    /// The whole report as one HTML page.
    pub(crate) fn report_html(&self) -> String {
        if self.topology.family() == opd_core::topology::Family::Llc {
            return self.llc_report_html();
        }
        if self.topology.family() == opd_core::topology::Family::Sepic {
            return self.sepic_report_html();
        }
        if self.topology.family() == opd_core::topology::Family::Pfc {
            return self.pfc_report_html();
        }
        if self.topology.family() == opd_core::topology::Family::Forward {
            return self.fwd_report_html();
        }
        if self.topology.family() == opd_core::topology::Family::Bridge {
            return self.bridge_report_html();
        }
        if !self.is_flyback() {
            return self.ni_report_html();
        }
        let (spec, design) = self.stage();
        let mut h = String::new();
        let title = match self.name.trim() {
            "" => "Flyback design report".to_string(),
            name => format!("{name}: flyback design report"),
        };
        let _ = write!(h, "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>\
            body{{font-family:sans-serif;font-size:13px;margin:24px;max-width:960px;color:#222}}\
            h1{{font-size:22px}}h2{{font-size:17px;margin-top:28px;border-bottom:1px solid #ccc}}\
            table{{border-collapse:collapse;margin:6px 0}}td,th{{border:1px solid #ccc;padding:3px 7px;text-align:left}}\
            th{{background:#f2f2f2}}h3{{font-size:14px;margin:16px 0 4px}}.eq{{font-family:Consolas,monospace;margin:2px 0 2px 18px}}.bad{{color:#b00}}.ok{{color:#070}}.note{{color:#666;font-size:11px}}\
            @media print{{h2{{page-break-after:avoid}}svg,table{{page-break-inside:avoid}}}}</style></head><body>", esc(&title));
        let _ = write!(h, "<h1>{}</h1><p>{} · Open Power Designer · file {}</p>", esc(&title), today(), esc(self.file_path.trim()));
        let _ = write!(h, "<p class=\"note\">Labels as in the app: values marked GUESS in the tabs are starting values to replace with datasheet data. \
            Models and their limits: design/*.md in the repository.</p>");

        // Status.
        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.tab_problems() {
            let mark = match st {
                Status::Done => "done",
                Status::Problems => "problems",
                Status::NotStarted => "not started",
            };
            rows.push(vec![format!("{} {}", tab as usize + 1, tab.title()), mark.to_string(), texts.len().to_string()]);
            for t in texts {
                let _ = write!(list, "<li class=\"bad\">{} – {}</li>", esc(tab.title()), esc(&t));
            }
        }
        h.push_str(&table(&["Tab", "Status", "Open problems"], &rows));
        if list.is_empty() {
            h.push_str("<p class=\"ok\">No open problems.</p>");
        } else {
            let _ = write!(h, "<ul>{list}</ul>");
        }

        // Requirements.
        h.push_str("<h2>1 Requirements</h2>");
        h.push_str(&kv(&[
            ("Input (DC after the bridge)", format!("{} – {} V", self.spec.vin_min, self.spec.vin_max)),
            ("Switching frequency", eng(self.spec.fsw, "Hz")),
            ("Maximum duty", format!("{:.0} %", self.spec.dmax * 100.0)),
            ("Design mode", match self.spec.mode {
                opd_core::flyback::Mode::Ccm => "CCM".into(),
                opd_core::flyback::Mode::Boundary => "Boundary".into(),
                opd_core::flyback::Mode::Dcm => "DCM".into(),
            }),
        ]));
        let outs: Vec<Vec<String>> = self
            .spec
            .outputs
            .iter()
            .enumerate()
            .map(|(k, o)| vec![o.name.clone(), format!("{} V", o.vout), format!("{} A", o.iout), format!("{} V", o.vf), if k == self.spec.main { "main (regulated)".into() } else { String::new() }])
            .collect();
        h.push_str(&table(&["Output", "Vout", "Iout", "Vf (tab 1)", ""], &outs));

        // Power stage.
        h.push_str("<h2>2 Power stage (as built, losses fed back)</h2>");
        let ratios = design.turns_ratios(&spec).iter().zip(&spec.outputs).map(|(r, o)| format!("{}: {r:.3}", o.name)).collect::<Vec<_>>().join(", ");
        h.push_str(&kv(&[("Reflected voltage V_R", format!("{:.2} V", design.v_r)), ("Lp", eng(design.lp, "H")), ("Turns ratios Np : Ns", ratios)]));
        let mut rows = Vec::new();
        for vin in [spec.vin_min, spec.vin_max] {
            for load in [1.0, 0.1] {
                let op = operate(&spec, &design, vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if op.ccm { "CCM".into() } else { "DCM".into() },
                    format!("{:.1} %", op.duty * 100.0),
                    eng(op.primary.max, "A"),
                    eng(op.primary.rms, "A"),
                    format!("{:.0} V", op.v_fet_max),
                    eng(op.p_in, "W"),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Mode", "Duty", "I_pk primary", "I_rms primary", "V_DS (no spike)", "P through the stage"], &rows));
        let op = operate(&spec, &design, spec.vin_min, 1.0);
        let w = waveforms(&op, 2);
        let mut curves = vec![series("Primary", "#1f77b4", w.primary.iter().map(|p| [p[0] * 1e6, p[1]]).collect())];
        let colours = ["#ff7f0e", "#2ca02c", "#9467bd", "#8c564b", "#e377c2"];
        for (k, (tr, o)) in w.secondaries.iter().zip(&spec.outputs).enumerate() {
            curves.push(series(o.name.clone(), colours[k % colours.len()], tr.iter().map(|p| [p[0] * 1e6, p[1]]).collect()));
        }
        h.push_str(&svg_plot(&format!("Winding currents at Vin {} V, full load", spec.vin_min), "t (µs)", "I (A)", false, None, &curves));

        // Transformer.
        if let Ok(m) = &self.mag {
            let b = &m.build;
            let r = mag::evaluate(b, &spec, &op);
            h.push_str("<h2>3 Transformer build sheet</h2>");
            h.push_str(&kv(&[
                ("Core / material", format!("{} ({})", b.core.name(), b.material.name)),
                ("Air gap (centre leg)", format!("{:.3} mm", b.gap * 1e3)),
                ("Lp as built", eng(b.lp(), "H")),
                ("Winding order", if b.split { "½ primary, secondaries in output order, ½ primary (split)".into() } else { "primary, secondaries in output order".into() }),
                ("Insulation per winding", format!("{:.2} mm", b.insulation * 1e3)),
                ("Creepage margins (total)", format!("{:.2} mm", b.creepage * 1e3)),
                ("B peak / Bsat at Vin min", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3)),
                ("Losses core / copper", format!("{} / {}", eng(r.p_core, "W"), eng(r.p_copper, "W"))),
                ("Temperature", format!("{:.0} °C (ambient {:.0} °C)", r.t, b.ambient)),
                ("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3)),
                ("Leakage (estimate)", mag::leakage(b, &spec).map_or("-".into(), |l| eng(l, "H"))),
            ]));
            let names = std::iter::once("Primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone()));
            let rows: Vec<Vec<String>> = names
                .zip(&r.windings)
                .map(|(n, wr)| {
                    vec![
                        n,
                        wr.wire.turns.to_string(),
                        format!("{:.2} mm", wr.wire.d * 1e3),
                        wr.wire.strands.to_string(),
                        wr.layers.map_or("too wide".into(), |l| if wr.sections > 1 { format!("{l} ({} sections)", wr.sections) } else { l.to_string() }),
                        eng(wr.rdc, "Ω"),
                        format!("{:.2}", wr.fr),
                        eng(wr.i_rms, "A"),
                        eng(wr.loss, "W"),
                    ]
                })
                .collect();
            h.push_str(&table(&["Winding", "Turns", "Ø bare", "Strands", "Layers", "Rdc", "FR", "I_rms", "Loss"], &rows));
            let _ = write!(h, "<p class=\"note\">At Vin {} V, full load.</p>", spec.vin_min);
        }

        // Switching.
        let s = &self.sw.build;
        let res = sw::evaluate(&spec, &design, s, &op);
        h.push_str("<h2>4 Switching and rectifiers</h2>");
        let mut rows = vec![
            ("FET", format!("{} ({}, {}, {})", s.fet.name, eng(s.fet.vds_max, "V"), eng(s.fet.rds_on, "Ω"), s.fet.package)),
            ("Gate drive", format!("{} V, {} total", s.vgs, eng(s.rg, "Ω"))),
            ("Leakage used", eng(s.leakage, "H")),
            ("V_DS peak, Vin max (clamped)", format!("{:.0} V (derated limit {:.0} V)", self.v_ds_peak(), s.fet.vds_max * s.derating)),
            ("FET loss at Vin min", format!("{} (conduction {}, on {}, off {}, C_oss {})", eng(res.p_fet, "W"), eng(res.p_cond, "W"), eng(res.p_on, "W"), eng(res.p_off, "W"), eng(res.p_coss, "W"))),
        ];
        if let Some(cl) = sw::clamp_for(&spec, &design, s) {
            rows.push(("RCD clamp", format!("{:.0} V design, R {}, C {}, loss {} at Vin min", cl.v_design, eng(cl.r, "Ω"), eng(cl.c, "F"), eng(res.p_clamp, "W"))));
        }
        h.push_str(&kv(&rows));
        let rows: Vec<Vec<String>> = spec
            .outputs
            .iter()
            .zip(&op.secondaries)
            .enumerate()
            .map(|(k, (o, sec))| match self.rects.get(k) {
                Some(r) => {
                    let l = rect::loss(r, sec, &op, spec.fsw);
                    let part = if r.kind == Kind::Sync { format!("SR: {}", r.sync.fet.name) } else { format!("Diode: {}", r.diode.name) };
                    vec![o.name.clone(), part, eng(l.device(), "W"), eng(l.drive, "W")]
                }
                None => vec![o.name.clone(), "diode (Vf)".into(), eng(sec.p_diode, "W"), String::new()],
            })
            .collect();
        h.push_str(&table(&["Output", "Rectifier", "Loss at Vin min", "SR drive"], &rows));

        // Capacitors.
        h.push_str("<h2>5 Capacitors</h2>");
        let mut rows = Vec::new();
        let banks = std::iter::once(("Input (bulk)".to_string(), &self.caps.input)).chain(spec.outputs.iter().map(|o| o.name.clone()).zip(&self.caps.outputs));
        for (bank, parts) in banks {
            for p in parts {
                rows.push(vec![bank.clone(), p.name.clone(), p.count.to_string(), eng(p.c, "F"), eng(p.esr, "Ω"), eng(p.esl, "H")]);
            }
        }
        h.push_str(&table(&["Bank", "Part", "×", "C", "ESR", "ESL"], &rows));

        // Losses.
        h.push_str("<h2>6 Losses and efficiency</h2>");
        let bud = self.budget_at(spec.vin_min, 1.0);
        let parts = [(Part::Transformer, "Transformer"), (Part::Fet, "Main FET"), (Part::Clamp, "Clamp"), (Part::Rectifier, "Output rectifiers"), (Part::Capacitors, "Capacitors"), (Part::Driver, "Gate drive"), (Part::Sense, "Current sense")];
        let rows: Vec<Vec<String>> = parts
            .iter()
            .map(|(p, n)| {
                let w = bud.part(*p);
                vec![n.to_string(), eng(w, "W"), format!("{:.1} %", 100.0 * w / bud.p_loss.max(1e-12))]
            })
            .collect();
        h.push_str(&table(&[&format!("At Vin {} V, full load", spec.vin_min), "Loss", "Share"], &rows));
        let mut rows = Vec::new();
        for vin in [spec.vin_min, spec.vin_max] {
            for load in [1.0, 0.5, 0.1] {
                let b = self.budget_at(vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    eng(b.p_out, "W"),
                    eng(b.p_loss, "W"),
                    format!("{:.1} %", b.efficiency * 100.0),
                    format!("{:.0} °C", b.tj_fet),
                    b.t_transformer.map_or("-".into(), |t| format!("{t:.0} °C")),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "P out", "Losses", "Efficiency", "FET T_j", "Transformer"], &rows));
        let eff = |vin: f64| (1..=20).map(|i| i as f64 / 20.0).map(|l| [l * 100.0, self.budget_at(vin, l).efficiency * 100.0]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Efficiency against load", "Load (%)", "η (%)", false, None, &[series(format!("Vin {} V", spec.vin_min), "#1f77b4", eff(spec.vin_min)), series(format!("Vin {} V", spec.vin_max), "#d62728", eff(spec.vin_max))]));

        // Control.
        let c = &self.ctl.build;
        h.push_str("<h2>7 Control loop</h2>");
        let mut items = vec![
            ("Control", format!("peak current mode; feedback: {} (type II)", c.mode.name())),
            ("Regulated output", format!("{}{}", spec.outputs[spec.main].name, if c.mode == ctl::Mode::TakeOver { " (take-over winding on the primary 0 V)" } else { "" })),
            ("Sense resistor / slope", format!("{} / {:.3} V/µs at the sense pin", eng(c.rs, "Ω"), c.se * 1e-6)),
            ("Divider", format!("R_FBT {} / R_FBB {}, reference {}", eng(c.r_fbt, "Ω"), eng(c.r_fbb, "Ω"), eng(c.v_ref, "V"))),
            ("Network", format!("R_COMP {}, C_COMP {}, C_HF {}", eng(c.r_comp, "Ω"), eng(c.c_comp, "F"), eng(c.c_hf, "F"))),
        ];
        if c.mode == ctl::Mode::Opto {
            items.push(("LED", format!("R_D {}, {}", eng(c.r_d, "Ω"), if c.fast_lane { "fed from Vout (fast lane)".to_string() } else { format!("clamped supply {} V", c.v_led_supply) })));
            items.push(("Optocoupler", format!("CTR {:.0} %, pole {}, pull-up {}", c.ctr * 100.0, eng(c.f_opto, "Hz"), eng(c.r_pull, "Ω"))));
        }
        h.push_str(&kv(&items));
        let mut rows = Vec::new();
        for vin in [spec.vin_min, spec.vin_max] {
            for load in ctl::CHECK_LOADS {
                let (p, _, mm) = ctl::analyse(&spec, &design, c, &self.caps.outputs, vin, load, ctl::CHECK_POINTS);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if p.ccm { "CCM".into() } else { "DCM".into() },
                    mm.fc.map_or("none".into(), |f| eng(f, "Hz")),
                    mm.pm.map_or("-".into(), |x| format!("{x:.0}°")),
                    mm.gm.map_or("-".into(), |x| format!("{x:.1} dB")),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Mode", "Crossover", "Phase margin", "Gain margin"], &rows));
        let (_, pts, _) = ctl::analyse(&spec, &design, c, &self.caps.outputs, spec.vin_min, 1.0, 300);
        h.push_str(&svg_plot(&format!("Loop gain at Vin {} V, full load", spec.vin_min), "f", "Gain (dB)", true, None, &[
            series("Loop", "#222222", pts.iter().map(|p| [p.f, p.loop_db]).collect()),
            series("Power stage", "#ff7f0e", pts.iter().map(|p| [p.f, p.plant_db]).collect()),
            series("Compensator", "#2ca02c", pts.iter().map(|p| [p.f, p.comp_db]).collect()),
        ]));
        h.push_str(&svg_plot(&format!("Loop phase at Vin {} V, full load", spec.vin_min), "f", "Phase (°)", true, None, &[
            series("Loop", "#222222", pts.iter().map(|p| [p.f, p.loop_deg]).collect()),
            Series { name: "−180°".into(), colour: "#d62728", pts: vec![[pts[0].f, -180.0], [pts[pts.len() - 1].f, -180.0]], dashed: true },
        ]));

        // EMI.
        let e = &self.emi.build;
        h.push_str("<h2>8 Conducted emissions and input filter</h2>");
        let (corners, r_in, vac_max) = self.emi_inputs();
        h.push_str(&kv(&[
            ("Limit", format!("CISPR 32 class {:?}, margin aimed for {:.0} dB", e.class, e.margin)),
            ("Filter", format!("X {}, L_DM {}, CM choke {}, Y {} (each)", eng(e.cx, "F"), eng(e.l_dm, "H"), eng(e.l_cm, "H"), eng(e.cy, "F"))),
            ("Damping", if e.rd > 0.0 && e.cd > 0.0 { format!("{} + {} across the bulk", eng(e.rd, "Ω"), eng(e.cd, "F")) } else { "none".into() }),
            ("Drain to earth (GUESS unless measured)", eng(e.c_par, "F")),
            ("Filter |Z_out| peak / converter V²/P", { let (ratio, f) = emi::interaction(&self.caps.input, e, r_in); format!("{} at {} / {}", eng(ratio * r_in, "Ω"), eng(f, "Hz"), eng(r_in, "Ω")) }),
            ("Earth leakage (each Y cap)", eng(emi::leakage(e, vac_max), "A")),
        ]));
        let mut rows = Vec::new();
        for (vin, src) in &corners {
            let lines = emi::spectrum(src, &self.caps.input, e);
            if let Some((l, over)) = emi::worst(&lines, e.class, |l| l.total) {
                rows.push(vec![format!("{vin} V"), eng(l.f, "Hz"), format!("{:.1} dBµV", l.total), format!("{:.1} / {:.1}", l.dm, l.cm), format!("{over:+.1} dB")]);
            }
        }
        h.push_str(&table(&["Vin (full load)", "Worst harmonic", "Total", "DM / CM (dBµV)", "To the average limit"], &rows));
        if let Some((_, src)) = corners.first() {
            let lines = emi::spectrum(src, &self.caps.input, e);
            let lim = |qp: bool| (0..=100).map(|i| emi::F_MIN * (emi::F_MAX / emi::F_MIN).powf(i as f64 / 100.0)).filter_map(|f| emi::limits(e.class, f).map(|(q, a)| [f, if qp { q } else { a }])).collect::<Vec<_>>();
            h.push_str(&svg_plot(&format!("Conducted emissions per line at Vin {} V, full load", spec.vin_min), "f", "dBµV", true, Some((0.0, 100.0)), &[
                series("Total", "#222222", lines.iter().map(|l| [l.f, l.total]).collect()),
                series("DM", "#ff7f0e", lines.iter().map(|l| [l.f, l.dm]).collect()),
                series("CM", "#2ca02c", lines.iter().map(|l| [l.f, l.cm]).collect()),
                Series { name: "QP limit".into(), colour: "#d62728", pts: lim(true), dashed: true },
                series("Average limit", "#d62728", lim(false)),
            ]));
        }

        // BOM.
        h.push_str("<h2>Bill of materials</h2>");
        let rows: Vec<Vec<String>> = self.bom().into_iter().map(|b| vec![b.reference, b.part, b.value, b.rating, b.qty.to_string(), b.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress with the derating used in the tabs (80 % for capacitors and the clamp parts, 2× the loss for resistors); \
            part names marked \"made-up\" are examples, not real devices. Not in the BOM yet: fuse, inrush limiter, controller supply (auxiliary winding), snubbers on the rectifiers.</p>");
        h.push_str(&crate::appendix::html());
        h.push_str("</body></html>");
        h
    }

    pub(crate) fn report_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Report");
        let pfc = self.topology.family() == opd_core::topology::Family::Pfc;
        if pfc && (!self.pfc_requirement_problems().is_empty() || self.pfc_spec().problem().is_some()) {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        if !pfc && !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let (html, csv) = self.report_paths();
        let flyback = self.is_flyback();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Write report (HTML)").clicked() {
                self.report.msg = match std::fs::create_dir_all(html.parent().unwrap_or(std::path::Path::new("."))).and_then(|_| std::fs::write(&html, self.report_html())) {
                    Ok(()) => format!("Wrote {}", html.display()),
                    Err(e) => format!("Not written: {e}"),
                };
            }
            if ui.button("Write BOM (CSV)").clicked() {
                self.report.msg = match std::fs::create_dir_all(csv.parent().unwrap_or(std::path::Path::new("."))).and_then(|_| std::fs::write(&csv, self.bom_csv())) {
                    Ok(()) => format!("Wrote {}", csv.display()),
                    Err(e) => format!("Not written: {e}"),
                };
            }
            if ui.add_enabled(html.exists(), egui::Button::new("Open report")).help("In the default browser (print it to PDF from there)").clicked() {
                open_in_default_app(&html);
            }
            if ui
                .button("Write LTspice files")
                .help(if pfc { "Open-loop (voltage loop opened) and closed-loop schematics (.asc) at the line voltage of tab 2's plot and the load slider" } else { "Open-loop and closed-loop schematics (.asc) at the operating point of the sliders (tabs 2-4)" })
                .clicked()
            {
                self.report.msg = match self.write_ltspice() {
                    Ok(p) => format!("Wrote {}", p.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")),
                    Err(e) => format!("Not written: {e}"),
                };
            }
            let help = self.beside_project(".ltspice_help.html");
            if ui.add_enabled(help.exists(), egui::Button::new("LTspice help")).help("What the LTspice files contain and how the parts are modelled (written with them)").clicked() {
                open_in_default_app(&help);
            }
            let colour = if self.report.msg.starts_with("Not") { egui::Color32::RED } else { ui.visuals().weak_text_color() };
            ui.colored_label(colour, &self.report.msg);
        });
        ui.small(format!("Next to the project file: {} and {}", html.display(), csv.display()));

        ui.add_space(6.0);
        ui.strong("Status");
        let all = self.tab_problems();
        egui::Grid::new("rep-status").num_columns(3).striped(true).show(ui, |ui| {
            for (tab, st, texts) in &all {
                let (mark, colour) = st.mark();
                ui.colored_label(colour, mark);
                ui.label(format!("{} {}", *tab as usize + 1, tab.title()));
                ui.label(if texts.is_empty() { "no open problems".to_string() } else { format!("{} open problem(s)", texts.len()) });
                ui.end_row();
            }
        });
        for (tab, _, texts) in &all {
            for t in texts {
                ui.colored_label(egui::Color32::RED, format!("⚠ {}: {t}", tab.title()));
            }
        }


        ui.add_space(6.0);
        ui.strong("Key results");
        if pfc {
            self.pfc_key_results(ui);
            self.bom_grid(ui);
            return;
        }
        if self.topology.family() == opd_core::topology::Family::Forward {
            self.fwd_key_results(ui);
            self.bom_grid(ui);
            return;
        }
        if self.topology.family() == opd_core::topology::Family::Bridge {
            self.bridge_key_results(ui);
            self.bom_grid(ui);
            return;
        }
        if self.topology.family() == opd_core::topology::Family::Llc {
            self.llc_key_results(ui);
            self.bom_grid(ui);
            return;
        }
        if self.topology.family() == opd_core::topology::Family::Sepic {
            self.sepic_key_results(ui);
            self.bom_grid(ui);
            return;
        }
        if !flyback {
            self.ni_key_results(ui);
            self.bom_grid(ui);
            return;
        }
        let (spec, design) = self.stage();
        egui::Grid::new("rep-key").num_columns(5).striped(true).show(ui, |ui| {
            for h in ["Vin, full load", "Efficiency", "Losses", "FET T_j", "Transformer"] {
                ui.strong(h);
            }
            ui.end_row();
            for vin in [spec.vin_min, spec.vin_max] {
                let b = self.budget_at(vin, 1.0);
                ui.label(format!("{vin} V"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(format!("{:.0} °C", b.tj_fet));
                ui.monospace(b.t_transformer.map_or("-".into(), |t| format!("{t:.0} °C")));
                ui.end_row();
            }
        });
        let pm_min = [spec.vin_min, spec.vin_max]
            .iter()
            .flat_map(|&v| ctl::CHECK_LOADS.iter().map(move |&l| (v, l)))
            .filter_map(|(v, l)| ctl::analyse(&spec, &design, &self.ctl.build, &self.caps.outputs, v, l, ctl::CHECK_POINTS).2.pm)
            .fold(f64::MAX, f64::min);
        let (corners, _, _) = self.emi_inputs();
        let emi_worst = corners
            .iter()
            .filter_map(|(_, s)| emi::worst(&emi::spectrum(s, &self.caps.input, &self.emi.build), self.emi.build.class, |l| l.total).map(|w| w.1))
            .fold(f64::MIN, f64::max);
        ui.label(format!(
            "Smallest phase margin {}, worst conducted emission {:+.1} dB to the average limit.",
            if pm_min < f64::MAX { format!("{pm_min:.0}°") } else { "-".into() },
            emi_worst
        ));

        self.bom_grid(ui);
    }

    /// The BOM as a table in the tab.
    fn bom_grid(&self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.strong("Bill of materials");
        egui::Grid::new("rep-bom").num_columns(6).striped(true).show(ui, |ui| {
            for h in ["Ref", "Part", "Value", "Rating", "Qty", "Note"] {
                ui.strong(h);
            }
            ui.end_row();
            for b in self.bom() {
                ui.label(b.reference);
                ui.label(b.part);
                ui.monospace(b.value);
                ui.label(b.rating);
                ui.label(b.qty.to_string());
                ui.small(b.note);
                ui.end_row();
            }
        });
        ui.small("Ratings: the design's stress with the tabs' derating. Not in the BOM yet: fuse, inrush limiter or polarity protection, controller supply and the bootstrap parts of a high-side drive, snubbers.");
    }
}

/// Requirements problems (tab 1) as text.
fn check_texts(app: &App) -> Vec<String> {
    if app.requirements_ok() { app.requirement_warnings() } else { app.requirement_errors() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_and_ticks() {
        let d = today();
        assert_eq!(d.len(), 10);
        assert!(d.starts_with("20"));
        assert_eq!(nice_ticks(0.0, 10.0), vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(esc("<b>"), "&lt;b&gt;");
    }

    #[test]
    fn report_of_the_default_design() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        if app.mag.is_err() {
            return;
        }
        for _ in 0..10 {
            let fed = app.fed(app.spec.clone());
            if let Ok(m) = &mut app.mag {
                m.sync(&fed, &app.design);
            }
            app.sync_leakage();
            app.sync_rectifiers();
            app.sync_control();
            let changed = app.refresh_feedback();
            app.sync_emi();
            if !changed {
                break;
            }
        }
        let html = app.report_html();
        assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"));
        assert!(html.contains("No open problems."));
        assert_eq!(html.matches("<svg").count(), 5);
        let bom = app.bom();
        assert!(bom.iter().any(|b| b.part == "Flyback transformer"));
        assert!(bom.iter().any(|b| b.part == "Current-sense resistor"));
        let csv = app.bom_csv();
        assert_eq!(csv.lines().count(), bom.len() + 1);
        eprintln!("report {} bytes, {} BOM lines", html.len(), bom.len());
        // LTspice export with the real transformer: winding resistances, the core-loss resistor, the clamp.
        let e = app.ltspice_export();
        assert!(e.primary.rdc > 0.0 && e.primary.rac > e.primary.rdc, "{:?}", e.primary);
        assert!(e.outputs.iter().all(|o| o.winding.rdc > 0.0));
        assert!(e.r_core.is_some() && e.clamp.is_some() && e.leakage > 0.0);
        let problems = ltspice::drawing_problems(&e);
        assert!(problems.is_empty(), "{problems:#?}");
        for (name, asc) in [("open_loop", ltspice::open_loop(&e)), ("closed_loop", ltspice::closed_loop(&e))] {
            assert!(asc.contains("R_ACP") && asc.contains("R_CORE") && asc.contains("L_LK") && asc.contains("R_ACS1"));
            // OPD_LTSPICE_OUT=<dir>: keep the files of the default design for a look in LTspice.
            if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
                std::fs::write(std::path::Path::new(&dir).join(format!("app_{name}.asc")), &asc).unwrap();
            }
        }
        // OPD_REPORT_OUT=<file>: keep the report for a look in a browser.
        if let Ok(p) = std::env::var("OPD_REPORT_OUT") {
            std::fs::write(p, &html).unwrap();
        }
    }
}
