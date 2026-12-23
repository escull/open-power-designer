// SPDX-License-Identifier: GPL-3.0-or-later
//! Hardening sweep (maintainer's plan, 2026-11-05): every topology through a range of requirements, each tab drawn at the corners of the sliders, the report, the BOM, the LTspice drawings and a save and open. It looks for panics,
//! NaN or infinity on the screen or in the report, slow frames, drawing faults and tabs that change on reopening. `cargo test -p opd-app stress_sweep -- --ignored --nocapture`, with OPD_STRESS_OUT=<file> for the log; OPD_STRESS_ONLY=<name part>
//! narrows it.

use std::fmt::Write as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

use eframe::egui;
use opd_core::topology::{Family, Topology};

use crate::{App, Tab};

/// One set of requirements: Vin min, Vin max, Vout, Iout, Vf, frequency.
type Case = (f64, f64, f64, f64, f64, f64);

fn cases(t: Topology) -> Vec<Case> {
    match t {
        Topology::Buck | Topology::SyncBuck => vec![(12.0, 24.0, 5.0, 2.0, 0.4, 300e3), (36.0, 60.0, 12.0, 10.0, 0.5, 200e3), (4.5, 5.5, 1.2, 20.0, 0.3, 500e3), (300.0, 400.0, 48.0, 1.0, 1.0, 100e3)],
        Topology::Boost => vec![(5.0, 9.0, 12.0, 2.0, 0.4, 300e3), (12.0, 24.0, 48.0, 3.0, 0.7, 200e3), (24.0, 36.0, 400.0, 0.5, 1.0, 100e3)],
        Topology::InvertingBuckBoost => vec![(10.0, 14.0, 15.0, 1.0, 0.5, 300e3), (36.0, 60.0, 12.0, 5.0, 0.5, 200e3), (5.0, 9.0, 5.0, 0.5, 0.4, 500e3)],
        Topology::Sepic | Topology::Cuk | Topology::Zeta => vec![(9.0, 18.0, 12.0, 2.0, 0.5, 300e3), (36.0, 60.0, 24.0, 3.0, 0.7, 200e3), (5.0, 9.0, 5.0, 1.0, 0.4, 500e3)],
        Topology::LlcHalfBridge | Topology::LlcFullBridge => vec![(360.0, 420.0, 24.0, 12.5, 0.5, 200e3), (380.0, 420.0, 12.0, 25.0, 0.3, 100e3), (360.0, 420.0, 48.0, 20.0, 0.7, 150e3), (40.0, 60.0, 12.0, 5.0, 0.5, 300e3)],
        Topology::PushPull => vec![(36.0, 60.0, 12.0, 20.0, 0.5, 100e3), (18.0, 36.0, 5.0, 10.0, 0.4, 200e3), (9.0, 16.0, 48.0, 2.0, 0.7, 100e3)],
        Topology::HalfBridge | Topology::FullBridge => vec![(36.0, 60.0, 12.0, 20.0, 0.5, 100e3), (300.0, 400.0, 12.0, 40.0, 0.5, 100e3), (360.0, 420.0, 48.0, 20.0, 0.7, 200e3)],
        Topology::PhaseShiftedFullBridge => vec![(380.0, 420.0, 12.0, 100.0, 0.3, 100e3), (360.0, 420.0, 48.0, 20.0, 0.7, 200e3), (36.0, 60.0, 12.0, 20.0, 0.5, 100e3)],
        // Flyback and the forward family.
        _ => vec![(85.0, 375.0, 12.0, 2.0, 0.5, 100e3), (36.0, 60.0, 12.0, 5.0, 0.5, 200e3), (300.0, 400.0, 24.0, 5.0, 0.7, 100e3), (18.0, 36.0, 5.0, 5.0, 0.4, 300e3)],
    }
}

/// PFC: line min, line max, bus, power, frequency.
const PFC_CASES: [(f64, f64, f64, f64, f64); 3] = [(85.0, 265.0, 400.0, 300.0, 65e3), (180.0, 265.0, 400.0, 1000.0, 100e3), (85.0, 140.0, 200.0, 100.0, 130e3)];

/// A bad token in text: NaN or infinity however it is formatted, an efficiency outside 0 to 100 %, a negative power.
fn text_fault(text: &str) -> Option<String> {
    let line = |pred: &dyn Fn(&str) -> bool| text.lines().find(|l| pred(l)).map(|l| l.chars().take(140).collect::<String>());
    if let Some(l) = text.lines().find(|l| bad_tokens(l)).map(|l| { let i = l.find("NaN").or_else(|| l.find("inf ")).unwrap_or(0); let i = l.floor_char_boundary(i.saturating_sub(70)); l[i..].chars().take(140).collect::<String>() }) {
        return Some(format!("NaN or inf: {l}"));
    }
    if let Some(l) = line(&|l| {
        l.match_indices("fficiency ").any(|(i, m)| {
            let rest = &l[i + m.len()..];
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
            rest[n.len()..].trim_start().starts_with('%') && n.parse::<f64>().is_ok_and(|x| !(0.0..=100.0).contains(&x))
        })
    }) {
        return Some(format!("efficiency out of range: {l}"));
    }
    if let Some(l) = line(&|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        w.windows(2).any(|p| matches!(p[1], "W" | "mW" | "kW" | "µW") && p[0].replace('−', "-").parse::<f64>().is_ok_and(|x| x < 0.0)) && !l.contains("carr")
    }) {
        return Some(format!("negative power: {l}"));
    }
    None
}

/// Bad tokens in text: NaN glued to anything; inf alone, signed or with a unit behind it.
fn bad_tokens(text: &str) -> bool {
    text.contains("NaN") || text.split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "inf" | "Inf" | "infV" | "infA" | "infW" | "infH" | "infF" | "infHz" | "infs"))
}

/// One frame of the whole app on tab `tab`; the screen's text.
fn frame(ctx: &egui::Context, app: &mut App, tab: Tab) -> String {
    app.tab = tab;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.frame_ui(ui));
    out.textures_delta.clear();
    let mut s = String::new();
    for shape in &out.shapes {
        if let egui::epaint::Shape::Text(t) = &shape.shape {
            s.push_str(t.galley.text());
            s.push('\n');
        }
    }
    s
}

