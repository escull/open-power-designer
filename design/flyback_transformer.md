# Design note: flyback transformer step (slice S1, tab 3 "Magnetics")

Status: built 2026-10-22, maintainer to review. Material loss fits, IEC wire sizes, Dowell AC resistance (sources:
`data_sources.md`); power stage from `flyback_multi_output.md`.
Code: `opd-core/src/magnetics.rs` (model), `opd-core/src/library.rs` (importer), GUI tab 3.

## 1. How it designs
The transformer is designed for what the power stage needs (Lp, peak and RMS currents per winding):

| Step | Open Power Designer |
|---|---|
| Primary turns | N1 = ⌈Lp·Ipk / (Bpk,max·Amin)⌉: peak flux incl. the CCM DC part; Ipk = worst of Vin min / max at full load |
| Secondary turns | Ns_k = round(N1 / n_k), any number of outputs, ≥ 1 |
| Airgap | the gap that gives the target Lp with N1 (fringing included) |
| Core loss | same (ΔB = Vin·t_on / (N1·Ae) at the operating point) |
| Winding loss | per winding: Rdc·I_avg² + FR·Rdc·(I_rms² − I_avg²) with the power stage's I_avg, I_rms |
| Temperature | losses at the *actual* temperature (fixed-point iteration of T = Ta + P·Rth) |
| Layers | from the wire: turns per layer = ⌊breadth / (d_out·strands)⌋ |
| Split / sandwiched | option "Split primary" (on by default, maintainer 2026-10-22): ½ P, the secondaries, ½ P as real sections (each half its own layers, one more insulation layer); FR from each section's place in the field (next row) |
| FR and field position | field ratio r = max(|MMF in|, |MMF out|) / |ΔMMF| per section, in Dowell's formula (below). r = 1 for a lone winding, ½ for a centred secondary, > 1 for a secondary in its neighbours' field (multi-output) |
| Wire suggestion | the 0.01 mm step with the lowest winding loss at Ta + allowed rise whose layers fit its share of the build height (share ∝ N·I_rms); then the spare height goes, round by round, to the winding whose loss drops most |
| Copper | 1.724e-8 Ω·m at 20 °C, α = 0.00393 /K  |
| π, µ0, f | exact π, 4π·1e-7, f as entered |

Formulas used: Steinmetz fit sets (the last set with freqN ≤ f), eddy loss with ρ(material, f, T), Dowell's AC
resistance (below), grade 2 wire diameters of IEC 60317-0-1, Rth = 30.5e-3·Ve^−0.54 (fully wound), bulge factor
1.07 on the build height, lead length 1.5 × breadth, fringing F = 1 + lg/√Ae · ln(2·Lleg / lg).

AC resistance (2026-12-20, replacing the earlier unsourced fits): for a section of l layers whose field ratio is r,
x = d·√(π/4)/δ·√η (round wire as the square of equal area, η = the share of the breadth the conductors of one layer
cover), FR = x/2·[(sinh x + sin x)/(cosh x − cos x) + k·(sinh x − sin x)/(cosh x + cos x)],
k = 4·l²·r·(r−1) + (4l² − 1)/3. At r = 1 this is Dowell's formula (test `dowell_matches_the_complex_form`).
One sinusoid at fsw: the harmonics of the pulsed currents are not counted, so FR reads low for them.

Saturation limit: Bsat(T) linear between the material's B25 and B100; the default Bpk,max is 80 % of
Bsat at Ta + allowed rise (user-editable).

## 2. Flow (one pass, no hidden iteration; since 2026-10-23 the evaluation and the suggestions use the
currents with the losses fed back, `flyback_losses.md` §1a)
1. Power stage gives the **target** Design (V_R, Lp) and the operating points.
2. Suggestions: N1, Ns_k, gap, wire diameter per winding. The user may change any of them ("Use the
   suggestions" restores them). N1 meets the B limit at the **as-built** peak (the integer secondaries move
   V_R, so N1 is stepped up until it does). With the losses fed back the suggestion depends on the build it
   produces (more turns, more leakage and clamp loss, more current); while following, frame by frame this
   settles (2 re-solves on the default design, 5 on an ETD34). Turns and wires are discrete, so the only other
   outcome is a cycle: `mag::Settle` then keeps the safest build of the cycle (most primary turns, then most
   copper) until another input changes.
3. **As-built** magnetics: Lp from N1 and the gap actually used, V_R = N1/Ns_main · (Vout_main + Vf_main).
   The other outputs then sit at Vout_k' = V_R·Ns_k/N1 − Vf_k (error shown on the power-stage tab).
4. The power stage is re-evaluated with the as-built Design; the magnetics losses, flux and
   temperature use those currents (at the selected operating point; checks at Vin min and max, full load).

