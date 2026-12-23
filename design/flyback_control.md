# Flyback control loop (tab 7, `opd-core::control`)

Started 2026-10-23. Peak current mode at a fixed frequency, the usual control of an isolated flyback, with
a TL431 error amplifier driving an optocoupler (type II network) on the main output. Own derivation.

## 1. What it covers
- CCM and DCM (the slider reaches light load); every output, referred to the main one
- the whole tab 5 bank of every output (ESR and ESL of each part)
- taken from tabs 1-5 as built, at the slider's operating point, with the fed-back losses
- the same rules, plus slope compensation, Rs and R_D, rounded to standard values
- margins checked at Vin min / max × full / 10 % load

## 2. Power stage (CONSISTENT: own derivation, checked by tests)
All at the main output's winding: n = Np/Ns_main = V_R / (Vout_main + Vf_main); other outputs referred
by (Ns_k/Ns_main)². COMP voltage v_c; Ri = a_cs·Rs (COMP volts per primary ampere; a 384x-type controller
divides COMP by 3, a_cs = 3); slope compensation Se at the sense pin, Se_c = a_cs·Se at COMP.

**CCM.** The comparator ends the on-time when Ri·I_pk + Se_c·d·Ts = v_c. The average magnetising
current is I_m = I_pk − ΔI/2 with ΔI = Vin·d·Ts/Lp, and the secondary current (main-referred, all outputs)
is i_out = n·(1 − d)·I_m, d = V'/(Vin + V'), V' = n·V. So

    i_out(V, v_c) = n·(1 − d)·[(v_c − Se_c·d·Ts)/Ri − Vin·d·Ts/(2·Lp)]

and its partial derivatives are the current-source gain and output conductance:

    gm    = ∂i_out/∂v_c = n·(1 − D)/Ri
    g_out = −∂i_out/∂V  = n²·(1 − D)²/Vin · [I_m + (1 − D)·(Se_c·Ts/Ri + Vin·Ts/(2·Lp))]

