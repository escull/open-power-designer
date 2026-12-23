# SEPIC: switch and diode (slice 6, tab 4)

Code: `opd-core::sepic_switching` (model), `opd-app/src/sepic_switching_tab.rs` (tab). Built 2026-11-03. Same parts and loss models as the non-isolated family's tab 4
(`ni_switching::Build`: FET, gate drive, diode data; `switching::gate_times`; `rectifier::diode_loss_at`), driven by the SEPIC's currents (`sepic::Point`).
Maintainer scope: FET and diode only, no synchronous rectifier, no gate-drive or snubber extras.

## 1. Assumptions (for the manual)

- W1 The switch carries i1 + i2 during the on-time, the diode the same sum during the off-time. Conduction in the FET: I_sw,rms²·R_DS(on)·(hot / 25 °C factor).
- W2 Turn-on loss ½·V_on·I_on·t_rise·f with I_on the valley of i1 + i2 (the minimum of the switch current's own summary is the 0 A of the off-time, so the valley is taken from the inductor
  currents); 0 in DCM. Turn-off loss ½·V_sw·I_peak·t_fall·f with the peak of i1 + i2. Rise and fall from the gate-charge model (Miller plateau, drive voltage, total gate resistance).
- W3 V_on: the off-state peak (V_in + V_out + V_f + half of C1's ripple) in CCM. In DCM, after the diode current stops, i1 = −i2 circulates through source, L1, C1 and L2 and the switch node settles
  at the C1 voltage, V_in (CONSISTENT with the DCM LTspice runs of `sepic_stage.md` §4: the node sits at V_in for the zero-current part).
- W4 C_oss loss ½·C_oss·V_on²·f. Gate drive Q_g·V_GS·f dissipated in the driver and gate resistors, not in the FET.
- W5 Diode: V_F·I_avg + r_d·I_rms². Recovery (CCM only, when the diode still carries current as the FET turns on): Q_rr·V_R·f/2 in the diode and the same again in the FET (GUESS split, as the other stages).
- W6 Ratings: switch V_DS peak against the derating × V_DS(max), diode reverse peak against derating × V_RRM, at Vin min and max, full load; gate current against the driver limit.
- W7 Not modelled: switch-node ringing and snubbers, the diode's junction capacitance, leakage-inductance spikes of a coupled inductor, the gate-drive supply. Starting parts are made-up values. The stage on tab 2 still uses
  the tab 1 diode drop; losses are fed back on the loss tab (tab 6).

## 2. Tab

Left: main FET picker (your FETs / library), its data, save to my list, gate drive and ratings. Right: switching times, currents and voltages at the sliders' point, loss table. Below: the diode (library choice, data, derating, reverse voltage and currents),
and plots of the losses against Vin and against load plus the switch voltage against Vin. Parts are saved in the project (`sepic_switching`).

## 3. Tests

`opd-core`: CCM terms by hand, DCM turn-on at zero current with no recovery and V_on = V_in, rating and drive checks. `opd-app`: the tab draws at CCM and DCM points; project round trip.
