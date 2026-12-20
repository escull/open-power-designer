// SPDX-License-Identifier: GPL-3.0-or-later
//! Off-the-shelf inductors for the non-isolated stages (slice 2, tab 3 "Use a part"): datasheet values, an optional
//! inductance-versus-current curve and an optional core-loss power law; the operating point with the part's own
//! (swinging) inductance, losses, temperature and the rating checks. Design note: `design/inductor_parts.md`.
//!
//! Swinging inductance: with L(i) from the curve, the current changes by di = v·dt/L(i), so over one slope
//! ∫L(i) di = v·t. The stage model takes one inductance, so the part's is the chord of the flux linkage over the
//! current swing, (Λ(i_hi) − Λ(i_lo))/(i_hi − i_lo) with Λ(i) = ∫₀ⁱ L di, solved together with the swing.
//!
//! Temperature (GUESS, labelled in the app): the datasheet Irms is the current for `irms_rise` with the DC
//! resistance alone, so Rth = rise / (DCR(25 °C + rise)·Irms²); the part's loss times that Rth gives its rise.

use crate::nonisolated::{self as ni, Point};

/// Copper temperature coefficient (1/K).
const ALPHA_CU: f64 = 0.00393;

/// Vendor core-loss estimate P = k·f^a·ΔI^b (W; f in Hz, ΔI peak-to-peak in A). Forms such as K1·f^x·(K2·ΔI)^y
/// convert with k = K1·K2^y.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LossLaw {
    pub k: f64,
    pub a: f64,
    pub b: f64,
}

impl LossLaw {
    pub fn loss(&self, f: f64, delta_i: f64) -> f64 {
        if delta_i <= 0.0 { 0.0 } else { self.k * f.powf(self.a) * delta_i.powf(self.b) }
    }
}

/// One part, SI units.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Part {
    pub name: String,
    pub maker: String,
    /// Footprint / size text (e.g. "12 × 12 × 8 mm").
    pub size: String,
    /// Nominal inductance (H) and its tolerance (fraction, e.g. 0.2).
    pub l: f64,
    pub tol: f64,
    /// Saturation current (A), defined at an inductance drop of `isat_drop` (fraction, e.g. 0.3).
    pub isat: f64,
    pub isat_drop: f64,
    /// Rated RMS current (A) for a rise of `irms_rise` (K).
    pub irms: f64,
    pub irms_rise: f64,
    /// DC resistance at 25 °C, typical and maximum (Ω; maximum 0 = not given).
    pub dcr: f64,
    pub dcr_max: f64,
    /// Self-resonant frequency (Hz, 0 = not given); highest operating temperature (°C, 0 = not given).
    pub srf: f64,
    pub t_max: f64,
    /// Inductance against current, (I (A), L (H)) with rising current; empty = flat at `l`.
    pub curve: Vec<(f64, f64)>,
    pub loss: Option<LossLaw>,
}

impl Part {
    /// Inductance at current `i` (magnitude): linear between the curve points, flat before the first, the last
    /// segment's slope after the last (not below 1 % of nominal).
    pub fn l_at(&self, i: f64) -> f64 {
        let i = i.abs();
        let c = &self.curve;
        match c.len() {
            0 => self.l,
            1 => c[0].1,
            n => {
                if i <= c[0].0 {
                    return c[0].1;
                }
                let k = (1..n).find(|&k| i <= c[k].0).unwrap_or(n - 1);
                let ((i0, l0), (i1, l1)) = (c[k - 1], c[k]);
                let l = if i1 > i0 { l0 + (l1 - l0) * (i - i0) / (i1 - i0) } else { l1 };
                l.max(0.01 * self.l)
            }
        }
    }

    /// Flux linkage Λ(i) = ∫₀ⁱ L di (Wb·turns), odd in i.
    pub fn flux(&self, i: f64) -> f64 {
        let x = i.abs();
        // Breakpoints up to x: 0, the curve currents below x, x; L is linear between them.
        let mut pts = vec![0.0];
        pts.extend(self.curve.iter().map(|p| p.0).filter(|&c| c > 0.0 && c < x));
        pts.push(x);
        let s: f64 = pts.windows(2).map(|w| 0.5 * (w[1] - w[0]) * (self.l_at(w[0]) + self.l_at(w[1]))).sum();
        s * i.signum()
    }

    /// Chord inductance over the swing `lo`..`hi` (H).
    pub fn chord(&self, lo: f64, hi: f64) -> f64 {
        if (hi - lo).abs() < 1e-12 { self.l_at(hi) } else { (self.flux(hi) - self.flux(lo)) / (hi - lo) }
    }