## 3. Checks (all listed)
Saturation (Bpk at Vin min / max > Bsat(T)), Bpk above the design limit Bpk,max but below Bsat (turns
typed by hand, or a cycle settled on fewer turns than one of its suggestions), window overfull (build height > Hw), wire wider than the
breadth, temperature rise above the allowed rise (or no thermal equilibrium), Lp not reachable without a
gap (too many turns for the target Lp), no loss fit for the material, frequency outside the fit sets,
output voltage error > 5 % from integer turns.

B peak limit (maintainer's review 2026-10-24, `magnetics::bpk_limit`): 80 % of Bsat alone gave ~250 mT, above the
100-150 mT used in practice. The suggestion is now the lower of that and a core-loss limit: the peak flux whose
core loss (hysteresis fit + eddy term, at ambient + allowed rise) equals the budget, the lower of 5 % of the
output power (tab 3 "Core loss budget", editable) and half the allowed loss (rise / Rth). Core loss follows
b_ac = (ΔI/I_pk)·B_pk·Amin/(2·Ae) (ΔI/I_pk = 1 in DCM, the largest of Vin min / max in CCM). The box follows the
suggestion until a value is typed ("Suggest" goes back). On the maintainer's aux flyback (EFD25/13/9, 3C94,
200 kHz DCM, 2.2 W, ambient 55 °C, rise 40 K): saturation 243 mT, thermal share 0.72 W → 209 mT, 5 % of the power
(110 mW) → 103 mT (102 mT at 40 and 80 °C). Minimum
total loss was tried and rejected: the copper loss there is 2-5 mW, so it only says "as many turns as fit";
above ~140 mT the suggested gap was 0, and at 100-130 mT it is 0.01-0.03 mm.

Minimum gap (2026-10-24, `Build::min_gap`, tab 3 "Minimum gap", default 0.05 mm GUESS): the suggestion adds
primary turns (lower flux, larger gap for the same Lp) until the gap reaches it, at most twice the turns; once it
adds turns it goes on to the first count whose whole-turn outputs are all within 5 %. A typed gap below the minimum
is flagged. Wires: each winding first gets the height of its thinnest wire, then the rest of the window is shared
by ampere-turns (a 10 mA rail's share used to fall below one thin layer, fall back to the thinnest wire and
overfill the window by a few µm). Maintainer's design (EFD25, 3C94, 200 kHz, ambient 55 °C):

| Minimum gap | Turns | Gap | B peak | Core loss | 12 V rails |
|---|---|---|---|---|---|
| none | 50 : 8 : 6 : 6 | 0.026 mm | 102 mT | 123 mW | 11.97 V |
| 0.05 mm | 66 : 11 : 8 : 8 | 0.067 mm | 77 mT | 58 mW | 11.60 V |
| 0.10 mm | 77 : 12 : 9 : 9 | 0.102 mm | 66 mT | 39 mW | 11.97 V |

