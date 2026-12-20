# PFC switching (slice 4, tab 4): boost FET, boost diode, bridge

`opd-core::pfc_switching`, app `pfc_switching_tab.rs`. Textbook per-period model, the same one as the buck / boost
family's tab 4 (`design/ni_switching.md`), summed over the line cycle. 

## Assumptions (for the manual)
- S1 Every switching period of the half line cycle is solved by `pfc::line_points` (360 steps): ripple valley and peak,
  on-time, CCM or DCM. The inductance is the stage's used L (tab 2); a swinging powder core or part changes the
  ripple a little, which this tab does not follow (GUESS, small).
- S2 FET conduction = I_rms²·R_DS(on)·hot factor, I_rms² = f·t_on·(lo² + lo·hi + hi²)/3 (ramp valley → peak).
- S3 Turn-on ½·V·I_valley·t_rise·f (CCM; 0 in DCM, where the FET turns on at the switch-node valley, V = rectified
  line); turn-off ½·V·I_peak·t_fall·f; V = bus + diode drop; times from the gate-charge model (`switching::gate_times`).
- S4 C_oss loss ½·C·V_on²·f.
- S5 Boost diode: V_F·I_avg + r_d·I_rms²; recovery (CCM) Qrr·V·f/2 in the diode and the same in the FET (GUESS split;
  for a SiC Schottky Qrr is its capacitive charge, made-up 20 nC).
- S6 Bridge: total drop of tab 1 × mean rectified current (= the line side's extra power), by four diodes; only the
  reverse-voltage rating is checked (√2·Vac max against derating × V_RRM).
- S7 No synchronous boost rectifier: a CCM PFC needs the diode (reverse current at the zero crossings).
- S8 Ratings: switch and diode see bus + V_F (no spike, derating 80 %); the diode's V_F must match tab 1's, since the
  stage's power balance uses the tab 1 drop (a mismatch is a problem, not silently used).
- Made-up parts: 650 V / 0.12 Ω FET, SiC diode 650 V; drive 12 V, 10 Ω, 2 A.

## Tests
`pfc_switching.rs`: one CCM period by hand, DCM period, cycle balance (diode conduction = V_F·Iout, bridge loss =
line-side extra power, FET conduction ∝ R_DS(on), low line worse), checks, profile. App: tab draws, project round trip.

## Next
Tab 5 bus capacitor / hold-up, tab 6 losses (feed the sum into `Spec.p_loss`), 7 control, 8 EMI, 9 report + LTspice.
