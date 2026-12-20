// SPDX-License-Identifier: GPL-3.0-or-later
//! Loss budget, efficiency and temperatures of the boost PFC (slice 4, tab 6): collects the inductor (the tab 3
//! choice: ferrite core, powder toroid or off-the-shelf part), the boost FET, diode and bridge (tab 4) and the bus
//! capacitor ESR losses (tab 5) at one line voltage, full load, and feeds the losses the stage carries back into its
//! currents (`Spec::p_loss`) until they settle. Design note `design/pfc_losses.md` (assumptions P1-P8).

use crate::budget::Thermal;
use crate::inductor_part::Part;
use crate::magnetics as mag;
use crate::pfc::{self, Spec};
use crate::pfc_capacitors as pcap;
use crate::pfc_inductor as pind;
use crate::pfc_part as ppart;
use crate::pfc_powder as ppow;
use crate::pfc_switching as psw;
use crate::powder;

/// The inductor chosen on tab 3.
#[derive(Debug, Clone, Copy)]
pub enum Choke<'a> {
    /// Not designed yet: its losses are left out.
    None,
    Ferrite(&'a mag::Build),
    /// With the ambient set on the part's tab.
    Part(&'a Part, f64),
    Powder(&'a powder::Build),
}

/// The inductor's losses and temperature at one line voltage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChokeLoss {
    pub core: f64,
    pub copper: f64,
    /// Temperature from its own thermal model (°C; `None`: runs away, or a part without a rating) and its limit.
    pub t: Option<f64>,
    pub t_max: Option<f64>,
}

impl Choke<'_> {
    /// Losses at `vac`, full load, with the stage carrying `spec.p_loss`; `None` without an inductor.
    pub fn at(&self, spec: &Spec, vac: f64) -> Option<ChokeLoss> {
        match *self {
            Choke::None => None,
            Choke::Ferrite(b) => {
                let r = pind::evaluate(b, spec, vac);
                Some(ChokeLoss { core: r.p_core, copper: r.winding.loss, t: r.converged.then_some(r.t), t_max: Some(b.ambient + b.rise_max) })
            }
            Choke::Part(x, amb) => {
                let e = ppart::evaluate(spec, x, vac, amb);
                Some(ChokeLoss { core: e.p_core.unwrap_or(0.0), copper: e.p_cu, t: e.t.filter(|_| e.converged), t_max: (x.t_max > 0.0).then_some(x.t_max) })
            }
            Choke::Powder(b) => {
                let e = ppow::evaluate(spec, b, vac);
                Some(ChokeLoss { core: e.p_core, copper: e.p_cu, t: e.converged.then_some(e.t), t_max: Some(b.ambient + b.rise_max) })
            }
        }
    }

    /// Ambient of the inductor's own model (the semiconductors use it when there is one).
    pub fn ambient(&self) -> Option<f64> {
        match *self {
            Choke::Ferrite(b) => Some(b.ambient),
            Choke::Powder(b) => Some(b.ambient),
            Choke::Part(_, a) => Some(a),
            Choke::None => None,
        }
    }
}

/// Everything the budget collects besides the power stage.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    pub choke: Choke<'a>,
    pub switching: &'a psw::Build,
    pub capacitors: &'a pcap::Build,
    pub thermal: &'a Thermal,
    /// Lowest bus voltage of the hold-up (V), for the capacitor model.
    pub vmin_holdup: f64,
    /// Current-sense resistor in the bridge return (Ω; tab 7; 0 = none). It carries the whole line current.
    pub sense: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Inductor,
    Fet,
    Diode,
    Bridge,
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
    pub vac: f64,
    pub p_out: f64,
    pub items: Vec<Item>,
    pub p_loss: f64,
    pub efficiency: f64,
    /// Line-side power and power factor of the stage with its losses.
    pub p_in: f64,
    pub pf: f64,
    pub ambient: f64,
    pub choke: Option<ChokeLoss>,
    pub p_fet: f64,
    pub tj_fet: f64,
    pub tc_fet: Option<f64>,
    pub p_diode: f64,
    pub tj_diode: f64,
    pub tc_diode: Option<f64>,
    /// Losses the stage carries (`Spec::p_loss` used for this pass) and the ones it finds (P2).
    pub p_extra_used: f64,
    pub p_extra_needed: f64,
}

