// SPDX-License-Identifier: GPL-3.0-or-later
//! Whole-converter loss budget and part temperatures at one operating point (tab 6, design note
//! `design/flyback_losses.md`). Collects the losses the other steps calculate, one pass at a given operating
//! point (`budget_at`), or with the losses fed back into the power-stage currents until they settle (`solve`,
//! `extra_power`; note §1a).

use crate::capacitors as caps;
use crate::flyback::{operate, operate_with, Design, ExtraPower, OperatingPoint, Spec};
use crate::magnetics as mag;
use crate::rectifier as rect;
use crate::switching as sw;

/// How a semiconductor is cooled (maintainer's review 2026-10-24, T1).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mount {
    /// On its own copper: junction to ambient from the datasheet.
    #[default]
    FreeAir,
    /// Junction to case, case to heatsink (pad or grease), heatsink to ambient.
    Heatsink,
    /// Junction to case, case to a wall held at its own temperature (pad or grease).
    ColdWall,
}

impl Mount {
    pub const ALL: [Mount; 3] = [Mount::FreeAir, Mount::Heatsink, Mount::ColdWall];

    pub fn name(self) -> &'static str {
        match self {
            Mount::FreeAir => "Free air (PCB copper)",
            Mount::Heatsink => "Heatsink",
            Mount::ColdWall => "Cold wall",
        }
    }
}

/// One device's thermal path (K/W, °C) and its junction limit.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub mount: Mount,
    /// Free air: junction to ambient.
    pub r_ja: f64,
    /// Heatsink / cold wall: junction to case, case to sink (pad, grease, [`pad_rth`]), sink to ambient (heatsink).
    pub r_jc: f64,
    pub r_cs: f64,
    pub r_sa: f64,
    /// Cold wall temperature (°C).
    pub t_wall: f64,
    pub tj_max: f64,
}

impl Path {
    /// On its own copper, `r_ja` K/W to ambient; the other values are starting points for the other mounts
    /// (GUESS: TO-220-like junction to case 1 K/W, a pad 0.5 K/W, a small heatsink 10 K/W, a 60 °C wall).
    pub fn free_air(r_ja: f64, tj_max: f64) -> Path {
        Path { mount: Mount::FreeAir, r_ja, r_jc: 1.0, r_cs: 0.5, r_sa: 10.0, t_wall: 60.0, tj_max }
    }

    /// Junction temperature and, with a heatsink or cold wall, the case temperature (°C) at loss `p` (W).
    pub fn temps(&self, p: f64, ambient: f64) -> (f64, Option<f64>) {
        match self.mount {
            Mount::FreeAir => (ambient + p * self.r_ja, None),
            Mount::Heatsink => {
                let tc = ambient + p * (self.r_cs + self.r_sa);
                (tc + p * self.r_jc, Some(tc))
            }
            Mount::ColdWall => {
                let tc = self.t_wall + p * self.r_cs;
                (tc + p * self.r_jc, Some(tc))
            }
        }
    }
}

/// Thermal resistance of a flat layer such as a gap pad (K/W): thickness / (conductivity × area), in m,
/// W/(m·K) and m².
pub fn pad_rth(thickness: f64, conductivity: f64, area: f64) -> f64 {
    if conductivity > 0.0 && area > 0.0 { thickness / (conductivity * area) } else { 0.0 }
}

/// Thermal paths of the semiconductors and their limits.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(from = "ThermalFile"))]
pub struct Thermal {
    /// Ambient when there is no transformer build to take it from (°C).
    pub ambient: f64,
    pub fet: Path,
    /// One per output (a missing one takes the last, or the default).
    pub rectifiers: Vec<Path>,
}

impl Default for Thermal {
    /// GUESS starting values: free air, 30 K/W (a small heatsink's worth) and a 125 °C design limit.
    fn default() -> Self {
        Thermal { ambient: 40.0, fet: Path::free_air(30.0, 125.0), rectifiers: Vec::new() }
    }
}

