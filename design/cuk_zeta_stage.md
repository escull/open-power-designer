# Ćuk and Zeta power stages (slice 7, step 2)

Code: `opd-core::sepic` (`Variant`, `operate`, `rhpz_state_space`). Built 2026-11-04. The SEPIC modules are shared: one `sepic::Spec.variant` picks the converter and every
SEPIC module (inductor, switching, capacitors, budget, control, EMI, report) follows it; the places that differ are listed here.

## 1. The three converters (own derivation)

All three have the same inductor voltages: V_in while the switch conducts, −V_o' while the diode conducts (V_o' = |V_out| + V_f + the fed-back
drop). So D = V_o'/(V_o' + V_in), the ripples ΔI1 = V_in·t_on/l1 and ΔI2 = V_in·t_on/l2, the averages (I_L1 = V_o'·I_o/V_in, I_L2 = I_o), the
DCM times (the series pair l1 ∥ l2, i1 = −i2 while both semiconductors are off) and the switch and diode currents (i1 + i2) are the SEPIC's
(`sepic_stage.md`). The differences:

| | SEPIC | Ćuk | Zeta |
|---|---|---|---|
| output polarity | + | − (magnitudes in the model) | + |
| switch | low side | low side | high side, in series with the source |
| C1 average voltage `v_c1` | V_in | V_in + V_out (no V_f: LTspice 29.97 V at 18 V in and -12 V out, 20.80 V at 9 V) | V_out (+ the loss drop) |
| C1 current (switch side to load side) | −i2 on, i1 off | −i2 on, i1 off | i2 on, −i1 off |
| current into the output capacitor node | diode current | i2 (continuous) | i2 (continuous) |
| source current | i1 (continuous: L1 is in series) | i1 | switch current (pulsed) |
| input capacitor ripple current | i1 − I_in | i1 − I_in | i_switch − I_in (large, rectangular) |
| output capacitor ripple current | pulsed (diode − I_o) | i2 − I_o (small) | i2 − I_o (small) |
| FET / diode voltage when off | V_in + V_o' (+ ½ΔV_C1) | same | same |

The Zeta's C1 voltage is the output voltage with the sign opposite to the diode's polarity (the sheet shows −V_out); the Ćuk's C1 voltage is the
input plus the output (the sheet shows V_in − V_out; ours is the same, no V_f: the diode drop is in the duty and in the switch's off-state voltage, not in C1's average, checked in LTspice 2026-11-11).
A high-side switch needs a high-side gate drive (a floating driver or a bootstrap); the loss model counts the same driver power, the BOM says so.

## 2. Small signal (D1)

State variables i1, i2, u (C1, with the sign that makes it positive) and v_out. Averaged equations (D the duty, d̂ its perturbation):

- SEPIC: L1·i1' = V_in − (1−D)(u + v), L2·i2' = D·u − (1−D)·v, C1·u' = (1−D)·i1 − D·i2, C·v' = (1−D)(i1 + i2) − v/R.
- Ćuk: L1·i1' = V_in − (1−D)·u, L2·i2' = D·u − v, C1·u' = (1−D)·i1 − D·i2, C·v' = i2 − v/R.
- Zeta: L1·i1' = D·V_in − (1−D)·u, L2·i2' = D·(V_in + u) − v, C1·u' = (1−D)·i1 − D·i2, C·v' = i2 − v/R, u the voltage of the load-side plate of C1 (positive, V_out in steady state). Corrected 2026-11-04: the first version had C1·u' = D·i2 − (1−D)·i1 (the cap current taken the wrong way round), which turns the L1-C1 loop from an oscillator into an exponential grower: the sign of det M(0) exposed it (negative in voltage mode too) and the first LTspice runs agreed with it for the wrong reason (§5).

The duty perturbation enters through the derivative of each right-hand side with respect to D (for example the Ćuk's L1 gets +u·d̂, C1 gets −(i1 + i2)·d̂).
The right-half-plane zero is read from the numerator: with the output node held at zero the remaining states and the output node's current balance give
a 4×4 linear system (i1, i2, u, d̂) whose determinant is the numerator; the output capacitor drops out. For the Ćuk and the Zeta the output node's balance has no
s (i2 = 0 at the zero), so the determinant is a quadratic:

- Ćuk: the quadratic has a complex pair of roots at ω² = (1 − D)/(L1·C1): **a complex right-half-plane pair**, exactly the frequency
  of the sheet's Ćuk "RHPZ" (the sheet's formula is that pair's frequency; test `cuk_rhpz_is_the_complex_pair`). The model returns the magnitude of the lowest
  right-half-plane root, real or complex.
- Zeta: the same quadratic as the Ćuk's (after the correction above), (L1·C1·g/D)·s² − I_sum·L1·s + (1−D)·g/D = 0, g = V_in + V_o': a complex right-half-plane pair at ω² = (1 − D)/(L1·C1) (test `zeta_rhpz_is_the_quadratic_root`). The sheet has no RHPZ for the Zeta.
- SEPIC: the existing cubic (D1 of `sepic_stage.md`); the determinant method reproduces it when the diode drop is left out (test `state_space_matches_the_sepic_cubic`;
  with V_f the closed form is the V_f = 0 formula, the determinant uses the real V_o').

## 3. Differences from the sheets, on purpose

- The sheets' 1 ns CCM zero time; their C1 ripple formula I_in·(1 − D)/(C1·f) (ours is the integral of the real C1 current: within 0.3 % in CCM when the currents
  stay positive, larger in DCM: up to 25 % in the tests); the Ćuk sheet's DCM output-capacitor RMS uses the wrong end of the L2 ripple; the Zeta sheet's minimum
  inductances use the load slider's current (ours, the Ćuk's and the SEPIC's use the full load, the worst case).
- The Ćuk sheet's L1 / L2 averages are computed from the (slightly inconsistent) shape: 4e-4 off the true average in CCM; ours are the true averages.

## 4. Tests

diode and capacitor currents (the output-capacitor RMS of the Ćuk only in CCM), C1 voltage, source current, powers; the minimum inductances. `sepic` unit tests: the
three RHPZ checks above, and the existing balance tests, which hold for all three.

## 5. Control model and LTspice (2026-11-04)

`sepic_control::Plant::system` has the four rows per converter (section 2, with the C1 ESR and the winding resistances in series); in peak current mode the on-time
slope of i1 + i2 follows the winding-2 voltage (v_C1 − v_out for the Ćuk, V_in + v_C1 − v_out for the Zeta), a v̂_out term in the d̂ feedback that the SEPIC does not
have. The drop in series with the output path (diode and fed-back loss) enters the duty column. Tests: voltage-mode DC gain, current-source DC gains and
g_m, the transfer function vanishing at the stage's zero (the plant and the stage agree), suggestions giving a loop.

The Ćuk and the Zeta have the same L1-C1-L2 inner-loop pair as the SEPIC in peak current mode: at 2867 Hz with ζ = −0.044 for the design below (the SEPIC: 2682 Hz,
−0.038), K11 flags it for all three (the finder keeps any pole in the right half plane, also a real one) and the same damper cures it (suggested Rd 2.70 Ω, Cd 71 µF here,
the SEPIC's numbers: the C1 loop is the same circuit).

LTspice 26.0.2, closed loop, Vin 9 V, 12 V / 1.5 A, 100 kHz, separate inductors 109 / 91 µH (the ideal-model values of the report test), C1 17.7 µF, gm type II, input filter and LISN as exported:

- Ćuk, damper 2.70 Ω / 71 µF: V(OUT) −11.99 V flat before the step (L1 1.06 A, L2 0.75 A: half load), dip 0.86 V, recovery to −12.01 V.
- Ćuk coupled (k 0.95, damper 0.452 Ω): same, dip 0.9 V.
- Zeta without a damper: oscillates violently (L1 −6.4…+3.9 A) with COMP held fixed as well (inner loop alone), also without the input filter: the pair above, limit-cycling.
  Open loop (gate at the app's duty) the Zeta stage itself is right: 11.66 V with the losses, L1 2.04 A, L2 1.46 A.
- Zeta with the suggested damper (separate: 2.70 Ω / 71 µF; coupled k 0.95: 0.452 Ω / 71 µF): V(OUT) 12.012 V flat before the step (L1 1.06 A, L2 0.75 A), dip to about 11.4 V (0.6 V) on the 50 → 100 % load step, back at 12.05–12.08 V after 3 ms. The first damper run (0.336 Ω, from the wrong first model) settled too.
- Reading note: with the Zeta's pulsed input current the converter return PGND bounces by about ±1 V against the chassis through the LISN inductance while it oscillates: read
  V(OUT) and V(COMP) against PGND, or look at the inductor currents.