impl Budget {
    pub fn group(&self, g: Group) -> f64 {
        self.items.iter().filter(|i| i.group == g).map(|i| i.p).sum()
    }
}

/// The ambient the budget uses: the inductor's (tab 3) when it has one, else the thermal settings' (P6).
pub fn ambient(parts: &Parts) -> f64 {
    parts.choke.ambient().unwrap_or(parts.thermal.ambient)
}

/// One pass: the budget at `vac` with the stage carrying `spec.p_loss` (the spec as given).
pub fn budget_with(spec: &Spec, l: f64, parts: &Parts, vac: f64) -> Budget {
    let amb = ambient(parts);
    let choke = parts.choke.at(spec, vac);
    let s = psw::evaluate(spec, l, parts.switching, vac);
    let c = pcap::evaluate(spec, l, parts.capacitors, parts.vmin_holdup, vac);
    let o = pfc::operate(spec, l, vac);
    let mut items = Vec::new();
    if let Some(k) = choke {
        items.push(Item { group: Group::Inductor, name: "Core".into(), p: k.core });
        items.push(Item { group: Group::Inductor, name: "Copper".into(), p: k.copper });
    }
    for (name, x) in [("Conduction", s.p_cond), ("Turn-on", s.p_on), ("Turn-off", s.p_off), ("C_oss", s.p_coss), ("Diode recovery", s.p_recovery)] {
        items.push(Item { group: Group::Fet, name: name.into(), p: x });
    }
    items.push(Item { group: Group::Diode, name: "Conduction".into(), p: s.diode.conduction });
    items.push(Item { group: Group::Diode, name: "Recovery".into(), p: s.diode.recovery + s.diode.body_diode });
    items.push(Item { group: Group::Bridge, name: "Bridge".into(), p: s.p_bridge });
    items.push(Item { group: Group::Driver, name: "Gate drive".into(), p: s.p_driver });
    items.push(Item { group: Group::Capacitors, name: "Bus capacitor ESR".into(), p: c.loss });
    // The sense resistor carries the line current (RMS at this line voltage); the line supplies its loss like the
    // other cell losses, so it is part of the "needed" balance below.
    if parts.sense > 0.0 {
        items.push(Item { group: Group::Sense, name: "Sense resistor".into(), p: parts.sense * o.iin_rms * o.iin_rms });
    }
    let p_loss: f64 = items.iter().map(|i| i.p).sum();
    // P2: the boost cell already supplies the diode's V_F·Iout and the bridge drop is in the line voltage; the gate
    // drive comes from the controller's own supply. Everything else is drawn through the cell.
    let iout = spec.pout / spec.vout;
    let needed = p_loss - s.p_bridge - s.p_driver - spec.vf * iout;
    let (tj_fet, tc_fet) = parts.thermal.fet.temps(s.p_fet, amb);
    let (tj_diode, tc_diode) = parts.thermal.rectifier(0).temps(s.diode.device(), amb);
    Budget {
        vac,
        p_out: spec.pout,
        efficiency: spec.pout / (spec.pout + p_loss),
        p_loss,
        p_in: o.p_in,
        pf: o.pf,
        ambient: amb,
        choke,
        p_fet: s.p_fet,
        tj_fet,
        tc_fet,
        p_diode: s.diode.device(),
        tj_diode,
        tc_diode,
        p_extra_used: spec.p_loss,
        p_extra_needed: needed,
        items,
    }
}