/// The LTspice drawings' faults and whether any of the three files holds a bad token.
fn ltspice_faults(app: &App) -> Vec<String> {
    let family = app.topology.family();
    let (mut faults, texts): (Vec<String>, Vec<String>) = match family {
        Family::Flyback => {
            let e = app.ltspice_export();
            (opd_core::ltspice::drawing_problems(&e), vec![opd_core::ltspice::open_loop(&e), opd_core::ltspice::closed_loop(&e)])
        }
        Family::NonIsolated => {
            let e = app.ni_ltspice_export();
            (opd_core::ltspice_ni::drawing_problems(&e), vec![opd_core::ltspice_ni::open_loop(&e), opd_core::ltspice_ni::closed_loop(&e)])
        }
        Family::Sepic => {
            let e = app.sepic_ltspice_export();
            (opd_core::ltspice_ni::drawing_problems(&e), vec![opd_core::ltspice_ni::open_loop(&e), opd_core::ltspice_ni::closed_loop(&e)])
        }
        Family::Forward => {
            let e = app.fwd_ltspice_export();
            (opd_core::ltspice_fwd::drawing_problems(&e), vec![opd_core::ltspice_fwd::open_loop(&e), opd_core::ltspice_fwd::closed_loop(&e)])
        }
        Family::Bridge => {
            let e = app.bridge_ltspice_export();
            (opd_core::ltspice_bridge::drawing_problems(&e), vec![opd_core::ltspice_bridge::open_loop(&e), opd_core::ltspice_bridge::closed_loop(&e)])
        }
        Family::Pfc => {
            let e = app.pfc_ltspice_export();
            (opd_core::ltspice_pfc::drawing_problems(&e), vec![opd_core::ltspice_pfc::open_loop(&e), opd_core::ltspice_pfc::closed_loop(&e)])
        }
        Family::Llc => {
            let e = app.llc_ltspice_export();
            (opd_core::ltspice_llc::drawing_problems(&e), vec![opd_core::ltspice_llc::open_loop(&e), opd_core::ltspice_llc::closed_loop(&e)])
        }
    };
    if texts.iter().any(|t| bad_tokens(t)) {
        faults.push("a bad number in the LTspice file".into());
    }
    faults
}

/// Everything for one app already set to its requirements. Returns the faults, and writes the state of the tabs to `log`.
fn exercise(app: &mut App, log: &mut String) -> Vec<String> {
    let mut faults = Vec::new();
    let ctx = egui::Context::default();
    // The frames that settle the suggestions and the fed-back losses.
    for _ in 0..4 {
        for tab in [Tab::Requirements, Tab::PowerStage, Tab::Magnetics, Tab::Capacitors] {
            frame(&ctx, app, tab);
        }
    }
    let (lo, hi) = (app.spec.vin_min, app.spec.vin_max);
    let points: Vec<(f64, f64)> = if app.topology.family() == Family::Pfc { vec![(0.0, 1.0), (0.0, 0.1)] } else { vec![(lo, 1.0), (hi, 1.0), (hi, 0.1), (lo, 0.01)] };
    let mut slowest = (0.0, Tab::Requirements);
    for &(vin, load) in &points {
        if vin > 0.0 {
            app.vin = vin;
        }
        app.load = load;
        for tab in Tab::ALL {
            let start = Instant::now();
            let text = frame(&ctx, app, tab);
            let text2 = frame(&ctx, app, tab);
            let dt = start.elapsed().as_secs_f64();
            if dt > slowest.0 {
                slowest = (dt, tab);
            }
            for (k, t) in [&text, &text2].iter().enumerate() {
                if let Some(f) = text_fault(t) {
                    faults.push(format!("tab {} at Vin {vin}, load {load} (frame {k}): {f}", tab.title()));
                    break;
                }
            }
        }
    }
    let html = app.report_html();
    if !html.ends_with("</body></html>") {
        faults.push("the report is cut short".into());
    }
    if bad_tokens(&html) {
        let i = html.find("NaN").or_else(|| html.find("inf")).unwrap_or(0);
        faults.push(format!("NaN or inf in the report near: {}", html[i.saturating_sub(60)..].chars().take(100).collect::<String>().replace('\n', " ")));
    }
    if app.bom_csv().lines().count() < 3 {
        faults.push("the BOM is empty".into());
    }
    faults.extend(ltspice_faults(app));

    // Save and open: the same status on every tab.
    let settle = |ctx: &egui::Context, app: &mut App| {
        for _ in 0..3 {
            frame(ctx, app, Tab::Requirements);
            std::thread::sleep(crate::losses_tab::FEED_SETTLE + std::time::Duration::from_millis(50));
            for tab in [Tab::PowerStage, Tab::Magnetics, Tab::Capacitors, Tab::Losses] {
                frame(ctx, app, tab);
            }
        }
    };
    settle(&ctx, app);
    let before = app.tab_problems().iter().map(|x| (x.0 as usize, x.1)).collect::<Vec<_>>();
    let saved = app.to_project();
    let mut other = App::new(crate::data_dir());
    let notes = other.apply_project(saved);
    if !notes.is_empty() {
        faults.push(format!("reopening: {notes:?}"));
    }
    settle(&ctx, &mut other);
    let after = other.tab_problems().iter().map(|x| (x.0 as usize, x.1)).collect::<Vec<_>>();
    if before != after {
        faults.push(format!("the tabs' status changes on reopening: {before:?} against {after:?}"));
    }

    let _ = writeln!(log, "  slowest two frames {:.2} s on {}", slowest.0, slowest.1.title());
    // The state at Vin min, full load, as a person would first see it.
    app.vin = lo;
    app.load = 1.0;
    for (tab, st, texts) in app.tab_problems() {
        let _ = writeln!(log, "  {} {:?} {}", tab.title(), st, texts.len());
        for t in texts.iter().take(6) {
            let _ = writeln!(log, "      {}", t.chars().take(190).collect::<String>());
        }
    }
    faults
}

