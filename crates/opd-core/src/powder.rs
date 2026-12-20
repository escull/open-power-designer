// SPDX-License-Identifier: GPL-3.0-or-later
//! Powder-core inductors for the non-isolated stages (slice 2, tab 3 "Design on a powder core"): a toroid of a
//! distributed-gap powder material (alloy or iron powder), whose permeability falls with the DC field. No discrete
//! gap: the turns set the inductance and the field, so the inductance swings with the current. Design note:
//! `design/powder_cores.md`.
//!
//! Material data in the form powder-core makers publish (converted to SI on import, see the `from_vendor`
//! functions): permeability roll-off µ/µi = 1/(a + b·H^c) and core loss Pv = k·B^x·f^y with B the peak AC flux.
//! The inductance at current i is AL·N²·µ(N·i/le)/µi, with AL = µ0·µi·Ae/le; the stage sees its chord over the
//! current swing (`inductor_part::Swing`), the same as for a swinging part.
//!
//! Winding (own model, GUESS in its details): round wire in layers on the inside of the toroid, each layer as many
//! turns as fit around the inner circumference; the outside spreads over the larger outer circumference. The
//! temperature rise uses the natural-convection rule ΔT = (P / A)^0.833 (mW, cm², the wound surface area), as
//! powder-core catalogues give it.

use std::f64::consts::PI;

use crate::inductor_part::{operate_swing, Swing};
use crate::magnetics::{rho_copper, Wire, MU0};
use crate::nonisolated::{self as ni, Point};

/// One oersted in A/m.
pub const OE: f64 = 1000.0 / (4.0 * PI);

/// Permeability roll-off with DC bias: µ/µi = 1/(a + b·H^c), H in A/m.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Rolloff {
    pub a: f64,
    pub b: f64,
    pub c: f64,
}

impl Rolloff {
    /// From the published form: percent of initial permeability = 1/(a + b·H^c) with H in oersted.
    pub fn from_vendor(a: f64, b: f64, c: f64) -> Rolloff {
        Rolloff { a: 100.0 * a, b: 100.0 * b * (1.0 / OE).powf(c), c }
    }

    /// Back to the published form (a, b, c).
    pub fn to_vendor(&self) -> (f64, f64, f64) {
        (self.a / 100.0, self.b / 100.0 * OE.powf(self.c), self.c)
    }

    /// µ/µi at field `h` (A/m).
    pub fn fraction(&self, h: f64) -> f64 {
        let x = self.a + self.b * h.abs().powf(self.c);
        if x > 0.0 { 1.0 / x } else { 1.0 }
    }
}

/// Core loss density Pv = k·B^x·f^y (W/m³; B peak AC flux in T, f in Hz).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PowderLoss {
    pub k: f64,
    pub x: f64,
    pub y: f64,
}

impl PowderLoss {
    /// From the published form: P (mW/cm³) = a·B^b·f^c with B in T and f in kHz.
    pub fn from_vendor(a: f64, b: f64, c: f64) -> PowderLoss {
        PowderLoss { k: a * 1e3 * 1e-3f64.powf(c), x: b, y: c }
    }

    pub fn to_vendor(&self) -> (f64, f64, f64) {
        (self.k * 1e-3 / 1e-3f64.powf(self.y), self.x, self.y)
    }

    pub fn pv(&self, b_ac: f64, f: f64) -> f64 {
        if b_ac <= 0.0 { 0.0 } else { self.k * b_ac.powf(self.x) * f.powf(self.y) }
    }
}

/// A powder material at one permeability (makers fit each permeability separately).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Material {
    /// E.g. "Alloy 60µ"; unique in the library.
    pub name: String,
    pub maker: String,
    pub mu_i: f64,
    pub rolloff: Rolloff,
    pub loss: PowderLoss,
    /// Saturation flux density (T).
    pub bsat: f64,
    /// AL tolerance (fraction, e.g. 0.08).
    pub tol: f64,
    /// Highest operating temperature (°C, 0 = not given).
    pub t_max: f64,
}

/// A toroid (dimensions over the coating), SI units.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Toroid {
    pub name: String,
    pub maker: String,
    pub od: f64,
    pub id: f64,
    pub ht: f64,
    /// Effective path length, area and volume.
    pub le: f64,
    pub ae: f64,
    pub ve: f64,
    /// Materials it is made in; empty = every material of the same maker.
    pub materials: Vec<String>,
}

impl Toroid {
    /// A toroid with le, Ae and Ve from its dimensions (rectangular section: le = π(OD − ID)/ln(OD/ID),
    /// Ae = HT·(OD − ID)/2; makers' values are a little lower for the rounded edges).
    pub fn from_dimensions(name: &str, maker: &str, od: f64, id: f64, ht: f64) -> Toroid {
        let le = PI * (od - id) / (od / id).ln();
        let ae = ht * (od - id) / 2.0;
        Toroid { name: name.into(), maker: maker.into(), od, id, ht, le, ae, ve: le * ae, materials: Vec::new() }
    }

