// SPDX-License-Identifier: GPL-3.0-or-later
//! Open Power Designer GUI: numbered, unlocked workflow tabs. The flyback, buck / boost and
//! forward families have all nine tabs. The flyback's, in the order built: tab 1
//! requirements, tab 2 flyback power stage with any number of secondaries
//! (`design/flyback_multi_output.md`, circuit in `schematic.rs`) and tab 3 the flyback transformer with the as-built feedback
//! (`design/flyback_transformer.md`), tab 4 the main FET and clamp (`switching_tab.rs`,
//! `design/flyback_switching.md`) and the output rectifiers, diode or SR (`rectifier_tab.rs`,
//! `design/flyback_rectifiers.md`), tab 5 the capacitors (`caps_tab.rs`, `design/flyback_capacitors.md`), tab 6
//! the loss budget (`losses_tab.rs`, `design/flyback_losses.md`), then control, EMI / filter and the report.

// A release build on Windows is a window program, not a console one (no black console window behind it).
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod appendix;
mod appendix_fwd;
mod appendix_ni;
mod appendix_pfc;
mod appendix_sepic;
mod caps_tab;
mod components;
mod control_tab;
mod emi_tab;
mod help;
mod library_ui;
mod losses_tab;
mod memo;
mod ni_caps_tab;
mod ni_control_tab;
mod ni_emi_tab;
mod ni_losses_tab;
mod ni_report;
mod ni_switching_tab;
mod project;
mod rectifier_tab;
mod report;
mod schematic;
mod fwd_caps_tab;
mod fwd_losses_tab;
mod fwd_control_tab;
mod fwd_emi_tab;
mod fwd_report;
mod fwd_switching_tab;
mod stage_bridge_tab;
mod stage_llc_tab;
mod starting;
#[cfg(test)]
mod stress;
mod xfmr_llc_tab;
mod llc_switching_tab;
mod llc_caps_tab;
mod llc_losses_tab;
mod llc_control_tab;
mod llc_emi_tab;
mod llc_report;
mod appendix_llc;
mod xfmr_bridge_tab;
mod bridge_switching_tab;
mod bridge_caps_tab;
mod bridge_losses_tab;
mod bridge_control_tab;
mod bridge_emi_tab;
mod bridge_report;
mod appendix_bridge;
mod stage_fwd_tab;
mod pfc_inductor_tab;
mod pfc_switching_tab;
mod pfc_caps_tab;
mod pfc_control_tab;
mod pfc_emi_tab;
mod pfc_report;
mod pfc_losses_tab;
mod pfc_swing_tabs;
mod stage_pfc_tab;
mod stage_sepic_tab;
mod sepic_caps_tab;
mod sepic_control_tab;
mod sepic_emi_tab;
mod sepic_inductor_tab;
mod sepic_losses_tab;
mod sepic_report;
mod sepic_switching_tab;
mod xfmr_fwd_tab;
mod stage_ni_tab;
mod inductor_tab;
mod inductor_part_tab;
mod inductor_powder_tab;
mod switching_tab;
mod derating_ui;
mod paths;

use std::path::PathBuf;

use eframe::egui;
use help::Help;
use egui_plot::{uniform_grid_spacer, Corner, HLine, Legend, Line, LineStyle, Plot, VLine};
use opd_core::flyback::{check, operate, suggest, Design, Mode, Output, Problem, Spec};
use opd_core::library::{load_data, Library};
use opd_core::magnetics::{self as mag, Build, Wire};
use opd_core::topology::{Family, Topology};
use opd_core::waveform::{waveforms, Trace};

fn main() -> eframe::Result {
    // `--size WxH` sets the window size (logical pixels), for screenshots.
    let size = std::env::args()
        .skip_while(|a| a != "--size")
        .nth(1)
        .and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?])))
        .filter(|s| s.iter().all(|v| (400.0..=6000.0).contains(v)))
        .unwrap_or([1180.0, 620.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size(size).with_title("Open Power Designer"),
        // OpenGL: the default wgpu start-up hung on the maintainer's machine (see Cargo.toml).
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    // `--tab N` opens on workflow tab N (1-9): handy for screenshots and checks.
    let data = data_dir();
    let start = std::env::args()
        .skip_while(|a| a != "--tab")
        .nth(1)
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| Tab::ALL.get(n.wrapping_sub(1)).copied());
    eframe::run_native(
        "Open Power Designer",
        options,
        Box::new(move |cc| {
            // Table stripes: egui's default is "visible, but barely so"; the maintainer asked for readable rows.
            cc.egui_ctx.set_theme(load_theme());
            cc.egui_ctx.style_mut_of(egui::Theme::Light, |s| s.visuals.faint_bg_color = egui::Color32::from_rgb(226, 233, 243));
            cc.egui_ctx.style_mut_of(egui::Theme::Dark, |s| s.visuals.faint_bg_color = egui::Color32::from_rgb(40, 47, 58));
            // The component library (SQLite, next to the projects); without it the app runs on the CSV data.
            let (db, db_note) = match components::open(data.as_deref()) {
                Ok((db, note)) => (Some(db), note),
                Err(e) => (None, format!("Component library not opened: {e}")),
            };
            let mut app = App::with_db(data, db);
            app.file_msg = db_note;
            // `--open <file>`: start with a saved project (its tab, unless `--tab` is given too).
            if let Some(path) = std::env::args().skip_while(|a| a != "--open").nth(1) {
                app.open(PathBuf::from(path));
            }
            if let Some(tab) = start {
                app.tab = tab;
            }
            // `--library`: open the component library window (screenshots and checks).
            app.library.open = std::env::args().any(|a| a == "--library");
            Ok(Box::new(app))
        }),
    )
}

/// An extra core / material folder (seed format): `--data <dir>` or the `OPD_DATA` variable.
fn data_dir() -> Option<PathBuf> {
    let arg = std::env::args().skip_while(|a| a != "--data").nth(1).map(PathBuf::from);
    arg.or_else(|| std::env::var_os("OPD_DATA").map(PathBuf::from))
}

/// The workflow tabs, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Requirements,
    PowerStage,
    Magnetics,
    Switching,
    Capacitors,
    Losses,
    Control,
    Emi,
    Report,
}

impl Tab {
    const ALL: [Tab; 9] = [
        Tab::Requirements, Tab::PowerStage, Tab::Magnetics, Tab::Switching, Tab::Capacitors,
        Tab::Losses, Tab::Control, Tab::Emi, Tab::Report,
    ];

    fn title(self) -> &'static str {
        match self {
            Tab::Requirements => "Requirements",
            Tab::PowerStage => "Power stage",
            Tab::Magnetics => "Magnetics",
            Tab::Switching => "Switching",
            Tab::Capacitors => "Capacitors",
            Tab::Losses => "Losses & thermal",
            Tab::Control => "Control",
            Tab::Emi => "EMI / filter",
            Tab::Report => "Report",
        }
    }
}

/// Status mark of a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Done,
    Problems,
    NotStarted,
}

impl Status {
    fn mark(self) -> (&'static str, egui::Color32) {
        match self {
            Status::Done => ("✔", egui::Color32::from_rgb(0, 140, 60)),
            Status::Problems => ("⚠", egui::Color32::from_rgb(200, 120, 0)),
            Status::NotStarted => ("○", egui::Color32::GRAY),
        }
    }
}

/// The design sweep on tab 6.
struct SweepState {
    param: opd_core::sweep::Param,
    points: Vec<opd_core::sweep::Point>,
    made_for: Option<Spec>,
}

impl Default for SweepState {
    fn default() -> Self {
        SweepState { param: opd_core::sweep::Param::Fsw, points: Vec::new(), made_for: None }
    }
}

/// The magnetics tab: the library, the user's build and whether it follows the suggestions.
struct Magnetics {
    lib: Library,
    family: String,
    build: Build,
    /// Turns, gap and wires track the suggestions; editing one of them switches this off.
    follow: bool,
    /// Guard for following: the suggestions see the fed-back losses, which depend on the build.
    settle: mag::Settle,
    /// The B peak limit follows `mag::bpk_limit` (the lower of saturation and core loss); typing one switches it off.
    bpk_auto: bool,
    /// Core-loss budget for that limit, as a share of the secondary power.
    core_of_power: f64,
    /// Result of the last "Smallest core that fits" search (not saved).
    core_note: String,
    /// Headroom the "Smallest core that fits" search keeps (%); not saved.
    margin_pct: f64,
    /// Search every family, not just the current one; not saved.
    all_families: bool,
    /// Most parallel primary strands the search may use (1 = it does not add strands); not saved.
    max_strands: u32,
    /// The search may also try litz bundles for the primary; not saved.
    litz: bool,
}

/// The GUI state: the active tab, the requirements, the user's design and the operating point.
struct App {
    tab: Tab,
    /// The topology being designed (tab 1); the flyback is the only one with every tab built so far.
    topology: Topology,
    /// The non-isolated stage's inductance (tab 2 for the buck / boost family).
    ni: stage_ni_tab::NiDesign,
    sepic: stage_sepic_tab::SepicDesign,
    /// The SEPIC's inductors (tab 3): L1 and L2, or the one coupled inductor; made when first needed.
    sepic_ind: Vec<inductor_tab::Inductor>,
    /// The SEPIC's FET and diode (tab 4).
    sepic_sw: ni_switching_tab::NiSwitching,
    /// The SEPIC's capacitor banks (tab 5); `None` until the tab is first opened (then the starting banks follow tab 2's C1).
    sepic_caps: Option<opd_core::sepic_capacitors::Build>,
    /// The SEPIC's control loop (tab 7).
    sepic_ctl: ni_control_tab::NiControl,
    /// The SEPIC's input filter and emissions (tab 8).
    sepic_emi: ni_emi_tab::NiEmi,
    /// The SEPIC's solved fed-back losses (tab 6) and the inputs still settling.
    sepic_extra: Option<sepic_losses_tab::SepicFeedback>,
    sepic_feed_wait: Option<(sepic_losses_tab::SepicFeedKey, std::time::Instant)>,
    /// The forward stage's turns ratio, magnetising and output inductance, reset ratio (tab 2 for the forward family).
    fwd: stage_fwd_tab::FwdDesign,
    /// The bridge stage's secondary, turns ratio, inductances and extras (tab 2 for the bridge family).
    bridge: stage_bridge_tab::BridgeDesign,
    /// The LLC stage's transformer and tank (tab 2 for the LLC family).
    llc: stage_llc_tab::LlcDesign,
    /// The LLC family's transformer and resonant inductor (tab 3).
    llc_xf: Option<xfmr_llc_tab::LlcXfmr>,
    /// The LLC family's switches and rectifiers (tab 4).
    llc_sw: llc_switching_tab::LlcSwitching,
    /// The LLC family's capacitor banks (tab 5); `None` until the tab is first opened.
    llc_caps: Option<opd_core::llc_capacitors::Build>,
    /// The LLC family's fed-back losses (tab 6) and the inputs they are waiting to be re-solved for.
    llc_extra: Option<llc_losses_tab::LlcFeedback>,
    llc_feed_wait: Option<(llc_losses_tab::LlcFeedKey, std::time::Instant)>,
    /// The LLC family's control loop (tab 7).
    llc_ctl: llc_control_tab::LlcControl,
    /// The LLC family's input filter and emissions (tab 8).
    llc_emi: ni_emi_tab::NiEmi,
    /// The boost PFC's requirements and inductance (tabs 1 and 2 for the PFC family).
    pfc: stage_pfc_tab::PfcDesign,
    /// Cached lists and checks of the PFC's powder-core and part choices (not saved).
    pfc_cache: pfc_swing_tabs::Cache,
    /// The forward transformer (tab 3 for the forward family; the output inductor below it is `ind` / `ind_part` /
    /// `ind_powder`, as the buck family's).
    fwd_xf: Option<xfmr_fwd_tab::FwdXfmr>,
    /// The bridge family's transformer (tab 3).
    bridge_xf: Option<xfmr_bridge_tab::BridgeXfmr>,
    /// The bridge family's switches and rectifiers (tab 4).
    bridge_sw: bridge_switching_tab::BridgeSwitching,
    /// The bridge family's capacitor banks (tab 5); `None` until the tab is first opened.
    bridge_caps: Option<opd_core::bridge_capacitors::Build>,
    /// The bridge family's fed-back losses (tab 6) and the inputs they are waiting to be re-solved for.
    bridge_extra: Option<bridge_losses_tab::BridgeFeedback>,
    /// The bridge family's control loop (tab 7).
    bridge_ctl: bridge_control_tab::BridgeControl,
    /// The bridge family's input filter and emissions (tab 8).
    bridge_emi: ni_emi_tab::NiEmi,
    bridge_feed_wait: Option<(bridge_losses_tab::BridgeFeedKey, std::time::Instant)>,
    /// The forward family's switches, reset part and output rectifiers (tab 4).
    fwd_sw: fwd_switching_tab::FwdSwitching,
    /// The forward family's input, output and clamp capacitor banks (tab 5; None = the starting banks).
    fwd_caps: Option<opd_core::fwd_capacitors::Build>,
    /// The forward family's fed-back losses (tab 6) and the key waiting to settle before they are solved again.
    fwd_extra: Option<fwd_losses_tab::FwdFeedback>,
    fwd_feed_wait: Option<(fwd_losses_tab::FwdFeedKey, std::time::Instant)>,
    /// Thermal paths of the freewheeling rectifier and the reset part (tab 6).
    fwd_paths: opd_core::fwd_budget::Paths,
    /// The forward family's control loop (tab 7).
    fwd_ctl: fwd_control_tab::FwdControl,
    /// The forward family's input filter (tab 8).
    fwd_emi: ni_emi_tab::NiEmi,
    /// The non-isolated stage's inductor (tab 3); `None` without a core library.
    ind: Option<inductor_tab::Inductor>,
    /// Tab 3's choice of an off-the-shelf inductor instead.
    ind_part: inductor_part_tab::PartChoice,
    /// Tab 3's powder-core design instead.
    ind_powder: inductor_powder_tab::PowderChoice,
    /// Tab 4 for the non-isolated stages: main FET, drive and rectifier.
    ni_sw: ni_switching_tab::NiSwitching,
    pfc_sw: pfc_switching_tab::PfcSwitching,
    pfc_caps: Option<opd_core::pfc_capacitors::Build>,
    pfc_ctl: pfc_control_tab::PfcControl,
    pfc_emi: pfc_emi_tab::PfcEmi,
    /// Tab 5 for the non-isolated stages; `None` until first opened (then the starting banks for the stage).
    ni_caps: Option<opd_core::ni_capacitors::Build>,
    /// Tab 6 for the non-isolated stages: the solved fed-back losses, and inputs waiting to settle.
    ni_extra: Option<ni_losses_tab::NiFeedback>,
    /// Tab 7 for the non-isolated stages.
    ni_ctl: ni_control_tab::NiControl,
    /// Tab 8 for the non-isolated stages.
    ni_emi: ni_emi_tab::NiEmi,
    ni_feed_wait: Option<(ni_losses_tab::NiFeedKey, std::time::Instant)>,
    /// Cached results of the buck family's tabs (`memo.rs`).
    memo: memo::Memo,
    spec: Spec,
    /// The target design (power stage tab); starts as the suggestion.
    design: Design,
    /// Operating point sliders: input voltage (V) and load (fraction).
    vin: f64,
    load: f64,
    /// `Err`: why there is no core / material library.
    mag: Result<Magnetics, String>,
    /// Main FET, gate drive and clamp (tab 4).
    sw: switching_tab::Switching,
    /// Output rectifiers, one per output (tab 4).
    rects: Vec<opd_core::rectifier::Rectifier>,
    /// Input and output capacitor banks (tab 5).
    caps: opd_core::capacitors::Build,
    /// Semiconductor thermal paths and limits (tab 6).
    thermal: opd_core::budget::Thermal,
    /// Control loop (tab 7).
    ctl: control_tab::Control,
    /// Input filter (tab 8).
    emi: emi_tab::Emi,
    /// Report (tab 9).
    report: report::Report,
    /// Feed the losses back into the currents (tab 6), and the solved losses with the inputs they belong to.
    feedback: bool,
    extra: Option<losses_tab::Feedback>,
    /// Tab 6 design sweep (switching frequency or max duty) and the requirements it was made for.
    sweep: SweepState,
    /// Inputs changed and not yet still for `losses_tab::FEED_SETTLE`: the new key and when it first appeared.
    feed_wait: Option<(losses_tab::FeedKey, std::time::Instant)>,
    /// Project name (file and report).
    name: String,
    /// Project file path (last opened or saved) and the result of the last save / open.
    file_path: String,
    file_msg: String,
    /// The project has a file of its own (opened or saved this session): auto-save writes there, otherwise
    /// to `project::autosave_path()`, so starting the app never overwrites an existing project.
    file_bound: bool,
    /// The project as last opened, saved or auto-saved to its own file: auto-save leaves the file alone until
    /// the design differs from this (viewing a project must not rewrite it).
    baseline: Option<project::Project>,
    /// The project-wide derating level (tab 1; `None`: the boxes keep the values set on each tab) and which parts already carry it.
    derating: Option<f64>,
    derating_seen: u32,
    derating_rects: usize,
    /// The component library (`None` in tests, or when the file cannot be opened) and its window.
    db: Option<components::Shared>,
    library: library_ui::LibraryUi,
    /// The CSV data folder the app started with, kept so File > New project can build a fresh design.
    data_dir: Option<PathBuf>,
}