#[test]
#[ignore]
fn stress_sweep() {
    let Some(dir) = crate::data_dir() else { return };
    let only = std::env::var("OPD_STRESS_ONLY").unwrap_or_default().to_lowercase();
    let out = std::env::var("OPD_STRESS_OUT").ok();
    let mut log = String::new();
    let mut failures = 0;
    quiet_panics();
    for t in Topology::ALL {
        let family = t.family();
        let n = if family == Family::Pfc { PFC_CASES.len() } else { cases(t).len() };
        for k in 0..n {
            let name = format!("{} case {}", t.name(), k + 1);
            if !only.is_empty() && !name.to_lowercase().contains(&only) {
                continue;
            }
            let start = Instant::now();
            let mut state = String::new();
            let dir = dir.clone();
            let run = catch_unwind(AssertUnwindSafe(|| {
                let mut app = App::new(Some(dir));
                app.set_topology(t);
                if family == Family::Pfc {
                    let (a, b, v, p, f) = PFC_CASES[k];
                    let r = &mut app.pfc.req;
                    (r.vac_min, r.vac_max, r.vout, r.pout, r.fsw) = (a, b, v, p, f);
                    r.vmin_holdup = 0.75 * v;
                } else {
                    set_case(&mut app, cases(t)[k]);
                }
                exercise(&mut app, &mut state)
            }));
            let dt = start.elapsed().as_secs_f64();
            let faults = match run {
                Ok(f) => f,
                Err(e) => {
                    let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    vec![format!("PANIC at {}: {}", LAST_PANIC.lock().unwrap(), msg.chars().take(200).collect::<String>())]
                }
            };
            let line = format!("{name}: {} fault(s), {dt:.1} s", faults.len());
            eprintln!("{line}");
            let _ = writeln!(log, "{line}");
            for f in &faults {
                let _ = writeln!(log, "  FAULT {f}");
                eprintln!("  FAULT {}", f.chars().take(200).collect::<String>());
            }
            log.push_str(&state);
            failures += faults.len();
            if let Some(p) = &out {
                let _ = std::fs::write(p, &log);
            }
        }
    }
    *RUNNING.lock().unwrap() = (String::new(), None);
    let _ = std::panic::take_hook();
    assert_eq!(failures, 0, "see the log");
}

/// Where the last panic was, for the log (the hook keeps the panics themselves off the console), and a watchdog: a case that runs longer than this is a hang, reported by name.
static LAST_PANIC: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static RUNNING: std::sync::Mutex<(String, Option<Instant>)> = std::sync::Mutex::new((String::new(), None));
const HANG_S: u64 = 120;

fn quiet_panics() {
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let ours = bt.lines().filter(|l| l.contains("opd-") && l.contains(".rs:") && !l.contains("stress.rs")).map(|l| l.trim().trim_start_matches("at ")).collect::<Vec<_>>();
        let ours = ours.iter().take(1).chain(ours.iter().skip(1).filter(|l| l.contains("opd-app")).take(3)).cloned().collect::<Vec<_>>().join(" < ");
        let at = format!("{} [{ours}]", info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default());
        *LAST_PANIC.lock().unwrap() = at;
    }));
    let out = std::env::var("OPD_STRESS_OUT").ok();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let r = RUNNING.lock().unwrap();
        if r.1.is_some_and(|t| t.elapsed().as_secs() > HANG_S) {
            let line = format!("\nHANG over {HANG_S} s: {}\n", r.0);
            eprintln!("{line}");
            if let Some(p) = &out {
                let old = std::fs::read_to_string(p).unwrap_or_default();
                let _ = std::fs::write(p, old + &line);
            }
            std::process::exit(3);
        }
    });
}

/// The requirements for one topology.
fn set_case(app: &mut App, c: Case) {
    let (a, b, v, i, vf, f) = c;
    app.spec.vin_min = a;
    app.spec.vin_max = b;
    app.spec.fsw = f;
    app.spec.outputs.truncate(1);
    app.spec.main = 0;
    let o = &mut app.spec.outputs[0];
    (o.vout, o.iout, o.vf) = (v, i, vf);
    if app.topology.family() == Family::Flyback {
        app.design = opd_core::flyback::suggest(&app.spec);
    }
}

/// Runs `f` on a fresh app of the topology and logs it; the number of faults.
fn run_one(name: &str, t: Topology, dir: &std::path::Path, log: &mut String, out: &Option<String>, f: impl FnOnce(&mut App, &mut String) -> Vec<String>) -> usize {
    eprintln!("start {name}");
    *RUNNING.lock().unwrap() = (name.to_string(), Some(Instant::now()));
    let start = Instant::now();
    let mut state = String::new();
    let run = catch_unwind(AssertUnwindSafe(|| {
        let mut app = App::new(Some(dir.to_path_buf()));
        app.set_topology(t);
        f(&mut app, &mut state)
    }));
    let faults = run.unwrap_or_else(|e| {
        let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        vec![format!("PANIC at {}: {}", LAST_PANIC.lock().unwrap(), msg.chars().take(200).collect::<String>())]
    });
    let dt = start.elapsed().as_secs_f64();
    let _ = writeln!(log, "{name}: {} fault(s), {dt:.1} s", faults.len());
    eprintln!("{name}: {} fault(s), {dt:.1} s", faults.len());
    for x in &faults {
        let _ = writeln!(log, "  FAULT {x}");
        eprintln!("  FAULT {}", x.chars().take(200).collect::<String>());
    }
    log.push_str(&state);
    if let Some(p) = out {
        let _ = std::fs::write(p, &*log);
    }
    faults.len()
}

/// Every tab a few times, with the report and the LTspice drawings: the short form for the many cases of the sweeps below.
fn quick(app: &mut App) -> Vec<String> {
    let mut faults = Vec::new();
    let ctx = egui::Context::default();
    for _ in 0..3 {
        for tab in Tab::ALL {
            let text = frame(&ctx, app, tab);
            if let Some(f) = text_fault(&text) {
                faults.push(format!("tab {}: {f}", tab.title()));
            }
        }
    }
    // The report tab holds its buttons back until the requirements are complete: so does this.
    let open = if app.topology.family() == Family::Pfc { app.pfc_requirement_problems().is_empty() && app.pfc_spec().problem().is_none() } else { app.requirements_ok() };
    if open {
        let html = app.report_html();
        if let Some(f) = text_fault(&html) {
            faults.push(format!("report: {f}"));
        }
        let _ = app.bom_csv();
        faults.extend(ltspice_faults(app));
    }
    faults.sort();
    faults.dedup();
    faults
}

