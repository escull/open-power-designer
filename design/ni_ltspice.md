# LTspice export for the buck / boost family (tab 9)

Code: `opd-core::ltspice_ni` (values, drawings, help page), shared sheet / symbols / drawing check / VDMOS fit from
`opd-core::ltspice` (`design/flyback_ltspice.md`; the helpers are now crate-visible, the fit is `vdmos_card`, the
flyback's output unchanged), app: `ni_report::ni_ltspice_export`, tab 9 button "Write LTspice files". Built
2026-10-25 (slice 2, part 4b). Same files as the flyback: `<name>.open_loop.asc`, `<name>.closed_loop.asc`,
`<name>.ltspice_help.html` next to the project file, made at the sliders' operating point.

## 1. What is drawn (textbook style, the flyback's rules: wires, labels only for long jumps)

- Input: DC source `B_IN` (`vin`), LISN per line (50 Ω, 100 nF, the standard's inductance: 50 µH CISPR 32, 5 µH
  CISPR 25; measure `V(MEAS_P)`, `V(MEAS_N)`), the tab 8 filter (line capacitor, CM choke with its damping branch,
  DM inductance half per line, Y capacitors to 0), the tab 5 input bank and damping across BUS / PGND. 0 is
  chassis / earth, PGND the converter's return (the LISNs tie them at DC).
- Stage per topology: buck and sync buck: BUS → (R_S) → M_MAIN → SW, rectifier SW → PGND, L1 SW → OUT; boost: L1
  BUS → SW, M_MAIN SW → (R_S) → PGND, rectifier SW → OUT; inverting: BUS → (R_S) → M_MAIN → SW, L1 SW → PGND,
  rectifier OUT → SW (OUT negative). The rectifier is `D_R` (diode) or `M_SYNC` (synchronous FET; the sync buck
  always). L1 carries Rser = copper loss / I_rms² and R_CORE = V_L,rms² / P_core in parallel (tab 3 values at the
  point; V_L,rms² = (a²·t_on + b²·t_off)·fsw with a = L·ΔI/t_on, b = L·ΔI/t_off). C_PAR from SW to 0 (tab 8).
  Output bank (tab 5) and R_LOAD; closed loop also I_STEP.
- Gate drive: behavioural drivers on each FET's source with the tab 4 gate resistors; labels G_MAIN, G_SYNC to the
  gates. With a synchronous FET: main = vgs·(Q > ½)·(delay(Q, t_dead,on) > ½), sync = vgs·(Q < ½)·(delay(Q,
  t_dead,off) < ½).
- Open loop: `V_PWM` gives Q at the operating point's duty.
- Closed loop (all returns PGND): clock and sawtooth; current mode: B_CSX = a_cs·(sense + S_e·tsw·saw) against
  B_TH = limit(COMP, 0, a_cs·V_cs,max), 150 ns blanking; voltage mode: V_m·saw against COMP; duty limit = tab 7 max duty (C13); SR latch.
  Error amplifier: gm (B_EA current g_m·(FB − V_ref), ±g_m·1 V, network R_C + C_C and C_HF from COMP to PGND) or
  op-amp (B_EA gain 1e4, 0-5 V, network between EAO and FB, B_COMP copies EAO to COMP). Divider R_FBT / R_FBB with
  C_FF (+ R_FF) across R_FBT. FRA `@1` between the output (inverting: B_INV = −V(OUT)) and the divider, as the
  flyback's (fstart fc/8, fend min(4·fc, fsw/5), …). Load step: R_LOAD carries (1 − step) of the slider load,
  I_STEP the rest from tstep to 2·tstep.
- Start values: V(OUT), I(L1) (the average inductor current), COMP for the operating point (current mode a_cs·(R_s·I_pk
  + S_e·t_on), voltage mode D·V_m), the network's inner node and FB at V_ref. tset = max(5/fc, 300 periods),
  tstop = 3·tset; open loop max(300, min(1000 periods, R_load·C_out)).

## 2. Checks

- Unit test: every topology × diode / sync × current / voltage mode × gm / op-amp (32 variants) draws without loose
  wire ends or wrong nets (the flyback's drawing check), and every node a formula or `.ic` names carries a label.
- With LTspice (ignored test `ltspice_netlists`, OPD_LTSPICE = LTspice.exe): all files netlist.
- Text (T11, added after the maintainer's buck run, review U1): `ltspice::text_overlaps` reads a finished .asc and reports
  text that overlaps other text, and part labels or comments a wire runs through. Test `every_variant_reads_clearly`
  requires none in all 32 variants; `overlaps_in_a_file` (OPD_ASC = a saved .asc) prints them for a real file.
- Simulations (LTspice 26.0.2, batch, `.meas` added by hand), test fixtures and the maintainer's buck project:

| Case | Before the step | During the 50 % step | Transient |
|---|---|---|---|
| buck 18-36 → 12 V 4 A, diode, current mode, gm (fixture, Vin 18) | 12.10 V | 11.98 V | 11.65 V min |
| boost 12-24 → 48 V 1 A, diode, current mode, gm (fixture) | 47.84 V | 48.16 V | 43.3-50.7 V |
| boost, sync, voltage mode, op-amp (fixture) | 49.27 V | 48.56 V | 42.7-53.2 V |
| inverting 10-14 → −15 V 0.7 A, diode, current mode, gm (fixture) | −14.97 V | −15.10 V | −17.2 / −13.8 V |
| maintainer's buck (autosave: 36 V, part inductor, tab 7 suggestions, fc 29 kHz) | 11.99 V | 12.01 V | ±15 mV |
| maintainer's buck run TC_BUCK1 (36 V, sync rectifier, current mode, gm, fc 19.6 kHz), after T11 / T12 | 11.996 V | 12.004 V | — |

  Maintainer's buck, open loop at the app's fed-back duty (35.3 %), 6 ms run, last 2 ms: Vout 12.12 V (1 % high: the app
  slightly overestimates the losses); efficiency 94.5 % against tab 6's 94.3 % (Vin 36 V, full load).
- Found while checking: the fixture's COMP start of 1 V (95 % duty in voltage mode) and a crossover of 20 kHz
  instead of the boost's 1.4 kHz left the loops unsettled; and a voltage-mode boost started with I(L1) = 0 locked
  into a large-signal oscillation (33-85 V) through the duty limit and the amplifier's saturation, although the
  small-signal loop has 52° margin. Hence the start values of COMP and I(L1) (T6).

## 3. Assumptions (numbered)

| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| T1 | Generic LTspice parts from the app's values: VDMOS fitted to the datasheet entries (flyback note §3), diode as Vfwd + Ron, capacitors with ESR / ESL, the inductor fixed. | GUESS (fits) | Replace with vendor models (`.lib` slot in the files). |
| T2 | Swinging inductance (part, powder): one value, the chord at Vin min, full load (tabs 4 / 5 use the same). | CONSISTENT | At other points the ripple differs a little from the app. |
| T3 | Synchronous FET switched complementary with the tab 4 dead times; no diode emulation (the app assumes it for buck, boost and inverting). | stated difference | Light-load results differ (negative inductor current in the simulation). |
| T4 | Behavioural controller and amplifier: no internal poles or propagation delays beyond the blanking; COMP without offset (as tab 7's model). | GUESS | A real controller adds delay and an offset; check its datasheet's COMP-to-current gain. |
| T5 | CM choke damping branch (2·√(L_CM/C) with 2·L_CM in series) across one winding, as the flyback's export. | GUESS (core loss) | Without it the lossless choke rings with the Y capacitors. |
| T6 | Start values at the operating point (V(OUT), I(L1), COMP, the network, FB): the closed loop settles at the loop's speed instead of a start-up transient. | stated choice | A start-up (soft-start) is not simulated. |
| T7 | Op-amp mode: B_COMP copies the amplifier output to COMP (the flyback found driving COMP directly ten times slower). | CONSISTENT | — |
| T8 | Inverting stage: the feedback senses an ideal level shift of the negative output (B_INV). | stated limitation | A real level shifter adds gain and poles (tab 7 C12). |
| T9 | Load as a resistor at the slider load; the step as a current source. | CONSISTENT | — |
| T10 | Run lengths: closed loop 3·max(5/fc, 300 periods); open loop up to 1000 periods. Averages over a short window can include the input filter's settling (efficiency from 1 ms runs read up to 108 %): use a longer run and the last few ms for efficiency. | stated | — |
| T11 | Text placement checked by a model of LTspice's text, not by LTspice: size-2 characters 16 units wide (upper case, digits), 14 (lower case), 11 (narrow punctuation), lines 28 high, fitted to three labels measured on screenshots; label positions from the symbols' .asy defaults or the file's WINDOW lines (offsets and justification turned with the part); a net label beside a lone wire on its far side, above a junction. | GUESS (calibrated on the maintainer's TC_BUCK1 drawing: it found every clash seen there) | A clash it misses (e.g. a label LTspice places differently) still shows on screen; a reported one may be a near miss. |
| T12 | gm amplifier with an output resistance R_EAO = 1 GΩ (COMP to PGND): DC gain g_m·R_EAO = 120 dB at 1 mS, its pole below 0.001 Hz; tab 7 treats the amplifier as ideal. Without it COMP / EAC have no DC path and LTspice warns "Node eac is floating". | stated choice | No effect on the loop above 0.01 Hz; a real amplifier's R_O (MΩ) lowers the DC gain (load regulation). |
| T13 | gm amplifier: COMP clamped to 0 and to 1.1 × the top of its useful range (the current limit, or the top of the ramp) through a slope of 100 g_m (`.func ea`, `.func cl` on the sheet). Added 2026-11-05: unclamped, a start-up wound COMP to 33 V and held the output off its setpoint for the whole run (`design/hardening.md`). A real part's clamp levels are not modelled. | CONSISTENT | A clamp elsewhere changes how a saturated loop recovers, not the small-signal loop. |

## Found 2026-10-26 (while checking the forward family's export)

- The FRA measured against node 0 although the output and divider sit on PGND, which moves against 0 across the
  LISNs: it now measures against PGND (`refnode=PGND`). CONFIRMED on the forward's files (see
  `design/forward_ltspice.md` V7).
- RESOLVED 2026-10-29: the closed-loop file of the buck test case (18 V → 12 V / 4 A, current mode, gm amplifier) was
  not a controller or windup problem. CONFIRMED in LTspice 26: the standard's 50 µH LISN inductors in series with the
  9.4 µF input bank resonate at about 7 kHz (undamped: the bank's ESR is 30 mΩ), and the converter's negative input
  resistance (about −9 Ω at 18 V, 36 W) excites it. Result: the output swung 10.6 to 13 V at about 9 kHz, COMP
  0.09 to 1.8 V (above its 0.2 V clamp, so the current limit took over), the FRA read 9 kHz / −20°. Every node
  measured against 0 also showed ±8 V: that is PGND moving, not a fault. With the LISN inductors at 10 nH the same
  file holds 12 V through the load step (COMP 0.098 ↔ 0.158 V) and the FRA reads 28.3 kHz / 78.9° against the model's
  29.3 kHz / 77.6° (G, 1 case).
  Fix (`ltspice_ni::CLOSED_LISN`, shared with the forward): the closed-loop file's LISN inductors are the parameter
  `l_lisn`, 10 nH; the open-loop file keeps the standard's value for emissions. 1 µH was tried first and still
  disturbed the loop (52 kHz resonance with the bank, Q ≈ 11).
  Still open (GUESS, not checked): tab 8's interaction check (`ni_emi::interaction`) may not include the LISN
  inductance; a design with a small input bank and a negative-resistance load could pass tab 8 and still ring with the
  LISN in a compliance setup.

## Found 2026-10-31: emissions need a maximum time step
The open-loop file's `.tran` is `0 {tstop} 0 {dtmax}` with dtmax a third of the drive's faster edge (1-10 ns, `ltspice::open_dt_max`; 2.6 ns here).
Without it LTspice's adaptive step under-resolves the edges and the differential level above about 1 MHz is 10-20 dB too
high (the PFC export showed 20-40 dB, `pfc_ltspice.md` L11). Buck test case (18 V, 12 V / 4 A, 300 kHz, filter 10 µH + 100 µH,
CISPR 32 B; V(MEAS_P), V(MEAS_N), last 450 µs, dBuV RMS per line, harmonics 1-7 of 300 kHz; ignored test
`print_buck_emission_levels` for tab 8's levels):

| Run | DM | CM |
|---|---|---|
| tab 8 | 61.8 37.5 4.5 10.5 2.1 −21.2 −18.6 | 55.3 42.6 14.9 29.4 26.8 8.8 19.1 |
| free step | 60.8 36.0 19.7 21.2 17.0 9.7 8.4 | 58.8 45.8 18.6 33.1 30.6 12.6 23.3 |
| 3 ns step | 61.1 37.0 5.8 9.6 1.7 −19.3 −19.8 | 58.9 46.1 20.0 32.6 30.2 13.8 22.1 |

DM within 2 dB of tab 8 with the limit (CONFIRMED for this case); CM is 3-5 dB above tab 8, about what the damping
branch costs (CONSISTENT, as the flyback's §5.1). The exported file as written runs in 5 s and writes 96 MB.
