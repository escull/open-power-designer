// SPDX-License-Identifier: GPL-3.0-or-later
//! Loss budget, efficiency and temperatures of the non-isolated stages (slice 2, tab 6): collects the inductor (the
//! tab 3 choice: ferrite core, off-the-shelf part or powder toroid), the switch and rectifier (tab 4) and the
//! capacitor ESR losses (tab 5) at one operating point, and feeds the losses the stage carries back into its
//! currents (`nonisolated::operate_with`) until they settle. Design note `design/ni_losses.md` (assumptions L1-L10).

use crate::budget::Thermal;
use crate::flyback::ExtraPower;
use crate::inductor as ind;
use crate::inductor_part as part;
use crate::magnetics as mag;
use crate::ni_capacitors as nc;
use crate::ni_switching as nsw;
use crate::nonisolated::{self as ni, Point, Spec};
use crate::powder;
use crate::rectifier::{Kind, Loss};

/// The inductor chosen on tab 3.
#[derive(Debug, Clone, Copy)]
pub enum Choke<'a> {
    /// Not designed yet: its losses are left out and the stage runs at the tab 2 inductance.
    None,
    Ferrite(&'a mag::Build),
    /// With the ambient set on the part's tab.
    Part(&'a part::Part, f64),
    Powder(&'a powder::Build),
}

/// The inductor's losses and temperature at one point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChokeLoss {
    /// Inductance the stage runs at (as built, or the chord of a swinging part over its swing) (H).
    pub l: f64,
    pub core: f64,
    pub copper: f64,
    /// Temperature from its own thermal model (°C; `None`: runs away, or a part without a rating) and its limit.
    pub t: Option<f64>,
    pub t_max: Option<f64>,
}

impl Choke<'_> {
    /// The stage at `vin`, `load` with this inductor (carrying `p_extra`), and the inductor's losses there.
    pub fn at(&self, spec: &Spec, l_target: f64, vin: f64, load: f64, p_extra: f64, ambient: f64) -> (Point, Option<ChokeLoss>) {
        let fed = Spec { extra: Some(single(vin, load, p_extra)), ..spec.clone() };
        match *self {
            Choke::None => (ni::operate_with(spec, l_target, vin, load, p_extra), None),
            Choke::Ferrite(b) => {
                let l = mag::inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap);
                let p = ni::operate_with(spec, l, vin, load, p_extra);
                let r = ind::evaluate(b, spec, &p);
                let t_max = b.ambient + b.rise_max;
                (p, Some(ChokeLoss { l, core: r.p_core, copper: r.winding.loss, t: r.converged.then_some(r.t), t_max: Some(t_max) }))
            }
            Choke::Part(x, _) => {
                let e = part::evaluate(&fed, x, vin, load, ambient);
                let t_max = (x.t_max > 0.0).then_some(x.t_max);
                (e.point.clone(), Some(ChokeLoss { l: e.l, core: e.p_core.unwrap_or(0.0), copper: e.p_cu, t: e.t.filter(|_| e.converged), t_max }))
            }
            Choke::Powder(b) => {
                let e = powder::evaluate(&fed, b, vin, load);
                (e.point.clone(), Some(ChokeLoss { l: e.l, core: e.p_core, copper: e.p_cu, t: e.converged.then_some(e.t), t_max: Some(b.ambient + b.rise_max) }))
            }
        }
    }

    /// Ambient of the inductor's own model (the semiconductors use the same one when there is one).
    pub fn ambient(&self) -> Option<f64> {
        match *self {
            Choke::Ferrite(b) => Some(b.ambient),
            Choke::Powder(b) => Some(b.ambient),
            Choke::Part(_, a) => Some(a),
            Choke::None => None,
        }
    }
}

/// An extra-power table holding one exact point.
fn single(vin: f64, load: f64, p: f64) -> ExtraPower {
    ExtraPower { points: vec![[vin, load, p]], ..Default::default() }
}

/// Everything the budget collects besides the power stage.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    pub choke: Choke<'a>,
    pub switching: &'a nsw::Build,
    pub capacitors: &'a nc::Build,
    pub thermal: &'a Thermal,
    /// Current-sense resistor in the switch path (Ω; 0 = none, voltage mode or sensing in the controller) (tab 7).
    pub sense: f64,
}

/// Where a loss is dissipated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Inductor,
    Switch,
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