/// What a person could type: nothing sensible, but the app must stay up and say what is wrong.
const ODD: [(&str, Case); 11] = [
    ("Vin min above max", (60.0, 36.0, 12.0, 2.0, 0.5, 100e3)),
    ("no current", (36.0, 60.0, 12.0, 0.0, 0.5, 100e3)),
    ("no output voltage", (36.0, 60.0, 0.0, 2.0, 0.5, 100e3)),
    ("no frequency", (36.0, 60.0, 12.0, 2.0, 0.5, 0.0)),
    ("no input", (0.0, 0.0, 12.0, 2.0, 0.5, 100e3)),
    ("negative values", (-36.0, -60.0, -12.0, -2.0, -0.5, -100e3)),
    ("huge", (1e6, 2e6, 1e5, 1e4, 10.0, 100e6)),
    ("tiny", (0.1, 0.2, 1e-3, 1e-6, 0.0, 1e3)),
    ("output above input", (10.0, 12.0, 100.0, 1.0, 0.5, 100e3)),
    ("output below input", (100.0, 120.0, 1.0, 1.0, 0.5, 100e3)),
    ("drop above output", (36.0, 60.0, 1.0, 1.0, 5.0, 100e3)),
];

#[test]
#[ignore]
fn stress_odd() {
    let Some(dir) = crate::data_dir() else { return };
    let out = std::env::var("OPD_STRESS_OUT").ok();
    let only = std::env::var("OPD_STRESS_ONLY").unwrap_or_default().to_lowercase();
    let (mut log, mut failures) = (String::new(), 0);
    quiet_panics();
    for t in Topology::ALL {
        for (what, c) in ODD {
            let name = format!("{}: {what}", t.name());
            if !only.is_empty() && !name.to_lowercase().contains(&only) {
                continue;
            }
            failures += run_one(&name, t, &dir, &mut log, &out, |app, _| {
                if t.family() == Family::Pfc {
                    let r = &mut app.pfc.req;
                    (r.vac_min, r.vac_max, r.vout, r.pout, r.fsw) = (c.0, c.1, c.2, c.2 * c.3, c.5);
                } else {
                    set_case(app, c);
                }
                app.load = 0.01;
                let mut f = quick(app);
                app.load = 1.0;
                app.vin = c.0;
                f.extend(quick(app));
                f.sort();
                f.dedup();
                f
            });
        }
    }
    *RUNNING.lock().unwrap() = (String::new(), None);
    let _ = std::panic::take_hook();
    assert_eq!(failures, 0, "see the log");
}

/// The magnetic parts of the topology on one core, each following its suggestions.
fn set_core(app: &mut App, core: &opd_core::magnetics::Core, material: &opd_core::magnetics::Material) {
    let family = core.family.clone();
    match app.topology.family() {
        Family::Flyback => {
            if let Ok(m) = &mut app.mag {
                m.family = family;
                m.build.core = core.clone();
                m.build.material = material.clone();
            }
        }
        Family::NonIsolated | Family::Pfc => {
            if let Some(i) = &mut app.ind {
                i.family = family;
                i.build.core = core.clone();
                i.build.material = material.clone();
            }
        }
        Family::Sepic => {
            for i in &mut app.sepic_ind {
                i.family = family.clone();
                i.build.core = core.clone();
                i.build.material = material.clone();
            }
        }
        Family::Forward => {
            if let Some(x) = &mut app.fwd_xf {
                x.family = family;
                x.build.core = core.clone();
                x.build.material = material.clone();
            }
        }
        Family::Bridge => {
            if let Some(x) = &mut app.bridge_xf {
                x.family = family;
                x.build.core = core.clone();
                x.build.material = material.clone();
            }
        }
        Family::Llc => {
            if let Some(x) = &mut app.llc_xf {
                x.family = family.clone();
                x.res_family = family;
                x.build.core = core.clone();
                x.build.material = material.clone();
                x.res.core = core.clone();
                x.res.material = material.clone();
            }
        }
    }
}