    /// Thermal resistance from the Irms rating (K/W; `None` without the rating).
    pub fn rth(&self) -> Option<f64> {
        (self.irms > 0.0 && self.dcr > 0.0 && self.irms_rise > 0.0)
            .then(|| self.irms_rise / (self.dcr * (1.0 + ALPHA_CU * self.irms_rise) * self.irms * self.irms))
    }
}

/// A swinging inductance: L at a current and the flux linkage Λ(i) = ∫₀ⁱ L di (odd in i).
pub trait Swing {
    fn l_at(&self, i: f64) -> f64;
    fn flux(&self, i: f64) -> f64;
    /// Chord inductance over the swing `lo`..`hi` (H).
    fn chord(&self, lo: f64, hi: f64) -> f64 {
        if (hi - lo).abs() < 1e-12 { self.l_at(hi) } else { (self.flux(hi) - self.flux(lo)) / (hi - lo) }
    }
}

impl Swing for Part {
    fn l_at(&self, i: f64) -> f64 {
        Part::l_at(self, i)
    }
    fn flux(&self, i: f64) -> f64 {
        Part::flux(self, i)
    }
}

/// The stage with the part, its inductance scaled by `scale` (1 = nominal, 1 − tol = lowest), and that inductance.
pub fn operate(spec: &ni::Spec, part: &Part, scale: f64, vin: f64, load: f64) -> (Point, f64) {
    operate_swing(spec, part, scale, vin, load)
}

/// [`operate`] for any swinging inductance: the chord over its own swing, by damped fixed-point iteration.
pub fn operate_swing(spec: &ni::Spec, part: &impl Swing, scale: f64, vin: f64, load: f64) -> (Point, f64) {
    let mut l = part.l_at(0.0) * scale;
    let mut p = ni::operate(spec, l, vin, load);
    for _ in 0..100 {
        let lo = if p.ccm { p.inductor.min } else { 0.0 };
        let l_new = scale * part.chord(lo, p.inductor.max);
        if !(l_new.is_finite() && l_new > 0.0) {
            break;
        }
        let done = (l_new - l).abs() <= 1e-9 * l;
        l = 0.5 * (l + l_new);
        p = ni::operate(spec, l, vin, load);
        if done {
            break;
        }
    }
    (p, l)
}

/// The part at one operating point (nominal inductance).
#[derive(Debug, Clone, PartialEq)]
pub struct Eval {
    pub point: Point,
    /// Inductance the stage sees (chord over the swing, H).
    pub l: f64,
    pub i_pk: f64,
    pub ripple: f64,
    pub i_rms: f64,
    /// Copper loss with the hot DC resistance; core loss from the part's law (`None`: not given); total (W).
    pub p_cu: f64,
    pub p_core: Option<f64>,
    pub p_total: f64,
    /// Rth from the rating (K/W) and the temperature (°C); `None` without a rating.
    pub rth: Option<f64>,
    pub t: Option<f64>,
    /// The temperature settled (false: it ran away; without a rating there is no temperature and this stays true).
    pub converged: bool,
}

pub fn evaluate(spec: &ni::Spec, part: &Part, vin: f64, load: f64, ambient: f64) -> Eval {
    let (p, l) = operate(spec, part, 1.0, vin, load);
    let ripple = p.inductor.max - if p.ccm { p.inductor.min } else { 0.0 };
    let i_rms = p.inductor.rms;
    let p_core = part.loss.map(|law| law.loss(spec.fsw, ripple));
    let rth = part.rth();
    let losses = |t: f64| {
        let cu = part.dcr * (1.0 + ALPHA_CU * (t - 25.0)) * i_rms * i_rms;
        (cu, cu + p_core.unwrap_or(0.0))
    };
    let mut t = ambient;
    let mut converged = true;
    if let Some(r) = rth {
        converged = false;
        for _ in 0..100 {
            let t_new = ambient + losses(t).1 * r;
            let settled = (t_new - t).abs() < 1e-6;
            t = t_new;
            if !t_new.is_finite() || t_new > 1000.0 || settled {
                converged = t_new.is_finite() && t_new <= 1000.0;
                break;
            }
        }
    }
    let (p_cu, p_total) = losses(t);
    Eval { i_pk: p.inductor.max, point: p, l, ripple, i_rms, p_cu, p_core, p_total, rth, t: rth.map(|_| t), converged }
}

/// Self-resonance below this multiple of the switching frequency is flagged (GUESS: rule of thumb).
pub const SRF_MARGIN: f64 = 10.0;

/// Failed checks of a part.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Peak current with the lowest inductance (tolerance) above Isat.
    AboveIsat { vin: f64, i_pk: f64, isat: f64 },
    AboveIrms { vin: f64, i_rms: f64, irms: f64 },
    TooHot { vin: f64, t: f64, t_max: f64 },
    LowSrf { srf: f64 },
}

