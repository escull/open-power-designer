# SEPIC: control loop (slice 6, tab 7)

Code: `opd-core::sepic_control` (model), `opd-app/src/sepic_control_tab.rs` (tab). Built 2026-11-03. Loop parts, compensator, suggestions and checks are the non-isolated family's (`ni_control::{Build, Mode, Amp, Suggestion, Problem}`,
`control::{margins, e_series, divider}`): peak current mode or voltage mode, gm or op-amp error amplifier, type II / III network, Bode plots, margins at Vin min / max, full and 10 % load. The power stage (COMP → output) is the SEPIC's.

## 1. Assumptions (for the manual)

- K1 CCM: the averaged four-state model, own derivation. States i1, i2 (both into the switch node / diode node side as in `sepic_stage.md` E2), v_C1 and v_out. Averaged winding voltages
  v1 = V_in − (1−D)(v_C1 + e·i1 + V_o'), v2 = D·v_C1 − D·e·i2 − (1−D)·V_o' (e = C1's ESR, V_o' = V_out + V_f + the fed-back drop); C1 charges with (1−D)i1 − D i2; the output node takes (1−D)(i1 + i2) into
  the real output bank (ESR, ESL) in parallel with the load. The windings' inductance matrix is [[L1, M], [M, L2]] (M = k·L_w for the coupled inductor, 0 for separate ones; the difference mode of a coupled inductor
  therefore has the leakage inductance and rings with C1, E11), with the windings' DC resistances (tab 3). Not in the small-signal model: the FET's and diode's drops (they are in the stage's operating point only).
- K2 Voltage mode: d̂ = v̂_c / V_m. Checked against the steady state: the DC gain is V_in/(1−D)² per ramp volt (test, separate and coupled), the zero of the model on the real axis is the stage's right-half-plane zero (`sepic::rhpz`, the cubic
  of E10) to 0.2 % without the diode drop (with the start design's 0.5 V the two differ by 4.5 %, because the cubic leaves V_f out of V_o').
- K3 Peak current mode, CCM: the sensed current is the switch current i1 + i2. Its peak is held at (v_c − S_e·D·T)/R_i and its average is the peak minus ½·m_on·D·T, with m_on the on-time slope of i1 + i2 (from the inductance matrix and V_in, v_C1).
  Perturbing gives d̂ from v̂_c, î1 + î2 and v̂_C1 (through m_on). The sampling double pole at fsw/2 has Q = 1/(π(m_c(1−D) − ½)), m_c = 1 + S_e/(R_i·m_on) (Ridley, as the other stages). The DC gain equals g_m/(1/R + g_out) with g_m = (1−D)/R_i and g_out the derivative
  of the steady-state output current (tests).
