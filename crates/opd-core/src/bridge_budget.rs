// SPDX-License-Identifier: GPL-3.0-or-later
//! Loss budget, efficiency and temperatures of the bridge family (slice 5, tab 6): collects the transformer and the output
//! inductor(s) (tab 3), the main FETs, the push-pull's leakage clamp and the rectifiers (tab 4) and the capacitor ESR losses
//! (tab 5) at one operating point, and feeds the losses the stage carries back into its currents (`bridge::operate_with`) until
//! they settle, as the forward family's `fwd_budget`. Design note `design/bridge_losses.md` (assumptions L1-L8).

use crate::bridge::{self as br, Point, Spec, Variant};
use crate::bridge_capacitors as bc;
use crate::bridge_control as bctl;
use crate::bridge_switching as bsw;
use crate::bridge_transformer as bx;
use crate::budget::{Path, Thermal};
use crate::flyback::ExtraPower;
use crate::ni_budget::{Choke, ChokeLoss};
use crate::rectifier::Kind;

/// Everything the budget collects besides the power stage.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    /// The transformer of tab 3 (None: not designed yet, left out).
    pub transformer: Option<&'a crate::magnetics::Build>,
    /// The output inductor of tab 3 (one of the two of a current doubler).
    pub choke: Choke<'a>,
    pub switching: &'a bsw::Build,
    pub capacitors: &'a bc::Build,
    pub thermal: &'a Thermal,
    /// Current-sense resistor in the bridge's common return (Ω; 0 = none: voltage mode or sensing in the controller) (tab 7).
    pub sense: f64,
}

/// Where a loss is dissipated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Transformer,
    Inductor,
    Switch,
    Clamp,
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
    /// Each main FET (two or four).
    MainFet,
    /// Each rectifier device (two or four).
    Rectifier,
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
    /// Losses the currents already carry (`Point::p_extra`) and the losses the stage has to carry here: all of them except the
    /// ideal diode drops (already in the stage), the input-side ones and the gate drives (L3).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
    /// Losses the source supplies besides the stage (L4): transformer and inductor cores, C_oss, diode recovery in the main FETs,
    /// the leakage clamp, capacitor ESR (all banks). The gate drives: their own supply.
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

/// The ambient the budget uses: the transformer's (tab 3) when there is one, else the output inductor's, else the thermal
/// settings' (L6).
pub fn ambient(parts: &Parts) -> f64 {
    parts.transformer.map(|b| b.ambient).or(parts.choke.ambient()).unwrap_or(parts.thermal.ambient)
}

/// How much of the stage's extra losses one output inductor's unit carries (the doubler's two units split them).
fn unit_share(spec: &Spec) -> f64 {
    if spec.secondary == br::Secondary::CurrentDoubler { 0.5 } else { 1.0 }
}

/// The spec's fed-back losses on the output side's input (the unit's V' at each Vin; the output inductor's models are indexed by it):
/// the same table with each Vin moved to its V' and, for a current doubler, the losses split between its two units.
pub fn output_side_extra(spec: &Spec) -> Option<ExtraPower> {
    let e = spec.extra.as_ref()?;
    let (m, k) = (|v: f64| spec.unit_vin(v), unit_share(spec));
    Some(ExtraPower {
        points: e.points.iter().map(|q| [m(q[0]), q[1], q[2] * k]).collect(),
        vins: e.vins.iter().map(|&v| m(v)).collect(),
        loads: e.loads.clone(),
        p: e.p.iter().map(|row| row.iter().map(|x| x * k).collect()).collect(),
        input: None,
    })
}

