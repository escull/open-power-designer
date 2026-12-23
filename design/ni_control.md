# Control loop for the buck / boost family (tab 7)

Code: `opd-core::ni_control` (model, suggestion, checks), `opd-app::ni_control_tab` (tab). Built 2026-10-25 (slice 2,
part 4). Maintainer's choices: both control modes, both amplifier types, crossover limited by the RHP zero with a check.
Reuses the flyback's Bode sweep conventions, margins, E-series rounding and E96 divider (`control.rs`).

## 1. Choices on the tab

- Mode: peak current mode (current sense R_s, gain a_cs to COMP, slope ramp S_e, current limit) or voltage mode
  (PWM ramp V_m).
- Error amplifier: transconductance g_m (network from COMP to ground) or op-amp (network from the output to the
  inverting input).
- Compensation: Z_f = (R_c + 1/sC_c) ∥ 1/sC_hf, plus an optional feed-forward branch R_ff + C_ff across the top
  divider resistor R_t (C_ff = 0: type II; C_ff > 0: type III).

## 2. Power stage models (control → output, magnitudes)

Notation: D duty, D' = 1 − D, R = Vout/Io (DC load), Z_C(s) the output bank of tab 5 (all parts, ESR and ESL),
Z_o = R ∥ Z_C, f_sw switching frequency, T_s = 1/f_sw.

### 2.1 Voltage mode, CCM: canonical averaged circuit (Erickson & Maksimović, Fundamentals of Power Electronics, ch. 7-8)

  G_vc(s) = (1/V_m) · e(s)·M · Z_o / (Z_o + s·L_e + R_e)

| Topology | e(s)·M | L_e | R_e | RHP zero |
|---|---|---|---|---|
| buck, sync buck | Vin | L | R_s | none |
| boost | V/D' · (1 − s·L/(D'²R)) | L/D'² | R_s/D'² | D'²R/(2πL) |
| inverting buck-boost | V/(D·D') · (1 − s·D·L/(D'²R)) | L/D'² | R_s/D'² | D'²R/(2πDL) |

LC resonance f_0 = 1/(2π√(L_e·C)). R_s: series loss resistance (C5).

### 2.2 Peak current mode (CCM and DCM), and voltage mode in DCM: current-source model

  G_vc(s) = g_m / (1/R + g_out + Y_C(s)) × (1 − s/ω_z) [boost, inverting, CCM] × F_h(s) [current mode, CCM]

g_m = ∂I_o/∂v_c and g_out = −∂I_o/∂V_out are the derivatives (central differences, step 1e-6) of the steady-state
output current (own derivation, C3):

- Current mode CCM: I_pk = (v_c − S_e,c·D·T_s)/R_i, I_L = I_pk − a·D·T_s/(2L), D = b/(a + b); I_o = I_L (buck) or
  I_L·D' (boost, inverting). R_i = a_cs·R_s (COMP volts per inductor ampere), S_e,c = a_cs·S_e.
- Current mode DCM: t_on = v_c/(R_i·a/L + S_e,c), I_pk = a·t_on/L, t_off = I_pk·L/b; I_o = ½·I_pk·(t_on + t_off)/T_s
  (buck) or ½·I_pk·t_off/T_s (boost, inverting).
- Voltage mode DCM: the same triangle with t_on = d·T_s; g_m = (∂I_o/∂d)/V_m.

a, b: on- and off-time inductor voltages of the ideal stage (buck a = Vin − Vout, b = Vout + Vf; boost a = Vin,
b = Vout + Vf − Vin; inverting a = Vin, b = Vout + Vf).

Check (unit test, sync buck CCM): g_m = 1/R_i and g_out = S_e,c·T_s/(R_i·Vin) + T_s·(1 − 2D)/(2L), to 1e-5.

