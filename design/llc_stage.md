# LLC resonant converter: power stage model (slice 9, step 2)

Code: `opd-core::llc` (half bridge or full bridge, series Lr-Cr, magnetising Lm, centre-tap or full-bridge rectifier). Own derivation.

## 1. Model (own derivation)
Primary side state: resonant current i_r, magnetising current i_m, capacitor voltage v_c (the DC part, V_in/2 of a half bridge, is left out: the drive is ±V_s with V_s = V_in/2 or V_in).
The output is a stiff clamp: while a rectifier conducts, the voltage across Lm is ±n·(V_o + drops·V_f) (primary referred). Three modes per half period:
- **Power** (σ = ±1): clamp on Lm, Lr-Cr resonate (ω1 = 1/√(Lr·Cr)) round V_s − σ·V_cl; i_m ramps σ·V_cl/Lm; the secondary current σ·(i_r − i_m) must stay ≥ 0 (event: it reaches 0).
- **Free**: i_r = i_m, Lr + Lm resonate with Cr (ω2 = 1/√((Lr + Lm)·Cr)) round V_s; |v_Lm| = Lm·(V_s − v_c)/(Lr + Lm) must stay ≤ V_cl (event: it reaches the clamp).
- After a power event the tank is free if Lm is inside the clamp, otherwise the other rectifier takes over at once (above resonance).
Each mode is a sinusoid: the state at any time and the events (bisection) are exact. The mean output current and the charge through Cr over a half period are exact integrals of the sinusoids
(∫i_r dt = C_r·Δv_c). Periodic steady state: half-wave antisymmetry x(T/2) = −x(0).

## 2. Operating point
Given V_in and the load current, the frequency is found with the AC first-harmonic gain only as the starting point (`fha_frequency`, the phasor state `fha_state`), then **Levenberg-Marquardt /
trust-region Newton on (i_r0, i_m0, v_c0, f_s)** with four equations: the three half-wave symmetry conditions and the mean output current = the load. Why not iterate the half-period map: with
the stiff output and no losses, the tank has almost no damping near the resonance (the slowest eigenvalue of the map is 0.99 and reaches 1.0000 at the resonance, where the gain does not depend on the load), so iterating the map takes thousands of half periods and, a little below the resonance, the current climbs without limit for a long way. An earlier version of this note called that a negative resistance; that was wrong, see `design/llc_control.md` section 2;
the algebraic solve does not care. The plain iteration and a bracketed search remain as fallbacks. The first-harmonic gain is not good below resonance: at 164 kHz the exact tank carries 30 A
where the first-harmonic estimate says 12 A (the output current is a very steep function of the frequency there), which is why the frequency comes from the exact solution.

## 3. Outputs
Frequency, f_n = f/f_r, gain; resonant current (RMS, peak), magnetising current, each switch (one half period of i_r), switching current (positive = inductive) with ZVS check
(2·C_eq·V_in/I ≤ dead time, as the phase-shifted bridge), rectifier (per device, winding, current at turn-off: zero = ZCS), capacitor and inductor peak voltages, input and output capacitor RMS currents,
input current from the charge through Cr, conduction share. Power balance exact: V_in·I_in = V'·I_out (test, 2e-4).

## 4. Checks
- LTspice (bare tank, ±180 V square drive, centre tap into a stiff 24.5 V, 10 mΩ in the tank and per diode): at 128 kHz the simulation gave 25.68 A output, i_r 4.868 A RMS / 8.53 A peak, output
  current 34.04 A RMS / 61.4 A peak; the lossless model gives 26.11 A, 4.894 A / 8.56 A, 34.28 A / 61.6 A (the simulation's losses explain the difference); at 140 kHz 29.0 against 29.9 A. Test `matches_the_ltspice_tank`.
- A full bridge at half the input voltage is the half bridge's tank (test).
- Against the sheet's default design (300 V: sheet 112.4 kHz against 131.6 exact; currents within 7 %; 350 V: 148.5 against 156.8 kHz, currents within 3 %): the sheet's frequency is quantised and first-harmonic, its currents about right.

## 5. Assumptions and limits
- L1 Stiff output voltage (V_o + drop) and ideal tank (no winding, ESR or core losses, no Coss in the tank: the ZVS charge is taken as a constant current); the output capacitor ripple and the load step are not in the stage.
- L2 Rectifier drop constant; the secondary leakage is part of Lr (a real transformer's leakage and Lm come from tab 3).
- L3 The half bridge's capacitor DC level is V_in/2 (no mismatch); dead time only in the ZVS check.
- L4 No burst or PWM below the minimum load: where the exact frequency exceeds f_max the point is flagged (`above_fmax`), where not even the gain peak reaches the load `no_solution`.
- L5 Frequency range above resonance reaches 8 f_r; the solve may fail at extreme corners (flagged invalid).
## 6. Tab 2 (`stage_llc_tab.rs`, 2026-11-05)
The tab 1 "switching frequency" is the resonant frequency. Suggestions (followed while "follow" is on):
- turns ratio n = V_in,avg·share/(V_o + drops) (unity gain mid-range);
- the tank for the largest Q whose first-harmonic peak gain reaches the margin (1.1) times the gain needed at V_in min and full load, with the Lm/Lr target 5;
- **Lm capped for zero-voltage switching**, `llc::lm_for_zvs` = n·V'·t_dead/(8·C_eq·V_in,max·f·margin), at 1.4 f_r and a 1.25 margin. The magnetising current at the switching instant is about n·V'/(4·Lm·f); where the gain-limited tank wants more Lm, Lm is held at the cap and Lr, Cr are scaled down to the Lm/Lr target at the same resonance (a lower Q, so the peak gain only rises);
- frequency limit 1.5 f_r.

Corners: Vin min and max, at full load and at the lightest load that must stay regulated (20 %). Problems flagged: no solution (peak gain too low), frequency above the limit, capacitive tank, node swing longer than the dead time. Plots: tank currents over two periods, resonant capacitor voltage, operating frequency over the input range at 100 %, 50 % and the lightest load.

Finding while building it: a full bridge must swing the node the same voltage from half the magnetising current (its primary current for the same power is half), so the Lm and dead time that work for the half bridge fail for it; the cap keeps both soft-switching. A turns ratio larger than the suggestion still has a solution (lower Q, more circulating current): the tab flags only what is impossible or hard-switched; a ratio far too small runs the frequency past the limit.

Tab 3: `design/llc_transformer.md`. Tab 4: `design/llc_switching.md`. Tab 5: `design/llc_capacitors.md`. Tab 6: `design/llc_losses.md`. Tab 7: `design/llc_control.md`. Tab 8: `design/llc_emi.md`. Tab 9: `design/llc_ltspice.md`.

- **ZVS margin raised to 1.5 (2026-11-24, finding 51):** the cap on Lm (`llc::lm_for_zvs`) assumes the node is charged at 1.4 x the resonance at the top of the input range and the minimum load. With the series loss solved as a resistance the light-load frequency is no longer pulled down by an artefact: the full bridge's default runs at 1.67 x the resonance there (170 kHz), and with margin 1.25 the node needed 281 ns against the 250 ns dead time (tab 2 red). Margin 1.5 clears both defaults; the price is a smaller Lm (more circulating current): the half bridge's default efficiency at 300 V, full load, fell from 90.4 % to 89.4 %. The cap and the light-load frequency chase each other (a smaller Lm needs a higher frequency at light load); iterating the cap on the solved frequency diverged (Lm 480 uH, 236 kHz needed against a 210 kHz limit), so the margin stays a constant. Dead time default stays 250 ns.