    /// Inductance factor (H per turn²) in `m`, without bias.
    pub fn al(&self, m: &Material) -> f64 {
        MU0 * m.mu_i * self.ae / self.le
    }

    pub fn window(&self) -> f64 {
        PI * self.id * self.id / 4.0
    }

    /// Whether the core is made in `m`.
    pub fn takes(&self, m: &Material) -> bool {
        if self.materials.is_empty() { self.maker.is_empty() || m.maker.is_empty() || self.maker == m.maker } else { self.materials.iter().any(|n| *n == m.name) }
    }
}

/// Default lowest permeability at the peak current (fraction of µi, GUESS: a common design rule keeps it above
/// about half).
pub const DEFAULT_MIN_MU: f64 = 0.5;
/// Default largest window fill (insulated wire area over the window, GUESS: about what a toroid winder reaches).
pub const DEFAULT_MAX_FILL: f64 = 0.45;

/// Everything the user chooses for a powder-core inductor.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Build {
    pub core: Toroid,
    pub material: Material,
    /// Turns, wire size, strands and insulation (`wire.turns` is the turn count).
    pub wire: Wire,
    pub ambient: f64,
    pub rise_max: f64,
    pub min_mu: f64,
    pub max_fill: f64,
}

/// Field per ampere (A/m per A).
pub(crate) fn h_per_amp(b: &Build) -> f64 {
    b.wire.turns as f64 / b.core.le
}

impl Swing for Build {
    fn l_at(&self, i: f64) -> f64 {
        let n = self.wire.turns as f64;
        self.core.al(&self.material) * n * n * self.material.rolloff.fraction(h_per_amp(self) * i)
    }

    /// Simpson's rule over the roll-off (smooth, 64 intervals).
    fn flux(&self, i: f64) -> f64 {
        let x = i.abs();
        if x == 0.0 {
            return 0.0;
        }
        let m = 64;
        let dx = x / m as f64;
        let s: f64 = (0..=m).map(|k| (if k == 0 || k == m { 1.0 } else if k % 2 == 1 { 4.0 } else { 2.0 }) * self.l_at(k as f64 * dx)).sum();
        s * dx / 3.0 * i.signum()
    }
}

/// The winding on the toroid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Winding {
    /// Layers on the inside; `None`: the turns do not fit through the hole.
    pub layers: Option<u32>,
    /// Wire length (m), insulated wire area over the window.
    pub length: f64,
    pub fill: f64,
    /// Wound outer diameter, the hole left and the wound height (m).
    pub od: f64,
    pub hole: f64,
    pub ht: f64,
    /// Outer surface of the wound part (m²), for the temperature rise.
    pub area: f64,
}

/// Lay `wire` on `core` (see the module note).
pub fn winding(core: &Toroid, wire: &Wire) -> Winding {
    let d = wire.outer();
    let across = wire.side_by_side() as f64;
    let n = wire.turns as f64;
    let fill = n * across * d * d / (core.id * core.id);
    let w = (core.od - core.id) / 2.0;
    // Inside: layer k has its wire centres on the diameter ID − (2k + 1)·d.
    let (mut left, mut layers, mut inner_len) = (n, 0u32, Vec::new());
    while left > 0.0 {
        let dk = core.id - (2.0 * layers as f64 + 1.0) * d;
        let cap = if dk > d { (PI * dk / (across * d) * (1.0 + 1e-12)).floor() } else { 0.0 };
        if cap < 1.0 {
            return Winding { layers: None, length: 0.0, fill, od: core.od, hole: 0.0, ht: core.ht, area: 0.0 };
        }
        let here = left.min(cap);
        inner_len.push((layers, here));
        left -= here;
        layers += 1;
    }
    let t_in = layers as f64 * d;
    // Outside: the same turns over the larger circumference (at least one wire thick).
    let t_out = (n * across * d * d / (PI * core.od)).max(d).min(t_in);
    let ratio = t_out / t_in;
    let length: f64 = inner_len
        .iter()
        .map(|&(k, turns)| {
            let r_in = (k as f64 + 0.5) * d;
            turns * (2.0 * (w + core.ht) + PI * r_in * (1.0 + ratio))
        })
        .sum();
    let (od, hole, ht) = (core.od + 2.0 * t_out, (core.id - 2.0 * t_in).max(0.0), core.ht + t_in + t_out);
    let area = PI / 2.0 * (od * od - hole * hole) + PI * (od + hole) * ht;
    Winding { layers: Some(layers), length, fill, od, hole, ht, area }
}

