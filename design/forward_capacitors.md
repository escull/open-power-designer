# Capacitors for the forward family (tab 5, slice 3)

Code: `opd-core::fwd_capacitors` (model), `opd-app::fwd_caps_tab` (tab). Built 2026-10-26 (slice 3, step 5). The
banks, the current sharing over the harmonics, the ripple from the bank impedance, the needs and the ratings are the
buck family's (`design/ni_capacitors.md`, A1-A9), reused unchanged; this note covers what differs: the currents
each bank sees, and the active clamp's clamp capacitor. Power stage: `design/forward_stage.md` (F1-F10).

## 1. Banks

| Bank | Stages | Current it carries (its AC part) | DC voltage for the rating | Ripple limit (p-p) |
|---|---|---|---|---|
| Input | all | the source-side current: primary during t_on, the reset current returned during t_reset | Vin max | r_in · Vin min (default 2 %) |
| Output | all | the output inductor current (a triangle about Iout) | Vout | r_out · Vout (default 1 %) |
| Clamp | active clamp | the magnetising current, +I_m/2 → −I_m/2 over the off-time | V_c at Vin min | r_c · V_c at the same point (default 10 %) |

## 2. Currents (one period from the switch turning on)

With (lo, hi) the secondary current at the ends of t_on (0 to the peak in DCM), n = N1/N2, I_m the magnetising
current (peak to peak) and i_r the reset current at its start (I_m·N1/N3 single-switch, I_m two-switch):

    input, single / two-switch:  lo/n → hi/n + I_m over t_on;  −i_r → 0 over t_reset;  0 for the rest
    input, active clamp:         lo/n − I_m/2 → hi/n + I_m/2 over t_on;  0 for the rest
    output:                      the buck's inductor current (nonisolated, at Vin/n − Vf)
    clamp:                       0 over t_on;  +I_m/2 → −I_m/2 over t_off

Each bank sees i − ī: the source supplies the input's average (K1), the load the output's (K2); the clamp current's
average is zero (K3). The input trace's AC RMS equals the stage's `i_cin_rms` exactly (test).

## 3. Needs (Vin min and max, full load; the larger capacitance, the smaller ESR)

    C_need   = Q_pp / ΔV_limit     (Q_pp: the peak-to-peak swing of ∫(i − ī)dt, exact for straight pieces)
    ESR_need = ΔV_limit / I_pp

Clamp capacitor, pure capacitance:

    Q_pp = I_m · t_off / 8                       (a triangle through zero)
    ΔV_c / V_c = t_off² / (8 · Lm · C)            (with V_c = Vin·D/(1 − D), I_m = Vin·t_on/Lm)
              = (ω₀ · t_off)² / 8,  ω₀ = 1/√(Lm·C)

So the ripple limit is also a limit on the Lm–C resonance (K4): 10 % ripple is ω₀·t_off ≈ 0.9, a resonant period about
7 times the off-time. The tab shows the period and its ratio to the off-time.

V_c = Vin·D/(1 − D) with D ≈ n·(Vout + Vf)/Vin falls as Vin rises: the clamp capacitor's DC voltage is Vin min's,
its ripple share is Vin max's (t_off longest).

## 4. Checks (Vin min and max, full load)

- A bank the stage uses is empty (the clamp bank only in the active clamp).
- DC voltage above the derating × the bank's rated voltage (default 80 %).
- A part's RMS current above its ripple-current rating (worst corner, once per part).
- Ripple above the limit.

## 5. Starting banks (K8)

The buck family's at the secondary-side stage: two 4.7 µF X7R ceramics at the input (rating the standard value
above Vin max: 100 V for 75 V), a 100 µF polymer and a 22 µF ceramic at the output. The clamp: one X7R ceramic, 10 mΩ,
1 nH, of the E6 value at or above twice what its ripple limit needs, rated the standard value above V_c at Vin min
and (in the app, added 2026-10-26) above V_c = Vin_min·D_max/(1 − D_max) at the tab 1 max duty, which the turns ratio
aims at once the losses are fed back (E10).