impl Thermal {
    /// The thermal path of output `k`'s rectifier.
    pub fn rectifier(&self, k: usize) -> Path {
        self.rectifiers.get(k).or(self.rectifiers.last()).cloned().unwrap_or_else(|| Path::free_air(30.0, 125.0))
    }
}

/// Thermal settings as stored: also reads files from before the thermal paths (2026-10-24), whose single
/// junction-to-ambient values and limits become free-air paths.
#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
struct ThermalFile {
    ambient: f64,
    #[serde(default)]
    fet: Option<Path>,
    #[serde(default)]
    rectifiers: Vec<Path>,
    #[serde(default)]
    fet_rth: Option<f64>,
    #[serde(default)]
    fet_tj_max: Option<f64>,
    #[serde(default)]
    diode_rth: Option<f64>,
    #[serde(default)]
    diode_tj_max: Option<f64>,
}

#[cfg(feature = "serde")]
impl From<ThermalFile> for Thermal {
    fn from(f: ThermalFile) -> Thermal {
        let fet = f.fet.unwrap_or_else(|| Path::free_air(f.fet_rth.unwrap_or(30.0), f.fet_tj_max.unwrap_or(125.0)));
        let rectifiers = if f.rectifiers.is_empty() && f.diode_rth.is_some() {
            vec![Path::free_air(f.diode_rth.unwrap_or(30.0), f.diode_tj_max.unwrap_or(125.0))]
        } else {
            f.rectifiers
        };
        Thermal { ambient: f.ambient, fet, rectifiers }
    }
}

/// Where a loss is dissipated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Transformer,
    Fet,
    Clamp,
    Driver,
    Rectifier,
    Capacitors,
    /// The current-sense resistor (tab 7).
    Sense,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub part: Part,
    pub name: String,
    pub p: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub vin: f64,
    pub load: f64,
    pub p_out: f64,
    pub items: Vec<Item>,
    pub p_loss: f64,
    pub efficiency: f64,
    /// Transformer temperature (from its own thermal model) when there is a build; `None` if it runs away.
    pub t_transformer: Option<f64>,
    pub tj_fet: f64,
    /// FET case (heatsink or cold wall mounts).
    pub tc_fet: Option<f64>,
    /// Per output rectifier: junction, case, and its losses by kind.
    pub tj_diodes: Vec<f64>,
    pub tc_diodes: Vec<Option<f64>>,
    pub rect_losses: Vec<rect::Loss>,
    /// Losses the currents of this budget already carry (fed back, `OperatingPoint::p_extra`), and the losses
    /// the stage has to process at this point: all of them except the Vf·I_avg drops (already in the ideal
    /// stage) and the input capacitors (fed from the source, not through the FET).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
}

impl Budget {
    /// Sum of the items of one part.
    pub fn part(&self, part: Part) -> f64 {
        self.items.iter().filter(|i| i.part == part).map(|i| i.p).sum()
    }
}

/// Everything besides the power stage that the budget collects: the transformer build (if any; without one its
/// losses are left out), the switching build, the output rectifiers (one per output; a missing one counts as
/// Vf·I_avg from the power stage), the capacitor banks (if any) and the thermal paths.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    pub transformer: Option<&'a mag::Build>,
    pub switching: &'a sw::Build,
    pub rectifiers: &'a [rect::Rectifier],
    pub capacitors: Option<&'a caps::Build>,
    pub thermal: &'a Thermal,
    /// Current-sense resistor in the FET source (Ω; 0 = none yet).
    pub sense: f64,
}

/// The budget at `vin`, `load` for the as-built power stage (`spec`, `design`; with the spec's fed-back losses
/// when it has them).
pub fn budget(spec: &Spec, design: &Design, parts: &Parts, vin: f64, load: f64) -> Budget {
    budget_at(spec, design, parts, &operate(spec, design, vin, load))
}

