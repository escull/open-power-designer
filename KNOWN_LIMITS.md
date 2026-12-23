# Known limits per topology

> **Last updated:** 2026-11-24 | Written from the design notes (`design/`) and the on-screen review log
> ([walk-through](design/reviews/OPD_manual_tests_walkthrough.md)). It says what each topology's model does **not** do, so an engineer knows
> where to look at a bench or in a simulator before trusting a number. Labels: **stated** (the tab says so), **checked** (against LTspice or
> by hand, noted), **guess** (a rule of thumb, kept visible in `design/`), **open** (a known gap).

## How to read a design from this tool

Every topology gives the same nine tabs (requirements, power stage, magnetics, switching, capacitors, losses, control, EMI, report), an LTspice
export (open and closed loop), a bill of materials and an HTML report. "No open problems" on all nine tabs means the checks the tool has all pass;
it does **not** mean the design is validated. The limits below are what the checks cannot see.

## Everywhere

| Limit | Why it matters | Where |
|---|---|---|
| Winding AC resistance is Dowell's one-dimensional formula for one sinusoid at fsw: the harmonics of pulsed currents, 2-D fields and fringing at the gap are not counted. Litz is treated as a square stack of strands (no twisting effects) | Copper loss of pulsed-current windings reads low; litz FR is an estimate | tab 3 |
| Not sourced: enamelled wire build above 1.32 mm (carried on from the 1.32 mm size) and the 1.07 build bulge; thermal resistance against core volume is quoted by secondary sources only (`design/data_sources.md`) | Treat fill and temperature rise as estimates | tab 3 |
| Starting parts (FETs, diodes, capacitors) are made-up example values | Losses, voltage stress and ESR are only as good as the parts typed in or taken from the library | tab 4, 5 |
| The shipped library covers Ferroxcube ETD29 to ETD59 and four ferrites, and Magnetics powder toroids of 10 to 48 mm; some sheets are old revisions, and the ferrite loss fits read high against the material sheets | Other shapes need your own rows; check a part against the current data sheet and your stock | library |
| Core loss uses the Steinmetz-type fit of the material (frequency range of the fit shown); a point outside its range is flagged but not extrapolated sensibly | Losses at the edge of the fit are a guess | `design/core_search.md` |
| "Smallest core that fits" picks the smallest size that passes every check, then the lowest-loss winding on that size; it never trades a bigger core for lower loss, and it does not look at the tabs after tab 3 | A smaller core can run hotter (the LLC transformer rises from 56 C to 75 C on the full bridge) and can move a downstream line (the active clamp's clamp-capacitor voltage); read the other tabs after a search | tab 3; finding 43 |
| Leakage inductance of a built transformer is an estimate (textbook formulas); tab 2's assumed value is used for the stage | The estimate is shown against the assumption but is not enforced (push-pull: 849 nH estimated against 500 nH assumed, no check) | tab 3; [QUIRKS.md](QUIRKS.md) |
| Ceramic capacitors: DC-bias derating is a generic curve (X7R, X5R, C0G) and a **guess** until the datasheet value is typed; temperature and ageing are not modelled | Ripple and loss on ceramic banks | tab 5 |
| Isolated feedback (optocoupler plus shunt regulator) is modelled on the flyback only; the other isolated converters assume the controller sits on the output's ground | Loop numbers ignore the optocoupler's pole and CTR spread | control tabs |
| Radiated emissions, primary-to-secondary capacitance (the large common-mode path of an isolated converter with an earthed output), switch-node ringing and snubbers are not modelled | EMI tab covers conducted emissions only, with a LISN model | EMI tabs |
| Gate drive: floating or bootstrap drives, gate transformers and the controller's start-up are not modelled | High-side FET drive circuits are the engineer's | tab 4 |
| Start-up, soft start, inrush, fault and burst-mode behaviour are not modelled | Steady state and small-signal loop only | all |
| LTspice files: the generated models are for the loop and the steady-state waveforms, not a signoff; run times differ (the LLC closed-loop file is long) | See each family's `*_ltspice.md` | tab 9 |

## Buck, synchronous buck, boost, inverting buck-boost (`ni_*`)

- Light load: the synchronous FET's diode emulation is not reproduced in the LTspice file at light load, so the open loop reads 24-36 % low on any synchronous-rectifier design (**stated**, seen again 25 Nov); the diode versions agree: boost +0.9 %, inverting +0.8 %, flyback +5 to +10 % (the sheet's edges on a 340 ns on-time); the DCM turn-on loss uses an envelope estimate of the ring with Q = 5 (**guess**).
- The diode buck's open loop in LTspice reads 7.7 % high at 60 V in (the app's switching-loss model looks pessimistic: **checked**, not proven which side is right).
- Inverting buck-boost: magnitudes throughout; the negative output needs a level shift or a controller referenced to the negative rail (**stated**).
- Powder-core and off-the-shelf-inductor modes are lightly reviewed; permeability against temperature and frequency is not modelled in the powder mode.
- Reverse recovery of the diode: half in the diode, half in the main FET's turn-on, CCM only, constant Qrr (**guess**).