/// One requirement, a spread of the library's cores (OPD_STRESS_STEP-th core, default 12th), every topology.
#[test]
#[ignore]
fn stress_cores() {
    let Some(dir) = crate::data_dir() else { return };
    let out = std::env::var("OPD_STRESS_OUT").ok();
    let only = std::env::var("OPD_STRESS_ONLY").unwrap_or_default().to_lowercase();
    let step: usize = std::env::var("OPD_STRESS_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(12);
    let (mut log, mut failures) = (String::new(), 0);
    quiet_panics();
    let App { mag: Ok(m), .. } = App::new(Some(dir.clone())) else { return };
    let usable: Vec<_> = m.lib.cores.iter().filter(|c| !m.lib.materials_for(c).is_empty()).step_by(step).collect();
    eprintln!("{} cores of {}", usable.len(), m.lib.cores.len());
    for t in Topology::ALL {
        if !only.is_empty() && !t.name().to_lowercase().contains(&only) {
            continue;
        }
        for c in &usable {
            let mats = m.lib.materials_for(c);
            let material = mats[mats.len() / 2];
            let name = format!("{} on {} {} {}", t.name(), c.family, c.size, material.name);
            failures += run_one(&name, t, &dir, &mut log, &out, |app, _| {
                if t.family() != Family::Pfc {
                    let first = cases(t)[0];
                    set_case(app, first);
                }
                // The tabs make their parts the first time they are drawn.
                let ctx = egui::Context::default();
                for tab in Tab::ALL {
                    frame(&ctx, app, tab);
                }
                set_core(app, c, material);
                quick(app)
            });
        }
    }
    *RUNNING.lock().unwrap() = (String::new(), None);
    let _ = std::panic::take_hook();
    assert_eq!(failures, 0, "see the log");
}

/// The isolated families with three outputs, and the bridges with each kind of secondary.
#[test]
#[ignore]
fn stress_outputs() {
    use opd_core::bridge::Secondary;
    use opd_core::flyback::Output;
    let Some(dir) = crate::data_dir() else { return };
    let out = std::env::var("OPD_STRESS_OUT").ok();
    let (mut log, mut failures) = (String::new(), 0);
    quiet_panics();
    for t in Topology::ALL {
        if !matches!(t.family(), Family::Flyback | Family::Forward | Family::Bridge | Family::Llc) {
            continue;
        }
        let name = format!("{} with three outputs", t.name());
        failures += run_one(&name, t, &dir, &mut log, &out, |app, _| {
            set_case(app, cases(t)[0]);
            app.spec.outputs.push(Output { name: "out 2".into(), vout: 5.0, iout: 1.0, vf: 0.4 });
            app.spec.outputs.push(Output { name: "out 3".into(), vout: 15.0, iout: 0.2, vf: 0.7 });
            let mut f = quick(app);
            app.spec.main = 2;
            f.extend(quick(app));
            f.sort();
            f.dedup();
            f
        });
        if t.family() == Family::Bridge {
            for s in Secondary::ALL {
                for k in 0..cases(t).len() {
                    let name = format!("{} {s:?} case {}", t.name(), k + 1);
                    failures += run_one(&name, t, &dir, &mut log, &out, |app, state| {
                        set_case(app, cases(t)[k]);
                        app.bridge.secondary = s;
                        app.bridge.follow = true;
                        exercise(app, state)
                    });
                }
            }
        }
    }
    *RUNNING.lock().unwrap() = (String::new(), None);
    let _ = std::panic::take_hook();
    assert_eq!(failures, 0, "see the log");
}

/// OPD_LTSPICE_OUT=<dir>: closed-loop LTspice files of representative stages at Vin min, full load, as the suggestions leave them, to see whether the suggested input filter rings after a load step.
#[test]
#[ignore]
fn write_filter_benches() {
    let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let reps: [(Topology, Case); 7] = [
        (Topology::Buck, (36.0, 60.0, 12.0, 10.0, 0.5, 200e3)),
        (Topology::Boost, (12.0, 24.0, 48.0, 3.0, 0.7, 200e3)),
        (Topology::Sepic, (36.0, 60.0, 24.0, 3.0, 0.7, 200e3)),
        (Topology::Flyback, (120.0, 375.0, 12.0, 4.0, 0.5, 100e3)),
        (Topology::ForwardSingle, (36.0, 60.0, 12.0, 5.0, 0.5, 200e3)),
        (Topology::FullBridge, (36.0, 60.0, 12.0, 20.0, 0.5, 100e3)),
        (Topology::PhaseShiftedFullBridge, (360.0, 420.0, 48.0, 20.0, 0.7, 200e3)),
    ];
    let ctx = egui::Context::default();
    for (t, c) in reps {
        let mut app = App::new(crate::data_dir());
        app.set_topology(t);
        set_case(&mut app, c);
        app.vin = c.0;
        app.load = 1.0;
        for _ in 0..4 {
            for tab in Tab::ALL {
                frame(&ctx, &mut app, tab);
            }
            std::thread::sleep(crate::losses_tab::FEED_SETTLE + std::time::Duration::from_millis(50));
        }
        let (text, f): (String, String) = match t.family() {
            Family::Flyback => {
                let e = app.ltspice_export();
                (opd_core::ltspice::closed_loop(&e), format!("{:?}", e.filter))
            }
            Family::NonIsolated => {
                let e = app.ni_ltspice_export();
                (opd_core::ltspice_ni::closed_loop(&e), format!("{:?}", e.filter))
            }
            Family::Sepic => {
                let e = app.sepic_ltspice_export();
                (opd_core::ltspice_ni::closed_loop(&e), format!("{:?}", e.filter))
            }
            Family::Forward => {
                let e = app.fwd_ltspice_export();
                (opd_core::ltspice_fwd::closed_loop(&e), format!("{:?}", e.filter))
            }
            _ => {
                let e = app.bridge_ltspice_export();
                (opd_core::ltspice_bridge::closed_loop(&e), format!("{:?}", e.filter))
            }
        };
        let stem = format!("{t:?}").to_lowercase();
        std::fs::write(std::path::Path::new(&dir).join(format!("{stem}.asc")), text).unwrap();
        println!("{stem}: {f}");
        for (tab, st, problems) in app.tab_problems() {
            if matches!(tab, Tab::Control | Tab::Emi | Tab::Capacitors) {
                println!("  {} {st:?}: {:?}", tab.title(), problems.iter().map(|p| p.chars().take(110).collect::<String>()).collect::<Vec<_>>());
            }
        }
    }
}

/// OPD_LTSPICE_OUT=<dir>: the light-load corners at Vin max (`design/hardening.md`): `ol10` open loop at the app's duty, 10 % load (does the output land where the app says?), `cl10` and `cl01` closed loop at 10 % and 1 %, `step` closed loop from 10 % to 100 % and back; for comparison `olfull` and `olfullmin`, open loop at full load, Vin max and min; `eff10` and `efffull`, closed loop with no step, for the efficiency against tab 6. Prints what the app expects.
#[test]
#[ignore]
fn write_corner_benches() {
    let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let reps: [(Topology, Case); 18] = [
        (Topology::Buck, (36.0, 60.0, 12.0, 10.0, 0.5, 200e3)),
        (Topology::SyncBuck, (36.0, 60.0, 12.0, 10.0, 0.5, 200e3)),
        (Topology::Boost, (12.0, 24.0, 48.0, 3.0, 0.7, 200e3)),
        (Topology::InvertingBuckBoost, (12.0, 24.0, 12.0, 3.0, 0.5, 200e3)),
        (Topology::Sepic, (36.0, 60.0, 24.0, 3.0, 0.7, 200e3)),
        (Topology::Cuk, (36.0, 60.0, 24.0, 3.0, 0.7, 200e3)),
        (Topology::Zeta, (36.0, 60.0, 24.0, 3.0, 0.7, 200e3)),
        (Topology::Flyback, (120.0, 375.0, 12.0, 4.0, 0.5, 100e3)),
        (Topology::ForwardSingle, (36.0, 60.0, 12.0, 5.0, 0.5, 200e3)),
        (Topology::ForwardTwoSwitch, (36.0, 60.0, 12.0, 5.0, 0.5, 200e3)),
        (Topology::ForwardActiveClamp, (36.0, 60.0, 12.0, 5.0, 0.5, 200e3)),
        (Topology::PushPull, (36.0, 60.0, 12.0, 20.0, 0.5, 100e3)),
        (Topology::HalfBridge, (36.0, 60.0, 12.0, 20.0, 0.5, 100e3)),
        (Topology::FullBridge, (36.0, 60.0, 12.0, 20.0, 0.5, 100e3)),
        (Topology::PhaseShiftedFullBridge, (360.0, 420.0, 48.0, 20.0, 0.7, 200e3)),
        (Topology::Buck, (24.0, 24.0, 5.0, 2.0, 0.5, 300e3)),
        (Topology::LlcHalfBridge, (360.0, 420.0, 24.0, 12.5, 0.5, 200e3)),
        // Vac range, output, power (in the current's place), frequency.
        (Topology::BoostPfc, (85.0, 265.0, 400.0, 300.0, 0.0, 65e3)),
    ];
    let only = std::env::var("OPD_STRESS_ONLY").ok();
    let ctx = egui::Context::default();
    for (n, (t, c)) in reps.into_iter().enumerate() {
        let stem = if n == 15 { "smallbuck".to_string() } else { format!("{t:?}").to_lowercase() };
        if only.as_ref().is_some_and(|o| !stem.contains(o.as_str())) {
            continue;
        }
        for (kind, load, step) in [("ol10", 0.1, None), ("cl10", 0.1, None), ("cl01", 0.01, None), ("step", 1.0, Some(0.9)), ("olfull", 1.0, None), ("olfullmin", 1.0, None), ("eff10", 0.1, Some(0.0)), ("efffull", 1.0, Some(0.0))] {
            let mut app = App::new(crate::data_dir());
            app.set_topology(t);
            if t == Topology::BoostPfc {
                let r = &mut app.pfc.req;
                (r.vac_min, r.vac_max, r.vout, r.pout, r.fsw) = (c.0, c.1, c.2, c.3, c.5);
                r.vmin_holdup = 0.75 * c.2;
                app.pfc.view_vac = c.1;
            } else {
                set_case(&mut app, c);
            }
            app.vin = if kind == "olfullmin" { c.0 } else { c.1 };
            app.load = load;
            for _ in 0..4 {
                for tab in Tab::ALL {
                    frame(&ctx, &mut app, tab);
                }
                std::thread::sleep(crate::losses_tab::FEED_SETTLE + std::time::Duration::from_millis(50));
            }
            let open = kind.starts_with("ol");
            let (text, duty, i_pk, comp0): (String, f64, f64, f64) = match t.family() {
                Family::Flyback => {
                    let mut e = app.ltspice_export();
                    e.step = step.unwrap_or(e.step);
                    (if open { opd_core::ltspice::open_loop(&e) } else { opd_core::ltspice::closed_loop(&e) }, e.duty, e.i_pk, e.comp0)
                }
                Family::NonIsolated | Family::Sepic => {
                    let mut e = if t.family() == Family::Sepic { app.sepic_ltspice_export() } else { app.ni_ltspice_export() };
                    e.step = step.unwrap_or(e.step);
                    (if open { opd_core::ltspice_ni::open_loop(&e) } else { opd_core::ltspice_ni::closed_loop(&e) }, e.duty, e.i_pk, e.comp0)
                }
                Family::Forward => {
                    let mut e = app.fwd_ltspice_export();
                    e.step = step.unwrap_or(e.step);
                    (if open { opd_core::ltspice_fwd::open_loop(&e) } else { opd_core::ltspice_fwd::closed_loop(&e) }, e.duty, e.i_pk, e.comp0)
                }
                Family::Llc => {
                    let mut e = app.llc_ltspice_export();
                    e.step = step.unwrap_or(e.step);
                    (if open { opd_core::ltspice_llc::open_loop(&e) } else { opd_core::ltspice_llc::closed_loop(&e) }, 0.0, e.i_pk, 0.0)
                }
                Family::Pfc => {
                    let mut e = app.pfc_ltspice_export();
                    e.step = step.unwrap_or(e.step);
                    (if open { opd_core::ltspice_pfc::open_loop(&e) } else { opd_core::ltspice_pfc::closed_loop(&e) }, 0.0, e.i_pk, 0.0)
                }
                _ => {
                    let mut e = app.bridge_ltspice_export();
                    e.step = step.unwrap_or(e.step);
                    (if open { opd_core::ltspice_bridge::open_loop(&e) } else { opd_core::ltspice_bridge::closed_loop(&e) }, e.duty, e.i_pk, e.comp0)
                }
            };
            std::fs::write(std::path::Path::new(&dir).join(format!("{stem}_{kind}.asc")), text).unwrap();
            let eff = match t.family() {
                Family::Flyback => app.budget_at(app.vin, load).efficiency,
                Family::NonIsolated => app.ni_budget_at(app.vin, load).efficiency,
                Family::Sepic => app.sepic_budget_at(app.vin, load).efficiency,
                Family::Forward => app.fwd_budget_at(app.vin, load).efficiency,
                Family::Llc => app.llc_budget_at(app.vin, load).efficiency,
                Family::Pfc => app.pfc_budget_at(c.1).efficiency,
                _ => app.bridge_budget_at(app.vin, load).efficiency,
            };
            println!("{stem}_{kind}: vin {} load {load} vout {} duty {duty:.4} i_pk {i_pk:.3} comp0 {comp0:.4} eff {eff:.4}", app.vin, c.2);
        }
    }
}

/// The nonsense requirements on one topology of each family but the LLC (its solver makes this slow; `stress_odd` has it): each tab draws, the report and the files where the app offers them, nothing panics.
#[test]
fn odd_inputs_stay_up() {
    if crate::data_dir().is_none() {
        return;
    }
    for t in [Topology::Flyback, Topology::Buck, Topology::Sepic, Topology::ForwardSingle, Topology::FullBridge, Topology::BoostPfc] {
        for (what, c) in ODD {
            let mut app = App::new(crate::data_dir());
            app.set_topology(t);
            if t.family() == Family::Pfc {
                let r = &mut app.pfc.req;
                (r.vac_min, r.vac_max, r.vout, r.pout, r.fsw) = (c.0, c.1, c.2, c.2 * c.3, c.5);
            } else {
                set_case(&mut app, c);
            }
            app.load = 0.01;
            app.vin = c.0;
            let f = quick(&mut app);
            assert!(f.iter().all(|x| !x.contains("NaN or inf")), "{t:?} {what}: {f:?}");
        }
    }
}

/// Zero or negative outputs hold the tabs back; a value that is not finite shows as a dash; the exported gm amplifier's COMP has its clamp.
#[test]
fn guards() {
    let mut app = App::new(crate::data_dir());
    app.set_topology(Topology::Buck);
    set_case(&mut app, cases(Topology::Buck)[1]);
    assert!(app.requirements_ok());
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut a = App::new(crate::data_dir());
        a.set_topology(Topology::Buck);
        set_case(&mut a, cases(Topology::Buck)[1]);
        a.spec.outputs[0].iout = bad;
        assert!(!a.requirements_ok(), "Iout {bad}");
        a.spec.outputs[0].iout = 1.0;
        a.spec.outputs[0].vout = bad;
        assert!(!a.requirements_ok(), "Vout {bad}");
    }
    assert_eq!(crate::eng(f64::NAN, "H"), "–");
    assert_eq!(crate::eng(f64::INFINITY, "Ω"), "–");
    assert_eq!(crate::eng(0.0, "V"), "0.000 V");
    assert_eq!(crate::eng(2.2e-6, "H"), "2.200 µH");
    if app.mag.is_ok() {
        let ctx = egui::Context::default();
        for tab in Tab::ALL {
            frame(&ctx, &mut app, tab);
        }
        let file = opd_core::ltspice_ni::closed_loop(&app.ni_ltspice_export());
        assert!(file.contains("I=ea(V(FB,PGND))+cl(V(COMP,PGND))") && file.contains(".func cl(x) {"), "the clamp");
    }
}

