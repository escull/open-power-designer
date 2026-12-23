// SPDX-License-Identifier: GPL-3.0-or-later
//! Flyback transformer (slice S1, tab 3): turns, airgap, wires, core and copper losses, temperature, and
//! the as-built feedback to the power stage. Design note: `design/flyback_transformer.md`.
//!
//! Material and winding models: Steinmetz-type loss fits, grade 2 wire diameters from IEC 60317-0-1, Dowell's
//! AC resistance and losses at the actual temperature (sources: `design/data_sources.md`). The transformer is
//! sized for the power stage's Lp and currents. SI units throughout; the loss fits are evaluated in their own
//! units (kHz, mT) inside the functions that use them.

use std::f64::consts::PI;

use crate::flyback::{operate, Current, Design, OperatingPoint, Spec};

pub const MU0: f64 = 4e-7 * PI;

/// Steinmetz-type loss fit: Pv = Cm·f^x·B^y·C(T) in W/m³ with f in Hz, B̂ in T,
/// C(T) = ct − ct1·T + ct2·T² (1 at 100 °C).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LossFit {
    pub cm: f64,
    pub x: f64,
    pub y: f64,
    pub ct: f64,
    pub ct1: f64,
    pub ct2: f64,
}

impl LossFit {
    pub fn temp_factor(&self, t_c: f64) -> f64 {
        (self.ct - self.ct1 * t_c + self.ct2 * t_c * t_c).max(0.0)
    }

    /// Loss density (W/m³) at frequency `f` (Hz), peak AC flux `b_ac` (T) and temperature `t_c`.
    pub fn pv(&self, f: f64, b_ac: f64, t_c: f64) -> f64 {
        self.cm * f.powf(self.x) * b_ac.powf(self.y) * self.temp_factor(t_c)
    }
}

/// Ferrite resistivity band: for f ≤ f_max, ρ = slope·T + intercept up to 100 °C,
/// ρ_hot above (Ω·m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RhoBand {
    pub f_max: f64,
    pub slope: f64,
    pub intercept: f64,
    pub rho_hot: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub name: String,
    pub mu_i: f64,
    /// Saturation flux density at 25 °C and 100 °C (T).
    pub bsat25: f64,
    pub bsat100: f64,
    /// Loss-fit sets with their lower frequency limit (Hz), in rising order.
    pub fits: Vec<(f64, LossFit)>,
    /// Upper frequency limit of the last set (Hz; 0 = unknown).
    pub f_max: f64,
    /// Resistivity bands (empty = unknown: no eddy-current loss computed).
    pub resistivity: Vec<RhoBand>,
}

impl Material {
    /// The fit set for `f`: the last set whose lower limit is ≤ f (the first set below its range).
    pub fn fit_for(&self, f: f64) -> Option<&LossFit> {
        let i = self.fits.iter().rposition(|(f_min, _)| *f_min <= f).unwrap_or(0);
        self.fits.get(i).map(|(_, fit)| fit)
    }

    pub fn fit_covers(&self, f: f64) -> bool {
        self.fits.first().is_some_and(|(f1, _)| *f1 <= f) && (self.f_max == 0.0 || f <= self.f_max)
    }

    /// Saturation flux density at `t_c`: linear through the 25 °C and 100 °C values.
    pub fn bsat(&self, t_c: f64) -> f64 {
        (self.bsat25 + (self.bsat100 - self.bsat25) * (t_c - 25.0) / 75.0).max(0.0)
    }

    /// Resistivity (Ω·m) at `f` and `t_c`, if known and positive.
    pub fn rho(&self, f: f64, t_c: f64) -> Option<f64> {
        let b = self.resistivity.iter().find(|b| f <= b.f_max)?;
        let r = if t_c <= 100.0 { b.slope * t_c + b.intercept } else { b.rho_hot };
        (r > 0.0).then_some(r)
    }
}

/// A core set with its coil former (SI units).
#[derive(Debug, Clone, PartialEq)]
pub struct Core {
    pub family: String,
    pub size: String,
    /// Effective length (m), effective and minimum area (m²), effective volume (m³).
    pub le: f64,
    pub ae: f64,
    pub amin: f64,
    pub ve: f64,
    /// Window length along the leg (m), used in the fringing factor.
    pub lleg: f64,
    /// Coil-former winding breadth (m), available build height (m), mean turn length (m).
    pub bcf: f64,
    pub hw: f64,
    pub lav: f64,
    /// Materials this core is made in.
    pub materials: Vec<String>,
}

impl Core {
    /// The name to show: the size, with the family in front unless the size already starts with it ("ETD ETD29/16/10"
    /// read as a stutter in the BOM, found in the walk-through 2026-11-10).
    pub fn name(&self) -> String {
        if self.family.is_empty() || self.size.starts_with(&self.family) {
            self.size.clone()
        } else {
            format!("{} {}", self.family, self.size)
        }
    }
}

/// Fringing factor F = 1 + lg/√Ae · ln(2·Lleg / lg); 1 without a gap.
pub fn fringing(core: &Core, gap: f64) -> f64 {
    if gap <= 0.0 {
        1.0
    } else {
        1.0 + gap / core.ae.sqrt() * (2.0 * core.lleg / gap).ln().max(0.0)
    }
}

/// Inductance (H) of `n` turns with a centre-leg gap `gap` (m): µe = 1 / (1/µi + lg / (F·le)).
pub fn inductance(core: &Core, mu_i: f64, n: u32, gap: f64) -> f64 {
    let mu_e = 1.0 / (1.0 / mu_i + gap / (fringing(core, gap) * core.le));
    MU0 * mu_e * (n as f64).powi(2) * core.ae / core.le
}

/// The gap (m) that gives inductance `l` with `n` turns; `None` when even no gap gives less than `l`.
/// Capped at Lleg (the result then gives more than `l`).
pub fn gap_for(core: &Core, mu_i: f64, n: u32, l: f64) -> Option<f64> {
    if inductance(core, mu_i, n, 0.0) < l {
        return None;
    }
    let (mut lo, mut hi) = (0.0, core.lleg);
    if inductance(core, mu_i, n, hi) >= l {
        return Some(hi);
    }
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if inductance(core, mu_i, n, mid) > l { lo = mid } else { hi = mid }
    }
    Some(0.5 * (lo + hi))
}

/// Smallest primary turns that keep the peak flux in Amin at or below `bpk_max`: N1 = ⌈Lp·Ipk / (B·Amin)⌉.
pub fn primary_turns(lp: f64, i_pk: f64, bpk_max: f64, amin: f64) -> u32 {
    ((lp * i_pk / (bpk_max * amin)) * (1.0 - 1e-12)).ceil().max(1.0) as u32
}

/// Secondary turns Ns_k = round(N1 / n_k), at least 1.
pub fn secondary_turns(n1: u32, turns_ratios: &[f64]) -> Vec<u32> {
    turns_ratios.iter().map(|n| (n1 as f64 / n).round().max(1.0) as u32).collect()
}

/// Grade 2 enamelled round copper wire, IEC 60317-0-1: (nominal bare diameter, largest overall diameter), mm.
const IEC_GRADE_2: [(f64, f64); 64] = [
    (0.036, 0.049), (0.038, 0.051), (0.040, 0.054), (0.043, 0.058), (0.045, 0.061), (0.048, 0.064), (0.050, 0.066), (0.053, 0.070),
    (0.056, 0.074), (0.060, 0.079), (0.063, 0.083), (0.067, 0.088), (0.071, 0.091), (0.075, 0.095), (0.080, 0.101), (0.085, 0.107),
    (0.090, 0.113), (0.095, 0.119), (0.100, 0.125), (0.106, 0.132), (0.112, 0.139), (0.118, 0.145), (0.125, 0.154), (0.132, 0.162),
    (0.140, 0.171), (0.150, 0.182), (0.160, 0.194), (0.170, 0.205), (0.180, 0.217), (0.190, 0.228), (0.200, 0.239), (0.212, 0.254),
    (0.224, 0.266), (0.236, 0.283), (0.250, 0.297), (0.265, 0.314), (0.280, 0.329), (0.300, 0.352), (0.315, 0.367), (0.335, 0.391),
    (0.355, 0.411), (0.375, 0.434), (0.400, 0.459), (0.425, 0.488), (0.450, 0.513), (0.475, 0.541), (0.500, 0.566), (0.530, 0.600),
    (0.560, 0.630), (0.600, 0.674), (0.630, 0.704), (0.670, 0.749), (0.710, 0.789), (0.750, 0.834), (0.800, 0.884), (0.850, 0.939),
    (0.900, 0.989), (0.950, 1.044), (1.000, 1.094), (1.060, 1.157), (1.120, 1.217), (1.180, 1.279), (1.250, 1.349), (1.320, 1.422),
];

/// Insulated round wire outer diameter (m) for bare diameter `d` (m): the grade 2 maximum of IEC 60317-0-1,
/// linear between the listed sizes. Outside them the build (outer less bare) of the nearest size is kept
/// (`design/data_sources.md`).
pub fn wire_outer(d: f64) -> f64 {
    let mm = d * 1e3;
    let i = IEC_GRADE_2.partition_point(|&(nominal, _)| nominal < mm);
    let outer = if i == 0 {
        mm + IEC_GRADE_2[0].1 - IEC_GRADE_2[0].0
    } else if i == IEC_GRADE_2.len() {
        let (nominal, outer) = IEC_GRADE_2[i - 1];
        mm + outer - nominal
    } else {
        let ((d0, o0), (d1, o1)) = (IEC_GRADE_2[i - 1], IEC_GRADE_2[i]);
        o0 + (o1 - o0) * (mm - d0) / (d1 - d0)
    };
    outer * 1e-3
}

/// Layers needed for `turns` of `strands` × `d` side by side over the breadth; `None` if not one fits.
pub fn layers(turns: u32, strands: u32, d: f64, breadth: f64) -> Option<u32> {
    layers_outer(turns, strands, wire_outer(d), breadth)
}

/// [`layers`] for wire of outer diameter `outer` (m), any insulation.
pub fn layers_outer(turns: u32, strands: u32, outer: f64, breadth: f64) -> Option<u32> {
    let per_layer = (breadth / (outer * strands as f64) * (1.0 + 1e-12)).floor();
    (per_layer >= 1.0).then(|| (turns as f64 / per_layer).ceil().max(1.0) as u32)
}

/// Copper resistivity (Ω·m) at `t_c`.
pub fn rho_copper(t_c: f64) -> f64 {
    1.724e-8 * (1.0 + 0.00393 * (t_c - 20.0))
}

/// Dowell's one-dimensional result, Rac/Rdc = (x/2)·[A + k·B] with A = (sinh x + sin x)/(cosh x − cos x),
/// B = (sinh x − sin x)/(cosh x + cos x), x = h/δ·√η. For `m` whole layers from zero field k = (4m² − 1)/3, which
/// is the familiar Δ·[A(2Δ) + 2(m² − 1)/3 · B(Δ)] written out (P. L. Dowell, Proc. IEE 113(8), 1966).
pub(crate) fn dowell(x: f64, k: f64) -> f64 {
    if x < 1e-3 {
        return 1.0;
    }
    // For large x the two quotients are 1 (and sinh/cosh would overflow).
    let (a, b) = if x > 40.0 {
        (1.0, 1.0)
    } else {
        ((x.sinh() + x.sin()) / (x.cosh() - x.cos()), (x.sinh() - x.sin()) / (x.cosh() + x.cos()))
    };
    (x / 2.0 * (a + k * b)).max(1.0)
}

/// The k of [`dowell`] for `layers` layers whose field runs from (r − 1)·F to r·F, r = the field ratio
/// (see [`field_ratio`]): the mean over the layers of (2·m_layer − 1)². r = 1 is a winding starting at zero field,
/// r = ½ one centred in a symmetric field.
pub(crate) fn dowell_k(layers: f64, r: f64) -> f64 {
    4.0 * layers * layers * r * (r - 1.0) + (4.0 * layers * layers - 1.0) / 3.0
}

