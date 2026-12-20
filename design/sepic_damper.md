# SEPIC: damper across C1 (slice 6, follow-up to `sepic_control.md` §3)

Code: `opd-core::sepic::Damper` (the part and its loss), `opd-core::sepic_control` (`Plant::y_c1`, `fit_damper`, `suggest_damper`,
`Plant::damper_for_damping`), `sepic_budget` (loss item), `ltspice_ni` (R_D, C_D), tab 2 rows and tab 9 BOM / key-value lines in `opd-app`.
Built 2026-11-04. Reason: in peak current mode the L1-C1-L2 resonance can be pushed into the right half plane by the inner loop (K11); the tab
7 Bode plot does not show it. K11 flags it; this note is the remedy.

## 1. Assumptions (for the manual)

- D1 The damper is a resistor Rd in series with a capacitor Cd, across C1 (no DC current, so the steady state, duty and averages do not change).
  In the averaged model the C1 state equation uses the admittance Y(s) = s·C1 + s·Cd/(1 + s·Rd·Cd) in place of s·C1. The C1 ESR stays in series
  with the pair (as K1 treats it); with the ESR in the milliohm range the difference from a damper across the ESR-C1 terminals is negligible.
- D2 Sizing: Cd = n·C1 with n the first of 4, 8, 16 for which some Rd on a log grid (24 points, 0.1 to 4 times R0 = √((l1 + l2 − 2M)/C1)) brings the
  worst damping ratio of all complex poles of the closed-inner-loop model to ζ ≥ 0.05 at the check corners (Vin min / max, full and 10 % load, CCM
  only). The Rd with the best worst-case ζ at that n is taken (the classical parallel RC damper: Cd about 4 C1, Rd about R0). If none reaches the
  target the best found is returned and K11 keeps flagging it. Only in peak current mode, and only if a corner is weak (ζ < 0.02) without it.
- D3 Damper loss: C1's ripple voltage is taken as a triangle of the stage's peak-to-peak value, only its fundamental (amplitude 4·V_pp/π²) is
  counted; I_rms = V1/√2/|Rd + 1/(jωCd)|, P = I_rms²·Rd. The damper is taken not to reduce C1's ripple (conservative for the ripple, the loss is
  small). The loss joins tab 6 under capacitors and, like C1's own loss, counts as input-side for the feedback to the stage.
- D4 Tab 2 owns the damper (`SepicDesign.damper`, `follow_damper`, default on): while following, it is exactly tab 7's suggestion, so it comes and
  goes with the control mode and the compensation (slope compensation changes ζ a little). Typing Rd or Cd turns the following off.
- D5 The ratings in the BOM: Cd at C1's voltage rating with the fundamental current; Rd with twice the calculated dissipation. Low-ESR film or
  ceramic for Cd (an electrolytic's own ESR adds to Rd).
- D6 Limit: this is the averaged model without the sampling double pole (modes close to fsw/2 are not judged); the proof is the switching
  simulation (§3).

## 2. Tests

`opd-core`: `damper_across_c1_damps_the_resonance` (the LTspice default design of `sepic_control.md` §3: a damper is suggested; ζ ≥ 0.05 at both
corners, K11 silent, margins unchanged; nothing suggested in voltage mode), `sepic_schematics_are_connected` (all arrangements with and without
the damper: connected drawing, R_D and C_D present only when asked, no overlapping text). `opd-app`: project round trip with a damper, the
report's BOM and LTspice files.

## 3. Result in LTspice (2026-11-04)

Design: the full SEPIC of the report test (6–15 V in, 9 V and full load at the point, 12 V / 1.5 A, 100 kHz, separate ferrite inductors L1 109 µH and
L2 91 µH, C1 17.7 µF, closed loop in peak current mode, gm type II, input filter and LISN as exported). The app's suggestion is Rd 2.70 Ω, Cd 71 µF
(4 × C1), the same as the unit test; the model's worst damping ratio goes from −0.04 to +0.58.

- CONFIRMED (control, same netlist with R_D / C_D commented out): the loop never settles. The output (mean over each switching period) wanders
  10.1–12.6 V, COMP swings −0.2…+0.47 V (against its 0–0.2 V clamp) and L1's current runs from −8.9 A to +3.6 A (average 1.07 A), over the whole 3 ms.
- CONFIRMED (with the damper): V(OUT) is 12.011 V, flat to 1 mV, L1 −1.075…−1.068 A (period means), COMP 95 mV. The 50 → 100 % load step dips the mean
  output to 11.18 V (0.83 V; tab 7's small-signal estimate is about 1 V, the earlier ESR 1 Ω test gave 0.9 V) and recovers monotonically to 11.99 V in 1.5 ms.
- Reading note: the raw min / max of V(OUT) is dominated by 3 V switching spikes (ESL of the output bank, diode edges), so a .meas on it shows a swing that is
  not there; compare means over a switching period (`rawrd`-style binning) as above. The earlier "10–15 V" impression in this session came from that.
- Damper loss, model against LTspice: the netlist runs at 50 % load before the step (rload 16 Ω = 0.75 A; the step adds 0.75 A), so compare there. The damper current (RMS, steady state before the step) is 28.1 mA in LTspice against 26.3 mA from D3 (half of the full-load 52.6 mA; +7 %), and 160 mA against 157 mA for the coupled design (+2 %). At full load and 9 V the model dissipates 7.5 mW in Rd (separate, Rd 2.70 Ω) and 44.5 mW (coupled, Rd 0.452 Ω, 0.31 A RMS), shown in tab 6 as "C1 damper resistor". An earlier hand estimate of 25 mW was wrong (it used 0.9 V of C1 ripple; the point has 0.5 V).
- CONFIRMED (coupled inductor, k = 0.95, L_w 55.9 µH, damper Rd 0.452 Ω, Cd 71 µF, same run): V(OUT) 12.011 V flat before the step, dip to 11.17 V (0.84 V), recovery to 11.83 V at 1.4 ms and on, no oscillation. The undamped coupled design was not run.
