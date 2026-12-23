# SEPIC: report, bill of materials and LTspice export (slice 6, tab 9)

Code: `opd-app/src/sepic_report.rs` (status, key results, BOM, HTML report, LTspice export), `appendix_sepic.rs` (appendix S1-S8), `opd-core::ltspice_ni` (the SEPIC stage in the shared exporter).
Built 2026-11-03. State: built and tested, NOT yet reviewed on screen by the maintainer (no tab 9 screenshot taken).

## 1. Report and BOM

Same layout as the buck / boost family's report: status table, requirements, stage corner table with currents plot, inductors (tab 3 designs), switch and diode, three capacitor banks, loss table and efficiency plot, control table with Bode plots,
EMI table and spectrum, BOM, appendix S1-S8 (one section per tab, equations from the design notes). BOM: filter parts, input bank, inductors (L1 + L2, or the coupled inductor with both windings; "not designed yet" placeholders without tab 3), C1 bank (note "coupling capacitor C1",
rating with its RMS current), FET + gate resistor, diode, output bank, controller, sense resistor (current mode), divider and network.

## 2. LTspice export (`ltspice_ni` with `Topology::Sepic` and `Export::sepic`)

The SEPIC reuses the buck / boost exporter: input filter and LISNs, the boost-like low-side stage (L1 from BUS to SW, FET, sense resistor in current mode), driver, behavioural controller and feedback blocks, FRA, load step.
Added: C1 (the whole bank as one capacitor with its ESR and ESL) between SW and the diode node XB, L2 from XB down to PGND (series resistance from the winding's DC resistance, core loss as a parallel resistor from V²_rms),
the diode from XB to OUT, and for the coupled inductor `K1 L1 L2 k` with L1 and L2 the windings' self-inductances (both dots at the ends that are positive in the on-time: L1's BUS end and L2's PGND end).
Differences from the other stages (assumptions):
- T1 No forced inductor start currents (`.ic` has V(OUT) and the controller nodes only): C1 blocks DC, so a forced current has no DC path in the bias point and the node voltages blow up (found 2026-11-03: output 850 V). Without them the bias point charges C1 to V_in through the inductors and the currents build up in the first cycles.
- T2 The open-loop run is eight output time constants (up to 1500 periods): a SEPIC settles slowly.
- T3 Winding resistance is the DC resistance (the AC part of the copper loss is not in the file); the coupled inductor's core loss is shared by its two windings.

## 3. LTspice checks (26.0.2, 2026-11-03, `-b` runs with `.meas`)

Hand-made export (6 V in, 12 V / 1.5 A, 300 kHz, 60/50 µH, separate): the sampled switching cycle is textbook (switch current 4.15 → 4.58 A ramp, diode 4.54 → 4.14 A, L1 2.86-3.06 A, L2 1.28-1.52 A); coupled (k 0.95): DC the same, ripples 0.276 / 0.236 A against the model's 0.22 A each (split decided by leakage, as in `sepic_stage.md` §4).
Full app design (9 V in, 12 V / 1.5 A, 100 kHz, ferrite inductors, losses fed back, separate inductors):
- open loop (duty 58.6 %): V_out 11.84 V against the model's 12.0 V (1.3 % low), I_in 2.119 A against 2.137 A, I_L2 1.482 A = V_out / R; ripple 0.59 / 0.64 A against 0.48 / 0.58 A; efficiency 91.9 % against the model's 93.4 %;
- closed loop (peak current mode, the tab 7 values), steady state: V_out 12.02 V before the step and 12.01 V after; sensed peak 0.089 V, far under the 0.2 V limit.

## 4. The load step (resolved 2026-11-04: see design/sepic_control.md §3)

Resolved: the 8.6 V dip and 16.1 V overshoot below were a limit cycle of the C1 resonance (unstable with the peak current loop closed), not a step response; tab 7 now flags it. The text below is the state before.


In the same closed-loop run the 0.75 A load step (50 % to 100 %) dips V_out to 8.6 V and rings up to 16.1 V, far more than tab 7's small-signal model suggests (about 1 V for its crossover of about 0.8 kHz and 122 µF): the large-signal response is poorly damped.
Not resolved: a frequency-response (.fra) run of the closed-loop file against tab 7's Bode plot would show whether the export, the model or the compensation is off (the run is slow). An earlier hand-made run at 6 V in hit its current limit at full load (COMP above the 0.2 V clamp) for a design whose
tab 7 numbers were not the app's; with the app's own values the limit is not reached. Treat the closed-loop file's step response as unverified.