/// AC resistance factor Rac/Rdc of a toroid winding at one frequency `f` (Hz) and copper temperature `t_c`: Dowell's
/// formula for `layers` layers of round wire (each conductor as the square of equal area, side h = d·√(π/4)), porosity
/// η = the fraction of the layer breadth the conductors of the first (fullest) layer cover, Δ = h/δ·√η:
/// FR = Δ·[ (sinh 2Δ + sin 2Δ)/(cosh 2Δ − cos 2Δ) + (2(m² − 1)/3)·(sinh Δ − sin Δ)/(cosh Δ + cos Δ) ].
/// `breadth` = the inner circumference the first layer lies on (m). A litz bundle is a square stack of strands
/// (√n across, √n deep: m is multiplied by √n, as the transformer's fit does); the bundle-level proximity effect of
/// the twisting is left out. Valid for one sinusoid; a triangular ripple has harmonics, which add somewhat.
pub fn toroid_fr(wire: &Wire, turns: f64, layers: u32, breadth: f64, f: f64, t_c: f64) -> f64 {
    let across = wire.fr_strands().max(1) as f64;
    let m = layers.max(1) as f64 * wire.fr_depth();
    let h = wire.d * (PI / 4.0).sqrt();
    let pitch = wire.outer();
    let per_layer = breadth / (pitch * wire.side_by_side() as f64);
    let eta = (turns.min(per_layer).max(1.0) * across * h / breadth).clamp(1e-6, 1.0);
    let delta = (rho_copper(t_c) / (PI * f * MU0)).sqrt();
    let x = h / delta * eta.sqrt();
    if x < 1e-3 {
        return 1.0;
    }
    // For large x the two quotients are 1 (and sinh/cosh would overflow).
    let (q1, q2) = if x > 20.0 {
        (1.0, 1.0)
    } else {
        (((2.0 * x).sinh() + (2.0 * x).sin()) / ((2.0 * x).cosh() - (2.0 * x).cos()), (x.sinh() - x.sin()) / (x.cosh() + x.cos()))
    };
    (x * (q1 + 2.0 * (m * m - 1.0) / 3.0 * q2)).max(1.0)
}

/// Temperature rise (K) for loss `p` (W) from surface `area` (m²): (P[mW] / A[cm²])^0.833.
pub fn rise(p: f64, area: f64) -> f64 {
    if p <= 0.0 || area <= 0.0 { 0.0 } else { (p * 1e3 / (area * 1e4)).powf(0.833) }
}

/// The inductor at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Eval {
    pub point: Point,
    /// Inductance without bias, and the one the stage sees (chord over the swing) (H).
    pub l0: f64,
    pub l: f64,
    /// Field at the peak current (A/m), µ/µi there, peak flux and swing (T).
    pub h_pk: f64,
    pub mu_pk: f64,
    pub b_pk: f64,
    pub delta_b: f64,
    pub winding: Winding,
    pub p_core: f64,
    pub rdc: f64,
    pub fr: f64,
    pub p_cu: f64,
    pub p_total: f64,
    pub t: f64,
    pub converged: bool,
}

/// The stage with the build (inductance scaled by `scale`) at `vin`, `load`.
pub fn operate(spec: &ni::Spec, b: &Build, scale: f64, vin: f64, load: f64) -> (Point, f64) {
    operate_swing(spec, b, scale, vin, load)
}

pub fn evaluate(spec: &ni::Spec, b: &Build, vin: f64, load: f64) -> Eval {
    let (p, l) = operate(spec, b, 1.0, vin, load);
    let n = b.wire.turns.max(1) as f64;
    let lo = if p.ccm { p.inductor.min } else { 0.0 };
    let h_pk = h_per_amp(b) * p.inductor.max;
    let b_pk = b.flux(p.inductor.max) / (n * b.core.ae);
    let delta_b = (b.flux(p.inductor.max) - b.flux(lo)) / (n * b.core.ae);
    let p_core = b.material.loss.pv(delta_b / 2.0, spec.fsw) * b.core.ve;
    let wd = winding(&b.core, &b.wire);
    let area_cu = b.wire.strands as f64 * PI * b.wire.d * b.wire.d / 4.0;
    let i_ac2 = (p.inductor.rms * p.inductor.rms - p.inductor.avg * p.inductor.avg).max(0.0);
    let copper = |t: f64| {
        let rdc = rho_copper(t) * wd.length / area_cu;
        // The winding breadth of a toroid is the inner circumference.
        let breadth = PI * (b.core.id - b.wire.outer()).max(b.wire.outer());
        let fr = toroid_fr(&b.wire, n, wd.layers.unwrap_or(1), breadth, spec.fsw, t);
        (rdc, fr, rdc * p.inductor.avg * p.inductor.avg + fr * rdc * i_ac2)
    };
    let mut t = b.ambient;
    let mut converged = false;
    for _ in 0..200 {
        let t_new = b.ambient + rise(p_core + copper(t).2, wd.area);
        if !t_new.is_finite() || t_new > 1000.0 {
            break;
        }
        if (t_new - t).abs() < 1e-6 {
            t = t_new;
            converged = true;
            break;
        }
        t = t_new;
    }
    let (rdc, fr, p_cu) = copper(t);
    Eval {
        l0: b.l_at(0.0),
        l,
        h_pk,
        mu_pk: b.material.rolloff.fraction(h_pk),
        b_pk,
        delta_b,
        winding: wd,
        p_core,
        rdc,
        fr,
        p_cu,
        p_total: p_core + p_cu,
        t,
        converged,
        point: p,
    }
}