#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub vin: f64,
    pub load: f64,
    pub p_out: f64,
    pub items: Vec<Item>,
    pub p_loss: f64,
    pub efficiency: f64,
    pub ambient: f64,
    pub choke: Option<ChokeLoss>,
    /// Switch and rectifier: device loss, junction and case (heatsink / cold wall) temperatures.
    pub p_fet: f64,
    pub tj_fet: f64,
    pub tc_fet: Option<f64>,
    pub rect: Loss,
    pub tj_rect: f64,
    pub tc_rect: Option<f64>,
    /// The stage at this point (with the losses it carries).
    pub point: Point,
    /// Losses the currents already carry (`Point::p_extra`) and the losses the stage has to carry here, as a drop on
    /// the inductor path: the conduction and copper losses, the switch's turn-on and turn-off, the rectifier beyond
    /// its ideal drop (already in the stage), the sense resistor (L3, L11).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
    /// Losses the source supplies besides the stage (L11): inductor core, C_oss, diode recovery, capacitor ESR (input
    /// and output). The gate drives come from their own supply (L3).
    pub p_input_needed: f64,
}

impl Budget {
    pub fn group(&self, g: Group) -> f64 {
        self.items.iter().filter(|i| i.group == g).map(|i| i.p).sum()
    }
}

/// The ambient the budget uses: the inductor's (tab 3) when it has one, else the thermal settings' (L8).
pub fn ambient(parts: &Parts) -> f64 {
    parts.choke.ambient().unwrap_or(parts.thermal.ambient)
}

/// The budget at `vin`, `load` with the stage carrying `p_extra` (one pass).
pub fn budget_with(spec: &Spec, l_target: f64, parts: &Parts, vin: f64, load: f64, p_extra: f64) -> Budget {
    let amb = ambient(parts);
    let (p, choke) = parts.choke.at(spec, l_target, vin, load, p_extra, amb);
    let l = choke.map_or(l_target, |c| c.l);
    let mut items = Vec::new();
    if let Some(c) = choke {
        items.push(Item { group: Group::Inductor, name: "Core".into(), p: c.core });
        items.push(Item { group: Group::Inductor, name: "Copper".into(), p: c.copper });
    }
    let s = nsw::evaluate(spec, l, parts.switching, &p);
    for (name, x) in [("Conduction", s.p_cond), ("Turn-on", s.p_on), ("Turn-off", s.p_off), ("C_oss", s.p_coss), ("Diode recovery", s.p_recovery)] {
        items.push(Item { group: Group::Switch, name: name.into(), p: x });
    }
    let sync = parts.switching.kind(spec.topology) == Kind::Sync;
    items.push(Item { group: Group::Rectifier, name: if sync { "Synchronous FET".into() } else { "Diode".into() }, p: s.rect.device() });
    items.push(Item { group: Group::Driver, name: "Main FET gate".into(), p: s.p_driver });
    if s.rect.drive > 0.0 {
        items.push(Item { group: Group::Driver, name: "Synchronous FET gate".into(), p: s.rect.drive });
    }
    if parts.sense > 0.0 {
        items.push(Item { group: Group::Sense, name: "Sense resistor".into(), p: crate::ni_control::sense_loss(parts.sense, &p) });
    }
    let c = nc::evaluate(spec, parts.capacitors, &p);
    items.push(Item { group: Group::Capacitors, name: "Input capacitors".into(), p: c.input.loss });
    items.push(Item { group: Group::Capacitors, name: "Output capacitors".into(), p: c.output.loss });
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    let p_out = p.p_out;
    let (tj_fet, tc_fet) = parts.thermal.fet.temps(s.p_fet, amb);
    let (tj_rect, tc_rect) = parts.thermal.rectifier(0).temps(s.rect.device(), amb);
    // L11: what loses volt-seconds on the power path lengthens the duty (a drop); what averages no voltage across
    // it (a core loss across a winding, C_oss and recovery charge, capacitor ESR) is only drawn from the source.
    let input_side = choke.map_or(0.0, |c| c.core) + s.p_coss + s.p_recovery + c.input.loss + c.output.loss;
    let needed = p_loss - p.p_rectifier - s.p_driver - s.rect.drive - input_side;
    Budget {
        vin,
        load,
        p_out,
        p_loss,
        efficiency: if p_out + p_loss > 0.0 { p_out / (p_out + p_loss) } else { 0.0 },
        ambient: amb,
        choke,
        p_fet: s.p_fet,
        tj_fet,
        tc_fet,
        rect: s.rect,
        tj_rect,
        tc_rect,
        p_extra_used: p.p_extra,
        p_extra_needed: needed,
        p_input_needed: input_side,
        point: p,
        items,
    }
}

