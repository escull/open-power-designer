// SPDX-License-Identifier: GPL-3.0-or-later
//! Loss budget, efficiency and temperatures of the SEPIC (slice 6, tab 6): collects the inductors (the tab 3 ferrite designs),
//! the switch and diode (tab 4) and the capacitor ESR losses (tab 5) at one operating point, and feeds the losses the stage carries
//! back into its currents (`sepic::operate_with`) until they settle. Same method as `ni_budget` (design note `design/ni_losses.md`,
//! L1-L11); SEPIC specifics in `design/sepic_losses.md`.

use crate::budget::Thermal;
use crate::flyback::ExtraPower;
use crate::magnetics as mag;
use crate::ni_budget::{split_table, Group, Item};
use crate::ni_switching as nsw;
use crate::rectifier::Loss;
use crate::sepic::{self, Parts as Stage, Point, Spec};
use crate::sepic_capacitors as sc;
use crate::sepic_inductor::{self as si, Which};

/// Everything the budget collects besides the power stage.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    /// The tab 2 inductances and coupling (the stage runs at the as-built ones when inductors are given).
    pub stage: &'a Stage,
    /// The tab 3 designs: none (not designed yet: their losses are left out), one for the coupled inductor, two (L1, L2) otherwise.
    pub inductors: &'a [&'a mag::Build],
    pub switching: &'a nsw::Build,
    pub capacitors: &'a sc::Build,
    pub thermal: &'a Thermal,
    /// Current-sense resistor in the switch path (Ω; 0 = none: voltage mode or sensing in the controller) (tab 7).
    pub sense: f64,
}

/// One inductor's losses and temperature at one point.
#[derive(Debug, Clone, PartialEq)]
pub struct InductorLoss {
    pub name: &'static str,
    /// Winding self-inductance as built (H).
    pub l: f64,
    pub core: f64,
    pub copper: f64,
    /// DC resistance of each winding (Ω), for the control loop's damping.
    pub rdc: Vec<f64>,
    /// Temperature from its own thermal model (°C; `None`: runs away) and its limit.
    pub t: Option<f64>,
    pub t_max: f64,
}

fn which_of(coupled: bool, k: usize) -> Which {
    match (coupled, k) {
        (true, _) => Which::Coupled,
        (false, 0) => Which::L1,
        _ => Which::L2,
    }
}

fn which_name(w: Which) -> &'static str {
    match w {
        Which::L1 => "L1",
        Which::L2 => "L2",
        Which::Coupled => "Coupled inductor",
    }
}