/// Failed checks of a build.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NoFit,
    Overfull { fill: f64, max: f64 },
    /// The inductance the stage sees at full load (nominal AL) is below the target.
    LowInductance { vin: f64, l: f64, target: f64 },
    /// µ/µi at the peak current with the AL at its tolerance minimum below the limit.
    LowPermeability { vin: f64, mu: f64, min: f64 },
    Saturation { vin: f64, b_pk: f64, bsat: f64 },
    NoThermalEquilibrium { vin: f64 },
    TooHot { vin: f64, rise: f64, max: f64 },
    AboveTmax { vin: f64, t: f64, t_max: f64 },
}

/// Checks at Vin min and max, full load, for target inductance `l_target`.
pub fn check(spec: &ni::Spec, b: &Build, l_target: f64) -> Vec<Problem> {
    let mut v = Vec::new();
    let wd = winding(&b.core, &b.wire);
    if wd.layers.is_none() {
        v.push(Problem::NoFit);
    } else if wd.fill > b.max_fill * (1.0 + 1e-9) {
        v.push(Problem::Overfull { fill: wd.fill, max: b.max_fill });
    }
    for vin in [spec.vin_min, spec.vin_max] {
        let e = evaluate(spec, b, vin, 1.0);
        if e.l < l_target * (1.0 - 1e-6) {
            v.push(Problem::LowInductance { vin, l: e.l, target: l_target });
        }
        let (low, _) = operate(spec, b, 1.0 - b.material.tol.clamp(0.0, 0.9), vin, 1.0);
        let mu = b.material.rolloff.fraction(h_per_amp(b) * low.inductor.max);
        if mu < b.min_mu {
            v.push(Problem::LowPermeability { vin, mu, min: b.min_mu });
        }
        if b.material.bsat > 0.0 && e.b_pk > b.material.bsat {
            v.push(Problem::Saturation { vin, b_pk: e.b_pk, bsat: b.material.bsat });
        }
        if !e.converged {
            v.push(Problem::NoThermalEquilibrium { vin });
        } else {
            if e.t - b.ambient > b.rise_max {
                v.push(Problem::TooHot { vin, rise: e.t - b.ambient, max: b.rise_max });
            }
            if b.material.t_max > 0.0 && e.t > b.material.t_max {
                v.push(Problem::AboveTmax { vin, t: e.t, t_max: b.material.t_max });
            }
        }
    }
    v
}

/// The smaller full-load chord inductance of Vin min and max with `n` turns.
fn full_load_l(spec: &ni::Spec, b: &Build, n: u32) -> f64 {
    let mut x = b.clone();
    x.wire.turns = n;
    [spec.vin_min, spec.vin_max].iter().map(|&v| operate(spec, &x, 1.0, v, 1.0).1).fold(f64::INFINITY, f64::min)
}

/// Largest turn count tried.
const N_MAX: u32 = 2000;

/// The fewest turns whose full-load inductance (both corners, nominal AL) reaches `l_target`; `None` if the
/// roll-off never lets it (more turns lower µ faster than N² raises L).
pub fn suggest_turns(spec: &ni::Spec, b: &Build, l_target: f64) -> Option<u32> {
    let al = b.core.al(&b.material);
    if !(al > 0.0 && l_target > 0.0) {
        return None;
    }
    let mut lo = ((l_target / al).sqrt().ceil() as u32).max(1);
    if full_load_l(spec, b, lo) >= l_target {
        return Some(lo);
    }
    // Grow until reached; stop once the inductance falls (past its maximum over N).
    let mut prev = full_load_l(spec, b, lo);
    let mut hi = lo;
    loop {
        let next = (hi + (hi / 4).max(1)).min(N_MAX);
        let l = full_load_l(spec, b, next);
        if l >= l_target {
            hi = next;
            break;
        }
        if l <= prev || next == N_MAX {
            return None;
        }
        prev = l;
        lo = next;
        hi = next;
    }
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if full_load_l(spec, b, mid) >= l_target { hi = mid } else { lo = mid }
    }
    Some(hi)
}

