# Design note: LTspice export (F30, tab 9)

Status: built 2026-10-23, maintainer to review. Maintainer's choices (2026-10-23): .asc files; open loop **and**
closed loop; LTspice generic elements with commented `.lib` slots for vendor models; all four extras
(loop gain by FRA, LISN + FFT, AC line + bridge + bulk, load step); linear coupled-inductor transformer.
Code: `opd-core/src/ltspice.rs` (values and schematics), tab 9 button "Write LTspice files"
(`opd-app/src/report.rs`). Files go next to the project file: `<name>.open_loop.asc`, `<name>.closed_loop.asc`.

## 1. The two files
Both are made at the operating point of the sliders (tabs 2-4) from the stage **as built** (integer turns,
gap Lp, fed-back losses when that is on), so they can be compared with the tabs at that point.

| | Open loop | Closed loop |
|---|---|---|
| Gate | `V_DRV` PULSE at the app's duty cycle | behavioural current-mode controller |
| Main output load | resistor at the slider load | resistor at (1 − step) × load plus `I_STEP` (step × load from `tstep` to `2·tstep`) |
| Analysis | `.tran` (1 output time constant, 300-1000 periods) | `.tran` (3 × tset); `.fra` as a comment |
| Loop | – | FRA device `@1` between the main output and node FB |

Shared parameters at the top of the directives: `fsw, ac, vin, vac, fline, vbr, load, vgs` (open loop also
`duty`; closed loop `step, tset, tstep`). `ac=0`: a DC source of vin + vbr (so the bulk sits at about vin);
`ac=1`: the line `vac` at `fline` starting at its peak, 3 line cycles (closed loop: after `tset`).

