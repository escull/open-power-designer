# LTspice export of the forward family (tab 9, slice 3)

Code: `opd-core::ltspice_fwd` (the two schematics and their help page), `opd-app::fwd_report::fwd_ltspice_export`
(the values at the sliders' operating point), tab 9's "Write LTspice files" button. Built 2026-10-26 (slice 3, step
9b). The sheet, symbols, drawing check and text-overlap check are the flyback's (`ltspice.rs`); the input side
(source, LISNs, tab 8 filter, tab 5 input bank), the controller and the feedback are the buck family's
(`ltspice_ni.rs`: `input_block`, `controller`, `feedback`, `inductor_row`, made shareable for this; the buck family's
64 variant files are byte-identical before and after).

## 1. What is drawn

| Block | Single-switch | Two-switch | Active clamp |
|---|---|---|---|
| Primary | L_P = Lm (Rser = primary AC resistance), R_CORE_T across it | high-side FET M_HI, L_P from PTOP to DRAIN | as single-switch |
| Reset | L_R = k²·Lm (Rser), its dot opposite the primary's, from BUS to D_RST | D_RS1 (DRAIN → BUS), D_RS2 (PGND → PTOP) | C_CL from BUS to CLAMP, clamp FET M_CL from CLAMP to DRAIN |
| Main FET | M_MAIN, R_S in its source (current mode) | M_MAIN (low side) | M_MAIN |
| Secondary | L_S = Lm/n² (Rser), D_R or M_R along the top row, D_F or M_F to the secondary return | same | same |
| Output | L1 (Rser, R_CORE), the tab 5 output bank, R_LOAD, I_STEP (closed loop) | same | same |

Transformer: `K1 L_P L_S [L_R] 1`. The secondary return and chassis are SPICE ground 0 (as the flyback's: an earthed
output); the primary return is PGND, tied to 0 through the LISNs at DC.

Drivers: behavioural, one per FET on its own source: main (and high side) from Q; clamp FET complementary on DRAIN;
synchronous rectifier in phase on SEC, freewheeling FET complementary on 0. With a complementary FET the main FET
waits tdm (its dead time) after Q rises, and the open loop's Q is longer by tdm so the main FET's on-time is the app's
duty (V4).

Closed loop: the buck family's controller (current sense V(CSN,PGND)) and feedback, with B_ISO = V(OUT) feeding the
divider on the primary side (ideal isolator, G8).

## 2. Values (at the sliders' operating point, losses fed back when on)

- Windings: each winding's AC resistance from tab 3 (`WindingResult::rac`), 0 without a designed transformer.
- Transformer core loss as R_CORE_T = V²_rms / P_core across the primary, V²_rms = (Vin²·t_on + V_r²·t_reset)·f with
  V_r = Vin·t_on/t_reset (the reset voltage from the volt-seconds; the active clamp's is V_c over the off-time).
- Output inductor: as the buck family's export (copper / I_rms²; core loss across it from the ripple voltages).
- FETs: VDMOS cards fitted to the tab 4 values (`vdmos_card`), R_DS(on) × the hot factor; diodes D(Vfwd, Ron).
- Clamp capacitor: the tab 5 clamp bank as one capacitor (C × count, parallel ESR and ESL).
- Start values: V(OUT) = Vout, I(L1) = I_L,avg, V(CLAMP) = Vin + V_c; closed loop COMP, FB, EAC (EAO) as the buck's.

## 3. Assumptions (numbered; the help page refers to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| V1 | LTspice generic elements from the app's values; made-up and GUESS values stay so. | stated choice | Replace with vendor models (the `.lib` comment). |
| V2 | Coupled inductors with K = 1: no leakage inductance (F5), so no turn-off spike above the clamped drain voltage and no leakage energy into the clamp or reset path. | stated limitation | Add a series inductor on L_P (and a snubber or damping) to see the spike. |
| V3 | The secondary return is chassis (0); the isolation is not tested. | stated choice (as the flyback's) | A floating output needs a high-value resistor to 0 for SPICE. |
| V4 | Complementary FETs (clamp, synchronous freewheeling rectifier) with dead times; the main FET waits that time and the open loop's Q is longer by it. Synchronous rectifiers switched in step with Q (no diode emulation, no self-driven gates). | stated choice | At light load the synchronous rectifiers conduct negative current. |
| V5 | Isolated feedback as an ideal isolator (G8). | stated limitation | The optocoupler's CTR and pole change the loop. |
| V7 | (added 2026-10-26) The FRA measures against PGND (`refnode=PGND`): the divider and B_ISO sit on PGND, which moves against 0 across the LISNs; against 0 (LTspice's default) the measured gain was pulled towards 1 (active clamp 6.8 nF: "37.3 kHz, 24.8°" against 0, 20.7 kHz, 66.5° against PGND). The buck family's export had the same fault (fixed the same way); the flyback's take-over winding mode too. | CONFIRMED | — |
| V6 | LTspice compresses saved waveforms and counts `.meas` time from the `.tran` save start: both shifted or hid peaks in our first checks (§4). Plots are fine; for exact `.meas` add `.options plotwinsize=0` and measure from the save start (or save from 0). | CONFIRMED (seen in the runs) | Wrong `.meas` numbers, not wrong circuits. |

## 4. Checks against the app (LTspice 26.0.2, 36-75 V → 12 V / 4 A, 200 kHz, Vin 48 V)

Every stage × rectifier choice (diode, FET, diode + FET) × mode × amplifier (36 cases): LTspice turns both files into
netlists without complaint (test `every_variant_is_connected` checks the drawing; the netlist run was done by hand).

Test design (made-up parts, ideal stage), open loop at the app's duty:

| Stage | Output | Drain peak (app) | Clamp V_c (app) | Run time |
|---|---|---|---|---|
| single-switch | 11.78 V | 96.6 V (96.5 V) | | 2 s |
| two-switch | 11.71 V | 48.5 V (48.5 V) | | 2 s |
| active clamp | 11.81 V | 94.9 V (93.7 V) | 45.9 V (45.7 V) | 5 s |

(The ideal stage's duty with the circuit's resistances: a little under 12 V.)

The app's ETD29 designs (losses fed back, the app's parts), open loop at the app's duty: outputs 12.24 / 12.19 /
12.01 V (single / two-switch / active clamp), drain peaks 97.1 / 48.7 / 93.7 V (app 96.5 / 48.5 / 93.1 V), V_c 45.4 V
(app 45.1 V). The simulated stage loses slightly less than tab 6 counts (GUESS: the switching overlap, W2).

Closed loop (current mode, gm amplifier; the load steps from 50 % to 100 % at tstep): single- and two-switch
regulate at 12.002 V; the step dips the output 137 mV (ΔI/(2π·f_c·C) ≈ 130 mV) and it returns to 11.998 V.

### 4.1 Found: the active clamp oscillates in current mode (open item for tabs 5 and 7)

The active clamp in **current mode** does not settle: V_c swings between 0 and about 103 V, the duty between 0.37 and
0.57, the drain to 152 V, with a period of 80-90 µs (11-12.5 kHz), at 50 % and 100 % load, with the test design
(68 nF clamp) and the app's design (100 nF). The Lm–C_clamp resonance there is about 26 kHz, near the 19.5 kHz
crossover.

| Experiment (test design, current mode) | Result |
|---|---|
| clamp 68 nF (resonance 26 kHz) | oscillates, V_c 0-103 V |
| clamp 680 nF (8 kHz) | oscillates harder, duty 0-1 |
| clamp 6.8 nF (82 kHz, 4× the crossover) | stable: 12.001 V, V_c 43.9 V, drain 98.3 V (more clamp ripple) |
| app design, R_C 6.8 kΩ → 2.7 kΩ (crossover about 8 kHz) | still oscillates, slower (about 4 kHz) |
| same stage in **voltage mode** | stable: 12.000 V, V_c 46.3 V, drain 95 V |

Reading: the sensed switch current includes the magnetising current, which depends on the clamp's state, so in
current mode the clamp's slow dynamics enter the inner loop (TI SLUA702, UCC2897A: "The analysis revealed the zero
and poles of the peak current mode control active-clamp forward converter, which is critical for the design of the
active-clamp converter"; its control-to-current gain carries the clamp terms). Tab 7 leaves the clamp's dynamics out
(G3), so its margins are wrong for the active clamp in current mode. CONSISTENT (the experiments above; not derived).

**Loop gain against LTspice's FRA (refnode = PGND, test design, 48 V, current mode, gm amplifier):**

| Case | LTspice FRA | Model |
|---|---|---|
| single-switch | 19.1 kHz, 73.7° | 19.5 kHz, 73.1° |
| active clamp, 0.68 nF (resonance far above) | 19.9 kHz, 76.3° | (as without the clamp) |
| active clamp, 6.8 nF | 20.7 kHz, 66.5° | 25.5 kHz, 61° (with the inner loop, G11) |

Point by point the single-switch FRA matches the model to 40 kHz (e.g. 27.5 kHz: 0.75 at 66°, model 0.71 at 66°): the forward loop model is CONFIRMED. The active clamp at 6.8 nF matches below 20 kHz; above, the clamp's term (G11) has the right size but not the right phase.

Also seen in voltage mode: the 50 % → 100 % load step drives the duty to its limit for about 150 µs; V_c follows slowly
and the drain reaches 140 V before it recovers (about 1 ms). Active-clamp controllers limit this (a volt-second clamp
on the duty).

**After the guards (2026-10-26, G9, G10 of `design/forward_control.md`):** the app's active clamp now starts in voltage
mode with a 70 % duty limit and a volt-second clamp (the LTspice controller has it too: `min(D_max, D_max·Vin_min/V(BUS))`).
The app's ETD29 design in LTspice: steady 12.00 V, V_c 44.5-45 V, drain 93 V; the load step's duty stops at 0.525
(= 25.2 V / 48 V), the drain peaks at 103.7 V (the check: 101 V) and the output dips to 11.55 V, settling in about
0.5 ms. Open item A: the clamp's dynamics in tab 7's model (then current mode can be checked too).

A measuring note: V(Q) and the other controller nodes are referred to PGND, which moves against chassis (0) across the
LISNs during the load step (up to 0.9 V here): measure them as V(Q,PGND).

## 5. Checks in code

- `ltspice_fwd::tests::every_variant_is_connected`: 36 cases, both files: the drawing check (no loose wire ends,
  every pin on its net), every V(...) node labelled, each stage's own parts present.
- `every_variant_reads_clearly`: no text overlaps.
- `opd-app fwd_report::tests::report_for_each_forward` / `report_with_magnetics`: the app's export draws cleanly,
  carries the transformer's winding resistances and core loss.

## 6. Emissions need a maximum time step (2026-10-31)
The open-loop `.tran` is `0 {tstop} 0 {dtmax}`, dtmax = a third of the drive's faster edge (3.0 ns here; see
`ni_ltspice.md`). Single-switch test case above (Vin 48 V, filter 100 µH + 1 mH, CISPR 32 B, last 600 µs, ignored test
`print_forward_emission_levels`), dBuV RMS per line at 200 kHz × 1..7:

| Run | DM | CM |
|---|---|---|
| tab 8 | 50.8 26.9 −0.1 2.0 −6.8 −25.8 −19.9 | 49.2 38.0 −1.9 26.8 22.3 −7.7 17.4 |
| free step | 50.6 26.3 −0.9 2.3 −3.2 −10.2 −7.0 | 53.2 41.2 10.7 30.1 24.5 7.7 20.4 |
| with dtmax | 50.7 26.6 −0.1 2.1 −7.4 −25.2 −19.9 | 53.2 41.2 8.3 30.1 24.8 4.8 20.5 |

DM within 1 dB of tab 8 with the limit (CONFIRMED for this case), 4-18 dB too high at 1.0-1.4 MHz without. CM is 3-12 dB above
tab 8 (damping branch, CONSISTENT). The run takes 6 s.