Wire insulation (2026-10-24, maintainer's review M4; `magnetics::Insulation`, `Wire::coat`): each winding is enamelled
(outer diameter: IEC 60317 grade 2 maximum), TIW or FIW (outer = bare + coat; starting coats GUESS: TIW 0.2 mm,
FIW 0.06 mm). Layers, build height, the wire suggestion and the leakage use the outer diameter; in the AC resistance
thicker insulation shows up as fewer turns per layer (more layers, lower porosity). Tab 3's
insulation table also takes a wire from the component library (bare diameter, coat and strands).

Litz (2026-10-24, maintainer's review M3; `Insulation::Litz`): `strands` strands of bare diameter d twisted into one
bundle per turn. Bundle outer diameter 1.155·√n·d_out(d) (GUESS packing) + serving (coat); layers count bundles;
R_dc from all n strands' copper; FR from the same formula with the bundle as a square stack of strands: d = strand
diameter, √n strands across, layers × √n deep (Dowell's layered view; the twisting's bundle-level proximity effect
is left out, so FR is a little optimistic for poorly twisted litz). A library litz wire sets n, d and the serving
so the bundle matches its catalogue diameter. Test: 100 × 0.1 mm against one 1 mm wire, same R_dc, FR far lower
at 300 kHz.

Leakage per winding (2026-10-24, maintainer's review: cross-regulation; `pair_leakage`, `star_leakage`): the pairwise
short-circuit leakage L_ij (winding i drives N1 ampere-turns per primary ampere, j returns them, others open; same
MMF integral as the total) and a star of one series leakage per winding, L_i + L_j ≈ L_ij, by non-negative least
squares (unconstrained L_i = (R_i − S)/(n − 2), R_i = Σ_j L_ij, S = Σ R/(2n − 2), exact for three windings). A
layered build P, S1, S2 gives the middle winding a negative branch (the outer pair exceeds the other two
together), held at 0. Tab 3 shows the branches; the LTspice export puts each secondary's in its return leg.
Check (made-up ETD44-size build, 12 V 4 A + 5 V 2 A, LTspice closed loop): 5 V output 5.85 V as built, 5.73 V
with its own leakage at full load.

Shown on tab 3: the flux density B(t) = Lp·i_m(t) / (N1·Amin) over two periods with Bsat(T) and the
B peak limit, and a to-scale drawing of the winding window (centre leg at the bottom, layers outwards,
insulation and creepage margins; the bulge allowance is not drawn), and the losses (core, copper per
winding, total) and temperature rise against Vin (at the slider's load) and against load 5-100 % (at the
slider's Vin), 41 points each; runaway points are left out.

## 4. Not in S1
Foil windings, deeper interleaving (P-S-P-S…), litz, IEC 2 winding type, supply / aux separate from outputs
(every output is just a secondary), iGSE for non-sinusoidal flux. Leakage: §7 (estimate built).

## 5. Data
Cores, materials, loss fits and resistivity come from the component library, filled from the seed tables
(`release/seed`) and the user's imports; `--data <dir>` or `OPD_DATA` adds a folder in the seed format.

## 6. First result (2026-10-22, app defaults: 85-375 V, 12 V / 4 A + 5 V / 2 A, 100 kHz, CCM, 3C90)
Worked with the earlier wire and FR fits; kept as history, today's figures differ (2026-12-20).
At Vin 85 V, full load, suggested wires, 0.1 mm insulation (field-ratio FR and split build included):
| Core | Build | N1 : N12 : N5 | Ø P / 12 V / 5 V | gap | copper | rise | leakage | checks |
|---|---|---|---|---|---|---|---|---|
| ETD29/16/10 | simple | 112 : 20 : 9 | 0.35 / 0.83 / 1.58 mm | 1.67 mm | 5.71 W | 121 K | 40.7 µH (3.6 %) | too hot |
| ETD29/16/10 | split | 112 : 20 : 9 | 0.45 / 0.83 / 0.60 mm | 1.67 mm | 4.38 W | 93 K | 18.3 µH (1.6 %) | too hot |
| ETD34/17/11 | simple | 87 : 16 : 7 | 0.39 / 1.15 / 2.32 mm | 1.11 mm | 3.37 W | 60 K | 30.9 µH (2.7 %) | too hot |
| ETD34/17/11 | split | 87 : 16 : 7 | 0.38 / 1.15 / 0.68 mm | 1.11 mm | 2.30 W | 41 K | 9.7 µH (0.86 %) | too hot by 1 K |
| ETD39/20/13 | simple | 65 : 12 : 5 | 0.66 / 1.98 / 2.29 mm | 0.70 mm | 1.95 W | 28 K | 21.4 µH (1.9 %) | none |
| ETD39/20/13 | split | 65 : 12 : 5 | 0.66 / 1.98 / 0.80 mm | 0.70 mm | 0.98 W | 14 K | 6.9 µH (0.6 %) | none |
B peak ≈ 251-253 mT in all cases (turns from the peak flux). Copper dominates (ΔB only 45 mT at 50 %
ripple), as expected for CCM. The field-ratio FR raised the simple ETD34 from 53 K (first version, FR as
if every winding started at zero field) to 60 K: the 12 V winding sits in the field the 5 V winding has
not yet cancelled (m ≈ 1.22, FR 3.6 → 4.75). In the split build the 5 V winding sits next to the outer
primary half (m ≈ 2.8), so the suggestion picks a thin wire there. Strands (litz) would help further.

## 7. Leakage estimate (built 2026-10-22; our model)
Energy (MMF) method on the as-built winding build, referred to the primary: walking out from the centre
leg, the MMF per primary ampere rises linearly from 0 to N1 across the primary (innermost), stays flat
across each insulation layer, and falls across the secondaries in build order, secondary k taking the
share w_k = Ns_k·Iout_k / Σ Ns_j·Iout_j (ideal sharing, as in the power stage). Then
  L_lk = µ0 · MLT / b · ∫ (MMF / I1)² dx,
with a linear piece of height h from m0 to m1 contributing h·(m0² + m0·m1 + m1²)/3. b = the winding
breadth (coil former breadth − creepage), MLT = the core's mean turn length (Lav), heights = layers ×
insulated wire diameter (no bulge). For one secondary this is the textbook µ0·N1²·MLT/b·(d + (a1 + a2)/3)
(unit test). Left out: terminations and lead-outs, the bulge, the field in the core window beyond the
winding breadth, frequency effects, so real leakage is usually higher (GUESS: often 1.2-2×); measure it
when a sample exists. Tab 4 uses the estimate by default, or % of Lp, or a measured value.

First result (app defaults, ETD34, 87 : 16 : 7, 0.1 mm insulation): 30.9 µH = 2.7 % of Lp (hand check
≈ 31 µH). With k = 2 the clamp takes ≈ 9.8 W at 85 V, full load: a non-interleaved build is costly here;
a split (sandwiched) primary is the usual cure: built (§1), 9.7 µH = 0.86 % here (a third), clamp ≈ 3.1 W.
