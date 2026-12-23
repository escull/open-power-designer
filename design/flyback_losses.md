# Design note: losses and thermal (tab 6 "Losses & thermal")

Status: built 2026-10-22, maintainer to review. A whole-converter budget. Code: `opd-core/src/budget.rs` (model), `opd-app/src/losses_tab.rs` (tab 6).

## 1. What is collected (at the slider's operating point, as-built power stage)
| Part | Items | From |
|---|---|---|
| Transformer | core (hysteresis + eddy), copper per winding, at the transformer's own temperature | `magnetics::evaluate` (tab 3) |
| Main FET | conduction, turn-on, turn-off, C_oss | `switching::evaluate` (tab 4) |
| Clamp | RCD resistor (leakage energy × V_c/(V_c − V_R)) | tab 4 |
| Gate drive | Qg·VGS·f (in the controller, taken from the supply) | tab 4 |
| Output rectifiers | per output, the fitted diode or SR (device loss; SR drive + controller under Gate drive) | `rectifier::loss` (tab 4) |
| Capacitors | I²·ESR per bank (switching harmonics + bulk line ripple) | `capacitors::evaluate` (tab 5) |

Efficiency η = P_out / (P_out + Σ losses).

## 1a. Losses fed back into the currents (2026-10-23, on by default, tick box on tab 6)
All input power flows through the FET and (except the FET's own losses) the transformer, so the stage
must process outputs + drops + losses. The power stage takes an extra power P_x on top of
Σ (Vout + Vf)·I (`flyback::operate_with`): the primary current carries it (Vin·I_avg = P_in exactly, in
CCM and DCM), each secondary still delivers its own load current on average (same off-time shape, scaled
to its load). P_x = all losses − the Vf·I_avg drops (already in the ideal stage) − the input capacitors
(fed from the source, not through the FET). With a diode the rectifier loss equals Vf·I_avg and cancels;
an SR's lower loss makes its share negative (the drop in the turns ratio is larger than the real one).
P_x depends on the currents, so it is solved: P_x = L(P_x) by one substitution and secant steps
(`budget::solve`, 3-5 budget passes, tolerance 1 µW per W). The app solves it at Vin min / max full load
and at the sliders exactly, and on a grid (7 input voltages, finer at low Vin; 8 loads, 1-100 %) for the
sweep plots (bilinear); the result rides on the power stage (`Spec::extra`), so every tab, plot and check
uses the larger currents. It is solved again only after an edit (≈ 150 ms in the debug build; a slider
move re-solves only its point, ≈ 3 ms). Kept ideal on purpose: the transformer suggestions (turns, wires,
gap: they would chase their own losses) and the clamp resistor (sized on the ideal peak current; its
voltage and loss at the real peak follow). Not modelled: the IR drops lengthening the on-time (CCM duty),
the efficiency of an auxiliary winding supply. A point that does not settle (e.g. thermal runaway)
keeps the ideal currents and is reported (NoLossBalance).
Default design, 85 V full load: one pass 13.64 W, η 81.0 %; fed back 16.13 W, η 78.3 % (11.16 W carried
on top; FET T_j 129 → 160 °C, transformer 81 → 91 °C). CONFIRMED by the app test
`feedback_with_the_default_design` (balance within 1e-4 of P_out).

## 2. Temperatures
Transformer: from tab 3 (its own Rth and ambient). FET and each rectifier: T_j = T_a + P·R_th,ja with
user R_th (junction to ambient incl. heatsink) and T_j limits. Ambient = the transformer build's ambient
(one ambient for the design), or a tab 6 value when there is no transformer. Defaults (GUESS, a small
heatsink): 30 K/W, 125 °C. The FET's R_DS(on) hot factor (tab 4) is not yet tied to this T_j.
Checks: FET or rectifier T_j above its limit at Vin min / max, full load.

## 3. Not included yet (shown on the tab)
Input bridge and EMI filter (DC input so far), controller supply, current-sense
resistor, rectifier snubbers, SR body-diode recovery, R_DS(on) from T_j.

## 4. First result (2026-10-22, app defaults: ETD34 split, made-up 800 V FET, k = 2, estimated leakage)
At 85 V, full load: P_out 58.1 W, losses 11.2 W (transformer 2.32 W, FET 2.97 W, clamp 3.08 W,
rectifiers 2.80 W, gate drive 24 mW), η = 83.9 %. η rises to ≈ 88 % at high line; against load it
peaks near 87 % at about a third of full load. Problems: FET T_j 129 °C (limit 125 °C, 30 K/W) and the
transformer 1 K over its allowed rise.

## Thermal paths (2026-10-24, maintainer's review T1 / T2; `budget::Path`, `budget::Mount`)
Each semiconductor (the main FET, every output rectifier on its own) has a mount: free air (junction to
ambient), heatsink (junction to case + case to sink + sink to ambient) or cold wall (junction to case + case to
sink, to a wall at its own temperature), and its junction limit. Tab 6 shows loss, junction and case temperature
and limit per part, the rectifier losses by kind (conduction, dead times, recovery, SR drive), and a pad
calculator for the case-to-sink step (thickness / (conductivity × area)). Starting values GUESS: free air 30 K/W,
125 °C; heatsink and cold wall start from 1 + 0.5 + 10 K/W and a 60 °C wall. Project files from before keep
their single values as free-air paths (one shared by every rectifier). Not modelled: a heatsink shared by
several parts, airflow.
