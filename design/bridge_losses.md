# Losses, efficiency and temperatures for the bridge family (tab 6, slice 5)

Code: `opd-core::bridge_budget` (model), `opd-app::bridge_losses_tab` (tab). Built 2026-11-01 (slice 5, step 6). Same method as the forward
family (`design/forward_losses.md`, E1-E11): collect every loss at one operating point, feed the losses the stage carries back into
its currents until they settle, and read the semiconductor temperatures from their thermal paths.

## 1. What it collects

| Group | From | Counted |
|---|---|---|
| Transformer | tab 3 (`bridge_transformer::evaluate`: core + copper) | once |
| Output inductor(s) | tab 3's choice (ferrite, powder or a part) at the output side | both inductors of a current doubler |
| Main FETs | tab 4: conduction, turn-on, turn-off, C_oss, diode recovery | each × the number of FETs (2 or 4) |
| Leakage clamp | tab 4 (push-pull) | each × 2 |
| Rectifiers | tab 4: the fitted diode or synchronous FET | each × the number of devices (2 or 4) |
| Capacitors (ESR) | tab 5: input, output, mid (both split capacitors of a half bridge) | |
| Gate drive | main FET gates; synchronous FET gates and controller | |

The stage is tab 2's as built (ratio and Lm of tab 3, mid capacitance of tab 5) at the output inductance tab 3's choice runs at. The
ambient is the transformer's (tab 3), else the inductor's, else the thermal settings' (L5). Temperatures: each main FET and each
rectifier device has a path (R_ja or heat sink, 125 °C limit by default); the transformer and inductor from their own thermal models.

## 2. Feedback (`budget_with`, `solve`, `extra_power`)

The stage carries a loss `p_extra` as an equivalent drop on the output inductor path (`bridge::operate_with`: a doubler's two units
split it). One pass computes the budget at that point; `p_extra_needed` is what the stage has to carry,

    needed = P_loss − P_diode drops (ideal, already in the stage) − P_gate drives − P_input-side

and the secant solve finds `p_extra = needed`. The input-side losses (L4) are only drawn from the source (`Point::add_input`): the cores
of the transformer and the inductors, C_oss and the main FETs' share of the diode recovery, the leakage clamp, the capacitor ESR. A table of
solved points over Vin and load (exact at Vin min / max full load and at the sliders) is what tabs 2 to 5 read as `spec.extra`.
`output_side_extra` moves the table to the unit's input voltage (and halves it for a current doubler) for the output inductor.

## 3. Assumptions

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| L1 | Every tab's loss model at the operating point is added up; the losses are stated per device and counted by number. | CONSISTENT | — |
| L2 | The transformer and inductors run at the temperature of their own thermal model; the semiconductors' junction temperatures come from their paths at the ambient. No coupling between parts. | CONSISTENT (as the forward's) | Parts heat each other in a real box. |
| L3 | The stage carries the losses that lose volt-seconds on the power path (conduction, switching, SR channel and body diode, winding copper) as an equivalent drop; the diode drops at the tab 1 Vf are already in it. | CONSISTENT | A synchronous rectifier loses less than the 0.5 V diode: the stage then carries a small negative amount (seen in the tests). |
| L4 | Losses that average no voltage across the power path (cores, C_oss and recovery charge, the leakage clamp, capacitor ESR) are only drawn from the source. | GUESS (as E11) | The duty and the currents are a little lower than if they were carried. |
| L5 | Starting thermal paths are guesses: free air 30 K/W, 125 °C limit; the user enters the real ones. | GUESS | — |
| L6 | Not included: input filter, controller supply, PCB copper and connectors, snubber losses beyond the clamp, the leakage energy of the bridges (body diodes clamp it, B10). | stated | Real efficiency a little lower. |
| L7 | With the losses fed back, tab 2's turns-ratio suggestion leaves room for what the stage carries at Vin min, full load (an added rectifier drop v_x = P_x/Iout), with a 1e-4 deadband so the suggestion and the losses settle. | CONSISTENT (as E10) | Without it the duty at Vin min would exceed the tab 1 maximum. |
| L8 | The current-sense resistor and the loop (tab 7) are not here yet; their loss joins the budget with tab 7. | stated | — |

## 4. Observations (36-60 V → 12 V / 20 A, 100 kHz, ETD49, synchronous rectifiers, made-up parts, 48 V full load)

Efficiency 88 % (full-bridge rectifier) to 94 % (full bridge, centre tap or doubler); push-pull about 90 % (the leakage clamp);
half bridge 92 % but its main FETs run at 177-267 °C at Vin 36 V: it carries twice the primary current, so at low input voltage and 240 W the
half bridge is the wrong choice. The synchronous rectifiers sit at 127-139 °C in free air at Vin min: they want a heat sink or more
parallel parts. The output inductor of a current doubler is counted twice.

## 5. Checks in code

`bridge_budget::tests`: the budget equals tab 4 + tab 5 at the same point (nine pairings), the feedback settles in a few passes and the
source delivers output + losses − gate drives (nine pairings, three points), the output-side table maps Vin and halves for a doubler,
the checks flag a hot rectifier and main FET. `opd-app bridge_losses_tab::tests`: `bridge_tab_6` (feedback solves, done, a hot main FET
flagged, thermal paths survive save and open), `bridge_tab_6_with_magnetics` (transformer and inductor in the budget, nine pairings, on an
ETD49 from the user's library), `render::tab_6_draws`.
