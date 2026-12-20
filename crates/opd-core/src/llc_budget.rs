// SPDX-License-Identifier: GPL-3.0-or-later
//! Loss budget, efficiency and temperatures of the LLC family (slice 9, tab 6): collects the transformer and the separate inductor (tab 3), the main FETs and the rectifiers (tab 4) and the capacitor ESR
//! losses (tab 5) at one operating point, and feeds the losses on the tank's series path back into it as a drop at the output clamp (`llc::operate_with`) until they settle. Design note
//! `design/llc_losses.md` (assumptions E1-E7).

use crate::bridge_budget::{Device, Group, Item, Problem, Temp, XfmrLoss};
use crate::budget::{Path, Thermal};
use crate::flyback::ExtraPower;
use crate::llc::{operate_with, Point, Spec};
use crate::llc_capacitors as lc;
use crate::llc_switching as lsw;
use crate::llc_transformer as lx;
use crate::magnetics::Build;
use crate::rectifier::Kind;

/// Everything the budget collects besides the tank.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    /// The transformer of tab 3 (None: not designed yet, left out).
    pub transformer: Option<&'a Build>,
    /// The separate resonant inductor of tab 3 (None: not fitted).
    pub inductor: Option<&'a Build>,
    pub switching: &'a lsw::Build,
    pub capacitors: &'a lc::Build,
    pub thermal: &'a Thermal,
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
    pub inductor: Option<XfmrLoss>,
    pub temps: Vec<Temp>,
    /// The stage at this point (with the losses it carries).
    pub point: Point,
    /// Losses the tank already carries (`Point::p_extra`) and the losses it has to carry here: all of them except tab 1's drops (already in it), the source-side ones and the gate drives (E1, E2).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
    /// Losses the source supplies besides the tank (E2): the cores, the FETs' switching and dead-time losses, the input capacitors' ESR.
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

/// The ambient the budget uses: the transformer's (tab 3) when there is one, else the thermal settings'.
pub fn ambient(parts: &Parts) -> f64 {
    parts.transformer.map_or(parts.thermal.ambient, |b| b.ambient)
}

/// The budget at `vin`, `load` with the tank carrying `p_extra` (one pass). `spec` is the stage as built.
pub fn budget_with(spec: &Spec, parts: &Parts, vin: f64, load: f64, p_extra: f64) -> Budget {
    let amb = ambient(parts);
    let p = operate_with(spec, vin, load, p_extra);
    let mut items = Vec::new();
    let transformer = parts.transformer.map(|b| {
        let r = lx::evaluate(b, spec, &p);
        XfmrLoss { core: r.p_core, copper: r.p_copper, t: r.converged.then_some(r.t), t_max: b.ambient + b.rise_max }
    });
    if let Some(x) = transformer {
        items.push(Item { group: Group::Transformer, name: "Core".into(), p: x.core });
        items.push(Item { group: Group::Transformer, name: "Copper".into(), p: x.copper });
    }
    let inductor = parts.inductor.filter(|b| b.primary.turns > 0).map(|b| {
        let r = lx::res_evaluate(b, &p);
        XfmrLoss { core: r.p_core, copper: r.winding.loss, t: r.converged.then_some(r.t), t_max: b.ambient + b.rise_max }
    });
    if let Some(x) = inductor {
        items.push(Item { group: Group::Inductor, name: "Core".into(), p: x.core });
        items.push(Item { group: Group::Inductor, name: "Copper".into(), p: x.copper });
    }
    let sw = parts.switching;
    let s = lsw::evaluate(spec, sw, &p);
    let (k, nr) = (s.switches as f64, s.n_rect as f64);
    for (name, x) in [("Conduction", s.p_cond), ("Turn-off", s.p_off), ("Turn-on", s.p_on), ("C_oss", s.p_coss), ("Body diode (dead time)", s.p_body)] {
        items.push(Item { group: Group::Switch, name: name.into(), p: k * x });
    }
    let kind = if sw.rectifier.kind == Kind::Sync { "synchronous FETs" } else { "diodes" };
    items.push(Item { group: Group::Rectifier, name: format!("Rectifier {kind}"), p: nr * s.rect.fitted.device() });
    let drives = [("Main FET gates", s.p_driver), ("Synchronous FET gates", nr * s.rect.fitted.drive)];
    for (name, x) in drives {
        if x > 0.0 || name == "Main FET gates" {
            items.push(Item { group: Group::Driver, name: name.into(), p: x });
        }
    }
    let c = lc::evaluate(spec, parts.capacitors, &p);
    items.push(Item { group: Group::Capacitors, name: "Input capacitors".into(), p: c.input.loss });
    items.push(Item { group: Group::Capacitors, name: "Output capacitors".into(), p: c.output.loss });
    items.push(Item { group: Group::Capacitors, name: "Resonant capacitor".into(), p: c.cr.loss });
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    let p_out = p.p_out;
    let th = parts.thermal;
    let temp = |device: Device, count: usize, x: f64, path: &Path| {
        let (tj, tc) = path.temps(x, amb);
        Temp { device, count, p: x, tj, tc, tj_max: path.tj_max }
    };
    let temps = vec![temp(Device::MainFet, s.switches, s.p_fet, &th.fet), temp(Device::Rectifier, s.n_rect, s.rect.fitted.device(), &th.rectifier(0))];
    let drive: f64 = drives.iter().map(|d| d.1).sum();
    let cores = transformer.map_or(0.0, |x| x.core) + inductor.map_or(0.0, |x| x.core);
    let input_side = cores + k * (s.p_on + s.p_off + s.p_coss + s.p_body) + c.input.loss;
    let needed = p_loss - p.p_rect - drive - input_side;
    Budget {
        vin,
        load,
        p_out,
        p_loss,
        efficiency: if p_out + p_loss > 0.0 { p_out / (p_out + p_loss) } else { 0.0 },
        ambient: amb,
        transformer,
        inductor,
        temps,
        p_extra_used: p.p_extra,
        p_extra_needed: needed,
        p_input_needed: input_side,
        point: p,
        items,
    }
}

