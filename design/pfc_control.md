# PFC control loops (slice 4, tab 7)

`opd-core::pfc_control`, app `pfc_control_tab.rs`. Average current mode boost PFC: a fast inner current loop and a slow
outer voltage loop. Textbook model, checked by tests and LTspice.

## Assumptions (for the manual)
- D1 Current loop: loop gain T_i = G_ca(s) · R_s · V_out / (V_m · s · L) · e^(−s·T_sw/2). Modulator 1/V_m (V_m = PWM ramp
  peak), boost inductor current per duty V_out/(sL) (independent of the line voltage, to first order), sense resistor R_s.
- D2 The sense resistor sits in the bridge return and carries the whole line current: loss R_s·I_in,rms² (low line, full
  load). Sense peak = R_s × the largest inductor peak (ripple included) over the line range, held to 80 % of the input limit.
- D3 Half a switching period of delay (PWM + sampling) in the current loop. Type II op-amp compensator: input R_CI, R_CZ + C_CZ
  in series, C_CP across; crossover f_sw/10, zero at a fifth of it, pole at f_sw/2; mid-band gain
  V_m·2π·f_ci·L/(V_out·R_s); standard values (E24).
- D4 Voltage loop: the multiplier makes the line-current amplitude proportional to the error-amplifier output V_ea
  (input feed-forward, so independent of the line): I_pk = I_pk,full · V_ea/V_ea,full. Power balance (η = 1) gives
  Δi_o/ΔV_ea = I_o,full/V_ea,full, so G_p = (I_o/V_ea,full) · R_l/(1 + s·R_l·C) with R_l = V_out/(load · I_o,full) (resistive
  load; a constant-power load would put the pole in the RHP at a very low frequency, below the crossover). Above the pole
  G_p = I_o/(V_ea,full · 2π f C).