impl Parts<'_> {
    /// The reactive parts the stage runs at: the as-built inductances of the tab 3 designs (missing ones from tab 2) and the C1 bank.
    pub fn built(&self) -> Stage {
        let l = |k: usize, fallback: f64| self.inductors.get(k).map_or(fallback, |b| mag::inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap));
        let c1 = self.capacitors.c1.capacitance();
        let c1 = if c1 > 0.0 { c1 } else { self.stage.c1 };
        if self.stage.coupled {
            Stage { l1: l(0, self.stage.l1), c1, ..*self.stage }
        } else {
            Stage { l1: l(0, self.stage.l1), l2: l(1, self.stage.l2), c1, ..*self.stage }
        }
    }

    /// The stage at `vin`, `load` carrying `p_extra`, and the inductors' losses there.
    pub fn at(&self, spec: &Spec, vin: f64, load: f64, p_extra: f64) -> (Point, Vec<InductorLoss>) {
        let built = self.built();
        let p = sepic::operate_with(spec, &built, vin, load, p_extra);
        let n_ind = if self.stage.coupled { 1 } else { 2 };
        let losses = self
            .inductors
            .iter()
            .take(n_ind)
            .enumerate()
            .map(|(k, b)| {
                let which = which_of(self.stage.coupled, k);
                let st = si::Stage { spec, parts: &built, which };
                let r = si::evaluate(b, spec.fsw, &st.op_of(&p));
                InductorLoss {
                    name: which_name(which),
                    l: r.l,
                    core: r.p_core,
                    copper: r.windings.iter().map(|w| w.loss).sum(),
                    rdc: r.windings.iter().map(|w| w.rdc).collect(),
                    t: r.converged.then_some(r.t),
                    t_max: b.ambient + b.rise_max,
                }
            })
            .collect();
        (p, losses)
    }

    /// Ambient the budget uses: the first inductor's (tab 3), else the thermal settings'.
    pub fn ambient(&self) -> f64 {
        self.inductors.first().map_or(self.thermal.ambient, |b| b.ambient)
    }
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
    pub inductors: Vec<InductorLoss>,
    /// Switch and diode: device loss, junction and case temperatures.
    pub p_fet: f64,
    pub tj_fet: f64,
    pub tc_fet: Option<f64>,
    pub diode: Loss,
    pub tj_diode: f64,
    pub tc_diode: Option<f64>,
    /// The stage at this point (with the losses it carries).
    pub point: Point,
    /// Losses the currents already carry (`Point::p_extra`) and the losses the stage has to carry here, as a drop in series with
    /// the output current path: everything except the diode's ideal drop (already in the stage), the gate drives and what is only
    /// drawn from the source (inductor core, C_oss, diode recovery, capacitor ESR).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
    /// Losses the source supplies besides the stage.
    pub p_input_needed: f64,
}

impl Budget {
    /// Winding resistances (Ω) of the tab 3 designs in the order of the windings (L1, L2; for the coupled inductor winding 1, 2); 0 when not designed.
    pub fn winding_r(&self) -> (f64, f64) {
        let all: Vec<f64> = self.inductors.iter().flat_map(|i| i.rdc.clone()).collect();
        (all.first().copied().unwrap_or(0.0), all.get(1).copied().unwrap_or(0.0))
    }

    pub fn group(&self, g: Group) -> f64 {
        self.items.iter().filter(|i| i.group == g).map(|i| i.p).sum()
    }
}

/// The budget at `vin`, `load` with the stage carrying `p_extra` (one pass).
pub fn budget_with(spec: &Spec, parts: &Parts, vin: f64, load: f64, p_extra: f64) -> Budget {
    let amb = parts.ambient();
    let (p, inductors) = parts.at(spec, vin, load, p_extra);
    let mut items = Vec::new();
    for c in &inductors {
        items.push(Item { group: Group::Inductor, name: format!("{} core", c.name), p: c.core });
        items.push(Item { group: Group::Inductor, name: format!("{} copper", c.name), p: c.copper });
    }
    let s = crate::sepic_switching::evaluate(spec, parts.switching, &p);
    for (name, x) in [("Conduction", s.p_cond), ("Turn-on", s.p_on), ("Turn-off", s.p_off), ("C_oss", s.p_coss), ("Diode recovery", s.p_recovery)] {
        items.push(Item { group: Group::Switch, name: name.into(), p: x });
    }
    items.push(Item { group: Group::Rectifier, name: "Diode".into(), p: s.diode.device() });
    items.push(Item { group: Group::Driver, name: "Main FET gate".into(), p: s.p_driver });
    if parts.sense > 0.0 {
        items.push(Item { group: Group::Sense, name: "Sense resistor".into(), p: crate::sepic_control::sense_loss(parts.sense, &p) });
    }
    let c = sc::evaluate(spec, parts.capacitors, &p);
    items.push(Item { group: Group::Capacitors, name: "Input capacitors".into(), p: c.input.loss });
    items.push(Item { group: Group::Capacitors, name: "Coupling capacitor".into(), p: c.c1.loss });
    let p_damper = parts.stage.damper.map_or(0.0, |d| d.loss(p.v_c1_ripple, spec.fsw));
    if p_damper > 0.0 {
        items.push(Item { group: Group::Capacitors, name: "C1 damper resistor".into(), p: p_damper });
    }
    items.push(Item { group: Group::Capacitors, name: "Output capacitors".into(), p: c.output.loss });
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    let p_out = p.p_out;
    let (tj_fet, tc_fet) = parts.thermal.fet.temps(s.p_fet, amb);
    let (tj_diode, tc_diode) = parts.thermal.rectifier(0).temps(s.diode.device(), amb);
    let input_side = inductors.iter().map(|c| c.core).sum::<f64>() + s.p_coss + s.p_recovery + c.input.loss + c.c1.loss + p_damper + c.output.loss;
    let needed = p_loss - p.p_diode - s.p_driver - input_side;
    Budget {
        vin,
        load,
        p_out,
        p_loss,
        efficiency: if p_out + p_loss > 0.0 { p_out / (p_out + p_loss) } else { 0.0 },
        ambient: amb,
        inductors,
        p_fet: s.p_fet,
        tj_fet,
        tc_fet,
        diode: s.diode,
        tj_diode,
        tc_diode,
        p_extra_used: p.p_extra,
        p_extra_needed: needed,
        p_input_needed: input_side,
        point: p,
        items,
    }
}

