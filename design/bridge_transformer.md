# Bridge transformer and output inductor(s) (tab 3, slice 5)

Code: `opd-core::bridge_transformer` (model), `opd-app::xfmr_bridge_tab` (tab 3: the transformer on top, the output inductor
below). Built 2026-11-01 (slice 5, step 3). Power stage: `design/bridge_stage.md` (B1-B14). Same layout as the forward's tab 3
(`design/forward_transformer.md`): core / material library, core-loss fit with the eddy term, wires with layers and FR,
insulation kinds, Rth and the temperature loop are the transformer model's. The output inductor is the buck family's three
choices (ferrite core, powder toroid, off-the-shelf part) at the secondary side.

## 1. What it does

On a library core the transformer gets a primary N1 and a secondary N2 (no reset winding). The tab suggests turns, wires and the
flux limit, checks the flux, window, duty, dead time and temperature at Vin min and max (full load), and feeds the ratio as built
(N1/N2) and the magnetising inductance from the core (Lm) back to the stage, so every result on tab 3 is for the transformer as
built. `bridge_built()` is tab 2's spec with those two replaced.

N1 is ONE primary half for the push-pull (V_p across one half) and the whole primary for the half and full bridge; N2 is one half
of a centre-tapped secondary, else the whole secondary: the stage's n = N1/N2 (B2).

## 2. Flux

Alternating pulses of ±V_p for t_on drive the flux both ways around zero (as the forward's active clamp):

    λ = V_p·t_on                  (= n·(Vout + Vf_unit)·T/2 in CCM, at any input and for every primary)
    ΔB = λ/(N1·Ae)                (swing, for the core loss: b_ac = ΔB/2)
    B_pk = (λ/2 + Lm·I_dc)/(N1·Amin)

I_dc is the bias current of a pulse mismatch (B11 of the stage note): 0 where a capacitor blocks it. Lm·I_dc/(N1·Amin) is the
bias flux, linear in the ungapped core (T4).

## 3. Flux limit and turns

The B peak limit is the lower of 80 % of Bsat at ambient + allowed rise and the peak flux whose swing gives a core loss equal to the
budget (the lower of k·Pout, k default 5 %, and ½·ΔT_max/Rth): B_loss = b_ac·Ae/Amin. Turns:

    λ_max = max over Vin min / max, full load, of V_p·t_on
    N1_flux = ⌈λ_max / (2·B_lim·Amin)⌉
    N2(N1) = ⌈N1/n⌉              (the ratio as built is at most n: the duty at Vin min stays at or below the one n was set for)
    N1 = the first count in N1_flux … N1_flux + max(N1_flux/2, 2) with N1/N2(N1) ≥ 0.98·n, else the count there with the largest ratio

No gap is suggested. The bias flux is not in the suggestion (it grows with N1 and cannot be cured by turns): the check reports it.

## 4. Windings

Series half-windings (the push-pull primary, the centre-tapped secondary) never carry current together. They are wound as pairs
(bifilar): the layers, the height and the DC resistance are those of `halves × N` turns, each half carrying its own current
(`bridge_transformer::wires`), so the losses add up exactly for DC. Build order P (½P), S (½P) as the other transformers. The
primary and secondary MMFs cancel (ideal sharing). Currents from the stage at the operating point: the primary half's, the
secondary section's. Temperature: T = Ta + (P_core(T) + P_cu(T))·Rth, Rth = 30.5e-3·Ve^−0.54, fixed-point iteration.

The "Smallest core that fits" search judges balanced pulses (mismatch 0): a mismatch's DC bias is removed by a gap, a blocking
capacitor or current-mode control, not by a bigger core.

## 5. Output inductor(s)

`ni_spec_ideal()` for the bridge family is `bridge_built().unit_spec()`: a buck fed from the secondary voltage less the conduction
drops with the ratio as built, at the unit's frequency (2·f_sw for the centre tap and full-bridge rectifier, f_sw for the current
doubler) and current (Iout, or Iout/2 for each doubler inductor). `out_l`, `out_vin`, `real_vin(_text)` and `set_out_l` map to the
bridge. The current doubler needs two identical inductors; the tab designs one and says to build two.

## 6. Checks (`bridge_transformer::check`, Vin min and max, full load, as built)

Two windings; loss fit present and covering f; the secondary reaches the output with a pulse under half a period; the dead time
fits (B9); the duty is at most the tab 1 maximum; the magnetising current is not too large for the load current (B8); every wire fits
the breadth; the build fits the window height; B_pk ≤ Bsat(T) and ≤ the limit (with the bias); thermal equilibrium and the rise; a solid (non-litz) wire at the 3 mm end of the suggestion's scan is reported (T10).