- D5 V_ea,full = 4 V at full load (GUESS; enter the controller's multiplier range).
- D6 Voltage amplifier: gm amplifier, R_VZ + C_VZ in series and C_VP at its output (type II, the usual PFC controller
  output). T_v = (V_ref/V_out) · G_p · G_c. Zero at a quarter of the crossover, pole at 2 × line frequency.
- D7 The bus ripple at 2·f_line (peak = half of tab 5's pp ripple) reaches V_ea through the divider and the amplifier gain
  at 2·f_line and modulates the current amplitude; the third harmonic of the line current is THD3 = ΔV_ea,pk / (2·V_ea,full)
  (load independent: ripple and V_ea both scale with the load). The voltage crossover (2-20 Hz) is chosen so that THD3 is 80 %
  of the allowed share (default 3 %); THD3 is proportional to the amplifier gain.
- D8 Starting values are guesses: V_ref 3 V, V_m 5 V, sense input limit 1 V, g_m 100 µS, R_CI 10 kΩ.
- D9 Checks: current loop at the used L and, with a swinging inductor, at the smallest L of the line cycle; voltage loop at
  full and 10 % load; margins ≥ 45° and ≥ 10 dB; THD3; sense peak; divider setpoint within 1 %. Phase margin is 180° plus the
  phase (the −1 of the negative feedback left out).
- D10 Not modelled: DCM near the line zero crossings (the current loop is a CCM model), soft start and start-up, the
  multiplier's own non-linearity, input filter interaction. Swinging inductance enters only through the
  smallest L (tab 4 uses the ideal L too).
- D11 Load step (numbers only, `load_step`): time-domain average model of D4 + D6 with the 2·f_line ripple averaged out:
  C·dv/dt = I_o,full·V_ea/V_ea,full − v/R_l (R_l = V_out/(load·I_o,full), resistive), gm amplifier current gm·(V_ref − β·v) into
  R_VZ + C_VZ with C_VP across, V_ea limited to 0..1.25·V_ea,full (as the LTspice file, L6; no wind-up). Starts in the
  equilibrium of the low load (bus at the divider's setpoint). The load goes lo → hi and back; each segment lasts 8 crossover
  time constants (0.2-5 s); RK4. Reported: lowest bus voltage after the step up (dip, %), highest after the step down (overshoot, %),
  their times, and the time after which the bus stays within ±2 % of the setpoint. No over- / under-voltage comparators.

- D12 Filter interaction (added 2026-11-01, `current_plant_src`, `check_filter`): the line filter sits behind the bridge, so the
  boost inductor sees a source impedance Z_src = the filter's output impedance at the film capacitor node (`pfc_emi::z_out`:
  line side ∥ film capacitor, LISN included). Inductor current per duty = V_out/(s·L + Z_src), the rest of D1 unchanged
  (CONSISTENT, not simulated; the sense resistor is taken to measure the inductor current). Re-evaluated at L and L_min;
  every downward 0 dB crossing counts for the phase margin (a filter resonance can lift the gain again). Reported only
  where the ideal-source margin met the limit and the filtered one does not. Default design: 50° ideal → 43° with the
  filter (film capacitor 470 nF with 330 µH resonates near 9 kHz, the crossover is about 6.5 kHz). Fix by hand: a larger
  film capacitor or lower DM inductance (tab 8), or a lower current crossover. The suggestion does not account for it.

- D13 Filter-aware suggestion (2026-11-01, `suggest_behind`): the current crossover starts at f_sw/10; while `check_filter` (D12)
  reports a margin the filter breaks, it is lowered by 15 % (zero, gain and pole re-derived) down to 20 × f_line (below that the
  loop cannot follow the line current). If no step is clean, the lowest is kept and `filter_limited` is set (the tab still lists
  the problem). Lowering the crossover cuts the loop gain at the filter resonance in proportion, which is what brings the
  peak back under 0 dB; the price is a slower current loop (more line-current distortion at the harmonics: not modelled, D10).
  The app calls it with `pfc_emi::z_out` of the filter in use; the memo key includes the filter, so a tab 8 change re-suggests.
- D13 vs LTspice (2026-11-01, same DC-input FRA as D12, prediction first; the verification design's suggestion is R_CZ 56 kΩ,
  C_CZ 4.3 nF, C_CP 91 pF, f_ci 3.4 kHz). Model: main crossing 2.61 kHz (64°), gain margin 16.3 dB, but the loop still rises to
  +3.4 dB at the filter resonance (12.4 kHz) and crosses down at about 12.6 kHz with 48°, just above the 45° limit. LTspice:
  main crossing 2.50 kHz, gain margin 16.5 dB (MATCH); at the resonance the loop only touches 0 dB (+0.9 dB at 11.9 kHz,
  -2.6 dB at 12.6 kHz) and its phase there is unreliable (-60° to +58° across 0.7 kHz; the FRA summary read -30.8°). So the
  main loop is confirmed, the resonance is not cleared: it is a narrow peak whose crossing phase swings by 100° for a 4 %
  shift in its frequency (model 12.4 kHz, LTspice about 12), so the 48° the check accepts is not robust. Open: a stricter
  criterion (the loop gain beyond the main crossover stays below 0 dB with a margin) would push the crossover below the
  20 × f_line floor for this filter; the real remedy is damping the filter or moving its resonance (tab 8).
- D14 Peak criterion (2026-11-01, `check_filter`, `FilterPeak`, `PEAK_MARGIN_DB` = 3 dB GUESS): D13's LTspice check showed that
  a phase margin read at the narrow filter resonance is not robust, so beyond twice the first crossover the filtered loop gain
  must also stay at least 3 dB below 0 dB (a re-crossing is always a problem), reported when the ideal loop meets it. Both
  sweeps use 800 points to resolve the peak. The suggestion (D13) lowers the crossover until this holds too. Verification
  design: crossover target 1.09 kHz (the 20 × f_line floor, reached), loop crossing at 0.87 kHz, 72°, gain margin 26 dB, peak below
  -3 dB; compensator R_CZ 18 kΩ, C_CZ 39 nF, C_CP 270 pF. Cost: a current loop that slow follows the line current less closely
  (the loop gain at the third harmonic, 150 Hz, is only about 15 dB: distortion not modelled, D10).
  D14 vs LTspice (2026-11-01, same DC-input FRA, prediction first: crossing 0.87 kHz, 72°, GM 26 dB, resonance peak -6.3 dB at
  12.4 kHz, nothing above -3 dB beyond 1.7 kHz): LTspice crossing 0.66 kHz (the sweep is noisy below 1 kHz: +3 dB at 600 Hz,
  -2.2 dB at 714 Hz, -5.5 dB at 1 kHz), no gain above -3.5 dB beyond 1 kHz except the resonance, where the zoom (12 points per octave)
  peaks at -2.6 dB at 11.9 kHz: below 0 dB, FRA summary "gain does not fall through 0 dB". MATCH on the point that matters (no
  re-crossing, the old +0.9 dB / 12 kHz crossing with its unreliable phase is gone); the peak is 3.7 dB higher than the model's and
  about 4 % lower in frequency, so the 3 dB margin is met by the model but only just missed by LTspice's single point. The phase
  margin (90° at the FRA summary) and gain margin (19 dB at 10.4 kHz, on the resonance's flank) are not comparable point for point.

- D16 Joint suggestion of the film capacitor, the filter inductors and the current loop (added 2026-11-23, finding 44 of the walk-through
  log; `App::pfc_joint_c_hf`, `pfc_emi_build`). D13 lowers the current crossover until the loop clears the line filter's resonance, D15 needs
  a crossover high enough to follow the line (THD at most 10 %): with the default 470 nF film capacitor the two had no common solution (1.03 kHz,
  distortion 20 % / 92 %). While both the filter (tab 8) and the loop (tab 7) follow their suggestions, the film capacitor is the smallest of
  the typed value and the E6 values above it, up to 10 uF, for which the filter's suggested inductors (`pfc_emi::suggest` with that capacitor) and
  `suggest_behind` pass `check` and `check_filter` together: default 85-265 V / 400 V / 300 W / 100 kHz design: 1.0 uF, DM 150 uH, CM 56 mH,
  crossover 9.77 kHz (PM 50 deg, GM 11.3 dB), distortion 2.0 % / 0.8 % (PF 0.999 / 1.000), no problems on tabs 7 and 8. A larger capacitor
  costs reactive current (the tab 8 line shows it: 122 mA at 265 V, power factor 0.68 at 10 % load; the walk-through design's 6.8 uF gave 605 mA).
  When the loop does not follow (typed), the capacitor is left as typed; if no value passes, the typed one stays and the checks say what fails.
  Not LTspice-checked (the export carries these values); the walk-through design (typed 5 kHz compensator, 6.8 uF, 150 uH) is unaffected.

- D15 Current-loop tracking and line-current distortion (added 2026-11-11, `pfc_control::tracking`, `Problem::LineCurrent`,
  `crossover_for_tracking`; found in the manual-test walk-through, design/reviews/OPD_manual_tests_walkthrough.md, finding 13).
  The ideal-current assumption (pfc_stage P1) hides that a type II current amplifier has only a finite gain at 100 Hz and its
  harmonics while the duty must swing by about V_pk/V_out to follow the rectified line: the inductor current is the reference plus
  an error of order (line-voltage disturbance per sL) / (1 + T(2 f_line)). With the 1 kHz crossover the filter-aware suggestion (D13)
  can end on (its floor, 20 × f_line), T(100 Hz) is about 24 and the line current is far from a sinusoid.
  Model: a line-cycle averaged simulation, 6 cycles, the last one measured, step 1/(60 f_c) clamped to 0.5-5 µs: L di/dt =
  v_rect − (1 − D)(V_out + V_f), i ≥ 0 (no DCM average model: the zero-crossing stretch is short); v_rect = |√2 Vac sin| − V_bridge;
  the multiplier reference i_ref = Ipk·LP(v_rect)/(√2 Vac) with the 1 kHz low-pass the export uses (`MULT_LP_HZ`); the amplifier
  V_CA = V_0 − (R_CZ/R_CI)·e − (1/(R_CI C_CZ))∫e dt with e = R_s (i − i_ref) (the pole C_CP is left out: it acts at f_sw/2); D = V_CA/V_m
  clamped to 0 .. 0.98. The amplitude Ipk is the one that makes the power into the boost cell equal `Spec::p_stage` (three fixed-point steps
  from the ideal-current peak), i.e. what the voltage loop settles at. Output: RMS inductor current, power factor (P_line/(Vac I_rms), bridge
  drop included), THD of the line current (fundamental by projection). The inductance is the used L (a swinging inductor's change over
  the cycle is not followed).
  Check: THD above 10 % (`TRACKING_THD_MAX`, GUESS) at either end of the line range is a problem; the text gives the crossover that would
  do (`crossover_for_tracking`: the suggestion's grid, f_sw/10 stepping down by 15 %, ideal amplitude) and names the filter as the limit.
  The suggestion (D13) is NOT changed: it still lowers the crossover for the filter peak, so the default single-stage design is flagged.
  Tabs 2, 6 and the report label their power factor "ideal current control"; tab 7 and the report show the one with this loop.
  vs LTspice (2026-11-11; exported open-loop files, V_ea held, 90 V with a 5.126 A reference peak and 265 V with 1.645 A, current
  crossover 1.03 kHz, R_CZ 11k, C_CZ 68 nF; prediction not blind, the prototype was run first): inductor RMS 3.90 / 1.86 A (LTspice
  3.86 / 1.77), PF 0.968 / 0.741 (0.974 / 0.78), window values within 0.2 A at 90 V, the 265 V pulse 4.1 A peak (3.8 A). With a
  5 kHz compensator (R_CZ 54k, C_CZ 2.95 nF): PF 0.9995 / 0.993, THD 1.8 / 4.6 % (LTspice 0.9989 / about 0.99). Two filter stages: the
  suggestion returns to 9.77 kHz and LTspice follows the reference within 1 % (ripple 0.415 A, app 0.417 A). Tests `tracking_matches_ltspice`,
  `slow_current_loop_is_flagged`. NOT checked: the margins at 4-5 kHz with the 9 kHz filter resonance (the open-loop transient shows
  no instability, an FRA would tell), a closed loop with the faster compensator, DCM-region details.

## Open
- The sense resistor loss is shown on this tab and counted in the tab 6 budget (P9 of `pfc_losses.md`).
- Filter interaction: D12 (done 2026-11-01), checked against LTspice FRA 2026-11-01 (below); the suggestion follows it (D13).
- D12 vs LTspice (2026-11-01, LTspice 26.0.2; prediction written first; test design of `ltspice_pfc::tests::export`: 90 V, 600 W,
  L = 1.592 mH, 330 µH + 39 mH, 470 nF film capacitor; `print_current_loop_with_filter`). Method: the open-loop netlist with the
  AC source made a DC 127.3 V (the line peak), the bus a 400 V source (no bank, no load), V_ea fixed, and an `.fra` device between
  ISENSE and the current amplifier (refnode=PGND, oct 4 / 12 at the resonance). The model's current loop is then exact in kind
  (constant operating point). Results: ideal source, model 6.4 kHz / 50°, LTspice 6.1-6.3 kHz / 63-66° (the model's half-period
  delay D3 is pessimistic by about 12-16° at 6 kHz). Behind the filter, model: first crossing 4.87 kHz, loop dip -23.6 dB at
  10.7 kHz, a resonance peak at 12.2 kHz (+12.9 dB) and a second crossing down at 13.2 kHz, 32°; LTspice: first crossing
  4.94 kHz, dip -22.2 dB at 10.6 kHz, loop back above 0 dB from 11.8 kHz (+1.8 dB at the 11.9 kHz point, +1.2 dB at 12.6 kHz),
  second crossing down at 12.9 kHz, 38°. MATCH in kind and in the frequencies (the gain ratio at 4.7 kHz: -2.2 dB in LTspice, -2.5 dB
  in the model); the resonance peak is much lower in LTspice (damping the model leaves out: bridge diode resistance, DM inductor
  resistance, choke damping branch; the narrow peak is also easy to miss at 6 % frequency steps), and the model is 6° pessimistic
  at the second crossing. Both are below the 45° limit, so the problem stands. Scratch recipe: patch the netlist from
  `LTspice -netlist`, read `<name>.fra_1.raw` (complex, 3 vectors: frequency, gain, stimulus; gain phase = margin-like).
- Start-up (soft start, bus charging) not done.
- Load step vs LTspice (2026-10-31, LTspice test design of `ltspice_pfc::tests::export`, 90 V, 50 → 100 % at 60 ms, back at
  120 ms; prediction written first: model dip −6.6 %, 374.7 V). Short run (0.18 s, 188 s, `.meas` samples every 5 ms and per
  line cycle): the bus and V_ea follow the model within about 1.5 V and 0.1-0.2 V at every sample (100 ms: 373.9 / 374.7 V,
  V_ea 3.70 / 3.72 V; 150 ms: 406.3 / 407.3 V); the bus averaged over the cycle after the step is 374.5 V; I_sense = I_ref to
  0.1 % per cycle. MATCH for the loop. The −14 % / +8 % first recorded in pfc_ltspice.md were MIN / MAX of the raw waveform
  (343 / 431 V), some 30 V outside every sample and the ±5.5 V line ripple: short spikes (CONSISTENT: switching edges across the
  bank's ESL and ESR; not looked at directly), not the loop's dip. The model leaves out the 2·f_line ripple (±half of tab 5's
  pp ripple on top of the numbers).

## Tests
`pfc_control.rs`: voltage plant formula (DC gain, I_o/(V_ea·2πfC) above the pole), the suggestion meets its targets (crossovers
within 15-20 %, margins, THD3 below 85 % of the limit, no problems), THD3 proportional to gm, problems flagged (THD, setpoint,
sense limit), sense loss. App: tab draws, follows the suggestion, no problems.

## Next
Tab 8 EMI (boost PFC line filter), 9 report + LTspice.
