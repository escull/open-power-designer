# Capacitors for the bridge family (tab 5, slice 5)

Code: `opd-core::bridge_capacitors` (model), `opd-app::bridge_caps_tab` (tab). Built 2026-11-01 (slice 5, step 5). Same method as the
forward family (`design/forward_capacitors.md`) and the buck family (`design/ni_capacitors.md`, A1-A9): each bank is a set of
parallel parts, the current shared over the harmonics of the real waveform, the ripple from the bank's impedance without the ESL edge
spikes, and what the design needs (capacitance from the charge swing, ESR from the current swing). Power stage: `design/bridge_stage.md`.

## 1. Banks

| Bank | Present | Current (AC part) | DC voltage | Ripple limit (default) |
|---|---|---|---|---|
| Input | always | node current from the source side (C1) | Vin max | 2 % of Vin min |
| Output | always | output inductor current(s) (C2) | Vout | 1 % of Vout |
| Split capacitor | half bridge (one table = one of the two identical capacitors) | half the primary current (C3) | Vin/2 + ½ ripple | 5 % of Vin min / 2 (C4) |
| Blocking capacitor | full bridge when tab 2 has one | the primary current (C3) | bias of a pulse mismatch + ½ ripple | 5 % of Vin min (C4) |

## 2. Currents (`bridge_capacitors::traces`)

With the primary current in a pulse ramping from i0 = lo/n − I_m/2 to i1 = hi/n + I_m/2 (lo, hi the output inductor's ends, 0 to peak in
DCM; the second pulse mirrors it):
- input node: the ramp in both pulses (push-pull, full bridge) or in the first pulse only (half bridge: the lower switch's pulse draws
  from the split capacitors, not the source);
- mid: the signed primary current (blocking capacitor) or half of it (each split capacitor), pulse A positive, pulse B negative;
- output: the stage's output inductor current(s) over one period (`bridge::trace`; the doubler's two inductors summed).

The AC RMS of the input trace equals the stage's `i_cin_rms` and the output trace's the stage's `i_cout_rms` (tests, CCM and DCM, nine pairings).

## 3. Feedback to the stage

The mid bank's capacitance replaces tab 2's `c_split` (half bridge) or `c_block` (full bridge, when it has one) in `bridge_built`, so the
stage's mid-point ripple figures (B12) follow tab 5. The full bridge's blocking capacitor is added or removed on tab 2.

## 4. Assumptions

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| C1 | The source supplies only the average of the node current; the input bank takes the rest. | CONSISTENT (as A1) | A real source and filter share it (tab 8). |
| C2 | The load draws a constant current; the output bank takes the AC part of the inductor current(s). | CONSISTENT (as A2) | A load step needs more (C7). |
| C3 | The half bridge's two split capacitors are identical and share the primary current equally (the source is an AC short for the current); the bank table is one of them. | CONSISTENT | Unequal capacitors move the mid-point. |
| C4 | The mid-point ripple limit is a share of the voltage it holds; the ripple unbalances the pulses' volt-seconds, so keep it small (default 5 %). | GUESS (rule) | The flux bias grows with the ripple; tab 3's DC bias check is for the mismatch input only. |
| C5 | The ripple is from ESR and C of the bank, no ESL spikes; ceramics enter at the capacitance they keep at their DC bias. | CONSISTENT | As the other families. |
| C6 | The full bridge's blocking capacitor holds only the bias and the ripple, so its rating floor is the film part's 50 V. | GUESS | A real part is chosen for the AC current and the loop's resonance with Lm. |
| C7 | Not modelled: leakage-current steps, ceramic loss with bias and temperature, ageing, load step, resonance of the blocking capacitor with the magnetising inductance. | stated | — |
| C8 | Starting parts are typical, sized to twice what the limits need (ceramic 4.7 µF at the input, a polymer and 22 µF ceramics at the output, one film part for the mid bank). | GUESS (placeholders) | Replace with datasheet values. |

## 5. Checks (Vin min and max, full load)

Empty bank; DC voltage above the derated rating; ripple above the limit; a part's RMS current above its rating.

## 6. Checks in code

`bridge_capacitors::tests`: traces match the stage's capacitor currents (nine pairings, CCM and DCM), the mid bank carries the primary
current (a split capacitor half of it), a pure-capacitance mid bank of the needed value meets its limit, the starting banks pass in all
nine pairings, the checks fire. `opd-app bridge_caps_tab::tests::bridge_tab_5` (the three primaries: done, a 50 V rating flagged, the
mid capacitance reaches the stage, the banks survive save and open), `render::tab_5_draws` (headless).