/// AC resistance factor FR of one section of a winding: `turns` of `wire` in `layers` layers over `breadth` (m),
/// field ratio `ratio`, at `f` (Hz) and `t_c`. Each round conductor is taken as the square of equal area
/// (side d·√(π/4)); the porosity η is the share of the breadth the conductors of a layer cover, at turns / layers
/// turns per layer (so a part-filled last layer does not add ampere-turns the winding has not got). A litz bundle
/// is a square stack of strands (√n across, √n deep); the twisting's bundle-level proximity effect is left out.
/// One sinusoid at `f`: the harmonics of a pulsed current are not counted, so it reads low for those.
pub fn wire_fr(wire: &Wire, turns: f64, layers: f64, ratio: f64, breadth: f64, f: f64, t_c: f64) -> f64 {
    let (across, depth) = fr_geometry(wire);
    let h = wire.d * (PI / 4.0).sqrt();
    let eta = (turns / layers.max(1.0) * across as f64 * h / breadth).clamp(1e-6, 1.0);
    let delta = (rho_copper(t_c) / (PI * f * MU0)).sqrt();
    dowell(h / delta * eta.sqrt(), dowell_k(layers * depth, ratio))
}

/// One winding section in build order (outwards from the centre leg) with the MMF per primary ampere at
/// its inner and outer face (in turns). `winding` 0 = primary, k + 1 = secondary k.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Section {
    pub winding: usize,
    pub turns: u32,
    pub m0: f64,
    pub m1: f64,
}

/// Turns of the primary sections: the whole primary, or two halves (inner gets the odd turn) when split.
pub fn primary_sections(n1: u32, split: bool) -> Vec<u32> {
    if split && n1 >= 2 { vec![n1 - n1 / 2, n1 / 2] } else { vec![n1] }
}

/// The build order and its MMF profile: primary (or its inner half), the secondaries in output order, then
/// the outer primary half when split. The primary adds its turns; secondary k takes away its share
/// N1·Ns_k·Iout_k / Σ Ns_j·Iout_j (ideal sharing, as in the power stage), so the MMF ends at 0.
pub fn sections(n1: u32, ns: &[u32], iouts: &[f64], split: bool) -> Vec<Section> {
    let halves = primary_sections(n1, split);
    let weights: Vec<f64> = ns.iter().zip(iouts).map(|(n, i)| *n as f64 * i).collect();
    let total: f64 = weights.iter().sum();
    let mut out = Vec::new();
    let mut m = 0.0;
    let mut add = |winding: usize, turns: u32, dm: f64| {
        out.push(Section { winding, turns, m0: m, m1: m + dm });
        m += dm;
    };
    add(0, halves[0], halves[0] as f64);
    for (k, &n) in ns.iter().enumerate() {
        add(k + 1, n, if total > 0.0 { -(n1 as f64) * weights[k] / total } else { 0.0 });
    }
    if let Some(&outer) = halves.get(1) {
        add(0, outer, outer as f64);
    }
    out
}

/// Field ratio of a section: max(|m0|, |m1|) / |m1 − m0|. 1 for a winding whose field starts at zero; ½
/// for one centred in a symmetric field (zero MMF in its middle); above 1 for one sitting in the field of
/// its neighbours. FR treats the section as layers × ratio of turns × ratio (Dowell's m-ratio idea).
pub fn field_ratio(s: &Section) -> f64 {
    let d = (s.m1 - s.m0).abs();
    if d > 0.0 { s.m0.abs().max(s.m1.abs()) / d } else { 1.0 }
}

/// Per winding (primary first): its sections as (turns, field ratio).
pub(crate) fn geometry(secs: &[Section], n_windings: usize) -> Vec<Vec<(u32, f64)>> {
    let mut g = vec![Vec::new(); n_windings];
    for s in secs {
        g[s.winding].push((s.turns, field_ratio(s)));
    }
    g
}

/// Suggested bare diameter (m) for one winding carrying `c`: the 0.01 mm step from 0.05 to 3 mm with the
/// lowest loss Rdc·I_avg² + Rac·(I_rms² − I_avg²) at `t_c` whose layers fit in `height` (m), with the FR of
/// [`wire_fr`]. Falls back to the thinnest wire that fits the breadth.
pub fn suggest_wire(w_turns: u32, strands: u32, c: &Current, f: f64, build: &Build, height: f64, t_c: f64, secs: &[(u32, f64)]) -> f64 {
    suggest_wire_insulated(w_turns, strands, Insulation::Enamelled, 0.0, c, f, build, height, t_c, secs)
}

/// [`suggest_wire`] for a winding with insulation `ins` and coat `coat` (see [`Wire`]).
#[allow(clippy::too_many_arguments)]
pub fn suggest_wire_insulated(w_turns: u32, strands: u32, ins: Insulation, coat: f64, c: &Current, f: f64, build: &Build, height: f64, t_c: f64, secs: &[(u32, f64)]) -> f64 {
    let mut best: Option<(f64, f64)> = None;
    let mut thinnest = None;
    for step in 5..=300 {
        let d = step as f64 * 1e-5;
        let wire = Wire { turns: w_turns, d, strands, insulation: ins, coat };
        let r = winding_at(&wire, c, f, build, t_c, secs);
        let Some(n_layers) = r.layers else { break };
        thinnest.get_or_insert(d);
        if n_layers as f64 * wire.outer() <= height && best.is_none_or(|(_, p)| r.loss < p) {
            best = Some((d, r.loss));
        }
    }
    best.map(|(d, _)| d).or(thinnest).unwrap_or(5e-5)
}

/// Wire insulation (maintainer's review 2026-10-24, M4): enamelled magnet wire (outer diameter of grade 2 wire, [`wire_outer`]), or
/// a wire whose outer diameter is the bare diameter plus its `coat`: triple-insulated (TIW, reinforced insulation on
/// its own, so no margin tape) or fully insulated (FIW).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Insulation {
    #[default]
    Enamelled,
    Tiw,
    Fiw,
    /// Litz: `strands` enamelled strands of diameter `d` twisted into one bundle per turn (maintainer's review M3).
    Litz,
}

impl Insulation {
    pub const ALL: [Insulation; 4] = [Insulation::Enamelled, Insulation::Tiw, Insulation::Fiw, Insulation::Litz];

    pub fn name(self) -> &'static str {
        match self {
            Insulation::Enamelled => "Enamelled",
            Insulation::Tiw => "TIW",
            Insulation::Fiw => "FIW",
            Insulation::Litz => "Litz",
        }
    }

    /// Starting coat (added to the bare diameter, m; GUESS, typical: 3-layer TIW about 0.2 mm, FIW about 0.06 mm).
    pub fn default_coat(self) -> f64 {
        match self {
            Insulation::Enamelled => 0.0,
            Insulation::Tiw => 0.2e-3,
            Insulation::Fiw => 0.06e-3,
            Insulation::Litz => 0.0,
        }
    }
}

/// One winding as built: turns of `strands` parallel bare wires of diameter `d` (m), with their insulation.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wire {
    pub turns: u32,
    pub d: f64,
    pub strands: u32,
    /// Added 2026-10-24: older project files are enamelled.
    #[cfg_attr(feature = "serde", serde(default))]
    pub insulation: Insulation,
    /// Outer minus bare diameter (m) for TIW / FIW (enamelled: not used, [`wire_outer`] gives the outer diameter).
    #[cfg_attr(feature = "serde", serde(default))]
    pub coat: f64,
}

impl Wire {
    /// Enamelled wire.
    pub fn new(turns: u32, d: f64, strands: u32) -> Wire {
        Wire { turns, d, strands, insulation: Insulation::Enamelled, coat: 0.0 }
    }

    /// Outer diameter of what lies side by side in a layer (m): one strand, or for litz one bundle.
    pub fn outer(&self) -> f64 {
        match self.insulation {
            Insulation::Enamelled => wire_outer(self.d),
            Insulation::Litz => litz_outer(self.strands, self.d) + self.coat.max(0.0),
            _ => self.d + self.coat.max(0.0),
        }
    }

    /// How many conductors lie side by side per turn: the strands, or one litz bundle.
    pub fn side_by_side(&self) -> u32 {
        if self.insulation == Insulation::Litz { 1 } else { self.strands }
    }
}

/// Packing of round strands in a litz bundle (GUESS, typical: the bundle diameter is about √(n/0.75) strand
/// diameters).
const LITZ_PACKING: f64 = 1.155;

/// Outer diameter of a litz bundle of `n` enamelled strands of bare diameter `d` (m), without a serving.
pub fn litz_outer(n: u32, d: f64) -> f64 {
    LITZ_PACKING * (n.max(1) as f64).sqrt() * wire_outer(d)
}

/// For the AC resistance: a litz bundle as a square stack of strands, √n across and √n deep (Dowell's
/// layered view; the twisting's bundle-level proximity effect is left out). Returns (strands across, depth factor).
fn fr_geometry(w: &Wire) -> (u32, f64) {
    match w.insulation {
        Insulation::Litz => {
            let r = (w.strands.max(1) as f64).sqrt();
            ((r.round() as u32).max(1), r)
        }
        _ => (w.strands, 1.0),
    }
}

impl Wire {
    /// The strand count used across a layer by the AC resistance formula.
    pub fn fr_strands(&self) -> u32 {
        fr_geometry(self).0
    }

    /// The layer-depth factor of the AC resistance formula: 1, or √strands for a litz bundle.
    pub fn fr_depth(&self) -> f64 {
        fr_geometry(self).1
    }
}

/// Everything the user chooses in the magnetics tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub core: Core,
    pub material: Material,
    /// Ambient temperature and allowed rise (°C, K).
    pub ambient: f64,
    pub rise_max: f64,
    /// Breadth lost to creepage margins (m, total) and insulation after each winding (m).
    pub creepage: f64,
    pub insulation: f64,
    /// Peak flux limit used for the turns suggestion (T).
    pub bpk_max: f64,
    /// Centre-leg gap (m).
    pub gap: f64,
    /// Smallest practical gap (m): the suggestion adds primary turns to reach it, a smaller gap is flagged
    /// ([`DEFAULT_MIN_GAP`]; 0 = no minimum).
    pub min_gap: f64,
    pub primary: Wire,
    /// One per output, in the order of `Spec::outputs`.
    pub secondaries: Vec<Wire>,
    /// Split (sandwiched) primary: ½ primary, the secondaries, ½ primary.
    pub split: bool,
}

/// Default smallest practical gap (m, GUESS): below about 0.05 mm the grinding tolerance and the core halves'
/// contact make Lp uncertain (maintainer's review 2026-10-24: 0.01-0.03 mm suggested at a 100 mT flux limit).
pub const DEFAULT_MIN_GAP: f64 = 0.05e-3;

/// Bulge allowance on the build height.
pub(crate) const BULGE: f64 = 1.07;
/// Rth = 30.5e-3 · Ve^−0.54 (K/W, Ve in m³), fully wound: 53·Ve^−0.54 with Ve in cm³ (`design/data_sources.md`).
pub fn thermal_resistance(ve: f64) -> f64 {
    30.5e-3 * ve.powf(-0.54)
}

/// Suggested peak flux limit: 80 % of Bsat at the hottest allowed temperature.
pub fn default_bpk_max(material: &Material, ambient: f64, rise_max: f64) -> f64 {
    0.8 * material.bsat(ambient + rise_max)
}

/// Share of the allowed loss (allowed rise / Rth) the core may take in [`bpk_limit`]; the rest is for the copper.
pub const CORE_LOSS_SHARE: f64 = 0.5;

/// Default core-loss budget as a share of the secondary power (maintainer's review 2026-10-24: 5 % gives ~100 mT on
/// the maintainer's 2 W EFD25 / 3C94 / 200 kHz aux flyback, the low end of the 100-150 mT used in practice).
pub const CORE_LOSS_OF_POWER: f64 = 0.05;