## 6. Assumptions (numbered; the tab refers to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| K1 | The source (with the input filter of tab 8) supplies only the average input current; the bank takes all the AC, including the magnetising current the reset winding or diodes return. | CONSISTENT (as A1) | A low-impedance source takes part of the AC: less in the bank. |
| K2 | The load draws a constant current; the output bank takes the inductor current's AC (the buck's, A2). | CONSISTENT | A pulsed load adds its own ripple. |
| K3 | Active clamp with the clamp capacitor across the primary (high-side clamp): V_c = Vin·D/(1 − D), the input sees nothing in the off-time. A clamp to ground (V_c = Vin/(1 − D)) puts the magnetising current through the input bank in the off-time instead. | stated limitation | The low-side clamp needs a higher rated capacitor and adds a little input-bank current. |
| K4 | The clamp capacitor is large enough that its voltage is nearly constant (the magnetising current a straight ramp); the ripple limit keeps the Lm–C resonance at least a few times slower than the off-time. | CONSISTENT (with the limit) | A small capacitor rings with Lm: higher peak V_DS, the reset changes. |
| K5 | The clamp ripple limit is a share of V_c at the same Vin (default 10 %, GUESS). | GUESS | Pick from the allowed V_DS overshoot. |
| K6 | No leakage inductance: the primary current steps are ideal, the leakage energy into the clamp capacitor or the reset path is not counted (F5). | stated limitation | More clamp capacitor current and some loss in the clamp path. |
| K7 | As A4-A9 of the buck family: ESR and C ripple without the ESL spikes, entered effective capacitance (DC bias), no ageing, no load step. | as A4-A9 | See `design/ni_capacitors.md`. |
| K8 | Starting parts are typical made-up values. | GUESS (placeholders) | Replace with datasheet values. |

## 7. Hand check (36-75 V → 12 V / 4 A, 200 kHz, Vf 0.5 V, k_m 10 %, starting banks, full load)

Active clamp at Vin 48 V: D = 0.4875, I_m = 0.2137 A, t_off = 2.5625 µs, V_c = 45.66 V.

    Q_pp = 0.2137 · 2.5625 µs / 8 = 68.45 nC
    clamp need at 10 %: Vin 75 V (V_c 34.01 V, t_off 3.44 µs) → 27.0 nF; starting part E6 above 54 nF = 68 nF
    ripple with 68 nF: 68.45 nC / 68 nF = 1.007 V (model 1.0065 V, 2.2 % of V_c); 1.35 V at 75 V (4.0 %)
    resonant period / t_off: 21.9 at 36 V, 11.1 at 75 V
    clamp capacitor RMS 44 mA; DC 66.9 V at Vin 36 V → 100 V rating

Single-switch input bank RMS at 36 / 48 / 75 V: 1.685 / 1.582 / 1.363 A (= the stage's input capacitor current),
ripple 0.44 / 0.39 / 0.30 V p-p against 0.72 V. Output ripple 8.9-12.9 mV against 120 mV. Every variant passes the
checks with the starting banks.

## 8. Checks in code

- `fwd_capacitors::tests::traces_match_the_stage`: input AC RMS = `i_cin_rms`, output = the buck's `i_cout_rms`,
  clamp = the clamp switch RMS; CCM and DCM, every variant.
- `clamp_by_hand`: Q_pp = I_m·t_off/8, the ripple share t_off²/(8·Lm·C), V_c highest at Vin min.
- `clamp_need_is_exact_for_pure_capacitance`: the needed capacitance meets the limit within the sampling (2 %).
- `checks`: the starting banks pass every variant; empty bank, rating, part current and clamp ripple flagged; the
  clamp bank counts only in the active clamp.
- `opd-app fwd_caps_tab::tests::forward_tab_5`: done with the starting banks; an 80 V input rating flagged; the clamp
  bank checked only in the active clamp; the banks survive save and open. `render::tab_5_draws`: headless draw.