/// The budget at a given operating point (one pass). The bulk capacitor's line ripple uses the input power =
/// output + the other losses.
pub fn budget_at(spec: &Spec, design: &Design, parts: &Parts, op: &OperatingPoint) -> Budget {
    let thermal = parts.thermal;
    let mut items = Vec::new();
    let mut t_transformer = None;
    let ambient = parts.transformer.map_or(thermal.ambient, |b| b.ambient);
    if let Some(b) = parts.transformer {
        let r = mag::evaluate(b, spec, op);
        items.push(Item { part: Part::Transformer, name: "Core".into(), p: r.p_core });
        let names = std::iter::once("Primary".to_string()).chain(spec.outputs.iter().map(|o| o.name.clone()));
        for (name, w) in names.zip(&r.windings) {
            items.push(Item { part: Part::Transformer, name: format!("{name} copper"), p: w.loss });
        }
        t_transformer = r.converged.then_some(r.t);
    }
    let s = sw::evaluate(spec, design, parts.switching, op);
    for (name, p) in [("Conduction", s.p_cond), ("Turn-on", s.p_on), ("Turn-off", s.p_off), ("C_oss", s.p_coss)] {
        items.push(Item { part: Part::Fet, name: name.into(), p });
    }
    items.push(Item { part: Part::Clamp, name: "Clamp resistor".into(), p: s.p_clamp });
    items.push(Item { part: Part::Driver, name: "Gate drive".into(), p: s.p_driver });
    if parts.sense > 0.0 {
        items.push(Item { part: Part::Sense, name: "Sense resistor".into(), p: crate::control::sense_loss(parts.sense, op) });
    }
    let (mut tj_diodes, mut tc_diodes, mut rect_losses) = (Vec::new(), Vec::new(), Vec::new());
    for (k, (o, sec)) in spec.outputs.iter().zip(&op.secondaries).enumerate() {
        let (name, l) = match parts.rectifiers.get(k) {
            Some(r) => (if r.kind == rect::Kind::Sync { "SR" } else { "diode" }, rect::loss(r, sec, op, spec.fsw)),
            None => ("diode", rect::Loss { conduction: sec.p_diode, ..Default::default() }),
        };
        items.push(Item { part: Part::Rectifier, name: format!("{} {name}", o.name), p: l.device() });
        if l.drive > 0.0 {
            items.push(Item { part: Part::Driver, name: format!("{} SR drive + controller", o.name), p: l.drive });
        }
        let (tj, tc) = thermal.rectifier(k).temps(l.device(), ambient);
        tj_diodes.push(tj);
        tc_diodes.push(tc);
        rect_losses.push(l);
    }
    let mut p_input_caps = 0.0;
    if let Some(cb) = parts.capacitors {
        let p_in = op.p_out + items.iter().map(|i| i.p).sum::<f64>();
        let r = caps::evaluate(spec, cb, op, p_in);
        p_input_caps = r.input.loss;
        items.push(Item { part: Part::Capacitors, name: "Input capacitors".into(), p: r.input.loss });
        for (o, b) in spec.outputs.iter().zip(&r.outputs) {
            items.push(Item { part: Part::Capacitors, name: format!("{} output capacitors", o.name), p: b.loss });
        }
    }
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    let p_out = op.p_out;
    let p_drops: f64 = op.secondaries.iter().map(|x| x.p_diode).sum();
    Budget {
        vin: op.vin,
        load: op.load,
        p_out,
        p_loss,
        efficiency: if p_out + p_loss > 0.0 { p_out / (p_out + p_loss) } else { 0.0 },
        t_transformer,
        tj_fet: thermal.fet.temps(s.p_fet, ambient).0,
        tc_fet: thermal.fet.temps(s.p_fet, ambient).1,
        tj_diodes,
        tc_diodes,
        rect_losses,
        p_extra_used: op.p_extra,
        p_extra_needed: p_loss - p_drops - p_input_caps,
        items,
    }
}