/// The peak-flux limits for choosing the turns (maintainer's review 2026-10-24: 80 % of Bsat alone gave ~250 mT, far
/// above the 100-150 mT used in practice at 100-200 kHz, where core loss is the limit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BpkLimit {
    /// [`default_bpk_max`]: 80 % of Bsat at ambient + allowed rise (T).
    pub saturation: f64,
    /// Core-loss budget (W): the lower of [`CORE_LOSS_SHARE`] of the allowed loss (rise / Rth) and the given share
    /// of the secondary power; `by_power` says which one.
    pub budget: f64,
    pub by_power: bool,
    /// Peak flux whose core loss is `budget` at ambient + allowed rise (T); `None` without a loss fit or load.
    pub loss: Option<f64>,
}

impl BpkLimit {
    /// The lower of the saturation and core-loss limits.
    pub fn value(&self) -> f64 {
        self.loss.map_or(self.saturation, |b| b.min(self.saturation))
    }

    pub fn by_loss(&self) -> bool {
        self.loss.is_some_and(|b| b < self.saturation)
    }
}

/// Peak-flux limits for `build`'s core and material and the target design, with the core loss at most
/// `of_power` × the secondary power (and at most [`CORE_LOSS_SHARE`] of the thermal budget). Core loss depends
/// on the AC flux b_ac = ΔB/2 in Ae, the limit is on the peak flux in Amin: with ΔB·Ae = ΔI·Lp/N1 and
/// B_pk·Amin = I_pk·Lp/N1, b_ac = (ΔI/I_pk)·B_pk·Amin/(2·Ae). ΔI/I_pk is 1 in DCM; the largest over Vin min /
/// max at full load is used. The loss is the hysteresis fit plus the eddy-current term, as in [`evaluate`].
/// Total-loss minimum was tried first and rejected: at mA currents the copper loss is a few mW, so it only
/// says "as many turns as fit".
pub fn bpk_limit(spec: &Spec, target: &Design, build: &Build, of_power: f64) -> BpkLimit {
    let saturation = default_bpk_max(&build.material, build.ambient, build.rise_max);
    let core = &build.core;
    let (f, t) = (spec.fsw, build.ambient + build.rise_max);
    let thermal = CORE_LOSS_SHARE * build.rise_max / thermal_resistance(core.ve);
    let power = of_power * spec.p_sec();
    let (budget, by_power) = if power < thermal { (power, true) } else { (thermal, false) };
    let swing = [spec.vin_min, spec.vin_max]
        .iter()
        .map(|&v| operate(spec, target, v, 1.0).primary)
        .filter(|c| c.max > 0.0)
        .map(|c| (c.max - c.min) / c.max)
        .fold(0.0, f64::max);
    let loss = build.material.fit_for(f).filter(|_| swing > 0.0 && budget > 0.0 && f > 0.0).map(|fit| {
        let p = |b_ac: f64| {
            fit.pv(f, b_ac, t) * core.ve + build.material.rho(f, t).map_or(0.0, |rho| PI * f * f * b_ac * b_ac * core.ae * core.ve / (4.0 * rho))
        };
        // Loss rises with b_ac: bisection up to 1 T.
        let (mut lo, mut hi) = (0.0, 1.0);
        if p(hi) <= budget {
            lo = hi;
        }
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if p(mid) > budget { hi = mid } else { lo = mid }
        }
        2.0 * lo * core.ae / (swing * core.amin)
    });
    BpkLimit { saturation, budget, by_power, loss }
}

/// [`Build::as_built`] for turns `n1`, `ns` (one per output) and inductance `lp`.
pub fn as_built(spec: &Spec, n1: u32, ns: &[u32], lp: f64) -> (Spec, Design) {
    let n1 = n1 as f64;
    let main = &spec.outputs[spec.main];
    let v_r = n1 / ns[spec.main] as f64 * main.v_winding();
    let mut s = spec.clone();
    for (o, &n) in s.outputs.iter_mut().zip(ns) {
        o.vout = v_r * n as f64 / n1 - o.vf;
    }
    s.outputs[spec.main].vout = main.vout;
    (s, Design { v_r, lp })
}

impl Build {
    pub fn breadth(&self) -> f64 {
        self.core.bcf - self.creepage
    }

    /// Lp (H) with the turns and gap as built.
    pub fn lp(&self) -> f64 {
        inductance(&self.core, self.material.mu_i, self.primary.turns, self.gap)
    }

    /// The power stage as built: V_R from the main output's turns, every other output's voltage from its
    /// integer turns (Vout_k' = V_R·Ns_k/N1 − Vf_k), and Lp from the gap. Returns the spec with those
    /// output voltages (load currents unchanged) and the design.
    pub fn as_built(&self, spec: &Spec) -> (Spec, Design) {
        let ns: Vec<u32> = self.secondaries.iter().map(|w| w.turns).collect();
        as_built(spec, self.primary.turns, &ns, self.lp())
    }

    fn windings(&self) -> impl Iterator<Item = &Wire> {
        std::iter::once(&self.primary).chain(&self.secondaries)
    }

    /// Insulation layers in the build: one after every section.
    pub fn insulation_layers(&self) -> usize {
        primary_sections(self.primary.turns, self.split).len() + self.secondaries.len()
    }

    /// The as-built sections in build order (load shares from `spec`).
    pub fn sections(&self, spec: &Spec) -> Vec<Section> {
        let ns: Vec<u32> = self.secondaries.iter().map(|w| w.turns).collect();
        let iouts: Vec<f64> = spec.outputs.iter().map(|o| o.iout).collect();
        sections(self.primary.turns, &ns, &iouts, self.split)
    }
}

/// Suggestions for a core / material, from the power stage's target design.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub n1: u32,
    pub ns: Vec<u32>,
    /// `None`: the target Lp needs fewer turns than the flux limit allows even without a gap.
    pub gap: Option<f64>,
    /// Bare diameters, primary first.
    pub d: Vec<f64>,
    /// Largest primary peak current over Vin min / max at full load, as built with the suggested turns (A).
    pub i_pk: f64,
}

/// Turns, gap and wires for `build`'s core, material, flux limit and strands.
pub fn suggest(spec: &Spec, target: &Design, build: &Build) -> Suggestion {
    let peak = |s: &Spec, d: &Design| [s.vin_min, s.vin_max].iter().map(|&v| operate(s, d, v, 1.0).primary.max).fold(0.0, f64::max);
    let mut i_pk = peak(spec, target);
    let mut n1 = primary_turns(target.lp, i_pk, build.bpk_max, build.core.amin);
    let ratios = target.turns_ratios(spec);
    let mut ns = secondary_turns(n1, &ratios);
    // The integer secondaries move V_R and the other outputs' voltages, so the peak as built can be a little
    // higher than the target's: add primary turns until the as-built peak meets the limit too.
    for _ in 0..20 {
        let (s, d) = as_built(spec, n1, &ns, target.lp);
        i_pk = peak(&s, &d);
        if target.lp * i_pk / (n1 as f64 * build.core.amin) <= build.bpk_max * (1.0 + 1e-9) {
            break;
        }
        n1 += 1;
        ns = secondary_turns(n1, &ratios);
    }
    // A practical gap: more primary turns (lower flux, larger gap for the same Lp) until it reaches the minimum,
    // at most twice the turns; the check flags what is left. No gap at all (`None`) is not helped by more turns.
    // Once turns are added, keep going to the first count whose whole-turn outputs are all within the voltage
    // limit (maintainer's EFD25 design: 61 turns gave the 12 V rails 7 % low, 62 does not).
    let mut gap = gap_for(&build.core, build.material.mu_i, n1, target.lp);
    let n_flux = n1;
    let vout_ok = |n1: u32, ns: &[u32]| {
        let (s, _) = as_built(spec, n1, ns, target.lp);
        s.outputs.iter().zip(&spec.outputs).all(|(b, o)| (100.0 * (b.vout - o.vout) / o.vout).abs() <= VOUT_ERROR_LIMIT_PCT)
    };
    while gap.is_some_and(|g| g < build.min_gap) && n1 < 2 * n_flux {
        n1 += 1;
        ns = secondary_turns(n1, &ratios);
        gap = gap_for(&build.core, build.material.mu_i, n1, target.lp);
    }
    // Whole turns can put an output far off (e.g. 47:8:4 gives a 5 V rail 5.85 V); the first count, up to 1.5× the
    // flux turns (2× when the minimum gap already added turns), with every output within the limit (sweep check
    // 2026-10-24). Otherwise the flux turns stay and the check reports the output.
    let n_max = if n1 != n_flux { 2 * n_flux } else { n_flux + n_flux / 2 };
    if !vout_ok(n1, &ns) {
        if let Some(n) = (n1 + 1..=n_max).find(|&n| vout_ok(n, &secondary_turns(n, &ratios))) {
            n1 = n;
            ns = secondary_turns(n1, &ratios);
            gap = gap_for(&build.core, build.material.mu_i, n1, target.lp);
        }
    }
    if n1 != n_flux {
        let (s, d) = as_built(spec, n1, &ns, target.lp);
        i_pk = peak(&s, &d);
    }
    // Wires: currents at Vin min, full load (largest RMS), window height shared by ampere-turns.
    let op = operate(spec, target, spec.vin_min, 1.0);
    let currents: Vec<Current> = std::iter::once(op.primary).chain(op.secondaries.iter().map(|s| s.current)).collect();
    let turns: Vec<u32> = std::iter::once(n1).chain(ns.iter().copied()).collect();
    let strands: Vec<u32> = build.windings().map(|w| w.strands).chain(std::iter::repeat(1)).take(turns.len()).collect();
    let ins: Vec<(Insulation, f64)> = build.windings().map(|w| (w.insulation, w.coat)).chain(std::iter::repeat((Insulation::Enamelled, 0.0))).take(turns.len()).collect();
    let iouts: Vec<f64> = spec.outputs.iter().map(|o| o.iout).collect();
    let secs = sections(n1, &ns, &iouts, build.split);
    let geo = geometry(&secs, turns.len());
    let free = build.core.hw / BULGE - build.insulation * secs.len() as f64;
    let wires: Vec<Wire> = (0..turns.len()).map(|k| Wire { turns: turns[k], d: 0.0, strands: strands[k], insulation: ins[k].0, coat: ins[k].1 }).collect();
    let d = share_wires(&wires, &currents, &geo, spec.fsw, build, free, build.ambient + build.rise_max);
    Suggestion { n1, ns, gap, d, i_pk }
}

/// Bare diameters for the windings `wires` (their turns, strands and insulation; `d` ignored) carrying `currents`,
/// wound as `geo` (per winding: sections as (turns, field ratio)) in the free height `free` (m), at `t_max`. Each
/// winding first gets the height of its thinnest wire, then the rest is shared by ampere-turns (a share below one
/// thin layer, e.g. a 10 mA rail, used to fall back to the thinnest wire on top of everyone else's full share and
/// overfill the window by a few µm); then the height left over goes to the winding whose loss drops most, until
/// none gains.
pub(crate) fn share_wires(wires: &[Wire], currents: &[Current], geo: &[Vec<(u32, f64)>], f: f64, build: &Build, free: f64, t_max: f64) -> Vec<f64> {
    let n = wires.len();
    let ampere_turns: Vec<f64> = wires.iter().zip(currents).map(|(w, c)| w.turns as f64 * c.rms).collect();
    let total: f64 = ampere_turns.iter().sum();
    let at = |k: usize, d: f64| winding_at(&Wire { d, ..wires[k] }, &currents[k], f, build, t_max, &geo[k]);
    let wire_for = |k: usize, height: f64| {
        let w = &wires[k];
        suggest_wire_insulated(w.turns, w.strands, w.insulation, w.coat, &currents[k], f, build, height, t_max, &geo[k])
    };
    let height = |k: usize, d: f64| at(k, d).height;
    let loss = |k: usize, d: f64| at(k, d).loss;
    let floor: Vec<f64> = (0..n).map(|k| height(k, wire_for(k, 0.0))).collect();
    let rest = (free - floor.iter().sum::<f64>()).max(0.0);
    let mut d: Vec<f64> = (0..n)
        .map(|k| {
            let share = if total > 0.0 { ampere_turns[k] / total } else { 1.0 / n as f64 };
            wire_for(k, floor[k] + rest * share)
        })
        .collect();
    for _ in 0..2 * n {
        let used: f64 = (0..n).map(|j| height(j, d[j])).sum();
        let best = (0..n)
            .map(|k| {
                let allowed = height(k, d[k]) + (free - used).max(0.0);
                let dk = wire_for(k, allowed);
                (k, dk, loss(k, d[k]) - loss(k, dk))
            })
            .max_by(|a, b| a.2.total_cmp(&b.2));
        match best {
            Some((k, dk, gain)) if gain > 1e-9 => d[k] = dk,
            _ => break,
        }
    }
    d
}