/// The largest bare wire (rounded down to 0.01 mm) that keeps the fill within `max_fill` and fits; `None` if not
/// even 0.05 mm does.
pub fn suggest_wire(core: &Toroid, wire: &Wire, max_fill: f64) -> Option<f64> {
    let fits = |d: f64| {
        let w = Wire { d, ..*wire };
        let wd = winding(core, &w);
        wd.layers.is_some() && wd.fill <= max_fill
    };
    let (mut lo, mut hi) = (0.05e-3, 6e-3);
    if !fits(lo) {
        return None;
    }
    for _ in 0..50 {
        let mid = 0.5 * (lo + hi);
        if fits(mid) { lo = mid } else { hi = mid }
    }
    Some(((lo * 1e5 + 1e-9).floor() / 1e5).max(0.05e-3))
}

/// The suggested wire is no thicker than this current density needs (A/m², GUESS: more copper rarely pays and a
/// thick wire is hard to wind on a toroid).
pub const MIN_CURRENT_DENSITY: f64 = 2e6;

/// `template` on `core` in `material` with the suggested turns and wire (window fill, capped at
/// [`MIN_CURRENT_DENSITY`] for the larger full-load RMS current).
pub fn suggest(spec: &ni::Spec, template: &Build, core: &Toroid, material: &Material, l_target: f64) -> Option<Build> {
    let mut b = Build { core: core.clone(), material: material.clone(), ..template.clone() };
    b.wire.turns = suggest_turns(spec, &b, l_target)?;
    let d_fill = suggest_wire(core, &b.wire, b.max_fill)?;
    let i_rms = [spec.vin_min, spec.vin_max].iter().map(|&v| operate(spec, &b, 1.0, v, 1.0).0.inductor.rms).fold(0.0, f64::max);
    let d_j = (4.0 * i_rms / (PI * MIN_CURRENT_DENSITY * b.wire.strands.max(1) as f64)).sqrt();
    b.wire.d = d_fill.min(((d_j * 1e5).ceil() / 1e5).max(0.05e-3));
    Some(b)
}

/// One row of the core list.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub build: Build,
    pub worst: Eval,
    pub problems: Vec<Problem>,
}

/// Every core × material the library allows, with the suggested turns and wire: without problems first, then the
/// smallest core, then the lower worst-corner loss.
pub fn candidates(spec: &ni::Spec, template: &Build, cores: &[Toroid], materials: &[Material], l_target: f64) -> Vec<Candidate> {
    let mut v: Vec<Candidate> = Vec::new();
    for c in cores {
        for m in materials.iter().filter(|m| c.takes(m)) {
            let Some(b) = suggest(spec, template, c, m, l_target) else { continue };
            let worst = [spec.vin_min, spec.vin_max]
                .iter()
                .map(|&vin| evaluate(spec, &b, vin, 1.0))
                .max_by(|x, y| x.p_total.total_cmp(&y.p_total))
                .unwrap();
            let problems = check(spec, &b, l_target);
            v.push(Candidate { build: b, worst, problems });
        }
    }
    v.sort_by(|a, b| {
        a.problems.is_empty().cmp(&b.problems.is_empty()).reverse().then(a.build.core.ve.total_cmp(&b.build.core.ve)).then(a.worst.p_total.total_cmp(&b.worst.p_total))
    });
    v
}

/// The smallest toroid found by [`smallest`].
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    /// The suggested build (turns, wire, strands) at the template's own limits.
    pub build: Build,
    /// Toroids tried, up to and including this one.
    pub tried: usize,
    /// Parallel strands it was found with.
    pub strands: u32,
}

impl Fit {
    /// The result line of the tab's button; `sizes` = toroids in the library.
    pub fn note(&self, sizes: usize) -> String {
        let strands = if self.strands > 1 { format!(", {} strands in parallel", self.strands) } else { String::new() };
        format!("{} in {}{strands}: smallest of {sizes} toroids that passes", self.build.core.name, self.build.material.name)
    }
}

/// The smallest toroid (by Ve) of `cores` for which some allowed material gives a build, with the suggested turns
/// and wire, that passes [`check`]. Of the materials that pass on that toroid the lower worst-corner loss wins (as in
/// [`candidates`]). A toroid that fails is retried with 2, 3, ... `max_strands` parallel strands (from the template's
/// own count) before the next one.
///
/// Suggestions come from `ideal` (L5: the stage without the fed-back losses), the checks from `spec`, as the tab does.
/// `margin` (0 to <1) is the headroom the toroid must keep: it has to pass with the allowed rise, the window fill and
/// Bsat each multiplied by 1 − margin. The returned build has the template's normal limits.
pub fn smallest(spec: &ni::Spec, ideal: &ni::Spec, template: &Build, cores: &[Toroid], materials: &[Material], l_target: f64, margin: f64, max_strands: u32) -> Option<Fit> {
    search(
        template,
        cores,
        materials,
        margin,
        max_strands,
        |t, c, m| suggest(ideal, t, c, m, l_target),
        |b| check(spec, b, l_target).is_empty(),
        |b| [spec.vin_min, spec.vin_max].iter().map(|&v| evaluate(spec, b, v, 1.0).p_total).fold(0.0, f64::max),
    )
}

