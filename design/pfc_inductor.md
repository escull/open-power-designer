# PFC inductor (slice 4, step 3): ferrite core

`opd-core::pfc_inductor`, app `pfc_inductor_tab.rs` (tab 3 of the boost PFC). Same library cores, materials and
parts as the other inductors (`inductor.rs`); the build is the app's `ind` (unused by the PFC otherwise), so it is
saved with the project (`inductor`).

## Assumptions (for the manual)
- I1 Current = line-frequency sine plus switching ripple (`pfc::line_points`, design/pfc_stage.md). Peak flux uses the
  largest peak Ipk + dI/2 over both ends of the line range: B_pk = L·I_max/(N·Amin).
- I2 Core loss = mean over the half line cycle of the fit at b_ac(theta) = L·dI(theta)/(2·N·Ae), plus the eddy term;
  the worse end of the line range sets the flux limit. Flux at line frequency left out (GUESS: minor).
- I3 B peak limit = the lower of 80 % of Bsat and the B_pk whose cycle-mean core loss is the budget (lower of the share
  of output power and half the thermal allowance). b_ac/B_pk = (dI/I_max)·Amin/(2·Ae) is independent of N.
- I4 Copper: R_dc·I_lf² + R_ac·(I_rms² − I_lf²), I_lf = RMS of the line-frequency current (`winding_at` with I_avg = I_lf).
  No skin effect at 50 / 60 Hz.
- I5 Turns, gap, wire and the temperature loop as `inductor.rs` (fewest turns within the B limit, more until the gap is
  at the minimum; wire = lowest-loss diameter that fits the window).
- I6 Problems use the line voltage in place of Vin ("Saturation at line 85 V ...").

## Result
Default case (300 W, 85-265 V, 400 V, 100 kHz, 2.07 mH): the default ETD44 is flagged (saturates, 268 K rise); "Smallest
core that fits" finds ETD59/31/22 in 3C90, 122 turns, 6.0 mm gap (library data, not published).
Tests: 3 in `pfc_inductor.rs`, `tab_3_draws` in the app (skipped without the library).

## Powder cores and parts (added 2026-10-30)
`opd-core::pfc_powder`, `pfc_part`; app `pfc_swing_tabs.rs`. The choices (`ind_powder`, `ind_part`) are the buck family's.
- S1 The inductance swings with the bias. In each switching period at line angle theta the stage sees the chord of the flux
  linkage over the period's own current swing (`pfc::swing_l`, fixed point as `inductor_part::operate_swing`), 60 angles per
  half cycle. The ripple therefore depends on the bias as well as on the voltage. A flat inductor reproduces the fixed-L stage (tested).
- S2 No single "target inductance": a powder core or part is judged on the largest ripple of the cycle, a share of the peak line
  current, at both line ends, against the tab 1 target (problem "Inductor ripple ... above the target"). Powder turns = the fewest that meet it.
- S3 Powder core loss: mean over the half cycle of Pv(dB/2)·Ve with dB from the flux-linkage difference of each period. Copper as I4.
  Part core loss: the datasheet law k·f^a·dI^b averaged the same way; copper DCR(T)·I_rms^2 (no AC loss: not in datasheets).
- S4 Part checks: Isat at the tolerance-minimum inductance, Irms, temperature, self-resonance; choosing a part sets tab 2's L to its nominal.
- S5 The core list is ranked on a button ("Rank the library's cores"): it runs the swinging inductance for every toroid × material and takes
  a few seconds in a debug build. Parts are ranked automatically (cached).

## Not done
Next: tab 4 (FET, boost diode, bridge).
