// SPDX-License-Identifier: GPL-3.0-or-later
//! Loss budget, efficiency and temperatures of the forward family (slice 3, tab 6): collects the transformer and
//! the output inductor (tab 3), the main switch(es), the reset part and both output rectifiers (tab 4) and the
//! capacitor ESR losses (tab 5) at one operating point, and feeds the losses the stage carries back into its
//! currents (`forward::operate_with`) until they settle, as the buck family's `ni_budget`. Design note
//! `design/forward_losses.md` (assumptions E1-E10 there).

use crate::budget::{Path, Thermal};
use crate::flyback::ExtraPower;
use crate::forward::{self as fw, Point, Spec, Variant};
use crate::fwd_capacitors as fc;
use crate::fwd_switching as fsw;
use crate::fwd_transformer as fx;
use crate::ni_budget::{Choke, ChokeLoss};
use crate::rectifier::Kind;

/// Thermal paths of the forward family's parts besides the main FET (`Thermal::fet`) and the rectifier
/// (`Thermal::rectifier(0)`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Paths {
    pub freewheel: Path,
    /// Each reset diode, or the clamp FET.
    pub reset: Path,
}

impl Default for Paths {
    /// GUESS starting values, as the other parts': free air 30 K/W, a 125 °C design limit.
    fn default() -> Self {
        Paths { freewheel: Path::free_air(30.0, 125.0), reset: Path::free_air(30.0, 125.0) }
    }
}

/// Everything the budget collects besides the power stage.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    /// The transformer of tab 3 and the remanence its flux starts from (None: not designed yet, left out).
    pub transformer: Option<(&'a crate::magnetics::Build, f64)>,
    /// The output inductor of tab 3 (designed on the output side, a buck at Vin/n − Vf).
    pub choke: Choke<'a>,
    pub switching: &'a fsw::Build,
    pub capacitors: &'a fc::Build,
    pub thermal: &'a Thermal,
    pub paths: &'a Paths,
    /// Current-sense resistor in the main switch's path (Ω; 0 = none: voltage mode or sensing in the controller)
    /// (tab 7).
    pub sense: f64,
}

/// Where a loss is dissipated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Transformer,
    Inductor,
    Switch,
    Reset,
    Rectifier,
    Driver,
    Capacitors,
    Sense,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub group: Group,
    pub name: String,
    pub p: f64,
}

/// A semiconductor with its own thermal path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// Each main FET (two in the two-switch stage).
    MainFet,
    /// Each reset diode, or the clamp FET.
    Reset,
    Rectifier,
    Freewheel,
}

/// A device's loss and temperatures (each one of its kind).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Temp {
    pub device: Device,
    /// How many of them the stage has (the figures are for each).
    pub count: usize,
    pub p: f64,
    pub tj: f64,
    pub tc: Option<f64>,
    pub tj_max: f64,
}

/// The transformer's losses and temperature at one point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XfmrLoss {
    pub core: f64,
    pub copper: f64,
    /// Temperature from its own thermal model (°C; `None`: runs away) and its limit (ambient + allowed rise).
    pub t: Option<f64>,
    pub t_max: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub vin: f64,
    pub load: f64,
    pub p_out: f64,
    pub items: Vec<Item>,
    pub p_loss: f64,
    pub efficiency: f64,
    pub ambient: f64,
    pub transformer: Option<XfmrLoss>,
    pub choke: Option<ChokeLoss>,
    pub temps: Vec<Temp>,
    /// The stage at this point (with the losses it carries).
    pub point: Point,
    /// Losses the currents already carry (`Point::p_extra`) and the losses the stage has to carry here: all of them
    /// except the ideal diode drops (already in the stage), the input capacitors (fed from the source) and the gate
    /// drives (from their own supply) (E3).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
    /// Losses the source supplies besides the stage (E11): transformer and inductor core, C_oss, diode recovery, the
    /// reset / clamp part beyond its ideal drop, capacitor ESR (all banks). The gate drives: their own supply (E3).
    pub p_input_needed: f64,
}

impl Budget {
    pub fn group(&self, g: Group) -> f64 {
        self.items.iter().filter(|i| i.group == g).map(|i| i.p).sum()
    }

    pub fn temp(&self, d: Device) -> Option<&Temp> {
        self.temps.iter().find(|t| t.device == d)
    }
}

/// The ambient the budget uses: the transformer's (tab 3) when there is one, else the output inductor's, else the
/// thermal settings' (E8).
pub fn ambient(parts: &Parts) -> f64 {
    parts.transformer.map(|(b, _)| b.ambient).or(parts.choke.ambient()).unwrap_or(parts.thermal.ambient)
}