/// The budget at `vin`, `load` with the stage carrying `p_extra` (one pass). `spec` is the stage as built (tab 3's ratio and Lm,
/// tab 5's mid capacitor), `l_target` the output inductance of tab 2.
pub fn budget_with(spec: &Spec, l_target: f64, parts: &Parts, vin: f64, load: f64, p_extra: f64) -> Budget {
    let amb = ambient(parts);
    let unit = Spec { extra: None, ..spec.clone() }.unit_spec();
    let (_, choke) = parts.choke.at(&unit, l_target, spec.unit_vin(vin), load, p_extra * unit_share(spec), amb);
    let l = choke.map_or(l_target, |c| c.l);
    let p = br::operate_with(spec, l, vin, load, p_extra);
    let mut items = Vec::new();
    let transformer = parts.transformer.map(|b| {
        let r = bx::evaluate(b, spec, &p);
        XfmrLoss { core: r.p_core, copper: r.p_copper, t: r.converged.then_some(r.t), t_max: b.ambient + b.rise_max }
    });
    if let Some(x) = transformer {
        items.push(Item { group: Group::Transformer, name: "Core".into(), p: x.core });
        items.push(Item { group: Group::Transformer, name: "Copper".into(), p: x.copper });
    }
    // A current doubler has two identical inductors: each carries half the current, the budget counts both.
    let copies = if spec.secondary == br::Secondary::CurrentDoubler { 2.0 } else { 1.0 };
    if let Some(c) = choke {
        items.push(Item { group: Group::Inductor, name: "Core".into(), p: copies * c.core });
        items.push(Item { group: Group::Inductor, name: "Copper".into(), p: copies * c.copper });
    }
    let sw = parts.switching;
    let s = bsw::evaluate(spec, sw, &p);
    let (k, nr) = (s.switches as f64, s.n_rect as f64);
    for (name, x) in [("Conduction", s.p_cond), ("Turn-on", s.p_on), ("Turn-off", s.p_off), ("C_oss", s.p_coss), ("Diode recovery", s.p_recovery)] {
        items.push(Item { group: Group::Switch, name: name.into(), p: k * x });
    }
    if spec.variant == Variant::PushPull {
        items.push(Item { group: Group::Clamp, name: "Leakage clamp".into(), p: k * s.p_clamp });
    }
    let kind = if sw.rectifier.kind == Kind::Sync { "synchronous FETs" } else { "diodes" };
    items.push(Item { group: Group::Rectifier, name: format!("Rectifier {kind}"), p: nr * s.rect.fitted.device() });
    let drives = [("Main FET gates", s.p_driver), ("Synchronous FET gates", nr * s.rect.fitted.drive)];
    for (name, x) in drives {
        if x > 0.0 || name == "Main FET gates" {
            items.push(Item { group: Group::Driver, name: name.into(), p: x });
        }
    }
    if parts.sense > 0.0 {
        items.push(Item { group: Group::Sense, name: "Sense resistor".into(), p: bctl::sense_loss(parts.sense, &p) });
    }
    let c = bc::evaluate(spec, l, parts.capacitors, &p);
    items.push(Item { group: Group::Capacitors, name: "Input capacitors".into(), p: c.input.loss });
    items.push(Item { group: Group::Capacitors, name: "Output capacitors".into(), p: c.output.loss });
    if let Some(x) = &c.mid {
        let (name, n) = if spec.variant == Variant::HalfBridge { ("Split capacitors (both)", 2.0) } else { ("Blocking capacitor", 1.0) };
        items.push(Item { group: Group::Capacitors, name: name.into(), p: n * x.loss });
    }
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    let p_out = p.p_out;
    let th = parts.thermal;
    let temp = |device: Device, count: usize, p: f64, path: &Path| {
        let (tj, tc) = path.temps(p, amb);
        Temp { device, count, p, tj, tc, tj_max: path.tj_max }
    };
    let temps = vec![temp(Device::MainFet, s.switches, s.p_fet, &th.fet), temp(Device::Rectifier, s.n_rect, s.rect.fitted.device(), &th.rectifier(0))];
    let drive: f64 = drives.iter().map(|d| d.1).sum();
    // L4: what loses volt-seconds on the power path lengthens the duty (a drop); what averages no voltage across it (a core loss across a
    // winding, C_oss and recovery charge, the leakage clamp, capacitor ESR) is only drawn from the source.
    let cores = transformer.map_or(0.0, |x| x.core) + choke.map_or(0.0, |x| copies * x.core);
    let caps = c.loss;
    let input_side = cores + k * (s.p_coss + s.p_recovery + s.p_clamp) + caps;
    let needed = p_loss - p.p_rectifier - drive - input_side;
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

/// The self-consistent point: the losses the stage carries are fed back until they no longer change (one substitution, then secant
/// steps, as `fwd_budget::solve`). Returns the budget and the passes.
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

/// Solved points for `spec.extra`: exact at `points` (vin, load), a grid over Vin and load for the rest. A point that does not
/// settle keeps the ideal currents (0 W; `check` reports it).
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
    use crate::bridge::{suggest_l, suggest_lm, suggest_n, Secondary};

    fn spec(v: Variant, sec: Secondary) -> Spec {
        let mut s = Spec::starter(v, sec);
        s.vs_mismatch = 0.0;
        if v == Variant::FullBridge {
            s.c_block = Some(4.7e-6);
        }
        s.n = suggest_n(&s, v.default_dmax());
        s.lm = suggest_lm(&s, 0.1);
        s
    }

    struct Owned {
        sw: bsw::Build,
        caps: bc::Build,
        th: Thermal,
    }

    fn owned(s: &Spec) -> Owned {
        Owned { sw: bsw::Build::new(s), caps: bc::Build::new(s, suggest_l(s)), th: Thermal::default() }
    }

    fn parts(o: &Owned) -> Parts<'_> {
        Parts { transformer: None, choke: Choke::None, switching: &o.sw, capacitors: &o.caps, thermal: &o.th, sense: 0.0 }
    }

    /// The budget is the sum of the tab 4 and tab 5 results at the same point; the temperatures follow the paths.
    #[test]
    fn collects_the_tabs() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let l = suggest_l(&s);
                let o = owned(&s);
                let b = budget(&s, l, &parts(&o), s.vin_min, 1.0);
                let p = br::operate(&s, l, s.vin_min, 1.0);
                let r4 = bsw::evaluate(&s, &o.sw, &p);
                let r5 = bc::evaluate(&s, l, &o.caps, &p);
                assert!((b.p_loss - (r4.total() + r5.loss)).abs() < 1e-9, "{v:?}/{sec:?}: {} vs {}", b.p_loss, r4.total() + r5.loss);
                assert!((b.efficiency - b.p_out / (b.p_out + b.p_loss)).abs() < 1e-15);
                let fet = b.temp(Device::MainFet).unwrap();
                assert!((fet.tj - (o.th.ambient + r4.p_fet * o.th.fet.r_ja)).abs() < 1e-9);
                assert_eq!(fet.count, r4.switches);
                let r = b.temp(Device::Rectifier).unwrap();
                assert_eq!(r.count, r4.n_rect);
            }
        }
    }

    /// The solve settles; the solved stage carries what it finds, and the source then delivers output + losses minus the gate
    /// drives (their own supply).
    #[test]
    fn feedback_settles_and_balances() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let l = suggest_l(&s);
                let o = owned(&s);
                for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.5)] {
                    let (b, n) = solve(&s, l, &parts(&o), vin, load);
                    assert!(balanced(&b) && n < 12, "{v:?}/{sec:?} {vin} {load}: {n} passes, {} vs {}", b.p_extra_used, b.p_extra_needed);
                    let outside = b.items.iter().filter(|i| i.group == Group::Driver).map(|i| i.p).sum::<f64>();
                    let p_stage = b.point.vin * b.point.i_source + b.p_input_needed;
                    assert!((p_stage - (b.p_out + b.p_loss - outside)).abs() < 2e-3 * b.p_out, "{v:?}/{sec:?} {vin} {load}: {p_stage} vs {}", b.p_out + b.p_loss - outside);
                    assert!(b.point.duty > br::operate(&s, l, vin, load).duty, "{v:?}/{sec:?}");
                }
            }
        }
    }

    /// The output-side table carries the same losses at the unit's input (a doubler: half each).
    #[test]
    fn output_side_table_maps_the_input() {
        for sec in Secondary::ALL {
            let s = spec(Variant::FullBridge, sec);
            let l = suggest_l(&s);
            let o = owned(&s);
            let fed = Spec { extra: Some(extra_power(&s, l, &parts(&o), &[(s.vin_min, 1.0), (s.vin_max, 1.0), (48.0, 0.7)])), ..s.clone() };
            let side = output_side_extra(&fed).unwrap();
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (48.0, 0.7)] {
                let want = fed.extra.as_ref().unwrap().at(vin, load) * unit_share(&fed);
                assert!((side.at(fed.unit_vin(vin), load) - want).abs() < 1e-12, "{sec:?} {vin}");
            }
        }
    }

    /// An overheating FET and a missing balance are reported.
    #[test]
    fn checks() {
        let s = spec(Variant::PushPull, Secondary::CenterTap);
        let l = suggest_l(&s);
        let mut o = owned(&s);
        // 20 A through diodes (5 W each in free air) is too hot, as tab 4's suggestion says: synchronous FETs.
        assert!(check(&s, l, &parts(&o)).iter().any(|p| matches!(p, Problem::TooHot { device: Device::Rectifier, .. })));
        o.sw.rectifier.kind = Kind::Sync;
        o.th.rectifiers = vec![Path::free_air(10.0, 125.0)];
        assert!(check(&s, l, &parts(&o)).is_empty(), "{:?}", check(&s, l, &parts(&o)));
        o.th.fet.r_ja = 1000.0;
        assert!(check(&s, l, &parts(&o)).iter().any(|p| matches!(p, Problem::TooHot { device: Device::MainFet, .. })));
    }
}