/// Checks at Vin min and max, full load.
pub fn check(spec: &ni::Spec, part: &Part, ambient: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    for vin in [spec.vin_min, spec.vin_max] {
        let (low, _) = operate(spec, part, 1.0 - part.tol.clamp(0.0, 0.9), vin, 1.0);
        if part.isat > 0.0 && low.inductor.max > part.isat {
            v.push(Problem::AboveIsat { vin, i_pk: low.inductor.max, isat: part.isat });
        }
        let e = evaluate(spec, part, vin, 1.0, ambient);
        if part.irms > 0.0 && e.i_rms > part.irms {
            v.push(Problem::AboveIrms { vin, i_rms: e.i_rms, irms: part.irms });
        }
        // A temperature that ran away (or is not a number) is too hot whatever the limit.
        if let Some(t) = e.t.filter(|&t| part.t_max > 0.0 && (!e.converged || t > part.t_max)) {
            v.push(Problem::TooHot { vin, t, t_max: part.t_max });
        }
    }
    if part.srf > 0.0 && part.srf < SRF_MARGIN * spec.fsw {
        v.push(Problem::LowSrf { srf: part.srf });
    }
    v
}

/// One row of the part list: the part's index, its worst full-load loss and temperature, and its problems.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub index: usize,
    pub worst: Eval,
    pub problems: Vec<Problem>,
}

/// Parts whose nominal inductance is within `l_range` (H) ranked: without problems first, then by the
/// worst-corner loss.
pub fn candidates(spec: &ni::Spec, parts: &[Part], l_range: (f64, f64), ambient: f64) -> Vec<Candidate> {
    let mut v: Vec<Candidate> = parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.l >= l_range.0 && p.l <= l_range.1)
        .map(|(index, p)| {
            let worst = [spec.vin_min, spec.vin_max]
                .iter()
                .map(|&vin| evaluate(spec, p, vin, 1.0, ambient))
                .max_by(|a, b| a.p_total.total_cmp(&b.p_total))
                .unwrap();
            Candidate { index, worst, problems: check(spec, p, ambient) }
        })
        .collect();
    v.sort_by(|a, b| a.problems.is_empty().cmp(&b.problems.is_empty()).reverse().then(a.worst.p_total.total_cmp(&b.worst.p_total)));
    v
}

/// The first part of [`candidates`] (lowest worst-corner loss; the library has no volume, so "smallest" is not
/// available) that passes every check with `margin` (0 to <1) of headroom: the peak current must stay within
/// Isat, the RMS current within Irms and the temperature rise within the part's allowed rise, each multiplied by
/// 1 − margin. Returns the index into `parts`; `None` when no part in the L range passes.
pub fn best_part(spec: &ni::Spec, parts: &[Part], l_range: (f64, f64), ambient: f64, margin: f64) -> Option<usize> {
    candidates(spec, &with_margin(parts, ambient, margin), l_range, ambient).into_iter().find(|c| c.problems.is_empty()).map(|c| c.index)
}

/// The parts with Isat, the rated Irms and the allowed temperature rise (Tmax - ambient) each multiplied by
/// 1 - `margin` (0 to <1), for a search that must keep headroom.
pub fn with_margin(parts: &[Part], ambient: f64, margin: f64) -> Vec<Part> {
    let keep = 1.0 - margin.clamp(0.0, 0.9);
    parts
        .iter()
        .map(|p| Part {
            isat: p.isat * keep,
            irms: p.irms * keep,
            t_max: if p.t_max > 0.0 { ambient + (p.t_max - ambient).max(0.0) * keep } else { 0.0 },
            ..p.clone()
        })
        .collect()
}