- K4 DCM: a current source g_m·v_c into the bank, the load and its own output conductance, from I_o = V_in²·t_on²·f/(2·L_p·V_o') (E4), L_p = L1 ∥ L2 of the ripple inductances; t_on = d/f (voltage mode) or v_c/(R_i·V_in/L_p + S_e) (current mode). No RHP zero in DCM (as the stage model).
- K5 Compensator, error amplifier, divider, sense resistor, controller limits (max duty, minimum on/off time) as in `ni_control` (C1-C14 there). The max duty set here is the one tab 2 checks.
- K6 Suggestions, designed at Vin min, full load on the ideal stage: slope ramp for Q = 1 at the sampling pole, R_s for a sense peak of 80 % of the limit with the SEPIC's switch peak (i1 + i2) and the slope from m_on, divider, crossover at the lower of fsw/10 and the lowest RHP zero / 5; current mode type II
  (zero on the stage pole, pole on the lowest of the ESR zero, the RHP zero and fsw/2), voltage mode type III (zeros at half and at L_p/(1−D)²·C_out's resonance, poles at the ESR zero and fsw/2), R_c for unity gain at the crossover, E-series values.
- K7 The series resistances of the loop model are the tab 3 windings' DC resistance and the C1 bank's ESR (tab 5), taken at the budget's operating point (as-built parts).
- K8 The sense resistor Rs·I_sw,rms² joins the loss budget (tab 6) in current mode, as a loss the stage carries.
- K9 Voltage mode is possible but poor: the right-half-plane zero and the LC resonance of a SEPIC lie close together (start design: resonance 1 kHz, zero 5–13 kHz), so the crossover (a fifth of the zero) lands on the resonance, the loop gain stays near 0 dB over a decade
  and can cross 0 dB more than once. Only the first crossover is judged (as the other families). Peak current mode is the recommended one; the tab says so.
- K11 Stability of the stage with the current loop closed (added 2026-11-04, §3; the Ćuk and the Zeta have the same pair, `cuk_zeta_stage.md` §5; the finder keeps any right-half-plane pole, real or complex): the complex poles of the 4-state model are the roots of det M(s) (Muller from several starts around the C1 resonance and the output LC); a pair with damping ratio ζ < 0.02 is flagged in peak current mode, CCM, at the four check corners, together with the C1 series resistance that gives ζ ≥ 0.05 (bisection to 5 Ω). The sampling double pole is left out (modes near fsw/2 are not judged). Voltage mode has no inner loop and is not flagged.
- K10 Not modelled: the amplifier's own poles, the RHP zero and high-frequency pole in DCM, the input filter, the C1 branch's effect in DCM, load steps (the numbers are in the loop's bandwidth and margins only).

## 2. Tests

`opd-core`: DC gain in every model, current-mode g_m, the real-axis zero against the stage's RHPZ, suggestions give a crossover (current mode: near the target with PM > 40°), checks flag a wrong divider and an over-limit sense peak. The budget test for the sense loss is in `sepic_budget`.
`opd-app`: the tab draws in both modes, the sense resistor joins the budget in current mode only, full load clean and the 10 % corners at least 35°, project round trip.

## 3. Finding 2026-11-04: the C1 resonance is unstable in peak current mode (tab 7 does not see it)

Found by the LTspice export of the default 9 V in, 12 V / 1.5 A, 100 kHz design (separate ferrite inductors, tab 7 suggestion: Rs 24 mΩ, 47 mV slope, gm type II, tab 7 says crossover 838 Hz, PM 65°, GM 16.7 dB).

- CONFIRMED (switching simulation): the closed loop never settles. The output swings 9–15 V and the inductor currents ±8 A at about 2.5 kHz for the whole run (13 ms after the start-up), COMP leaves its 0–0.2 V clamp. The "load step dip 8.6 V / overshoot 16.1 V" seen earlier was this oscillation, not a step response. With the voltage loop opened (fixed COMP threshold) the inductor currents oscillate the same way, so the cause is the inner current loop.
- CONFIRMED (model): the poles of the 4-state averaged model with the peak current loop closed (roots of det M(s), `Plant::ccm_at`'s matrix with the kx terms) include a pair in the right half plane: s = +668 ± j16841 s⁻¹ (2.68 kHz, ζ = −0.04). Without the inner loop the same mode has ζ = +0.001 (L1–C1–L2 series resonance, f = 1/(2π√(L1L2/(L1+L2)·C1))).
- CONSISTENT: why tab 7 misses it: COMP→V_out shows only a small kink (3 dB) at 2.7 kHz because the unstable pair almost cancels against a zero, so the Bode margins (computed from the loop gain only) look healthy. A pole-zero cancellation hides an unstable internal mode.
- Sensitivity of ζ (model): slope compensation helps only slowly (ζ −0.04 at 4.7 kV/s, −0.012 at 50 kV/s, +0.006 at 200 kV/s); C1 ESR needs about 0.3 Ω for ζ = 0, switch + sense resistance 0.2 Ω; larger or smaller C1, coupled inductors (k 0.5–0.95) do not cure it (ζ −0.02…−0.06).
- CONFIRMED (discriminating test, prediction written first): with C1 ESR set to 1 Ω the model gives ζ = +0.11 and LTspice then settles at 12.03 V; the 50 % → 100 % load step dips the mean output by about 0.9 V (tab 7's small-signal estimate: about 1 V) and recovers in 3–4 ms. So the export, the plant gain and the compensation are consistent with tab 7 once the C1 mode is damped.
- The FRA of the unstable circuit (crossover 701 Hz, PM 56°, gain margin −0.8 dB at 1.4 kHz, flat ~0 dB from 0.6 to 3.3 kHz) is meaningless above about 1 kHz because of the limit cycle; below 840 Hz it is within 1.3–3 dB of the model.
- Reading note: the generated .tran starts saving at 0.8·tset (4.77 ms), so waveform times in the raw file are shifted by that.

Done 2026-11-04: K11 (`Plant::complex_poles` / `weak_pole` / `esr_for_damping`, `Problem::ResonanceUnstable`, shown in tab 7 and the report); test `c1_resonance_is_unstable_in_peak_current_mode` reproduces the LTspice case (2.68 kHz, ζ −0.04, ESR for ζ 0.05 between 0.3 and 1 Ω; 1 Ω gives ζ about 0.11). The start design (6–15 V, 300 kHz) is flagged too (ζ −0.09 at 6 V, full load). Remedy built the same day: a damper across C1 (`design/sepic_damper.md`), suggested by tab 7, owned by tab 2, in the budget, BOM and LTspice export; checked in LTspice (the loop then settles).

Decided (the same day, by default; the maintainer may overrule): the remedy is the damper branch across C1; a high-ESR C1 or voltage mode (K9) remain the alternatives the tab 7 message names.