/// The budget with the spec's fed-back losses (`spec.extra`; the ideal stage without them); its point draws the input-side part too.
pub fn budget(spec: &Spec, parts: &Parts, vin: f64, load: f64) -> Budget {
    let mut b = budget_with(spec, parts, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    b.point.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    b
}

/// The self-consistent point: the losses the stage carries are fed back until they no longer change (one substitution, then
/// secant steps, as `ni_budget::solve`). Returns the budget and the passes.
pub fn solve(spec: &Spec, parts: &Parts, vin: f64, load: f64) -> (Budget, usize) {
    let pass = |x: f64| budget_with(spec, parts, vin, load, x);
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

/// Solved points for `spec.extra`: exact at `points` (vin, load), a grid over Vin and load for the rest. A point that does not settle
/// keeps the ideal currents (0 W; `check` reports it).
pub fn extra_power(spec: &Spec, parts: &Parts, points: &[(f64, f64)]) -> ExtraPower {
    const NV: usize = 7;
    let (a, b) = (spec.vin_min, spec.vin_max.max(spec.vin_min));
    let mut vins: Vec<f64> = (0..NV).map(|k| a + (b - a) * k as f64 / (NV - 1) as f64).collect();
    vins.dedup();
    let loads = vec![0.01, 0.1, 0.25, 0.4, 0.55, 0.7, 0.85, 1.0];
    let ideal = Spec { extra: None, ..spec.clone() };
    let at = |v: f64, l: f64| {
        let (bud, _) = solve(&ideal, parts, v, l);
        if balanced(&bud) { (bud.p_extra_used, bud.p_input_needed) } else { (0.0, 0.0) }
    };
    split_table(vins, loads, points, at)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    FetTooHot { vin: f64, tj: f64, limit: f64 },
    DiodeTooHot { vin: f64, tj: f64, limit: f64 },
    InductorTooHot { name: &'static str, vin: f64, t: f64, limit: f64 },
    InductorRunaway { name: &'static str, vin: f64 },
    /// With the losses fed back, they do not settle at this point.
    NoLossBalance { vin: f64 },
}

/// Temperatures at Vin min and max, full load (with the spec's fed-back losses), and whether those settled.
pub fn check(spec: &Spec, parts: &Parts) -> Vec<Problem> {
    let mut v = Vec::new();
    let th = parts.thermal;
    for vin in [spec.vin_min, spec.vin_max] {
        let b = budget(spec, parts, vin, 1.0);
        if spec.extra.is_some() && b.p_extra_used == 0.0 && b.p_extra_needed.abs() > 1e-3 * b.p_out.max(1.0) {
            v.push(Problem::NoLossBalance { vin });
        }
        if b.tj_fet > th.fet.tj_max {
            v.push(Problem::FetTooHot { vin, tj: b.tj_fet, limit: th.fet.tj_max });
        }
        let limit = th.rectifier(0).tj_max;
        if b.tj_diode > limit {
            v.push(Problem::DiodeTooHot { vin, tj: b.tj_diode, limit });
        }
        for c in &b.inductors {
            match c.t {
                None => v.push(Problem::InductorRunaway { name: c.name, vin }),
                Some(t) if t > c.t_max => v.push(Problem::InductorTooHot { name: c.name, vin, t, limit: c.t_max }),
                _ => {}
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sepic::{suggest_c1, suggest_l};
    use crate::sepic_switching::new_build;

    fn spec() -> Spec {
        Spec { vin_min: 6.0, vin_max: 15.0, vout: 12.0, iout: 1.5, fsw: 300e3, vf: 0.5, ripple1: 0.3, ripple2: 0.3, c1_ripple: 0.1, variant: crate::sepic::Variant::Sepic, extra: None }
    }

    fn stages(s: &Spec) -> Vec<Stage> {
        let (l1, l2) = suggest_l(s, false, 0.0);
        let (lw, _) = suggest_l(s, true, 0.95);
        vec![Stage::single(l1, l2, suggest_c1(s)), Stage::coupled(lw, 0.95, suggest_c1(s))]
    }

    /// The budget is the sum of the tab 4 and tab 5 results at the same point (no inductors designed).
    #[test]
    fn collects_the_tabs() {
        let s = spec();
        for stage in stages(&s) {
            let (sw, caps, th) = (new_build(&s), sc::Build::new(&s, stage.c1), Thermal::default());
            let parts = Parts { stage: &stage, inductors: &[], switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
            let b = budget(&s, &parts, s.vin_min, 1.0);
            let p = sepic::operate(&s, &parts.built(), s.vin_min, 1.0);
            let r4 = crate::sepic_switching::evaluate(&s, &sw, &p);
            let r5 = sc::evaluate(&s, &caps, &p);
            assert!((b.p_loss - (r4.total() + r5.loss)).abs() < 1e-12, "coupled {}", stage.coupled);
            assert!((b.efficiency - b.p_out / (b.p_out + b.p_loss)).abs() < 1e-15);
            assert!((b.tj_fet - (th.ambient + r4.p_fet * th.fet.r_ja)).abs() < 1e-9);
        }
    }

    /// Inductor designs add their core and copper losses, one set per inductor (two separate, one coupled).
    #[test]
    fn inductor_losses_join() {
        use crate::magnetics::{Core, LossFit, Material, RhoBand, Wire};
        let s = spec();
        let core = Core { family: "X".into(), size: "X25".into(), le: 58e-3, ae: 52e-6, amin: 50e-6, ve: 3.0e-6, lleg: 16e-3, bcf: 15e-3, hw: 4.0e-3, lav: 50e-3, materials: vec!["M".into()] };
        let fit = LossFit { cm: 2.0, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        let material = Material {
            name: "M".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 1e6,
            resistivity: vec![RhoBand { f_max: 2e6, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        };
        let base = mag::Build {
            core, material, ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3, bpk_max: 0.3, gap: 0.0, min_gap: 0.05e-3,
            primary: Wire::new(1, 0.5e-3, 1), secondaries: vec![], split: false,
        };
        let (sw, th) = (new_build(&s), Thermal::default());
        for stage in stages(&s) {
            let caps = sc::Build::new(&s, stage.c1);
            let which: Vec<Which> = if stage.coupled { vec![Which::Coupled] } else { vec![Which::L1, Which::L2] };
            let builds: Vec<mag::Build> = which
                .iter()
                .map(|&w| {
                    let mut b = base.clone();
                    if w == Which::Coupled {
                        b.secondaries = vec![Wire::new(1, 0.5e-3, 1)];
                    }
                    b.bpk_max = si::bpk_limit(&si::Stage { spec: &s, parts: &stage, which: w }, &b, 0.05).value();
                    si::suggest(&si::Stage { spec: &s, parts: &stage, which: w }, &b).apply(&mut b);
                    b
                })
                .collect();
            let refs: Vec<&mag::Build> = builds.iter().collect();
            let parts = Parts { stage: &stage, inductors: &refs, switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
            let b = budget(&s, &parts, 6.0, 1.0);
            assert_eq!(b.inductors.len(), which.len());
            assert!(b.group(Group::Inductor) > 0.0);
            for (ind, l) in b.inductors.iter().zip(&builds) {
                let want = mag::inductance(&l.core, l.material.mu_i, l.primary.turns, l.gap);
                assert!((ind.l - want).abs() < 1e-18);
            }
            // The stage runs at the as-built inductances.
            assert!((b.point.l1_ripple - parts.built().ripple_l().0).abs() < 1e-18);
        }
    }

    /// The solve settles; the solved stage carries what it finds, and the source then delivers output + losses minus the gate
    /// drive (its own supply) in CCM and DCM, separate and coupled.
    #[test]
    fn feedback_settles_and_balances() {
        let s = spec();
        for stage in stages(&s) {
            let (sw, caps, th) = (new_build(&s), sc::Build::new(&s, stage.c1), Thermal::default());
            let parts = Parts { stage: &stage, inductors: &[], switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
            for (vin, load) in [(s.vin_min, 1.0), (s.vin_max, 1.0), (s.vin_max, 0.1)] {
                let (b, n) = solve(&s, &parts, vin, load);
                assert!(balanced(&b) && n < 12, "coupled {} {vin} {load}: {n} passes, {} vs {}", stage.coupled, b.p_extra_used, b.p_extra_needed);
                let outside = b.items.iter().filter(|i| i.group == Group::Driver).map(|i| i.p).sum::<f64>();
                let p_stage = b.point.vin * b.point.i_source + b.p_input_needed;
                assert!((p_stage - (b.p_out + b.p_loss - outside)).abs() < 1e-4 * b.p_out, "{p_stage} vs {}", b.p_out + b.p_loss - outside);
            }
        }
    }

    #[test]
    fn hot_parts_are_flagged() {
        let s = spec();
        let stage = stages(&s).remove(0);
        let (sw, caps) = (new_build(&s), sc::Build::new(&s, stage.c1));
        let mut th = Thermal::default();
        th.fet.r_ja = 1000.0;
        th.rectifiers = vec![crate::budget::Path::free_air(1000.0, 125.0)];
        let parts = Parts { stage: &stage, inductors: &[], switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
        let v = check(&s, &parts);
        assert!(v.iter().any(|p| matches!(p, Problem::FetTooHot { .. })) && v.iter().any(|p| matches!(p, Problem::DiodeTooHot { .. })), "{v:?}");
    }

    /// A sense resistor in the switch path adds Rs·I_sw,rms² to the budget, carried by the stage like the other conduction losses.
    #[test]
    fn sense_resistor_loss() {
        let s = spec();
        let stage = stages(&s).remove(0);
        let (sw, caps, th) = (new_build(&s), sc::Build::new(&s, stage.c1), Thermal::default());
        let mut parts = Parts { stage: &stage, inductors: &[], switching: &sw, capacitors: &caps, thermal: &th, sense: 0.0 };
        let b0 = budget(&s, &parts, 6.0, 1.0);
        parts.sense = 0.02;
        let b1 = budget(&s, &parts, 6.0, 1.0);
        let want = 0.02 * b1.point.switch.rms.powi(2);
        assert!((b1.group(Group::Sense) - want).abs() < 1e-12 && want > 0.0);
        assert!((b1.p_loss - b0.p_loss - want).abs() < 1e-12);
        assert!((b1.p_extra_needed - b0.p_extra_needed - want).abs() < 1e-12, "the sense loss is carried by the stage");
    }
}