impl Magnetics {
    fn new(lib: Library, n_outputs: usize) -> Option<Self> {
        let usable = |c: &&mag::Core| !lib.materials_for(c).is_empty();
        let core = lib.cores.iter().filter(usable).find(|c| c.size == "ETD44/22/15").or(lib.cores.iter().find(usable))?.clone();
        let materials = lib.materials_for(&core);
        let material = (*materials.iter().find(|m| m.name == "3C90").or(materials.first())?).clone();
        let wire = Wire::new(1, 0.5e-3, 1);
        let (ambient, rise_max) = (40.0, 40.0);
        let build = Build {
            bpk_max: mag::default_bpk_max(&material, ambient, rise_max),
            core,
            material,
            ambient,
            rise_max,
            creepage: 0.0,
            insulation: 0.1e-3,
            gap: 0.0,
            min_gap: mag::DEFAULT_MIN_GAP,
            primary: wire,
            secondaries: vec![wire; n_outputs],
            // Split by default (maintainer's choice 2026-10-22): a third of the leakage on the default design.
            split: true,
        };
        Some(Self { family: build.core.family.clone(), lib, build, follow: true, settle: Default::default(), bpk_auto: true, core_of_power: mag::CORE_LOSS_OF_POWER, core_note: String::new(), margin_pct: 0.0, all_families: false, max_strands: 1, litz: false })
    }

    /// Keep one secondary per output and, when following, apply the suggestions (made with `spec`'s fed-back
    /// losses, through the guard against a cycle).
    fn sync(&mut self, spec: &Spec, target: &Design) {
        let b = &mut self.build;
        b.secondaries.resize(spec.outputs.len(), Wire::new(1, 0.5e-3, 1));
        if self.bpk_auto && !spec.outputs.is_empty() && spec.vin_min > 0.0 && spec.fsw > 0.0 {
            b.bpk_max = mag::bpk_limit(spec, target, b, self.core_of_power).value();
        }
        if self.follow && !spec.outputs.is_empty() && spec.vin_min > 0.0 && spec.fsw > 0.0 {
            let g = self.settle.pick(spec, target, b, mag::suggest(spec, target, b));
            g.apply(b);
        }
    }

    /// The smallest size of the current family that passes every check (material kept when the size offers it),
    /// applied with its suggestions; the outcome goes to `core_note`.
    fn smallest_core(&mut self, spec: &Spec, target: &Design) {
        let cands = inductor_tab::search_candidates(&self.lib, &self.family, self.all_families);
        let label = inductor_tab::search_label(&self.family, self.all_families).to_string();
        match mag::smallest_core(spec, target, &self.build, &cands, self.core_of_power, self.bpk_auto, self.margin_pct / 100.0, self.max_strands, self.litz) {
            Some(f) => {
                self.core_note = inductor_tab::core_note(Some(&f), cands.len(), &label);
                self.family = f.core.family.clone();
                self.build.core = f.core;
                self.build.material = f.material;
                self.build.primary.strands = f.strands;
                if self.build.primary.insulation != f.insulation {
                    self.build.primary.insulation = f.insulation;
                    self.build.primary.coat = f.insulation.default_coat();
                }
                self.follow = true;
                self.sync(spec, target);
            }
            None => self.core_note = inductor_tab::core_note(None, cands.len(), &label),
        }
    }
}

impl App {
    /// Without a component library (tests): cores and materials from the CSV data only.
    #[cfg(test)]
    fn new(data: Option<PathBuf>) -> Self {
        Self::with_db(data, None)
    }

    /// Cores and materials from the component library when it has any, else from the CSV data in `data`.
    fn with_db(data: Option<PathBuf>, db: Option<components::Shared>) -> Self {
        let spec = starting::spec(Topology::Flyback);
        let data_dir = data.clone();
        let design = suggest(&spec);
        let from_db = db.as_ref().and_then(|d| d.borrow().library().ok()).filter(|l| !l.cores.is_empty());
        let mag = match (from_db, data) {
            (Some(lib), _) => Magnetics::new(lib, spec.outputs.len()).ok_or("The component library has no core with a usable material".to_string()),
            (None, None) => Err("No core / material data found. Start with --data <dir> (core / material CSV files) or set OPD_DATA.".into()),
            (None, Some(dir)) => load_data(&dir).and_then(|lib| {
                Magnetics::new(lib, spec.outputs.len()).ok_or(format!("{}: no core with a usable material", dir.display()))
            }),
        };
        let sw = switching_tab::Switching::new(design.lp, db.clone());
        let caps = opd_core::capacitors::Build::new(spec.outputs.len());
        let rects = spec.outputs.iter().map(opd_core::rectifier::Rectifier::new).collect();
        let file_path = project::default_path().display().to_string();
        let ctl = control_tab::Control::new(spec.outputs[spec.main].vout);
        let ind = mag.as_ref().ok().map(inductor_tab::Inductor::new);
        let fwd_xf = mag.as_ref().ok().map(xfmr_fwd_tab::FwdXfmr::new);
        let bridge_xf = mag.as_ref().ok().map(xfmr_bridge_tab::BridgeXfmr::new);
        let llc_xf = mag.as_ref().ok().map(xfmr_llc_tab::LlcXfmr::new);
        Self { tab: Tab::Requirements, topology: Topology::Flyback, ni: Default::default(), sepic: Default::default(), sepic_ind: Vec::new(), sepic_sw: Default::default(), sepic_caps: None, sepic_ctl: Default::default(), sepic_emi: Default::default(), sepic_extra: None, sepic_feed_wait: None, fwd: Default::default(), bridge: Default::default(), llc: Default::default(), llc_xf, llc_sw: Default::default(), llc_caps: None, llc_extra: None, llc_feed_wait: None, llc_ctl: Default::default(), llc_emi: Default::default(), bridge_xf, bridge_sw: Default::default(), bridge_caps: None, bridge_extra: None, bridge_feed_wait: None, bridge_ctl: Default::default(), bridge_emi: Default::default(), pfc: Default::default(), pfc_cache: Default::default(), pfc_sw: Default::default(), pfc_caps: None, pfc_ctl: Default::default(), pfc_emi: Default::default(), fwd_xf, fwd_sw: Default::default(), fwd_caps: None, fwd_extra: None, fwd_feed_wait: None, fwd_paths: Default::default(), fwd_ctl: Default::default(), fwd_emi: Default::default(), ind, ind_part: Default::default(), ind_powder: Default::default(), ni_sw: Default::default(), ni_caps: None, ni_extra: None, ni_ctl: Default::default(), ni_emi: Default::default(), ni_feed_wait: None, memo: Default::default(), vin: spec.vin_min, load: 1.0, spec, design, mag, sw, rects, caps, thermal: Default::default(), ctl, emi: Default::default(), report: Default::default(), feedback: true, extra: None, sweep: SweepState::default(), feed_wait: None, name: String::new(), file_path, file_msg: String::new(), file_bound: false, baseline: None, derating: None, derating_seen: 0, derating_rects: 0, db, library: Default::default(), data_dir }
    }

    /// The as-built power stage (the output voltages the integer turns give, and Lp from the gap), when
    /// the magnetics exist and match the outputs; without the fed-back losses (what they are solved on).
    fn as_built_ideal(&self) -> Option<(Spec, Design)> {
        let m = self.mag.as_ref().ok()?;
        let ok = self.requirements_ok() && m.build.secondaries.len() == self.spec.outputs.len();
        ok.then(|| m.build.as_built(&self.spec))
    }

    /// The as-built power stage with the fed-back losses (when that is on).
    fn as_built(&self) -> Option<(Spec, Design)> {
        self.as_built_ideal().map(|(s, d)| (self.fed(s), d))
    }

    /// `s` with the fed-back losses attached (when that is on and solved), so every operating point carries them.
    fn fed(&self, mut s: Spec) -> Spec {
        s.extra = self.extra.as_ref().filter(|_| self.feedback).map(|f| f.table.clone());
        s
    }

    fn mag_problems(&self) -> Vec<mag::Problem> {
        match &self.mag {
            Ok(m) if self.requirements_ok() => mag::check(&self.fed(self.spec.clone()), &self.design, &m.build),
            _ => Vec::new(),
        }
    }
}

/// A gain in dB; a dash when there is none to show (a stage that cannot reach its output has a gain of 0).
pub(crate) fn db_text(gain: f64) -> String {
    let db = 20.0 * gain.log10();
    if db.is_finite() { format!("{db:.1} dB") } else { "–".into() }
}

/// Engineering notation with an SI prefix: 0.0123 A → "12.3 mA".
/// The colour theme the maintainer picked (View > Theme), kept in `settings.txt` next to the projects. Light by default.
fn settings_file() -> PathBuf {
    paths::root().join("settings.txt")
}

fn load_theme() -> egui::ThemePreference {
    let text = std::fs::read_to_string(settings_file()).unwrap_or_default();
    match text.lines().find_map(|l| l.strip_prefix("theme=")).map(str::trim) {
        Some("dark") => egui::ThemePreference::Dark,
        Some("system") => egui::ThemePreference::System,
        _ => egui::ThemePreference::Light,
    }
}

fn save_theme(pref: egui::ThemePreference) {
    let name = match pref {
        egui::ThemePreference::Light => "light",
        egui::ThemePreference::Dark => "dark",
        egui::ThemePreference::System => "system",
    };
    let file = settings_file();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, format!("theme={name}\n"));
}

/// Green for the "no problems" lines: a dark green is unreadable on the dark theme, so it follows the theme.
fn ok_green(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode { egui::Color32::from_rgb(110, 200, 120) } else { egui::Color32::DARK_GREEN }
}

/// The capacitance of a bank part for the BOM: the part to buy (the value typed on tab 5), with the working value
/// after the DC-bias derating in brackets when it differs (`nominal`: the bank as typed, `p`: the derated model).
pub(crate) fn bom_cap_value(nominal: &[opd_core::capacitors::CapPart], i: usize, p: &opd_core::capacitors::CapPart) -> String {
    let c = nominal.get(i).map_or(p.c, |n| n.c);
    if (c - p.c).abs() > 0.005 * c {
        format!("{} ({} at DC bias)", eng(c, "F"), eng(p.c, "F"))
    } else {
        eng(c, "F")
    }
}

fn eng(x: f64, unit: &str) -> String {
    if !x.is_finite() {
        return "–".into();
    }
    if x == 0.0 {
        return format!("{x:.3} {unit}");
    }
    let prefixes = [(1e9, "G"), (1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "µ"), (1e-9, "n")];
    let (scale, p) = prefixes.iter().find(|(s, _)| x.abs() >= *s * 0.9995).copied().unwrap_or((1e-12, "p"));
    let v = x / scale;
    let digits = if v.abs() >= 100.0 { 1 } else if v.abs() >= 10.0 { 2 } else { 3 };
    format!("{v:.digits$} {p}{unit}")
}

/// A number box you click and type into. Dragging is switched off (speed 0): the drag boxes were fiddly
/// (maintainer 2026-11-01). Use this instead of `egui::DragValue::new` so every field behaves the same.
pub(crate) fn typed<'a, Num: egui::emath::Numeric>(value: &'a mut Num) -> Typed<'a> {
    // Without a drag speed egui shows every decimal: show up to 4, trimmed, at least one for a real number.
    let integral = Num::INTEGRAL;
    Typed(egui::DragValue::new(value).speed(0.0).custom_formatter(move |x, _| {
        if integral {
            return format!("{x:.0}");
        }
        let s = format!("{x:.4}");
        let t = s.trim_end_matches('0');
        if t.ends_with('.') { format!("{t}0") } else { t.to_string() }
    }))
}

/// The number box made by [`typed`]: a `DragValue` with dragging off that also shows the text cursor,
/// not egui's resize arrows (maintainer 2026-11-08: the arrows suggested a drag feature that is gone).
pub(crate) struct Typed<'a>(egui::DragValue<'a>);

impl<'a> Typed<'a> {
    pub(crate) fn range<Num: egui::emath::Numeric>(self, range: std::ops::RangeInclusive<Num>) -> Self {
        Typed(self.0.range(range))
    }
    pub(crate) fn suffix(self, suffix: impl egui::IntoAtoms<'a>) -> Self {
        Typed(self.0.suffix(suffix))
    }
    pub(crate) fn prefix(self, prefix: impl egui::IntoAtoms<'a>) -> Self {
        Typed(self.0.prefix(prefix))
    }
    pub(crate) fn fixed_decimals(self, n: usize) -> Self {
        Typed(self.0.fixed_decimals(n))
    }
    pub(crate) fn max_decimals(self, n: usize) -> Self {
        Typed(self.0.max_decimals(n))
    }
    pub(crate) fn custom_formatter(self, f: impl 'a + Fn(f64, std::ops::RangeInclusive<usize>) -> String) -> Self {
        Typed(self.0.custom_formatter(f))
    }
    pub(crate) fn custom_parser(self, f: impl 'a + Fn(&str) -> Option<f64>) -> Self {
        Typed(self.0.custom_parser(f))
    }
}

impl egui::Widget for Typed<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let r = ui.add(self.0);
        if r.hovered() && !r.dragged() {
            // Set after the DragValue's own icon, so this one wins.
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        r
    }
}

/// A labelled number box in display units (value × scale shown, stored in SI).
fn number(ui: &mut egui::Ui, label: &str, value: &mut f64, scale: f64, suffix: &str) -> bool {
    number_hint(ui, label, value, scale, suffix, "")
}

/// [`number`] with a hover hint on the label and the box (none when `hint` is empty).
fn number_hint(ui: &mut egui::Ui, label: &str, value: &mut f64, scale: f64, suffix: &str, hint: &str) -> bool {
    let hint = if hint.is_empty() { help::field(label).unwrap_or("") } else { hint };
    ui.label(label).help(hint);
    let mut shown = *value * scale;
    let r = ui.add(crate::typed(&mut shown).suffix(format!(" {suffix}")).range(0.0..=f64::MAX)).help(hint);
    let changed = r.changed();
    if changed {
        *value = shown / scale;
    }
    ui.end_row();
    changed
}

/// Output current box: mA below 1 A, A from 1 A up. A typed unit wins ("10 mA", "10m", "0.02 A"); a bare
/// number is in the unit shown.
fn current_box(ui: &mut egui::Ui, amps: &mut f64) -> egui::Response {
    let (scale, unit) = if *amps < 1.0 { (1e3, "mA") } else { (1.0, "A") };
    let mut shown = *amps * scale;
    let r = ui
        .add(crate::typed(&mut shown).suffix(format!(" {unit}")).range(0.0..=f64::MAX).custom_parser(move |t| parse_current(t, scale)))
        .help("Load current. Type a unit to switch: \"20 mA\", \"20m\" or \"0.02 A\"; a bare number is in the unit shown.");
    if r.changed() {
        *amps = shown / scale;
    }
    r
}