/// The self-consistent point at `vin`, `load`: the losses the stage processes (`Budget::p_extra_needed`) are
/// fed back into the currents until they no longer change (one substitution, then secant steps on the extra
/// power). `spec.extra` is ignored. Returns the budget and the number of budget passes.
pub fn solve(spec: &Spec, design: &Design, parts: &Parts, vin: f64, load: f64) -> (Budget, usize) {
    let pass = |x: f64| budget_at(spec, design, parts, &operate_with(spec, design, vin, load, x));
    let scale = (spec.p_sec() * load).max(1.0);
    let (tol, limit) = (1e-6 * scale, 10.0 * scale);
    let b0 = pass(0.0);
    let (mut x0, mut g0) = (0.0, b0.p_extra_needed);
    if g0.abs() < tol {
        return (b0, 1);
    }
    let mut x1 = b0.p_extra_needed;
    let mut b1 = pass(x1);
    let mut n = 2;
    while n < 30 {
        let g1 = b1.p_extra_needed - x1;
        if g1.abs() < tol || !x1.is_finite() || x1.abs() > limit {
            break;
        }
        let x2 = if (g1 - g0).abs() > 1e-15 { x1 - g1 * (x1 - x0) / (g1 - g0) } else { b1.p_extra_needed };
        (x0, g0) = (x1, g1);
        x1 = x2;
        b1 = pass(x1);
        n += 1;
    }
    (b1, n)
}

/// Whether a solved budget settled: its currents carry the losses it finds.
pub fn balanced(b: &Budget) -> bool {
    let scale = b.p_out.max(1.0);
    b.p_extra_used.is_finite() && (b.p_extra_needed - b.p_extra_used).abs() < 1e-4 * scale
}

/// Solved points for `spec.extra`: exactly at `points` (vin, load), and on a grid over the input range (finer
/// at low Vin, where the losses bend most) and the load (1 % to 100 %) for everything else. A point that does
/// not settle keeps the ideal currents (0 W; its problem is reported by `check`).
pub fn extra_power(spec: &Spec, design: &Design, parts: &Parts, points: &[(f64, f64)]) -> ExtraPower {
    const NV: usize = 7;
    let (a, b) = (1.0 / spec.vin_min, 1.0 / spec.vin_max.max(spec.vin_min));
    let mut vins: Vec<f64> = (0..NV).map(|k| 1.0 / (a + (b - a) * k as f64 / (NV - 1) as f64)).collect();
    vins.dedup();
    let loads = vec![0.01, 0.1, 0.25, 0.4, 0.55, 0.7, 0.85, 1.0];
    let at = |v: f64, l: f64| {
        let (bud, _) = solve(spec, design, parts, v, l);
        if balanced(&bud) { bud.p_extra_used } else { 0.0 }
    };
    let p = vins.iter().map(|&v| loads.iter().map(|&l| at(v, l)).collect()).collect();
    let points = points.iter().map(|&(v, l)| [v, l, at(v, l)]).collect();
    ExtraPower { points, vins, loads, p, input: None }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    FetTooHot { vin: f64, tj: f64, limit: f64 },
    DiodeTooHot { output: usize, vin: f64, tj: f64, limit: f64 },
    /// With the losses fed back, the losses do not settle (e.g. the transformer runs away).
    NoLossBalance { vin: f64 },
}

