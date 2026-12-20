// SPDX-License-Identifier: GPL-3.0-or-later
//! Capacitors of the bridge family (slice 5, tab 5): the input bank, the output bank and, for the half bridge, the split
//! capacitor (two identical, one bank here) or, for the full bridge with one, the series blocking capacitor. Each bank is a set
//! of parallel parts with the current shared over the harmonics of the real waveform and the ripple from the bank's impedance, as
//! the forward family's (`fwd_capacitors`, `ni_capacitors`). Design note `design/bridge_capacitors.md` (assumptions C1-C8). SI units.
//!
//! The capacitor currents come from the stage's ideal waveforms (`bridge::Point`, `bridge::trace`):
//! - input: the AC part of the current the bridge draws from the source node: the primary current in both pulses (push-pull,
//!   full bridge) or in the upper switch's pulse only (half bridge) (C1);
//! - output: the AC part of the output inductor current(s): the sum of the doubler's two interleaved inductors (C2);
//! - mid: the primary current (signed) through the full bridge's blocking capacitor, or half of it through each half-bridge
//!   split capacitor (C3).

use crate::bridge::{operate, trace, Point, Spec, Variant};
use crate::capacitors::{ac_rms2, bank_currents, bank_voltage, peak_to_peak, BankResult, CapPart};
use crate::ni_capacitors::{self as nc, need, standard_rating, Bank, Need, RIPPLE_POINTS};
use crate::waveform::Trace;

pub use crate::fwd_capacitors::e6_up;

/// Whether the stage has the mid bank: the half bridge's split capacitors, or the full bridge's blocking capacitor (tab 2).
pub fn has_mid(spec: &Spec) -> bool {
    spec.variant == Variant::HalfBridge || (spec.variant == Variant::FullBridge && spec.c_block.is_some())
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub input: Bank,
    pub output: Bank,
    /// One half-bridge split capacitor, or the full bridge's blocking capacitor (kept, but not used, by the other stages).
    pub mid: Bank,
    /// Allowed ripple, peak-to-peak: input as a share of Vin min, output of Vout, mid of the voltage it holds (Vin min / 2 for
    /// a split capacitor, Vin min for the blocking capacitor: the pulse volt-seconds it takes away, C4).
    pub ripple_in: f64,
    pub ripple_out: f64,
    pub ripple_mid: f64,
    /// Allowed share of the rated voltage at the highest DC voltage (all banks).
    pub derating: f64,
}

/// The ripple reference of the mid bank at Vin min (V).
pub fn mid_ref(spec: &Spec) -> f64 {
    if spec.variant == Variant::HalfBridge { 0.5 * spec.vin_min } else { spec.vin_min }
}

/// Highest DC voltage of the mid bank: a half-bridge split capacitor holds Vin/2 (plus half its ripple); the blocking capacitor
/// only the bias of a pulse mismatch (plus half its ripple), at Vin min or max, full load.
pub fn mid_dc(spec: &Spec, l: f64) -> f64 {
    if !has_mid(spec) {
        return 0.0;
    }
    [spec.vin_min, spec.vin_max]
        .iter()
        .map(|&v| {
            let p = operate(spec, l, v, 1.0);
            let base = if spec.variant == Variant::HalfBridge { 0.5 * v } else { p.v_block_dc };
            base + 0.5 * p.v_block_ripple
        })
        .fold(0.0, f64::max)
}