/// The self-consistent point: the stage carries the losses it finds (fixed-point passes from the ideal stage; the
/// losses are a few per cent of the power, so the substitution contracts quickly). Returns the budget and the passes.
pub fn solve(spec: &Spec, l: f64, parts: &Parts, vac: f64) -> (Budget, usize) {
    let tol = 1e-6 * spec.pout.max(1.0);
    let mut s = Spec { p_loss: 0.0, ..spec.clone() };
    let mut b = budget_with(&s, l, parts, vac);
    let mut n = 1;
    while n < 30 && (b.p_extra_needed - s.p_loss).abs() > tol && b.p_extra_needed.is_finite() && b.p_extra_needed.abs() < 10.0 * spec.pout {
        s.p_loss = b.p_extra_needed;
        b = budget_with(&s, l, parts, vac);
        n += 1;
    }
    (b, n)
}

/// Whether a solved budget settled.
pub fn balanced(b: &Budget, pout: f64) -> bool {
    b.p_extra_needed.is_finite() && (b.p_extra_needed - b.p_extra_used).abs() < 1e-4 * pout.max(1.0)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    FetTooHot { vac: f64, tj: f64, limit: f64 },
    DiodeTooHot { vac: f64, tj: f64, limit: f64 },
    InductorTooHot { vac: f64, t: f64, limit: f64 },
    InductorRunaway { vac: f64 },
    NoLossBalance { vac: f64 },
}