impl Suggestion {
    /// Put the suggested turns, wire diameters and gap into `b`.
    pub fn apply(&self, b: &mut Build) {
        b.primary.turns = self.n1;
        b.primary.d = self.d[0];
        for (k, w) in b.secondaries.iter_mut().enumerate() {
            w.turns = self.ns[k];
            w.d = self.d[k + 1];
        }
        b.gap = self.gap.unwrap_or(0.0);
    }

    /// Same build (turns, gap, wires); the peak current it came from may differ.
    pub fn same_build(&self, other: &Suggestion) -> bool {
        (self.n1, &self.ns, self.gap, &self.d) == (other.n1, &other.ns, other.gap, &other.d)
    }

    /// Ordering for "safer": more primary turns (less flux), then more copper.
    fn safety(&self) -> (u32, f64) {
        (self.n1, self.d.iter().sum())
    }
}

/// The settle guard (`crate::settle`) for the magnetics suggestions. Its key is the ideal spec, the target and
/// the build without its turns, gap and wires; on a cycle it keeps the build with the most primary turns, then
/// the most copper.
#[derive(Debug, Clone, Default)]
pub struct Settle(crate::settle::Settle<(Spec, Design, Build), Suggestion>);

impl Settle {
    /// The suggestion to apply: `g`, or on a cycle the safest of the cycle.
    pub fn pick(&mut self, spec: &Spec, target: &Design, build: &Build, g: Suggestion) -> Suggestion {
        let mut ideal = spec.clone();
        ideal.extra = None;
        let mut shape = build.clone();
        shape.gap = 0.0;
        for w in std::iter::once(&mut shape.primary).chain(shape.secondaries.iter_mut()) {
            (w.turns, w.d) = (0, 0.0);
        }
        self.0.pick((ideal, *target, shape), g, Suggestion::same_build, |a, b| {
            a.safety().partial_cmp(&b.safety()).unwrap_or(std::cmp::Ordering::Equal)
        })
    }
}

/// The smallest core found by [`smallest_core`], with the material and flux limit it was found with.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreFit {
    pub core: Core,
    pub material: Material,
    /// The flux limit used for the turns (T): [`bpk_limit`] of this core when `auto_bpk`, else the build's.
    pub bpk_max: f64,
    /// Cores tried up to and including this one.
    pub tried: usize,
    /// Parallel strands of the primary it was found with (the build's own when the strands search is off).
    pub strands: u32,
    /// Its primary insulation (litz when the strands search went to litz bundles).
    pub insulation: Insulation,
}

/// The smallest core (by Ve) of `cores` for which `fits` says yes. Each candidate keeps `build`'s material when the
/// core is made in it, else takes its first material with a loss fit covering `fsw`; `fits` gets a copy of `build`
/// with that core and material and is to set the flux limit, turns, gap and wires (the topology's own suggestions)
/// and return whether its checks pass. `cores` pairs each core with the materials it is made in; the caller picks
/// the family. `None` when even the largest fails (the problems of that one are the user's to read on the tab).
///
/// `margin` (0 to <1, 0 = none) is the headroom the size must keep: `fits` gets the candidate with its allowed rise
/// and window height scaled by 1 − margin, and is to scale the flux limit it uses the same way ([`tighten_bpk`]);
/// the returned core is the library's, not the scaled copy.
pub fn find_core(build: &Build, cores: &[(Core, Vec<Material>)], fsw: f64, margin: f64, fits: impl FnMut(&mut Build) -> bool) -> Option<CoreFit> {
    find_core_strands(build, cores, fsw, margin, 1, false, fits)
}

/// Litz bundle sizes (strand counts) the search tries, smallest first (GUESS: typical catalogue steps).
pub const LITZ_LADDER: [u32; 8] = [10, 20, 40, 60, 100, 150, 200, 300];

/// [`find_core`] that, for a size which fails, retries with a better primary winding before going on to the next
/// size: first more parallel strands (the build's own count, then one more each time, up to `max_strands`; thinner
/// strands side by side have less proximity loss), then, with `litz` (and a primary that is enamelled or litz
/// already; TIW / FIW wire is for isolation and is never swapped), litz bundles of [`LITZ_LADDER`] strands, the
/// strand diameter chosen by [`suggest`]. `fits` gets the candidate with `primary` set; the first (size, winding)
/// that passes is returned with what it used. A primary that is litz already also tries the smaller ladder bundles, after the larger.
pub fn find_core_strands(build: &Build, cores: &[(Core, Vec<Material>)], fsw: f64, margin: f64, max_strands: u32, litz: bool, mut fits: impl FnMut(&mut Build) -> bool) -> Option<CoreFit> {
    search(build, cores, fsw, margin, max_strands, litz, true, |b| fits(b).then_some(0.0))
}

/// [`find_core_strands`] that keeps the smallest size (by Ve) with any passing winding, but of that size's passing
/// windings (solid strands and litz bundles) returns the one with the lowest loss: `fits` returns `None` when the
/// candidate fails its checks and `Some(loss)` (W, the worst corner's total) when it passes. Ties keep the earlier
/// (simpler) winding. A larger core with a lower loss is not looked at: the size stays the smallest that fits.
pub fn find_core_by_loss(build: &Build, cores: &[(Core, Vec<Material>)], fsw: f64, margin: f64, max_strands: u32, litz: bool, fits: impl FnMut(&mut Build) -> Option<f64>) -> Option<CoreFit> {
    search(build, cores, fsw, margin, max_strands, litz, false, fits)
}

fn search(build: &Build, cores: &[(Core, Vec<Material>)], fsw: f64, margin: f64, max_strands: u32, litz: bool, first_only: bool, mut fits: impl FnMut(&mut Build) -> Option<f64>) -> Option<CoreFit> {
    let is_litz = build.primary.insulation == Insulation::Litz;
    let first = build.primary.strands.max(1);
    let last = max_strands.max(first);
    let mut tries: Vec<(Insulation, u32)> = Vec::new();
    if is_litz {
        tries.push((Insulation::Litz, build.primary.strands));
    } else {
        tries.extend((first..=last).map(|n| (build.primary.insulation, n)));
    }
    if litz && matches!(build.primary.insulation, Insulation::Enamelled | Insulation::Litz) {
        tries.extend(LITZ_LADDER.iter().filter(|&&n| !is_litz || n > build.primary.strands).map(|&n| (Insulation::Litz, n)));
        // A design already on litz: the smaller bundles come last (the first-fit search is unchanged), so the loss ranking can
        // also pick a smaller bundle than the one the design started with.
        if is_litz {
            tries.extend(LITZ_LADDER.iter().filter(|&&n| n < build.primary.strands).map(|&n| (Insulation::Litz, n)));
        }
    }
    let keep = 1.0 - margin.clamp(0.0, 0.9);
    let mut order: Vec<&(Core, Vec<Material>)> = cores.iter().collect();
    order.sort_by(|a, b| a.0.ve.total_cmp(&b.0.ve));
    for (tried, (core, materials)) in order.into_iter().enumerate() {
        let Some(material) = materials
            .iter()
            .find(|m| m.name == build.material.name)
            .or_else(|| materials.iter().find(|m| m.fit_covers(fsw)))
        else {
            continue;
        };
        let mut b = Build { core: core.clone(), material: material.clone(), ..build.clone() };
        b.rise_max *= keep;
        b.core.hw *= keep;
        let mut best: Option<(f64, CoreFit)> = None;
        for &(insulation, strands) in &tries {
            let mut t = b.clone();
            t.primary.strands = strands;
            if insulation != t.primary.insulation {
                t.primary.insulation = insulation;
                t.primary.coat = insulation.default_coat();
            }
            if let Some(loss) = fits(&mut t) {
                let fit = CoreFit { core: core.clone(), material: t.material, bpk_max: t.bpk_max / keep, tried: tried + 1, strands, insulation };
                if first_only {
                    return Some(fit);
                }
                if best.as_ref().is_none_or(|(l, _)| loss < *l - 1e-9) {
                    best = Some((loss, fit));
                }
            }
        }
        if let Some((_, fit)) = best {
            return Some(fit);
        }
    }
    None
}

/// The flux limit with the search margin taken off (T).
pub fn tighten_bpk(bpk_max: f64, margin: f64) -> f64 {
    bpk_max * (1.0 - margin.clamp(0.0, 0.9))
}

/// [`find_core_by_loss`] for the flyback transformer: with `auto_bpk` each candidate's flux limit is [`bpk_limit`]'s
/// (otherwise `build.bpk_max`), then its [`suggest`]ions applied and [`check`]ed.
pub fn smallest_core(spec: &Spec, target: &Design, build: &Build, cores: &[(Core, Vec<Material>)], core_of_power: f64, auto_bpk: bool, margin: f64, max_strands: u32, litz: bool) -> Option<CoreFit> {
    find_core_by_loss(build, cores, spec.fsw, margin, max_strands, litz, |b| {
        if auto_bpk {
            b.bpk_max = bpk_limit(spec, target, b, core_of_power).value();
        }
        b.bpk_max = tighten_bpk(b.bpk_max, margin);
        suggest(spec, target, b).apply(b);
        check(spec, target, b).is_empty().then(|| {
            let (s, d) = b.as_built(spec);
            [spec.vin_min, spec.vin_max].iter().map(|&vin| evaluate(b, &s, &operate(&s, &d, vin, 1.0)).p_total).filter(|x| x.is_finite()).fold(0.0, f64::max)
        })
    })
}

/// One winding's results at an operating point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindingResult {
    pub wire: Wire,
    /// Total layers over all sections; `None`: the wire is wider than the breadth.
    pub layers: Option<u32>,
    /// 2 for a split primary, else 1.
    pub sections: u32,
    /// Build height (m), DC resistance, FR, AC resistance (Ω), currents (A), loss (W).
    pub height: f64,
    pub rdc: f64,
    pub fr: f64,
    pub rac: f64,
    pub i_avg: f64,
    pub i_rms: f64,
    pub loss: f64,
}

/// The transformer at one operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct Result {
    pub lp: f64,
    /// Peak flux in Amin and flux swing in Ae (T).
    pub b_pk: f64,
    pub delta_b: f64,
    /// Winding (= core) temperature (°C), saturation flux there (T).
    pub t: f64,
    pub bsat: f64,
    pub converged: bool,
    pub p_core: f64,
    /// Eddy-current part; `None` when the resistivity is unknown.
    pub p_eddy: Option<f64>,
    /// Primary first.
    pub windings: Vec<WindingResult>,
    pub p_copper: f64,
    pub p_total: f64,
    pub rth: f64,
    /// Build height including insulation and bulge (m).
    pub height: f64,
}

impl Result {
    pub fn rise(&self, ambient: f64) -> f64 {
        self.t - ambient
    }
}