/// The spec's fed-back losses on the output side's input V' = Vin/n − Vf (the output inductor's models are indexed by
/// it): the same table with each Vin moved to its V'. The corners and the sliders' point map exactly as
/// `Spec::output_stage` does.
pub fn output_side_extra(spec: &Spec) -> Option<ExtraPower> {
    let e = spec.extra.as_ref()?;
    let m = |v: f64| v / spec.n - spec.vf;
    Some(ExtraPower {
        points: e.points.iter().map(|q| [m(q[0]), q[1], q[2]]).collect(),
        vins: e.vins.iter().map(|&v| m(v)).collect(),
        loads: e.loads.clone(),
        p: e.p.clone(),
        // The output side only needs what lengthens its duty.
        input: None,
    })
}

/// The budget at `vin`, `load` with the stage carrying `p_extra` (one pass). `spec` is the stage as built (tab 3's
/// ratios and Lm), `l_target` the output inductance of tab 2.
pub fn budget_with(spec: &Spec, l_target: f64, parts: &Parts, vin: f64, load: f64, p_extra: f64) -> Budget {
    let amb = ambient(parts);
    let out = Spec { extra: None, ..spec.clone() }.output_stage();
    let (_, choke) = parts.choke.at(&out, l_target, vin / spec.n - spec.vf, load, p_extra, amb);
    let l = choke.map_or(l_target, |c| c.l);
    let p = fw::operate_with(spec, l, vin, load, p_extra);
    let mut items = Vec::new();
    let transformer = parts.transformer.map(|(b, b_rem)| {
        let r = fx::evaluate(b, spec, &p, b_rem);
        XfmrLoss { core: r.p_core, copper: r.p_copper, t: r.converged.then_some(r.t), t_max: b.ambient + b.rise_max }
    });
    if let Some(x) = transformer {
        items.push(Item { group: Group::Transformer, name: "Core".into(), p: x.core });
        items.push(Item { group: Group::Transformer, name: "Copper".into(), p: x.copper });
    }
    if let Some(c) = choke {
        items.push(Item { group: Group::Inductor, name: "Core".into(), p: c.core });
        items.push(Item { group: Group::Inductor, name: "Copper".into(), p: c.copper });
    }
    let sw = parts.switching;
    let s = fsw::evaluate(spec, sw, &p);
    let k = s.switches as f64;
    for (name, x) in [("Conduction", s.p_cond), ("Turn-on", s.p_on), ("Turn-off", s.p_off), ("C_oss", s.p_coss), ("Diode recovery", s.p_recovery)] {
        items.push(Item { group: Group::Switch, name: name.into(), p: k * x });
    }
    let clamp = spec.variant == Variant::ActiveClamp;
    items.push(Item { group: Group::Reset, name: if clamp { "Clamp FET".into() } else { "Reset diode".into() }, p: s.reset.device() });
    let kind = |r: &crate::rectifier::Rectifier| if r.kind == Kind::Sync { "synchronous FET" } else { "diode" };
    items.push(Item { group: Group::Rectifier, name: format!("Rectifier {}", kind(&sw.rectifier)), p: s.rect.fitted.device() });
    items.push(Item { group: Group::Rectifier, name: format!("Freewheeling {}", kind(&sw.freewheel)), p: s.free.fitted.device() });
    let drives = [("Main FET gate", s.p_driver), ("Clamp FET gate", s.reset.drive), ("Synchronous FET gates", s.rect.fitted.drive + s.free.fitted.drive)];
    for (name, x) in drives {
        if x > 0.0 || name == "Main FET gate" {
            items.push(Item { group: Group::Driver, name: name.into(), p: x });
        }
    }
    if parts.sense > 0.0 {
        items.push(Item { group: Group::Sense, name: "Sense resistor".into(), p: crate::fwd_control::sense_loss(parts.sense, &p) });
    }
    let c = fc::evaluate(spec, parts.capacitors, &p);
    items.push(Item { group: Group::Capacitors, name: "Input capacitors".into(), p: c.input.loss });
    items.push(Item { group: Group::Capacitors, name: "Output capacitors".into(), p: c.output.loss });
    if let Some(x) = &c.clamp {
        items.push(Item { group: Group::Capacitors, name: "Clamp capacitor".into(), p: x.loss });
    }
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    let p_out = p.p_out;
    let th = parts.thermal;
    let n_reset = if spec.variant == Variant::TwoSwitch { 2 } else { 1 };
    let temp = |device: Device, count: usize, p: f64, path: &Path| {
        let (tj, tc) = path.temps(p, amb);
        Temp { device, count, p, tj, tc, tj_max: path.tj_max }
    };
    let temps = vec![
        temp(Device::MainFet, s.switches, s.p_fet, &th.fet),
        temp(Device::Reset, n_reset, s.reset.device() / n_reset as f64, &parts.paths.reset),
        temp(Device::Rectifier, 1, s.rect.fitted.device(), &th.rectifier(0)),
        temp(Device::Freewheel, 1, s.free.fitted.device(), &parts.paths.freewheel),
    ];
    let drive: f64 = drives.iter().map(|d| d.1).sum();
    // E11: what loses volt-seconds on the power path lengthens the duty (a drop); what averages no voltage across
    // it (a core loss across a winding, C_oss and recovery charge, the reset path, capacitor ESR) is only drawn from
    // the source.
    let cores = transformer.map_or(0.0, |x| x.core) + choke.map_or(0.0, |c| c.core);
    let caps = c.input.loss + c.output.loss + c.clamp.as_ref().map_or(0.0, |x| x.loss);
    let input_side = cores + k * (s.p_coss + s.p_recovery) + (s.reset.device() - p.p_reset) + caps;
    let needed = p_loss - p.p_rectifier - p.p_freewheel - p.p_reset - drive - input_side;
    Budget {
        vin,
        load,
        p_out,
        p_loss,
        efficiency: if p_out + p_loss > 0.0 { p_out / (p_out + p_loss) } else { 0.0 },
        ambient: amb,
        transformer,
        choke,
        temps,
        p_extra_used: p.p_extra,
        p_extra_needed: needed,
        p_input_needed: input_side,
        point: p,
        items,
    }
}