/// Temperatures at the line range ends, full load, with the losses fed back.
pub fn check(spec: &Spec, l: f64, parts: &Parts) -> Vec<Problem> {
    let mut v = Vec::new();
    let th = parts.thermal;
    for vac in [spec.vac_min, spec.vac_max] {
        let (b, _) = solve(spec, l, parts, vac);
        if !balanced(&b, spec.pout) {
            v.push(Problem::NoLossBalance { vac });
        }
        if b.tj_fet > th.fet.tj_max {
            v.push(Problem::FetTooHot { vac, tj: b.tj_fet, limit: th.fet.tj_max });
        }
        let limit = th.rectifier(0).tj_max;
        if b.tj_diode > limit {
            v.push(Problem::DiodeTooHot { vac, tj: b.tj_diode, limit });
        }
        match b.choke {
            Some(ChokeLoss { t: None, t_max: Some(_), .. }) => v.push(Problem::InductorRunaway { vac }),
            Some(ChokeLoss { t: Some(t), t_max: Some(limit), .. }) if t > limit => v.push(Problem::InductorTooHot { vac, t, limit }),
            _ => {}
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::Path;
    use crate::inductor_part::examples;

    fn spec() -> Spec {
        Spec { vac_min: 85.0, vac_max: 265.0, f_line: 50.0, vout: 400.0, pout: 300.0, fsw: 100e3, vf: 1.5, v_bridge: 1.8, ripple: 0.3, p_loss: 0.0 }
    }

    struct Fixture {
        s: Spec,
        l: f64,
        sw: psw::Build,
        caps: pcap::Build,
        th: Thermal,
    }

    fn fixture() -> Fixture {
        let s = spec();
        let l = pfc::suggest_l(&s);
        let (sw, caps) = (psw::Build::new(&s), pcap::Build::new(&s, pcap::start_count(&s, 20e-3, 300.0)));
        Fixture { s, l, sw, caps, th: Thermal::default() }
    }

    fn parts<'a>(f: &'a Fixture, choke: Choke<'a>) -> Parts<'a> {
        Parts { choke, switching: &f.sw, capacitors: &f.caps, thermal: &f.th, vmin_holdup: 300.0, sense: 0.0 }
    }

    /// The sense resistor adds R·I_rms² to the budget and the stage carries it (energy balance still holds).
    #[test]
    fn sense_resistor_is_counted() {
        let f = fixture();
        let mut p = parts(&f, Choke::None);
        let (b0, _) = solve(&f.s, f.l, &p, 85.0);
        p.sense = 0.1;
        let (b1, _) = solve(&f.s, f.l, &p, 85.0);
        let o = pfc::operate(&Spec { p_loss: b1.p_extra_used, ..f.s.clone() }, f.l, 85.0);
        let w = b1.group(Group::Sense);
        assert!((w - 0.1 * o.iin_rms * o.iin_rms).abs() < 1e-9 && w > 0.1, "{w}");
        assert!(b1.p_loss > b0.p_loss && balanced(&b1, 300.0));
        assert!((b1.p_in - (b1.p_out + b1.p_loss - b1.group(Group::Driver))).abs() < 1e-3 * b1.p_out);
    }

    /// One pass on the ideal stage is the sum of the tab 4 and tab 5 results.
    #[test]
    fn collects_the_tabs() {
        let f = fixture();
        let b = budget_with(&f.s, f.l, &parts(&f, Choke::None), 85.0);
        let r4 = psw::evaluate(&f.s, f.l, &f.sw, 85.0);
        let r5 = pcap::evaluate(&f.s, f.l, &f.caps, 300.0, 85.0);
        assert!((b.p_loss - (r4.total() + r5.loss)).abs() < 1e-12);
        assert!((b.efficiency - 300.0 / (300.0 + b.p_loss)).abs() < 1e-15);
        assert!((b.tj_fet - (f.th.ambient + r4.p_fet * f.th.fet.r_ja)).abs() < 1e-9);
        assert!(b.choke.is_none());
    }

    /// With a part, the inductor group is the part's own total.
    #[test]
    fn part_losses_are_counted() {
        let f = fixture();
        let x = examples().remove(0);
        let b = budget_with(&f.s, f.l, &parts(&f, Choke::Part(&x, 40.0)), 85.0);
        let e = ppart::evaluate(&f.s, &x, 85.0, 40.0);
        assert!((b.group(Group::Inductor) - e.p_total).abs() < 1e-12);
        assert_eq!(b.ambient, 40.0);
    }

    /// The solve settles in a few passes; the line then supplies the output and the losses (not the gate drive) and
    /// nothing else (energy balance).
    #[test]
    fn feedback_settles_and_balances() {
        let f = fixture();
        let x = examples().remove(0);
        for choke in [Choke::None, Choke::Part(&x, 40.0)] {
            let p = parts(&f, choke);
            for vac in [85.0, 230.0, 265.0] {
                let (b, n) = solve(&f.s, f.l, &p, vac);
                assert!(balanced(&b, 300.0) && n < 12, "{vac}: {n} passes, {} vs {}", b.p_extra_used, b.p_extra_needed);
                let driver = b.group(Group::Driver);
                assert!((b.p_in - (b.p_out + b.p_loss - driver)).abs() < 1e-3 * b.p_out, "{vac}: {} vs {}", b.p_in, b.p_out + b.p_loss - driver);
                assert!(b.p_extra_used > 0.0);
            }
        }
    }

    /// Low line is the lossy end.
    #[test]
    fn low_line_loses_more() {
        let f = fixture();
        let p = parts(&f, Choke::None);
        let (lo, _) = solve(&f.s, f.l, &p, 85.0);
        let (hi, _) = solve(&f.s, f.l, &p, 265.0);
        assert!(lo.p_loss > hi.p_loss && lo.efficiency < hi.efficiency, "{} {}", lo.efficiency, hi.efficiency);
    }

    #[test]
    fn hot_parts_are_flagged() {
        let mut f = fixture();
        f.th.fet.r_ja = 1000.0;
        f.th.rectifiers = vec![Path::free_air(1000.0, 125.0)];
        let v = check(&f.s, f.l, &parts(&f, Choke::None));
        assert!(v.iter().any(|p| matches!(p, Problem::FetTooHot { .. })) && v.iter().any(|p| matches!(p, Problem::DiodeTooHot { .. })), "{v:?}");
    }
}