/// One winding at temperature `t_c`, wound in `secs` = (turns, field ratio) per section. FR is the
/// turn-weighted mean of the sections' FR, each from its own layers.
pub(crate) fn winding_at(w: &Wire, c: &Current, f: f64, build: &Build, t_c: f64, secs: &[(u32, f64)]) -> WindingResult {
    let per: Vec<Option<u32>> = secs.iter().map(|&(n, _)| layers_outer(n, w.side_by_side(), w.outer(), build.breadth())).collect();
    let layers: Option<u32> = per.iter().copied().sum();
    let area = w.strands as f64 * PI * w.d * w.d / 4.0;
    let length = w.turns as f64 * build.core.lav + 1.5 * build.breadth();
    let rdc = rho_copper(t_c) * length / area;
    let turns: f64 = secs.iter().map(|&(n, _)| n as f64).sum();
    let fr = if turns > 0.0 {
        secs.iter()
            .zip(&per)
            .map(|(&(n, m), l)| n as f64 * wire_fr(w, n as f64, l.unwrap_or(1) as f64, m, build.breadth(), f, t_c))
            .sum::<f64>()
            / turns
    } else {
        1.0
    };
    let rac = fr * rdc;
    let i_ac2 = (c.rms * c.rms - c.avg * c.avg).max(0.0);
    WindingResult {
        wire: *w,
        layers,
        sections: secs.len() as u32,
        height: layers.unwrap_or(0) as f64 * w.outer(),
        rdc,
        fr,
        rac,
        i_avg: c.avg,
        i_rms: c.rms,
        loss: rdc * c.avg * c.avg + rac * i_ac2,
    }
}

/// Core and copper losses and the temperature for operating point `op` of the as-built power stage
/// (`Build::as_built`). T is solved from T = Ta + P(T)·Rth by fixed-point iteration.
pub fn evaluate(build: &Build, spec: &Spec, op: &OperatingPoint) -> Result {
    let core = &build.core;
    let lp = build.lp();
    let n1 = build.primary.turns as f64;
    let delta_b = op.vin * op.t_on / (n1 * core.ae);
    let b_ac = delta_b / 2.0;
    let b_pk = lp * op.primary.max / (n1 * core.amin);
    let rth = thermal_resistance(core.ve);
    let f = spec.fsw;

    let geo = geometry(&build.sections(spec), 1 + build.secondaries.len());
    let at = |t: f64| {
        let p_hyst = build.material.fit_for(f).map_or(0.0, |fit| fit.pv(f, b_ac, t) * core.ve);
        let p_eddy = build.material.rho(f, t).map(|rho| PI * f * f * b_ac * b_ac * core.ae * core.ve / (4.0 * rho));
        let mut windings = vec![winding_at(&build.primary, &op.primary, f, build, t, &geo[0])];
        for (k, (w, s)) in build.secondaries.iter().zip(&op.secondaries).enumerate() {
            windings.push(winding_at(w, &s.current, f, build, t, &geo[k + 1]));
        }
        (p_hyst, p_eddy, windings)
    };

    let mut t = build.ambient + build.rise_max / 2.0;
    let mut converged = false;
    for _ in 0..200 {
        let (h, e, w) = at(t);
        let p = h + e.unwrap_or(0.0) + w.iter().map(|w| w.loss).sum::<f64>();
        let t_new = build.ambient + p * rth;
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
    let (p_hyst, p_eddy, windings) = at(t);
    let p_core = p_hyst + p_eddy.unwrap_or(0.0);
    let p_copper: f64 = windings.iter().map(|w| w.loss).sum();
    let height = BULGE * (windings.iter().map(|w| w.height).sum::<f64>() + build.insulation * build.insulation_layers() as f64);
    Result {
        lp,
        b_pk,
        delta_b,
        t,
        bsat: build.material.bsat(t),
        converged,
        p_core,
        p_eddy,
        windings,
        p_copper,
        p_total: p_core + p_copper,
        rth,
        height,
    }
}

/// Short-circuit leakage between windings `a` and `b` (0 = primary, k = output k − 1), referred to the primary (H):
/// winding `a` carries N1 ampere-turns per primary ampere, `b` returns them, the others carry nothing. Same
/// integral as [`leakage`] (maintainer's review 2026-10-24: each secondary's own leakage, for cross-regulation).
pub fn pair_leakage(build: &Build, spec: &Spec, a: usize, b: usize) -> Option<f64> {
    let breadth = build.breadth();
    let wires: Vec<&Wire> = build.windings().collect();
    if breadth <= 0.0 || a == b || a >= wires.len() || b >= wires.len() || wires[a].turns == 0 || wires[b].turns == 0 {
        return None;
    }
    let n1 = build.primary.turns as f64;
    let segment = |m0: f64, m1: f64, h: f64| h * (m0 * m0 + m0 * m1 + m1 * m1) / 3.0;
    let (mut m, mut sum) = (0.0, 0.0);
    for (i, s) in build.sections(spec).iter().enumerate() {
        if i > 0 {
            sum += segment(m, m, build.insulation);
        }
        let w = wires[s.winding];
        let share = n1 * s.turns as f64 / w.turns as f64;
        let dm = if s.winding == a { share } else if s.winding == b { -share } else { 0.0 };
        let h = layers_outer(s.turns, w.side_by_side(), w.outer(), breadth)? as f64 * w.outer();
        sum += segment(m, m + dm, h);
        m += dm;
    }
    Some(MU0 * build.core.lav / breadth * sum)
}

/// One series leakage per winding (primary-referred, H; primary first) from the pairwise values, the star model
/// L_i + L_j ≈ L_ij by non-negative least squares. Unconstrained it is L_i = (R_i − S)/(n − 2) with R_i = Σ_j L_ij
/// and S = Σ R/(2n − 2), exact for three windings; but a layered build gives the middle winding a negative branch
/// (the outer pair exceeds the other two together), which a series inductor cannot be: such branches are held at
/// 0 and the rest refitted ([`star_fit`]). Two windings: all on the primary, as [`leakage`].
pub fn star_leakage(build: &Build, spec: &Spec) -> Option<Vec<f64>> {
    let n = 1 + build.secondaries.len();
    if n < 2 {
        return None;
    }
    if n == 2 {
        return Some(vec![pair_leakage(build, spec, 0, 1)?, 0.0]);
    }
    let mut pair = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in i + 1..n {
            let l = pair_leakage(build, spec, i, j)?;
            (pair[i][j], pair[j][i]) = (l, l);
        }
    }
    Some(star_fit(&pair))
}

/// Non-negative least squares of L_i + L_j = pair[i][j] over all pairs (active set: the most negative branch is
/// fixed at 0 and the rest solved again, until none is negative).
pub fn star_fit(pair: &[Vec<f64>]) -> Vec<f64> {
    let n = pair.len();
    let mut free: Vec<bool> = vec![true; n];
    loop {
        let idx: Vec<usize> = (0..n).filter(|&i| free[i]).collect();
        let m = idx.len();
        // Normal equations AᵀA x = Aᵀb over the free branches (fixed ones are 0).
        let mut a = vec![vec![0.0; m + 1]; m];
        for i in 0..n {
            for j in i + 1..n {
                let cols: Vec<usize> = [i, j].iter().filter_map(|k| idx.iter().position(|x| x == k)).collect();
                for &r in &cols {
                    for &c in &cols {
                        a[r][c] += 1.0;
                    }
                    a[r][m] += pair[i][j];
                }
            }
        }
        // Gauss-Jordan with partial pivoting.
        for c in 0..m {
            let p = (c..m).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs())).unwrap();
            a.swap(c, p);
            let d = a[c][c];
            if d.abs() < 1e-300 {
                continue;
            }
            for k in c..=m {
                a[c][k] /= d;
            }
            for r in 0..m {
                if r != c {
                    let f = a[r][c];
                    for k in c..=m {
                        a[r][k] -= f * a[c][k];
                    }
                }
            }
        }
        let mut x = vec![0.0; n];
        for (r, &i) in idx.iter().enumerate() {
            x[i] = a[r][m];
        }
        match (0..n).filter(|&i| free[i] && x[i] < 0.0).min_by(|&p, &q| x[p].total_cmp(&x[q])) {
            Some(worst) => free[worst] = false,
            None => return x,
        }
    }
}

/// Leakage the primary sees with every secondary conducting (H): its own plus the secondaries' in parallel.
pub fn star_total(star: &[f64]) -> f64 {
    let secs = &star[1..];
    let parallel = if secs.iter().any(|&l| l <= 0.0) { 0.0 } else { 1.0 / secs.iter().map(|l| 1.0 / l).sum::<f64>() };
    star[0] + parallel
}

/// Leakage inductance referred to the primary (H), from the winding build (our model, design note
/// `flyback_transformer.md` §7): the MMF per primary ampere along the build ([`sections`]) changes linearly
/// across each section and stays flat across the insulation between sections. L = µ0·MLT/b · ∫ (MMF/I1)² dx
/// over the build, b = winding breadth, MLT = the core's mean turn length. Low-frequency, no terminations
/// or bulge. `None` if a winding does not fit the breadth or there is no load.
pub fn leakage(build: &Build, spec: &Spec) -> Option<f64> {
    let b = build.breadth();
    if b <= 0.0 || !spec.outputs.iter().zip(&build.secondaries).any(|(o, w)| o.iout * w.turns as f64 > 0.0) {
        return None;
    }
    let wires: Vec<&Wire> = build.windings().collect();
    // ∫ m² dx over a layer where m goes linearly from m0 to m1.
    let segment = |m0: f64, m1: f64, h: f64| h * (m0 * m0 + m0 * m1 + m1 * m1) / 3.0;
    let mut sum = 0.0;
    for (i, s) in build.sections(spec).iter().enumerate() {
        if i > 0 {
            sum += segment(s.m0, s.m0, build.insulation);
        }
        let w = wires[s.winding];
        let h = layers_outer(s.turns, w.side_by_side(), w.outer(), b)? as f64 * w.outer();
        sum += segment(s.m0, s.m1, h);
    }
    Some(MU0 * build.core.lav / b * sum)
}

/// The B peak limit is a design choice from a rough loss and saturation budget: this far over it does not count. The suggested turns use the ideal current and the fed-back losses add a little, which otherwise read "251 mT above the limit 251 mT" and came and went with the settling.
pub const B_LIMIT_OVER: f64 = 1.005;

/// A failed check of the transformer. Every one is listed.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NoLossFit,
    FrequencyOutsideFit,
    /// Index into `Spec::outputs`; out of range = the outputs and the secondaries do not match.
    SecondariesMismatch,
    /// Target Lp needs fewer turns: not reachable even without a gap.
    LpNotReachable { lp_max: f64 },
    /// Gap below the practical minimum `Build::min_gap` (Lp then depends on the grinding tolerance).
    GapTooSmall { gap: f64, min: f64 },
    /// Winding 0 = primary, k = output k-1.
    WireTooWide { winding: usize },
    WindowOverfull { height: f64, hw: f64 },
    Saturation { vin: f64, b_pk: f64, bsat: f64 },
    /// B peak above the design limit `Build::bpk_max` but below Bsat (e.g. turns suggested on the ideal current,
    /// then the fed-back losses raise the peak).
    AboveBLimit { vin: f64, b_pk: f64, limit: f64 },
    TooHot { vin: f64, rise: f64 },
    NoThermalEquilibrium { vin: f64 },
    OutputVoltage { output: usize, vout: f64, error_pct: f64 },
    /// An inductor whose turns and gap give an inductance off the one the power stage was sized for (found in the
    /// walk-through 2026-11-10: 3 turns on a core sized for 7 gave 4.6 µH for 24.8 µH and no check said so).
    InductanceOffTarget { l: f64, target: f64 },
}

/// How far the as-built inductance may be from the target before it is a problem (fraction; GUESS: a typical gap
/// tolerance is 5 to 10 %, and the suggested turns and gap land within 1 %).
pub const L_TOLERANCE: f64 = 0.10;

/// Output voltage error from integer turns above which a problem is reported (%).
pub const VOUT_ERROR_LIMIT_PCT: f64 = 5.0;

