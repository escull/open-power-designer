# LTspice export of the bridge family (tab 9, slice 5)

Code: `opd-core::ltspice_bridge` (the two schematics and their help page), `opd-app::bridge_report::bridge_ltspice_export` (the values at
the sliders' operating point), tab 9's "Write LTspice files" button. Built 2026-11-01 (slice 5, step 9b). The sheet, symbols, drawing
check and text-overlap check are the flyback's (`ltspice.rs`); the input side (source, LISNs, tab 8 filter, tab 5 input bank), the
controller and the feedback are the buck family's (`ltspice_ni.rs`); the rectifier record and `comp_at` are the forward's
(`ltspice_fwd.rs`).

## 1. What is drawn

| Block | Push-pull | Half bridge | Full bridge |
|---|---|---|---|
| Primary | L_P1 (BUS to DA), L_P2 (DB to BUS, wound the other way), each Lm, Rser = one half's AC resistance; leakage L_LK1, L_LK2 in series (tab 2's `l_leak`) | L_P from the leg's switch node SW to MID | L_P from SWA to SWB, through C_BLK when tab 2 has the blocking capacitor |
| Switches | M_A, M_B (drains DA, DB, sources to the sense node) | M_HI (BUS to SW), M_LO (SW to the return) | M_HA, M_LA (leg A), M_HB, M_LB (leg B); pulse A = M_HA + M_LB, pulse B = M_HB + M_LA |
| Extras | RCD clamp across each switch (D_CL, C_CL, R_CL) when tab 4's clamp acts; core loss R_CORE_T across L_P1 | split capacitors C_SP1 (BUS to MID), C_SP2 (MID to the return) | blocking capacitor C_BLK |
| Sense | R_S from the common sources (CSN) to PGND (current mode) | R_S from CSN to PGND; the lower split capacitor returns to CSN too | R_S from the low sides' common sources |

| Secondary | Drawn |
|---|---|
| Centre tap | L_S1, L_S2 stacked, centre tap to the secondary return (0); D_R1 (SA to FW), D_R2 (SB to FW) |
| Full-bridge rectifier | L_S; D_R1, D_R2 high side (SA, SB to FW), D_R3, D_R4 from 0 up to SA and SB |
| Current doubler | L_S; D_R1 from 0 to SA, D_R2 from 0 to SB; inductors L1 (SA to OUT) and L2 (SB to OUT) |

Diodes become VDMOS cards (M_R1…M_R4) fitted to the tab 4 synchronous part when tab 4 chooses synchronous rectifiers. Output: L1 (L2),
the tab 5 output bank, R_LOAD, I_STEP (closed loop). Transformer: `K1 <primaries> <secondaries> 1`; the secondary return and chassis
are SPICE ground 0, the primary return PGND, tied through the LISNs.

Gate drive: behavioural drivers, one per FET on its own source (high-side FETs on their switch node). Open loop: two pulse sources V_QA
(at 0) and V_QB (half a period later), each `duty·T + tdm − 5 ns` long. Closed loop: the buck family's controller clocked at 2·f_sw
(its pulse every half period), its Q steered to QA or QB by a phase signal PH (low in the first half period, high in the second).
Synchronous rectifiers are on whenever the opposite pulse is not (centre tap, bridge: SA and SB rectifiers off during pulse B and A;
doubler: the rectifier at SA off during pulse A), turning on `dead` after it ends; the main FETs wait `tdm` = `dead` after Q rises.

## 2. Values (at the sliders' operating point, losses fed back when on)

- Windings: each half-winding's AC resistance (tab 3's result for the halves wound as pairs, divided by the number of halves); 0 without
  a designed transformer. Core loss as R_CORE_T = V²_rms / P_core with V_rms² = V_p²·2·t_on·f_sw (two pulses of ±V_p per period).
- Output inductor: as the buck family's export (copper / I_rms², core loss across it from the ripple voltages at the unit's frequency),
  one per inductor of the doubler.
- FETs: VDMOS cards fitted to the tab 4 values (`vdmos_card`), R_DS(on) × the hot factor; diodes D(Vfwd, Ron).
- Push-pull clamp: R_CL = V_c² / P_clamp, C_CL = P_clamp / (f_sw · 5 % · V_c²) (5 % ripple), both from tab 4's clamp level and loss.
- Start values: V(OUT) = Vout, I(L1) (I(L2)) = the inductor's average current, the half bridge's V(MID) = Vin/2, the clamp capacitors at V_c;
  closed loop COMP, FB, EAC (EAO) as the buck's.