/// The budget with the spec's fed-back losses (`spec.extra`; the lossless tank without them).
pub fn budget(spec: &Spec, parts: &Parts, vin: f64, load: f64) -> Budget {
    let mut b = budget_with(spec, parts, vin, load, spec.extra.as_ref().map_or(0.0, |e| e.at(vin, load)));
    b.point.add_input(spec.extra.as_ref().map_or(0.0, |e| e.at_input(vin, load)));
    b
}

/// The self-consistent point: the losses the tank carries are fed back until they no longer change (one substitution, then secant steps, as the other families). Returns the budget and the passes.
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

/// Whether a solved budget settled: the tank carries the losses it finds.
pub fn balanced(b: &Budget) -> bool {
    let scale = b.p_out.max(1.0);
    b.p_extra_used.is_finite() && !b.point.no_solution && (b.p_extra_needed - b.p_extra_used).abs() < 1e-4 * scale
}

/// Solved points for `spec.extra`: exact at `points` (vin, load), a grid over Vin and load for the rest. A point that does not settle keeps the lossless tank (0 W; `check` reports it).
pub fn extra_power(spec: &Spec, parts: &Parts, points: &[(f64, f64)]) -> ExtraPower {
    const NV: usize = 5;
    let (a, b) = (spec.vin_min, spec.vin_max.max(spec.vin_min));
    let mut vins: Vec<f64> = (0..NV).map(|k| a + (b - a) * k as f64 / (NV - 1) as f64).collect();
    vins.dedup();
    let loads = vec![0.1, 0.25, 0.4, 0.55, 0.7, 0.85, 1.0];
    let ideal = Spec { extra: None, ..spec.clone() };
    let at = |v: f64, l: f64| {
        let (bud, _) = solve(&ideal, parts, v, l);
        if balanced(&bud) { (bud.p_extra_used, bud.p_input_needed) } else { (0.0, 0.0) }
    };
    crate::ni_budget::split_table(vins, loads, points, at)
}