/// Regression check on saved designs (it found findings 55 and 56, 2026-12-14): every `.opd` under OPD_PROJECTS (a folder, searched one level down) opens and shows no open problems on any tab. Run after a
/// model change on the designs that were clean before (the walk-through projects, which live in the user's folder and are not in the repository):
/// `OPD_PROJECTS=~/Documents/OpenPowerDesigner cargo test -p opd-app saved_projects_open_clean -- --ignored --nocapture`.
#[test]
#[ignore]
fn saved_projects_open_clean() {
    let Some(root) = std::env::var_os("OPD_PROJECTS").map(std::path::PathBuf::from) else {
        eprintln!("OPD_PROJECTS not set: nothing checked");
        return;
    };
    let list = |d: &std::path::Path| std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default();
    let mut files: Vec<_> = list(&root).into_iter().flat_map(|p| if p.is_dir() { list(&p) } else { vec![p] }).filter(|p| p.extension().is_some_and(|x| x == "opd") && p.file_stem().is_some_and(|s| s != "autosave")).collect();
    files.sort();
    assert!(!files.is_empty(), "no .opd files under {}", root.display());
    let mut bad = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let project = match crate::project::load(f) {
            Ok(p) => p,
            Err(e) => {
                bad.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mut app = App::new(crate::data_dir());
        let notes = app.apply_project(project);
        let ctx = egui::Context::default();
        // The frames that settle the suggestions and the fed-back losses.
        for _ in 0..4 {
            for tab in Tab::ALL {
                frame(&ctx, &mut app, tab);
            }
            std::thread::sleep(crate::losses_tab::FEED_SETTLE + std::time::Duration::from_millis(50));
        }
        for tab in Tab::ALL {
            frame(&ctx, &mut app, tab);
        }
        let problems: Vec<String> = app.tab_problems().into_iter().flat_map(|(tab, _, texts)| texts.into_iter().map(move |t| format!("{}: {t}", tab.title()))).collect();
        println!("{name}: {} ({}){}", app.topology.name(), if problems.is_empty() { "clean".to_string() } else { format!("{} problem(s)", problems.len()) }, if notes.is_empty() { String::new() } else { format!(" notes {notes:?}") });
        for p in problems.iter().take(6) {
            println!("    {}", p.chars().take(200).collect::<String>());
        }
        if !problems.is_empty() {
            bad.push(format!("{name}: {}", problems.len()));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Frames until the suggestions and the fed-back losses have settled, then every open problem.
fn settled_problems(app: &mut App) -> Vec<String> {
    let ctx = egui::Context::default();
    for _ in 0..4 {
        for tab in Tab::ALL {
            frame(&ctx, app, tab);
        }
        std::thread::sleep(crate::losses_tab::FEED_SETTLE + std::time::Duration::from_millis(50));
    }
    for tab in Tab::ALL {
        frame(&ctx, app, tab);
    }
    app.tab_problems().into_iter().flat_map(|(tab, _, texts)| texts.into_iter().map(move |t| format!("{}: {t}", tab.title()))).collect()
}

/// Every topology's example requirements (`starting`) open with no problem on any tab, picked in a fresh app and picked in turn in one app. Run with the core data
/// (without it the magnetics are not evaluated): `OPD_DATA=<folder> cargo test -p opd-app example_requirements_open_clean -- --ignored --nocapture`.
#[test]
#[ignore]
fn example_requirements_open_clean() {
    let mut walked = App::new(crate::data_dir());
    let mut bad = Vec::new();
    for t in Topology::ALL {
        let mut app = App::new(crate::data_dir());
        app.set_topology(t);
        walked.set_topology(t);
        for (how, a) in [("fresh", &mut app), ("in turn", &mut walked)] {
            let p = settled_problems(a);
            println!("{} [{how}]: {}", t.name(), if p.is_empty() { "clean".to_string() } else { p.join(" | ") });
            bad.extend(p.into_iter().map(|x| format!("{} [{how}]: {x}", t.name())));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The examples follow the topology until a requirement is edited.
#[test]
fn examples_follow_the_topology_until_edited() {
    let mut app = App::new(None);
    assert_eq!(app.spec, crate::starting::spec(Topology::Flyback));
    // Every change from an untouched example lands on the new one's, after the stage's own adjustments too.
    for t in Topology::ALL.into_iter().chain([Topology::Flyback]).filter(|t| *t != Topology::BoostPfc) {
        app.set_topology(t);
        assert_eq!(app.spec, crate::starting::spec(t), "{}", t.name());
    }
    // Through the PFC stage, which has requirements of its own, the next one still loads.
    app.set_topology(Topology::BoostPfc);
    app.set_topology(Topology::Buck);
    assert_eq!(app.spec, crate::starting::spec(Topology::Buck));
    // An edited requirement stays.
    app.spec.vin_max = 30.0;
    app.set_topology(Topology::Boost);
    assert_eq!((app.spec.vin_min, app.spec.vin_max), (18.0, 30.0));
    // The PFC's example loads over its built-in case, and an edited PFC requirement stays.
    assert_eq!(app.pfc.req, crate::starting::pfc());
    app.pfc.req.pout = 250.0;
    app.set_topology(Topology::BoostPfc);
    assert_eq!(app.pfc.req.pout, 250.0);
}

/// Writes the open-loop (`<name>.asc`) and closed-loop (`<name>.cl.asc`) LTspice file of every topology's example at Vin min and Vin max, full load, into OPD_LT (`<topology>.<lo|hi>.asc`), with the output
/// voltage each should give in `targets.txt`. `tools/walkthrough/examples_lt.py` runs and compares them. The component library is the one in OPD_HOME (else the
/// user's): `OPD_HOME=<folder> OPD_LT=<folder> cargo test -p opd-app write_example_ltspice -- --ignored`.
#[test]
#[ignore]
fn write_example_ltspice() {
    let Some(dir) = std::env::var_os("OPD_LT").map(std::path::PathBuf::from) else {
        eprintln!("OPD_LT not set: nothing written");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut targets = String::new();
    // OPD_LT_ONLY=<part of a topology's name>: only those; OPD_LT_VOLTAGE: the bridge family's controller in voltage mode.
    let only = std::env::var("OPD_LT_ONLY").ok();
    for (k, t) in Topology::ALL.into_iter().enumerate() {
        if only.as_deref().is_some_and(|o| !format!("{t:?}").contains(o)) {
            continue;
        }
        let (db, _) = crate::components::open(crate::data_dir().as_deref()).unwrap();
        let mut app = App::with_db(crate::data_dir(), Some(db));
        app.set_topology(t);
        if t.family() == Family::Bridge && std::env::var_os("OPD_LT_VOLTAGE").is_some() {
            app.bridge_ctl.own_mode = true;
            app.bridge_ctl.build.mode = opd_core::ni_control::Mode::Voltage;
        }
        let problems = settled_problems(&mut app);
        if std::env::var_os("OPD_LT_ALLOW").is_none() {
            assert!(problems.is_empty(), "{}: {problems:?}", t.name());
        } else if !problems.is_empty() {
            eprintln!("{}: {problems:?}", t.name());
        }
        let pfc = t == Topology::BoostPfc;
        // The PFC file runs from the AC line: one low-line run.
        let corners: &[(&str, f64)] = if pfc { &[("lo", 0.0)] } else { &[("lo", 0.0), ("hi", 1.0)] };
        for &(tag, at_max) in corners {
            if !pfc {
                app.vin = if at_max > 0.0 { app.spec.vin_max } else { app.spec.vin_min };
            }
            settled_problems(&mut app);
            let file = match t.family() {
                Family::Flyback => opd_core::ltspice::open_loop(&app.ltspice_export()),
                Family::NonIsolated => opd_core::ltspice_ni::open_loop(&app.ni_ltspice_export()),
                Family::Sepic => opd_core::ltspice_ni::open_loop(&app.sepic_ltspice_export()),
                Family::Forward => opd_core::ltspice_fwd::open_loop(&app.fwd_ltspice_export()),
                Family::Bridge => opd_core::ltspice_bridge::open_loop(&app.bridge_ltspice_export()),
                Family::Pfc => opd_core::ltspice_pfc::open_loop(&app.pfc_ltspice_export()),
                Family::Llc => opd_core::ltspice_llc::open_loop(&app.llc_ltspice_export()),
            };
            let name = format!("{:02}_{:?}.{tag}", k + 1, t);
            std::fs::write(dir.join(format!("{name}.asc")), file).unwrap();
            let closed = match t.family() {
                Family::Flyback => opd_core::ltspice::closed_loop(&app.ltspice_export()),
                Family::NonIsolated => opd_core::ltspice_ni::closed_loop(&app.ni_ltspice_export()),
                Family::Sepic => opd_core::ltspice_ni::closed_loop(&app.sepic_ltspice_export()),
                Family::Forward => opd_core::ltspice_fwd::closed_loop(&app.fwd_ltspice_export()),
                Family::Bridge => opd_core::ltspice_bridge::closed_loop(&app.bridge_ltspice_export()),
                Family::Pfc => opd_core::ltspice_pfc::closed_loop(&app.pfc_ltspice_export()),
                Family::Llc => opd_core::ltspice_llc::closed_loop(&app.llc_ltspice_export()),
            };
            std::fs::write(dir.join(format!("{name}.cl.asc")), closed).unwrap();
            let vout = if pfc { app.pfc.req.vout } else { app.spec.outputs[app.spec.main].vout };
            let vin = if pfc { app.pfc.req.vac_min } else { app.vin };
            let _ = writeln!(targets, "{name} {vout} {vin}\n{name}.cl {vout} {vin}");
        }
    }
    std::fs::write(dir.join("targets.txt"), targets).unwrap();
}