Optional `.save` (maintainer's request 2026-10-23), written as a comment: made a directive, LTspice keeps only
the key signals (bus, PGND, drain, gate, sense, LISN, clamp, primary and FET currents, bulk current, each
output's voltage, winding node and rectifier current; closed loop also COMP, latch, threshold, TL431,
FB, LED and step currents), so nothing else can be plotted after the run. Default example: open loop
102 → 24 MB, closed loop 239 → 53 MB (12 s instead of 21 s), results unchanged. A unit test checks that
every listed signal exists in its file.

## 2. What is in the schematic
Pins are joined by net labels (a FLAG on every pin, no drawn wires); blocks are columns with a title.
SPICE ground `0` is **earth**; the primary return is **PGND** (plot primary nodes against it, e.g.
`V(DRAIN,PGND)`); the secondary return is tied to earth.

- Source `B_LINE` (behavioural: AC or DC), LISN per line: 50 µH to the source, 100 nF + 50 Ω to earth
  (measure `V(MEAS_L)`, `V(MEAS_N)`); same network as tab 8 (50 Ω ∥ 50 µH per line).
- Tab 8 filter: X capacitor (with its ESR) across the lines, CM choke (two windings, K = 1) with a damping
  branch R_CMD + L_CMD across one winding (§5), the DM inductance split half per line (tab 8's value is
  both lines together; all of it in one line turns DM into CM through the Y capacitors), Y capacitors
  from each line to earth after the chokes; bridge (four
  idealised diodes, V_F = vbr/2, 50 mΩ); 10 MΩ from PGND to earth (only so the node never floats).
- Tab 5 bulk bank (each part: C × count, ESR / count, ESL / count) and the tab 8 R-C damping.
- Transformer (tab 3): `L_LK` (tab 4 leakage) in series, then `L_P` = Lp with Rser = R_dc; secondaries
  `L_S1…` = Lp / (N1/Ns)² with their R_dc; `K1 L_P L_S1 … 1`. The AC part of each winding's resistance,
  (R_ac − R_dc), is a resistor in parallel with an inductor whose corner is fsw/10: DC flows through the
  inductor, the switching ripple through the resistor, so the copper loss is R_dc·I_avg² + R_ac·I_ac² as on
  tab 3. `R_CORE` across L_P: (Vin²·t_on + V_R²·t_off)·fsw / P_core, the tab 3 core loss at the point.
- RCD clamp (tab 4 R and C, diode V_F 0.7 V, 0.1 Ω), FET `M_MAIN` (VDMOS, §3), gate resistor R_G (tab 4),
  sense resistor R_S (tab 7), drain-to-earth capacitance C_PAR (tab 8).
- Per output: rectifier (idealised diode: Vfwd = V_F, Ron = r_d; a synchronous rectifier as Vfwd 0,
  Ron = R_DS(on) × hot factor), 100 pF + R_J across it (GUESS junction capacitance, damped, §5), the tab 5
  bank, the load. `R_LKD` across the leakage damps its ringing (GUESS, §5).

### Closed loop only
- Controller on PGND (behavioural 384x, GUESS typical values): clock pulse `V_CLK` sets the latch
  `A_LATCH` (LTspice SRFLOP, common = PGND); `V_SAW` is the period fraction 0…1; `B_CSX` = sense voltage +
  Se·tsw·saw (tab 7 slope); `B_TH` = limit((COMP − 1.4 V)/a_cs, 0, v_cs_max); `B_RST` resets the latch when
  CSX > TH after 150 ns blanking, or at the duty limit (tab 1 Dmax + 5 %, at most 95 %); `B_DRV` = vgs × Q.
- Optocoupler: `F_OPTO` sinks CTR × the LED current from COMP, R_PULL to 5 V, `C_OPTO` = 1/(2π·R_pull·f_opto)
  makes the tab 7 optocoupler pole.
- TL431 (behavioural): a current sink from the cathode, limit(1 A/V × (V_REF − 2.495 V), 0, 100 mA) ×
  tanh(V_K/0.2 V); R_COMP + C_COMP and C_HF from the cathode to REF; divider R_FBT / R_FBB from FB.
- LED: R_D from the clamped supply `V_LEDS` (ideal, AC-quiet) or, with the fast lane, from FB; LED as an
  idealised diode (Vfwd = tab 7 V_LED, 5 Ω); `V_LED` (0 V) measures the LED current for `F_OPTO`.
- FRA `@1`: first node the main output (low impedance), second FB (all feedback paths: R_FBT and, with the
  fast lane, R_D). Stimulus from the tab 7 crossover fc: fstart fc/8, fend min(4·fc, fsw/5), 2 points per
  octave, pp0 = Vout/40 up to fc/4, pp0/4 from 2·fc, tavgmin 100/fsw, tsettle 2/fc, delay tset.
- Start values (`.ic`): outputs at Vout, bulk at its DC level, COMP for the peak current at the start load,
  TL431 cathode for the LED current that holds COMP there, REF at 2.495 V.
- tset = max(5/fc, 300 periods). (Until 2026-10-24 also 2 output time constants up to 3000 periods: on the
  maintainer's aux flyback, 10-100 mA rails with the default 950 µF banks, that made a 90 ms, 18 000-period run and a
  3 GB waveform file; the outputs start at their expected voltages, so the loop speed sets the settling.)

## 3. FET model fit (GUESS, from the tab 4 datasheet values)
VDMOS: Vto = V_GS(th); Kp so the Miller plateau sits at the peak current (Vin min, full load):
Kp = 2·I_pk / (V_plateau − V_th)²; Rd = R_DS(on) × hot factor − the channel part 1/(Kp·(V_GS − V_th)) (at
least 20 % of it); Cgs = Q_gs / V_plateau; Q_gd split half and half between Cgdmin = ½·Q_gd / V_DS(off)
and Cgdmax = ½·Q_gd / V_plateau; Cjo = Coss − Cgdmin as a constant (m = 0) body-diode capacitance;
Is so the body diode drops V_SD at 1 A. Annotations Vds, Ron, Qg for the LTspice part browser.

## 4. Checked
- Connectivity (unit test): every net reaches two pins or is read by a behavioural source; no two pins
  share a position (labels connect by name only); instance names unique; ASCII only.
- LTspice 26.0.2 `-netlist` accepts both files (ignored test `ltspice_runs`, run with
  `OPD_LTSPICE=<LTspice.exe>`; the netlist shows every element on the intended nodes).
- Simulation: see §5.

## 5. Results against the app (2026-10-23, LTspice 26.0.2)
Test design: the default example's spec (85-375 V, 100 kHz, 12 V / 4 A main + 5 V / 2 A), suggested
Lp and V_R, made-up FET, default banks, tab 7 suggestions, CM 4.7 mH / DM 10 µH; ideal windings (no core
data in opd-core tests), no fed-back losses. Vin 85 V, full load.

Open loop at the app's duty 0.45 (last 20 periods):

| | App (tab 2) | LTspice |
|---|---|---|
| Primary current avg / RMS / peak | 0.715 / 1.068 / 1.758 A | 0.717 / 1.047 / 1.701 A |
| 12 V rectifier avg / RMS / peak | 4.00 / 5.40 / 8.05 A | 3.77 / 5.13 / 8.59 A |
| 5 V rectifier avg / RMS / peak | 2.00 / 2.70 / 4.02 A | 1.88 / 2.56 / 4.10 A |
| Clamp above the bus | 139 V design (2 × V_R) | 128 V |
| Outputs | 12 / 5 V | 11.31 / 4.70 V |

The outputs are 6 % low because this duty is the ideal one (no losses fed back); the run's 60.6 W in
and 51.3 W out are the losses the app's loss feedback puts into the duty. CONSISTENT.

First version, one coupling factor for all winding pairs: the 5 V rectifier peaked at 11.2 A (the
secondaries' mutual leakage shares the current at turn-off). Changed to K = 1 + the leakage as a series
inductor, which is what tabs 3 and 4 assume.

Closed loop (0.5 ms averages): OUT1 12.04 V at 50 % load (divider set point 12.05 V), OUT2 5.01 V; step to
100 %: dip to about 11.89 V, back within about 4 ms; step back: about 12.22 V peak, settling. COMP 2.96 V
at 50 % load against the .ic estimate 2.73 V.

Loop gain (FRA, step = 0) against tab 7 at the same point:

| | Tab 7 | LTspice FRA |
|---|---|---|
| Crossover | 1.51 kHz | 1.40 kHz |
| Phase margin | 60.2° | 60.0° |
| Gain margin | 10.9 dB | 11.3 dB at 5.05 kHz |
| Gain at 189 Hz / 1.07 kHz / 3.0 kHz / 6.1 kHz | 18.1 / 3.1 / −6.1 / −13.0 dB | 17.3 / 2.3 / −6.8 / −13.0 dB |

The switching simulation confirms the tab 7 small-signal model within about 1 dB. CONFIRMED for this point.

Run time and waveform size (this PC): open loop 4.5 s / 66 MB. Undamped it was 30 s / 430 MB: the
leakage ringing with the drain capacitance and the reflected leakage with the rectifier capacitance.
Hence the GUESS damping, R_LKD = 2·√(L_LK/C_drain) across the leakage and R_J = √(L_ref/C_J) in series
with each 100 pF (results within 0.5 %). Closed loop 21 s with a 5 ns latch rise time (87 s without);
about 300 MB, the waveforms are saved from 0.8 × tset. FRA run 28 s (its transient file is also large).

### 5.1 Conducted emissions at the LISN (open loop, DC 85 V, full load)
Run with 3 ns maximum step, no waveform compression, 40 periods; each harmonic is the exact Fourier
integral of the piecewise-linear waveform, as RMS dBµV. DM = (L − N)/2, CM = (L + N)/2.

The first version had a fault. The CM choke and the Y capacitors form a resonance (35 kHz here) with
almost no damping in the schematic: the choke and the LISN inductors are lossless. It built up to
±12 kV of PGND against earth and dominated the CM result. Splitting the DM inductance did not change it.
Fix (GUESS, standing in for the choke's core loss): R_CMD = 2·√(L_CM/(2·C_Y + C_par)) in series with
L_CMD = 2·L_CM, across one winding. PGND then sits at about 1 V, and the choke keeps 2/3 of its inductance
at high frequency (−3.5 dB). The earlier open-loop, closed-loop and FRA results were measured between
primary nodes and were re-run with the fix: unchanged (OUT1 11.30 V, PM 60.1°).

| f | Tab 8 DM | LTspice DM | Tab 8 CM | LTspice CM | Tab 8 total | LTspice L line |
|---|---|---|---|---|---|---|
| 100 kHz | 105.4 | 105.2 | 58.0 | 62.5 | 105.4 | 105.1 |
| 200 kHz | 70.3 | 69.6 | 38.4 | 43.7 | 70.5 | 69.9 |
| 300 kHz | 66.5 | 66.2 | 41.5 | 45.2 | 67.0 | 66.5 |
| 500 kHz | 50.8 | 50.7 | 31.2 | 34.9 | 51.7 | 51.0 |
| 1 MHz | 37.0 | 36.7 | 22.4 | 28.1 | 38.4 | 36.6 |
| 1.5 MHz | 25.1 | 24.0 | 12.4 | 17.6 | 26.9 | 21.9 |
| 3 MHz | 14.2 | 13.1 | 3.4 | 4.5 | 16.4 | 11.8 |
| 5 MHz | 4.3 | 1.9 | −5.4 | −1.2 | 6.7 | 0.9 |

DM agrees within about 1 dB up to 3 MHz (CONFIRMED for this point). CM is 4-5 dB above tab 8, about what
the damping branch costs (the choke impedance falls to 2/3 at high frequency) (CONSISTENT). The L line
stays at or below tab 8's |DM| + |CM| bound (tab 8 adds the magnitudes because the phases are unknown).

Maximum time step in the exported file (2026-10-31): the open-loop `.tran` is `0 {if(ac, 3/fline, tstop)} 0 {if(ac, tsw/20, dtmax)}`,
dtmax a third of the drive's faster edge, 1-10 ns (`ltspice::open_dt_max`; 10 ns for the example, whose edge is about 37 ns).
Example, DC 85 V, last 800 µs, V(MEAS_L), V(MEAS_N), dBuV RMS per line (ignored test `print_flyback_emission_levels`
prints tab 8's levels, the 105.4 ... 38.4 above):

| | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 10 | 20 | 30 | 50 (x100 kHz) |
|---|---|---|---|---|---|---|---|---|---|---|---|
| DM, free step | 104.8 | 69.3 | 65.8 | 54.4 | 54.1 | 46.3 | 47.9 | 36.5 | 24.6 | 10.3 | 3.6 |
| DM, 10 ns (exported) | 104.8 | 69.2 | 65.8 | 54.2 | 54.6 | 46.5 | 48.7 | 36.3 | 26.2 | 12.8 | 1.3 |
| DM, 3 ns | 104.8 | 69.2 | 65.8 | 54.2 | 55.0 | 46.5 | 49.3 | 36.3 | 27.4 | 12.8 | 1.4 |

The slower edges of this design make the free step harmless to 700 kHz and at most 2.8 dB off above (the buck and forward
were 10-20 dB off, `ni_ltspice.md`); the 10 ns limit is within 1.2 dB of 3 ns. The 700 kHz line sits 10 dB above tab 8
(48.7 against 38.7) at every step size: not a step effect (cause not traced). Run time 6 s.

### 5.2 AC line (closed loop, ac=1: 85 V, 47 Hz, full load, step = 0)
Over the last two line cycles: OUT1 12.05 V (11.92-12.18 with the switching ripple), OUT2 5.02 V; COMP
follows the bulk ripple (3.50-3.64 V); PGND moves 0 to −120 V against earth at the line frequency (the
bridge with an earthed neutral). Line power 68.3 W (the converter about 67 W after the bridge).

| | Tab 5 at 67 W (ideal bridge, no line impedance) | LTspice |
|---|---|---|
| Lowest bulk voltage | 94.0 V | 95.2 V |
| Bulk capacitor RMS (line 1.38 A and switching 0.70 A) | 1.55 A | 1.60 A |

CONSISTENT (the LISN inductance softens the charging peaks). Run time 48 s.

### 5.3 Feedback modes (2026-10-24, maintainer's review C1)
Error-amplifier modes (tab 7 "Feedback"): the TL431, LED and optocoupler are replaced by a behavioural error
amplifier `B_EA` (V = limit(1e4·(V_ref − V(EAN)), 0, 5 V), GUESS) with the same type II network from its output
EAO to the inverting input EAN; `B_COMP` (take-over, on PGND) or `B_ISO` (secondary side, ideal isolator)
copies EAO to COMP. Take-over: the main output's winding, capacitors, load and step return to PGND and its
`.ic` is Vout − vbr/2. Driving COMP straight from B_EA ran about ten times slower (default example, take-over:
239 s against 14 s with the buffer; secondary side 12 s). Checked in LTspice 26.0.2, default example (12 V
4 A + 5 V 2 A, 85 V, CCM) with the loop suggested per mode: both modes regulate 12.05 V at 50 % and 12.09 V at
100 % load (divider 38.3k/10k at 2.5 V gives 12.08 V), dip 11.95 V at the step, 5 V output 5.03 V. The first
direct operating-point attempt fails in take-over mode; LTspice's fallback finds it.

### 5.4 Leakage per winding (2026-10-24)
With a transformer build, the primary keeps its star branch in `L_LK` and each secondary gets `L_LKS<n>` (its
branch referred to its winding, damped by `R_LKDS<n>` = 2·√(L/C_J)) between the winding and its return rail; all
scaled so the leakage the primary sees with every secondary conducting (its own plus the secondaries' in parallel)
equals tab 4's. Made-up ETD44-size example, closed loop: 11 s, the 5 V output 5.73 V at full load against 5.85 V
as built (12 V regulated).

## 6. Limits and open points
- No core saturation (linear inductors), no core-loss frequency dependence beyond the one resistor.
- The rectifiers have no reverse recovery (idealised diode model); SR timing (dead times) not modelled.
- Leakage per winding from a star fit (§5.4): the middle winding of a layered build gets none of its own.
- The controller, TL431 and optocoupler are behavioural with typical values (GUESS); replace them with the
  real parts' models (`.lib`) for a final check.
- No auxiliary (controller supply) winding, no start-up circuit, no soft start: the closed loop starts from
  the `.ic` values.

## 7. Schematic drawing (maintainer's request 2026-10-23; built in the generator, step 8)
The first export joins pins by net labels in a grid of parts: it simulates but the maintainer finds it
unreadable. Goal: textbook drawings with real wires, net labels only for long jumps (controller → gate,
feedback → optocoupler). Learned on small hand-made files (`design/ltspice_layout/`, each checked with
LTspice's netlist and a screenshot):

- `WIRE x1 y1 x2 y2`; a wire end on a pin connects. Wires split at junctions (LTspice draws the dots).
- Rotation about the symbol position: R90 (x, y) → (−y, x); R180 (−x, −y); R270 (y, −x); M0 (−x, y).
- Labels: `WINDOW 0` (name) / `WINDOW 3` (value) with an offset and alignment; rotated parts need them
  (resistor R90: `0 0 56 VBottom` / `3 32 56 VTop`; diode pointing right = R270: `0 32 32 VTop` /
  `3 0 32 VBottom`; source labels on the left: `-24 40 Right` / `-24 72 Right`). R180 flips the
  justification ("Right" displays left-aligned).
- `ind2` draws its dot next to pin B (bottom at R0). Flyback: primary R0, secondary R180 (dot at the top,
  bumps facing the primary); the netlist then has the secondary's pin 1 at the bottom: output positive
  (checked by simulation).
- `LINE Normal x1 y1 x2 y2 0` draws plain lines (the core); style 2 is dashed.
- A `FLAG` on a bare pin is drawn sideways: put it at the end of a short horizontal wire.

- A diode pointing up (bridge columns) is R180, labels on its right: `WINDOW 0 -8 48 Right` / `WINDOW 3 -8 16 Right`.
- A `TEXT` holds all its lines on one line, joined by the two characters `
`; a real line break makes
  LTspice stop with "Unknown schematic syntax" in a message box (also with `-netlist`, which then waits).
- A wire crossing another without an end there does not connect (no junction): the bridge columns need one
  such crossing (the N line passes the L column).

Reference drawings (each netlisted, simulated and checked on a screenshot):
- `flyback_stage.asc`: the bare power stage (+8.3 V out). `parts.asc`: rotation tests.
- `flyback_stage_clamp_2out.asc`: with the RCD clamp and two outputs (6.59 V / 3.08 V for 2:1 turns).
- `input_filter.asc`: line source, LISN, X cap, CM choke + damping, DM inductors, Y caps, bridge, bulk,
  damping (bus 98-120 V at 85 V AC).
- `controller_feedback.asc`: the feedback network (FRA, divider, TL431 with its type II network, LED
  branch) and the behavioural controller. Behavioural sources read nodes in their equations, not by
  wires, so they are drawn as an equation list: one source per row, output label on the left, PGND
  return label, equation as the value on the right. Latch, gate driver and the COMP network below it.
  Netlist identical in topology to the exported closed-loop file.
- Horizontal capacitor (R90) labels: `WINDOW 0 0 32 VBottom` / `WINDOW 3 32 32 VTop` (LTspice examples).
  The latch symbol name needs two backslashes in the file: `Digital\srflop`.
- `asclay.py` + the `.py` scripts regenerate them: the layout helper computes the pin positions from
  the rotation and checks that every wire end lands on a pin or another wire (prototype of the Rust layout).

Step 8 (the generator, `opd-core/src/ltspice.rs`): the exported files are now drawn from these reference
drawings. Blocks: input side, power stage (primary column in sections of 128 units: leakage + damping,
Lp + core-loss resistor, the AC part of the winding resistance, FET, sense resistor; clamp on its left;
one row per output, 416 units apart, facing the primary across the core; the OUT label right after the
rectifier), feedback, controller (equation list). Absent parts become straight wires. Every pin records
the net it is meant to be on; `drawing_problems()` traces the wires and labels (union-find) and reports
open or shorted nets, loose wire ends and wrong labels (a test makes each mistake on purpose and checks
it is caught). The app test runs it on the real default design (with R_CORE and the AC-resistance
networks). Checked: the LTspice netlists of the test example are the same circuit as the old grid
drawing (51 and 73 parts, compared part by part), so the results of §5 stand; the real design's
closed-loop file simulates (OUT1 about 12 V through the load step, 33 s with `.save`).

Text (2026-10-25, maintainer's buck run U3): every drawing test also runs `text_overlaps` (design/ni_ltspice.md T11;
none allowed), and `every_mode_reads_clearly` covers opto / take-over / secondary feedback with 1-3 outputs.
Moved for it: R_CMD / L_CMD labels above the damping branch, R_ACP's labels 16 up (clear of DRAIN), R_ACS
labels below and L_ACS (now 32 lower) labels above their pair, C_COMP 64 left (room for TLC / EAC), the
take-over amplifier's formula right of it, F_OPTO's labels off the COMP wire; capacitor names 16 lower.
Checked on LTspice screenshots. Placement only: the netlists are the same circuit.