/// Made-up example parts (the library's starting rows; replace with datasheet values).
pub fn examples() -> Vec<Part> {
    let part = |name: &str, l: f64, isat: f64, irms: f64, dcr: f64, curve: Vec<(f64, f64)>| Part {
        name: name.into(),
        maker: "example".into(),
        size: "12 × 12 × 8 mm".into(),
        l,
        tol: 0.2,
        isat,
        isat_drop: 0.3,
        irms,
        irms_rise: 40.0,
        dcr,
        dcr_max: dcr * 1.2,
        srf: 20e6,
        t_max: 125.0,
        curve,
        loss: Some(LossLaw { k: 2e-9, a: 1.2, b: 2.2 }),
    };
    vec![
        part("Shielded 22 µH 6 A (made-up values)", 22e-6, 6.0, 5.0, 0.025, vec![(0.0, 22e-6), (4.0, 20e-6), (6.0, 15.4e-6), (8.0, 9e-6)]),
        part("Shielded 33 µH 5 A (made-up values)", 33e-6, 5.0, 4.2, 0.038, vec![(0.0, 33e-6), (3.0, 30e-6), (5.0, 23.1e-6), (7.0, 12e-6)]),
        part("Powder-core 27 µH 9 A (made-up values)", 27e-6, 9.0, 6.5, 0.018, vec![(0.0, 27e-6), (3.0, 25e-6), (6.0, 22e-6), (9.0, 18.9e-6), (12.0, 15e-6)]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::Topology;

    fn buck() -> ni::Spec {
        ni::Spec { topology: Topology::Buck, vin_min: 36.0, vin_max: 60.0, vout: 12.0, iout: 4.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    #[test]
    fn flat_part_is_the_plain_stage() {
        let mut p = examples().remove(0);
        p.curve.clear();
        let s = buck();
        let (pt, l) = operate(&s, &p, 1.0, 60.0, 1.0);
        assert!((l / p.l - 1.0).abs() < 1e-12);
        let plain = ni::operate(&s, p.l, 60.0, 1.0);
        assert!((pt.inductor.max / plain.inductor.max - 1.0).abs() < 1e-12 && pt.ccm == plain.ccm);
        assert!((p.flux(3.0) - 3.0 * p.l).abs() < 1e-15 && (p.flux(-3.0) + 3.0 * p.l).abs() < 1e-15);
    }

    #[test]
    fn swinging_part_uses_the_chord() {
        let p = &examples()[0];
        let s = buck();
        let (pt, l) = operate(&s, p, 1.0, 60.0, 1.0);
        // Converged: the stage's L is the chord over its own swing, and below nominal at 4 A.
        assert!((p.chord(pt.inductor.min, pt.inductor.max) / l - 1.0).abs() < 1e-6);
        assert!(l < 21e-6 && l > 19e-6, "{l}");
        // The ripple is the one that inductance gives.
        let r = (60.0 - 12.0) * pt.duty / s.fsw / l;
        assert!(((pt.inductor.max - pt.inductor.min) / r - 1.0).abs() < 1e-9);
    }

    #[test]
    fn ratings_and_ranking() {
        let s = ni::Spec { iout: 4.5, ..buck() };
        let parts = examples();
        let c = candidates(&s, &parts, (15e-6, 40e-6), 40.0);
        assert_eq!(c.len(), 3);
        // The 9 A powder part passes and is first; the 5 A part is over Isat at 4.5 A + ripple with −20 %.
        assert_eq!(parts[c[0].index].isat, 9.0);
        assert!(c[0].problems.is_empty(), "{:?}", c[0].problems);
        let five = c.iter().find(|x| parts[x.index].isat == 5.0).unwrap();
        assert!(five.problems.iter().any(|p| matches!(p, Problem::AboveIsat { .. })), "{:?}", five.problems);
        // Temperature from the rating: at the rated current, DC loss alone gives the rated rise.
        let p = &parts[0];
        let r = p.rth().unwrap();
        assert!((p.dcr * (1.0 + ALPHA_CU * p.irms_rise) * p.irms * p.irms * r - p.irms_rise).abs() < 1e-9);
        let e = &c[0].worst;
        assert!(e.t.unwrap() > 40.0 && e.p_core.unwrap() > 0.0 && e.p_total > e.p_cu);
    }

    #[test]
    fn runaway_is_not_converged_and_too_hot() {
        let s = buck();
        let mut p = examples().remove(0);
        let e = evaluate(&s, &p, 36.0, 1.0, 40.0);
        assert!(e.converged && e.t.is_some());
        // A tiny current rating gives a huge Rth: the part heats past any sane temperature on the first step.
        p.irms = 0.01;
        p.t_max = 125.0;
        let e = evaluate(&s, &p, 36.0, 1.0, 40.0);
        assert!(!e.converged, "{:?}", e.t);
        assert!(check(&s, &p, 40.0).iter().any(|x| matches!(x, Problem::TooHot { .. })));
    }

    #[test]
    fn best_part_keeps_the_margin() {
        let s = ni::Spec { iout: 4.5, ..buck() };
        let parts = examples();
        let r = (15e-6, 40e-6);
        // No margin: the top of the list (the 9 A powder part).
        let i = best_part(&s, &parts, r, 40.0, 0.0).unwrap();
        assert_eq!(parts[i].isat, 9.0);
        assert_eq!(candidates(&s, &parts, r, 40.0)[0].index, i);
        // Half of Isat is below the peak current of every part: nothing passes.
        assert!(best_part(&s, &parts, r, 40.0, 0.5).is_none());
        // Whatever a margin picks passes without it.
        if let Some(j) = best_part(&s, &parts, r, 40.0, 0.2) {
            assert!(check(&s, &parts[j], 40.0).is_empty());
        }
        // A range with no part finds none.
        assert!(best_part(&s, &parts, (1.0, 2.0), 40.0, 0.0).is_none());
    }
}