## 7. Assumptions (the tabs refer to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| T1 | Turns from the ideal stage's volt-seconds at full load, Vin min / max; no transient (a load step can hold D_max at any input for a few periods); no fed-back losses yet (tab 6). | stated | A step at high input can push the flux above the limit: soft duty limit or volt-second clamp. |
| T2 | Core loss from the sine-wave fit at b_ac = ΔB/2 for the trapezoid-like waveform; no duty correction (iGSE). | CONSISTENT (as all the models here) | At short pulses (low duty) the loss is higher than shown. |
| T3 | Flux symmetric around zero for balanced pulses; no remanence. | CONSISTENT | A core with a large remanence and an unbalanced start-up can walk to one side. |
| T4 | The bias flux is Lm·I_dc/(N1·Amin), linear in the core; I_dc from the stage's pulse mismatch and loop resistance (B11). | GUESS (a real core's µ falls as it saturates: the bias current grows faster than linear) | Pessimistic below saturation, optimistic above it. |
| T5 | No gap suggested; Lm from µi with no tolerance. | CONSISTENT | Ferrite µi is ±25 %: the magnetising current with it. |
| T6 | N2 rounds up; N1 grows up to 1.5× (or +2) until N1/N2 is within 2 % of n. | GUESS (rule) | With few turns the ratio is coarse (3:3 for n = 1.2): the duty at Vin min falls. |
| T7 | Half-windings are wound in pairs; loss, layers and height from `halves × N` turns with the half's own current. | GUESS | A non-bifilar build (the two halves in separate layers) has the same DC loss and the same height but a different FR. |
| T8 | Rth and the temperature loop of the transformer model (fully wound, natural convection; core and windings at one temperature). | CONSISTENT (the flyback's) | As the flyback. |
| T10 | The wire suggestion scans solid diameters 0.05-3.0 mm per strand count. A winding that ends at 3.0 mm (e.g. 20 A in 2 turns at 100 kHz: the starter case's secondary) is a scan limit, not a design: skin and proximity make one thicker wire useless, more strands or litz are the answer. `check` reports it (`WireAtScanLimit`), the suggestion is not changed (strands stay the user's, as in the other transformer tabs). Added 2026-11-02. | stated | The suggested wire for such a winding is not a build. |
| T9 | The output inductor runs at the unit's input with the ratio as built, for tab 2's L; the doubler's two inductors are identical and the tab designs one. | stated | — |

Not modelled yet: leakage inductance of the build (B10 uses tab 2's value; the winding model's estimate will feed tab 4), the
interleaving ripple cancellation of the doubler's two inductors on the output capacitor (stage note B7), a centre-tapped winding's
cross-regulation.

## 8. Checks in code

- `bridge_transformer::tests`: the suggestion meets the limit for all nine pairings and rounds N2 up; volt-seconds follow
  n·(Vout + Vf)·T/2 for every primary; halves are wound as pairs and the losses add up; the bias adds Lm·I_dc/(N1·Amin) to the peak
  and a full-bridge blocking capacitor removes it; the checks fire (too few turns, one secondary turn fewer, a missing winding).
- `opd-app xfmr_bridge_tab::tests::bridge_tab_3` (all nine pairings on an ETD39 from the user's library, skipped without it): the
  ratio as built is at most tab 2's, the output inductor sees the unit voltage as built, the corners map back to Vin min / max, tab 3
  is started, the transformer survives save and open. `render::tab_3_draws`: draws headless in each inductor choice.

On the starter 36-60 V → 12 V / 20 A, 100 kHz case an ETD39 runs 43-61 K above ambient in all nine pairings (allowed 40 K): the
"too hot" check fires, as it should for 240 W on that size. Not yet seen on screen.

## T10. Leakage inductance estimate (2026-11-05)
`bridge_transformer::leakage(spec, build)`: the energy in the field between the windings, L = μ0·MLT/b · ∫ m(x)² dx, referred to the conducting primary (one half for the push-pull, whose bifilar pair conducts
one half at a time, so the MMF is that of the half's turns). m is the MMF per primary ampere in turns: from `magnetics::sections` (primary, secondary, outer primary half when split), rising linearly across each section
(h·(m0² + m0·m1 + m1²)/3 for a section of height h = layers × wire outer diameter) and constant across the insulation between sections (`build.insulation`·m²). MLT = the core's mean turn length, b = the winding breadth.
Assumptions (GUESS-level, a textbook estimate): layer-wound, uniform field along the breadth, no edge effects, no gaps between turns or interleaved insulation beyond one layer between sections; the doubler and
full-bridge rectifier have the whole secondary, the centre tap's halves are wound as a bifilar pair (their layers count both, the field profile does not). A split (sandwiched) primary gives about a quarter (test).
Typical result at the 48 V / 20 A test design on an ETD39: 0.57 µH centre tap, 0.26 µH full-bridge rectifier. Tab 3 shows it; for the phase-shifted bridge it also shows the resonant inductor to add to reach Lk (tab 2),
and flags a leakage more than 20 % above Lk. The LTspice export still draws Lk as one series inductor with K = 1 (the transformer's leakage is part of it, not added).