/// Temperatures at Vin min and max, full load (with the spec's fed-back losses), and whether those settled. `InductorTooHot` and `InductorRunaway` are the separate resonant inductor's.
pub fn check(spec: &Spec, parts: &Parts) -> Vec<Problem> {
    let mut v = Vec::new();
    for vin in [spec.vin_min, spec.vin_max] {
        let b = budget(spec, parts, vin, 1.0);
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
        match b.inductor {
            Some(XfmrLoss { t: None, .. }) => v.push(Problem::InductorRunaway { vin }),
            Some(XfmrLoss { t: Some(t), t_max, .. }) if t > t_max => v.push(Problem::InductorTooHot { vin, t, limit: t_max }),
            _ => {}
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llc::{operate, Secondary, Variant};

    fn stage(v: Variant, sec: Secondary) -> (Spec, lsw::Build, lc::Build, Thermal) {
        let s = Spec { dead_time: 250e-9, ..Spec::starter(v, sec) };
        let (sw, caps) = (lsw::Build::new(&s), lc::Build::new(&s));
        (s, sw, caps, Thermal::default())
    }

    /// One pass: the total is the sum of the items; the budget's parts agree with their own tabs; the input side and the carried part with tab 1's drops and the drives make up the whole.
    #[test]
    fn budget_adds_up() {
        let (s, sw, caps, th) = stage(Variant::Half, Secondary::CenterTap);
        let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
        let b = budget_with(&s, &parts, s.vin_min, 1.0, 0.0);
        assert!((b.p_loss - b.items.iter().map(|i| i.p).sum::<f64>()).abs() < 1e-12);
        let r = lsw::evaluate(&s, &sw, &b.point);
        assert!((b.group(Group::Switch) - 2.0 * r.p_fet).abs() < 1e-9);
        assert!((b.group(Group::Rectifier) - 2.0 * r.rect.fitted.device()).abs() < 1e-9);
        assert!((b.group(Group::Driver) - r.p_driver).abs() < 1e-9, "diodes: no synchronous drive");
        let drive = b.group(Group::Driver);
        assert!((b.p_extra_needed + b.point.p_rect + drive + b.p_input_needed - b.p_loss).abs() < 1e-9);
    }

    /// The loop settles for every pairing: the tank carries what it finds, the power balance holds through it, and the frequency moves the right way: a loss on the series path asks for more gain.
    #[test]
    fn feedback_settles() {
        for v in [Variant::Half, Variant::Full] {
            for sec in Secondary::ALL {
                let (s, sw, caps, th) = stage(v, sec);
                let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
                for vin in [s.vin_min, s.vin_max] {
                    let (b, n) = solve(&s, &parts, vin, 1.0);
                    assert!(balanced(&b) && n < 12, "{v:?}/{sec:?} {vin}: passes {n} carries {} needs {}", b.p_extra_used, b.p_extra_needed);
                    assert!(b.p_extra_used > 0.0, "{v:?}/{sec:?} {vin}");
                    let p = &b.point;
                    assert!((vin * p.i_source / (p.p_out + p.p_rect + p.p_extra) - 1.0).abs() < 2e-4, "{v:?}/{sec:?} {vin}: source {} vs {}", vin * p.i_source, p.p_in);
                    let lossless = operate(&s, vin, 1.0);
                    assert!(p.fs < lossless.fs, "{v:?}/{sec:?} {vin}: {} vs {}", p.fs, lossless.fs);
                    assert!((p.iout / s.iout - 1.0).abs() < 1e-3);
                }
            }
        }
    }

    /// A table feeds the point back: a stage carrying the solved table sits at the solved frequency; the source-side losses raise the input current only; the traces follow the clamp as carried.
    #[test]
    fn table_feeds_the_stage() {
        let (s, sw, caps, th) = stage(Variant::Half, Secondary::CenterTap);
        let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
        let points = [(s.vin_min, 1.0), (s.vin_max, 1.0), (390.0, 0.5)];
        let table = extra_power(&s, &parts, &points);
        let fed = Spec { extra: Some(table), ..s.clone() };
        for &(vin, load) in &points {
            let (b, _) = solve(&s, &parts, vin, load);
            let p = operate(&fed, vin, load);
            assert!((p.fs / b.point.fs - 1.0).abs() < 1e-9, "{vin} {load}");
            assert!((p.p_input - b.p_input_needed).abs() < 1e-6, "{vin} {load}: {} vs {}", p.p_input, b.p_input_needed);
            assert!((vin * p.i_source - (p.p_out + p.p_rect + p.p_extra + p.p_input)).abs() < 2e-4 * p.p_in, "{vin} {load}");
            let tr = crate::llc::trace(&fed, &p, 100);
            assert!((tr.ir[100] - tr.ir[101]).abs() < 1e-5 * (1.0 + tr.ir[100].abs()), "{vin} {load}: the trace is the solved steady state");
        }
    }

    /// A rectifier that drops less than tab 1's Vf gives the tank a smaller clamp: negative carried loss from the rectifier's side, a higher frequency than with the drop as entered.
    #[test]
    fn a_synchronous_rectifier_lowers_the_clamp() {
        let (s, mut sw, caps, th) = stage(Variant::Half, Secondary::CenterTap);
        let (fd, _) = {
            let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
            let (b, n) = solve(&s, &parts, s.vin_min, 1.0);
            (b.point.fs, n)
        };
        sw.rectifier.kind = Kind::Sync;
        let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
        let (b, _) = solve(&s, &parts, s.vin_min, 1.0);
        assert!(balanced(&b));
        assert!(b.point.fs > fd, "{} vs {fd}", b.point.fs);
    }

    /// Temperatures: a poor heat path on the main FET is flagged; the transformer and the separate inductor report through their own limits.
    #[test]
    fn checks() {
        let (s, sw, caps, mut th) = stage(Variant::Half, Secondary::CenterTap);
        th.fet = Path::free_air(10.0, 125.0);
        th.rectifiers = vec![Path::free_air(10.0, 125.0)];
        {
            let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
            assert_eq!(check(&s, &parts), vec![]);
        }
        th.fet.r_ja = 1000.0;
        let parts = Parts { transformer: None, inductor: None, switching: &sw, capacitors: &caps, thermal: &th };
        assert!(check(&s, &parts).iter().any(|p| matches!(p, Problem::TooHot { device: Device::MainFet, .. })));
    }
}