/// Junction temperatures at Vin min and max, full load (capacitors left out), and, when the spec carries
/// fed-back losses, whether they settled there.
pub fn check(spec: &Spec, design: &Design, parts: &Parts) -> Vec<Problem> {
    let mut v = Vec::new();
    let thermal = parts.thermal;
    let parts = Parts { capacitors: None, ..*parts };
    for vin in [spec.vin_min, spec.vin_max] {
        let b = budget(spec, design, &parts, vin, 1.0);
        if spec.extra.is_some() && b.p_extra_used == 0.0 && b.p_extra_needed.abs() > 1e-3 * b.p_out.max(1.0) {
            v.push(Problem::NoLossBalance { vin });
        }
        if b.tj_fet > thermal.fet.tj_max {
            v.push(Problem::FetTooHot { vin, tj: b.tj_fet, limit: thermal.fet.tj_max });
        }
        for (output, &tj) in b.tj_diodes.iter().enumerate() {
            let limit = thermal.rectifier(output).tj_max;
            if tj > limit {
                v.push(Problem::DiodeTooHot { output, vin, tj, limit });
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{suggest, Mode, Output};

    fn parts<'a>(sb: &'a sw::Build, rects: &'a [rect::Rectifier], th: &'a Thermal) -> Parts<'a> {
        Parts { transformer: None, switching: sb, rectifiers: rects, capacitors: None, thermal: th, sense: 0.0 }
    }

    fn spec() -> Spec {
        Spec {
            vin_min: 85.0,
            vin_max: 375.0,
            fsw: 100e3,
            dmax: 0.45,
            ripple: 0.5,
            mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 }],
            main: 0,
            extra: None,
        }
    }

    #[test]
    fn losses_fed_back_settle_and_balance() {
        for mode in [Mode::Ccm, Mode::Dcm] {
            let spec = Spec { mode, ..spec() };
            let d = suggest(&spec);
            let sb = sw::Build::new(sw::Fet::example(), d.lp);
            let th = Thermal::default();
            let rects: Vec<_> = spec.outputs.iter().map(rect::Rectifier::new).collect();
            let pa = parts(&sb, &rects, &th);
            let one = budget(&spec, &d, &pa, 85.0, 1.0);
            let (b, n) = solve(&spec, &d, &pa, 85.0, 1.0);
            assert!(balanced(&b) && n < 10, "{mode:?}: {n} passes, {} vs {}", b.p_extra_used, b.p_extra_needed);
            // Larger currents: more loss than the one-pass budget, lower efficiency.
            assert!(b.p_loss > one.p_loss && b.efficiency < one.efficiency, "{mode:?}");
            // Energy: the primary carries outputs + drops + fed-back losses; the secondaries still their loads.
            let op = operate_with(&spec, &d, 85.0, 1.0, b.p_extra_used);
            assert!((op.primary.avg * 85.0 - op.p_in).abs() < 1e-9 * op.p_in);
            for (o, s) in spec.outputs.iter().zip(&op.secondaries) {
                assert!((s.current.avg - o.iout).abs() < 1e-12, "{mode:?}");
            }
            // The table: exact at its points, equal to the solve at grid nodes, and the spec's operate uses it.
            let t = extra_power(&spec, &d, &pa, &[(85.0, 1.0), (200.0, 0.33)]);
            assert_eq!(t.at(85.0, 1.0), b.p_extra_used);
            assert_eq!(t.at(200.0, 0.33), solve(&spec, &d, &pa, 200.0, 0.33).0.p_extra_used);
            let (v, l) = (t.vins[3], t.loads[4]);
            assert_eq!(t.at(v, l), solve(&spec, &d, &pa, v, l).0.p_extra_used);
            let fed = Spec { extra: Some(t), ..spec.clone() };
            assert!(balanced(&budget(&fed, &d, &pa, 85.0, 1.0)));
            assert_eq!(operate(&fed, &d, 85.0, 1.0), op);
            assert!(check(&fed, &d, &pa).iter().all(|p| !matches!(p, Problem::NoLossBalance { .. })));
        }
    }

    #[test]
    fn budget_adds_up_and_matches_the_parts() {
        let spec = Spec {
            vin_min: 85.0,
            vin_max: 375.0,
            fsw: 100e3,
            dmax: 0.45,
            ripple: 0.5,
            mode: Mode::Ccm,
            outputs: vec![Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 }, Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 }],
            main: 0,
            extra: None,
        };
        let d = suggest(&spec);
        let sb = sw::Build::new(sw::Fet::example(), d.lp);
        let th = Thermal::default();
        let b = budget(&spec, &d, &parts(&sb, &[], &th), 85.0, 1.0);
        // Without a transformer build: FET + clamp + driver (the switching step's total) + rectifiers (no
        // rectifier builds: Vf·I_avg from the power stage).
        let op = operate(&spec, &d, 85.0, 1.0);
        let s = sw::evaluate(&spec, &d, &sb, &op);
        let p_diodes: f64 = op.secondaries.iter().map(|x| x.p_diode).sum();
        assert!((b.p_loss - s.total() - p_diodes).abs() < 1e-12);
        // The default rectifiers (diodes with the tab 1 Vf) give the same budget.
        let rects: Vec<_> = spec.outputs.iter().map(rect::Rectifier::new).collect();
        assert!((budget(&spec, &d, &parts(&sb, &rects, &th), 85.0, 1.0).p_loss - b.p_loss).abs() < 1e-12);
        // An SR on the 12 V output: less rectifier loss, a gate-drive item, a cooler junction.
        let mut sr = rects.clone();
        sr[0].kind = rect::Kind::Sync;
        let bs = budget(&spec, &d, &parts(&sb, &sr, &th), 85.0, 1.0);
        assert!(bs.part(Part::Rectifier) < b.part(Part::Rectifier) - 1.0 && bs.part(Part::Driver) > b.part(Part::Driver));
        assert!(bs.tj_diodes[0] < b.tj_diodes[0]);
        assert!((b.part(Part::Fet) - s.p_fet).abs() < 1e-12);
        assert!((b.p_out - (12.0 * 4.0 + 5.0 * 2.0)).abs() < 1e-12);
        assert!((b.efficiency - b.p_out / (b.p_out + b.p_loss)).abs() < 1e-15);
        assert!((b.tj_fet - (40.0 + s.p_fet * 30.0)).abs() < 1e-12);
        assert!((b.tj_diodes[0] - (40.0 + 4.0 * 0.5 * 30.0)).abs() < 1e-9, "rectifier: Vf·I_avg = 2 W");
        assert!(b.t_transformer.is_none());
        // A FET limit between its junction temperatures at 85 V and 375 V fails only at the hotter one. The 12 V
        // rectifier: 2 W × 30 K/W + 40 °C = 100 °C, inside the 125 °C limit.
        let t375 = budget(&spec, &d, &parts(&sb, &[], &th), 375.0, 1.0).tj_fet;
        assert!((t375 - b.tj_fet).abs() > 1.0);
        let hotter = if t375 > b.tj_fet { 375.0 } else { 85.0 };
        let mid = Thermal { fet: Path { tj_max: (t375 + b.tj_fet) / 2.0, ..th.fet.clone() }, ..th.clone() };
        let p = check(&spec, &d, &parts(&sb, &[], &mid));
        assert!(matches!(p.as_slice(), [Problem::FetTooHot { vin, .. }] if *vin == hotter), "{p:?}");
        let tight = Thermal { rectifiers: vec![Path::free_air(30.0, 95.0)], ..th.clone() };
        assert!(check(&spec, &d, &parts(&sb, &[], &tight)).iter().any(|p| matches!(p, Problem::DiodeTooHot { output: 0, .. })));
    }

    #[test]
    fn thermal_paths() {
        let free = Path::free_air(30.0, 125.0);
        assert_eq!(free.temps(2.0, 40.0), (100.0, None));
        // Heatsink: 2 W through pad 0.5 + sink 10 K/W puts the case at 61 °C, junction 1 K/W above.
        let hs = Path { mount: Mount::Heatsink, ..free.clone() };
        assert_eq!(hs.temps(2.0, 40.0), (63.0, Some(61.0)));
        // Cold wall at 60 °C: case 61 °C, junction 63 °C, whatever the ambient.
        let cw = Path { mount: Mount::ColdWall, ..free.clone() };
        assert_eq!(cw.temps(2.0, 85.0), (63.0, Some(61.0)));
        // A 0.5 mm, 3 W/(m·K) pad under a TO-220 tab (about 10 × 15 mm): about 1.1 K/W.
        assert!((pad_rth(0.5e-3, 3.0, 150e-6) - 1.111).abs() < 1e-3);
        // Rectifier paths: a missing one takes the last.
        let th = Thermal { rectifiers: vec![free.clone(), hs.clone()], ..Thermal::default() };
        assert_eq!(th.rectifier(3), hs);
        assert_eq!(Thermal::default().rectifier(0), free);
    }


}
