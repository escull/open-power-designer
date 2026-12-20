// SPDX-License-Identifier: GPL-3.0-or-later
//! Project files: one JSON file with everything the user chose. Cores and
//! materials are stored by name and looked up in the user's library on opening, so a project file never
//! carries vendor data; FETs are stored with their values (they may be the user's own parts).

use std::fs;
use std::path::{Path, PathBuf};

use opd_core::budget::Thermal;
use opd_core::flyback::{Design, Spec};
use opd_core::magnetics::Wire;
use opd_core::switching as sw;
use serde::{Deserialize, Serialize};

use crate::switching_tab::LeakSource;
use crate::{App, Tab};

/// Written into every file, checked on opening.
const FORMAT: &str = "open-power-designer project";
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: String,
    pub version: u32,
    /// Project name (shown in the report). Added later: missing (empty) in older files.
    #[serde(default)]
    pub name: String,
    /// Added 2026-10-24 (slice 2): older files are flybacks.
    #[serde(default)]
    pub topology: opd_core::topology::Topology,
    /// The non-isolated stage's inductance (added 2026-10-24).
    #[serde(default)]
    pub ni: crate::stage_ni_tab::NiDesign,
    /// The SEPIC's inductors and coupling capacitor (tab 2; added 2026-11-03, slice 6).
    #[serde(default)]
    pub sepic: crate::stage_sepic_tab::SepicDesign,
    /// The SEPIC's inductors on ferrite cores (tab 3; added 2026-11-03): L1 and L2, or the one coupled inductor, and
    /// the coupled inductor's second winding.
    #[serde(default)]
    pub sepic_inductors: Vec<InductorFile>,
    #[serde(default)]
    pub sepic_wire2: Option<Wire>,
    /// The SEPIC's FET and diode (tab 4; added 2026-11-03); missing: the made-up starting parts.
    #[serde(default)]
    pub sepic_switching: Option<opd_core::ni_switching::Build>,
    /// The SEPIC's capacitor banks (tab 5; added 2026-11-03); missing: the starting banks.
    #[serde(default)]
    pub sepic_capacitors: Option<opd_core::sepic_capacitors::Build>,
    /// The SEPIC's control loop (tab 7; added 2026-11-03); missing: the suggestion.
    #[serde(default)]
    pub sepic_control: Option<opd_core::ni_control::Build>,
    #[serde(default = "yes")]
    pub sepic_control_follow: bool,
    /// The SEPIC's input filter and emissions (tab 8; added 2026-11-03); missing: the starting filter.
    #[serde(default)]
    pub sepic_emi: Option<opd_core::ni_emi::Build>,
    #[serde(default = "yes")]
    pub sepic_emi_follow: bool,
    /// The boost PFC's requirements and inductance (tabs 1-2; added 2026-10-30, slice 4).
    #[serde(default)]
    pub pfc: crate::stage_pfc_tab::PfcDesign,
    /// The boost PFC's FET, diode and bridge (added 2026-10-30); missing: the made-up starting parts.
    #[serde(default)]
    pub pfc_switching: Option<opd_core::pfc_switching::Build>,
    /// The boost PFC's bus capacitor bank (added 2026-10-30); missing: the made-up starting bank.
    #[serde(default)]
    pub pfc_capacitors: Option<opd_core::pfc_capacitors::Build>,
    /// The boost PFC's control loops (added 2026-10-30); missing: the suggestion.
    #[serde(default)]
    pub pfc_control: Option<opd_core::pfc_control::Build>,
    #[serde(default = "yes")]
    pub pfc_control_follow: bool,
    /// The boost PFC's AC line filter (tab 8, added 2026-10-31); missing: the starting filter.
    #[serde(default)]
    pub pfc_emi: Option<opd_core::pfc_emi::Build>,
    #[serde(default = "yes")]
    pub pfc_emi_follow: bool,
    /// The forward stage's design (tab 2; added 2026-10-25, slice 3).
    #[serde(default)]
    pub fwd: crate::stage_fwd_tab::FwdDesign,
    /// The bridge stage's design (tab 2; added 2026-11-01, slice 5).
    #[serde(default)]
    pub bridge: crate::stage_bridge_tab::BridgeDesign,
    /// The LLC stage's transformer and tank (tab 2; added 2026-11-05, slice 9).
    #[serde(default)]
    pub llc: crate::stage_llc_tab::LlcDesign,
    /// The LLC switches and rectifiers (tab 4), the transformer, separate resonant inductor and measured leakage (tab 3; added 2026-11-05).
    #[serde(default)]
    pub llc_switching: Option<opd_core::llc_switching::Build>,
    /// The LLC capacitor banks (tab 5; added 2026-11-05); missing: the starting banks.
    #[serde(default)]
    pub llc_capacitors: Option<opd_core::llc_capacitors::Build>,
    /// The LLC control loop (tab 7; added 2026-11-05); missing: the suggestion.
    #[serde(default)]
    pub llc_control: Option<opd_core::llc_control::Build>,
    #[serde(default = "yes")]
    pub llc_control_follow: bool,
    /// The LLC input filter and emissions (tab 8; added 2026-11-05).
    #[serde(default)]
    pub llc_emi: Option<opd_core::ni_emi::Build>,
    #[serde(default = "yes")]
    pub llc_emi_follow: bool,
    #[serde(default)]
    pub llc_transformer: Option<MagneticsFile>,
    #[serde(default)]
    pub llc_res_inductor: Option<MagneticsFile>,
    #[serde(default)]
    pub llc_leak_measured: Option<f64>,
    #[serde(default = "yes")]
    pub llc_res_on: bool,
    /// The bridge family's input filter and emissions (tab 8, added 2026-11-01).
    #[serde(default)]
    pub bridge_emi: Option<opd_core::ni_emi::Build>,
    #[serde(default = "yes")]
    pub bridge_emi_follow: bool,
    /// The bridge family's control loop (tab 7, added 2026-11-01).
    #[serde(default)]
    pub bridge_control: Option<opd_core::ni_control::Build>,
    #[serde(default = "yes")]
    pub bridge_control_follow: bool,
    #[serde(default)]
    pub bridge_control_own_d_max: bool,
    #[serde(default)]
    pub bridge_control_own_mode: bool,
    /// The bridge family's capacitor banks (tab 5, added 2026-11-01); missing: the starting banks.
    #[serde(default)]
    pub bridge_capacitors: Option<opd_core::bridge_capacitors::Build>,
    /// The bridge family's switches and rectifiers (tab 4, added 2026-11-01); missing: the made-up starting parts.
    #[serde(default)]
    pub bridge_switching: Option<opd_core::bridge_switching::Build>,
    /// The bridge transformer (tab 3, added 2026-11-01, slice 5).
    #[serde(default)]
    pub bridge_transformer: Option<MagneticsFile>,
    /// The forward transformer (tab 3, added 2026-10-25) and the remanence it is designed with.
    #[serde(default)]
    pub fwd_transformer: Option<MagneticsFile>,
    #[serde(default)]
    pub fwd_b_rem: Option<f64>,
    /// The forward family's switches, reset part and output rectifiers (tab 4, added 2026-10-25); missing: the
    /// made-up starting parts.
    #[serde(default)]
    pub fwd_switching: Option<opd_core::fwd_switching::Build>,
    /// The forward family's capacitor banks (tab 5, added 2026-10-26); missing: the starting banks.
    #[serde(default)]
    pub fwd_capacitors: Option<opd_core::fwd_capacitors::Build>,
    /// The forward family's thermal paths of the freewheeling rectifier and the reset part (tab 6, added
    /// 2026-10-26); missing: the starting guesses.
    #[serde(default)]
    pub fwd_paths: opd_core::fwd_budget::Paths,
    /// The forward family's control loop (tab 7, added 2026-10-26), whether it follows the suggestions and whether
    /// the controller's largest duty was typed; missing: the starting values.
    #[serde(default)]
    pub fwd_control: Option<opd_core::ni_control::Build>,
    #[serde(default = "yes")]
    pub fwd_control_follow: bool,
    #[serde(default)]
    pub fwd_control_own_d_max: bool,
    /// Whether tab 7's mode was chosen (else it follows the stage) and the controller's volt-second clamp (added
    /// 2026-10-26).
    #[serde(default)]
    pub fwd_control_own_mode: bool,
    #[serde(default = "yes")]
    pub fwd_control_vs_clamp: bool,
    /// The forward family's input filter (tab 8, added 2026-10-26) and whether it follows the suggestions.
    #[serde(default)]
    pub fwd_emi: Option<opd_core::ni_emi::Build>,
    #[serde(default = "yes")]
    pub fwd_emi_follow: bool,
    /// The non-isolated stage's inductor (added 2026-10-24).
    #[serde(default)]
    pub inductor: Option<InductorFile>,
    /// Off-the-shelf inductor instead (added 2026-10-24), with the part's values.
    #[serde(default)]
    pub inductor_part: crate::inductor_part_tab::PartChoice,
    /// Powder-core design instead (added 2026-10-25), with the core's and material's values.
    #[serde(default)]
    pub inductor_powder: crate::inductor_powder_tab::PowderChoice,
    /// The non-isolated stage's switch and rectifier (added 2026-10-25); missing: the made-up starting parts.
    #[serde(default)]
    pub ni_switching: Option<opd_core::ni_switching::Build>,
    /// The non-isolated stage's capacitor banks (added 2026-10-25); missing: the starting banks.
    #[serde(default)]
    pub ni_capacitors: Option<opd_core::ni_capacitors::Build>,
    /// The non-isolated stage's control loop (added 2026-10-25) and whether it follows the suggestions.
    #[serde(default)]
    pub ni_control: Option<opd_core::ni_control::Build>,
    #[serde(default = "yes")]
    pub ni_control_follow: bool,
    /// The non-isolated stage's input filter (added 2026-10-25) and whether it follows the suggestions.
    #[serde(default)]
    pub ni_emi: Option<opd_core::ni_emi::Build>,
    #[serde(default = "yes")]
    pub ni_emi_follow: bool,
    /// Workflow tab number (1-9) that was open.
    pub tab: usize,
    /// The project-wide derating level (tab 1); missing in older files (the boxes keep their own values).
    #[serde(default)]
    pub derating: Option<f64>,
    pub spec: Spec,
    pub design: Design,
    pub vin: f64,
    pub load: f64,
    pub magnetics: Option<MagneticsFile>,
    pub switching: SwitchingFile,
    /// Added after version 1 files existed: missing in older files, then the defaults.
    #[serde(default)]
    pub thermal: Thermal,
    /// Added later too: missing in older files, then the app keeps its own banks.
    #[serde(default)]
    pub capacitors: Option<opd_core::capacitors::Build>,
    /// Added later too: missing (empty) in older files, then a diode at Vf per output.
    #[serde(default)]
    pub rectifiers: Vec<opd_core::rectifier::Rectifier>,
    /// Added later too: older files had one-pass losses; they open with the feedback on (the app default).
    #[serde(default = "yes")]
    pub feedback: bool,
    /// Added later too: missing in older files, then the app's starting loop (following the suggestions).
    #[serde(default)]
    pub control: Option<opd_core::control::Build>,
    #[serde(default = "yes")]
    pub control_follow: bool,
    /// Added later too: missing in older files, then the app's starting filter (following the suggestions).
    #[serde(default)]
    pub emi: Option<opd_core::emi::Build>,
    #[serde(default = "yes")]
    pub emi_follow: bool,
}

