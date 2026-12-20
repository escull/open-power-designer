# LLC switches and rectifiers (slice 9, tab 4)

`opd_core::llc_switching`, tab `crates/opd-app/src/llc_switching_tab.rs`. Written 2026-11-05. The tank comes from `design/llc_stage.md`, as built by `design/llc_transformer.md`.

## 1. What it covers
| Part | Half bridge | Full bridge | Current | Off-state / reverse voltage |
|---|---|---|---|---|
| Main FETs (one part) | 2 | 4 | the tank's current for one half period (`Point::fet`) | Vin + V_SD |
| Rectifier, centre tap | 2 | 2 | one half's pulse (`Point::rect`) | 2·V_o + V_f |
| Rectifier, full-bridge | 4 | 4 | the same pulse, two devices in series | V_o + V_f |

Everything is evaluated at the point's own operating frequency f, which moves with Vin and the load.

## 2. Main FET, per device, one turn-on and one turn-off per period
- Conduction: I_fet,rms²·R_DS(on)·hot factor.
- Turn-off, at the tank's current at the switching instant I_off. The channel current falls linearly over t_fall while the node capacitance C = 2·C_eq takes the rest, so the drain rises as v(t) = I·t²/(2·C·t_fall), up to the rail:

      E_off = I²·t_fall²/(24·C)                        rail not reached within t_fall
      E_off = I²/(2·C·t_fall)·(t1³/3 − t1⁴/(4·t_fall)) + V·I·(t_fall − t1)²/(2·t_fall)     with t1 = √(2·C·t_fall·V/I)

  It tends to the hard-switched ½·V·I·t_fall as C goes to zero (test against a numerical integration, `turn_off_energy_by_integration`).
- Turn-on: none while the node swings within the dead time (`Point::zvs`). Otherwise overlap ½·V_left·|I|·t_rise·f and C_oss ½·C_oss·V_left²·f at the voltage left on the drain.
- Body diode: from the end of the node's swing to the end of the dead time, V_SD·I_off·(t_dead − t_tr)·f.
- Gate drive, in the driver: Q_g·V_GS·f per FET.

Why the capacitive turn-off matters: charging the full ½·V·I·t_fall gave 1.5 W per FET at the top of the input range; with the node capacitance it is 0.02 W. The hard-switched formula would have made the turn-off look like the largest FET loss, when it is the smallest.

## 3. Rectifier, per device
Diode: V_F·I_avg + r_d·I_rms². Recovery ½·Q_rr·V_R·f is charged only where the half period ends with it still conducting (above 1 % of the output current): below the resonance it turns off by itself. It is not charged to the main FETs: they turn on softly, and the charge flows through the tank.

Synchronous FET:
- channel: I_rms²·R_DS(on)·hot factor;
- body diode in the dead times: the current is close to a half sine of peak I_pk over the conduction time, so it starts and ends at slope π·I_pk/t_cond. The charge is ½·slope·(t_on² + t_off²) + I_rect,off·t_off, times V_SD·f;
- output capacitance ½·C_oss·V_R²·f;
- drive Q_g·V_GS·f plus the controller.

Suggestion: synchronous FETs when they save at least 1 % of the output power and 0.2 W at Vin min or max, full load (the flyback's thresholds, GUESS).

## 4. Checks
Drive cannot switch the FET; peak gate current above the driver; gate fall time longer than the dead time; V_DS above the derated rating at Vin max; rectifier voltage above its derated rating; synchronous drive not above its Miller plateau; the FET's Coss above tab 2's C_eq. Whether the zero-voltage swing holds is tab 2's check (corners at full and light load).

Worked numbers, 360-420 V → 24 V / 12.5 A, 200 kHz resonance, made-up parts (0.4 Ω, 650 V FET; 0.5 V Schottky; 12 mΩ synchronous FET). From the app's own numbers, not measured:

| Point | f | I_off | FET conduction | Turn-off | Body diode | FET total | Diode / sync (each) | All of tab 4 |
|---|---|---|---|---|---|---|---|---|
| Half, 360 V, full load | 173 kHz | 1.55 A | 1.36 W | 0.006 W | 0.03 W | 1.40 W | 3.13 / 2.06 W | 9.16 W |
| Half, 420 V, full load | 229 kHz | 2.30 A | 1.22 W | 0.019 W | 0.08 W | 1.32 W | 3.12 / 1.89 W | 9.02 W |
| Half, 420 V, 20 % load | 241 kHz | 1.43 A | 0.26 W | 0.008 W | 0.03 W | 0.30 W | 0.62 / 0.33 W | 1.99 W |
| Full, 360 V, full load | 174 kHz | 1.62 A | 0.61 W | 0.007 W | 0.04 W | 0.66 W | 3.13 / 2.11 W | 9.08 W |
| Full, 420 V, full load | 235 kHz | 1.78 A | 0.50 W | 0.012 W | 0.05 W | 0.56 W | 3.13 / 1.96 W | 8.78 W |

With these parts the synchronous FETs save 2.3-2.5 W (0.8 % of the output), just under the 1 % threshold, so the suggestion stays on diodes.

## 5. Assumptions and limits
- S1 Linear channel-current fall over the gate model's t_fall, with C_eq constant. Real Coss is strongly non-linear with V_DS, high at low voltage, so the rise starts slower still; C_eq is the charge-equivalent value at the bus voltage. The formula is not checked against a simulation of a real FET or a measurement.
- S2 t_fall comes from the gate-charge model at the plateau (`switching::gate_times`), which assumes the Miller charge is delivered at the full voltage; with the slow capacitive rise it is an upper bound.
- S3 The current is taken as constant at I_off during the fall and the swing.
- S4 The tank itself is solved without the dead time (L3 of the stage note): conduction RMS is not corrected for the dead time.
- S5 A hard turn-on with a capacitive tank also recovers the body diode of the other FET; that loss is not modelled, because the state is reported as a problem on tab 2 and is not a place to run.
- S6 Synchronous FETs turn off at zero current below the resonance; their body-diode recovery above it, and their timing errors, are not modelled. The tank's rectifier drop remains the tab 1 Vf.
- S7 Diode junction capacitance is not modelled.
- S8 The floating gate drives (bootstrap or gate transformer) are not modelled. The starting parts are made-up values.