## Flyback (multiple outputs)

- The duty ignores the leakage commutation drop: open loop in LTspice is about 4 % low at the default design (**checked**, open). At the top of the input range (375 V, full load) it reads about 2 % high: the switch's turn-off lengthens the short on-time by about 3 % (**consistent**).
- DCM: valley switching and the ring phase are not modelled; the DCM suggestion sits on the CCM/DCM border (no margin field on tab 1: **open**); the RHP zero and high-frequency pole of DCM are not in the control plant.
- Winding model: more than two layers, custom cores and the IEC-2 winding type are not done.
- Rectifier reverse recovery in CCM and junction capacitance are not modelled (CCM body-diode Qrr appears in the main FET's turn-on as a guess).
- The feedback schematic on tab 7 and the EMI limits are open items on the tab notes.

## Forward: single-switch, two-switch, active clamp

- Isolated feedback not modelled (G8).
- Winding model: IEC-2 winding type, custom cores, some DCM and layer corners (`notes/spec/forward_spec.md` section 8) are not done.
- Two-switch open loop in LTspice reads 3.5 % high at 375 V in (**checked**; the app's duty carries the losses of hot parts; not proven).
- Active clamp, peak current mode: the clamp's Lm-C resonance limits the current-mode bandwidth, so the suggestion lowers the crossover until the full-load margins pass (281 Hz on the review design, G12). **LTspice at 150 V, full load (24 Nov, **checked**): stable, no ringing, but the load step 2 A -> 4 A dips the output 21 % (9.47 V) and the release overshoots 18 % (14.15 V), settling in about 2.3 ms** - the price of the slow loop with a 122 uF bank; light-load DCM phase margin is 43-44 degrees and flagged (**open**); 100 V and the light-load corners not run.
- Active clamp, voltage mode: the clamp's resonance couples into the bus through the input filter's output impedance, and the loop model includes it (finding 58, fixed 15 Dec, checked against LTspice's loop gain). The price on the example is a slow loop (crossover 133 Hz at 36 V, dip 8 % on a 50 -> 100 % step); a clamp capacitor or filter damping that keeps the two resonances apart gives it back. Not in the model: DCM, current mode, a source that is not stiff; the notch at the clamp's resonance is deeper than LTspice's.
- Active clamp: the clamp capacitor's voltage rises with the turns ratio (Vin x D / (1 - D)); the transformer search can move it above the capacitor's derated rating (the tab 5 line says so and offers the next rating).
- Leakage inductance spikes on the main switch and the reset or clamp circuit's ringing are not modelled (F5).

## Push-pull, half bridge, full bridge, phase-shifted full bridge (`bridge_*`)

- Light load (open-loop LTspice at 10 % load, **checked** 25-26 Nov, diode rectifiers): the half bridge, push-pull and full bridge read +2.8 %, +2.8 % and +5.2 % at the high-line corner and +0.3 %, 0.0 % and -3.1 % at the low-line corner (the output stage is solved with the magnetising current in it, finding 52, fixed 26 Nov; the low-line points are still flagged as too light for the magnetising current, B8; the residue at high line is the sheet's switch edges on a 1.1 us pulse). Not covered: loads below 10 %. The current doubler at light load with a large magnetising current: solved with the magnetising current in it (finding 53, 26 Nov), LTspice at 10 % load agrees to 1-4 % (+2.6 / -1.1 % full bridge, +4.3 / -1.6 % push-pull) when the sheet's switch-node capacitance is cut; with the sheet's own FET capacitance it reads +20 to +125 % because the node takes about 0.5 us to swing 375 V on 0.1-0.2 A of primary current and the secondary keeps conducting (an effective pulse about 1.8 times the commanded one): the stage does not model the node transition time (finding 54, open; most visible at light load and high line, for every bridge variant); the stage marks points invalid (B8) where the magnetising peak exceeds 5 % of the unit's mean current. The phase-shifted bridge agrees to 3 %. With synchronous rectifiers the generated sheet has no diode emulation and reads 24-36 % low (forced CCM): a limit of the sheet, not the model.
- The peak-current-mode ramp rules rest on one design each: 2.5 for the push-pull (H9, ten LTspice runs), half-slope ramp for the half and full bridge (H10); another design may need more ramp (**open**).
- Current doubler keeps the old ramp rule; synchronous rectifiers do not lower tab 1's Vf that the stage uses (the tab 6 line says so: W8).
- Loop at light load where the magnetising current shortens the pulse: the margins on tab 7 are those of the plain averaged model (finding 55); LTspice load steps at 10 % load on the full bridge and push-pull show no ringing (**checked**), the phase margin itself is not measured (**open**).
- Full bridge with a blocking capacitor: peak current mode lets the capacitor's voltage grow (to half the supply within 5-12 ms in LTspice for 10-22 µF; still growing at 30 ms for 47 µF); the stage starts in voltage mode then (stable over 30 ms, dip 1.2 % on a 50 -> 100 % step), and peak current mode is a problem on tab 7 (finding 57, fixed 15 Dec; design note H11). The half bridge's split capacitors were not checked for it beyond the example's closed loop.
- Magnetising current: the circulating magnetising current in the zero-current interval is not modelled (the stage's note); the leakage assumption (500 nH, B10) is not enforced against the build's estimate.
- Half bridge: the mid-point voltage was not re-measured after the blocking-capacitor change.
- Phase-shifted full bridge: ZVS is a design target with its ranges shown honestly; the suggested Lk meets the energy condition but the transition also needs time inside the dead time (finding 24: the default 150 ns misses a 40 % target, 300 ns meets it); the leakage estimate on tab 3 is textbook, not verified against a measurement; synchronous rectification options are lightly reviewed.
- Floating gate drives and the optocoupler are not modelled.

## LLC half bridge and full bridge (`llc_*`)

- A single series Cr; the split-capacitor pair of the half bridge is not modelled (K3). Fringing-field copper loss at large gaps (3-4 mm on the full bridge) is not modelled (X4).
- Control: direct frequency control with a linear oscillator only; charge control, hybrid hysteretic control, burst mode and the frequency limits are not modelled (F1, F6). The suggested loop is deliberately slow (a few hundred hertz).
- Light load: since 2026-11-24 (finding 51) the open loop is checked in LTspice at 300 V in, 100 % and 10 % load (12.010 V and 12.026 V at the app's frequencies, 80.46 and 81.99 kHz). Not checked: 400 V light load, below-resonance transients, burst mode, and the long closed-loop run (finding 28) (**open**). ZVS at 20 % load and 400 V rules the Lm: the default Lm is capped with a 1.5 margin, which costs about a point of efficiency at 300 V.
- A hard turn-on with a capacitive tank, and the synchronous FETs' body-diode recovery, are reported as problems or not modelled (S5, S6).
- The resonant inductor's loss is mostly core loss (about 0.9-1.0 W on the review designs, about 20 % of the half bridge's total); the search cannot reduce it through the winding.
- Resonant inductor: one core, whole winding in one section; distributed-gap and planar builds are not modelled (X8).

## Boost PFC (CCM)

- CCM only: DCM near the line zero crossings, CrCM, start-up, inrush and the swinging-inductor mode are not modelled or are parked (D10).
- Line-current distortion from the current loop's finite gain is estimated on tab 7 (D15); the EN 61000-3-2 harmonics themselves are not computed.
- A default design needs the loop suggestions together with the filter (D16: the film capacitor is raised until the filter check and the distortion check both pass) and, on the example parts, a heatsink for the FET and a second bus capacitor.
- No published reference design to compare with. LTspice on the final design (24 Nov, **checked**, 85 V, 300 W, open loop, 3 line cycles): PF 0.9997, line current 3.67 A rms, inductor peak 5.41 A (1.8 % under the app), efficiency 95.5 % against the app's 93.6 % (the sheet's diode has no recovery and the fitted VDMOS switches faster than the app's model: the 6.5 W is in the switching rows; **consistent, not proven which side is right**). Not run: the closed loop (0.56 s of simulated time), 265 V, start-up.
- Swinging-inductor tab and the PFC switching tab have no amber margin colour.

## SEPIC, Ćuk, Zeta (`sepic_*`, `cuk_zeta_*`)

- Hand-checked by the agent, **not yet reviewed on screen by the maintainer**.
- DCM corners in LTspice (25 Nov, open loop, **checked**): at 10 % load the duty, currents and input power agree to under 1 % at 36 V and 60 V; at 3 % load and 60 V (on-time 600 ns) the sheet's switch edges make the effective on-time about 5 % longer, so the converter delivers about 13 % more energy than the app's duty gives (output 6 % high open loop). Closed-loop DCM and the coupled-inductor variant are not run.
- The coupled-inductor variant is built but not exercised in a walk-through; DCM corners are not in LTspice; the RHP-zero formula is not reproduced in closed form for the Ćuk and Zeta (the Zeta uses the Ćuk's number: a Zeta-specific plant was not checked).
- Load-step estimate on tab 7 is a rule, not a model (**needs a design decision**); the Ćuk's crossover is limited to RHP zero / 5 (about 1 kHz at 36 V), which is a property of the topology.
- Zeta: the high-side gate drive is not modelled.
- Switch-node ringing, snubbers and the leakage spikes of a coupled inductor are not modelled (W7).

## Not started

Weinberg, QR flyback, two-switch flyback, series-capacitor buck, interleaved and three-phase PFC, totem-pole PFC, CLLC, DAB.

## Carried-loss representation in the other converters (checked 25 Nov)

The LLC's light-load frequency was wrong because the series-path loss was carried as an extra drop at the output clamp (finding 51). The bridge, forward and flyback families carry their conduction and copper losses into the duty the same way (the "fed-back losses"); at light load the same effect could move their duty or frequency. Checked on 25 Nov (open-loop LTspice at 10 % load, one point per family, the diode versions where the project used synchronous rectifiers): no error of the LLC's size. What the check did find is the bridge family's magnetising-energy gap above.
- Light load, closed loop (LTspice, 10 % -> 50 % -> 10 % step, 16 Dec): all 35 runs of the example requirements are stable, but the active-clamp forward dips -20 / -29 % (3-4 times its 50 -> 100 % dip, recovery 3-6 ms; finding 59, open) and the full bridge in voltage mode dips -4.9 / -3.4 % (against -1.2 %; finding 60, open). The app's tab 7 checks margins at 10 % load but not how fast the output recovers there.