fn yes() -> bool {
    true
}

/// The transformer build, with the core and material by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MagneticsFile {
    pub core_family: String,
    pub core_size: String,
    pub material: String,
    pub ambient: f64,
    pub rise_max: f64,
    pub creepage: f64,
    pub insulation: f64,
    pub bpk_max: f64,
    pub gap: f64,
    /// Added 2026-10-24: older files had no minimum (0 keeps their turns).
    #[serde(default)]
    pub min_gap: f64,
    pub primary: Wire,
    pub secondaries: Vec<Wire>,
    pub split: bool,
    pub follow: bool,
    /// B peak limit follows the suggestion (added 2026-10-24: older files keep their saved limit).
    #[serde(default)]
    pub bpk_auto: bool,
    /// Core-loss budget as a share of the output power (added 2026-10-24).
    #[serde(default = "core_of_power")]
    pub core_of_power: f64,
}

/// The inductor build of the non-isolated stages, with the core and material by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InductorFile {
    pub core_family: String,
    pub core_size: String,
    pub material: String,
    pub ambient: f64,
    pub rise_max: f64,
    pub bpk_max: f64,
    pub gap: f64,
    pub min_gap: f64,
    pub wire: Wire,
    pub follow: bool,
    pub bpk_auto: bool,
    pub core_of_power: f64,
}

impl InductorFile {
    pub(crate) fn of(i: &crate::inductor_tab::Inductor) -> Self {
        let b = &i.build;
        InductorFile {
            core_family: b.core.family.clone(),
            core_size: b.core.size.clone(),
            material: b.material.name.clone(),
            ambient: b.ambient,
            rise_max: b.rise_max,
            bpk_max: b.bpk_max,
            gap: b.gap,
            min_gap: b.min_gap,
            wire: b.primary,
            follow: i.follow,
            bpk_auto: i.bpk_auto,
            core_of_power: i.core_of_power,
        }
    }