/// The budget with the spec's fed-back losses (`spec.extra`; the ideal stage without them); its point draws the
/// input-side part from the source too.
pub fn budget(spec: &Spec, l_target: f64, parts: &Parts, vin: f64, load: f64) -> Budget {
    let mut b = budget_with(spec, l_target, parts, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    b.point.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    b
}

/// The self-consistent point: the losses the stage carries are fed back until they no longer change (one
/// substitution, then secant steps, as the flyback's `budget::solve`). Returns the budget and the passes.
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

/// Solved points for `spec.extra`: exact at `points` (vin, load), a grid over Vin and load for the rest (as the
/// flyback's `budget::extra_power`). A point that does not settle keeps the ideal currents (0 W; `check` reports it).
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
    split_table(vins, loads, points, at)
}

/// The two tables of solved losses (carried by the stage, drawn from the source: L11) from `at(vin, load)`.
pub fn split_table(vins: Vec<f64>, loads: Vec<f64>, points: &[(f64, f64)], at: impl Fn(f64, f64) -> (f64, f64)) -> ExtraPower {
    let grid: Vec<Vec<(f64, f64)>> = vins.iter().map(|&v| loads.iter().map(|&l| at(v, l)).collect()).collect();
    let pts: Vec<(f64, f64, (f64, f64))> = points.iter().map(|&(v, l)| (v, l, at(v, l))).collect();
    let input = ExtraPower {
        points: pts.iter().map(|q| [q.0, q.1, (q.2).1]).collect(),
        vins: vins.clone(),
        loads: loads.clone(),
        p: grid.iter().map(|r| r.iter().map(|x| x.1).collect()).collect(),
        input: None,
    };
    ExtraPower {
        points: pts.iter().map(|q| [q.0, q.1, (q.2).0]).collect(),
        vins,
        loads,
        p: grid.iter().map(|r| r.iter().map(|x| x.0).collect()).collect(),
        input: Some(Box::new(input)),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    FetTooHot { vin: f64, tj: f64, limit: f64 },
    RectifierTooHot { vin: f64, tj: f64, limit: f64 },
    InductorTooHot { vin: f64, t: f64, limit: f64 },
    InductorRunaway { vin: f64 },
    /// With the losses fed back, they do not settle at this point.
    NoLossBalance { vin: f64 },
}

/// Temperatures at Vin min and max, full load (with the spec's fed-back losses), and whether those settled.
pub fn check(spec: &Spec, l_target: f64, parts: &Parts) -> Vec<Problem> {
    let mut v = Vec::new();
    let th = parts.thermal;
    for vin in [spec.vin_min, spec.vin_max] {
        let b = budget(spec, l_target, parts, vin, 1.0);
        if spec.extra.is_some() && b.p_extra_used == 0.0 && b.p_extra_needed.abs() > 1e-3 * b.p_out.max(1.0) {
            v.push(Problem::NoLossBalance { vin });
        }
        if b.tj_fet > th.fet.tj_max {
            v.push(Problem::FetTooHot { vin, tj: b.tj_fet, limit: th.fet.tj_max });
        }
        let limit = th.rectifier(0).tj_max;
        if b.tj_rect > limit {
            v.push(Problem::RectifierTooHot { vin, tj: b.tj_rect, limit });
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
    use crate::nonisolated::suggest_l;
    use crate::topology::Topology;

    fn spec(topology: Topology, vin: (f64, f64), vout: f64, iout: f64) -> Spec {
        Spec { topology, vin_min: vin.0, vin_max: vin.1, vout, iout, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    fn all() -> Vec<Spec> {
        vec![
            spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::SyncBuck, (36.0, 60.0), 12.0, 5.0),
            spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0),
            spec(Topology::InvertingBuckBoost, (10.0, 14.0), 15.0, 0.7),
        ]
    }

    /// The budget is the sum of the tab 4 and tab 5 results at the same point; with an off-the-shelf part, its losses.
    #[test]
    fn collects_the_tabs() {
        for s in all() {
            let l = suggest_l(&s);
            let (sw, caps, th) = (nsw::Build::new(&s), nc::Build::new(&s), Thermal::default());
            let parts = Parts { choke: Choke::None, switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
            let b = budget(&s, l, &parts, s.vin_min, 1.0);
            let p = ni::operate(&s, l, s.vin_min, 1.0);
            let r4 = nsw::evaluate(&s, l, &sw, &p);
            let r5 = nc::evaluate(&s, &caps, &p);
            assert!((b.p_loss - (r4.total() + r5.loss)).abs() < 1e-12, "{:?}", s.topology);
            assert!((b.efficiency - b.p_out / (b.p_out + b.p_loss)).abs() < 1e-15);
            assert!((b.tj_fet - (th.ambient + r4.p_fet * th.fet.r_ja)).abs() < 1e-9);
        }
        let s = spec(Topology::Buck, (36.0, 60.0), 12.0, 5.0);
        let x = part::examples().remove(0);
        let (sw, caps, th) = (nsw::Build::new(&s), nc::Build::new(&s), Thermal::default());
        let parts = Parts { choke: Choke::Part(&x, th.ambient), switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
        let b = budget(&s, suggest_l(&s), &parts, 48.0, 1.0);
        let e = part::evaluate(&s, &x, 48.0, 1.0, th.ambient);
        assert!((b.group(Group::Inductor) - e.p_total).abs() < 1e-12);
        assert_eq!(b.point, e.point);
    }

    /// The solve settles; the solved stage carries what it finds, and the input power then covers output + losses
    /// minus what does not pass through the stage (input capacitors, gate drives).
    #[test]
    fn feedback_settles_and_balances() {
        for s in all() {
            let l = suggest_l(&s);
            let (sw, caps, th) = (nsw::Build::new(&s), nc::Build::new(&s), Thermal::default());
            let parts = Parts { choke: Choke::None, switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 0.1)] {
                let (b, n) = solve(&s, l, &parts, vin, load);
                assert!(balanced(&b) && n < 12, "{:?} {vin} {load}: {n} passes, {} vs {}", s.topology, b.p_extra_used, b.p_extra_needed);
                // The source delivers the stage's power and the input-side losses; only the drives are outside (L3, L11).
                let outside = b.items.iter().filter(|i| i.group == Group::Driver).map(|i| i.p).sum::<f64>();
                let p_stage = b.point.vin * b.point.i_source + b.p_input_needed;
                assert!((p_stage - (b.p_out + b.p_loss - outside)).abs() < 1e-4 * b.p_out, "{:?}: {p_stage} vs {}", s.topology, b.p_out + b.p_loss - outside);
            }
        }
    }

    /// A synchronous FET that loses less than the tab 1 Vf·I gives a negative extra power: the stage gets a
    /// little easier than the ideal one.
    #[test]
    fn sync_corrects_the_vf_drop() {
        let s = spec(Topology::Buck, (10.0, 14.0), 1.8, 10.0);
        let l = suggest_l(&s);
        let mut sw = nsw::Build::new(&s);
        sw.rectifier.kind = Kind::Sync;
        let (caps, th) = (nc::Build::new(&s), Thermal::default());
        let parts = Parts { choke: Choke::None, switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
        let (b, _) = solve(&s, l, &parts, 12.0, 1.0);
        assert!(balanced(&b) && b.p_extra_used < 0.0, "{}", b.p_extra_used);
        assert!(b.point.duty < ni::operate(&s, l, 12.0, 1.0).duty);
    }

    #[test]
    fn hot_parts_are_flagged() {
        let s = spec(Topology::Boost, (12.0, 24.0), 48.0, 2.0);
        let l = suggest_l(&s);
        let (sw, caps) = (nsw::Build::new(&s), nc::Build::new(&s));
        let mut th = Thermal::default();
        th.fet.r_ja = 1000.0;
        th.rectifiers = vec![crate::budget::Path::free_air(1000.0, 125.0)];
        let parts = Parts { choke: Choke::None, switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
        let v = check(&s, l, &parts);
        assert!(v.iter().any(|p| matches!(p, Problem::FetTooHot { .. })) && v.iter().any(|p| matches!(p, Problem::RectifierTooHot { .. })), "{v:?}");
    }
}