/// The search behind [`smallest`] (and the PFC's): `suggest` makes the build of a template on a core and material,
/// `passes` is its checks, `loss` the worst-corner loss that picks between the materials that pass.
#[allow(clippy::too_many_arguments)]
pub fn search(
    template: &Build,
    cores: &[Toroid],
    materials: &[Material],
    margin: f64,
    max_strands: u32,
    mut suggest: impl FnMut(&Build, &Toroid, &Material) -> Option<Build>,
    mut passes: impl FnMut(&Build) -> bool,
    mut loss: impl FnMut(&Build) -> f64,
) -> Option<Fit> {
    let keep = 1.0 - margin.clamp(0.0, 0.9);
    let first = template.wire.strands.max(1);
    let mut order: Vec<&Toroid> = cores.iter().collect();
    order.sort_by(|a, b| a.ve.total_cmp(&b.ve));
    for (tried, core) in order.into_iter().enumerate() {
        for strands in first..=max_strands.max(first) {
            let mut t = template.clone();
            t.wire.strands = strands;
            let mut tight = t.clone();
            tight.rise_max *= keep;
            tight.max_fill *= keep;
            let mut best: Option<(f64, Build)> = None;
            for m in materials.iter().filter(|m| core.takes(m)) {
                let mut tm = m.clone();
                tm.bsat *= keep;
                let Some(b) = suggest(&tight, core, &tm) else { continue };
                if !passes(&b) {
                    continue;
                }
                let l = loss(&b);
                if best.as_ref().is_none_or(|(x, _)| l < *x) {
                    // The build at the normal limits; if that were to fail, the tight one stands.
                    let normal = suggest(&t, core, m).filter(|n| passes(n));
                    best = Some((l, normal.unwrap_or(Build { rise_max: t.rise_max, max_fill: t.max_fill, material: m.clone(), ..b })));
                }
            }
            if let Some((_, build)) = best {
                return Some(Fit { build, tried: tried + 1, strands });
            }
        }
    }
    None
}

/// Made-up example materials (the library's starting rows; replace with the maker's published fits).
pub fn example_materials() -> Vec<Material> {
    // Roll-off to half permeability at 120 / 50 / 25 Oe; losses of a plausible alloy powder.
    let m = |name: &str, mu: f64, h_half_oe: f64| {
        let c = 1.8;
        Material {
            name: name.into(),
            maker: "example".into(),
            mu_i: mu,
            rolloff: Rolloff::from_vendor(0.01, 0.01 / h_half_oe.powf(c), c),
            loss: PowderLoss::from_vendor(80.0, 2.0, 1.4),
            bsat: 1.0,
            tol: 0.08,
            t_max: 200.0,
        }
    };
    vec![
        m("Alloy powder 26µ (made-up values)", 26.0, 120.0),
        m("Alloy powder 60µ (made-up values)", 60.0, 50.0),
        m("Alloy powder 125µ (made-up values)", 125.0, 25.0),
    ]
}