    /// Put this inductor on `i`; false when the core or material is not in the library.
    pub(crate) fn apply(&self, lib: &opd_core::library::Library, i: &mut crate::inductor_tab::Inductor) -> bool {
        let core = lib.cores.iter().find(|c| c.size == self.core_size && c.family == self.core_family).cloned();
        let (Some(core), Some(material)) = (core, lib.material(&self.material).cloned()) else { return false };
        i.family = core.family.clone();
        let b = &mut i.build;
        b.core = core;
        b.material = material;
        (b.ambient, b.rise_max, b.bpk_max, b.gap, b.min_gap, b.primary) = (self.ambient, self.rise_max, self.bpk_max, self.gap, self.min_gap, self.wire);
        (i.follow, i.bpk_auto, i.core_of_power) = (self.follow, self.bpk_auto, self.core_of_power);
        true
    }
}

impl MagneticsFile {
    pub(crate) fn of(b: &opd_core::magnetics::Build, follow: bool, bpk_auto: bool, core_of_power: f64) -> Self {
        MagneticsFile {
            core_family: b.core.family.clone(),
            core_size: b.core.size.clone(),
            material: b.material.name.clone(),
            ambient: b.ambient,
            rise_max: b.rise_max,
            creepage: b.creepage,
            insulation: b.insulation,
            bpk_max: b.bpk_max,
            gap: b.gap,
            min_gap: b.min_gap,
            primary: b.primary,
            secondaries: b.secondaries.clone(),
            split: b.split,
            follow,
            bpk_auto,
            core_of_power,
        }
    }

    /// Put the build into `b`, the core and material looked up in `lib`; false (and `b` untouched) when either is
    /// not there.
    pub(crate) fn apply(&self, lib: &opd_core::library::Library, b: &mut opd_core::magnetics::Build) -> bool {
        let core = lib.cores.iter().find(|c| c.size == self.core_size && c.family == self.core_family).cloned();
        let (Some(core), Some(material)) = (core, lib.material(&self.material).cloned()) else { return false };
        b.core = core;
        b.material = material;
        b.ambient = self.ambient;
        b.rise_max = self.rise_max;
        b.creepage = self.creepage;
        b.insulation = self.insulation;
        b.bpk_max = self.bpk_max;
        b.gap = self.gap;
        b.min_gap = self.min_gap;
        b.primary = self.primary;
        b.secondaries = self.secondaries.clone();
        b.split = self.split;
        true
    }
}