impl Build {
    /// Starting banks (C8, GUESS typical parts; replace with datasheet values at the working DC bias): ceramics sized to twice what
    /// the ripple limits need at the input, a polymer and ceramics at the output, a film part for the mid bank. Ratings the next
    /// standard value above the voltage (the blocking capacitor at least 50 V).
    pub fn new(spec: &Spec, l: f64) -> Self {
        let derating = 0.8;
        let unit = nc::Build::new(&spec.unit_spec());
        let mut b = Build {
            input: Bank { parts: unit.input.parts, v_rated: standard_rating(spec.vin_max, derating) },
            output: unit.output,
            mid: Bank { parts: Vec::new(), v_rated: 0.0 },
            ripple_in: unit.ripple_in,
            ripple_out: unit.ripple_out,
            ripple_mid: 0.05,
            derating,
        };
        let n = needs(spec, l, &b);
        let ceramics = |name: &str, per: f64, need: f64, esr: f64| CapPart { name: name.into(), count: ((2.0 * need / per).ceil() as u32).max(2), c: per, esr, esr_lf: 0.0, esl: 1e-9, bias: Default::default(), i_rms_max: 0.0 };
        b.input.parts = vec![ceramics("Ceramic X7R", 4.7e-6, n[0].c, 0.003)];
        if let Some(p) = b.output.parts.iter_mut().find(|p| p.name.starts_with("Ceramic")) {
            *p = ceramics("Ceramic X7R", 22e-6, n[1].c, 0.003);
        }
        if has_mid(spec) {
            let c = e6_up(2.0 * n[2].c);
            let c = if c > 0.0 { c } else { 1e-6 };
            b.mid = Bank {
                parts: vec![CapPart { name: "Film".into(), count: 1, c, esr: 0.005, esr_lf: 0.0, esl: 10e-9, bias: Default::default(), i_rms_max: 0.0 }],
                v_rated: standard_rating(mid_dc(spec, l), derating).max(50.0),
            };
        }
        b
    }

    /// The banks this stage uses, with their sides.
    pub fn banks(&self, spec: &Spec) -> Vec<(Side, &Bank)> {
        let mut x = vec![(Side::Input, &self.input), (Side::Output, &self.output)];
        if has_mid(spec) {
            x.push((Side::Mid, &self.mid));
        }
        x
    }
}

/// The stage's currents over one period from t = 0 (each bank only sees their AC part): input node, output inductor(s), mid
/// bank (empty for the stages without one).
pub fn traces(spec: &Spec, l: f64, p: &Point) -> (Trace, Trace, Trace) {
    let t = 1.0 / spec.fsw;
    let th = 0.5 * t;
    let o = &p.out;
    let (lo, hi) = if o.ccm { (o.inductor.min, o.inductor.max) } else { (0.0, o.inductor.max) };
    let on = p.t_on.min(th);
    // The primary current in a pulse ramps from i0 to i1 (the second pulse mirrors it): read from the stage's waveform, whose
    // magnetising current starts a pulse at -m_e (not -I_m/2) when the output stage is discontinuous (finding 52).
    let tr = trace(spec, l, p.vin, p.load);
    let (mut i0, mut i1) = (lo / spec.n - 0.5 * p.i_mag, hi / spec.n + 0.5 * p.i_mag);
    if p.ps.is_none() {
        if let Some(&first) = tr.ip.first() {
            i0 = first;
            let k = tr.t.iter().rposition(|&x| x < on && x < th).unwrap_or(0);
            i1 = tr.ip[k];
        }
    }
    let pulse = |sign: f64, scale: f64, t0: f64| -> Vec<[f64; 2]> { vec![[t0, sign * scale * i0], [t0 + on, sign * scale * i1], [t0 + on, 0.0]] };
    let mut input = pulse(1.0, 1.0, 0.0);
    input.push([th, 0.0]);
    if spec.variant != Variant::HalfBridge {
        input.extend(pulse(1.0, 1.0, th));
        input.push([t, 0.0]);
    } else {
        input.push([t, 0.0]);
    }
    if let Some(ps) = p.ps.as_ref() {
        input = crate::psfb::input_trace(ps);
    }
    let mid = if has_mid(spec) {
        let scale = if spec.variant == Variant::HalfBridge { 0.5 } else { 1.0 };
        let mut m = pulse(1.0, scale, 0.0);
        m.push([th, 0.0]);
        m.extend(pulse(-1.0, scale, th));
        m.push([t, 0.0]);
        m
    } else {
        Vec::new()
    };
    // The output: the inductor current(s) over the first period, from the stage's waveforms (cut points are exact).
    let mut output: Vec<[f64; 2]> = tr.t.iter().zip(&tr.il_total).filter(|(x, _)| **x < t).map(|(x, y)| [*x, *y]).collect();
    if let (Some(first), Some(last)) = (output.first().copied(), output.last().copied()) {
        output.insert(0, [0.0, first[1]]);
        output.push([t, last[1]]);
    }
    (input, output, mid)
}