/// Made-up example toroids (dimensions over the coating).
pub fn example_cores() -> Vec<Toroid> {
    vec![
        Toroid::from_dimensions("Toroid 17 mm (made-up values)", "example", 17.3e-3, 9.6e-3, 6.4e-3),
        Toroid::from_dimensions("Toroid 27 mm (made-up values)", "example", 26.9e-3, 14.7e-3, 11.2e-3),
        Toroid::from_dimensions("Toroid 33 mm (made-up values)", "example", 33.8e-3, 19.5e-3, 11.4e-3),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::Topology;

    fn buck() -> ni::Spec {
        ni::Spec { topology: Topology::Buck, vin_min: 36.0, vin_max: 60.0, vout: 12.0, iout: 4.0, fsw: 300e3, vf: 0.5, ripple: 0.3, extra: None }
    }

    fn template() -> Build {
        Build {
            core: example_cores().remove(1),
            material: example_materials().remove(1),
            wire: Wire::new(1, 0.5e-3, 1),
            ambient: 40.0,
            rise_max: 40.0,
            min_mu: DEFAULT_MIN_MU,
            max_fill: DEFAULT_MAX_FILL,
        }
    }

    #[test]
    fn vendor_forms_round_trip() {
        let r = Rolloff::from_vendor(0.01, 3e-6, 2.1);
        let (a, b, c) = r.to_vendor();
        assert!((a - 0.01).abs() < 1e-15 && (b / 3e-6 - 1.0).abs() < 1e-12 && c == 2.1);
        // 100 % at no bias; at H the published percent.
        assert!((r.fraction(0.0) - 1.0).abs() < 1e-12);
        let h_oe = 40.0;
        assert!((r.fraction(h_oe * OE) * 100.0 - 1.0 / (0.01 + 3e-6 * h_oe.powf(2.1))).abs() < 1e-9);
        let l = PowderLoss::from_vendor(80.0, 2.0, 1.4);
        // 0.1 T at 100 kHz: 80·0.01·100^1.4 mW/cm³ = 1000× that in W/m³.
        assert!((l.pv(0.1, 100e3) / (80.0 * 0.01 * 100f64.powf(1.4) * 1e3) - 1.0).abs() < 1e-12);
        let (a, b, c) = l.to_vendor();
        assert!((a / 80.0 - 1.0).abs() < 1e-12 && b == 2.0 && c == 1.4);
    }

    #[test]
    fn flat_material_is_the_plain_stage() {
        let mut b = template();
        b.material.rolloff = Rolloff { a: 1.0, b: 0.0, c: 1.0 };
        b.wire.turns = 30;
        let s = buck();
        let (p, l) = operate(&s, &b, 1.0, 60.0, 1.0);
        let al = b.core.al(&b.material);
        assert!((l / (al * 900.0) - 1.0).abs() < 1e-9);
        assert!((b.flux(2.0) - 2.0 * l).abs() < 1e-12 * l);
        assert!((p.inductor.max / ni::operate(&s, l, 60.0, 1.0).inductor.max - 1.0).abs() < 1e-12);
    }

    #[test]
    fn winding_geometry() {
        let core = example_cores().remove(1);
        let w = Wire::new(10, 1.0e-3, 1);
        let wd = winding(&core, &w);
        // Ten 1 mm turns fit in one inner layer; each turn is a bit longer than the section's perimeter.
        assert_eq!(wd.layers, Some(1));
        let perim = 2.0 * ((core.od - core.id) / 2.0 + core.ht);
        assert!(wd.length > 10.0 * perim && wd.length < 10.0 * perim * 1.3, "{}", wd.length);
        assert!((wd.fill - 10.0 * w.outer().powi(2) / core.id.powi(2)).abs() < 1e-12);
        assert!(wd.od > core.od && wd.hole < core.id && wd.area > 0.0);
        // Too many turns for the hole.
        assert_eq!(winding(&core, &Wire::new(400, 1.5e-3, 1)).layers, None);
    }

    #[test]
    fn suggestion_meets_the_target() {
        let s = buck();
        let l = ni::suggest_l(&s);
        let t = template();
        let b = suggest(&s, &t, &t.core, &t.material, l).unwrap();
        let n = b.wire.turns;
        assert!(full_load_l(&s, &b, n) >= l && full_load_l(&s, &b, n - 1) < l, "{n}");
        // The bias lowers the inductance: more turns than without it.
        assert!((n as f64) > (l / b.core.al(&b.material)).sqrt());
        let e = evaluate(&s, &b, 60.0, 1.0);
        assert!(e.mu_pk < 1.0 && e.l < e.l0 && e.converged && e.p_core > 0.0 && e.p_cu > 0.0);
        assert!(e.winding.fill <= b.max_fill + 1e-12);
        // The wire is the window's or the current density's, whichever is thinner.
        let d_j = (4.0 * e.point.inductor.rms / (PI * MIN_CURRENT_DENSITY)).sqrt();
        assert!(b.wire.d <= suggest_wire(&b.core, &b.wire, b.max_fill).unwrap() + 1e-12 && b.wire.d <= d_j * 1.05 + 1e-5);
        // Ranking: the list puts problem-free builds first.
        let c = candidates(&s, &t, &example_cores(), &example_materials(), l);
        assert!(!c.is_empty());
        let first_bad = c.iter().position(|x| !x.problems.is_empty()).unwrap_or(c.len());
        assert!(c[first_bad..].iter().all(|x| !x.problems.is_empty()));
        // A tiny fill limit is flagged.
        let mut over = b.clone();
        over.max_fill = 0.01;
        assert!(check(&s, &over, l).iter().any(|p| matches!(p, Problem::Overfull { .. })));
    }

    #[test]
    fn smallest_toroid_is_the_first_that_passes() {
        let (cores, mats) = (example_cores(), example_materials());
        let t = template();
        let mut by_ve: Vec<&Toroid> = cores.iter().collect();
        by_ve.sort_by(|a, b| a.ve.total_cmp(&b.ve));
        // 4 A: the smallest toroid does it; 8 A: it does not, so the next one is taken.
        for (iout, want_tried) in [(4.0, 1), (8.0, 2)] {
            let s = ni::Spec { iout, ..buck() };
            let l = ni::suggest_l(&s);
            let f = smallest(&s, &s, &t, &cores, &mats, l, 0.0, 1).expect("an example toroid passes");
            assert_eq!(f.tried, want_tried, "iout {iout}");
            assert_eq!(f.build.core.name, by_ve[f.tried - 1].name);
            assert!(check(&s, &f.build, l).is_empty());
            // Every smaller toroid has no clean build in any material.
            for c in &by_ve[..f.tried - 1] {
                assert!(candidates(&s, &t, std::slice::from_ref(c), &mats, l).iter().all(|x| !x.problems.is_empty()), "{} passes", c.name);
            }
            // The list's best clean row is never smaller.
            let list = candidates(&s, &t, &cores, &mats, l);
            assert!(list[0].problems.is_empty() && list[0].build.core.ve >= f.build.core.ve - 1e-18);
        }
        // An impossible inductance finds nothing.
        let s = buck();
        assert!(smallest(&s, &s, &t, &cores, &mats, ni::suggest_l(&s) * 1e4, 0.0, 1).is_none());
    }

    #[test]
    fn margin_picks_a_larger_toroid_that_still_passes_normally() {
        let (cores, mats) = (example_cores(), example_materials());
        let (s, t) = (buck(), template());
        let l = ni::suggest_l(&s);
        let none = smallest(&s, &s, &t, &cores, &mats, l, 0.0, 1).unwrap();
        let some = smallest(&s, &s, &t, &cores, &mats, l, 0.6, 1).unwrap();
        assert!(some.build.core.ve > none.build.core.ve, "{} vs {}", some.build.core.name, none.build.core.name);
        // It passes at the normal limits, and keeps the margin's headroom on the rise.
        assert!(check(&s, &some.build, l).is_empty());
        let w = evaluate(&s, &some.build, s.vin_min, 1.0);
        assert!(w.t - some.build.ambient <= some.build.rise_max, "rise {}", w.t - some.build.ambient);
    }

    #[test]
    fn strands_search_keeps_its_count_on_the_build() {
        let (s, t) = (buck(), template());
        let l = ni::suggest_l(&s);
        let (cores, mats) = (example_cores(), example_materials());
        let one = smallest(&s, &s, &t, &cores, &mats, l, 0.0, 1).unwrap();
        let many = smallest(&s, &s, &t, &cores, &mats, l, 0.0, 4).unwrap();
        assert!(many.build.core.ve <= one.build.core.ve + 1e-18);
        assert_eq!(many.build.wire.strands, many.strands);
    }

    #[test]
    fn toroid_fr_is_dowell() {
        // The PFC powder pick that showed FR 767 with the transformer fit: 196 turns of 1.47 mm on a 34 mm hole at
        // 100 kHz, 58.1 C. Reference values from an independent evaluation of the formula (Python, same inputs).
        let w = Wire::new(196, 1.47e-3, 1);
        let breadth = PI * (34e-3 - w.outer());
        let at = |layers| toroid_fr(&w, 196.0, layers, breadth, 100e3, 58.1);
        assert!((at(1) / 5.204366 - 1.0).abs() < 1e-5, "{}", at(1));
        assert!((at(2) / 15.659785 - 1.0).abs() < 1e-5, "{}", at(2));
        assert!((at(4) / 57.481463 - 1.0).abs() < 1e-5, "{}", at(4));
        // More layers always cost more, and without the jump the transformer fit had at the third layer.
        let v: Vec<f64> = (1..=8).map(at).collect();
        assert!(v.windows(2).all(|p| p[1] > p[0] && p[1] / p[0] < 4.0), "{v:?}");
        // Thin wire at low frequency: no proximity or skin effect.
        let thin = Wire::new(30, 0.5e-3, 1);
        assert!((toroid_fr(&thin, 30.0, 1, 0.1, 1e3, 25.0) - 1.0).abs() < 1e-4);
        // Thick wire at a high frequency stays finite (sinh / cosh would overflow).
        let thick = Wire::new(50, 3e-3, 1);
        assert!(toroid_fr(&thick, 50.0, 3, 0.1, 5e6, 100.0).is_finite());
    }

    #[test]
    fn litz_beats_solid_wire_of_the_same_copper_in_a_toroid() {
        // A bundle of 100 strands of 0.2 mm (copper 3.1 mm², the same as 2 mm solid) loses less to proximity.
        let solid = Wire::new(60, 2e-3, 1);
        let litz = Wire { insulation: crate::magnetics::Insulation::Litz, ..Wire::new(60, 0.2e-3, 100) };
        let (f, t, br) = (100e3, 80.0, 0.1);
        let (a, b) = (toroid_fr(&solid, 60.0, 3, br, f, t), toroid_fr(&litz, 60.0, 3, br, f, t));
        assert!(b < a && b >= 1.0, "solid {a}, litz {b}");
    }
}
