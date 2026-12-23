# SEPIC: inductors on ferrite cores (slice 6, tab 3)

Code: `opd-core::sepic_inductor` (engine), `opd-app/src/sepic_inductor_tab.rs` (tab). Built 2026-11-03. Uses the power-inductor parts (`inductor::core_loss`,
`magnetics`: gap with fringing, wire suggestion with layers and FR, Rth, the temperature loop) driven by the SEPIC currents of `sepic`.

## 1. What it does

Separate inductors: two independent single-winding designs, L1 and L2, each on its own core. Coupled: one core with two windings of equal turns. Each design has core
family / size / material, ambient and rise, the flux limit (80 % of Bsat or the core-loss budget, as the power inductor), turns, gap and wires suggested or typed,
"Smallest core that fits" (same search as the other tabs), results at the sliders' point (B, core loss, copper loss per winding, temperature, window height), and a flux plot.
The inductances are the tab 2 values (used); changing them re-suggests while "follow" is on.

## 2. Assumptions (for the manual)

- S1 Separate inductor: B_pk = L·I_pk/(N·Amin) and ΔB = L·ΔI/(N·Ae) from its own current. The swing uses the true peak to peak (L2's current is negative at the start of the
  on-time in DCM, unlike a buck inductor's), the peak is max(|min|, |max|). Core loss from b_ac = ΔB/2.
- S2 Coupled: both windings have N turns, self-inductance L_w = N²·A_L (the gap sets it, the tab 2 winding inductance), mutual M = k·L_w. Their ampere-turns add in the core, and
  the flux common to both is M·(i1 + i2)/N (leakage stays outside). The core therefore behaves as one winding of L_w carrying k·(i1 + i2): that is the "flux current". With k = 1 the swing
  is V·t_on/(N·Ae), the volt-seconds per turn of either winding, as for any winding across V (tested); for k < 1 part of the volt-seconds drops across the leakage and the swing is 2k/(1 + k) of it.
- S3 Copper: each winding carries its own current (L1 the input current, L2 the output current). The windings are stacked, winding 1 next to the core; the AC ampere-turns of the two add, so
  winding 1 has the field ratio 1 and winding 2 (Δi1 + Δi2)/Δi2 (GUESS; Dowell with the field ratio of `magnetics::field_ratio`, no interleaving, so a real interleaved or bifilar winding does better).
  The window height is the sum of both windings' layers times the bulge allowance (1.07).
- S4 Wires: lowest-loss diameter that fits the window at the corner with the largest RMS current; for the coupled inductor winding 1 and 2 are suggested in turn, each within the height the other
  leaves (three rounds). Strands and insulation are shared by the two windings.
- S5 Turns: the fewest for B_pk ≤ the limit at the largest flux-current peak over Vin min / max at full load, then more until L is reachable without a gap (a low-current inductor needs more turns for L than
  for the flux: the power inductor's suggestion does not add these, so its tab can show "inductance not reachable" for such a case; fixed here, not there), then more until the gap reaches the minimum gap.
- S6 Fed-back losses are not in this tab (they enter on the loss tab); the currents are the ideal stage's, as for the other families' tab 3.

## 3. Not here

Powder cores and off-the-shelf parts for the SEPIC (ferrite only, maintainer's scope 2026-11-03); interleaved windings; the leakage inductance's own effect on the ripple split (E6 in `sepic_stage.md`).

## 4. Tests

`opd-core`: coupled swing equals V·t_on per turn (k = 1), separate suggestions pass their own checks, coupled has two windings with their own average currents, a low-current inductor gets the turns for L.
`opd-app`: tab draws for both arrangements, the smallest-core search leaves no problems, project round trip.