/// What each bank needs at Vin min and max, full load (the larger capacitance, the smaller ESR): input, output, mid (zero need for
/// the stages without one).
pub fn needs(spec: &Spec, l: f64, b: &Build) -> [Need; 3] {
    let worst = |a: Need, x: Need| Need { c: a.c.max(x.c), esr: a.esr.min(x.esr), i_pp: a.i_pp.max(x.i_pp), q_pp: a.q_pp.max(x.q_pp) };
    let zero = Need { c: 0.0, esr: f64::INFINITY, i_pp: 0.0, q_pp: 0.0 };
    [spec.vin_min, spec.vin_max].iter().fold([zero; 3], |[ni, no, nm], &vin| {
        let p = operate(spec, l, vin, 1.0);
        let (ti, to, tm) = traces(spec, l, &p);
        let nm = if tm.is_empty() { nm } else { worst(nm, need(&tm, b.ripple_mid * mid_ref(spec))) };
        [worst(ni, need(&ti, b.ripple_in * spec.vin_min)), worst(no, need(&to, b.ripple_out * spec.vout)), nm]
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub input: BankResult,
    pub output: BankResult,
    /// The mid bank's (half bridge: one split capacitor; full bridge: the blocking capacitor).
    pub mid: Option<BankResult>,
    /// Ripple voltage over one period (V; ESR and C, no ESL edge spikes) and its peak-to-peak.
    pub v_in: Trace,
    pub v_out: Trace,
    pub v_mid: Trace,
    pub ripple_in: f64,
    pub ripple_out: f64,
    pub ripple_mid: f64,
    /// RMS currents of the banks (A; the AC part of their traces).
    pub i_in: f64,
    pub i_out: f64,
    pub i_mid: f64,
    /// ESR losses of all the banks (both half-bridge split capacitors).
    pub loss: f64,
}

pub fn evaluate(spec: &Spec, l: f64, b: &Build, p: &Point) -> Result {
    let v_mid = if spec.variant == Variant::HalfBridge { p.vin / 2.0 } else { 0.0 };
    let b = &b.effective(p.vin, spec.vout, v_mid);
    let period = 1.0 / spec.fsw;
    let (ti, to, tm) = traces(spec, l, p);
    let ripple = |parts: &[CapPart], tr: &Trace| if parts.is_empty() || tr.is_empty() { Vec::new() } else { bank_voltage(parts, tr, period, RIPPLE_POINTS) };
    let input = bank_currents(&b.input.parts, &ti, period, 0.0, 0.0);
    let output = bank_currents(&b.output.parts, &to, period, 0.0, 0.0);
    let mid = (!tm.is_empty()).then(|| bank_currents(&b.mid.parts, &tm, period, 0.0, 0.0));
    let (v_in, v_out, v_mid) = (ripple(&b.input.parts, &ti), ripple(&b.output.parts, &to), ripple(&b.mid.parts, &tm));
    let rms = |tr: &Trace| if tr.is_empty() { 0.0 } else { ac_rms2(tr).sqrt() };
    let copies = if spec.variant == Variant::HalfBridge { 2.0 } else { 1.0 };
    let loss = input.loss + output.loss + copies * mid.as_ref().map_or(0.0, |c| c.loss);
    Result {
        ripple_in: peak_to_peak(&v_in),
        ripple_out: peak_to_peak(&v_out),
        ripple_mid: peak_to_peak(&v_mid),
        i_in: rms(&ti),
        i_out: rms(&to),
        i_mid: rms(&tm),
        input,
        output,
        mid,
        v_in,
        v_out,
        v_mid,
        loss,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Input,
    Output,
    Mid,
}

impl Side {
    pub fn name(self, v: Variant) -> &'static str {
        match (self, v) {
            (Side::Input, _) => "Input",
            (Side::Output, _) => "Output",
            (Side::Mid, Variant::HalfBridge) => "Split capacitor",
            (Side::Mid, _) => "Blocking capacitor",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    EmptyBank { side: Side },
    PartCurrent { side: Side, part: String, i: f64, limit: f64 },
    Ripple { side: Side, vin: f64, ripple: f64, limit: f64 },
    /// DC voltage above `derating` of the bank's rating.
    Voltage { side: Side, v: f64, limit: f64 },
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &Spec, l: f64, b: &Build) -> Vec<Problem> {
    let banks = b.banks(spec);
    let mut v: Vec<Problem> = banks.iter().filter(|(_, k)| k.parts.is_empty()).map(|(side, _)| Problem::EmptyBank { side: *side }).collect();
    if !v.is_empty() {
        return v;
    }
    for (side, bank) in &banks {
        let dc = match side {
            Side::Input => spec.vin_max,
            Side::Output => spec.vout,
            Side::Mid => mid_dc(spec, l),
        };
        if bank.v_rated > 0.0 && dc > b.derating * bank.v_rated {
            v.push(Problem::Voltage { side: *side, v: dc, limit: b.derating * bank.v_rated });
        }
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let p = operate(spec, l, vin, 1.0);
        let r = evaluate(spec, l, b, &p);
        let results = [(Side::Input, &r.input), (Side::Output, &r.output)].into_iter().chain(r.mid.as_ref().map(|c| (Side::Mid, c)));
        for ((side, bank), (_, res)) in banks.iter().zip(results) {
            for (part, pr) in bank.parts.iter().zip(&res.parts) {
                if part.i_rms_max > 0.0 && pr.i_rms_each > part.i_rms_max && !v.iter().any(|x| matches!(x, Problem::PartCurrent { part: n, side: s, i, .. } if s == side && *n == part.name && *i >= pr.i_rms_each)) {
                    v.retain(|x| !matches!(x, Problem::PartCurrent { part: n, side: s, .. } if s == side && *n == part.name));
                    v.push(Problem::PartCurrent { side: *side, part: part.name.clone(), i: pr.i_rms_each, limit: part.i_rms_max });
                }
            }
        }
        let mut ripples = vec![(Side::Input, r.ripple_in, b.ripple_in * spec.vin_min), (Side::Output, r.ripple_out, b.ripple_out * spec.vout)];
        if r.mid.is_some() {
            ripples.push((Side::Mid, r.ripple_mid, b.ripple_mid * mid_ref(spec)));
        }
        for (side, ripple, limit) in ripples {
            if ripple > limit {
                v.push(Problem::Ripple { side, vin, ripple, limit });
            }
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

    /// The input trace's AC RMS is the stage's input capacitor current; the output trace's is the stage's output capacitor current
    /// (the cut points sit 1e-9 T inside the pieces); CCM and DCM, every pairing.
    #[test]
    fn traces_match_the_stage() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let mut s = spec(v, sec);
                let l = suggest_l(&s);
                for (vin, load, lx) in [(s.vin_min, 1.0, 1.0), (s.vin_max, 1.0, 1.0), (s.vin_max, 0.5, 0.02)] {
                    s.lm = suggest_lm(&s, if lx < 1.0 { 0.002 } else { 0.1 });
                    let p = operate(&s, l * lx, vin, load);
                    let (ti, to, tm) = traces(&s, l * lx, &p);
                    assert!((ac_rms2(&ti).sqrt() / p.i_cin_rms - 1.0).abs() < 1e-6, "{v:?}/{sec:?} in {vin} {load}: {} vs {}", ac_rms2(&ti).sqrt(), p.i_cin_rms);
                    assert!((ac_rms2(&to).sqrt() / p.i_cout_rms - 1.0).abs() < 1e-5, "{v:?}/{sec:?} out {vin} {load}: {} vs {}", ac_rms2(&to).sqrt(), p.i_cout_rms);
                    assert_eq!(tm.is_empty(), !has_mid(&s));
                }
            }
        }
    }

    /// The mid bank: the blocking capacitor carries the primary current (its RMS is the primary's), a split capacitor half of it;
    /// the ripple of a pure capacitance is the pulse charge over C (B12 of the stage note).
    #[test]
    fn mid_carries_the_primary() {
        let s = spec(Variant::FullBridge, Secondary::CenterTap);
        let l = suggest_l(&s);
        let p = operate(&s, l, 48.0, 1.0);
        let (_, _, tm) = traces(&s, l, &p);
        assert!((ac_rms2(&tm).sqrt() / p.primary.rms - 1.0).abs() < 1e-6);
        // Charge swing of ±pulse: the capacitor charges in one pulse and discharges in the next.
        let q = p.switch.avg / (p.t_on / (1.0 / s.fsw)) * p.t_on;
        assert!((nc::charge_swing(&tm) / q - 1.0).abs() < 0.2, "{} vs {q}", nc::charge_swing(&tm));
        let h = spec(Variant::HalfBridge, Secondary::CenterTap);
        let (lh, ph) = (suggest_l(&h), operate(&h, suggest_l(&h), 48.0, 1.0));
        let (_, _, th) = traces(&h, lh, &ph);
        assert!((ac_rms2(&th).sqrt() / (0.5 * ph.primary.rms) - 1.0).abs() < 1e-6);
    }

    /// A mid bank of pure capacitance meets its "needed" capacitance at the limit (within the sampling).
    #[test]
    fn mid_need_is_exact_for_pure_capacitance() {
        for v in [Variant::HalfBridge, Variant::FullBridge] {
            let s = spec(v, Secondary::CenterTap);
            let l = suggest_l(&s);
            let mut b = Build::new(&s, l);
            let nm = needs(&s, l, &b)[2];
            b.mid.parts = vec![CapPart { name: "ideal".into(), count: 1, c: nm.c, esr: 0.0, esr_lf: 0.0, esl: 0.0, bias: Default::default(), i_rms_max: 0.0 }];
            let worst = [s.vin_min, s.vin_max]
                .iter()
                .map(|&x| evaluate(&s, l, &b, &operate(&s, l, x, 1.0)).ripple_mid / (b.ripple_mid * mid_ref(&s)))
                .fold(0.0, f64::max);
            assert!((worst - 1.0).abs() < 0.03, "{v:?}: {worst}");
        }
    }

    /// The starting banks pass every check in all nine pairings; a push-pull and a full bridge without a capacitor have no mid bank.
    #[test]
    fn starting_banks_pass() {
        for v in Variant::ALL {
            for sec in Secondary::ALL {
                let s = spec(v, sec);
                let l = suggest_l(&s);
                let b = Build::new(&s, l);
                assert_eq!(check(&s, l, &b), vec![], "{v:?}/{sec:?}");
            }
        }
        let mut s = spec(Variant::FullBridge, Secondary::CenterTap);
        s.c_block = None;
        assert!(!has_mid(&s) && Build::new(&s, suggest_l(&s)).mid.parts.is_empty());
        assert!(!has_mid(&spec(Variant::PushPull, Secondary::CenterTap)));
    }

    #[test]
    fn checks() {
        let s = spec(Variant::HalfBridge, Secondary::CurrentDoubler);
        let l = suggest_l(&s);
        let mut b = Build::new(&s, l);
        b.input.v_rated = 50.0;
        assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::Voltage { side: Side::Input, .. })));
        b.input.v_rated = 100.0;
        b.mid.v_rated = 16.0;
        assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::Voltage { side: Side::Mid, .. })));
        b.mid = Build::new(&s, l).mid;
        b.mid.parts[0].c /= 20.0;
        assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::Ripple { side: Side::Mid, .. })));
        b.mid.parts.clear();
        assert!(check(&s, l, &b).contains(&Problem::EmptyBank { side: Side::Mid }));
        b.mid = Build::new(&s, l).mid;
        b.output.parts[0].i_rms_max = 1e-3;
        assert!(check(&s, l, &b).iter().any(|p| matches!(p, Problem::PartCurrent { side: Side::Output, .. })));
    }

    /// Phase-shifted bridge: the input current trace is the primary current of the power interval (and the reversal before it), averaging the source current.
    #[test]
    fn phase_shifted_input_trace_averages_the_source_current() {
        let s = crate::psfb::Spec::starter(Secondary::CenterTap).into_bridge();
        let l = crate::bridge::suggest_l(&s);
        let p = operate(&s, l, s.vin_min, 1.0);
        let (input, _, mid) = traces(&s, l, &p);
        assert!(mid.is_empty());
        let area: f64 = input.windows(2).map(|w| 0.5 * (w[0][1] + w[1][1]) * (w[1][0] - w[0][0])).sum();
        let avg = area * s.fsw;
        assert!((avg / p.i_source - 1.0).abs() < 0.01, "{avg} against {}", p.i_source);
    }
}
