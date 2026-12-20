# PFC LTspice export (slice 4, tab 9, part 2)

`opd-core::ltspice_pfc`, app `pfc_report.rs::pfc_ltspice_export`, button "Write LTspice files" on tab 9. Two .asc files
and a help page next to the project file, drawn with the flyback's sheet, symbols and drawing check (`ltspice.rs`). The
filter stages are drawn as the flyback's input block; the boost stage as the buck family's (`ltspice_ni.rs`).

## Circuit
AC source (sine, RMS = the line voltage of tab 2's plot, else Vac min) → LISN per line (50 Ω ∥ l_lisn) → tab 8 filter
(one or two stages: X, CM choke with its damping branch, DM inductance half per line, Y after the choke) → bridge (four
diodes, V_F = V_bridge/2 each) → film capacitor across RP/RN → boost inductor (Rser, R_CORE) → FET (VDMOS fitted to tab 4)
→ boost diode → bus bank (tab 5) → resistive load. R_S (tab 7) between RN and PGND carries the inductor current;
PGND is tied to earth only through R_BLEED (10 MΩ) and the bridge, so it swings with the line (as on a real board).

## Assumptions (for the manual)
- L1 Behavioural average-current control, the tab 7 values: the current amplifier is a current source
  (I_sense − I_ref)/R_CI into R_CZ + C_CZ ∥ C_CP (the op-amp type II gain Z_f/R_CI of tab 7), the PWM a sawtooth of V_m
  against its output (trailing edge).
- L2 Multiplier: I_ref = I_pk,full · (V_ea/V_ea,full) · v_rect/(√2·Vac), I_pk,full the tab 2 peak line current at the
  point (with the fed-back losses when tab 6 feeds back). Fixed line feed-forward (the point's Vac), not a V_rms² divider.
- L3 Open loop: the voltage loop is opened, V_ea held at V_ea,full × load. The bus drifts slowly when the losses differ.
- L4 Closed loop: the tab 7 gm amplifier with R_VZ + C_VZ and C_VP; the load steps from (1 − step) to the slider load
  at tstep (3 line cycles) and back at 2·tstep; the run lasts 4/f_cv after the step (0.08–0.5 s).
- L5 The closed-loop file's LISN inductance is 1 µH (parameter l_lisn), as the other families' closed loops; 50 µH for
  emissions.
- L6 Duty clamp D_MAX 98 % (GUESS); both amplifiers are clamped by a stiff current beyond their range (no wind-up):
  the current amplifier to 0..D_MAX·V_m, the voltage amplifier to 0..1.25·V_ea,full.
- L7 Inductor resistances from tab 6's losses at the point: Rser = P_cu/I_L,rms², R_CORE = <v_L²>/P_core with the
  per-period inductor voltage v (on) and V_out + V_f − v (off) averaged over the half cycle.
- L8 The multiplier's voltage input is low-passed (10 kΩ, C for F_VIN = 1 kHz). Found 2026-10-31: with the raw
  rectified rail the current loop fed the filter's LC resonance back (12 kHz for 330 µH + LISN against the 470 nF film
  capacitor, above the 6.6 kHz current crossover): at 90 V, 600 W the stage drew 360 W instead of 600 W (541 W without the
  filter, 613 W with an ideal sine reference). With the low-pass: 594 W, I_sense = I_ref to 0.1 %. Phase shift at 50 Hz
  2.9° (PF −0.1 %). Real controllers filter this input too.
- L9 Start values: bus at V_out, V_ea and the voltage amplifier's capacitor at the starting load's value, the current
  amplifier at 0.9·V_m; the first line cycle is a start-up transient (measure from the second).
- L10 No FRA: the loops are slow (voltage) or modulated by the line (current); tab 7's Bode plots are the reference.
- L11 Open loop: `.tran 0 {tstop} 0 {dtmax}` with dtmax = 10 n. LTspice's own step (no limit) under-resolves the 27 ns
  switching edges and invents high-frequency content: 20-40 dB too much differential level above 150 kHz. Traced
  2026-10-31 (runs on the two-stage 90 V sheet, 27 ms, last 5 ms, same FFT as below; baseline = no limit): `.options`
  compression off: no change; C_PAR to 1 fF: CM vanishes, DM unchanged (so not the common-mode path); max step 10 ns and 5 ns:
  agree to 1 dB. The closed loop keeps the free step (its run is already minutes long; it is not used for emissions).

## Checks (2026-10-31, LTspice 26.0.2, default test design 90-265 V, 400 V, 600 W, 65 kHz, filter 330 µH + 39 mH)
Open loop at 90 V, 2 cycles, second cycle: see L8.
Closed loop at 90 V (load 50 % → 100 % at 60 ms, back at 120 ms, 0.56 s, 647 s run time on the owner's machine): bus 400.0 V
at 50 % (V_ea 2.10 V); after the step a dip to 343 V (−14 %), full-load segment P_in 598 W, I_line 6.65 A RMS, PF 0.999,
V_ea 3.96 V; after the step down an overshoot to 431 V (+8 %); at the end 401.3 V, V_ea 2.10 V. The slow voltage loop (THD3
budget, tab 7) makes the large excursions: real controllers add fast over- and under-voltage comparators (not modelled).
NB (2026-10-31, short re-run, see pfc_control.md Open): 343 V and 431 V are the waveform's MIN / MAX, i.e. short spikes on
the bus; the loop's own dip is 374 V (−6.6 %, the cycle average after the step 374.5 V) and the bus 60 ms after the step
down is 412 V, both as tab 7's load-step model. Read loop excursions from cycle averages or samples, not MIN / MAX.

Checks 2026-10-31 (second round; open loop, 4 cycles, measured over the last cycle, same default design, `write_verification_sheets` and `print_tab8_levels` / `print_dm_transfer`, ignored tests in `ltspice_pfc.rs`):
- 265 V, 600 W, single stage: P_in 601 W, I_line 2.27 A RMS (peak 3.22 A, scale 3.234), PF 0.998. NB: with the neutral earthed, PGND swings between 0 and -(line peak) against earth (real for a bridge); read the bus as V(OUT,PGND), not V(OUT).
- 90 V, single stage: P_in 594 W, PF 0.9988. Emissions (V(MEAS_L), 20-period Hann windows, max over the cycle) against tab 8 total, dBuV RMS: 65 kHz 87.9 / 89.4, 130 kHz 61.4 / 61.0, 195 kHz 50.4 / 47.1, 260 kHz 42.6 / 39.6, 390 kHz 37.5 / 31.2, 455 kHz 34.2 / 28.4 (sim / tab 8): within 1.5 dB at the first two, +3 dB to 260 kHz, +6 dB above.
- 90 V, two stages (27 uH + 4.7 mH per stage, 2.2 nF / 1.1 nF Y): P_in 592 W, PF 0.9992. Emissions: 65 kHz and 130 kHz agree (115.5 / 118.4, 68.9 / 68.4) but from 195 kHz up the sim is 20-40 dB above tab 8 (64.7 / 44.1, 60.0 / 30.4, 51.2 / 14.2), nearly all differential in the LISN split. The filter itself is right: an AC run of the filter alone (1 A at the film capacitor node) gives the same DM transfer as `pfc_emi::dm_transfer` to 1 dB for both the single and the two-stage filter. So the excess comes in at the source side (CM current converted to DM by the half-wave bridge, or another path next to the converter that tab 8 does not model). TRACED the same day (L11): it was the LTspice time step, not the model or the filter. Re-run with a 10 ns maximum step (L, DM, CM; tab 8 total / DM / CM in brackets), 65 kHz to 455 kHz: L 115.2 63.4 42.5 31.4 26.5 20.2 14.8 (118.4 68.4 44.1 30.4 21.2 14.2 8.5); DM 115.4 66.7 38.6 17.8 5.9 −6.3 −15.1 (116.7 67.2 39.4 20.8 6.8 −4.7 −14.3); CM 82.1 59.4 44.3 32.0 26.7 20.2 14.8 (103.6 50.5 36.5 26.9 19.3 13.1 7.9). DM within 3 dB everywhere; total within 2 dB to 260 kHz, 5-6 dB above 325 kHz (the CM there is 5-8 dB above tab 8, as the flyback's damping branch costs, CONSISTENT), and 65 kHz CM is 21 dB below tab 8 (tab 8 adds |DM| + |CM|, a bound). Single stage at 10 ns: L 87.6 56.6 43.7 37.8 36.9 33.8 31.2 against tab 8 total 89.4 61.0 47.1 39.6 .. 31.2 28.4 (within 3 dB). The single-stage numbers listed above (4 lines up) were taken without the step limit.

Closed loop, two more cases (2026-10-31, same step as above: load 50 % to 100 % at 60 ms, back at 120 ms, 0.18 s run, `.meas` samples every 5 ms and per line cycle; prediction written first: the voltage plant does not depend on the line or the filter (D4), so the bus follows the tab 7 model, 374.7 V lowest and 412.7 V at 180 ms):
- Two-stage filter (27 µH + 4.7 mH per stage), 90 V (run 272 s): bus at 100 ms 373.2 V, 105 ms 375.0 V, 180 ms 411.6 V; V_ea 3.94 V at 120 ms; per cycle I_sense = I_ref to 0.3 % (0.446 / 0.446 at full load); P_in 599 W in the full-load cycle (bus still 374 V), line current 6.67 A RMS. MATCH, nothing from the filter shows in the loops.
- Single stage, 265 V (run 158 s): bus 375.4 V at 100 ms, 377.4 V at 120 ms, 411.1 V at 180 ms; I_sense = I_ref in every cycle (0.146 / 0.146 at full load); P_in 575 W, 2.18 A RMS. MATCH (model within 3 V at every sample; the 2·f_line ripple and the multiplier's slower V_ea ripple, ±0.2 V, sit on top).
MIN / MAX of the waveform were again spikes (342 / 431 V and 362 / 420 V): read cycle averages and samples.

## Not done
Swinging inductance (one fixed L); load step with the second stage at high line (the two cases above were taken one at a time).