/// The budget with the spec's fed-back losses (`spec.extra`; the ideal stage without them).
pub fn budget(spec: &Spec, l_target: f64, parts: &Parts, vin: f64, load: f64) -> Budget {
    let mut b = budget_with(spec, l_target, parts, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    b.point.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    b
}

/// The self-consistent point: the losses the stage carries are fed back until they no longer change (one
/// substitution, then secant steps, as `ni_budget::solve`). Returns the budget and the passes.
pub fn solve(spec: &Spec, l_target: f64, parts: &Parts, vin: f64, load: f64) -> (Budget, usize) {
    let pass = |x: f64| budget_with(spec, l_target, parts, vin, load, x);
    let scale = (spec.vout * spec.iout * load).max(1.0);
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

/// Whether a solved budget settled: the stage carries the losses it finds.
pub fn balanced(b: &Budget) -> bool {
    let scale = b.p_out.max(1.0);
    b.p_extra_used.is_finite() && (b.p_extra_needed - b.p_extra_used).abs() < 1e-4 * scale
}

/// Solved points for `spec.extra`: exact at `points` (vin, load), a grid over Vin and load for the rest (as
/// `ni_budget::extra_power`). A point that does not settle keeps the ideal currents (0 W; `check` reports it).
pub fn extra_power(spec: &Spec, l_target: f64, parts: &Parts, points: &[(f64, f64)]) -> ExtraPower {
    const NV: usize = 7;
    let (a, b) = (spec.vin_min, spec.vin_max.max(spec.vin_min));
    let mut vins: Vec<f64> = (0..NV).map(|k| a + (b - a) * k as f64 / (NV - 1) as f64).collect();
    vins.dedup();
    let loads = vec![0.01, 0.1, 0.25, 0.4, 0.55, 0.7, 0.85, 1.0];
    let ideal = Spec { extra: None, ..spec.clone() };
    let at = |v: f64, l: f64| {
        let (bud, _) = solve(&ideal, l_target, parts, v, l);
        if balanced(&bud) { (bud.p_extra_used, bud.p_input_needed) } else { (0.0, 0.0) }
    };
    crate::ni_budget::split_table(vins, loads, points, at)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    TooHot { device: Device, vin: f64, tj: f64, limit: f64 },
    TransformerTooHot { vin: f64, t: f64, limit: f64 },
    TransformerRunaway { vin: f64 },
    InductorTooHot { vin: f64, t: f64, limit: f64 },
    InductorRunaway { vin: f64 },
    /// With the losses fed back, they do not settle at this point.
    NoLossBalance { vin: f64 },
}

/// Temperatures at Vin min and max, full load (with the spec's fed-back losses), and whether those settled.
pub fn check(spec: &Spec, l_target: f64, parts: &Parts) -> Vec<Problem> {
    let mut v = Vec::new();
    for vin in [spec.vin_min, spec.vin_max] {
        let b = budget(spec, l_target, parts, vin, 1.0);
        if spec.extra.is_some() && b.p_extra_used == 0.0 && b.p_extra_needed.abs() > 1e-3 * b.p_out.max(1.0) {
            v.push(Problem::NoLossBalance { vin });
        }
        for t in &b.temps {
            if t.tj > t.tj_max {
                v.push(Problem::TooHot { device: t.device, vin, tj: t.tj, limit: t.tj_max });
            }
        }
        match b.transformer {
            Some(XfmrLoss { t: None, .. }) => v.push(Problem::TransformerRunaway { vin }),
            Some(XfmrLoss { t: Some(t), t_max, .. }) if t > t_max => v.push(Problem::TransformerTooHot { vin, t, limit: t_max }),
            _ => {}
        }
        match b.choke {
            Some(ChokeLoss { t: None, t_max: Some(_), .. }) => v.push(Problem::InductorRunaway { vin }),
            Some(ChokeLoss { t: Some(t), t_max: Some(limit), .. }) if t > limit => v.push(Problem::InductorTooHot { vin, t, limit }),
            _ => {}
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forward::{suggest_l, suggest_lm, suggest_n};

    fn spec(variant: Variant) -> Spec {
        let mut s = Spec {
            variant,
            vin_min: 36.0,
            vin_max: 75.0,
            vout: 12.0,
            iout: 4.0,
            fsw: 200e3,
            vf: 0.5,
            ripple: 0.3,
            n: 0.0,
            lm: 0.0,
            n_reset: 1.0,
            extra: None,
        };
        s.n = suggest_n(&s, variant.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    struct Owned {
        sw: fsw::Build,
        caps: fc::Build,
        th: Thermal,
        paths: Paths,
    }

    fn owned(s: &Spec) -> Owned {
        Owned { sw: fsw::Build::new(s), caps: fc::Build::new(s, suggest_l(s)), th: Thermal::default(), paths: Paths::default() }
    }

    fn parts(o: &Owned) -> Parts<'_> {
        Parts { transformer: None, choke: Choke::None, switching: &o.sw, capacitors: &o.caps, thermal: &o.th, paths: &o.paths, sense: 0.0 }
    }

    /// The budget is the sum of the tab 4 and tab 5 results at the same point; the temperatures follow the paths.
    #[test]
    fn collects_the_tabs() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let o = owned(&s);
            let b = budget(&s, l, &parts(&o), s.vin_min, 1.0);
            let p = fw::operate(&s, l, s.vin_min, 1.0);
            let r4 = fsw::evaluate(&s, &o.sw, &p);
            let r5 = fc::evaluate(&s, &o.caps, &p);
            assert!((b.p_loss - (r4.total() + r5.loss)).abs() < 1e-12, "{v:?}: {} vs {}", b.p_loss, r4.total() + r5.loss);
            assert!((b.efficiency - b.p_out / (b.p_out + b.p_loss)).abs() < 1e-15);
            let fet = b.temp(Device::MainFet).unwrap();
            assert!((fet.tj - (o.th.ambient + r4.p_fet * o.th.fet.r_ja)).abs() < 1e-9);
            assert_eq!(fet.count, r4.switches);
            let reset = b.temp(Device::Reset).unwrap();
            assert!((reset.p * reset.count as f64 - r4.reset.device()).abs() < 1e-15);
        }
    }

    /// The solve settles; the solved stage carries what it finds, and the input power then covers output + losses
    /// minus what does not pass through the stage (input capacitors, gate drives).
    #[test]
    fn feedback_settles_and_balances() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let o = owned(&s);
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.1)] {
                let (b, n) = solve(&s, l, &parts(&o), vin, load);
                assert!(balanced(&b) && n < 12, "{v:?} {vin} {load}: {n} passes, {} vs {}", b.p_extra_used, b.p_extra_needed);
                // The source delivers the stage's power and the input-side losses; only the drives are outside (E3, E11).
                let outside = b.items.iter().filter(|i| i.group == Group::Driver).map(|i| i.p).sum::<f64>();
                let p_stage = b.point.vin * b.point.i_source + b.p_input_needed;
                assert!((p_stage - (b.p_out + b.p_loss - outside)).abs() < 1e-4 * b.p_out, "{v:?}: {p_stage} vs {}", b.p_out + b.p_loss - outside);
                assert!(b.point.duty > fw::operate(&s, l, vin, load).duty, "{v:?}");
            }
        }
    }

    /// The table moved to the output side gives the same losses at the same points.
    #[test]
    fn output_side_table() {
        let mut s = spec(Variant::SingleSwitch);
        let l = suggest_l(&s);
        let o = owned(&s);
        s.extra = Some(extra_power(&s, l, &parts(&o), &[(s.vin_min, 1.0), (50.0, 0.5)]));
        let e = s.extra.as_ref().unwrap();
        let m = output_side_extra(&s).unwrap();
        let out = s.output_stage();
        assert_eq!(m.at(out.vin_min, 1.0), e.at(s.vin_min, 1.0));
        assert_eq!(m.at(50.0 / s.n - s.vf, 0.5), e.at(50.0, 0.5));
        assert!((m.at(60.0 / s.n - s.vf, 0.3) - e.at(60.0, 0.3)).abs() < 1e-12);
        assert!(e.at(s.vin_min, 1.0) > 0.0);
    }

    /// E11: the input-side losses (cores, C_oss, recovery, the reset part, ESR) raise the input current by P/Vin but
    /// not the duty; the light-load duty stays near the ideal one (the input-side part no longer acts as a drop of
    /// P/I there).
    #[test]
    fn input_side_raises_current_not_duty() {
        for v in Variant::ALL {
            let mut s = spec(v);
            let l = suggest_l(&s);
            let o = owned(&s);
            let e = extra_power(&s, l, &parts(&o), &[(s.vin_min, 1.0), (s.vin_min, 0.1)]);
            s.extra = Some(e.clone());
            for load in [1.0, 0.1] {
                let x = e.at_input(s.vin_min, load);
                let p = fw::operate(&s, l, s.vin_min, load);
                let q = fw::operate_with(&s, l, s.vin_min, load, e.at(s.vin_min, load));
                assert!(x > 0.0, "{v:?} {load}");
                assert_eq!(p.duty, q.duty, "{v:?} {load}");
                assert!((p.i_source - q.i_source - x / s.vin_min).abs() < 1e-12 && (p.p_in - q.p_in - x).abs() < 1e-12, "{v:?}");
                assert!((s.vin_min * p.i_source / p.p_in - 1.0).abs() < 1e-9, "{v:?}");
                let ideal = fw::operate(&Spec { extra: None, ..s.clone() }, l, s.vin_min, load).duty;
                assert!(p.duty / ideal < 1.03, "{v:?} {load}: {} vs {ideal}", p.duty);
            }
        }
    }

    #[test]
    fn hot_parts_are_flagged() {
        let s = spec(Variant::TwoSwitch);
        let l = suggest_l(&s);
        let mut o = owned(&s);
        o.th.fet.r_ja = 1000.0;
        o.paths.freewheel.r_ja = 1000.0;
        let v = check(&s, l, &parts(&o));
        assert!(v.iter().any(|p| matches!(p, Problem::TooHot { device: Device::MainFet, .. })), "{v:?}");
        assert!(v.iter().any(|p| matches!(p, Problem::TooHot { device: Device::Freewheel, .. })), "{v:?}");
        assert!(!v.iter().any(|p| matches!(p, Problem::TooHot { device: Device::Rectifier, .. })), "{v:?}");
        let o = owned(&s);
        assert_eq!(check(&s, l, &parts(&o)), vec![]);
    }

    #[test]
    #[ignore]
    fn print_numbers() {
        for v in Variant::ALL {
            let s = spec(v);
            let l = suggest_l(&s);
            let o = owned(&s);
            for vin in [36.0, 48.0, 75.0] {
                let b0 = budget(&s, l, &parts(&o), vin, 1.0);
                let (b, n) = solve(&s, l, &parts(&o), vin, 1.0);
                println!("{v:?} {vin}: one pass loss {:.4} eff {:.4} needed {:.4} input {:.4}; solved loss {:.4} eff {:.4} carried {:.4} passes {n} duty {:.4} -> {:.4}", b0.p_loss, b0.efficiency, b0.p_extra_needed, b0.p_input_needed, b.p_loss, b.efficiency, b.p_extra_used, b0.point.duty, b.point.duty);
                for i in &b.items {
                    println!("   {:?} {} {:.4}", i.group, i.name, i.p);
                }
                for t in &b.temps {
                    println!("   {:?} x{} {:.4} W tj {:.1}", t.device, t.count, t.p, t.tj);
                }
            }
        }
    }
}
