# PFC stage (slice 4, step 1): single-phase boost PFC in CCM

`opd-core::pfc`. A textbook model. Maintainer choices 2026-10-30:
CCM first (CrCM later as a variant), single phase, tabs 1-9 + LTspice, stand-alone (the output is the ~400 V bus).

## Assumptions (for the manual)
- P1 Ideal average-current control: the low-frequency inductor current is Ipk·|sin θ|, in phase with the line.
  Near the zero crossings the real controller distorts it a little (GUESS, not modelled). The distortion from the current loop's finite gain is estimated on tab 7 (pfc_control.md D15); tabs 2 and 6 stay ideal.
- P2 The boost cell is solved per switching period at each line angle: v(θ) = max(0, √2·Vac·|sin θ| − Vbridge),
  D = (Vout + Vf − v)/(Vout + Vf), ΔI = v·D·T/L; CCM while i_L ≥ ΔI/2, otherwise DCM with peak
  Ip = √(2·i_L·T/(L·(1/v + 1/(Vout+Vf−v)))).
- P3 Sizing by power balance: stage input power = Pout + P_loss + Vf·Iout; Ipk makes the cycle mean of v·i_L equal
  to it, so the diode average current is exactly Iout (tested). P_loss is the tab 6 feedback (0 = ideal).
- P4 Line side: the bridge blocks while v = 0, so the line current has a short dead zone and PF is a little below 1;
  line power = stage power + Vbridge·mean|i|. Bridge diode currents are line-frequency only (EMI capacitor ripple left out).
- P5 Suggested L: ripple (peak-to-peak) = the target share of the peak line current at the worst line angle over
  both ends of the line range. With 85-265 V, 300 W, 400 V, 100 kHz, 30 %: 2.07 mH, set by high line (the
  current is small there, its ripple peaks at v = Vout/2). Sizing at low line only would give a smaller L: maintainer to
  decide which convention (answered 2026-11-01: both, see P5b).
- P5b Low-line sizing (tab 1 tick box 'Size the inductance at the lowest line only', `pfc::suggest_l_at`, `PfcReq.size_low_line`):
  the ripple target is held at Vac min alone. Default design: 0.545 mH instead of 2.07 mH, but at 265 V the ripple is then
  379 % of the target (about 114 % of the peak line current, deep DCM near the crossings), so tab 2 raises its 'above 50 %
  of the peak' warning and tabs 3-8 see the larger ripple. A real 85-265 V design sized this way would normally move to
  CrCM / valley switching (planned) or accept the DCM stretch; the tick box only moves the sizing convention. CONSISTENT.
- P6 Bus capacitor: LF current Iout/√2 at 2·f_line, HF part √(Id,rms² − 1.5·Iout²); hold-up C = 2·Pout·t/(η(Vout² − Vmin²));
  ripple pp = Iout/(2π·f_line·C) (ESR ignored).
- P7 Switch voltage = Vout + Vf (no spike, ideal); the diode sees the same.

## Numbers (300 W, 85-265 V, 400 V, 100 kHz, 30 %, L = 2.07 mH)
85 V: Ipk 5.11 A, I_L rms 3.61, switch rms 3.13, diode rms 1.81. 230 V: Ipk 1.86, I_L rms 1.32, switch rms 0.75.
CCM over 99 % of the line cycle at full load. Tests: 7 in `pfc.rs`.

## Step 2 DONE 2026-10-30
`Topology::BoostPfc` / `Family::Pfc`; app `stage_pfc_tab.rs`: tab 1 (line, bus, hold-up, switching, ripple: own `PfcReq`, saved as `project.pfc`), tab 2 (inductance suggested / used, line-range table, operating point at a line voltage, inductor current and duty over half a line cycle). Tabs 3-9 show "not built yet".

## Next steps (ask before each)
 3 inductor (reuse boost inductor designer, line-cycle loss); 4 FET + diode + bridge;
5 bus capacitor (hold-up); 6 losses; 7 control (voltage loop 10-20 Hz, current loop); 8 EMI; 9 report + LTspice.