fn core_of_power() -> f64 {
    opd_core::magnetics::CORE_LOSS_OF_POWER
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwitchingFile {
    pub build: sw::Build,
    pub leak_source: LeakSource,
    pub leak_pct: f64,
    pub leak_measured: f64,
}

/// Project file extension (files saved before 2026-10-24 end in `.opd.json` and still open).
pub const EXT: &str = "opd";

/// The default project folder: `projects=` in `settings.txt`, else the program's folder (the portable `data` folder, or
/// `Documents\OpenPowerDesigner`; see `paths`).
pub fn default_dir() -> PathBuf {
    crate::paths::setting("projects").map(PathBuf::from).unwrap_or_else(crate::paths::root)
}

/// Where a project goes before the user has chosen a file: `Documents\OpenPowerDesigner\design.opd`.
pub fn default_path() -> PathBuf {
    default_dir().join(format!("design.{EXT}"))
}

/// Auto-save target while the project has no file of its own yet (opening or saving gives it one).
pub fn autosave_path() -> PathBuf {
    default_dir().join(format!("autosave.{EXT}"))
}

/// `path` with the project extension when it has none (a name typed in the save dialog without one).
pub fn with_ext(path: PathBuf) -> PathBuf {
    if path.extension().is_none() { path.with_extension(EXT) } else { path }
}

pub fn save(path: &Path, p: &Project) -> Result<(), String> {
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Write a temporary file first so a failed save never damages the old project.
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn load(path: &Path) -> Result<Project, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let p: Project = serde_json::from_str(&text).map_err(|e| format!("{}: not a project file ({e})", path.display()))?;
    if p.format != FORMAT {
        return Err(format!("{}: not an Open Power Designer project", path.display()));
    }
    if p.version > VERSION {
        return Err(format!("{}: made by a newer version (file version {}, this app {VERSION})", path.display(), p.version));
    }
    Ok(p)
}

impl App {
    pub(crate) fn to_project(&self) -> Project {
        let tab = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0) + 1;
        let magnetics = self.mag.as_ref().ok().map(|m| MagneticsFile::of(&m.build, m.follow, m.bpk_auto, m.core_of_power));
        let fwd_transformer = self.fwd_xf.as_ref().map(|x| MagneticsFile::of(&x.build, x.follow, x.bpk_auto, x.core_of_power));
        let bridge_transformer = self.bridge_xf.as_ref().map(|x| MagneticsFile::of(&x.build, x.follow, x.bpk_auto, x.core_of_power));
        let inductor = self.ind.as_ref().map(|i| {
            let b = &i.build;
            InductorFile {
                core_family: b.core.family.clone(),
                core_size: b.core.size.clone(),
                material: b.material.name.clone(),
                ambient: b.ambient,
                rise_max: b.rise_max,
                bpk_max: b.bpk_max,
                gap: b.gap,
                min_gap: b.min_gap,
                wire: b.primary,
                follow: i.follow,
                bpk_auto: i.bpk_auto,
                core_of_power: i.core_of_power,
            }
        });
        let s = &self.sw;
        Project {
            format: FORMAT.into(),
            version: VERSION,
            name: self.name.clone(),
            topology: self.topology,
            ni: self.ni.clone(),
            sepic: self.sepic.clone(),
            sepic_inductors: self.sepic_ind.iter().map(InductorFile::of).collect(),
            sepic_wire2: self.sepic_ind.first().and_then(|i| i.build.secondaries.first().copied()),
            sepic_switching: Some(self.sepic_sw.build.clone()),
            sepic_capacitors: self.sepic_caps.clone(),
            sepic_control: Some(self.sepic_ctl.build.clone()),
            sepic_control_follow: self.sepic_ctl.follow,
            sepic_emi: Some(self.sepic_emi.build.clone()),
            sepic_emi_follow: self.sepic_emi.follow,
            fwd: self.fwd.clone(),
            bridge: self.bridge.clone(),
            llc: self.llc.clone(),
            llc_switching: Some(self.llc_sw.build.clone()),
            llc_capacitors: self.llc_caps.clone(),
            llc_control: Some(self.llc_ctl.build.clone()),
            llc_control_follow: self.llc_ctl.follow,
            llc_emi: Some(self.llc_emi.build.clone()),
            llc_emi_follow: self.llc_emi.follow,
            llc_transformer: self.llc_xf.as_ref().map(|x| MagneticsFile::of(&x.build, x.follow, x.bpk_auto, x.core_of_power)),
            llc_res_inductor: self.llc_xf.as_ref().map(|x| MagneticsFile::of(&x.res, x.res_follow, x.res_bpk_auto, x.res_core_of_power)),
            llc_leak_measured: self.llc_xf.as_ref().and_then(|x| x.leak_measured),
            llc_res_on: self.llc_xf.as_ref().is_none_or(|x| x.res_on),
            pfc: self.pfc.clone(),
            pfc_switching: Some(self.pfc_sw.build.clone()),
            pfc_capacitors: self.pfc_caps.clone(),
            pfc_control: self.pfc_ctl.build.clone(),
            pfc_control_follow: self.pfc_ctl.follow,
            pfc_emi: Some(self.pfc_emi.build.clone()),
            pfc_emi_follow: self.pfc_emi.follow,
            fwd_b_rem: self.fwd_xf.as_ref().map(|x| x.b_rem),
            fwd_transformer,
            bridge_transformer,
            bridge_switching: Some(self.bridge_sw.build.clone()),
            bridge_capacitors: self.bridge_caps.clone(),
            bridge_control: Some(self.bridge_ctl.build.clone()),
            bridge_emi: Some(self.bridge_emi.build.clone()),
            bridge_emi_follow: self.bridge_emi.follow,
            bridge_control_follow: self.bridge_ctl.follow,
            bridge_control_own_d_max: self.bridge_ctl.own_d_max,
            bridge_control_own_mode: self.bridge_ctl.own_mode,
            fwd_switching: Some(self.fwd_sw.build.clone()),
            fwd_capacitors: self.fwd_caps.clone(),
            fwd_paths: self.fwd_paths.clone(),
            fwd_control: Some(self.fwd_ctl.build.clone()),
            fwd_control_follow: self.fwd_ctl.follow,
            fwd_control_own_d_max: self.fwd_ctl.own_d_max,
            fwd_control_own_mode: self.fwd_ctl.own_mode,
            fwd_control_vs_clamp: self.fwd_ctl.vs_clamp,
            fwd_emi: Some(self.fwd_emi.build.clone()),
            fwd_emi_follow: self.fwd_emi.follow,
            inductor,
            inductor_part: crate::inductor_part_tab::PartChoice { list: Vec::new(), ..self.ind_part.clone() },
            inductor_powder: self.ind_powder.saved(),
            ni_switching: Some(self.ni_sw.build.clone()),
            ni_capacitors: self.ni_caps.clone(),
            ni_control: Some(self.ni_ctl.build.clone()),
            ni_control_follow: self.ni_ctl.follow,
            ni_emi: Some(self.ni_emi.build.clone()),
            ni_emi_follow: self.ni_emi.follow,
            tab,
            derating: self.derating,
            spec: self.spec.clone(),
            design: self.design,
            vin: self.vin,
            load: self.load,
            magnetics,
            switching: SwitchingFile { build: s.build.clone(), leak_source: s.leak_source, leak_pct: s.leak_pct, leak_measured: s.leak_measured },
            thermal: self.thermal.clone(),
            capacitors: Some(self.caps.clone()),
            rectifiers: self.rects.clone(),
            feedback: self.feedback,
            control: Some(self.ctl.build.clone()),
            control_follow: self.ctl.follow,
            emi: Some(self.emi.build.clone()),
            emi_follow: self.emi.follow,
        }
    }

    /// Take over a project. Returns notes about anything that could not be restored (e.g. a core that
    /// is not in this library); everything else is applied.
    pub(crate) fn apply_project(&mut self, p: Project) -> Vec<String> {
        let mut notes = Vec::new();
        // Solved tables belong to the project they were made for: the settle logic would otherwise keep the
        // previous project's table for `FEED_SETTLE` after a load.
        (self.extra, self.feed_wait) = (None, None);
        (self.ni_extra, self.ni_feed_wait) = (None, None);
        (self.fwd_extra, self.fwd_feed_wait) = (None, None);
        (self.bridge_extra, self.bridge_feed_wait) = (None, None);
        (self.llc_extra, self.llc_feed_wait) = (None, None);
        (self.sepic_extra, self.sepic_feed_wait) = (None, None);
        self.sweep.points.clear();
        self.sweep.made_for = None;
        self.tab = Tab::ALL.get(p.tab.wrapping_sub(1)).copied().unwrap_or(Tab::Requirements);
        self.derating = p.derating;
        self.name = p.name;
        self.topology = p.topology;
        self.ni = p.ni;
        self.sepic = p.sepic;
        self.sepic_caps = p.sepic_capacitors;
        self.sepic_emi = crate::ni_emi_tab::NiEmi { build: p.sepic_emi.unwrap_or_default(), follow: p.sepic_emi_follow };
        self.sepic_ctl = crate::ni_control_tab::NiControl { build: p.sepic_control.unwrap_or_else(|| opd_core::ni_control::Build::new(5.0)), follow: p.sepic_control_follow };
        self.sepic_sw.build = p.sepic_switching.unwrap_or_else(|| crate::ni_switching_tab::NiSwitching::default().build);
        self.sepic_ind.clear();
        if let (Ok(m), false) = (&self.mag, p.sepic_inductors.is_empty()) {
            for f in &p.sepic_inductors {
                let mut i = crate::inductor_tab::Inductor::new(m);
                if f.apply(&m.lib, &mut i) {
                    self.sepic_ind.push(i);
                } else {
                    notes.push(format!("Core {} {} / material {} not in this library: a SEPIC inductor was not restored.", f.core_family, f.core_size, f.material));
                    self.sepic_ind.clear();
                    break;
                }
            }
            if let (Some(w), Some(i)) = (p.sepic_wire2, self.sepic_ind.first_mut()) {
                i.build.secondaries = vec![w];
            }
        }
        self.fwd = p.fwd;
        self.bridge = p.bridge;
        self.llc = p.llc;
        self.llc_sw.build = p.llc_switching.unwrap_or_else(|| crate::llc_switching_tab::LlcSwitching::default().build);
        self.llc_caps = p.llc_capacitors;
        self.llc_ctl = crate::llc_control_tab::LlcControl { build: p.llc_control.unwrap_or_else(|| opd_core::llc_control::Build::new(24.0)), follow: p.llc_control_follow };
        self.llc_emi = crate::ni_emi_tab::NiEmi { build: p.llc_emi.unwrap_or_default(), follow: p.llc_emi_follow };
        self.pfc = p.pfc;
        self.pfc_caps = p.pfc_capacitors;
        self.pfc_ctl = crate::pfc_control_tab::PfcControl { build: p.pfc_control, follow: p.pfc_control_follow, ..Default::default() };
        self.pfc_emi = crate::pfc_emi_tab::PfcEmi { build: p.pfc_emi.unwrap_or_default(), follow: p.pfc_emi_follow, corner: 0 };
        self.pfc_sw.build = p.pfc_switching.unwrap_or_else(|| crate::pfc_switching_tab::PfcSwitching::default().build);
        self.ni_caps = p.ni_capacitors;
        self.ni_emi = crate::ni_emi_tab::NiEmi { build: p.ni_emi.unwrap_or_default(), follow: p.ni_emi_follow };
        self.ni_ctl = crate::ni_control_tab::NiControl { build: p.ni_control.unwrap_or_else(|| opd_core::ni_control::Build::new(5.0)), follow: p.ni_control_follow };
        self.ni_sw.build = p.ni_switching.unwrap_or_else(|| crate::ni_switching_tab::NiSwitching::default().build);
        self.fwd_sw.build = p.fwd_switching.unwrap_or_else(|| crate::fwd_switching_tab::FwdSwitching::default().build);
        self.fwd_caps = p.fwd_capacitors;
        self.fwd_paths = p.fwd_paths;
        self.fwd_ctl = crate::fwd_control_tab::FwdControl {
            build: p.fwd_control.unwrap_or_else(|| opd_core::ni_control::Build::new(5.0)),
            follow: p.fwd_control_follow,
            own_d_max: p.fwd_control_own_d_max,
            own_mode: p.fwd_control_own_mode,
            vs_clamp: p.fwd_control_vs_clamp,
        };
        self.fwd_emi = crate::ni_emi_tab::NiEmi { build: p.fwd_emi.unwrap_or_default(), follow: p.fwd_emi_follow };
        self.ind_part = crate::inductor_part_tab::PartChoice { list: std::mem::take(&mut self.ind_part.list), ..p.inductor_part };
        let (cores, materials) = (std::mem::take(&mut self.ind_powder.cores), std::mem::take(&mut self.ind_powder.materials));
        self.ind_powder = crate::inductor_powder_tab::PowderChoice::restored(p.inductor_powder, cores, materials);
        self.spec = p.spec;
        self.spec.main = self.spec.main.min(self.spec.outputs.len().saturating_sub(1));
        self.design = p.design;
        self.vin = p.vin;
        self.load = p.load;
        match (&mut self.mag, p.magnetics) {
            (Ok(m), Some(f)) => {
                if f.apply(&m.lib, &mut m.build) {
                    m.family = m.build.core.family.clone();
                    (m.follow, m.bpk_auto, m.core_of_power) = (f.follow, f.bpk_auto, f.core_of_power);
                } else {
                    notes.push(format!(
                        "Core {} {} / material {} not in this library: the transformer was not restored.",
                        f.core_family, f.core_size, f.material
                    ));
                }
            }
            (Err(_), Some(_)) => notes.push("No core library here: the transformer part of the project was not restored.".into()),
            _ => {}
        }
        match (&self.mag, &mut self.fwd_xf, p.fwd_transformer) {
            (Ok(m), Some(x), Some(f)) => {
                if f.apply(&m.lib, &mut x.build) {
                    x.family = x.build.core.family.clone();
                    (x.follow, x.bpk_auto, x.core_of_power) = (f.follow, f.bpk_auto, f.core_of_power);
                    x.b_rem = p.fwd_b_rem.unwrap_or(opd_core::fwd_transformer::DEFAULT_B_REM);
                } else {
                    notes.push(format!(
                        "Core {} {} / material {} not in this library: the forward transformer was not restored.",
                        f.core_family, f.core_size, f.material
                    ));
                }
            }
            (Err(_), _, Some(_)) => notes.push("No core library here: the forward transformer was not restored.".into()),
            _ => {}
        }
        self.bridge_caps = p.bridge_capacitors;
        self.bridge_emi = crate::ni_emi_tab::NiEmi { build: p.bridge_emi.unwrap_or_default(), follow: p.bridge_emi_follow };
        self.bridge_ctl = crate::bridge_control_tab::BridgeControl {
            build: p.bridge_control.unwrap_or_else(|| opd_core::ni_control::Build::new(5.0)),
            follow: p.bridge_control_follow,
            own_d_max: p.bridge_control_own_d_max,
            own_mode: p.bridge_control_own_mode,
        };
        self.bridge_sw.build = p.bridge_switching.unwrap_or_else(|| crate::bridge_switching_tab::BridgeSwitching::default().build);
        if let Some(x) = &mut self.llc_xf {
            (x.leak_measured, x.res_on) = (p.llc_leak_measured, p.llc_res_on);
        }
        match (&self.mag, &mut self.llc_xf, p.llc_transformer) {
            (Ok(m), Some(x), Some(f)) => {
                if f.apply(&m.lib, &mut x.build) {
                    x.family = x.build.core.family.clone();
                    (x.follow, x.bpk_auto, x.core_of_power) = (f.follow, f.bpk_auto, f.core_of_power);
                } else {
                    notes.push(format!("Core {} {} / material {} not in this library: the LLC transformer was not restored.", f.core_family, f.core_size, f.material));
                }
            }
            (Err(_), _, Some(_)) => notes.push("No core library here: the LLC transformer was not restored.".into()),
            _ => {}
        }
        if let (Ok(m), Some(x), Some(f)) = (&self.mag, &mut self.llc_xf, p.llc_res_inductor) {
            if f.apply(&m.lib, &mut x.res) {
                x.res_family = x.res.core.family.clone();
                (x.res_follow, x.res_bpk_auto, x.res_core_of_power) = (f.follow, f.bpk_auto, f.core_of_power);
            } else {
                notes.push(format!("Core {} {} / material {} not in this library: the LLC resonant inductor was not restored.", f.core_family, f.core_size, f.material));
            }
        }
        match (&self.mag, &mut self.bridge_xf, p.bridge_transformer) {
            (Ok(m), Some(x), Some(f)) => {
                if f.apply(&m.lib, &mut x.build) {
                    x.family = x.build.core.family.clone();
                    (x.follow, x.bpk_auto, x.core_of_power) = (f.follow, f.bpk_auto, f.core_of_power);
                } else {
                    notes.push(format!(
                        "Core {} {} / material {} not in this library: the bridge transformer was not restored.",
                        f.core_family, f.core_size, f.material
                    ));
                }
            }
            (Err(_), _, Some(_)) => notes.push("No core library here: the bridge transformer was not restored.".into()),
            _ => {}
        }
        match (&self.mag, &mut self.ind, p.inductor) {
            (Ok(m), Some(i), Some(f)) => {
                let core = m.lib.cores.iter().find(|c| c.size == f.core_size && c.family == f.core_family).cloned();
                match (core, m.lib.material(&f.material).cloned()) {
                    (Some(core), Some(material)) => {
                        i.family = core.family.clone();
                        let b = &mut i.build;
                        b.core = core;
                        b.material = material;
                        b.ambient = f.ambient;
                        b.rise_max = f.rise_max;
                        b.bpk_max = f.bpk_max;
                        b.gap = f.gap;
                        b.min_gap = f.min_gap;
                        b.primary = f.wire;
                        i.follow = f.follow;
                        i.bpk_auto = f.bpk_auto;
                        i.core_of_power = f.core_of_power;
                    }
                    _ => notes.push(format!(
                        "Core {} {} / material {} not in this library: the inductor was not restored.",
                        f.core_family, f.core_size, f.material
                    )),
                }
            }
            (_, None, Some(_)) => notes.push("No core library here: the inductor part of the project was not restored.".into()),
            _ => {}
        }
        let s = &mut self.sw;
        s.build = p.switching.build;
        s.leak_source = p.switching.leak_source;
        s.leak_pct = p.switching.leak_pct;
        s.leak_measured = p.switching.leak_measured;
        self.thermal = p.thermal;
        if let Some(c) = p.capacitors {
            self.caps = c;
        }
        self.rects = p.rectifiers;
        self.feedback = p.feedback;
        if let Some(c) = p.control {
            self.ctl.build = c;
        }
        self.ctl.follow = p.control_follow;
        if let Some(e) = p.emi {
            self.emi.build = e;
        }
        self.emi.follow = p.emi_follow;
        self.sync_rectifiers();
        self.mark_derating_loaded();
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file whose main output is past the end of the list must not panic the first frame (a hand-edited file).
    #[test]
    fn main_output_past_the_end_is_clamped() {
        let mut app = App::new(None);
        let mut p = app.to_project();
        p.topology = opd_core::topology::Topology::Buck;
        p.spec.outputs.push(p.spec.outputs[0].clone());
        let last = p.spec.outputs.len() - 1;
        p.spec.main = 7;
        app.apply_project(p);
        assert_eq!(app.spec.main, last);
        let _ = app.requirement_warnings();
        let mut p = app.to_project();
        p.spec.outputs.clear();
        p.spec.main = 3;
        app.apply_project(p);
        assert_eq!(app.spec.main, 0);
        let _ = app.requirement_warnings();
    }

    /// Solved loss tables must not survive loading another project.
    #[test]
    fn loading_a_project_drops_solved_loss_tables() {
        let mut app = App::new(None);
        let flyback = app.to_project();
        app.topology = opd_core::topology::Topology::Buck;
        let key = app.ni_feed_key().expect("a buck has a feedback key");
        app.ni_refresh_feedback(key);
        assert!(app.ni_extra.is_some());
        app.apply_project(flyback);
        assert!(app.extra.is_none() && app.ni_extra.is_none() && app.fwd_extra.is_none());
        assert!(app.feed_wait.is_none() && app.ni_feed_wait.is_none() && app.fwd_feed_wait.is_none());
        assert!(app.sweep.points.is_empty());
    }

    /// Writes a SEPIC project for screen checks to the file named by `OPD_SEPIC_SCRATCH` (does nothing without it).
    #[test]
    fn sepic_scratch_project() {
        let mut app = App::new(None);
        app.topology = match std::env::var("OPD_SEPIC_TOPOLOGY").as_deref() {
            Ok("cuk") => opd_core::topology::Topology::Cuk,
            Ok("zeta") => opd_core::topology::Topology::Zeta,
            _ => opd_core::topology::Topology::Sepic,
        };
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.fsw = 300e3;
        app.spec.ripple = 0.3;
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 1.5;
        app.spec.outputs[0].vf = 0.5;
        app.spec.outputs.truncate(1);
        app.spec.main = 0;
        let p = app.to_project();
        assert_eq!(p.topology, app.topology);
        if let Some(path) = std::env::var_os("OPD_SEPIC_SCRATCH") {
            save(std::path::Path::new(&path), &p).unwrap();
            app.sepic.coupled = true;
            save(&std::path::Path::new(&path).with_file_name("sepic_coupled.opd"), &app.to_project()).unwrap();
        }
    }

    #[test]
    fn project_round_trip_and_checks() {
        let mut app = App::new(None);
        app.name = "Aux flyback".into();
        app.topology = opd_core::topology::Topology::Boost;
        app.ni = crate::stage_ni_tab::NiDesign { l: 33e-6, follow: false };
        app.sepic = crate::stage_sepic_tab::SepicDesign { l1: 15e-6, l2: 18e-6, c1: 6.8e-6, coupled: true, k: 0.9, follow_l: false, follow_c: false, c1_ripple: 0.15, damper: Some(opd_core::sepic::Damper { rd: 1.5, cd: 33e-6 }), follow_damper: false };
        app.bridge = crate::stage_bridge_tab::BridgeDesign { secondary: opd_core::bridge::Secondary::CurrentDoubler, n: 2.1, lm: 410e-6, k_m: 0.08, l: 6.5e-6, c_block: Some(3.3e-6), follow: false, ..Default::default() };
        app.llc = crate::stage_llc_tab::LlcDesign { secondary: opd_core::llc::Secondary::FullBridgeRect, n: 7.7, lr: 41e-6, cr: 15e-9, lm: 190e-6, f_max: 280e3, ln: 4.6, follow: false, ..Default::default() };
        app.fwd = crate::stage_fwd_tab::FwdDesign { n: 1.3, lm: 250e-6, k_m: 0.07, l: 39e-6, n_reset: 0.8, follow: false };
        app.ind_part.use_part = true;
        app.ind_part.part = Some(opd_core::inductor_part::examples().remove(1));
        app.ind_part.l_hi = 3.0;
        app.ind_powder.build = Some(opd_core::powder::Build {
            core: opd_core::powder::example_cores().remove(1),
            material: opd_core::powder::example_materials().remove(0),
            wire: opd_core::magnetics::Wire::new(23, 1.2e-3, 2),
            ambient: 35.0,
            rise_max: 30.0,
            min_mu: 0.6,
            max_fill: 0.4,
        });
        app.ind_powder.follow = false;
        app.ni_sw.build.rg = 3.3;
        app.ni_sw.build.rectifier.kind = opd_core::rectifier::Kind::Sync;
        app.ni_sw.build.rectifier.sync.dead_off = 17e-9;
        let mut caps = opd_core::ni_capacitors::Build::new(&app.ni_spec());
        caps.output.v_rated = 25.0;
        caps.ripple_in = 0.035;
        caps.output.parts[1].count = 3;
        app.ni_caps = Some(caps);
        app.ni_ctl.build.mode = opd_core::ni_control::Mode::Voltage;
        app.ni_ctl.build.c_ff = 470e-12;
        app.ni_ctl.follow = false;
        app.ni_emi.build.standard = opd_core::ni_emi::Standard::Cispr25(3);
        app.ni_emi.build.cy = 2.2e-9;
        app.ni_emi.build.filter = false;
        app.ni_emi.follow = false;
        app.spec.outputs[1].iout = 1.234;
        app.design.lp *= 1.1;
        app.vin = 230.0;
        app.sw.build.rg = 22.0;
        app.sw.leak_source = LeakSource::Measured;
        app.sw.leak_measured = 7.5e-6;
        app.thermal.fet.r_ja = 12.5;
        app.thermal.fet.mount = opd_core::budget::Mount::ColdWall;
        app.thermal.rectifiers = vec![opd_core::budget::Path::free_air(20.0, 110.0)];
        app.caps.outputs[0][0].c = 2200e-6;
        app.caps.ac = None;
        app.rects[0].kind = opd_core::rectifier::Kind::Sync;
        app.rects[1].sync.dead_on = 80e-9;
        app.feedback = false;
        app.ctl.build.fast_lane = true;
        app.ctl.build.mode = opd_core::control::Mode::TakeOver;
        app.ctl.follow = false;
        app.emi.build.class = opd_core::emi::Class::A;
        app.pfc_emi.build.emi.class = opd_core::emi::Class::A;
        app.pfc_emi.build.c_hf = 1e-6;
        app.pfc_emi.build.second = Some(opd_core::pfc_emi::Second { l_cm: 4.7e-3, ..Default::default() });
        app.pfc_emi.follow = false;
        app.emi.follow = false;
        let p = app.to_project();
        let path = std::env::temp_dir().join(format!("opd_project_{}.{EXT}", std::process::id()));
        save(&path, &p).unwrap();
        let back = load(&path).unwrap();
        assert_eq!(back, p, "every saved value comes back exactly");

        let mut other = App::new(None);
        let notes = other.apply_project(back);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(other.name, "Aux flyback");
        assert_eq!(other.topology, opd_core::topology::Topology::Boost);
        assert_eq!(other.ni, app.ni);
        assert_eq!(other.sepic, app.sepic);
        assert_eq!(other.fwd, app.fwd);
        assert_eq!(other.bridge, app.bridge);
        assert_eq!(other.llc, app.llc);
        assert!(other.ind.is_none(), "no library in this test");
        assert_eq!(other.ind_part, app.ind_part);
        assert_eq!(other.ind_powder.saved(), app.ind_powder.saved());
        assert_eq!(other.ni_sw.build, app.ni_sw.build);
        assert_eq!(other.ni_caps, app.ni_caps);
        assert_eq!(other.ni_ctl.build, app.ni_ctl.build);
        assert!(!other.ni_ctl.follow);
        assert_eq!(other.ni_emi.build, app.ni_emi.build);
        assert!(!other.ni_emi.follow);
        assert_eq!(other.spec, app.spec);
        assert_eq!(other.design, app.design);
        assert_eq!(other.sw.build, app.sw.build);
        assert_eq!(other.sw.leak_source, LeakSource::Measured);
        assert_eq!(other.thermal, app.thermal);
        assert_eq!(other.caps, app.caps);
        assert_eq!(other.rects, app.rects);
        assert!(!other.feedback);
        assert_eq!(other.ctl.build, app.ctl.build);
        assert!(!other.ctl.follow);
        assert_eq!(other.pfc_emi.build, app.pfc_emi.build);
        assert!(!other.pfc_emi.follow);
        assert_eq!(other.emi.build, app.emi.build);
        assert!(!other.emi.follow);

        // A file written before the thermal settings existed still opens, with the defaults.
        let mut old: serde_json::Value = serde_json::to_value(&p).unwrap();
        old.as_object_mut().unwrap().remove("thermal");
        old.as_object_mut().unwrap().remove("name");
        old.as_object_mut().unwrap().remove("topology");
        std::fs::write(&path, old.to_string()).unwrap();
        let back = load(&path).unwrap();
        assert_eq!(back.thermal, Thermal::default());
        assert_eq!(back.name, "");
        assert_eq!(back.topology, opd_core::topology::Topology::Flyback);

        // A file from before the thermal paths: its single values become free-air paths.
        let mut old: serde_json::Value = serde_json::to_value(&p).unwrap();
        old["thermal"] = serde_json::json!({"ambient": 45.0, "fet_rth": 12.0, "fet_tj_max": 110.0, "diode_rth": 25.0, "diode_tj_max": 120.0});
        std::fs::write(&path, old.to_string()).unwrap();
        let th = load(&path).unwrap().thermal;
        assert_eq!(th.fet, opd_core::budget::Path::free_air(12.0, 110.0));
        assert_eq!(th.rectifier(1), opd_core::budget::Path::free_air(25.0, 120.0));
        assert_eq!(th.ambient, 45.0);

        // Not a project / a newer version are refused with a message.
        std::fs::write(&path, "{\"hello\": 1}").unwrap();
        assert!(load(&path).unwrap_err().contains("not a project file"));
        let mut newer = p.clone();
        newer.version = VERSION + 1;
        save(&path, &newer).unwrap();
        assert!(load(&path).unwrap_err().contains("newer version"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn extension_added_when_missing() {
        assert_eq!(with_ext(PathBuf::from("a/b")), PathBuf::from("a/b.opd"));
        assert_eq!(with_ext(PathBuf::from("a/b.opd")), PathBuf::from("a/b.opd"));
        assert_eq!(with_ext(PathBuf::from("a/old.opd.json")), PathBuf::from("a/old.opd.json"));
    }

    /// With the user's core library (skipped without it): the flyback's "Smallest core that fits" lands on a size
    /// that passes every check, and the size just below it does not.
    #[test]
    fn smallest_flyback_core_passes() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        let (spec, target) = (app.spec.clone(), app.design);
        let Ok(m) = &mut app.mag else { return };
        m.smallest_core(&spec, &target);
        let b = &m.build;
        eprintln!("{}", m.core_note);
        assert!(m.core_note.contains("smallest"), "{}", m.core_note);
        assert!(opd_core::magnetics::check(&spec, &target, b).is_empty(), "{:?}", opd_core::magnetics::check(&spec, &target, b));
        let below = m.lib.cores.iter().filter(|c| c.family == m.family && c.ve < b.core.ve && !m.lib.materials_for(c).is_empty()).max_by(|a, c| a.ve.total_cmp(&c.ve));
        if let Some(c) = below {
            let cands = vec![(c.clone(), m.lib.materials_for(c).into_iter().cloned().collect())];
            assert!(opd_core::magnetics::smallest_core(&spec, &target, b, &cands, m.core_of_power, m.bpk_auto, 0.0, 1, false).is_none(), "{} also passes", c.size);
        }
    }

    /// With the user's core library (skipped without it): searching all families never gives a larger core than
    /// the current family's search, the result passes every check, and the family follows the core found; a 30 %
    /// margin never gives a smaller core than no margin.
    #[test]
    fn all_families_and_margin_search() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        let (spec, target) = (app.spec.clone(), app.design);
        let Ok(m) = &mut app.mag else { return };
        m.smallest_core(&spec, &target);
        let own = m.build.core.ve;
        m.all_families = true;
        m.smallest_core(&spec, &target);
        eprintln!("{}", m.core_note);
        assert!(m.build.core.ve <= own * (1.0 + 1e-12));
        assert_eq!(m.family, m.build.core.family);
        assert!(opd_core::magnetics::check(&spec, &target, &m.build).is_empty());
        let plain = m.build.core.ve;
        m.margin_pct = 30.0;
        m.smallest_core(&spec, &target);
        eprintln!("{}", m.core_note);
        assert!(m.build.core.ve >= plain * (1.0 - 1e-12));
    }

    /// Allowing parallel strands never gives a larger core than one wire, the result passes every check and the
    /// strand count found is on the primary (skipped without the user's core library).
    #[test]
    fn strands_search_is_never_larger() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir));
        let (spec, target) = (app.spec.clone(), app.design);
        let Ok(m) = &mut app.mag else { return };
        m.smallest_core(&spec, &target);
        let one = m.build.core.ve;
        m.max_strands = 6;
        m.smallest_core(&spec, &target);
        eprintln!("{}", m.core_note);
        assert!(m.build.core.ve <= one * (1.0 + 1e-12));
        assert!(opd_core::magnetics::check(&spec, &target, &m.build).is_empty());
        let parallel = m.build.core.ve;
        m.litz = true;
        m.smallest_core(&spec, &target);
        eprintln!("{}", m.core_note);
        assert!(m.build.core.ve <= parallel * (1.0 + 1e-12));
        assert!(opd_core::magnetics::check(&spec, &target, &m.build).is_empty());
    }

    /// With the user's core library (skipped without it), on a forward design: the output inductor's and the
    /// transformer's "Smallest core that fits" land on a size that passes every check, and the size just below it
    /// does not.
    #[test]
    fn smallest_inductor_and_forward_core_pass() {
        use opd_core::{inductor as ind, magnetics as mag};
        let Some(mut app) = crate::fwd_losses_tab::tests::with_magnetics(opd_core::topology::Topology::ForwardSingle) else { return };
        let (s, l) = (app.ni_spec(), app.out_l());
        let lib = app.mag.as_ref().ok().unwrap().lib.clone();
        let inductor_fits = |i: &crate::inductor_tab::Inductor, b: &mut mag::Build| {
            if i.bpk_auto {
                b.bpk_max = ind::bpk_limit(&s, l, b, i.core_of_power).value();
            }
            let g = ind::suggest(&s, l, b);
            (b.primary.turns, b.primary.d, b.gap) = (g.n, g.d, g.gap.unwrap_or(0.0));
            ind::check(&s, l, b).is_empty()
        };
        let i = app.ind.as_mut().unwrap();
        i.smallest_core(&lib, &s, l);
        eprintln!("{}", i.core_note);
        assert!(i.core_note.contains("smallest"), "{}", i.core_note);
        assert!(ind::check(&s, l, &i.build).is_empty());
        let below = crate::inductor_tab::family_candidates(&lib, &i.family).into_iter().filter(|(c, _)| c.ve < i.build.core.ve).max_by(|a, b| a.0.ve.total_cmp(&b.0.ve));
        if let Some(c) = below {
            let size = c.0.size.clone();
            assert!(mag::find_core(&i.build, &[c], s.fsw, 0.0, |b| inductor_fits(i, b)).is_none(), "{size} also passes");
        }

        let one = i.build.core.ve;
        i.max_strands = 6;
        i.litz = true;
        i.smallest_core(&lib, &s, l);
        eprintln!("{}", i.core_note);
        assert!(i.build.core.ve <= one * (1.0 + 1e-12));
        assert!(ind::check(&s, l, &i.build).is_empty());

        let (ideal, fed, l, dmax) = (app.fwd_spec(), app.fwd_spec_fed(), app.out_l(), app.spec.dmax);
        let x = app.fwd_xf.as_mut().unwrap();
        x.smallest_core(&lib, &ideal, &fed, l, dmax);
        eprintln!("{}", x.core_note);
        assert!(x.core_note.contains("smallest"), "{}", x.core_note);
        // The search applies the core and the strands; the turns and wires follow on the next frame, as in the app.
        app.sync_fwd_xf();
        let x = app.fwd_xf.as_mut().unwrap();
        assert!(opd_core::fwd_transformer::check(&fed, l, &x.build, x.b_rem, dmax).is_empty());
        let one = x.build.core.ve;
        x.max_strands = 6;
        x.litz = true;
        x.smallest_core(&lib, &ideal, &fed, l, dmax);
        eprintln!("{}", x.core_note);
        app.sync_fwd_xf();
        let x = app.fwd_xf.as_ref().unwrap();
        assert!(x.build.core.ve <= one * (1.0 + 1e-12));
        assert!(opd_core::fwd_transformer::check(&fed, l, &x.build, x.b_rem, dmax).is_empty());
    }

    /// With the user's core library (skipped without it): the transformer comes back by name.
    #[test]
    fn transformer_restored_by_name() {
        let Some(dir) = crate::data_dir() else { return };
        let mut app = App::new(Some(dir.clone()));
        let Ok(m) = &mut app.mag else { return };
        let Some(core) = m.lib.cores.iter().find(|c| c.size == "ETD39/20/13").cloned() else { return };
        m.build.core = core;
        m.build.split = false;
        m.follow = false;
        m.bpk_auto = false;
        m.core_of_power = 0.02;
        m.build.bpk_max = 0.123;
        m.build.primary.turns = 70;
        m.build.gap = 0.8e-3;
        let i = app.ind.as_mut().unwrap();
        i.build.core = core_ind(&app.mag.as_ref().unwrap().lib, "ETD29/16/10");
        i.build.primary.turns = 23;
        i.build.gap = 0.4e-3;
        i.follow = false;
        i.bpk_auto = false;
        i.core_of_power = 0.03;
        let p = app.to_project();
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("\"le\""), "no core data in the file, only names");

        let mut other = App::new(Some(dir.clone()));
        assert!(other.apply_project(p.clone()).is_empty());
        let (a, b) = (app.mag.as_ref().unwrap(), other.mag.as_ref().unwrap());
        assert_eq!(b.build, a.build);
        assert!(!b.follow && !b.bpk_auto && b.core_of_power == 0.02);
        let (a, b) = (app.ind.as_ref().unwrap(), other.ind.as_ref().unwrap());
        assert_eq!(b.build, a.build);
        assert!(!b.follow && !b.bpk_auto && b.core_of_power == 0.03);

        let mut unknown = p;
        unknown.magnetics.as_mut().unwrap().core_size = "XYZ99".into();
        let mut third = App::new(Some(dir));
        let notes = third.apply_project(unknown);
        assert!(notes.len() == 1 && notes[0].contains("XYZ99"), "{notes:?}");
    }

    fn core_ind(lib: &opd_core::library::Library, size: &str) -> opd_core::magnetics::Core {
        lib.cores.iter().find(|c| c.size == size).or(lib.cores.first()).cloned().unwrap()
    }
}