/// Typed current in the units of a box showing `scale` × amps: "20 mA" / "20m" / "0.02 A" / bare number.
fn parse_current(text: &str, scale: f64) -> Option<f64> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase().replace(',', ".");
    let (t, amps_given) = match t.strip_suffix('a') {
        Some(rest) => (rest, true),
        None => (t.as_str(), false),
    };
    let (num, to_shown) = match t.strip_suffix('m') {
        Some(n) => (n, scale * 1e-3),
        None if amps_given => (t, scale),
        None => (t, 1.0),
    };
    num.parse::<f64>().ok().map(|v| v * to_shown)
}

#[cfg(test)]
mod tests {
    use super::parse_current;

    /// File > New project (GEN-01): back to the defaults whatever the topology, name and file were.
    #[test]
    fn new_project_resets_everything() {
        use crate::{App, Tab};
        let mut app = App::new(None);
        app.topology = opd_core::topology::Topology::Buck;
        app.name = "mine".into();
        app.file_bound = true;
        app.tab = Tab::Losses;
        app.spec.vin_min = 12.0;
        app.reset_to_defaults();
        assert_eq!(app.topology, opd_core::topology::Topology::Flyback);
        assert!(app.name.is_empty() && !app.file_bound && app.baseline.is_none());
        assert_eq!(app.tab, Tab::Requirements);
        assert_eq!(app.spec.vin_min, 85.0);
    }

    #[test]
    fn typed_currents() {
        // Box in mA (scale 1000).
        assert_eq!(parse_current("10", 1e3), Some(10.0));
        assert_eq!(parse_current("10 mA", 1e3), Some(10.0));
        assert_eq!(parse_current("10m", 1e3), Some(10.0));
        assert_eq!(parse_current("0.02 A", 1e3), Some(20.0));
        assert_eq!(parse_current("0,02A", 1e3), Some(20.0));
        // Box in A (scale 1).
        assert_eq!(parse_current("2", 1.0), Some(2.0));
        assert_eq!(parse_current("20 mA", 1.0), Some(0.02));
        assert_eq!(parse_current("mA", 1.0), None);
    }
}

fn problem_text(p: &Problem) -> String {
    match p {
        Problem::InputRange => "Input range: need 0 < Vin min ≤ Vin max and f > 0".into(),
        Problem::NoOutputs => "Add at least one output".into(),
        Problem::MainOutputMissing => "Select the main (regulated) output".into(),
        Problem::DutyAboveMax { duty } => format!("Duty {:.1} % exceeds the maximum duty cycle", duty * 100.0),
        Problem::InductanceOutsideSuggestion { ratio } => format!("Lp is {ratio:.2}× the suggestion (allowed 0.5 to 1.5×)"),
        Problem::ReflectedVoltageOutsideSuggestion { ratio } => {
            format!("Reflected voltage is {ratio:.2}× the suggestion (allowed 0.5 to 1.0×)")
        }
        Problem::NegativeOffTime => "Negative off-time: the design does not fit the period".into(),
        Problem::OnTimeLongerThanPeriod => "On-time longer than the switching period".into(),
    }
}

fn mag_problem_text(p: &mag::Problem, spec: &Spec) -> String {
    let winding = |k: usize| if k == 0 { "primary".to_string() } else { spec.outputs.get(k - 1).map_or("?".into(), |o| o.name.clone()) };
    match p {
        mag::Problem::NoLossFit => "The material has no loss data".into(),
        mag::Problem::FrequencyOutsideFit => "The switching frequency is outside the material's loss-fit range".into(),
        mag::Problem::SecondariesMismatch => "Secondaries do not match the outputs".into(),
        mag::Problem::InductanceOffTarget { l, target } => format!("As built the inductance is {} but {} is needed", eng(*l, "H"), eng(*target, "H")),
        mag::Problem::LpNotReachable { lp_max } => {
            format!("Target Lp not reachable: {} even without a gap (use fewer turns or another core)", eng(*lp_max, "H"))
        }
        mag::Problem::GapTooSmall { gap, min } => format!(
            "Gap {:.3} mm below the {:.3} mm minimum: Lp depends on the grinding tolerance (more primary turns, or a smaller core)",
            gap * 1e3,
            min * 1e3
        ),
        mag::Problem::WireTooWide { winding: k } => format!("Wire of the {} wider than the winding breadth", winding(*k)),
        mag::Problem::WindowOverfull { height, hw } => {
            format!("Window overfull: build {:.2} mm, {:.2} mm available", height * 1e3, hw * 1e3)
        }
        mag::Problem::Saturation { vin, b_pk, bsat } => {
            format!("Saturation at Vin {vin} V: B peak {:.0} mT > Bsat {:.0} mT", b_pk * 1e3, bsat * 1e3)
        }
        mag::Problem::AboveBLimit { vin, b_pk, limit } => format!(
            "B peak {:.0} mT above the limit {:.0} mT at Vin {vin} V (the suggested turns use the ideal current): add primary turns or raise the limit",
            b_pk * 1e3,
            limit * 1e3
        ),
        mag::Problem::TooHot { vin, rise } => format!("Too hot at Vin {vin} V: rise {rise:.0} K"),
        mag::Problem::NoThermalEquilibrium { vin } => format!("No thermal equilibrium at Vin {vin} V (runaway)"),
        mag::Problem::OutputVoltage { output, vout, error_pct } => format!(
            "{}: {vout:.2} V from the integer turns ({error_pct:+.1} %)",
            spec.outputs.get(*output).map_or("?", |o| o.name.as_str())
        ),
    }
}

/// One colour per winding (primary first), shared by the plots and the winding drawing.
const WINDING_COLOURS: [egui::Color32; 6] = [
    egui::Color32::from_rgb(52, 120, 200),
    egui::Color32::from_rgb(220, 120, 40),
    egui::Color32::from_rgb(60, 160, 80),
    egui::Color32::from_rgb(160, 80, 180),
    egui::Color32::from_rgb(190, 60, 70),
    egui::Color32::from_rgb(40, 160, 170),
];

fn winding_colour(k: usize) -> egui::Color32 {
    WINDING_COLOURS[k % WINDING_COLOURS.len()]
}

/// A trace with the time axis in µs and the values scaled. Banding off: it turns the vertical steps into
/// filled areas.
fn plot_line(name: &str, tr: &Trace, scale: f64, colour: egui::Color32) -> Line<'static> {
    Line::new(name, tr.iter().map(|p| [p[0] * 1e6, p[1] * scale]).collect::<Vec<_>>()).color(colour).width(1.5).allow_band(false)
}

/// A plot that does not steal the scroll wheel from the page; double-click resets the view. Plots with the
/// same `link` pan and zoom together along x.
fn plot_frame(id: &str, link: egui::Id, height: f32, x_label: &str, y_label: &str) -> Plot<'static> {
    plot_frame_auto(id, link, height, x_label, y_label).include_y(0.0)
}

/// As [`plot_frame`] but the y range follows the data (no zero line forced in), e.g. for efficiency.
fn plot_frame_auto(id: &str, link: egui::Id, height: f32, x_label: &str, y_label: &str) -> Plot<'static> {
    Plot::new(id)
        .height(height)
        .legend(Legend::default())
        .link_axis(link, [true, false])
        .link_cursor(link, [true, false])
        .allow_scroll(false)
        .x_axis_label(x_label.to_string())
        .y_axis_label(y_label.to_string())
        .y_axis_min_width(48.0)
        .x_grid_spacer(uniform_grid_spacer(steps_125))
        .y_grid_spacer(uniform_grid_spacer(steps_125))
        // As many decimals as the labelled step needs (0.5 W steps showed as "2, 2, 1, 0, 0").
        .x_axis_formatter(|mark, _| step_label(mark.value, mark.step_size))
        .y_axis_formatter(|mark, _| step_label(mark.value, mark.step_size))
}

/// About five labelled 1-2-5 steps over the axis: the default decade steps leave a 0-8 A axis with one label.
fn steps_125(g: egui_plot::GridInput) -> [f64; 3] {
    let target = (g.bounds.1 - g.bounds.0).abs().max(1e-12) / 5.0;
    let p = 10f64.powf(target.log10().floor());
    let step = p * [1.0, 2.0, 5.0, 10.0].into_iter().find(|m| m * p >= target).unwrap_or(10.0);
    [step / 5.0, step, step * 5.0]
}

fn step_label(value: f64, step: f64) -> String {
    let decimals = (-step.log10().floor()).max(0.0) as usize;
    format!("{:.*}", decimals, value)
}

