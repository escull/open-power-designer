# Design note: output rectifiers, diode or synchronous rectifier (tab 4, lower part)

Status: built 2026-10-23, maintainer to review (maintainer's idea: "should / when do we select diode vs SR?").
Code: `opd-core/src/rectifier.rs` (model),
`opd-app/src/rectifier_tab.rs` (tab 4 section), budget in `opd-core/src/budget.rs`.

## 1. What is calculated, per output
Both candidates are always calculated so they can be compared; the one fitted (radio button) goes into
the loss budget (tab 6) and the rating check. The rectifier current is the power stage's secondary
current: it jumps to its peak when the main FET turns off and ramps down over t_off (to the CCM valley,
or to zero in DCM).

| | Diode | SR (FET + SR controller) |
|---|---|---|
| Conduction | V_F·I_avg + r_d·I_rms² | channel I²·R_DS(on)·hot factor while the FET is on (exact over the ramp minus the dead times) |
| Body diode | – | V_SD × charge carried in the dead time at turn-on (start of the ramp, peak current) and at turn-off (end of the ramp) |
| Reverse recovery | ½·Q_rr·V_rev·f, CCM only (GUESS split: the rest shows in the main FET's turn-on) | not modelled (body diode Q_rr in CCM) |
| Output capacitance | – (junction capacitance not modelled) | ½·C_oss·V_block²·f, V_block = the reverse voltage of the line above (2026-10-31; device loss, all counted in the SR, GUESS where it is dissipated) |
| Drive | – | Q_g·V_GS·f + the controller's own consumption, counted under "Gate drive" on tab 6 (not in the FET) |
| Rating | V_RRM | V_DS(max) |

Effective drop = device loss / I_avg (conduction + body diode + recovery + C_oss): shown for both. A "Use" button
copies the fitted rectifier's effective drop to the output's Vf on tab 1 (that changes the target turns
ratio, so it is the user's step). The rectifier junction temperature on tab 6 uses the device loss only.

Check (Vin max, full load, the highest reverse voltage V_rev = Vout + Vin/n): V_rev ≤ derating × rating
(default 80 %, GUESS: the turn-off ringing is not modelled, so keep margin); SR gate drive above the
FET's Miller plateau.

## 2. The suggestion (the maintainer's question: when SR?)
At Vin min, full load (the largest conduction loss): SR is suggested when it saves at least 1 % of that
output's power **and** at least 0.2 W (both GUESS thresholds; below them the controller, the extra part
and the turn-off timing risk are not worth it). Rule of thumb it reproduces (CONSISTENT with common
practice): SR pays at low Vout and high Iout, a diode at high Vout or low current. Test: 12 V / 4 A →
SR; 5 V / 0.3 A → diode (the SR saves only tens of mW).

## 3. Defaults (made-up parts, GUESS)
Diode: Schottky, V_F = the output's tab 1 Vf, r_d 0, Q_rr 0, 150 V; so the default budget is exactly
the old Vf·I_avg one (tested). SR: made-up 150 V FET, 12 mΩ, Q_g 35 nC, V_SD 0.8 V; V_GS 10 V, hot factor
1.4, dead times 50 ns / 50 ns, controller 50 mW. The FET list (yours, then the library, mostly 12-100 V
parts) can be picked for the SR.

## 4. First result (2026-10-23, app defaults, 85 V full load, ETD34 split as built)
| Output | Diode | SR | Suggestion |
|---|---|---|---|
| 12 V / 4 A | 2.00 W (drop 0.50 V) | 0.62 W (conduction 0.48, body diode 0.06, drive 0.09; drop 0.13 V) | SR, saves 1.38 W (2.9 %) |
| 5 V / 2 A | 0.80 W | 0.23 W | SR, saves 0.57 W (5.6 %) |
Reverse voltage at 375 V: 81 V (12 V) and 35 V (5 V), against 120 V derated. With both SRs fitted the
tab 6 losses fall from 13.6 to about 11.7 W, η 81.0 → about 83.3 % (CONSISTENT: by hand from the
shown numbers).

## 5. Not modelled yet
SR body-diode reverse recovery in CCM, diode junction capacitance and turn-off ringing
(rectifier snubbers), SR controller timing errors at light load / in DCM (early or late turn-off),
R_DS(on) from the junction temperature, the schematic still draws diodes (tab 2).