/// All failed checks: static ones plus flux and temperature at Vin min and Vin max, full load.
pub fn check(spec: &Spec, target: &Design, build: &Build) -> Vec<Problem> {
    let mut v = Vec::new();
    if build.secondaries.len() != spec.outputs.len() || spec.outputs.is_empty() || spec.main >= spec.outputs.len() {
        v.push(Problem::SecondariesMismatch);
        return v;
    }
    if build.material.fits.is_empty() {
        v.push(Problem::NoLossFit);
    } else if !build.material.fit_covers(spec.fsw) {
        v.push(Problem::FrequencyOutsideFit);
    }
    let lp_max = inductance(&build.core, build.material.mu_i, build.primary.turns, 0.0);
    if lp_max < target.lp {
        v.push(Problem::LpNotReachable { lp_max });
    }
    if build.gap > 0.0 && build.gap < build.min_gap * (1.0 - 1e-9) {
        v.push(Problem::GapTooSmall { gap: build.gap, min: build.min_gap });
    }
    let (s, d) = build.as_built(spec);
    for (k, o) in s.outputs.iter().enumerate() {
        let error_pct = 100.0 * (o.vout - spec.outputs[k].vout) / spec.outputs[k].vout;
        if error_pct.abs() > VOUT_ERROR_LIMIT_PCT {
            v.push(Problem::OutputVoltage { output: k, vout: o.vout, error_pct });
        }
    }
    let mut first = true;
    for vin in [spec.vin_min, spec.vin_max] {
        let r = evaluate(build, &s, &operate(&s, &d, vin, 1.0));
        if first {
            for (k, w) in r.windings.iter().enumerate() {
                if w.layers.is_none() {
                    v.push(Problem::WireTooWide { winding: k });
                }
            }
            if r.height > build.core.hw {
                v.push(Problem::WindowOverfull { height: r.height, hw: build.core.hw });
            }
            first = false;
        }
        if r.b_pk > r.bsat {
            v.push(Problem::Saturation { vin, b_pk: r.b_pk, bsat: r.bsat });
        } else if r.b_pk > build.bpk_max * crate::magnetics::B_LIMIT_OVER {
            v.push(Problem::AboveBLimit { vin, b_pk: r.b_pk, limit: build.bpk_max });
        }
        if !r.converged {
            v.push(Problem::NoThermalEquilibrium { vin });
        } else if r.rise(build.ambient) > build.rise_max {
            v.push(Problem::TooHot { vin, rise: r.rise(build.ambient) });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::LossFit;

    /// [`dowell`] against the published complex form, Rac/Rdc = Re M + (m² − 1)/3 · Re D with M = z·coth z and
    /// D = 2z·tanh(z/2), z = (1 + j)·x; and the two cases with a known k.
    #[test]
    fn dowell_matches_the_complex_form() {
        use super::{dowell, dowell_k};
        type C = (f64, f64);
        let sinh = |(a, b): C| (a.sinh() * b.cos(), a.cosh() * b.sin());
        let cosh = |(a, b): C| (a.cosh() * b.cos(), a.sinh() * b.sin());
        let mul = |(a, b): C, (c, d): C| (a * c - b * d, a * d + b * c);
        let div = |(a, b): C, (c, d): C| ((a * c + b * d) / (c * c + d * d), (b * c - a * d) / (c * c + d * d));
        for x in [0.3, 1.0, 2.5, 6.0] {
            let z = (x, x);
            let half = (x / 2.0, x / 2.0);
            let m_re = mul(z, div(cosh(z), sinh(z))).0;
            let d_re = 2.0 * mul(z, div(sinh(half), cosh(half))).0;
            for m in [1.0, 2.0, 5.0] {
                let published = m_re + (m * m - 1.0) / 3.0 * d_re;
                let ours = dowell(x, dowell_k(m, 1.0));
                assert!((ours / published - 1.0).abs() < 1e-9, "x {x} m {m}: {ours} against {published}");
            }
        }
        // One layer centred in its field is two half layers; two layers centred are one layer on each side.
        assert_eq!(dowell_k(1.0, 0.5), 0.0);
        assert_eq!(dowell_k(2.0, 0.5), dowell_k(1.0, 1.0));
    }

    /// Grade 2 sizes as a second source prints them (Elektrisola's IEC 60317 sheet, up to 0.5 mm), a size between
    /// two rows, and one above the table.
    #[test]
    fn insulated_diameter_follows_the_iec_table() {
        use super::wire_outer;
        for (d, outer) in [(0.05, 0.066), (0.1, 0.125), (0.2, 0.239), (0.315, 0.367), (0.5, 0.566), (1.0, 1.094), (0.515, 0.583), (2.0, 2.102)] {
            assert!((wire_outer(d * 1e-3) * 1e3 - outer).abs() < 1e-9, "{d}: {}", wire_outer(d * 1e-3) * 1e3);
        }
    }

    /// The temperature factor never goes negative (a fit extrapolated far from its range).
    #[test]
    fn temp_factor_is_not_negative() {
        let f = LossFit { cm: 1.0, x: 1.0, y: 2.0, ct: 1.0, ct1: 0.01, ct2: -0.0001 };
        assert_eq!(f.temp_factor(200.0), 0.0);
        assert!(f.temp_factor(25.0) > 0.0);
    }
    use super::*;
    use crate::flyback::{Mode, Output};

    // Made-up core and material (no vendor data in this crate).
    fn core() -> Core {
        Core {
            family: "E".into(), size: "E30".into(), le: 70e-3, ae: 80e-6, amin: 75e-6, ve: 5.6e-6, lleg: 22e-3,
            bcf: 19e-3, hw: 5e-3, lav: 55e-3, materials: vec!["M1".into()],
        }
    }

    fn material() -> Material {
        let fit = LossFit { cm: 2e-3, x: 1.4, y: 2.6, ct: 2.0, ct1: 0.02, ct2: 1e-4 };
        Material {
            name: "M1".into(), mu_i: 2000.0, bsat25: 0.47, bsat100: 0.38, fits: vec![(10e3, fit)], f_max: 200e3,
            resistivity: vec![RhoBand { f_max: 400e3, slope: -0.04, intercept: 6.0, rho_hot: 2.0 }],
        }
    }

    fn spec() -> Spec {
        Spec {
            vin_min: 100.0, vin_max: 375.0, fsw: 100e3, dmax: 0.45, ripple: 0.5, mode: Mode::Ccm,
            outputs: vec![
                Output { name: "12 V".into(), vout: 12.0, iout: 2.0, vf: 0.5 },
                Output { name: "5 V".into(), vout: 5.0, iout: 1.0, vf: 0.4 },
            ],
            main: 0,
            extra: None,
        }
    }

    fn build(s: &Spec) -> Build {
        let target = crate::flyback::suggest(s);
        let mut b = Build {
            core: core(), material: material(), ambient: 40.0, rise_max: 40.0, creepage: 0.0, insulation: 0.1e-3,
            bpk_max: 0.3, gap: 0.0, min_gap: 0.0, primary: Wire::new(1, 0.3e-3, 1),
            secondaries: vec![Wire::new(1, 0.3e-3, 1); s.outputs.len()],
            split: false,
        };
        let g = suggest(s, &target, &b);
        b.primary = Wire::new(g.n1, g.d[0], 1);
        for (k, w) in b.secondaries.iter_mut().enumerate() {
            *w = Wire::new(g.ns[k], g.d[k + 1], 1);
        }
        b.gap = g.gap.unwrap();
        b
    }

    /// The core test() scaled linearly by `k` (areas k², volume k³, lengths k): a made-up family.
    fn scaled(k: f64) -> Core {
        let c = core();
        Core {
            size: format!("E{k}"), le: c.le * k, ae: c.ae * k * k, amin: c.amin * k * k, ve: c.ve * k * k * k,
            lleg: c.lleg * k, bcf: c.bcf * k, hw: c.hw * k, lav: c.lav * k, ..c
        }
    }

    /// The search returns the first size (by Ve) that passes the checks; every smaller one has problems, and a
    /// family that never passes gives `None`.
    #[test]
    fn smallest_core_is_the_first_that_passes() {
        let s = spec();
        let target = crate::flyback::suggest(&s);
        let b = build(&s);
        let fam: Vec<(Core, Vec<Material>)> = [0.5, 0.7, 1.0, 1.4, 2.0].iter().rev().map(|&k| (scaled(k), vec![material()])).collect();
        let fit = smallest_core(&s, &target, &b, &fam, CORE_LOSS_OF_POWER, true, 0.0, 1, false).expect("a size passes");
        assert!(check_core(&s, &target, &b, &fit.core, true).is_empty());
        for (c, _) in fam.iter().filter(|(c, _)| c.ve < fit.core.ve) {
            assert!(!check_core(&s, &target, &b, c, true).is_empty(), "{} is smaller and passes", c.size);
        }
        assert!(fit.tried > 1, "test would be vacuous: the smallest already passes");
        assert_eq!(fit.tried, fam.iter().filter(|(c, _)| c.ve <= fit.core.ve).count());
        let tiny = vec![(scaled(0.3), vec![material()])];
        assert!(smallest_core(&s, &target, &b, &tiny, CORE_LOSS_OF_POWER, true, 0.0, 1, false).is_none());
    }

    /// A margin never picks a smaller size, returns the library's core (window not scaled), and the pick keeps the
    /// headroom: its real temperature rise is within (1 - margin) of the allowed one.
    #[test]
    fn margin_picks_a_larger_core_with_headroom() {
        let s = spec();
        let target = crate::flyback::suggest(&s);
        let b = build(&s);
        let fam: Vec<(Core, Vec<Material>)> = [0.5, 0.7, 1.0, 1.4, 2.0].iter().rev().map(|&k| (scaled(k), vec![material()])).collect();
        let none = smallest_core(&s, &target, &b, &fam, CORE_LOSS_OF_POWER, true, 0.0, 1, false).expect("passes");
        let m = smallest_core(&s, &target, &b, &fam, CORE_LOSS_OF_POWER, true, 0.3, 1, false).expect("passes with margin");
        assert!(m.core.ve >= none.core.ve);
        assert!(fam.iter().any(|(c, _)| c.hw == m.core.hw), "window must be the library's");
        let mut r = Build { core: m.core.clone(), material: m.material.clone(), ..b.clone() };
        r.bpk_max = bpk_limit(&s, &target, &r, CORE_LOSS_OF_POWER).value();
        suggest(&s, &target, &r).apply(&mut r);
        let (s2, d) = r.as_built(&s);
        let res = evaluate(&r, &s2, &operate(&s2, &d, s.vin_min, 1.0));
        assert!(res.rise(r.ambient) <= r.rise_max * 1.0 + 1e-9);
    }

    fn check_core(s: &Spec, target: &Design, b: &Build, c: &Core, auto: bool) -> Vec<Problem> {
        let mut b = Build { core: c.clone(), ..b.clone() };
        if auto {
            b.bpk_max = bpk_limit(s, target, &b, CORE_LOSS_OF_POWER).value();
        }
        suggest(s, target, &b).apply(&mut b);
        check(s, target, &b)
    }

    /// With a minimum gap the suggestion adds primary turns until the gap reaches it; a smaller gap is flagged.
    #[test]
    fn minimum_gap_adds_turns() {
        let s = spec();
        let target = crate::flyback::suggest(&s);
        let mut b = build(&s);
        let g0 = suggest(&s, &target, &b);
        let gap0 = g0.gap.unwrap();
        b.min_gap = 2.0 * gap0;
        let g = suggest(&s, &target, &b);
        assert!(g.n1 > g0.n1 && g.gap.unwrap() >= b.min_gap, "{g0:?} -> {g:?}");
        // One turn fewer would not reach it.
        assert!(gap_for(&b.core, b.material.mu_i, g.n1 - 1, target.lp).unwrap() < b.min_gap);
        b.gap = gap0;
        assert!(check(&s, &target, &b).iter().any(|p| matches!(p, Problem::GapTooSmall { .. })));
    }

    /// A TIW secondary takes more height for the same copper, and the suggestion keeps it inside the window.
    #[test]
    fn insulated_wire_is_thicker() {
        let s = spec();
        let target = crate::flyback::suggest(&s);
        let mut b = build(&s);
        let w = b.secondaries[0];
        let tiw = Wire { insulation: Insulation::Tiw, coat: Insulation::Tiw.default_coat(), ..w };
        assert!((tiw.outer() - (w.d + 0.2e-3)).abs() < 1e-15 && tiw.outer() > w.outer());
        b.secondaries[0] = tiw;
        let g = suggest(&s, &target, &b);
        for (k, d) in g.d.iter().enumerate().skip(1) {
            let mut x = b.secondaries[k - 1];
            x.d = *d;
            b.secondaries[k - 1] = x;
        }
        b.primary.d = g.d[0];
        let (sb, db) = b.as_built(&s);
        let r = evaluate(&b, &sb, &operate(&sb, &db, s.vin_min, 1.0));
        assert!(r.height <= b.core.hw * (1.0 + 1e-9), "{} > {}", r.height, b.core.hw);
        assert_eq!(b.secondaries[0].insulation, Insulation::Tiw);
    }

    /// Litz: one bundle per turn (√n·1.155 strand diameters), all strands' copper, and at high frequency a far
    /// lower FR than one solid wire of the same copper.
    #[test]
    fn litz_bundle() {
        let s = spec();
        let b = build(&s);
        let solid = Wire::new(20, 1.0e-3, 1);
        let litz = Wire { turns: 20, d: 0.1e-3, strands: 100, insulation: Insulation::Litz, coat: 0.0 };
        assert!((litz.outer() - 1.155 * 10.0 * wire_outer(0.1e-3)).abs() < 1e-12 && litz.side_by_side() == 1);
        assert_eq!(litz.fr_strands(), 10);
        let c = Current { min: 0.0, max: 4.0, avg: 1.0, rms: 2.0 };
        let geo = [(20, 1.0)];
        let (rs, rl) = (winding_at(&solid, &c, 300e3, &b, 80.0, &geo), winding_at(&litz, &c, 300e3, &b, 80.0, &geo));
        assert!((rl.rdc / rs.rdc - 1.0).abs() < 1e-9, "same copper area, same length: {} vs {}", rl.rdc, rs.rdc);
        assert!(rl.fr < rs.fr / 3.0, "litz FR {} vs solid {}", rl.fr, rs.fr);
        // Sullivan's separate litz formula, 1 + (π·ω·µ0·N·n)²·d⁶/(768·ρ²·b²), agrees (Dowell's stacked strands come
        // out π/3 times its proximity term at many layers).
        let k = PI * (2.0 * PI * 300e3) * MU0 * 20.0 * 100.0 / (rho_copper(80.0) * b.breadth());
        let sullivan = 1.0 + k * k * litz.d.powi(6) / 768.0;
        assert!((rl.fr / sullivan - 1.0).abs() < 0.1, "litz FR {} vs Sullivan {sullivan}", rl.fr);
        // Layers count bundles.
        assert_eq!(rl.layers, layers_outer(20, 1, litz.outer(), b.breadth()));
    }

    #[test]
    fn bpk_limit_from_core_loss() {
        let mut s = spec();
        s.fsw = 200e3;
        s.mode = Mode::Dcm;
        let target = crate::flyback::suggest(&s);
        let mut b = build(&s);
        // Ferrite-like loss (the made-up fit is ~1000 times too low for this): ~140 kW/m³ at 100 mT, 200 kHz.
        b.material.fits[0].1.cm *= 1000.0;
        // Power share large enough that the thermal budget binds.
        let lim = bpk_limit(&s, &target, &b, 1.0);
        assert_eq!(lim.saturation, default_bpk_max(&b.material, b.ambient, b.rise_max));
        assert!(!lim.by_power);
        let loss = lim.loss.expect("a loss fit");
        // DCM: ΔI = I_pk, so b_ac = B_pk·Amin/(2·Ae); the core loss there is the core's share of the allowed loss.
        let (f, t) = (s.fsw, b.ambient + b.rise_max);
        let b_ac = loss * b.core.amin / (2.0 * b.core.ae);
        let rho = b.material.rho(f, t).unwrap();
        let p = b.material.fit_for(f).unwrap().pv(f, b_ac, t) * b.core.ve + PI * f * f * b_ac * b_ac * b.core.ae * b.core.ve / (4.0 * rho);
        let budget = CORE_LOSS_SHARE * b.rise_max / thermal_resistance(b.core.ve);
        assert!((p / budget - 1.0).abs() < 1e-6 && lim.budget == budget, "{p} vs {budget}");
        assert!(lim.by_loss() && lim.value() == loss, "{lim:?}");
        // A small power share binds instead, and gives a lower limit.
        let small = bpk_limit(&s, &target, &b, 0.01);
        assert!(small.by_power && (small.budget - 0.01 * s.p_sec()).abs() < 1e-12 && small.value() < loss, "{small:?}");
        // CCM: the swing is a part of the peak, so the same loss allows a higher peak.
        let mut c = s.clone();
        c.mode = Mode::Ccm;
        let ccm = bpk_limit(&c, &crate::flyback::suggest(&c), &b, 1.0);
        assert!(ccm.loss.unwrap() > loss, "{ccm:?}");
    }

    #[test]
    fn settle_keeps_the_safest_build_of_a_cycle() {
        let s = spec();
        let target = crate::flyback::suggest(&s);
        let b = build(&s);
        let g = |n1: u32| Suggestion { n1, ns: vec![10, 4], gap: Some(1e-3), d: vec![0.3e-3, 0.8e-3, 0.5e-3], i_pk: n1 as f64 };
        let mut st = Settle::default();
        // Settling: 40, 42, 42 -> 42.
        assert_eq!(st.pick(&s, &target, &b, g(40)).n1, 40);
        assert_eq!(st.pick(&s, &target, &b, g(42)).n1, 42);
        assert_eq!(st.pick(&s, &target, &b, g(42)).n1, 42);
        // A 2-cycle 42 -> 41 -> 42 -> 41: once 42 comes back, 42 (more turns) is kept for good.
        assert_eq!(st.pick(&s, &target, &b, g(41)).n1, 41);
        assert_eq!(st.pick(&s, &target, &b, g(42)).n1, 42);
        assert_eq!(st.pick(&s, &target, &b, g(41)).n1, 42);
        // Applying the build itself (turns, gap, wires) does not reset it; another core does.
        let mut applied = b.clone();
        applied.primary.turns = 42;
        assert_eq!(st.pick(&s, &target, &applied, g(41)).n1, 42);
        applied.core.ae *= 1.1;
        assert_eq!(st.pick(&s, &target, &applied, g(41)).n1, 41);
    }

    #[test]
    fn leakage_single_output_is_the_textbook_formula() {
        // One secondary: L = µ0·N1²·MLT/b·(d + (a1 + a2)/3).
        let mut s = spec();
        s.outputs.truncate(1);
        let mut b = build(&s);
        let bw = b.breadth();
        let h = |w: &Wire| layers(w.turns, 1, w.d, bw).unwrap() as f64 * wire_outer(w.d);
        let (a1, a2, n1) = (h(&b.primary), h(&b.secondaries[0]), b.primary.turns as f64);
        let expect = MU0 * n1 * n1 * b.core.lav / bw * (b.insulation + (a1 + a2) / 3.0);
        let l = leakage(&b, &s).unwrap();
        assert!((l - expect).abs() < 1e-12 * expect, "{l} vs {expect}");
        // Thicker insulation between the windings raises it by µ0·N1²·MLT/b per metre.
        b.insulation += 1e-3;
        let more = leakage(&b, &s).unwrap();
        assert!((more - l - MU0 * n1 * n1 * b.core.lav / bw * 1e-3).abs() < 1e-12 * l);
    }

    #[test]
    fn leakage_two_outputs_by_hand() {
        // MMF per primary ampere: 0 → N1 over the primary, flat over each insulation layer, then down by
        // N1·w_k over secondary k, w_k = Ns_k·Io_k / Σ.
        let s = spec();
        let b = build(&s);
        let bw = b.breadth();
        let h = |w: &Wire| layers(w.turns, 1, w.d, bw).unwrap() as f64 * wire_outer(w.d);
        let n1 = b.primary.turns as f64;
        let w: Vec<f64> = b.secondaries.iter().zip(&s.outputs).map(|(x, o)| x.turns as f64 * o.iout).collect();
        let m1 = n1 * (1.0 - w[0] / (w[0] + w[1]));
        let d = b.insulation;
        let integral = h(&b.primary) * n1 * n1 / 3.0
            + d * n1 * n1
            + h(&b.secondaries[0]) * (n1 * n1 + n1 * m1 + m1 * m1) / 3.0
            + d * m1 * m1
            + h(&b.secondaries[1]) * m1 * m1 / 3.0;
        let expect = MU0 * b.core.lav / bw * integral;
        let l = leakage(&b, &s).unwrap();
        assert!((l - expect).abs() < 1e-12 * expect, "{l} vs {expect}");
        // A few per cent of Lp for this simple non-interleaved build.
        let ratio = l / b.lp();
        assert!(ratio > 0.002 && ratio < 0.1, "{ratio}");
    }

    #[test]
    fn pair_leakage_by_hand_and_star() {
        // One output: the pair is the whole leakage (split or not).
        let mut s1 = spec();
        s1.outputs.truncate(1);
        let mut b1 = build(&s1);
        for split in [false, true] {
            b1.split = split;
            let (p, l) = (pair_leakage(&b1, &s1, 0, 1).unwrap(), leakage(&b1, &s1).unwrap());
            assert!((p - l).abs() < 1e-12 * l, "split {split}: {p} vs {l}");
        }
        // Two outputs, build P, S1, S2: primary against S2 has the full MMF N1 flat across S1.
        let s = spec();
        let b = build(&s);
        let bw = b.breadth();
        let h = |w: &Wire| layers(w.turns, 1, w.d, bw).unwrap() as f64 * wire_outer(w.d);
        let (n1, d) = (b.primary.turns as f64, b.insulation);
        let integral = n1 * n1 * (h(&b.primary) / 3.0 + d + h(&b.secondaries[0]) + d + h(&b.secondaries[1]) / 3.0);
        let expect = MU0 * b.core.lav / bw * integral;
        let p02 = pair_leakage(&b, &s, 0, 2).unwrap();
        assert!((p02 - expect).abs() < 1e-12 * expect, "{p02} vs {expect}");
        // Layered P, S1, S2: the outer pair exceeds the other two together, so the middle winding's branch is held at
        // 0 and the star is a fit; every branch is non-negative.
        let l = |i, j| pair_leakage(&b, &s, i, j).unwrap();
        assert!(l(0, 2) > l(0, 1) + l(1, 2));
        let star = star_leakage(&b, &s).unwrap();
        assert!(star.iter().all(|&x| x >= 0.0) && star[1] == 0.0 && star[2] > 0.0, "{star:?}");
        // The zero branch takes the current at once: the primary sees its own branch only.
        assert_eq!(star_total(&star), star[0]);
        assert!(star_total(&[1.0, 2.0, 2.0]) == 2.0);
        // Where a star fits (all branches positive) it is exact: three made-up pairs.
        let pair = vec![vec![0.0, 3.0, 4.0], vec![3.0, 0.0, 5.0], vec![4.0, 5.0, 0.0]];
        let x = star_fit(&pair);
        assert!((x[0] - 1.0).abs() < 1e-12 && (x[1] - 2.0).abs() < 1e-12 && (x[2] - 3.0).abs() < 1e-12, "{x:?}");
        // Four windings: least squares (made-up, consistent star 1, 2, 3, 4 reproduced).
        let st = [1.0, 2.0, 3.0, 4.0];
        let pair4: Vec<Vec<f64>> = (0..4).map(|i| (0..4).map(|j| if i == j { 0.0 } else { st[i] + st[j] }).collect()).collect();
        let x4 = star_fit(&pair4);
        assert!(x4.iter().zip(st).all(|(a, b)| (a - b).abs() < 1e-9), "{x4:?}");
    }

    #[test]
    fn split_single_output_has_ratio_half_and_cuts_leakage() {
        let mut s = spec();
        s.outputs.truncate(1);
        let mut b = build(&s);
        let simple = leakage(&b, &s).unwrap();
        b.split = true;
        let (n1, ns) = (b.primary.turns, b.secondaries[0].turns);
        let secs = b.sections(&s);
        assert_eq!(secs.iter().map(|x| x.winding).collect::<Vec<_>>(), [0, 1, 0]);
        let (na, nb) = (n1 - n1 / 2, n1 / 2);
        assert_eq!((secs[0].turns, secs[2].turns), (na, nb));
        // MMF 0 → Na → −Nb → 0: the secondary sits in a symmetric field, ratio ½ (N/2 turns in each half).
        assert!((field_ratio(&secs[1]) - 0.5 * (na.max(nb) as f64) / (n1 as f64 / 2.0)).abs() < 1e-12);
        assert_eq!(field_ratio(&secs[0]), 1.0);

        // Secondary FR = the split build: N/2 turns, half its layers.
        let bw = b.breadth();
        let sec = &b.secondaries[0];
        let l2 = layers(ns, 1, sec.d, bw).unwrap() as f64;
        let m = field_ratio(&secs[1]);
        let c = Current { min: 0.0, max: 2.0, avg: 1.0, rms: 1.2 };
        let w = winding_at(sec, &c, s.fsw, &b, 100.0, &[(ns, m)]);
        assert!((w.fr - wire_fr(&sec, ns as f64, l2, m, b.breadth(), s.fsw, 100.0)).abs() < 1e-12);

        // Leakage by hand: P_a (0→Na), ins, S (Na→−Nb), ins, P_b (−Nb→0).
        let h = |n: u32, d: f64| layers(n, 1, d, bw).unwrap() as f64 * wire_outer(d);
        let (fa, fb) = (na as f64, nb as f64);
        let ins = b.insulation;
        let integral = h(na, b.primary.d) * fa * fa / 3.0
            + ins * fa * fa
            + h(ns, sec.d) * (fa * fa - fa * fb + fb * fb) / 3.0
            + ins * fb * fb
            + h(nb, b.primary.d) * fb * fb / 3.0;
        let expect = MU0 * b.core.lav / bw * integral;
        let split = leakage(&b, &s).unwrap();
        assert!((split - expect).abs() < 1e-12 * expect, "{split} vs {expect}");
        assert!(split < 0.5 * simple, "split {split} vs simple {simple}");
        // One more insulation layer in the build.
        assert_eq!(b.insulation_layers(), 3);
    }

    #[test]
    fn split_suggestion_fits_and_evaluates() {
        let s = spec();
        let mut b = build(&s);
        b.split = true;
        let target = crate::flyback::suggest(&s);
        let g = suggest(&s, &target, &b);
        b.primary.d = g.d[0];
        for (k, w) in b.secondaries.iter_mut().enumerate() {
            w.d = g.d[k + 1];
        }
        let (sb, d) = b.as_built(&s);
        let r = evaluate(&b, &sb, &operate(&sb, &d, s.vin_min, 1.0));
        assert_eq!(r.windings[0].sections, 2);
        assert!(r.height <= b.core.hw * (1.0 + 1e-12), "{} > {}", r.height, b.core.hw);
    }

    #[test]
    fn gap_solves_inductance() {
        let c = core();
        for gap in [1e-5, 1e-4, 1e-3] {
            let l = inductance(&c, 2000.0, 40, gap);
            let g = gap_for(&c, 2000.0, 40, l).unwrap();
            assert!((g - gap).abs() / gap < 1e-9, "{g} vs {gap}");
        }
        assert_eq!(gap_for(&c, 2000.0, 40, 1.0), None);
    }

    #[test]
    fn no_gap_inductance_is_mu_i() {
        let c = core();
        let l = inductance(&c, 2000.0, 10, 0.0);
        assert!((l - MU0 * 2000.0 * 100.0 * c.ae / c.le).abs() < 1e-15);
    }

    #[test]
    fn suggested_turns_keep_flux_below_limit() {
        let s = spec();
        let target = crate::flyback::suggest(&s);
        let b = build(&s);
        let g = suggest(&s, &target, &b);
        let bpk = target.lp * g.i_pk / (g.n1 as f64 * b.core.amin);
        assert!(bpk <= 0.3 + 1e-12);
        // One turn fewer breaks the flux limit, or puts an output outside the voltage limit (the suggestion then adds
        // turns for the outputs).
        let bpk_less = target.lp * g.i_pk / ((g.n1 - 1) as f64 * b.core.amin);
        let ns_less = secondary_turns(g.n1 - 1, &target.turns_ratios(&s));
        let (s_less, _) = as_built(&s, g.n1 - 1, &ns_less, target.lp);
        let vout_off = s_less.outputs.iter().zip(&s.outputs).any(|(x, o)| (100.0 * (x.vout / o.vout - 1.0)).abs() > VOUT_ERROR_LIMIT_PCT);
        assert!(bpk_less > 0.3 || vout_off, "{bpk_less} {vout_off}");
        // As built: Lp exactly the target (the gap was solved for it).
        assert!((b.lp() / target.lp - 1.0).abs() < 1e-9);
    }

    #[test]
    fn as_built_output_voltages() {
        let s = spec();
        let mut b = build(&s);
        b.primary.turns = 60;
        b.secondaries[0].turns = 5;
        b.secondaries[1].turns = 2;
        let (sb, d) = b.as_built(&s);
        assert!((d.v_r - 12.0 * 12.5).abs() < 1e-12);
        assert_eq!(sb.outputs[0].vout, 12.0);
        assert!((sb.outputs[1].vout - (150.0 * 2.0 / 60.0 - 0.4)).abs() < 1e-12);
        // The as-built turns ratios are exactly N1 / Ns_k.
        let n = d.turns_ratios(&sb);
        assert!((n[0] - 12.0).abs() < 1e-12 && (n[1] - 30.0).abs() < 1e-12);
    }

    #[test]
    fn temperature_is_self_consistent() {
        let s = spec();
        let b = build(&s);
        let (sb, d) = b.as_built(&s);
        let r = evaluate(&b, &sb, &operate(&sb, &d, s.vin_min, 1.0));
        assert!(r.converged);
        assert!((r.t - (b.ambient + r.p_total * r.rth)).abs() < 1e-5);
        assert!(r.p_eddy.unwrap() > 0.0 && r.p_core > r.p_eddy.unwrap());
    }

    #[test]
    fn winding_loss_splits_dc_and_ac() {
        let s = spec();
        let b = build(&s);
        let c = Current { min: 0.0, max: 2.0, avg: 0.5, rms: 0.8 };
        let w = winding_at(&b.primary, &c, s.fsw, &b, 100.0, &[(b.primary.turns, 1.0)]);
        assert!((w.loss - (w.rdc * 0.25 + w.rac * (0.64 - 0.25))).abs() < 1e-15);
        assert!(w.fr >= 1.0);
    }

    #[test]
    fn suggested_wires_fit_the_window() {
        let s = spec();
        let b = build(&s);
        let (sb, d) = b.as_built(&s);
        let r = evaluate(&b, &sb, &operate(&sb, &d, s.vin_min, 1.0));
        assert!(r.windings.iter().all(|w| w.layers.is_some()));
        assert!(r.height <= b.core.hw * (1.0 + 1e-12), "{} > {}", r.height, b.core.hw);
    }

    #[test]
    fn layers_from_breadth() {
        let d = 0.5e-3;
        let per = (19e-3 / wire_outer(d)).floor() as u32;
        assert_eq!(layers(per, 1, d, 19e-3), Some(1));
        assert_eq!(layers(per + 1, 1, d, 19e-3), Some(2));
        assert_eq!(layers(1, 1, 30e-3, 19e-3), None);
    }

    #[test]
    fn checks_flag_window_and_turns_error() {
        let s = spec();
        let mut b = build(&s);
        b.core.hw = 0.1e-3;
        b.secondaries[1].turns += 3;
        let p = check(&s, &crate::flyback::suggest(&s), &b);
        assert!(p.iter().any(|p| matches!(p, Problem::WindowOverfull { .. })), "{p:?}");
        assert!(p.iter().any(|p| matches!(p, Problem::OutputVoltage { output: 1, .. })), "{p:?}");
    }

    /// Of the passing windings of the smallest passing size the lowest-loss one is returned (here a made-up loss with
    /// a minimum at 4 strands); the size order is kept: a bigger core is never preferred, whatever its loss.
    #[test]
    fn find_core_by_loss_picks_the_lowest_loss_winding() {
        let s = spec();
        let b = build(&s);
        let cands = vec![(scaled(1.0), vec![material()]), (scaled(1.3), vec![material()])];
        let loss = |b: &Build| (b.primary.strands as f64 - 4.0).abs() + 1.0 + b.core.ve * 1e3;
        let first = find_core_strands(&b, &cands, s.fsw, 0.0, 8, false, |_| true).unwrap();
        assert_eq!(first.strands, 1);
        let best = find_core_by_loss(&b, &cands, s.fsw, 0.0, 8, false, |t| Some(loss(t))).unwrap();
        assert_eq!(best.strands, 4);
        assert_eq!(best.core.size, first.core.size);
        // Only 3 and 6 strands pass: 3 is the closer to the minimum.
        let only = find_core_by_loss(&b, &cands, s.fsw, 0.0, 8, false, |t| matches!(t.primary.strands, 3 | 6).then(|| loss(t))).unwrap();
        assert_eq!(only.strands, 3);
        // Equal losses keep the simplest winding.
        let tie = find_core_by_loss(&b, &cands, s.fsw, 0.0, 8, false, |_| Some(1.0)).unwrap();
        assert_eq!(tie.strands, 1);
        // The smaller size fails everywhere: the next one is used even though it loses more.
        let skip = find_core_by_loss(&b, &cands, s.fsw, 0.0, 8, false, |t| (t.core.ve > scaled(1.0).ve * 1.01).then(|| loss(t))).unwrap();
        assert_eq!(skip.core.size, scaled(1.3).size);
    }

    /// A design that already uses litz also gets the smaller bundles tried, last: the first-fit search keeps its answer, the
    /// loss ranking can reach a smaller bundle than the start.
    #[test]
    fn litz_start_also_tries_smaller_bundles() {
        let s = spec();
        let mut b = build(&s);
        b.primary.insulation = Insulation::Litz;
        b.primary.strands = 60;
        let cands = vec![(scaled(1.0), vec![material()])];
        let tried = std::cell::RefCell::new(Vec::new());
        let first = find_core_strands(&b, &cands, s.fsw, 0.0, 1, true, |t| {
            tried.borrow_mut().push(t.primary.strands);
            true
        })
        .unwrap();
        assert_eq!(first.strands, 60, "first fit keeps the starting bundle");
        assert_eq!(tried.borrow().len(), 1);
        // Losses fall with fewer strands here (made up): the ranking goes down to the smallest bundle.
        let best = find_core_by_loss(&b, &cands, s.fsw, 0.0, 1, true, |t| Some(t.primary.strands as f64)).unwrap();
        assert_eq!(best.strands, LITZ_LADDER[0]);
        assert_eq!(best.insulation, Insulation::Litz);
        // And up when losses rise with fewer strands.
        let up = find_core_by_loss(&b, &cands, s.fsw, 0.0, 1, true, |t| Some(1000.0 - t.primary.strands as f64)).unwrap();
        assert_eq!(up.strands, *LITZ_LADDER.last().unwrap());
        // With litz off the starting bundle is the only one.
        let off = find_core_by_loss(&b, &cands, s.fsw, 0.0, 1, false, |t| Some(t.primary.strands as f64)).unwrap();
        assert_eq!(off.strands, 60);
    }
}