/// Transformer losses and temperature rise against Vin (at the slider's load) and against load (at the
/// slider's Vin), as built. The dotted vertical line marks the slider's operating point; points without a
/// thermal equilibrium (runaway) are left out.
fn loss_plots(ui: &mut egui::Ui, spec: &Spec, b: &Build, vin: f64, load: f64) {
    const N: usize = 41;
    let (sb, d) = b.as_built(spec);
    let at = |v: f64, l: f64| mag::evaluate(b, &sb, &operate(&sb, &d, v, l));
    let vins: Vec<f64> = (0..N).map(|i| spec.vin_min + (spec.vin_max - spec.vin_min) * i as f64 / (N - 1) as f64).collect();
    let loads: Vec<f64> = (0..N).map(|i| 0.05 + 0.95 * i as f64 / (N - 1) as f64).collect();
    let by_vin: Vec<(f64, mag::Result)> = vins.iter().map(|&v| (v, at(v, load))).collect();
    let by_load: Vec<(f64, mag::Result)> = loads.iter().map(|&l| (l * 100.0, at(vin, l))).collect();
    let names: Vec<String> = std::iter::once("Primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone())).collect();

    let curve = |pts: &[(f64, mag::Result)], f: &dyn Fn(&mag::Result) -> f64| -> Vec<[f64; 2]> {
        pts.iter().filter(|(_, r)| r.converged).map(|(x, r)| [*x, f(r)]).collect()
    };
    let text = ui.visuals().text_color();
    let losses = |p: &mut egui_plot::PlotUi, pts: &[(f64, mag::Result)], mark: f64| {
        p.line(Line::new("Total", curve(pts, &|r| r.p_total)).color(text).width(2.0).allow_band(false));
        p.line(Line::new("Core", curve(pts, &|r| r.p_core)).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()).allow_band(false));
        for (k, name) in names.iter().enumerate() {
            let line = Line::new(format!("{name} copper"), curve(pts, &|r| r.windings[k].loss));
            p.line(line.color(winding_colour(k)).width(1.5).allow_band(false));
        }
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let rises = |p: &mut egui_plot::PlotUi, pts: &[(f64, mag::Result)], mark: f64| {
        p.line(Line::new("Rise", curve(pts, &|r| r.rise(b.ambient))).color(egui::Color32::from_rgb(200, 90, 40)).width(2.0).allow_band(false));
        p.hline(HLine::new("Allowed rise", b.rise_max).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    // The load curves rise to the right, so their legend goes top left.
    let left_legend = || Legend::default().position(Corner::LeftTop);
    ui.strong(format!("Transformer losses and temperature rise (as built, ambient {:.0} °C)", b.ambient));
    ui.columns(2, |cols| {
        let (ui, link) = (&mut cols[0], egui::Id::unique("loss-vin"));
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("loss-vin", link, 170.0, "Vin (V)", "P (W)").show(ui, |p| losses(p, &by_vin, vin));
        plot_frame("rise-vin", link, 140.0, "Vin (V)", "ΔT (K)").show(ui, |p| rises(p, &by_vin, vin));
        let (ui, link) = (&mut cols[1], egui::Id::unique("loss-load"));
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("loss-load", link, 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, &by_load, load * 100.0));
        plot_frame("rise-load", link, 140.0, "Load (%)", "ΔT (K)").legend(left_legend()).show(ui, |p| rises(p, &by_load, load * 100.0));
    });
    if by_vin.iter().chain(&by_load).any(|(_, r)| !r.converged) {
        ui.colored_label(egui::Color32::RED, "Some points have no thermal equilibrium (runaway) and are left out of the curves.");
    }
}

/// Layers of a winding: "3", or "2 (2 halves)" for a split primary.
fn layers_text(total: u32, sections: u32) -> String {
    if sections > 1 { format!("{total} ({sections} halves)") } else { total.to_string() }
}

/// Cross-section of one winding window, to scale: centre leg at the bottom, the layers stacked upwards,
/// insulation between windings, creepage margins at both ends of the coil former. The 7 % bulge allowance
/// is left out of the drawing (it is in the build height).
fn winding_section(ui: &mut egui::Ui, b: &Build, spec: &Spec, r: &mag::Result, names: &[String]) {
    let core = &b.core;
    let build: f64 = r.windings.iter().map(|w| w.height).sum::<f64>() + b.insulation * b.insulation_layers() as f64;
    let span = core.hw.max(build);
    let window_len = core.lleg.max(core.bcf);
    let (leg, yoke) = (14.0, 12.0);
    let width = ui.available_width().min(460.0);
    let s = (width - 2.0 * yoke) / window_len as f32;
    let height = (span as f32 * s + 2.0 * leg).min(320.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(width, height), egui::Sense::hover());
    let rect = resp.rect;
    let s = s.min((height - 2.0 * leg) / span as f32);
    let px = |m: f64| m as f32 * s;
    let v = ui.visuals();
    let y0 = rect.bottom() - leg;
    let window = egui::Rect::from_min_max(
        egui::pos2(rect.center().x - px(window_len) / 2.0, y0 - px(core.hw)),
        egui::pos2(rect.center().x + px(window_len) / 2.0, y0),
    );
    painter.rect_filled(window.expand2(egui::vec2(yoke, leg)), 2.0, egui::Color32::from_gray(110));
    painter.rect_filled(window, 0.0, v.extreme_bg_color);
    // Coil former breadth, with the creepage margins shaded.
    let former = egui::Rect::from_x_y_ranges(window.center().x - px(core.bcf) / 2.0..=window.center().x + px(core.bcf) / 2.0, y0 - px(span)..=y0);
    let margin = px(b.creepage / 2.0);
    let shade = v.faint_bg_color.gamma_multiply(2.0);
    painter.rect_filled(egui::Rect::from_x_y_ranges(former.left()..=former.left() + margin, former.y_range()), 0.0, shade);
    painter.rect_filled(egui::Rect::from_x_y_ranges(former.right() - margin..=former.right(), former.y_range()), 0.0, shade);
    let tape = egui::Color32::from_rgb(200, 180, 90);
    let mut y = y0;
    // Section by section in build order (a split primary is drawn as its two halves).
    for sec in b.sections(spec) {
        let k = sec.winding;
        let w = &r.windings[k];
        let d_out = w.wire.outer();
        let across = w.wire.side_by_side();
        if let Some(layers) = mag::layers_outer(sec.turns, across, d_out, b.breadth()) {
            let per_layer = ((b.breadth() / (d_out * across as f64)) * (1.0 + 1e-12)).floor().max(1.0) as u32;
            let (rad, left) = (px(d_out) / 2.0, former.left() + margin);
            let total = sec.turns * across;
            for i in 0..total {
                let (l, j) = (i / per_layer, i % per_layer);
                // Each layer centred on the breadth (a part-filled last layer sits in the middle).
                let in_layer = per_layer.min(total - l * per_layer);
                let offset = ((px(b.breadth()) - 2.0 * rad * in_layer as f32) / 2.0).max(0.0);
                let c = egui::pos2(left + offset + (2 * j + 1) as f32 * rad, y - (2 * l + 1) as f32 * rad);
                painter.circle_filled(c, rad.max(0.6), winding_colour(k));
            }
            y -= px(layers as f64 * d_out);
        }
        painter.rect_filled(egui::Rect::from_x_y_ranges(former.x_range(), y - px(b.insulation)..=y), 0.0, tape);
        y -= px(b.insulation);
    }
    if build > core.hw {
        painter.rect_stroke(window, 0.0, egui::Stroke::new(2.0, egui::Color32::RED), egui::StrokeKind::Inside);
    }
    resp.help("To scale. Centre leg at the bottom; yellow = insulation; shaded = creepage margins. The 7 % bulge allowance is not drawn.");
    ui.horizontal_wrapped(|ui| {
        for (k, (name, w)) in names.iter().zip(&r.windings).enumerate() {
            let layers = w.layers.map_or("does not fit".into(), |l| format!("{} layer(s)", layers_text(l, w.sections)));
            ui.colored_label(winding_colour(k), format!("■ {name}: {} × {:.2} mm, {layers}", w.wire.turns, w.wire.d * 1e3));
        }
    });
}

impl App {
    fn requirements(&mut self, ui: &mut egui::Ui) {
        if self.topology.family() == Family::Pfc {
            return self.pfc_requirements(ui);
        }
        ui.heading("Requirements");
        ui.strong("Input (DC bus)");
        egui::Grid::new("req_in").num_columns(2).striped(true).show(ui, |ui| {
            let s = &mut self.spec;
            let bus = "DC voltage at the converter input: after the bridge and bulk capacitor, or the PFC output.";
            number_hint(ui, "Vin min (DC)", &mut s.vin_min, 1.0, "V", &format!("{bus} Lowest value: low line, hold-up or PFC brown-out."));
            number_hint(ui, "Vin max (DC)", &mut s.vin_max, 1.0, "V", &format!("{bus} Highest value: high line peak or PFC overshoot."));
        });
        ui.add_space(6.0);
        ui.strong("Converter");
        egui::Grid::new("req_conv").num_columns(2).striped(true).show(ui, |ui| {
            let s = &mut self.spec;
            if self.topology.family() == Family::Llc {
                number_hint(ui, "Resonant frequency", &mut s.fsw, 1e-3, "kHz",
                    "Resonance of the series inductor and capacitor, the most efficient operating point (unity gain). The converter runs below it for low input voltages and heavy loads, above it for high input voltages and light loads; tab 2 sets the tank for it.");
                return;
            }
            number_hint(ui, "Switching frequency", &mut s.fsw, 1e-3, "kHz",
                "At the FET. Controllers with a 50 % duty limit (e.g. UCC2801/2805) switch at half their oscillator (clock) frequency.");
            match self.topology.family() {
                Family::NonIsolated => {
                    number_hint(ui, "Inductor ripple target", &mut s.ripple, 100.0, "%",
                        "Peak-to-peak inductor current ripple as a share of the average inductor current, at the input voltage where it is largest; sets the inductance.");
                    return;
                }
                Family::Forward => {
                    number_hint(ui, "Max duty cycle", &mut s.dmax, 100.0, "%",
                        "Duty at Vin min and full load; sets the suggested turns ratio. Keep it below the reset limit (about 50 % with a 1:1 reset winding or two switches) and the controller's limit.");
                    number_hint(ui, "Output inductor ripple target", &mut s.ripple, 100.0, "%",
                        "Peak-to-peak output inductor ripple as a share of the output current, at Vin max (where it is largest); sets the output inductance.");
                    return;
                }
                Family::Bridge => {
                    number_hint(ui, "Max duty cycle (per switch)", &mut s.dmax, 100.0, "%",
                        "Duty of one switch at Vin min and full load (t_on/T); sets the suggested turns ratio. At most 50 % less the dead time: the two switches' pulses alternate. Phase-shifted bridge: the duty of the primary's power interval, commutation through Lk included (twice this is the phase-shift duty of the half period).");
                    number_hint(ui, "Output inductor ripple target", &mut s.ripple, 100.0, "%",
                        "Peak-to-peak output inductor ripple as a share of the output current (a current doubler's inductors: of their own current), at Vin max; sets the output inductance.");
                    return;
                }
                Family::Sepic => {
                    number_hint(ui, "Inductor ripple target", &mut s.ripple, 100.0, "%",
                        "Peak-to-peak current ripple of each inductor, L1 as a share of the average input current and L2 of the output current, at Vin max (where a SEPIC's ripple is largest); sets the inductances.");
                    return;
                }
                Family::Flyback | Family::Pfc | Family::Llc => {}
            }
            number_hint(ui, "Max duty cycle", &mut s.dmax, 100.0, "%",
                "Duty at Vin min and full load; sets the reflected voltage V_R. Keep it below the controller's limit with headroom for load steps.");
            ui.label("Design mode").help("Conduction mode at Vin min, full load: DCM (current returns to 0 every cycle), boundary, or CCM.");
            egui::ComboBox::from_id_salt("mode")
                .selected_text(match s.mode { Mode::Ccm => "CCM", Mode::Boundary => "Boundary", Mode::Dcm => "DCM" })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.mode, Mode::Ccm, "CCM");
                    ui.selectable_value(&mut s.mode, Mode::Boundary, "Boundary");
                    ui.selectable_value(&mut s.mode, Mode::Dcm, "DCM");
                });
            ui.end_row();
            if s.mode == Mode::Ccm {
                number_hint(ui, "Ripple target", &mut s.ripple, 100.0, "%",
                    "Primary current ripple ΔI as a share of the average on-time current, at Vin max. Lower: larger Lp, deeper CCM.");
            } else {
                ui.label("Ripple target");
                ui.weak("not used: the current starts from 0 every cycle");
                ui.end_row();
            }
        });
        ui.small(match (self.topology.family(), self.spec.mode) {
            (Family::Sepic, _) => "Suggested: inductor ripple 20–40 % (a coupled inductor needs about half the inductance of two separate ones for the same ripple); C1 ripple 10 % of Vin min is set on tab 2.",
            (Family::NonIsolated, _) => "Suggested: inductor ripple 20–40 % (a smaller inductor and faster response with more ripple; output capacitor sized from it).",
            (Family::Llc, _) => "Suggested: a narrow input range (a regulated bus after a PFC stage: 360–420 V), resonance 100–250 kHz; the output is regulated by the frequency, so max duty and ripple do not apply.",
            (Family::Bridge, _) => "Suggested: max duty 40–45 % per switch (the pulses alternate, so at most 50 % less the dead time); output inductor ripple 20–40 %.",
            (Family::Forward, _) => "Suggested: max duty 40–45 % with a reset winding or two switches (the reset needs the rest of the period), 60–70 % with an active clamp; output inductor ripple 20–40 %.",
            (_, Mode::Ccm) => "Suggested: max duty 40–45 % (below a 50 % controller limit); ripple 50–85 % (the common K_RP 0.4–0.6 rule).",
            (_, _) => "Suggested: max duty 40–45 % at Vin min (below a 50 % controller limit, headroom for load steps).",
        });
        ui.separator();
        ui.heading("Outputs");
        let mut remove = None;
        let inverting = matches!(self.topology, Topology::InvertingBuckBoost | Topology::Cuk);
        egui::Grid::new("outputs").num_columns(6).striped(true).show(ui, |ui| {
            for h in ["Main", "Name", "Vout", "Iout", "Vf", ""] {
                ui.strong(h);
            }
            ui.end_row();
            for (k, o) in self.spec.outputs.iter_mut().enumerate() {
                ui.radio_value(&mut self.spec.main, k, "");
                ui.add_sized([150.0, ui.spacing().interact_size.y], egui::TextEdit::singleline(&mut o.name).char_limit(40));
                // A name that is still the automatic "<Vout> V" follows the voltage (walk-through 2026-11-10: "12 V" stayed
                // on a 5 V output); a name the user typed is left alone.
                // The inverting buck-boost's and the Ćuk's output is negative: a typed "-12" means 12 V of magnitude (the box used to clamp
                // it to 0 V and report "Vout must be above 0 V"). The sign goes in the parser, so the value is never
                // negative while the text is being edited.
                let before = o.vout;
                let vout_box = crate::typed(&mut o.vout).suffix(" V").range(0.0..=f64::MAX).custom_parser(move |t| {
                    let v = t.trim().trim_end_matches('V').trim().replace(',', ".").parse::<f64>().ok()?;
                    Some(if inverting { v.abs() } else { v })
                });
                if ui.add(vout_box).changed() && o.name == format!("{before} V") {
                    o.name = format!("{} V", o.vout);
                }
                current_box(ui, &mut o.iout);
                ui.add(crate::typed(&mut o.vf).suffix(" V").range(0.0..=5.0));
                if ui.small_button("✖").help("Remove this output").clicked() {
                    remove = Some(k);
                }
                ui.end_row();
            }
        });
        if let Some(k) = remove {
            self.spec.outputs.remove(k);
            if self.spec.main >= self.spec.outputs.len() {
                self.spec.main = 0;
            }
        }
        if ui.horizontal(|ui| ui.button("➕ Add output")).inner.clicked() {
            let n = self.spec.outputs.len() + 1;
            self.spec.outputs.push(Output { name: format!("out {n}"), vout: 5.0, iout: 0.5, vf: 0.4 });
        }
        if inverting {
            ui.small("The output is negative: Vout is its magnitude (typing -12 gives 12 V; the summary bar shows it as −12 V).");
        }
        ui.label(format!("Total secondary power (incl. rectifiers): {}", eng(self.spec.p_sec(), "W")));
        ui.small("Vf: the rectifier's forward drop, used for the turns. Diode or synchronous rectifier (SR) per output is chosen on tab 4.");
        for w in self.requirement_errors() {
            ui.colored_label(egui::Color32::RED, format!("✖ {w}"));
        }
        for w in self.requirement_warnings() {
            ui.colored_label(Status::Problems.mark().1, format!("⚠ {w}"));
        }
    }

    /// Why [`Self::requirements_ok`] is false, one reason per bad field (empty when it is true).
    pub(crate) fn requirement_errors(&self) -> Vec<String> {
        let s = &self.spec;
        let good = |x: f64| x.is_finite() && x > 0.0;
        let mut v = Vec::new();
        if !good(s.vin_min) {
            v.push("Vin min must be above 0 V".to_string());
        }
        if !good(s.vin_max) {
            v.push("Vin max must be above 0 V".to_string());
        }
        if good(s.vin_min) && good(s.vin_max) && s.vin_min > s.vin_max {
            v.push("Vin min is above Vin max".to_string());
        }
        if !good(s.fsw) {
            v.push("The frequency must be above 0".to_string());
        }
        if s.outputs.is_empty() {
            v.push("Add at least one output".to_string());
        } else if s.main >= s.outputs.len() {
            v.push("Select the main output".to_string());
        }
        for o in &s.outputs {
            if !good(o.vout) {
                v.push(format!("Output {}: Vout must be above 0 V", o.name));
            }
            if !good(o.iout) {
                v.push(format!("Output {}: Iout must be above 0 A", o.name));
            }
            if !o.vf.is_finite() || o.vf < 0.0 {
                v.push(format!("Output {}: Vf must be 0 V or more", o.name));
            }
        }
        v
    }

    /// Things that do not stop the design but are probably mistakes.
    fn requirement_warnings(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .spec
            .outputs
            .iter()
            .filter(|o| o.iout <= 0.0)
            .map(|o| format!("Output {}: no load current set (0 A).", o.name))
            .collect();
        if self.topology.family() != Family::Flyback {
            if let Some(o) = self.spec.outputs.get(self.spec.main) {
                if let Some(p) = self.topology.voltage_problem(self.spec.vin_min, self.spec.vin_max, o.vout) {
                    v.push(format!("{}: {p}.", self.topology.name()));
                }
            }
            if let (true, Some(o)) = (self.spec.outputs.len() > 1, self.spec.outputs.get(self.spec.main)) {
                v.push(format!("{} has one output: only the main output ({}) is designed.", self.topology.name(), o.name));
            }
        }
        v
    }

    fn design_panel(&mut self, ui: &mut egui::Ui) {
        if !self.requirements_ok() {
            ui.heading("Design");
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let sugg = suggest(&self.spec);
        let built = self.as_built();
        ui.heading("Design");
        egui::Grid::new("design").num_columns(4).striped(true).show(ui, |ui| {
            ui.strong("");
            ui.strong("Suggested").help("Computed from the requirements of tab 1 (mode, Vin min, max duty, ripple).");
            ui.strong("Target").help("Your design values: start from the suggestion (button below) or type your own.");
            ui.strong("As built (tab 3)").help(
                "What the transformer of tab 3 really gives: whole turns change V_R and the output voltages, the gap sets Lp. \
                 The % is each output's error against its target.",
            );
            ui.end_row();
            ui.label("Reflected voltage V_R");
            ui.label(eng(sugg.v_r, "V"));
            ui.add(crate::typed(&mut self.design.v_r).suffix(" V").range(0.1..=f64::MAX));
            ui.label(built.as_ref().map_or("–".into(), |(_, d)| eng(d.v_r, "V")));
            ui.end_row();
            ui.label("Magnetising inductance Lp");
            ui.label(eng(sugg.lp, "H"));
            let mut l_uh = self.design.lp * 1e6;
            if ui.add(crate::typed(&mut l_uh).suffix(" µH").range(0.001..=f64::MAX)).changed() {
                self.design.lp = l_uh * 1e-6;
            }
            ui.label(built.as_ref().map_or("–".into(), |(_, d)| eng(d.lp, "H")));
            ui.end_row();
            if let Some((sb, _)) = &built {
                for (o, b) in self.spec.outputs.iter().zip(&sb.outputs) {
                    ui.label(format!("Output {}", o.name));
                    ui.label("");
                    ui.label(eng(o.vout, "V"));
                    let err = 100.0 * (b.vout - o.vout) / o.vout;
                    let text = format!("{} ({err:+.1} %)", eng(b.vout, "V"));
                    if err.abs() > mag::VOUT_ERROR_LIMIT_PCT {
                        ui.colored_label(egui::Color32::RED, text);
                    } else {
                        ui.label(text);
                    }
                    ui.end_row();
                }
            }
        });
        // In a horizontal row: ui.columns lays out justified, which would stretch the button.
        if ui.horizontal(|ui| ui.button("Use the suggestion").clicked()).inner {
            self.design = sugg;
        }
        let ns = self.design.turns_ratios(&self.spec);
        ui.label(
            "Turns ratios Np : Ns  —  ".to_owned()
                + &self
                    .spec
                    .outputs
                    .iter()
                    .zip(&ns)
                    .map(|(o, n)| format!("{}: {n:.3}", o.name))
                    .collect::<Vec<_>>()
                    .join(",  "),
        );
        if !self.requirements_ok() {
            return;
        }
        let problems = self.stage_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems");
        } else {
            for p in &problems {
                ui.colored_label(egui::Color32::RED, format!("⚠ {p}"));
            }
        }
    }

    /// Power-stage problems: the target design's, plus the timing checks of the as-built design.
    fn stage_problems(&self) -> Vec<String> {
        if !self.requirements_ok() {
            return Vec::new();
        }
        let mut v: Vec<String> = check(&self.spec, &self.design).iter().map(problem_text).collect();
        if let Some((sb, d)) = self.as_built() {
            for p in check(&sb, &d) {
                if matches!(p, Problem::DutyAboveMax { .. } | Problem::NegativeOffTime | Problem::OnTimeLongerThanPeriod) {
                    v.push(format!("As built: {}", problem_text(&p)));
                }
            }
        }
        v.dedup();
        v
    }

    fn op_sliders(&mut self, ui: &mut egui::Ui) {
        let (lo, hi) = (self.spec.vin_min, self.spec.vin_max.max(self.spec.vin_min));
        self.vin = self.vin.clamp(lo, hi);
        ui.add(egui::Slider::new(&mut self.vin, lo..=hi).text("Vin (V)"));
        let mut load_pct = self.load * 100.0;
        if ui.add(egui::Slider::new(&mut load_pct, 1.0..=100.0).text("Load (%)")).changed() {
            self.load = load_pct / 100.0;
        }
    }

    fn magnetics_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Flyback transformer");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        if self.mag.is_ok() {
            self.op_sliders(ui);
            ui.add_space(4.0);
        }
        let (vin, load) = (self.vin, self.load);
        let fed = self.fed(self.spec.clone());
        let lib_wires = self.db.as_ref().and_then(|d| d.borrow().wires().ok()).unwrap_or_default();
        let m = match &mut self.mag {
            Err(e) => {
                ui.colored_label(egui::Color32::RED, e.as_str());
                return;
            }
            Ok(m) => m,
        };
        let (spec, target) = (&self.spec, &self.design);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            // Core and material.
            let mut core_changed = false;
            egui::Grid::new("core").num_columns(2).striped(true).show(ui, |ui| {
                let lib = &m.lib;
                let usable = |c: &&mag::Core| !lib.materials_for(c).is_empty();
                ui.label("Core family");
                egui::ComboBox::from_id_salt("family").selected_text(&m.family).show_ui(ui, |ui| {
                    for f in lib.families() {
                        if lib.cores.iter().filter(usable).any(|c| c.family == f)
                            && ui.selectable_label(m.family == f, f).clicked()
                            && m.family != f
                        {
                            m.family = f.to_string();
                            if let Some(c) = lib.cores.iter().filter(usable).find(|c| c.family == f) {
                                m.build.core = c.clone();
                                core_changed = true;
                            }
                        }
                    }
                });
                ui.end_row();
                ui.label("Size");
                egui::ComboBox::from_id_salt("size").selected_text(&m.build.core.size).show_ui(ui, |ui| {
                    for c in lib.cores.iter().filter(usable).filter(|c| c.family == m.family) {
                        if ui.selectable_label(m.build.core.size == c.size, &c.size).clicked() && m.build.core.size != c.size {
                            m.build.core = c.clone();
                            core_changed = true;
                        }
                    }
                });
                ui.end_row();
                let materials = lib.materials_for(&m.build.core);
                if core_changed && !materials.iter().any(|x| x.name == m.build.material.name) {
                    m.build.material = materials[0].clone();
                }
                ui.label("Material");
                egui::ComboBox::from_id_salt("material").selected_text(&m.build.material.name).show_ui(ui, |ui| {
                    for x in materials {
                        if ui.selectable_label(m.build.material.name == x.name, &x.name).clicked() && m.build.material.name != x.name {
                            m.build.material = x.clone();
                        }
                    }
                });
                ui.end_row();
                let b = &mut m.build;
                number(ui, "Ambient", &mut b.ambient, 1.0, "°C");
                number(ui, "Allowed rise", &mut b.rise_max, 1.0, "K");
                let lim = mag::bpk_limit(spec, target, b, m.core_of_power);
                let why = format!(
                    "Sets the primary turns. Suggested: the lower of saturation ({:.0} mT = 80 % of Bsat at ambient + allowed rise) \
                     and core loss ({}: the peak flux whose core loss is {} at ambient + allowed rise; the budget is the lower of \
                     {:.0} % of the output power and {:.0} % of the allowed loss rise / Rth, here the {}).",
                    lim.saturation * 1e3,
                    lim.loss.map_or("no loss fit".to_string(), |l| format!("{:.0} mT", l * 1e3)),
                    eng(lim.budget, "W"),
                    m.core_of_power * 100.0,
                    mag::CORE_LOSS_SHARE * 100.0,
                    if lim.by_power { "output power share" } else { "thermal share" }
                );
                ui.label("Core loss budget").help(&why);
                ui.horizontal(|ui| {
                    let mut pct = m.core_of_power * 100.0;
                    if ui.add(crate::typed(&mut pct).suffix(" % of output").range(0.1..=100.0)).help(&why).changed() {
                        m.core_of_power = pct / 100.0;
                    }
                    ui.weak(format!("= {}", eng(lim.budget, "W"))).help(&why);
                });
                ui.end_row();
                ui.label("B peak limit (turns)").help(&why);
                ui.horizontal(|ui| {
                    let mut mt = b.bpk_max * 1e3;
                    if ui.add(crate::typed(&mut mt).suffix(" mT").range(10.0..=1000.0)).help(&why).changed() {
                        b.bpk_max = mt * 1e-3;
                        m.bpk_auto = false;
                    }
                    if m.bpk_auto {
                        let by = if lim.by_loss() { "core loss" } else { "saturation" };
                        ui.weak(format!("suggested (by {by})")).help(&why);
                    } else if ui.small_button("Suggest").help(&why).clicked() {
                        m.bpk_auto = true;
                        b.bpk_max = lim.value();
                    }
                });
                ui.end_row();
                number_hint(ui, "Minimum gap", &mut b.min_gap, 1e3, "mm",
                    "Smallest gap you will accept (0 = none). The suggestion adds primary turns (lower flux) until the gap reaches it: \
                     below about 0.05 mm the grinding tolerance makes Lp uncertain (GUESS).");
                number(ui, "Creepage margins (total)", &mut b.creepage, 1e3, "mm");
                number(ui, "Insulation per winding", &mut b.insulation, 1e3, "mm");
            });
            if core_changed {
                m.sync(&fed, target);
            }

            ui.separator();
            ui.horizontal(|ui| {
                ui.checkbox(&mut m.build.split, "Split primary")
                    .help("Sandwich: ½ primary, the secondaries, ½ primary. Less leakage and proximity loss, one more insulation layer");
                ui.checkbox(&mut m.follow, "Follow suggestions")
                    .help("Turns, gap and wires track the suggestions; editing one switches this off");
                if ui.button("Use the suggestions").clicked() {
                    m.follow = true;
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .button("Smallest core that fits")
                    .help("Tries the sizes of this family from the smallest up and takes the first whose suggested turns, gap and wires pass every check (window, flux, temperature, output voltages). Keeps the material when the size is made in it. Uses the core-loss budget and flux limit above.")
                    .clicked()
                {
                    m.smallest_core(&fed, target);
                }
                ui.checkbox(&mut m.all_families, "all families").on_hover_text(inductor_tab::ALL_FAMILIES_HELP);
                ui.add(crate::typed(&mut m.margin_pct).range(0.0..=50.0).suffix(" % margin")).on_hover_text(inductor_tab::MARGIN_HELP);
                ui.add(crate::typed(&mut m.max_strands).range(1..=12).prefix("strands up to ")).on_hover_text(inductor_tab::STRANDS_HELP);
                ui.checkbox(&mut m.litz, "litz").on_hover_text(inductor_tab::LITZ_HELP);
                if !m.core_note.is_empty() {
                    crate::inductor_tab::show_note(ui, &m.core_note);
                }
            });
            if m.follow {
                m.sync(&fed, target);
            }
            let g = mag::suggest(&fed, target, &m.build);
            let g = if m.follow { m.settle.pick(&fed, target, &m.build, g) } else { g };
            let mut edited = false;
            egui::Grid::new("windings").num_columns(6).striped(true).show(ui, |ui| {
                for h in ["Winding", "Turns (sugg.)", "Turns", "Ø bare (sugg.)", "Ø bare", "Strands"] {
                    ui.strong(h).help(help::field(h).unwrap_or(""));
                }
                ui.end_row();
                let b = &mut m.build;
                let names = std::iter::once("Primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone()));
                let sugg_turns = std::iter::once(g.n1).chain(g.ns.iter().copied());
                let wires = std::iter::once(&mut b.primary).chain(b.secondaries.iter_mut());
                for (k, ((name, st), w)) in names.zip(sugg_turns).zip(wires).enumerate() {
                    ui.label(name);
                    ui.monospace(st.to_string());
                    edited |= ui.add(crate::typed(&mut w.turns).range(1..=100_000)).changed();
                    ui.monospace(format!("{:.2} mm", g.d[k] * 1e3));
                    let mut mm = w.d * 1e3;
                    if ui.add(crate::typed(&mut mm).fixed_decimals(2).suffix(" mm").range(0.02..=5.0)).changed() {
                        w.d = mm * 1e-3;
                        edited = true;
                    }
                    ui.add(crate::typed(&mut w.strands).range(1..=200));
                    ui.end_row();
                }
                ui.label("Airgap (centre leg)");
                ui.monospace("");
                ui.label("");
                ui.monospace(g.gap.map_or("not reachable".into(), |x| format!("{:.3} mm", x * 1e3)));
                let mut mm = b.gap * 1e3;
                if ui.add(crate::typed(&mut mm).fixed_decimals(3).suffix(" mm").range(0.0..=20.0)).changed() {
                    b.gap = mm * 1e-3;
                    edited = true;
                }
                ui.end_row();
            });
            // Insulation per winding (its own table: the winding table fills the column).
            egui::Grid::new("insulation").num_columns(4).striped(true).show(ui, |ui| {
                for h in ["Winding", "Insulation", "Coat", "Outer Ø"] {
                    ui.strong(h).help(help::field(h).unwrap_or(""));
                }
                ui.end_row();
                let b = &mut m.build;
                let names = std::iter::once("Primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone()));
                let wires = std::iter::once(&mut b.primary).chain(b.secondaries.iter_mut());
                for (k, (name, w)) in names.zip(wires).enumerate() {
                    ui.label(name);
                    let shown = w.insulation.name();
                    egui::ComboBox::from_id_salt(("insulation", k)).selected_text(shown).width(170.0).show_ui(ui, |ui| {
                        for i in mag::Insulation::ALL {
                            if ui.selectable_label(w.insulation == i, i.name()).clicked() && w.insulation != i {
                                w.insulation = i;
                                w.coat = i.default_coat();
                            }
                        }
                        if !lib_wires.is_empty() {
                            ui.separator();
                            ui.weak("From the library (sets the bare diameter and strands)");
                            for lw in &lib_wires {
                                let label = format!("{}  ({}, {:.3} / {:.3} mm)", lw.name, lw.kind.name(), lw.d_bare * 1e3, lw.d_outer * 1e3);
                                if ui.selectable_label(false, label).clicked() {
                                    w.insulation = match lw.kind {
                                        opd_db::WireKind::Tiw => mag::Insulation::Tiw,
                                        opd_db::WireKind::Fiw => mag::Insulation::Fiw,
                                        opd_db::WireKind::Litz => mag::Insulation::Litz,
                                        _ => mag::Insulation::Enamelled,
                                    };
                                    w.d = lw.d_bare;
                                    w.strands = lw.strands.max(1);
                                    // Litz: the serving is what the catalogue bundle adds over the packed strands.
                                    w.coat = if lw.kind == opd_db::WireKind::Litz {
                                        (lw.d_outer - mag::litz_outer(w.strands, w.d)).max(0.0)
                                    } else {
                                        (lw.d_outer - lw.d_bare).max(0.0)
                                    };
                                    edited = true;
                                }
                            }
                        }
                    });
                    if w.insulation == mag::Insulation::Enamelled {
                        ui.weak("IEC grade 2");
                    } else {
                        let mut c = w.coat * 1e3;
                        if ui.add(crate::typed(&mut c).fixed_decimals(3).suffix(" mm").range(0.0..=2.0)).help(help::field("Coat").unwrap_or("")).changed() {
                            w.coat = c * 1e-3;
                        }
                    }
                    ui.monospace(format!("{:.3} mm", w.outer() * 1e3));
                    ui.end_row();
                }
            });
            if edited {
                m.follow = false;
            }
            ui.small(format!(
                "Turns from B peak ≤ limit at the largest primary peak current ({}, with the fed-back losses when on); \
                 wires: lowest loss within each winding's share of the window (design/flyback_transformer.md).",
                eng(g.i_pk, "A")
            ));

            // Results at the operating point, with the as-built power stage.
            let b = &m.build;
            let (sb, d) = b.as_built(&fed);
            let op = operate(&sb, &d, vin, load);
            let r = mag::evaluate(b, &sb, &op);
            let names: Vec<String> = std::iter::once("Primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone())).collect();
            ui.add_space(6.0);
            ui.strong("Winding window (as built)");
            winding_section(ui, b, spec, &r, &names);

            let ui = &mut cols[1];
            ui.strong(format!("At Vin {} V, {:.0} % load (as built)", vin, load * 100.0));
            egui::Grid::new("magres").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, v: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(v).monospace()),
                        None => ui.monospace(v),
                    };
                    ui.end_row();
                };
                row("Lp as built (target)", format!("{} ({})", eng(r.lp, "H"), eng(target.lp, "H")));
                row("V_R as built (target)", format!("{} ({})", eng(d.v_r, "V"), eng(target.v_r, "V")));
                flag.set(crate::derating_ui::limit_line(r.b_pk, b.bpk_max * opd_core::magnetics::B_LIMIT_OVER).1);
                row("B peak in Amin / Bsat(T)", format!("{:.0} / {:.0} mT", r.b_pk * 1e3, r.bsat * 1e3));
                row("Flux swing ΔB", format!("{:.0} mT", r.delta_b * 1e3));
                row("Core loss (eddy part)", format!("{} ({})", eng(r.p_core, "W"), r.p_eddy.map_or("unknown".into(), |e| eng(e, "W"))));
                row("Copper loss", eng(r.p_copper, "W"));
                row("Total loss", eng(r.p_total, "W"));
                row("Thermal resistance", format!("{:.1} K/W", r.rth));
                let t = if r.converged { format!("{:.0} °C (rise {:.0} K)", r.t, r.rise(b.ambient)) } else { "runaway".into() };
                if r.converged {
                    flag.set(crate::derating_ui::limit_line(r.t - b.ambient, b.rise_max).1);
                }
                row("Temperature", t);
                row("Build height / available", format!("{:.2} / {:.2} mm", r.height * 1e3, b.core.hw * 1e3));
                let leak = mag::leakage(b, spec).map_or("–".into(), |l| format!("{} ({:.2} % of Lp)", eng(l, "H"), 100.0 * l / r.lp));
                row("Leakage (estimate)", leak);
                // Each winding's own share (star model, primary-referred; maintainer's review: cross-regulation).
                // Scaled so the primary sees the estimate above with every secondary conducting: the same shares the LTspice
                // export uses (walk-through 2026-11-10, FLY-09: the unscaled fit gave 1.806 µH for the primary where the
                // schematic's L_LK read 2.001 µH).
                if let Some(st) = mag::star_leakage(b, spec).filter(|st| st.len() > 2) {
                    let k = mag::leakage(b, spec).filter(|_| mag::star_total(&st) > 0.0).map_or(1.0, |l| l / mag::star_total(&st));
                    let names = std::iter::once("primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone()));
                    let parts: Vec<String> = names.zip(&st).map(|(n, l)| format!("{n} {}", eng(*l * k, "H"))).collect();
                    row("Own leakage (to primary, scaled)", parts.join(", "));
                }
            });
            ui.add_space(6.0);
            egui::Grid::new("windres").num_columns(8).striped(true).show(ui, |ui| {
                for h in ["", "Layers", "Rdc", "FR", "Rac", "I avg", "I rms", "Loss"] {
                    ui.strong(h);
                }
                ui.end_row();
                let names = std::iter::once("Primary").chain(spec.outputs.iter().map(|o| o.name.as_str()));
                for (name, w) in names.zip(&r.windings) {
                    ui.label(name);
                    ui.monospace(w.layers.map_or("–".into(), |l| layers_text(l, w.sections)));
                    ui.monospace(eng(w.rdc, "Ω"));
                    ui.monospace(format!("{:.2}", w.fr));
                    ui.monospace(eng(w.rac, "Ω"));
                    ui.monospace(eng(w.i_avg, "A"));
                    ui.monospace(eng(w.i_rms, "A"));
                    ui.monospace(eng(w.loss, "W"));
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.strong("Flux density in Amin, two periods");
            let scale = r.lp / (b.primary.turns as f64 * b.core.amin) * 1e3;
            let w = waveforms(&op, 2);
            plot_frame("flux", egui::Id::unique("flux-link"), 170.0, "t (µs)", "B (mT)").show(ui, |p| {
                p.line(plot_line("B", &w.magnetising, scale, winding_colour(0)));
                p.hline(HLine::new(format!("Bsat at {:.0} °C", r.t), r.bsat * 1e3).color(egui::Color32::RED).style(LineStyle::dashed_loose()));
                p.hline(HLine::new("B peak limit", b.bpk_max * 1e3).color(egui::Color32::GRAY).style(LineStyle::dashed_loose()));
            });
        });
        ui.separator();
        loss_plots(ui, &fed, &m.build, vin, load);
        ui.separator();
        let problems = mag::check(&fed, &self.design, &m.build);
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (Vin min and max, full load)");
        }
        for p in &problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {}", mag_problem_text(p, &self.spec)));
        }
    }

    /// The circuit with the parts labelled; pointing at a part shows its ratings at the slider's operating
    /// point (as built when the magnetics exist).
    fn schematic_card(&self, ui: &mut egui::Ui) {
        ui.heading("Circuit");
        if !self.requirements_ok() {
            ui.label("Complete the requirements (tab 1) first.");
            return;
        }
        let built = self.as_built();
        let (spec, design) = built.clone().unwrap_or_else(|| (self.fed(self.spec.clone()), self.design));
        let op = operate(&spec, &design, self.vin, self.load);
        let build = self.mag.as_ref().ok().filter(|_| built.is_some()).map(|m| &m.build);
        let s = &self.spec;
        let label = |p: schematic::Part| match p {
            schematic::Part::Source => format!("Vin
{}–{} V", s.vin_min, s.vin_max),
            schematic::Part::InputCap => "C_in".into(),
            schematic::Part::Fet => "Q1".into(),
            schematic::Part::Transformer => match build {
                Some(b) => {
                    let turns: Vec<String> = std::iter::once(&b.primary).chain(&b.secondaries).map(|w| w.turns.to_string()).collect();
                    format!("T1  {}", turns.join(" : "))
                }
                None => "T1".into(),
            },
            schematic::Part::Diode(k) => format!("D{}", k + 1),
            schematic::Part::OutputCap(k) => format!("C{}", k + 1),
            schematic::Part::Output(k) => {
                // The regulated output, and where its return is (maintainer's review P2: a take-over winding shares the primary 0 V).
                let tag = match (k == s.main, self.ctl.build.mode) {
                    (false, _) => "",
                    (true, opd_core::control::Mode::TakeOver) => "\nregulated, primary 0 V",
                    (true, _) => "\nregulated",
                };
                format!("{} V\n{}{tag}", s.outputs[k].vout, eng(s.outputs[k].iout, "A"))
            }
        };
        let info = |p: schematic::Part| match p {
            schematic::Part::Source => format!(
                "Input {}–{} V. At {} V, {:.0} % load: average input current {}, input power {} (ideal switch, rectifier drops only).",
                s.vin_min, s.vin_max, op.vin, op.load * 100.0, eng(op.i_in, "A"), eng(op.p_in, "W")
            ),
            schematic::Part::InputCap => format!("C_in: RMS ripple current {} at Vin {} V.", eng(op.i_cin_rms, "A"), op.vin),
            schematic::Part::Fet => format!(
                "Q1: V_DS max {} (Vin + V_R; the leakage spike is not modelled yet), I peak {}, I rms {}, duty {:.1} %.",
                eng(op.v_fet_max, "V"), eng(op.primary.max, "A"), eng(op.primary.rms, "A"), op.duty * 100.0
            ),
            schematic::Part::Transformer => match build {
                Some(b) => format!(
                    "T1: {} {}, gap {:.3} mm, Lp {}, V_R {} (as built). Designed on tab 3.",
                    b.core.size, b.material.name, b.gap * 1e3, eng(design.lp, "H"), eng(design.v_r, "V")
                ),
                None => format!("T1: Lp {}, V_R {}. Design the transformer on tab 3.", eng(design.lp, "H"), eng(design.v_r, "V")),
            },
            schematic::Part::Diode(k) => {
                let d = &op.secondaries[k];
                format!(
                    "D{}: reverse voltage {}, I avg {}, I peak {}, conduction loss {} (Vf {} V).",
                    k + 1, eng(-d.v_diode_reverse, "V"), eng(d.current.avg, "A"), eng(d.current.max, "A"), eng(d.p_diode, "W"), s.outputs[k].vf
                )
            }
            schematic::Part::OutputCap(k) => format!("C{}: RMS ripple current {}.", k + 1, eng(op.secondaries[k].i_cout_rms, "A")),
            schematic::Part::Output(k) => {
                let o = &s.outputs[k];
                let main = match (k == s.main, self.ctl.build.mode) {
                    (false, _) => "",
                    (true, opd_core::control::Mode::TakeOver) => " (regulated: take-over winding on the primary 0 V, feeds the controller's error amplifier; tab 7)",
                    (true, _) => " (regulated)",
                };
                let as_built = build.map_or(String::new(), |_| format!(" (as built {:.3} V)", spec.outputs[k].vout));
                format!("{}{}: {} V{} at {}.", o.name, main, o.vout, as_built, eng(op.secondaries[k].iout, "A"))
            }
        };
        schematic::flyback(ui, s.outputs.len(), label, info);
    }

    fn operating_point(&mut self, ui: &mut egui::Ui) {
        let built = self.as_built();
        ui.heading(if built.is_some() { "Operating point (as built)" } else { "Operating point" });
        self.op_sliders(ui);
        if !self.requirements_ok() {
            return;
        }
        let (spec, design) = built.unwrap_or_else(|| (self.fed(self.spec.clone()), self.design));
        let op = operate(&spec, &design, self.vin, self.load);
        ui.add_space(6.0);
        egui::Grid::new("op").num_columns(4).striped(true).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, a: &str, b: String, c: &str, d: String| {
                ui.label(a);
                ui.monospace(b);
                ui.label(c);
                ui.monospace(d);
                ui.end_row();
            };
            row(ui, "Conduction", if op.ccm { "CCM".into() } else { "DCM".into() }, "Duty", format!("{:.2} %", op.duty * 100.0));
            row(ui, "t_on", eng(op.t_on, "s"), "t_off", eng(op.t_off, "s"));
            let t_zero = if op.ccm { "-".into() } else { eng(op.t_zero, "s") };
            row(ui, "t_zero (DCM)", t_zero, "RHP zero", op.f_rhpz.map_or("–".into(), |f| eng(f, "Hz")));
            row(ui, "Primary I min", eng(op.primary.min, "A"), "Primary I max", eng(op.primary.max, "A"));
            row(ui, "Primary I avg", eng(op.primary.avg, "A"), "Primary I rms", eng(op.primary.rms, "A"));
            row(ui, "Ripple", format!("{} ({:.1} %)", eng(op.ripple, "A"), op.ripple_pct), "FET V max", eng(op.v_fet_max, "V"));
            let p_in = if op.p_extra > 0.0 { "P in (outputs, Vf·I, losses)" } else { "P in (outputs + Vf·I)" };
            row(ui, "P out", eng(op.p_out, "W"), p_in, eng(op.p_in, "W"));
            row(ui, "I in", eng(op.i_in, "A"), "C_in rms", eng(op.i_cin_rms, "A"));
        });
        ui.add_space(8.0);
        ui.strong("Secondaries");
        egui::Grid::new("sec").num_columns(9).striped(true).show(ui, |ui| {
            for h in ["", "Np:Ns", "I out", "I avg", "I peak", "I rms", "V diode rev.", "C_out rms", "P diode"] {
                ui.strong(h);
            }
            ui.end_row();
            for (o, s) in self.spec.outputs.iter().zip(&op.secondaries) {
                ui.label(&o.name);
                ui.monospace(format!("{:.3}", s.turns_ratio));
                for (v, u) in [(s.iout, "A"), (s.current.avg, "A"), (s.current.max, "A"), (s.current.rms, "A"),
                               (s.v_diode_reverse, "V"), (s.i_cout_rms, "A"), (s.p_diode, "W")] {
                    ui.monospace(eng(v, u));
                }
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.strong("Waveforms, two periods");
        ui.small("Ideal coupling: no leakage spike at turn-off and no ringing in DCM. Drag to pan, double-click to reset.");
        let w = waveforms(&op, 2);
        let link = egui::Id::unique("wave-link");
        plot_frame("currents", link, 190.0, "t (µs)", "I (A)").show(ui, |p| {
            p.line(plot_line("Primary (FET)", &w.primary, 1.0, winding_colour(0)));
            for (k, (o, tr)) in self.spec.outputs.iter().zip(&w.secondaries).enumerate() {
                p.line(plot_line(&format!("{} rectifier", o.name), tr, 1.0, winding_colour(k + 1)));
            }
        });
        plot_frame("vds", link, 150.0, "t (µs)", "V (V)").show(ui, |p| {
            p.line(plot_line("FET drain-source", &w.v_ds, 1.0, egui::Color32::from_gray(150)));
        });
    }
}

impl App {
    fn requirements_ok(&self) -> bool {
        let s = &self.spec;
        let good = |x: f64| x.is_finite() && x > 0.0;
        good(s.vin_min) && good(s.vin_max) && s.vin_min <= s.vin_max && good(s.fsw) && !s.outputs.is_empty() && s.main < s.outputs.len()
            && s.outputs.iter().all(|o| good(o.vout) && good(o.iout) && o.vf.is_finite() && o.vf >= 0.0)
    }

    /// The flyback's tabs and models (not the buck / boost or forward family's).
    fn is_flyback(&self) -> bool {
        self.topology.family() == Family::Flyback
    }

    fn status(&self, tab: Tab) -> Status {
        if self.topology.family() == Family::Pfc {
            return match tab {
                Tab::Requirements if self.pfc_requirement_problems().is_empty() => Status::Done,
                Tab::Requirements => Status::Problems,
                Tab::PowerStage if !self.pfc_requirement_problems().is_empty() => Status::NotStarted,
                Tab::PowerStage if self.pfc_problems().is_empty() => Status::Done,
                Tab::PowerStage => Status::Problems,
                Tab::Magnetics if !self.pfc_ind_started() => Status::NotStarted,
                Tab::Magnetics if self.pfc_ind_problems().is_empty() => Status::Done,
                Tab::Magnetics => Status::Problems,
                Tab::Switching if !self.pfc_requirement_problems().is_empty() => Status::NotStarted,
                Tab::Switching if self.pfc_switching_problems().is_empty() => Status::Done,
                Tab::Switching => Status::Problems,
                Tab::Capacitors if !self.pfc_requirement_problems().is_empty() => Status::NotStarted,
                Tab::Capacitors if self.pfc_caps_problems().is_empty() => Status::Done,
                Tab::Capacitors => Status::Problems,
                Tab::Losses if !self.pfc_ind_started() => Status::NotStarted,
                Tab::Losses if self.pfc_losses_problems().is_empty() => Status::Done,
                Tab::Losses => Status::Problems,
                Tab::Control if !self.pfc_requirement_problems().is_empty() || self.pfc_spec().problem().is_some() => Status::NotStarted,
                Tab::Control if self.pfc_control_problems().is_empty() => Status::Done,
                Tab::Control => Status::Problems,
                Tab::Emi if !self.pfc_requirement_problems().is_empty() || self.pfc_spec().problem().is_some() => Status::NotStarted,
                Tab::Emi if self.pfc_emi_problems().is_empty() => Status::Done,
                Tab::Emi => Status::Problems,
                Tab::Report if self.pfc_requirement_problems().is_empty() && self.pfc_spec().problem().is_none() => Status::Done,
                _ => Status::NotStarted,
            };
        }
        if self.topology.family() == Family::Llc {
            return match tab {
                Tab::Requirements if self.requirements_ok() && self.requirement_warnings().is_empty() => Status::Done,
                Tab::Requirements => Status::Problems,
                Tab::PowerStage if !self.requirements_ok() => Status::NotStarted,
                Tab::PowerStage if self.llc_problems().is_empty() => Status::Done,
                Tab::PowerStage => Status::Problems,
                Tab::Magnetics if !self.llc_xf_ready() || self.llc_xf.is_none() => Status::NotStarted,
                Tab::Magnetics if self.llc_magnetics_problems().is_empty() => Status::Done,
                Tab::Magnetics => Status::Problems,
                Tab::Switching if !self.llc_xf_ready() => Status::NotStarted,
                Tab::Switching if self.llc_switching_problems().is_empty() => Status::Done,
                Tab::Switching => Status::Problems,
                Tab::Capacitors if !self.llc_xf_ready() => Status::NotStarted,
                Tab::Capacitors if self.llc_caps_problems().is_empty() => Status::Done,
                Tab::Capacitors => Status::Problems,
                Tab::Losses if !self.llc_xf_ready() => Status::NotStarted,
                Tab::Losses if self.llc_losses_problems().is_empty() => Status::Done,
                Tab::Losses => Status::Problems,
                Tab::Control if !self.llc_xf_ready() => Status::NotStarted,
                Tab::Control if self.llc_control_problems().is_empty() => Status::Done,
                Tab::Control => Status::Problems,
                Tab::Emi if !self.llc_xf_ready() => Status::NotStarted,
                Tab::Emi if self.llc_emi_problems().is_empty() => Status::Done,
                Tab::Emi => Status::Problems,
                Tab::Report if self.requirements_ok() => Status::Done,
                _ => Status::NotStarted,
            };
        }
        if self.topology.family() == Family::Bridge {
            return match tab {
                Tab::Requirements if self.requirements_ok() && self.requirement_warnings().is_empty() => Status::Done,
                Tab::Requirements => Status::Problems,
                Tab::PowerStage if !self.requirements_ok() => Status::NotStarted,
                Tab::PowerStage if self.bridge_problems().is_empty() => Status::Done,
                Tab::PowerStage => Status::Problems,
                Tab::Magnetics if !self.bridge_xf_ready() || self.bridge_xf.is_none() || !self.ind_started() => Status::NotStarted,
                Tab::Magnetics if self.bridge_magnetics_problems().is_empty() => Status::Done,
                Tab::Magnetics => Status::Problems,
                Tab::Switching if !self.bridge_xf_ready() => Status::NotStarted,
                Tab::Switching if self.bridge_switching_problems().is_empty() => Status::Done,
                Tab::Switching => Status::Problems,
                Tab::Capacitors if !self.bridge_xf_ready() => Status::NotStarted,
                Tab::Capacitors if self.bridge_caps_problems().is_empty() => Status::Done,
                Tab::Capacitors => Status::Problems,
                Tab::Losses if !self.bridge_xf_ready() => Status::NotStarted,
                Tab::Losses if self.bridge_losses_problems().is_empty() => Status::Done,
                Tab::Losses => Status::Problems,
                Tab::Control if !self.bridge_xf_ready() => Status::NotStarted,
                Tab::Control if self.bridge_control_problems().is_empty() => Status::Done,
                Tab::Control => Status::Problems,
                Tab::Emi if !self.bridge_xf_ready() => Status::NotStarted,
                Tab::Emi if self.bridge_emi_problems().is_empty() => Status::Done,
                Tab::Emi => Status::Problems,
                Tab::Report if self.requirements_ok() => Status::Done,
                _ => Status::NotStarted,
            };
        }
        if self.topology.family() == Family::Forward {
            return match tab {
                Tab::Requirements if self.requirements_ok() && self.requirement_warnings().is_empty() => Status::Done,
                Tab::Requirements => Status::Problems,
                Tab::PowerStage if !self.requirements_ok() => Status::NotStarted,
                Tab::PowerStage if self.fwd_problems().is_empty() => Status::Done,
                Tab::PowerStage => Status::Problems,
                Tab::Magnetics if !self.fwd_xf_ready() || self.fwd_xf.is_none() || !self.ind_started() => Status::NotStarted,
                Tab::Magnetics if self.fwd_magnetics_problems().is_empty() => Status::Done,
                Tab::Magnetics => Status::Problems,
                Tab::Switching if !self.fwd_xf_ready() => Status::NotStarted,
                Tab::Switching if self.fwd_switching_problems().is_empty() => Status::Done,
                Tab::Switching => Status::Problems,
                Tab::Capacitors if !self.fwd_xf_ready() => Status::NotStarted,
                Tab::Capacitors if self.fwd_caps_problems().is_empty() => Status::Done,
                Tab::Capacitors => Status::Problems,
                Tab::Losses if !self.fwd_xf_ready() => Status::NotStarted,
                Tab::Losses if self.fwd_losses_problems().is_empty() => Status::Done,
                Tab::Losses => Status::Problems,
                Tab::Control if !self.fwd_xf_ready() => Status::NotStarted,
                Tab::Control if self.fwd_control_problems().is_empty() => Status::Done,
                Tab::Control => Status::Problems,
                Tab::Emi if !self.fwd_xf_ready() => Status::NotStarted,
                Tab::Emi if self.fwd_emi_problems().is_empty() => Status::Done,
                Tab::Emi => Status::Problems,
                Tab::Report if self.requirements_ok() => Status::Done,
                _ => Status::NotStarted,
            };
        }
        if self.topology.family() == Family::Sepic {
            return match tab {
                Tab::Requirements if self.requirements_ok() && self.requirement_warnings().is_empty() => Status::Done,
                Tab::Requirements => Status::Problems,
                Tab::PowerStage if !self.requirements_ok() => Status::NotStarted,
                Tab::PowerStage if self.sepic_problems().is_empty() => Status::Done,
                Tab::PowerStage => Status::Problems,
                Tab::Magnetics if !self.sepic_ind_started() => Status::NotStarted,
                Tab::Magnetics if self.sepic_ind_problems().is_empty() => Status::Done,
                Tab::Magnetics => Status::Problems,
                Tab::Switching if !self.sepic_ind_ready() => Status::NotStarted,
                Tab::Switching if self.sepic_switching_problems().is_empty() => Status::Done,
                Tab::Switching => Status::Problems,
                Tab::Capacitors if !self.sepic_ind_ready() => Status::NotStarted,
                Tab::Capacitors if self.sepic_caps_problems().is_empty() => Status::Done,
                Tab::Capacitors => Status::Problems,
                Tab::Losses if !self.sepic_ind_started() => Status::NotStarted,
                Tab::Losses if self.sepic_losses_problems().is_empty() => Status::Done,
                Tab::Losses => Status::Problems,
                Tab::Control if !self.sepic_ind_started() => Status::NotStarted,
                Tab::Control if self.sepic_control_problems().is_empty() => Status::Done,
                Tab::Control => Status::Problems,
                Tab::Emi if !self.sepic_ind_started() => Status::NotStarted,
                Tab::Emi if self.sepic_emi_problems().is_empty() => Status::Done,
                Tab::Emi => Status::Problems,
                Tab::Report if self.requirements_ok() => Status::Done,
                _ => Status::NotStarted,
            };
        }
        if self.topology.family() == Family::NonIsolated {
            return match tab {
                Tab::Requirements if self.requirements_ok() && self.requirement_warnings().is_empty() => Status::Done,
                Tab::Requirements => Status::Problems,
                Tab::PowerStage if !self.requirements_ok() => Status::NotStarted,
                Tab::PowerStage if self.ni_problems().is_empty() => Status::Done,
                Tab::PowerStage => Status::Problems,
                Tab::Magnetics if !self.ind_started() => Status::NotStarted,
                Tab::Magnetics if self.ind_problems().is_empty() => Status::Done,
                Tab::Magnetics => Status::Problems,
                Tab::Switching if !self.ind_ready() => Status::NotStarted,
                Tab::Switching if self.ni_switching_problems().is_empty() => Status::Done,
                Tab::Switching => Status::Problems,
                Tab::Capacitors if !self.ind_ready() => Status::NotStarted,
                Tab::Capacitors if self.ni_caps_problems().is_empty() => Status::Done,
                Tab::Capacitors => Status::Problems,
                Tab::Losses if !self.ind_ready() => Status::NotStarted,
                Tab::Losses if self.ni_losses_problems().is_empty() => Status::Done,
                Tab::Losses => Status::Problems,
                Tab::Control if !self.ind_ready() => Status::NotStarted,
                Tab::Control if self.ni_control_problems().is_empty() => Status::Done,
                Tab::Control => Status::Problems,
                Tab::Emi if !self.ind_ready() => Status::NotStarted,
                Tab::Emi if self.ni_emi_problems().is_empty() => Status::Done,
                Tab::Emi => Status::Problems,
                Tab::Report if self.requirements_ok() => Status::Done,
                // Not built for this topology yet (slice 2, part 4).
                _ => Status::NotStarted,
            };
        }
        match tab {
            Tab::Requirements if self.requirements_ok() && self.requirement_warnings().is_empty() => Status::Done,
            Tab::Requirements => Status::Problems,
            Tab::PowerStage if !self.requirements_ok() => Status::NotStarted,
            Tab::PowerStage if self.stage_problems().is_empty() => Status::Done,
            Tab::PowerStage => Status::Problems,
            Tab::Magnetics if self.mag.is_err() || !self.requirements_ok() => Status::NotStarted,
            Tab::Magnetics if self.mag_problems().is_empty() => Status::Done,
            Tab::Magnetics => Status::Problems,
            Tab::Switching if !self.requirements_ok() => Status::NotStarted,
            Tab::Switching if self.switching_problems().is_empty() && self.rect_problems().is_empty() => Status::Done,
            Tab::Switching => Status::Problems,
            Tab::Capacitors if !self.requirements_ok() => Status::NotStarted,
            Tab::Capacitors if self.caps_problems().is_empty() => Status::Done,
            Tab::Capacitors => Status::Problems,
            Tab::Losses if !self.requirements_ok() => Status::NotStarted,
            Tab::Losses if self.losses_problems().is_empty() => Status::Done,
            Tab::Losses => Status::Problems,
            Tab::Control if !self.requirements_ok() => Status::NotStarted,
            Tab::Control if self.control_problems().is_empty() => Status::Done,
            Tab::Control => Status::Problems,
            Tab::Emi if !self.requirements_ok() => Status::NotStarted,
            Tab::Emi if self.emi_problems().is_empty() => Status::Done,
            Tab::Emi => Status::Problems,
            Tab::Report if self.requirements_ok() => Status::Done,
            _ => Status::NotStarted,
        }
    }

    /// The menu bar (maintainer 2026-11-08, GEN-01): File with New project, Open, Save, Save as, Library and Exit,
    /// and the usual Ctrl+N / O / S.
    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        use egui::{Key, Modifiers};
        let (new, open, save) = ui.ctx().input_mut(|i| {
            (i.consume_key(Modifiers::COMMAND, Key::N), i.consume_key(Modifiers::COMMAND, Key::O), i.consume_key(Modifiers::COMMAND, Key::S))
        });
        let (mut new, mut open, mut save, mut save_as, mut library, mut exit) = (new, open, save, false, false, false);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                new |= ui.button("New project   Ctrl+N").clicked();
                open |= ui.button("Open…   Ctrl+O").clicked();
                save |= ui.button("Save   Ctrl+S").help("Save to the project's file (asks for one the first time)").clicked();
                save_as |= ui.button("Save as…").clicked();
                ui.separator();
                library |= ui
                    .add_enabled(self.db.is_some(), egui::Button::new("Component library…"))
                    .help("Cores, materials, wires, FETs, diodes and capacitors (view, edit, add, import)")
                    .clicked();
                ui.separator();
                exit |= ui.button("Exit").clicked();
            });
            ui.menu_button("View", |ui| {
                ui.label("Theme");
                let now = ui.ctx().options(|o| o.theme_preference);
                for (pref, name) in [
                    (egui::ThemePreference::Light, "Light"),
                    (egui::ThemePreference::Dark, "Dark"),
                    (egui::ThemePreference::System, "Follow the system"),
                ] {
                    if ui.radio(now == pref, name).clicked() {
                        ui.ctx().set_theme(pref);
                        save_theme(pref);
                    }
                }
            });
        });
        if new {
            self.new_project();
        }
        if open {
            if let Some(path) = self.file_dialog().set_title("Open project").pick_file() {
                self.open(path);
            }
        }
        if save {
            if self.file_bound {
                self.save_to(PathBuf::from(self.file_path.trim()));
            } else {
                self.save_as();
            }
        }
        if save_as {
            self.save_as();
        }
        if library {
            self.library.open = !self.library.open;
        }
        if exit {
            self.autosave();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// File > New project: keeps the current work (saved to its file, or to the auto-save file), then starts
    /// again from the default requirements with no file and no name.
    fn new_project(&mut self) {
        self.autosave();
        let kept = if self.file_bound { "its file" } else { "autosave.opd" };
        self.reset_to_defaults();
        self.file_msg = format!("New project (the previous one is kept in {kept})");
    }

    /// The default requirements, no name, no file, tab 1 (the part of New project that does not save).
    fn reset_to_defaults(&mut self) {
        let fresh = App::with_db(self.data_dir.clone(), self.db.clone()).to_project();
        self.apply_project(fresh);
        self.name.clear();
        self.file_path = project::default_path().display().to_string();
        self.file_bound = false;
        self.baseline = None;
        self.tab = Tab::Requirements;
    }

    /// Project row: the name, the file and what happened last (the commands are in the File menu).
    fn file_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Project");
            ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("name").desired_width(180.0))
                .help("Project name, shown in the report and offered as the file name");
            let file = if self.file_bound { self.file_path.clone() } else { "no file yet (auto-save: autosave.opd)".into() };
            ui.weak(file).help("The project is also saved automatically whenever you change tab, and when the app closes");
            let colour = if self.file_msg.starts_with("Not") || self.file_msg.contains("but:") { egui::Color32::RED } else { ui.visuals().weak_text_color() };
            ui.colored_label(colour, &self.file_msg);
        });
    }

    /// File dialog in the project's folder, offering a file name from the project name.
    fn file_dialog(&self) -> rfd::FileDialog {
        let current = PathBuf::from(self.file_path.trim());
        let dir = current.parent().filter(|d| d.is_dir()).map(PathBuf::from).unwrap_or_else(project::default_dir);
        let name = self.name.trim();
        let stem = if name.is_empty() { "design".to_string() } else { name.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_") };
        rfd::FileDialog::new()
            .add_filter("Open Power Designer project", &[project::EXT, "json"])
            .set_directory(dir)
            .set_file_name(format!("{stem}.{}", project::EXT))
    }

    fn open(&mut self, path: PathBuf) {
        self.file_msg = match project::load(&path) {
            Ok(p) => {
                let notes = self.apply_project(p);
                self.file_path = path.display().to_string();
                self.file_bound = true;
                self.baseline = Some(self.to_project());
                if notes.is_empty() { format!("Opened {}", path.display()) } else { format!("Opened, but: {}", notes.join(" ")) }
            }
            Err(e) => format!("Not opened: {e}"),
        };
    }

    fn save_as(&mut self) {
        if let Some(path) = self.file_dialog().set_title("Save project as").save_file() {
            self.save_to(project::with_ext(path));
        }
    }

    fn save_to(&mut self, path: PathBuf) {
        self.file_msg = match project::save(&path, &self.to_project()) {
            Ok(()) => {
                self.file_path = path.display().to_string();
                self.file_bound = true;
                self.baseline = Some(self.to_project());
                format!("Saved {}", path.display())
            }
            Err(e) => format!("Not saved: {e}"),
        };
    }

    /// Save without asking: to the project's file, or to the auto-save file when it has none yet.
    fn autosave(&mut self) {
        let path = if self.file_bound { PathBuf::from(self.file_path.trim()) } else { project::autosave_path() };
        let now = self.to_project();
        if self.file_bound && self.baseline.as_ref() == Some(&now) {
            return;
        }
        self.file_msg = match project::save(&path, &now) {
            Ok(()) => {
                if self.file_bound {
                    self.baseline = Some(now);
                }
                format!("Auto-saved {}", path.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()))
            }
            Err(e) => format!("Not auto-saved: {e}"),
        };
    }

    fn summary_bar(&self, ui: &mut egui::Ui) {
        if self.topology.family() == Family::Pfc {
            let r = &self.pfc.req;
            let problems = self.pfc_problems().len() + self.pfc_ind_problems().len() + self.pfc_switching_problems().len() + self.pfc_caps_problems().len() + self.pfc_losses_problems().len() + self.pfc_control_problems().len() + self.pfc_emi_problems().len();
            ui.horizontal_wrapped(|ui| {
                ui.strong(self.topology.name());
                ui.separator();
                ui.label(format!("Line {}–{} V, {} Hz", r.vac_min, r.vac_max, r.f_line));
                ui.separator();
                ui.label(format!("Bus {} V / {}", r.vout, eng(r.pout, "W")));
                ui.separator();
                ui.label(format!("fsw {}", eng(r.fsw, "Hz")));
                ui.separator();
                if problems == 0 {
                    ui.colored_label(Status::Done.mark().1, "no open problems");
                } else {
                    ui.colored_label(Status::Problems.mark().1, format!("{problems} open problem(s)"));
                }
            });
            return;
        }
        let s = &self.spec;
        let sign = if matches!(self.topology, Topology::InvertingBuckBoost | Topology::Cuk) { "−" } else { "" };
        let outs = s.outputs.iter().map(|o| format!("{sign}{} V / {}", o.vout, eng(o.iout, "A"))).collect::<Vec<_>>().join(", ");
        // The red errors on tab 1 count too (the other tabs stay quiet while the requirements are bad).
        let problems = self.requirement_errors().len() + if self.topology.family() == Family::Sepic {
            self.requirement_warnings().len() + self.sepic_problems().len() + self.sepic_ind_problems().len() + self.sepic_switching_problems().len() + self.sepic_caps_problems().len() + self.sepic_losses_problems().len() + self.sepic_control_problems().len() + self.sepic_emi_problems().len()
        } else if self.topology.family() == Family::Llc {
            self.requirement_warnings().len() + self.llc_problems().len() + self.llc_magnetics_problems().len() + self.llc_switching_problems().len() + self.llc_caps_problems().len() + self.llc_losses_problems().len() + self.llc_control_problems().len() + self.llc_emi_problems().len()
        } else if self.topology.family() == Family::Bridge {
            self.requirement_warnings().len() + self.bridge_problems().len() + self.bridge_magnetics_problems().len() + self.bridge_switching_problems().len() + self.bridge_caps_problems().len() + self.bridge_losses_problems().len() + self.bridge_control_problems().len() + self.bridge_emi_problems().len()
        } else if self.topology.family() == Family::Forward {
            self.requirement_warnings().len() + self.fwd_problems().len() + self.fwd_magnetics_problems().len() + self.fwd_switching_problems().len() + self.fwd_caps_problems().len() + self.fwd_losses_problems().len() + self.fwd_control_problems().len() + self.fwd_emi_problems().len()
        } else if self.topology.family() == Family::Flyback {
            self.stage_problems().len() + self.mag_problems().len() + self.switching_problems().len() + self.rect_problems().len() + self.losses_problems().len() + self.caps_problems().len() + self.control_problems().len() + self.emi_problems().len()
        } else {
            self.requirement_warnings().len() + self.ni_problems().len() + self.ind_problems().len() + self.ni_switching_problems().len() + self.ni_caps_problems().len() + self.ni_losses_problems().len() + self.ni_control_problems().len() + self.ni_emi_problems().len()
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong(self.topology.name());
            ui.separator();
            ui.label(format!("Vin {}–{} V", s.vin_min, s.vin_max));
            ui.separator();
            ui.label(format!("Outputs: {outs}"));
            ui.separator();
            ui.label(format!("fsw {}", eng(s.fsw, "Hz")));
            ui.separator();
            if problems == 0 {
                ui.colored_label(Status::Done.mark().1, "no open problems");
            } else {
                ui.colored_label(Status::Problems.mark().1, format!("{problems} open problem(s)"));
            }
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (k, tab) in Tab::ALL.into_iter().enumerate() {
                let status = self.status(tab);
                let (mark, colour) = status.mark();
                let mut job = egui::text::LayoutJob::default();
                let style = ui.style().clone();
                egui::RichText::new(format!("{mark} ")).color(colour).append_to(
                    &mut job, &style, egui::FontSelection::Default, egui::Align::Center);
                let mut name = egui::RichText::new(format!("{} {}", k + 1, tab.title()));
                if status == Status::NotStarted {
                    name = name.color(colour);
                }
                name.append_to(&mut job, &style, egui::FontSelection::Default, egui::Align::Center);
                ui.selectable_value(&mut self.tab, tab, job);
            }
        });
    }

    /// Choose the topology, with the starting values that suit it.
    fn set_topology(&mut self, t: Topology) {
        let previous = self.topology.family();
        let was_ps = self.topology == Topology::PhaseShiftedFullBridge;
        // Requirements nobody has edited are the previous topology's example: load the new one's (`starting`).
        // The PFC stage has its own and leaves these alone.
        if t.family() != Family::Pfc && Topology::ALL.iter().any(|&x| self.spec == starting::spec(x)) {
            self.spec = starting::spec(t);
            (self.vin, self.load) = (self.spec.vin_min, 1.0);
            // Capacitor banks sized for another example's voltages would be flagged: start from the suggestion again.
            match t.family() {
                Family::NonIsolated => self.ni_caps = None,
                Family::Sepic => self.sepic_caps = None,
                Family::Forward => self.fwd_caps = None,
                Family::Bridge => {
                    self.bridge_caps = None;
                    // The full bridge's example has a blocking capacitor: without one (or current-mode control, which tab 2 does not know of) a pulse mismatch saturates the core.
                    self.bridge.c_block = (t == Topology::FullBridge).then_some(10e-6);
                }
                Family::Llc => self.llc_caps = None,
                Family::Flyback | Family::Pfc => {}
            }
        }
        if t == Topology::BoostPfc && self.pfc.req == Default::default() {
            self.pfc.req = starting::pfc();
            self.pfc_caps = None;
        }
        self.topology = t;
        // The phase-shifted bridge reads the leakage field as its series inductance Lk and the node capacitance as C_eq, with
        // other dead time and no current doubler: start from its own values on the way in, the hard-switched ones on the way out.
        if let (true, Some(v)) = (was_ps != (t == Topology::PhaseShiftedFullBridge), t.bridge_variant()) {
            let st = opd_core::bridge::Spec::starter(v, self.bridge.secondary);
            (self.bridge.dead_time, self.bridge.l_leak, self.bridge.c_node) = (st.dead_time, st.l_leak, st.c_node);
            self.bridge.follow = true;
        }
        // A bridge stage's max duty per switch (at most 50 % less the dead time) when coming from another family.
        if let Some(v) = t.bridge_variant() {
            if previous != Family::Bridge {
                self.spec.dmax = v.default_dmax();
            }
        }
        // A max duty that suits the forward stage chosen (about 50 % at most with a reset winding or two
        // switches; more with an active clamp).
        if let Some(v) = t.forward_variant() {
            let clamp = v == opd_core::forward::Variant::ActiveClamp;
            if clamp != (self.spec.dmax > 0.5) {
                self.spec.dmax = v.default_dmax();
            }
        }
    }

    fn topology_card(&mut self, ui: &mut egui::Ui) {
        ui.heading("Topology");
        ui.label("Suggestion from the requirements: planned.");
        ui.weak("Picking a topology loads its example requirements, until you change one.");
        ui.add_space(4.0);
        // Two groups: no galvanic isolation (one inductor, input and output share a ground) and isolated
        // (a transformer between input and output).
        for (isolated, title) in [(false, "Non-isolated"), (true, "Isolated")] {
            ui.add_space(2.0);
            ui.label(egui::RichText::new(title).strong());
            for t in Topology::ALL.into_iter().filter(|t| t.isolated() == isolated) {
                let text = format!("{} ({})", t.name(), t.description());
                if ui.radio(self.topology == t, text).clicked() && self.topology != t {
                    self.set_topology(t);
                }
            }
            if !isolated {
                for t in ["Interleaved PFC", "Three-phase PFC"] {
                    ui.add_enabled(false, egui::RadioButton::new(false, format!("{t} (planned)")));
                }
            }
        }
        if self.topology.family() == Family::Forward {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 0),
                "Being built (slice 3): the power stage (tab 2), transformer and output inductor (tab 3), switches and rectifiers (tab 4), capacitors (tab 5), losses (tab 6), control (tab 7), EMI and input filter (tab 8) and the report with the LTspice export (tab 9) are done.",
            );
        }
        if self.topology.family() == Family::Sepic {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 0),
                "Being built (slice 6): tabs 1-4 are done (requirements, power stage with separate or coupled inductors and the coupling capacitor, the inductors on ferrite cores, the switch and diode, the capacitors, the losses, the control loop, the EMI filter, the report).",
            );
        }
        if self.topology.family() == Family::Pfc {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 0),
                "Slice 4: tabs 1-9 are done (requirements to report, with the LTspice export).",
            );
        }
        if self.topology.family() == Family::Bridge {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 0),
                "Being built (slice 5): the power stage (tab 2), the transformer with the output inductor (tab 3), the switches and rectifiers (tab 4), the capacitors (tab 5), the losses (tab 6), the control loop (tab 7), the EMI and input filter (tab 8) and the report (tab 9; the LTspice export follows) are done.",
            );
        }
        if self.topology.family() == Family::Llc {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 0),
                "Slice 9: tabs 1-9 are done (requirements to report, with the LTspice export).",
            );
        }
    }

    /// Tabs 2-9 for a topology whose step is not built yet.
    fn not_built_yet(&self, ui: &mut egui::Ui, tab: Tab) {
        ui.heading(tab.title());
        if self.topology.family() == Family::Bridge {
            ui.label(format!(
                "Not built for the {} yet. Slice 5 builds the bridge family tab by tab: the power stage (tab 2) and the \
                 transformer with the output inductor (tab 3), the switches and rectifiers (tab 4), the capacitors (tab 5) and the losses (tab 6) are done; \
                 control (tab 7), EMI (tab 8) and the report (tab 9) follow.",
                self.topology.name().to_lowercase()
            ));
            return;
        }
        if self.topology.family() == Family::Pfc {
            ui.label("Not built for the boost PFC yet.");
            return;
        }
        if self.topology.family() == Family::Llc {
            ui.label(format!(
                "Not built for the {} yet.",
                self.topology.name().to_lowercase()
            ));
            return;
        }
        if self.topology.family() == Family::Sepic {
            ui.label("Not built for the SEPIC yet. Slice 6 builds it tab by tab: the power stage (tab 2), the inductors (tab 3), the switch and diode (tab 4), the capacitors (tab 5), the losses (tab 6), the control loop (tab 7), the EMI filter (tab 8) and the report with the LTspice export (tab 9) are done.");
            return;
        }
        ui.label(format!(
            "Not built for the {} yet. Slice 3 builds the forward family tab by tab: the power stage (tab 2), transformer and \
             output inductor (tab 3), switches and rectifiers (tab 4), capacitors \
             (tab 5), losses (tab 6), control (tab 7), EMI (tab 8) and the report (tab 9) are done.",
            self.topology.name().to_lowercase()
        ));
        ui.label("The flyback and the buck / boost family have every tab.");
    }
}