Main output / COMP = gm / (g_load + g_out + Y_caps(s)), times the two effects the averaged steady state
cannot give (Ridley's current-mode model, CONSISTENT with the literature):
- right-half-plane zero (1 − s/ω_z), ω_z = (1 − D)·V_R / (D·Lp·I_m), which is the textbook
  (1 − D)²·R·n²/(D·Lp) for a resistive load;
- sampling double pole at fsw/2: 1 / (1 + s/(ω_n·Q) + s²/ω_n²), ω_n = π·fsw, Q = 1/(π·(Mc·(1 − D) − 0.5)),
  Mc = 1 + Se_c/Sn, Sn = Ri·Vin/Lp. Mc·(1 − D) ≤ 0.5 means subharmonic oscillation.

Checks (tests): the textbook limit (Se = 0, Lp → ∞) G0 = R·n·(1 − D)/(Ri·(1 + D)), pole (1 + D)/(R·C);
gm and g_out/gm against finite differences of `flyback::operate` (load step at fixed voltage, voltage step
at fixed currents), within 1e-4.

**DCM.** Every cycle starts from zero: I_pk = v_c/(Ri + Se_c·Lp/Vin) and i_out = ½·Lp·I_pk²·fsw / V, so
gm = Lp·I_pk·fsw/(V·(Ri + Se_c·Lp/Vin)) and g_out = i_out/V (the output pole is 2/(R·C) for a resistive
load). Not modelled: the DCM RHP zero and high-frequency pole (both near or above fsw).

g_load = Σ (Ns_k/Ns_main)²·I_k/Vout_k (each load as a resistor; the rectifier drop as a fixed voltage).

## 3. Compensator (CONSISTENT: standard circuit analysis, ideal TL431)
TL431 with ideal gain: its cathode follows −Z_f/R_FBT·v_out, Z_f = (R_COMP + 1/sC_COMP) ∥ 1/sC_HF.
- LED from a clamped supply (no fast lane): i_LED = −v_k/R_D → COMP/v_out = CTR·R_pull/R_D·Z_f/R_FBT.
- LED from Vout (fast lane): i_LED = (v_out − v_k)/R_D → CTR·R_pull/R_D·(1 + Z_f/R_FBT).
- Optocoupler pole 1/(1 + s/ω_opto). Phase shown without the −1 of the negative feedback, so the margin
  is 180° + phase at the crossover.

LED headroom: the optocoupler must pull COMP through its range (v_comp) with the LED fully on:
R_D ≤ CTR·R_pull·(V_LED supply − V_F,LED − 2.5 V)/v_comp (2.5 V: TL431 minimum cathode voltage).

### 3.1 Feedback modes (maintainer's review 2026-10-24, item C1; `control::Mode`)
| Mode | Compensator COMP / Vout | Reference | Regulated output |
|---|---|---|---|
| Optocoupler + TL431 | as above | TL431 2.495 V | main output, isolated |
| Take-over winding (primary side) | Z_f/R_FBT (ideal inverting error amplifier, network from its output to its input) | controller's error amplifier, 2.5 V (GUESS, typical 384x) | main output = a winding on the primary 0 V that also feeds the controller; the isolated outputs follow by their turns |
| Secondary-side controller | Z_f/R_FBT | 2.5 V (GUESS) | main output; the gate drive crosses the barrier |

The power stage model is the same for all three (the main output is the regulated one). In the error-amplifier
modes the crossover target is not held below half the optocoupler pole, and the LED headroom check is off.
Not modelled: the error amplifier's own gain and pole, the take-over winding's controller supply current and
its peak-charging error (its voltage follows the leakage spike; the app's ideal coupling gives the same
voltage as the other outputs per turn), cross-regulation.

## 4. Suggestions (at Vin min, full load: largest duty, lowest RHP zero)
1. Slope compensation for Q = 1: Mc = (0.5 + 1/π)/(1 − D) (none if that is below 1, none in DCM); Se
   rounded up to two figures.
2. Rs so that the sense peak with the ramp is 80 % of the limit: Rs = 0.8·V_cs,max/(I_pk + (Mc − 1)·ΔI),
   E24 rounded down. (The sense resistor's loss Rs·I_rms² is now in the tab 6 budget, under "Current
   sense", and in the fed-back losses.)
3. Divider: the E96 pair (R_FBB 5-20 kΩ, R_FBT) whose setpoint V_ref·(1 + R_FBT/R_FBB) is closest to Vout
   (2026-10-24; before, R_FBB stayed 10 kΩ and R_FBT alone was rounded: the maintainer's 16 V rail regulated at
   15.90 V, now 57.6k / 10.7k → 15.96 V; the best E96 pair for 12 V from 2.5 V is 0.36 % off). A setpoint more
   than 1 % off is flagged; tab 7 shows it. R_D = 0.8 × its headroom limit, E24 down.
4. Crossover target: the lowest of RHPZ/5, fsw/10 and (optocoupler mode) the optocoupler pole/2. Zero R_COMP·C_COMP on the
   power stage pole; pole R_COMP·C_HF on the lower of the ESR zero and the RHPZ (at most fsw/2).
   R_COMP for unity loop gain at the target (bisection; the network scales with it), E24; C_COMP and C_HF
   from it, E12.

Standard values keep the suggestions discrete: with the losses fed back (Rs changes its own loss, so the
peak current, so Rs), following the suggestions settles or cycles, and `opd_core::settle` keeps the
smallest Rs of a cycle.

## 5. Checks
At Vin min and max, full and 10 % load: crossover found, phase margin ≥ 45°, gain margin ≥ 10 dB (when
the phase reaches −180° inside the sweep, 10 Hz to fsw), no subharmonic instability (CCM); the sense peak
below the limit at full load; R_D within the LED headroom.

## 6. First result (2026-10-23, default example: ETD44, 50 : 9 : 4, 12 V main, suggestions followed)
Rs 0.36 Ω (sense peak 0.75 V of 1 V, 0.49 W), Se 0.014 V/µs (Mc 1.52, Q 0.95), R_FBT 38.3 kΩ, R_D 4.7 kΩ,
R_COMP 130 kΩ, C_COMP 15 nF, C_HF 180 pF. RHP zero 6.9 kHz, power stage pole 91 Hz, ESR zero 42 kHz.

| Vin | Load | Mode | Crossover | Phase margin | Gain margin |
|---|---|---|---|---|---|
| 85 V | 100 % | CCM | 1.31 kHz | 61° | 11.4 dB |
| 85 V | 10 % | CCM | 1.30 kHz | 68° | 20.0 dB |
| 375 V | 100 % | CCM | 1.93 kHz | 61° | 15.2 dB |
| 375 V | 10 % | DCM | 1.24 kHz | 71° | 26.8 dB |

Efficiency at 85 V, full load: 87.1 → 86.7 % with the sense resistor.

## 7. Not modelled yet
TL431 open-loop gain and pole, the controller's own error amplifier (COMP pin pulled directly), the input
filter's interaction (tab 8), load step response (F13), cross-regulation of the unregulated outputs.
