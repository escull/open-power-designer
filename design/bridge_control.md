# Control loop for the bridge family (tab 7, slice 5)

Code: `opd-core::bridge_control` (model), `opd-app::bridge_control_tab` (tab). Built 2026-11-01 (slice 5, step 7). It is the forward family's
approach (`design/forward_control.md`, G1-G11) on the bridge: the buck family's loop (`ni_control`: peak current or voltage mode,
gm or op-amp error amplifier, type II / III compensation, Bode plots, margins) applied to the output side, a buck unit fed from the
secondary voltage less the diode drops. The loop parts follow the suggestions until the user edits one.

## 1. The output side as one buck (`bridge_control::equivalent`)

| Secondary | Equivalent buck |
|---|---|
| Centre tap, full-bridge rectifier | the unit of the stage: one inductor L at 2·f_sw, current Io |
| Current doubler | two interleaved inductors into one capacitor = one buck with L/2 at 2·f_sw carrying the whole current Io (H2) |

For the doubler the equivalent keeps the duty D = t_on/T of each switch and one inductor's ripple (ΔI = V'·D(1−D)/(L·f_sw)); two phases
half a period apart sample the output twice per period, hence 2·f_sw.

## 2. Current sensing (peak current mode)

The current is sensed in the bridge's common return (the primary current): reflected inductor current plus magnetising current. Referred
to the output inductor current the sense resistor is R_s/n, R_s/(2n) for the doubler (the sensed current follows ONE inductor's, the
equivalent buck's is the sum of two). The magnetising current's ramp R_s·V_p/Lm adds to the slope ramp (natural slope compensation); it
starts at −I_m/2 every pulse, so the operating point sees half of it and the sampling all of it (H3), as the forward's active clamp.

Suggestions (at Vin min, full load, ideal stage): the slope ramp for Q = 1 at the sampling pole, m_c = (0.5 + 1/π)/D' (none in DCM), the
magnetising ramp supplying its part first; R_s for a sense peak of 80 % of the limit (E24, down); the divider, crossover (a tenth of the
output stage's frequency), zeros, poles and R_c as the buck family's. Voltage mode is designed at Vin max (its gain ∝ Vin).

## 3. Checks (Vin min and max, full and 10 % load)

The buck family's: phase and gain margin, crossover, subharmonic oscillation, setpoint, current limit at the sense input, minimum on-
and off-time (the off-time is the zero-voltage interval T/2 − t_on); and the controller's largest duty per switch against the stage's duty
at full load (H5).

## 4. Assumptions

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| H1 | The output stage's pulses come at twice the switching frequency (centre tap, full-bridge rectifier): the loop's sampling and crossover (a tenth of it) refer to that frequency. | CONSISTENT | A controller that samples only once per period (voltage-mode PWM at f_sw) sees more delay. |
| H2 | A current doubler = one buck with L/2 at 2·f_sw and the whole current; the ripple cancellation and the unequal phases are left out. | GUESS | The two phases' current sharing and a real controller's per-phase sampling would add details. |
| H3 | Natural slope compensation from the magnetising current; half of its ramp at the operating point, all of it for the sampling. | CONSISTENT (as G3) | With a large Lm the ramp is small and the slope ramp does the work. |
| H4 | Peak current mode is the starting mode for every primary: it balances the volt-seconds cycle by cycle (the push-pull's and the full bridge's DC bias, B11). The half bridge's split capacitor balances itself. | GUESS (rule) | Voltage mode is a click away; tab 3's DC-bias check then matters. |
| H5 | The controller's largest duty is per switch, 5 % above the design's maximum, at most 49 % (the controller leaves the dead time out of the half period). | GUESS | Enter your controller's. |
| H6 | Series loss resistance for the voltage-mode damping = (transformer and inductor copper + main FET conduction + synchronous channels) / the equivalent inductor's RMS current squared. | CONSISTENT (as G5) | — |
| H7 | The controller sits on the primary; the isolated feedback (optocoupler) and the amplifier's own poles are not modelled. | stated limitation | An optocoupler adds a pole and gain spread: check the margins with it. |
| H8 | The sense resistor's loss (two pulses per period through it, in every variant: the half bridge's common-return shunt carries both, fixed 2026-11-02) is in tab 6's budget, carried by the stage. | stated | — |
| H9 | (added 2026-11-21, finding 39) Centre-tapped push-pull in peak current mode: the ramp is designed at Vin min and Vin max so that m_c = 1 + (total ramp)/(up-slope) is at least 2.5 at both ends (total ramp = the magnetising ramp R_s·Vin/Lm + the slope ramp), with R_s lowered so the sense peak stays under the limit at both ends. LTspice, ten runs on the walk-through design (36-60 V, 12 V / 4 A, input filter on): the output wandered at 1-4 kHz (130-220 mV p-p) when the total ramp at 60 V was below about 22.3 V/ms = 1.4 × the up-slope there, and was quiet above it; with the app's own file after the change 17 / 8 mV p-p at 60 / 36 V, load step dip -0.78 %, settling 0.15 ms. The current doubler keeps the old rule (its phase margin fell below 45° with the larger ramp). | CONSISTENT (one design; tight: 22.2 wander, 22.5 quiet) | A different design may need more or less ramp; a smaller Lm or voltage mode also avoids it. |
| H10 | (added 2026-11-21) Half and full bridge in peak current mode: an explicit slope ramp of at least 0.5 × the falling slope of the sensed current, Sf = (Vout + Vf)/(L·n) (the textbook Se ≥ Sf/2 for duty above 50 %), whatever the magnetising current supplies; applied in CCM at both ends of the input range. LTspice, half bridge 100-200 V / 12 V / 4 A with a 1.99 mH target Lm (ungapped ETD44, as built 238 µH, m_c 8.6 from the magnetising ramp alone): Vin 100 V (45 % per switch) oscillated at about 28 kHz, 88 mV p-p, with no explicit ramp; 30 mV per half period (0.34 × Sf) gave 5 mV p-p, 80 mV 0 mV; with the app's 41 mV / R_s 75 mΩ: 4 mV p-p at 100 V and 1 mV at 200 V (200 V was clean before), load step dip -1.64 %, settling 0.05 ms. The earlier half-bridge "mid-point does not settle" observation (`bridge_ltspice.md` §4) was made without this ramp; not re-checked against the mid-point voltage. | CONSISTENT (one design) | The phase-shifted bridge and the LLC are not affected (other control); the full bridge is covered by the same rule and not yet run. |
| H11 | (added 2026-12-15, finding 57, closed-loop LTspice of the example requirements) Full bridge with a blocking capacitor in peak current mode: the capacitor's voltage grows exponentially (the example, 36-60 V, 10 µF, Lm 121 µH, 60 V: x1.5 per 0.3 ms from a few hundred mV to -32 V, then holds there with the output still regulated, at about 5 ms; 22 µF about 12 ms; 47 µF x1.6 per 3 ms and still growing at 30 ms; 100 µF slower still; a slope ramp three times the suggested one slows it (-2.9 V at 8.7 ms) but does not stop it, and costs output (11.2 V: the current limit), the half-bridge's and the push-pull's ramp rules do not apply). The same stage without the capacitor, or in voltage mode with it, is stable over 30 ms at both corners (the capacitor stays within ±0.02 V, the output within 1.3 %). Mechanism (CONSISTENT): once the pulse ends the magnetising current stays in the centre-tapped secondary (both rectifiers conduct), so the capacitor only carries the pulses' current; a voltage v on it shortens one polarity's pulse by Δt = 2·X·Lm·v/Vin² (X = the peak magnetising current), and the load current's share I_L/n of the charge in the longer pulse then pushes v further: growth rate about 2·(I_L/n)·X·Lm/(Vin²·C·T) = 1400/s for the example against 1440/s seen at 10 µF. A cycle-by-cycle model of the stage (pulse ends when the sensed current plus ramp reaches a fixed threshold) gives 360 / 160 / 75 per second at 22 / 47 / 100 µF against about 300 / 160 / - seen, 600 against 1440 at 10 µF, and a growth that the ramp reduces but a ramp three times the suggested one only just removes where LTspice still grows: so no ramp rule is given. Voltage mode has equal pulses by construction, so there is no feedback. The starting mode of the full bridge with a blocking capacitor is therefore voltage mode (`starting_mode_for`), and peak current mode there is a problem (`BlockedCurrentMode`). | CONSISTENT (one design; the sign and the 1/C trend are firm, the size within 2.5x) | The half bridge's split capacitors pass the same closed-loop check in LTspice (the examples, 100 kHz) and are not touched here; a different Lm or load may move the growth rate but not its sign (positive feedback while I_L/n is larger than X-ish, which is any loaded design). A saved full-bridge project that has not chosen its mode (the walk-through's) now opens in voltage mode with the compensator suggested for it. |

## 5. Observations

With the starting parts and the losses fed back the suggestions are stable in both modes at every corner for all nine pairings. While building
it the current doubler in peak current mode first came out 0.5 dB short of the gain margin: the sense resistor had to be referred to the
sum of the two inductors' currents (R_s/(2n)) and the equivalent buck run at twice the frequency; with that the doubler behaves like the
other secondaries.

## 6. Checks in code

`bridge_control::tests`: the doubler's equivalent stage (L/2, 2·f_sw, same duty, whole current) and the others' unit as it is; the current
mode gain g_m = n/(a_cs·R_s) and the sampling ramp by hand; suggestions stable in both modes for the nine pairings; the duty and current-
limit checks fire; the sense resistor's loss. `opd-app bridge_control_tab::tests::bridge_tab_7`: three primaries with centre tap and doubler,
losses fed back, both modes and amplifiers have no problems and tab 7 is done, the sense resistor is in the budget in current mode only, a
low duty limit is flagged, the loop survives save and open; `render::tab_7_draws`.