Sampling double pole (Ridley): F_h = 1/(1 + s/(ω_n·Q) + s²/ω_n²), ω_n = π·f_sw, Q = 1/(π·(m_c·D' − 0.5)),
m_c = 1 + S_e,c/S_n, S_n = R_i·a/L. m_c·D' ≤ 0.5: subharmonic oscillation (flagged).

## 3. Compensator (COMP / Vout, the negative sign left out)

- Op-amp: G_c = Z_f / Z_t, with Z_t = R_t ∥ (R_ff + 1/sC_ff).
- gm amplifier: G_c = g_m,ea · Z_f · R_b / (R_b + Z_t).
- Loop T = G_vc · G_c; phase margin = 180° + ∠T at |T| = 1; gain margin = −|T| (dB) where ∠T = −180°. Sweep 10 Hz to
  f_sw, log-spaced, phases unwrapped.

## 4. Suggestion (designed at Vin min, full load, on the ideal stage; voltage mode CCM at the highest-gain corner, C14)

1. Current mode: m_c = (0.5 + 1/π)/D' for Q = 1 (none if ≤ 1, none in DCM); R_s = 0.8·V_cs,max / (I_pk + (m_c − 1)·ΔI)
   (E24, down); S_e = (m_c − 1)·R_s·a/L (E24, up).
2. Divider: E96 pair closest to Vout (flyback's `divider`), R_b 5-20 kΩ.
3. Crossover f_c = min(f_sw/10, f_RHPZ,min/5), f_RHPZ,min the lowest RHP zero of the full-load corners.
4. Current mode, type II: zero f_z1 on the stage pole (1/R + g_out)/(2πC); pole f_p2 at the lowest of the ESR zero, the
   RHP zero and f_sw/2.
5. Voltage mode CCM, type III: zeros f_z1 = f_0/2 (R_c C_c) and f_z2 = f_0 (feed-forward branch); poles f_p1 at the
   ESR zero (at most f_sw/2, at least 1.5·f_0; feed-forward branch) and f_p2 = f_sw/2 (R_c C_hf). The feed-forward
   branch: op-amp R_ff = R_t/(k − 1), C_ff = 1/(2π·f_z2·(R_t + R_ff)), k = f_p1/f_z2; gm amplifier the same with the
   pole at 1/(2π(R_ff + R_t∥R_b)C_ff), so k ≤ (R_t + R_b)/R_b, else R_ff = 0.
6. R_c for |T(f_c)| = 1 (bisection; Z_f scales with R_c at fixed time constants); E24 nearest; C_c, C_hf, C_ff E12.

Unit test: for every topology × mode × amplifier (starting banks), the suggestion crosses within 35 % of f_c with
≥ 45° phase margin at Vin min, full load. First try put f_p1 on the RHP zero (a classic choice): boost voltage mode
then had only 41°; on the ESR zero it has 52-54° and 16 dB gain margin.

## 5. Checks

At Vin min and max × full and 10 % load (400-point sweep): no crossover; phase margin < 45°; gain margin < 10 dB;
current mode CCM subharmonic (m_c·D' ≤ 0.5); crossover above a third of the RHP zero (C9). Full load: sense peak
R_s·I_pk + S_e·t_on above the current limit. Divider setpoint more than 1 % off.

## 6. Assumptions (numbered; the tab refers to them)

| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| C1 | Small-signal models of the averaged stage; valid up to about f_sw/2 (the sweep goes to f_sw for the margins). | CONSISTENT (standard) | Above f_sw/2 the plots are indicative only. |
| C2 | Voltage mode CCM by the canonical circuit with the real output bank; load as R = Vout/Io (resistive). | CONSISTENT | A constant-current (electronic) load removes the load damping: a sharper LC peak. |
| C3 | Current mode and DCM as a current source with g_m, g_out from the steady state (own derivation, checked by hand for the sync buck). Ridley's sampling pole in CCM. Not the full Ridley model (no feed-forward of Vin, no extra high-frequency terms). | CONSISTENT | Small differences from Ridley's complete model near f_sw/2. |
| C4 | RHP zero from the ideal stage (Point::f_rhpz); in DCM the RHP zero and the high-frequency pole are left out (they sit near or above f_sw). | CONSISTENT | — |
| C5 | Voltage mode damping by one series resistance R_s = (inductor copper + main FET conduction + synchronous FET channel) / I_L,rms², from the tab 6 budget at the point; the diode is a fixed drop (no damping). | GUESS (lumped) | Real damping also comes from the core loss and the capacitor ESR (the ESR is already in Z_C). |
| C6 | Error amplifier ideal apart from g_m (infinite gain, no pole of its own); comparator and driver delays left out. | GUESS | A finite gain lowers the low-frequency loop gain; an amplifier pole near f_c costs phase. |
| C7 | Phase shown without the −1 of the negative feedback (margin = 180° + phase), as on the flyback's tab. | stated convention | — |
| C8 | Suggestions on the ideal stage at Vin min, full load (lowest RHP zero, largest duty); checks on the fed-back stage. | stated choice (as L5) | — |
| C9 | Crossover at most a fifth of the lowest RHP zero (suggestion) and flagged above a third (check). | GUESS (rule of thumb) | — |
| C10 | Current sense in the switch path: sense loss R_s·I_sw,rms² in the tab 6 budget (current mode only). Controllers that sense the inductor or use R_DS(on) sensing: set a_cs and R_s to the equivalent and accept the extra loss shown, or 0. | GUESS | Overstated loss when sensing is lossless. |
| C11 | Starting values: reference 0.8 V, g_m 1 mS, ramp 1 V, current limit 0.2 V, a_cs = 1 (a typical integrated controller). | GUESS (placeholders) | Enter the controller's datasheet values; the suggestions follow. |
| C12 | Inverting buck-boost: magnitudes throughout; the negative output needs a level shift or a controller referenced to the negative rail (not modelled). | stated limitation | The level-shift circuit adds its own gain and poles. |
| C14 | (added 2026-10-26, maintainer's question after the forward's tab 7) Voltage mode CCM: the network is designed at the input corner where the stage's low-frequency (modulator) gain is highest: Vin max for the buck (gain ∝ Vin), Vin min for the boost and inverting stages (V/D', V/(D·D')). Without input feed-forward that gain moves with Vin; designed at the highest gain the crossover only falls at the other corner. Source: Sipex / MaxLinear ANP-15 ("the compensation design needs to be done at the highest Vin since this will give the designer the highest gain … stable over the whole input range"); TI datasheets with input voltage feed-forward (TPS40077, LM5145) remove the Vin term for this reason. Compared at the low-frequency gain, not at the crossover (near the LC resonance its peak would decide: found with the boost). Test `voltage_mode_designed_at_the_highest_gain`: buck 18-60 V, designed at Vin min the crossover moves from 29 kHz (18 V) to 65 kHz (60 V) with 33° phase margin; designed at Vin max 11 kHz / 58° and 29 kHz / 51°. Current mode stays at Vin min (the slope compensation's worst case). | CONSISTENT (standard practice) | A controller with input voltage feed-forward (ramp ∝ Vin) keeps the gain flat: Vin min would then do and give a higher crossover there. |
| C13 | Controller limits (added 2026-10-25, maintainer's buck run R2): max duty 90 %, min on-time 100 ns, min off-time 200 ns as starting values. Tab 2 flags a full-load duty above the max at Vin min or max; tab 7 flags t_on = D·T_s below the minimum and t_off = T_s − t_on (the whole rest of the period, DCM included) below the minimum, at Vin min and max, full and 10 % load. The LTspice controller resets at the max duty. | GUESS (placeholder values; the checks are exact for the stage model) | Enter the controller's datasheet values. Leading-edge blanking and propagation delay are only in the minimum on-time, not in the loop model (C4). |

## 7. Hand check (buck 18–36 V → 12 V / 4 A, 300 kHz, current mode, gm amplifier, suggestions, Vin 36 V full load)

R_i = 1 × 30 mΩ; DC gain ≈ (1/R_i)/(1/R + g_out) ≈ 33.3 / 0.34 ≈ 98 → 39.8 dB (tab 38.7 dB: g_out adds a little).
Crossover 29.0 kHz (target 30 kHz), phase margin 76°, gain margin 16 dB; corners 13-16 dB, 76-89°.
