# Control loop for the forward family (tab 7, slice 3)

Code: `opd-core::fwd_control` (model, suggestion, checks), `opd-app::fwd_control_tab` (tab). Built 2026-10-26 (slice 3,
step 7). The loop is the buck family's (`design/ni_control.md`, C1-C13): both modes, both error amplifiers, type II /
type III, the same plant models, Bode sweep, margins, standard values and checks. The forward's output side is a
buck at V' = Vin/n − Vf (`design/forward_stage.md`, F1-F10), so its plant is used unchanged; this note covers what
the forward changes. Shared code: `ni_control::network` (crossover, zeros, poles, R_c) and `ni_control::loop_problems`
(the per-point checks) were split out of the buck family's `suggest` and `check` for this; the buck family's results
did not change (its tests pass unchanged).

## 1. Current sense on the primary (G1-G3)

The sense resistor R_s sits in the main switch's source (the two-switch stage's low-side switch). During the on-time
it carries the secondary current reflected to the primary plus the magnetising current:

    i_sw(t) = i_L(t)/n + i_m(t),   i_m rising at Vin/Lm
    single / two-switch: i_m from 0 to I_m;   active clamp: from −I_m/2 to +I_m/2   (I_m = Vin·t_on/Lm)

Referred to the output inductor current (the buck model's R_i·i_L), with n = N1/N2:

    R_s' = R_s / n                       (sense resistor seen by i_L)
    S_e' = S_e + k·R_s·Vin/Lm            (slope ramp at the sense input, V/s)
    R_i = a_cs·R_s',  S_e,c = a_cs·S_e'  (COMP volts per inductor ampere; COMP slope)

So the magnetising current is slope compensation the stage brings itself. In the sampling (m_c) its whole slope counts
(k = 1): m_c = 1 + S_e,c/S_n, S_n = R_i·(V' − Vout)/L. For the operating point, and so for g_m and g_out (C3), the
active clamp's ramp starts at −I_m/2: the sensed peak holds only half of it, k = ½ there (the plant is built twice:
m_c and Q with k = 1, g_m and g_out with k = ½).

Sense peak at full load (checked against the current limit) and the sense loss (in tab 6's budget, group "Current
sense"):

    V_cs = R_s·I_sw,pk + S_e·t_on,   I_sw,pk = I_L,pk/n + i_m(t_on)
    P_Rs = R_s·I_sw,rms²

## 2. Suggestion (G4, G7)

Designed on the ideal stage as built (tab 3's ratios and Lm; C8):

1. Current mode, at Vin min, full load: m_c = (0.5 + 1/π)/D' (Q = 1 at fsw/2; none in DCM). The ramp needed over the
   on-time, in primary amperes, is (m_c − 1)·ΔI_L/n; the magnetising current gives I_m of it first:

       ramp = max(0, (m_c − 1)·ΔI_L/n − I_m)
       R_s  = 0.8·V_cs,max / (I_sw,pk + ramp)      (E24, down)
       S_e  = ramp·R_s / t_on                      (E24, up; 0 if no ramp is needed)

2. Divider: E96 pair for Vout (as the buck family's).
3. Crossover f_c = fsw/10 (no RHP zero: the output side is a buck).
4. Network as the buck family's (`network`): current mode type II, zero on the stage pole, pole on the lower of the
   ESR zero and fsw/2; voltage mode type III, zeros at f_0/2 and f_0, poles at the ESR zero (between 1.5·f_0 and fsw/2)
   and fsw/2; R_c for |T(f_c)| = 1.
5. Voltage mode in CCM is designed at **Vin max**, full load (G7). Its modulator gain is ∝ V' ∝ Vin (no input
   feed-forward): designed at Vin min on the 36-75 V test input, the crossover moved from 19 kHz to 33 kHz at Vin max and
   the phase margin fell to 38-40°. Designed at Vin max, it is 19 kHz there (50-52°) and about 10.5 kHz at Vin min
   (56-58°).

Margin reserve (2026-12-21): the suggestion is made on the ideal stage and the checks use the stage with its losses fed
back, which has about 1.5° less phase margin at Vin min, 10 % load (active clamp, voltage mode, ETD29: 46.5° ideal,
44.97° fed back, against the 45° limit, which the tab printed as "45° (at least 45°)"). `suggest` therefore lowers the
crossover target in steps of 0.93 (at most 10) until every corner keeps `PM_RESERVE` = 3° above the limit on the ideal
stage, without adding problems, and keeps the best candidate if none gets there. Messages show one decimal when the margin
rounds to the limit (`ni_control::pm_text`).

## 3. Checks (Vin min and max, full and 10 % load, with the fed-back losses)

The buck family's (C1-C13): setpoint; current limit at full load (with the forward's sense peak); minimum on- and
off-time; subharmonic oscillation; no crossover; phase margin ≥ 45°; gain margin ≥ 10 dB. Plus:

- **Controller's largest duty** (G6): the stage's duty at Vin min and max, full load, above the controller's limit.

## 4. Assumptions (numbered; the tab refers to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| G1 | The loop is the buck family's on the output side (C1-C13 apply): the forward's plant is the buck's at V' = Vin/n − Vf with the output inductor and bank of tabs 3 and 5. Voltage mode CCM's gain uses V' as the buck's uses Vin (the rectifier drop left out of the small-signal gain; exactly it is Vin/n, about Vf/V' = 1-2 % more). | CONSISTENT (standard: a forward is a buck-derived converter) | — |
| G2 | Current sensed in the main switch (primary): R_s/n referred to the output inductor current, the magnetising ramp R_s·Vin/Lm added to the slope ramp. | CONSISTENT (follows from the currents of `forward.rs`) | Sensing on the secondary (a current transformer, or the output inductor) has no magnetising ramp: set it by using a large Lm or add the ramp by hand. |
| G3 | Active clamp: the magnetising ramp counts fully in the sampling (m_c, Q), half in the operating point (g_m, g_out; it starts at −I_m/2). The clamp capacitor's slow dynamics are left out. | CONSISTENT | The clamp's L_m–C resonance (K4) adds poles and zeros (TI SLUA702). **The LTspice check (2026-10-26, `design/forward_ltspice.md` §4.1) shows the active clamp in current mode oscillating at 11-12.5 kHz with the app's design: tab 7's margins are not valid for it.** Voltage mode was stable. Open item. |
| G4 | Slope for Q = 1 at Vin min, full load on the ideal stage; the magnetising current is used first. | stated choice (as the buck family's) | — |
| G5 | Voltage-mode damping: transformer and output inductor copper, main FET conduction and the synchronous rectifiers' channels over I_L,rms² (from tab 6 at Vin min, full load), the primary terms referred by energy. | GUESS (lumped, as C5) | As C5. |
| G6 | Controller's largest duty: 50 % for the single-switch and two-switch stages (a 384x-type controller); for the active clamp the tab 1 max duty + 5 % (at most 90 %; was 80 % until 2026-10-26, G10); it follows the stage until it is typed. | GUESS (placeholders) | Enter the controller's datasheet value. The reset limit is checked on tab 2. |
| G7 | Voltage mode CCM designed at Vin max (highest modulator gain), current mode at Vin min (largest duty, the slope compensation's worst case). | stated choice (the buck family's C14 since 2026-10-26: the highest-gain corner, Vin max for a buck-derived stage) | A controller with input voltage feed-forward (ramp ∝ Vin) keeps the gain flat: then Vin min would do. |
| G9 | (added 2026-10-26, from the LTspice check, `design/forward_ltspice.md` §4.1) Active clamp in peak current mode: the sensed switch current holds the magnetising current, which follows the clamp's state, so the clamp's dynamics enter the current loop; this model leaves them out. The active clamp starts in voltage mode (the mode follows the stage until chosen); without the clamp's parts (tab 5) current mode is flagged; with them the inner loop is in the model (G11). | CONSISTENT (LTspice: current mode oscillates, voltage mode stable) | — |
| G11 | (added 2026-10-26) The clamp's inner loop, from the averaged clamp: L_m·di_m/dt = d·Vin − (1 − d)·v_c − r_m·i_m, C·dv_c/dt = (1 − d)·i_m, so î_m/d̂ = (Vin + V_c)·sC/(s²·L_m·C + s·r_m·C + (1 − D)²), resonance (1 − D)/(2π√(L_m·C)). In current mode the sensed current holds n·î_m: an error R_i·n·î_m on COMP, with the duty from the output side d̂ = ((sL + R)/Z_o + 1)·v̂_o/(Vin/n): T_in = P·R_i·n·(î_m/d̂)·K, the stage P/(1 + T_in). Damping r_m: the clamp path ×(1 − D), the primary copper, and the core-loss resistance's series equivalent at the resonance, (ω_r·L_m)²/R_core (tab 3; it damps most). Checked: the outer margins with P/(1 + T_in), and the inner loop's own margin (wrapped to ±180°). | CONSISTENT, a screen: against LTspice (test design) the stable / unstable verdict matches in all 4 cases (48 V: 6.8 nF stable, 68 nF and 680 nF oscillate; 36 V, 6.8 nF: predicted to oscillate, then seen); the loop gain matches the FRA below 20 kHz (where the clamp barely acts) and the crossover within 25 %, but above about 25 kHz the model's T_in phase is 90-125° ahead of the one the FRA implies, cause not found. | Near the resonance the margins shown are not exact: check a current-mode active clamp with its resonance within about 2× the crossover in LTspice. |
| G10 | (added 2026-10-26) Active clamp: a load step can drive the duty to the controller's limit D_lim; the clamp then charges towards Vin·D/(1 − D), so the drain and the clamp FET reach Vin/(1 − D_lim). Checked at Vin min and max against the main FET's (×W derating) and the clamp FET's (×reset derating) ratings. With a volt-second clamp (on by default, as most active-clamp controllers) D_lim = min(D_max, D_max·Vin_min/Vin); without, D_max. No resonant overshoot counted. | CONSISTENT (LTspice, app design, 48 V, voltage mode: check 101 V, simulated peak 103.7 V; 140 V before, with an 80 % limit and no volt-second clamp) | The clamp's resonance can overshoot the steady value a little; a slow duty (soft start) keeps it lower. |
| G12 | (added 2026-11-15, maintainer: "make the current-mode suggestion safe") Active clamp in peak current mode with the clamp's parts known: if the fsw/10 suggestion fails the clamp's inner loop or the full-load (CCM) phase / gain margins at Vin min or max, the crossover is lowered by steps of 0.8 until it passes (`fwd_control::suggest`; the light-load DCM margins do not decide, they get worse with a slower loop); the tab says so in amber. Walk-through design (100-150 V, Lm 1.09 mH, 100 nF clamp, resonance 9.0 kHz): fsw/10 gave PM -82 deg, GM -24 dB; the passing crossover is 281 Hz (R_C 91 ohm, C_C 3.3 uF): full load PM 82-90 deg, GM 12-18 dB, 10 % load DCM PM 43-44 deg (still flagged). A compensator pole at 3 x fc did not help (tried). | stated choice | A lower-Q resonance (larger Lm, smaller clamp ripple, more damping) allows a faster loop; voltage mode crosses at fsw/10 with 52 deg. |
| G13 | (added 2026-12-15, closed-loop LTspice of the example requirements, `design/reviews/OPD_manual_tests_walkthrough.md` finding 58) Active clamp, voltage mode, behind an input filter: the duty moves the magnetising current through the Lm–C resonance (G11), that moves the input current î_in = D·î_m + (D/n)·î_L + (I_L/n)·d̂, and the filter's output impedance at the bus Z_b (filter and bulk bank, a stiff source behind it, `ni_emi::z_bus`) turns it into a bus voltage v̂_b = −Z_b·î_in that the stage passes on (D·v̂_b/n added to Vin/n). Solving the five unknowns: v̂_b = −Z_b·N/(1 + Z_b·K), N = D·G_m·(Vin + V_c) + D·Vin/(n²(Z_L + Z_o)) + I_L/n, K = D²·G_m + D²/(n²(Z_L + Z_o)), G_m = sC/(s²Lm·C + s·r_m·C + (1 − D)²). On the example (36-60 V, 220 nF, 82 µH / 9.4 µF with a damper) the clamp's 5.0 kHz and the filter's 5.7 kHz line up and the loop has a dip and a phase drop there: the earlier suggestion (crossover 6.7 kHz, 32 dB gain margin on paper) oscillated at 4.35 kHz in LTspice. The suggestion now scans the crossover target finely (the margins are not monotonic in it) for a candidate with no loop problem, else a safe full load, else the least bad. | CONFIRMED against LTspice's loop gain (FRA at 36 V with the gain cut to a quarter, 220 nF, 100 nF and 2.2 µF clamps, and at 60 V): gain within 1-2 dB and phase within 5-8° except in the sharp notch at the clamp's resonance (the notch is deeper in the model); the stable / unstable verdict matches LTspice for 22, 47, 100, 220 nF, and 1 µF (marginal); at 2.2 µF the model's gain margin is negative (the notch) where LTspice's FRA shows 60° of phase margin and no phase crossing. | Not in the model: DCM (light load) and current mode, where the clamp's loop is G11's; the filter's CM part and the Y capacitors; a source that is not stiff. The suggested crossover is low (133 Hz at 36 V, 229 Hz at 60 V on the example) because of the gain the interaction leaves near 2-5 kHz: moving the clamp capacitor (tab 5) or damping the filter more (tab 8) frees it. |
| G8 | The isolated feedback (optocoupler + TL431, or a secondary-side controller) is not modelled: the error amplifier and divider are as if on the output's ground. | stated limitation | The optocoupler's pole and CTR change the gain and cost phase near f_c (the flyback's tab 7 has that model; a later step can reuse it). |

## 5. Hand check (36-75 V → 12 V / 4 A, 200 kHz, Vf 0.5 V, k_m 10 %, starting banks, single-switch, current mode)

At Vin min, full load: n = 0.45·36/12.5 = 1.296, Lm = 262.4 µH, L = 40.8 µH, t_on = 2.25 µs, ΔI_L = 0.843 A,
I_m = 36·2.25 µs/262.4 µH = 0.309 A.

    m_c = (0.5 + 1/π)/0.55 = 1.488;  ramp = 0.488·0.843/1.296 − 0.309 = 0.0084 A   (the magnetising current gives 97 %)
    I_sw,pk = (4 + 0.421)/1.296 + 0.309 = 3.720 A
    R_s = 0.16/(3.720 + 0.008) = 42.9 mΩ → 39 mΩ (E24 down);  S_e = 0.0084·0.039/2.25 µs = 146 → 150 V/s
    V_cs = 0.039·3.720 + 150·2.25 µs = 0.145 V  (model 0.145 V)
    g_m = n/R_s = 33.2 S;  g_out = 5501·5 µs/(0.0301·27.78) + 5 µs·2.78/(2·40.8 µH·27.78) = 0.0329 + 0.0061 = 0.039 S
    DC gain = 33.2/(1/3 + 0.039) = 89 → 39.0 dB  (model 39.01 dB)

Every stage × mode × amplifier with the starting parts and the suggestion: crossover 19-20 kHz at its design point,
phase margin 50-77°, gain margin ≥ 13.9 dB, no check fails. Current mode, all corners: 69-87° phase margin.

With the core library (tab 3's ETD29 design, losses fed back): all three stages clean. (Before tab 6 split the
fed-back losses (E11), the active clamp's gain margin was 8.1 dB at Vin 36 V, 10 % load, Q = 2.0: the cores and C_oss
carried as a drop P/I_L raised the light-load duty to 69 %. Now 64.6 %.)

## 6. Checks in code

- `fwd_control::tests::referred_by_hand`: g_m = n/(a_cs·R_s); g_out with S_e,c = a_cs·(S_e + k·R_s·Vin/Lm) (k = 1,
  active clamp ½) by hand; m_c with the whole ramp.
- `sense_peak`: I_sw,pk = I_L,pk/n + I_m (active clamp I_m/2); the suggestion puts the sense peak at 80 % of the limit
  or just under.
- `suggestion_meets_the_margins`: every stage × mode × amplifier crosses within 35 % of the target at its design
  point with ≥ 45°, and passes every check.
- `magnetising_ramp_and_duty`: a smaller Lm (k_m 30 %) needs no slope ramp; the active clamp at 65 % without a ramp
  and k_m 2 % oscillates (subharmonic), with k_m 60 % not; a 60 % controller limit is flagged.
- `opd-app fwd_control_tab::tests::forward_tab_7`: the losses (with the sense resistor) and the suggestions settle
  together; done in both modes and amplifiers; the sense resistor is in tab 6 only in current mode; the controller
  limit follows the stage until typed; a 30 % limit flagged; the loop survives save and open. `render::tab_7_draws`.
  `fwd_losses_tab::tests::forward_tab_6_with_magnetics`: tab 7 clean at full load with the core library.