impl App {
    /// One frame of the whole app.
    fn frame_ui(&mut self, ui: &mut egui::Ui) {
        self.conform_derating();
        // Upstream changes (requirements, target design) flow into the magnetics before anything is drawn.
        let family = self.topology.family();
        let flyback = family == Family::Flyback;
        if family == Family::Forward {
            self.sync_fwd();
            self.sync_fwd_xf();
            self.sync_ind();
            let _ = self.fwd_refresh_feedback_settled(ui.ctx());
            self.sync_fwd_control();
            self.sync_fwd_emi();
        }
        if family == Family::Sepic {
            self.sync_sepic();
            self.sync_sepic_ind();
            self.sync_sepic_control();
            self.sync_sepic_damper();
            self.sync_sepic_emi();
        }
        if family == Family::Pfc {
            self.sync_pfc();
            self.sync_pfc_ind();
        }
        if family == Family::Llc {
            self.sync_llc();
            self.sync_llc_xf();
            let _ = self.llc_refresh_feedback_settled(ui.ctx());
            self.sync_llc_control();
            self.sync_llc_emi();
        }
        if family == Family::Bridge {
            self.sync_bridge();
            self.sync_bridge_xf();
            self.sync_ind();
            let _ = self.bridge_refresh_feedback_settled(ui.ctx());
            self.sync_bridge_control();
            self.sync_bridge_emi();
        }
        if family == Family::NonIsolated {
            self.sync_ni();
            self.sync_ind();
            let _ = self.ni_refresh_feedback_settled(ui.ctx());
            self.sync_ni_control();
            self.sync_ni_emi();
        }
        if flyback && self.requirements_ok() {
            let fed = self.fed(self.spec.clone());
            if let Ok(m) = &mut self.mag {
                m.sync(&fed, &self.design);
            }
            self.sync_leakage();
            self.sync_rectifiers();
            self.caps.outputs.resize_with(self.spec.outputs.len(), opd_core::capacitors::Build::output_bank);
            self.sync_control();
            self.refresh_feedback_settled(ui.ctx());
            self.sync_emi();
        }
        egui::Panel::top("workflow").show(ui, |ui| {
            self.menu_bar(ui);
            self.file_bar(ui);
            ui.separator();
            self.summary_bar(ui);
            ui.separator();
            let before = self.tab;
            self.tab_bar(ui);
            if self.tab != before {
                self.autosave();
            }
            ui.add_space(2.0);
        });
        help::panel(ui, self.tab);
        egui::CentralPanel::default().show(ui, |ui| {
            // Only the result tables need horizontal scrolling; elsewhere text must wrap.
            if family == Family::Pfc && self.tab != Tab::Requirements {
                if self.tab == Tab::PowerStage {
                    egui::ScrollArea::both().show(ui, |ui| self.pfc_stage_tab(ui));
                } else if self.tab == Tab::Magnetics {
                    egui::ScrollArea::both().show(ui, |ui| self.pfc_inductor_tab(ui));
                } else if self.tab == Tab::Switching {
                    egui::ScrollArea::vertical().show(ui, |ui| self.pfc_switching_tab(ui));
                } else if self.tab == Tab::Capacitors {
                    egui::ScrollArea::both().show(ui, |ui| self.pfc_caps_tab(ui));
                } else if self.tab == Tab::Losses {
                    egui::ScrollArea::both().show(ui, |ui| self.pfc_losses_tab(ui));
                } else if self.tab == Tab::Control {
                    egui::ScrollArea::both().show(ui, |ui| self.pfc_control_tab(ui));
                } else if self.tab == Tab::Emi {
                    egui::ScrollArea::both().show(ui, |ui| self.pfc_emi_tab(ui));
                } else if self.tab == Tab::Report {
                    egui::ScrollArea::vertical().show(ui, |ui| self.report_tab(ui));
                } else {
                    self.not_built_yet(ui, self.tab);
                }
                return;
            }
            if family == Family::Sepic && self.tab == Tab::PowerStage {
                egui::ScrollArea::both().show(ui, |ui| self.sepic_stage_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Magnetics {
                egui::ScrollArea::both().show(ui, |ui| self.sepic_inductor_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Switching {
                egui::ScrollArea::vertical().show(ui, |ui| self.sepic_switching_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Capacitors {
                egui::ScrollArea::vertical().show(ui, |ui| self.sepic_caps_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Losses {
                egui::ScrollArea::vertical().show(ui, |ui| self.sepic_losses_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Control {
                egui::ScrollArea::vertical().show(ui, |ui| self.sepic_control_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Emi {
                egui::ScrollArea::vertical().show(ui, |ui| self.sepic_emi_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab == Tab::Report {
                egui::ScrollArea::vertical().show(ui, |ui| self.report_tab(ui));
                return;
            }
            if family == Family::Sepic && self.tab != Tab::Requirements {
                self.not_built_yet(ui, self.tab);
                return;
            }
            if family == Family::Llc && self.tab == Tab::PowerStage {
                egui::ScrollArea::both().show(ui, |ui| self.llc_stage_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Magnetics {
                egui::ScrollArea::both().show(ui, |ui| self.llc_magnetics_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Switching {
                egui::ScrollArea::both().show(ui, |ui| self.llc_switching_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Capacitors {
                egui::ScrollArea::vertical().show(ui, |ui| self.llc_caps_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Losses {
                egui::ScrollArea::vertical().show(ui, |ui| self.llc_losses_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Control {
                egui::ScrollArea::vertical().show(ui, |ui| self.llc_control_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Emi {
                egui::ScrollArea::vertical().show(ui, |ui| self.llc_emi_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab == Tab::Report {
                egui::ScrollArea::vertical().show(ui, |ui| self.report_tab(ui));
                return;
            }
            if family == Family::Llc && self.tab != Tab::Requirements {
                self.not_built_yet(ui, self.tab);
                return;
            }
            if family == Family::Bridge && self.tab == Tab::PowerStage {
                egui::ScrollArea::both().show(ui, |ui| self.bridge_stage_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Magnetics {
                egui::ScrollArea::both().show(ui, |ui| self.bridge_magnetics_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Switching {
                egui::ScrollArea::both().show(ui, |ui| self.bridge_switching_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Capacitors {
                egui::ScrollArea::vertical().show(ui, |ui| self.bridge_caps_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Losses {
                egui::ScrollArea::vertical().show(ui, |ui| self.bridge_losses_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Control {
                egui::ScrollArea::vertical().show(ui, |ui| self.bridge_control_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Emi {
                egui::ScrollArea::vertical().show(ui, |ui| self.bridge_emi_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab == Tab::Report {
                egui::ScrollArea::vertical().show(ui, |ui| self.report_tab(ui));
                return;
            }
            if family == Family::Bridge && self.tab != Tab::Requirements {
                self.not_built_yet(ui, self.tab);
                return;
            }
            if family == Family::Forward && self.tab == Tab::PowerStage {
                egui::ScrollArea::both().show(ui, |ui| self.fwd_stage_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Magnetics {
                egui::ScrollArea::both().show(ui, |ui| self.fwd_magnetics_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Switching {
                egui::ScrollArea::vertical().show(ui, |ui| self.fwd_switching_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Capacitors {
                egui::ScrollArea::vertical().show(ui, |ui| self.fwd_caps_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Losses {
                egui::ScrollArea::vertical().show(ui, |ui| self.fwd_losses_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Control {
                egui::ScrollArea::vertical().show(ui, |ui| self.fwd_control_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Emi {
                egui::ScrollArea::vertical().show(ui, |ui| self.fwd_emi_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab == Tab::Report {
                egui::ScrollArea::vertical().show(ui, |ui| self.report_tab(ui));
                return;
            }
            if family == Family::Forward && self.tab != Tab::Requirements {
                self.not_built_yet(ui, self.tab);
                return;
            }
            if !flyback && self.tab == Tab::PowerStage {
                egui::ScrollArea::both().show(ui, |ui| self.ni_stage_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Magnetics {
                egui::ScrollArea::both().show(ui, |ui| self.inductor_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Switching {
                egui::ScrollArea::vertical().show(ui, |ui| self.ni_switching_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Capacitors {
                egui::ScrollArea::vertical().show(ui, |ui| self.ni_caps_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Losses {
                egui::ScrollArea::vertical().show(ui, |ui| self.ni_losses_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Control {
                egui::ScrollArea::vertical().show(ui, |ui| self.ni_control_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Emi {
                egui::ScrollArea::vertical().show(ui, |ui| self.ni_emi_tab(ui));
                return;
            }
            if !flyback && self.tab == Tab::Report {
                egui::ScrollArea::vertical().show(ui, |ui| self.report_tab(ui));
                return;
            }
            if !flyback && self.tab != Tab::Requirements {
                self.not_built_yet(ui, self.tab);
                return;
            }
            match self.tab {
                Tab::Requirements => egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.columns(2, |cols| {
                        self.requirements(&mut cols[0]);
                        self.topology_card(&mut cols[1]);
                    });
                    ui.separator();
                    self.derating_selector(ui);
                }),
                Tab::PowerStage => egui::ScrollArea::both().show(ui, |ui| {
                    ui.columns(2, |cols| {
                        self.design_panel(&mut cols[0]);
                        self.schematic_card(&mut cols[1]);
                    });
                    ui.separator();
                    self.operating_point(ui);
                    ui.add_space(8.0);
                    ui.small(
                        "Flyback, ideal coupling and equal secondary current shapes (design/flyback_multi_output.md). \
                         With the magnetics of tab 3 the operating point uses the as-built turns and Lp.",
                    );
                }),
                Tab::Magnetics => egui::ScrollArea::both().show(ui, |ui| self.magnetics_tab(ui)),
                Tab::Switching => egui::ScrollArea::both().show(ui, |ui| self.switching_tab(ui)),
                Tab::Capacitors => egui::ScrollArea::both().show(ui, |ui| self.caps_tab(ui)),
                Tab::Losses => egui::ScrollArea::both().show(ui, |ui| self.losses_tab(ui)),
                Tab::Control => egui::ScrollArea::both().show(ui, |ui| self.control_tab(ui)),
                Tab::Emi => egui::ScrollArea::both().show(ui, |ui| self.emi_tab(ui)),
                Tab::Report => egui::ScrollArea::both().show(ui, |ui| self.report_tab(ui)),
            };
        });
        self.library_window(ui.ctx());
        // Edits made while drawing: solve the losses again and draw once more with them.
        let refreshed = match family {
            Family::Flyback => flyback && self.requirements_ok() && self.refresh_feedback_settled(ui.ctx()),
            Family::Forward => self.fwd_refresh_feedback_settled(ui.ctx()),
            Family::NonIsolated => self.ni_refresh_feedback_settled(ui.ctx()),
            Family::Bridge => self.bridge_refresh_feedback_settled(ui.ctx()),
            Family::Pfc => false,
            Family::Llc => self.llc_refresh_feedback_settled(ui.ctx()),
            Family::Sepic => self.sepic_refresh_feedback_settled(ui.ctx()),
        };
        if refreshed {
            ui.ctx().request_repaint();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame_ui(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.autosave();
    }
}