## 3. Assumptions

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| S1 | LTspice generic elements from the app's values; made-up and GUESS values stay so. | stated choice | Replace with vendor models (the `.lib` comment). |
| S2 | Coupled inductors with K = 1. Only the push-pull has leakage (tab 2's `l_leak`, a series inductor in each primary half). The bridges' turn-off spike is clamped by the switches' body diodes in the model and has no leakage. | stated limitation | Add a series inductor in the primary lead to see a bridge's ringing. |
| S3 | The push-pull's drain capacitance is the FET model's (Coss); tab 2's node capacitance is not drawn. The clamp is sized from tab 4's level and loss, so its resistor takes tab 4's power only if the simulated leakage energy equals tab 4's formula's. | stated | See §4: the simulated spike is lower; the clamp settles near 2·Vin. |
| S4 | Synchronous rectifiers are driven in step with the pulses (off during the opposite pulse, on otherwise, after a dead time); no diode emulation, no self-driven gates. The main FETs wait the rectifiers' dead time. | stated choice | At light load the synchronous rectifiers conduct negative current. |
| S5 | Isolated feedback as an ideal isolator (as the forward's G8). | stated limitation | The optocoupler's CTR and pole change the loop. |
| S6 | The sense resistor is in the common return, in series with both pulses. In the half bridge the lower split capacitor returns through it as well; tab 6 now counts both pulses in every variant (H8, fixed 2026-11-02), as the schematic's resistor does. In a real half bridge the pulse through the upper switch splits between the two split capacitors, so the shunt sees about half of it: the count is conservative. | CONSISTENT (tab 7 assumes both pulses are sensed) | The half bridge's sense loss is slightly overstated (up to 1.25 vs 2 pulses). |
| S7 | The controller runs at 2·f_sw; its largest duty per pulse is twice tab 7's per-switch limit (at most 0.98). A doubler's voltage-mode ramp is halved so that the duty seen by the plant (the unit's duty over its own period) matches tab 7's equivalent buck. | CONSISTENT | A controller with a fixed dead time differs near the limit. |
| S8 | Winding resistances and the core loss are those of the stage at the sliders' operating point. | stated | — |
| S9 | The secondary return is chassis (0); isolation is not tested. | stated choice | A floating output needs a high-value resistor to 0 for SPICE. |

## 4. Checks against the app (LTspice 26.0.2, 36-60 V → 12 V / 20 A, 100 kHz, Vin 48 V, made-up parts, ideal-stage duty)

Open loop at the app's duty, diode rectifiers, current mode, last 20 % of 3 ms (one run at a time, 20-170 s each):

| Primary / secondary | V(OUT) | Switch-node peak | Primary peak current |
|---|---|---|---|
| push-pull / centre tap | 11.25 V | 96.4 V (clamp acting) | 8.2 A |
| push-pull / bridge rectifier | 11.07 V | 96.3 V | 8.4 A |
| push-pull / doubler | 11.30 V | 96.3 V | 8.4 A |
| half bridge / centre tap | 10.94 V | 49.4 V | 17.9 A |
| half bridge / bridge rectifier | 10.79 V | 49.6 V | 18.3 A |
| half bridge / doubler | 11.01 V | 49.2 V | 18.4 A |
| full bridge / centre tap | 11.46 V | 48.0 V | 8.7 A |
| full bridge / bridge rectifier | 11.29 V | 47.9 V | 8.9 A |
| full bridge / doubler | 11.52 V | 48.0 V | 8.9 A |

The outputs sit below 12 V because the app's duty is the ideal stage's and the circuit carries the test parts' resistances (the app's
own point has the losses fed back). The half bridge's mid-point averages 24.0 V (Vin/2) and its primary current is twice the others'
(CONFIRMED, as tab 4). The doubler's inductor current is half of the others' (9.2 A each). Synchronous rectifiers (push-pull / centre
tap, push-pull / bridge, full bridge / doubler): 11.70 / 11.95 / 11.85 V. All run without a convergence message.

Push-pull clamp: without the clamp the drain spikes to 428 V (tab 2's formula gives 595 V with its node capacitance); with it the drain
peaks at 96-104 V and the clamp capacitor settles near 2·Vin. The clamp resistor is sized for tab 4's level and loss, but the simulated
leakage energy is lower (the current also commutates into the other half's body diode), so the clamp holds far below tab 4's V_c
(CONSISTENT; S3).

Closed loop (current mode, gm amplifier unless stated; the load steps from 50 % to 100 % at tset, then back):

| Primary / secondary | Steady output | Dip at the step | Q duty |
|---|---|---|---|
| push-pull / centre tap | 11.999 V | 11.98 V | 0.72 (QA = QB = 0.361: balanced) |
| half bridge / doubler, voltage mode | 12.03 V | 11.90 V | |
| full bridge / bridge rectifier | 11.98 V | 11.85 V | 0.77 |

All 18 closed-loop files (3 primaries × 3 secondaries × diode / synchronous, current mode, Vin 48 V, full load, last part of the run,
window 4.5-5.9 ms; the runs end at about 6.6 ms, reason not found, so the load step back at 6 ms is mostly outside them) regulate:
V(OUT) 11.993-12.004 V in every file, no convergence message. Output ripple (p-p) 17-145 mV in all but two half-bridge files; primary
peak 4.1-11 A on push-pull and full bridge (the sync current-doubler full bridge 11 A, the others 4-7 A), switch-node peak 102 V on the
push-pull (clamp acting), 48-50 V on the others.

**Half bridge, current mode: the mid-point does not settle (found 2026-11-02, open).** The three half-bridge files with synchronous
rectifiers show 1.05 V / 1.16 V p-p on V(OUT) and a primary peak of 26-27 A (the diode versions: 0.03-0.07 V, 8-9 A) for centre tap and
doubler; the bridge-rectifier one is calm (0.07 V, 18.6 A). In the worst file (centre tap, sync) V(MID), which should sit at Vin/2 = 24 V, averages
18, 28, 17, 23, 25, 33, 29 and 26 V in half-millisecond windows from 0.5 ms to 5.9 ms, the primary peak runs 17-50 A and the output
ripple 0.4-1.3 V p-p: a slow oscillation of the split-capacitor mid-point with the loop closed (the LISN inductors are 10 nH here,
so it is not §4.1's ring). The diode files' mid-point averages 32.8 V (also off Vin/2, with little ripple), the sync bridge-rectifier
one 16.9 V. The earlier voltage-mode half bridge / doubler run was clean. GUESS (not tested): peak-current-mode control gives
no restoring action on the split-capacitor imbalance, which is the usual reason half bridges with current mode carry a balancing
measure; with synchronous rectifiers there is no diode to stop the secondary current reversing. This is a property of the exported
test circuit (and of tab 7's assumption that the mid-point is at Vin/2), not yet of the app's numbers. To do: try voltage mode on the
same files, then a series blocking capacitor or a mid-point balance term; until then the half-bridge closed-loop file is
trustworthy in voltage mode only.

Found on the way: the buck family's controller blocks read the netlist parameter `tsw` as their clock period. With `tsw` the switching
period the controller pulsed once per period (output 8.6 V, then 3 V); in the closed-loop file `tsw` is now half a switching period and
the phase signal uses `2*tsw` (S7). Also: `q` is a reserved name in `.meas`.

Not checked: loop gain against the FRA for the bridge (tab 7's model for the forward was checked that way); the load-step overshoot
(12.45 V on the push-pull at the step back); the half bridge's open-loop output "ripple" (see §4.1); the half bridge's current-mode
mid-point (above). All 36 files (18 open loop, 18 closed loop) have been simulated once.

### 4.1 The half bridge's slow open-loop ring (2026-11-02)

The half bridge / centre tap / diode file shows 0.83 V p-p on V(OUT) in the last 20 % of the 3 ms run (the others 15-40 mV). It is not
switching ripple: the output (and the inductor current, a quarter period ahead) rings at about 1.3 kHz (period 700-800 µs), starting at the
first millisecond and decaying slowly (±1 V at 0.5 ms, ±0.3 V at 3 ms). Tests, same file edited and run alone (one change at a time):
split capacitors 100 µF → 25 µF each: period 800 → about 750 µs; input bank 122 µF → 28 µF: period about 620 µs, amplitude unchanged at the
end. The two LISN inductors (50 µH each, no series resistance) resonate with the input bank in parallel with the split capacitors in series
(C_SP1 and C_SP2 are an AC path from BUS to PGND): f = 1/(2π√(100 µH · (C_IN + C_SP/2))) = 1.2 kHz for 122 + 50 µF, 1.4 kHz for the quartered
split capacitors, 1.8 kHz for the small input bank: the right size and the right direction for the split capacitors, but a smaller change
with C_IN than the formula (CONSISTENT, not proven). The half bridge shows it most because its input bank is the largest (the primary
current is twice the others', tab 5 sizes C_IN for it) and nothing damps the LISN's inductors. It is a property of the test fixture
(undamped LISN, start-up from an uncharged bank), not of the stage. Use the closed-loop file, or average over the last 20 % of a run of several
ms (the average V(OUT) is still the right 12.1 V), or set `.ic V(BUS)` and the LISN currents.

## 5. Checks in code

- `ltspice_bridge::tests::every_pairing_is_connected`: 36 files × open and closed loop (3 primaries × 3 secondaries × diode / synchronous
  × both modes): the drawing check (no loose wire ends, every pin on its net), every V(...) node labelled, each pairing's own parts present.
- `bare_stages_are_connected`: no core loss, leakage, clamp or blocking capacitor still draw connected schematics. `partial_filters_are_connected`.
- `every_pairing_reads_clearly`: no text overlaps.
- `opd-app bridge_report::tests`: the app's export draws cleanly, carries the transformer's winding resistances.
