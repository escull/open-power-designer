# Hardening sweep

Every topology driven through the whole app headless, looking for what a person would hit and the feature tests would not: `crates/opd-app/src/stress.rs`. The tests are `#[ignore]`d (about 15 minutes in all on the maintainer's machine); one short form runs with the normal tests.

```bash
cargo test --offline -p opd-app stress_sweep -- --ignored --nocapture
```

`OPD_STRESS_OUT=<file>` keeps the log (each tab's status and problems), `OPD_STRESS_ONLY=<part of a name>` narrows it, `OPD_STRESS_STEP=<n>` takes every n-th core.

| Test | What it does |
|---|---|
| `stress_sweep` | Every topology through 3 or 4 realistic requirements (1.2 V to 400 V, 0.5 A to 100 A, 65 kHz to 500 kHz). Each tab drawn at Vin min and max, full, 10 % and 1 % load; report, BOM, LTspice files and drawing checks; save, reopen, the same status on every tab. |
| `stress_odd` | 11 sets of nonsense requirements on every topology: Vin min above max, zeros, negatives, 1 MV and 100 MHz, 1 mV, output above and below input, a drop above the output. |
| `stress_cores` | A spread of the library's cores, each with a middle material, on every topology. |
| `stress_outputs` | Three outputs on the isolated families; every secondary type on the bridges. |
| `odd_inputs_stay_up` | The short form of `stress_odd` without the LLC: runs with the normal tests. |

Faults it reports: a panic (with where), a hang (a case over 120 s), `NaN` or `inf` on a screen, in the report or in an LTspice file, an efficiency outside 0 to 100 %, a negative power, a drawing fault, a tab whose status changes on reopening.

Not covered: the look of a page; clicks (it sets the fields directly, so each button's own code is out of its reach); whether a number is right, for which hand calculations and LTspice stay the check. Only a sample of the cores was run (every 25th of 207, so 9), with one material each. Each tab's problem list in the log was summarised and read by hand once, not case by case.

## What it found (2026-11-05)

| Found | Cause | Fix |
|---|---|---|
| A hang (or very long run) on the inverting buck-boost with a 0 V output; panics with zero or negative requirements | `requirements_ok` looked at the input and the frequency, not the outputs, so 0 V or 0 A went through to the models | It now wants every output's voltage and current positive and every value finite; the tabs already wait on it |
| `inf H`, `NaN H`, `-inf Ω` on screen | The display helper printed whatever it got | `eng` shows a dash for a value that is not finite |
| The flyback's power stage tab with bad requirements: "Lp is NaN× the suggestion", or "No problems" | It alone did not wait on `requirements_ok` | It now says to complete the requirements, and its status is not started |
| "B peak 251 mT above the limit 251 mT", there or not with the settling (boost, 24 V to 400 V) | The suggested turns use the ideal current, the check the fed-back one, and the check allowed only 1e-9 over | `magnetics::B_LIMIT_OVER`: up to 0.5 % over the limit does not count (the limit is itself a rough budget) |

The panics inside the report and the LTspice export (including a stack overflow on the PFC) came only from the sweep calling them with bad requirements, which the report tab's buttons do not allow: the sweep now holds back the same way. Those functions themselves are still not safe to call with bad requirements.

One line of the screen is left on purpose: with a 5 V drop typed on tab 1, tab 6 says the stage carries a negative power besides the outputs and that drop, which is true (the part's real drop is smaller). The check skips those lines.

After the fixes the four sweeps are clean of panics, hangs and NaN (66, 198, 162 and 46 cases, core sweep at every 25th core). The flyback's cases start from the suggested design: its target does not follow tab 1 by itself.

## LTspice: the input filter and the error amplifier

The LLC's filter check had passed a filter that rang (`design/llc_emi.md` section 3), so the other families' check, the filter's output impedance against V²/P, was tried the same way: closed-loop files at Vin min, the suggested parts, a 50 % to 100 % load step (`write_filter_benches`). Bus and COMP are read against PGND, and a non-isolated output too: the return swings against 0.

| Stage | Tab 8 | Bus after the step | Output |
|---|---|---|---|
| Buck 36 V → 12 V / 10 A, 200 kHz | passes | down to 29 V, settles in about 1 ms | about 12 V, up to 12.3 V on unloading |
| Boost 12 V → 48 V / 3 A, 200 kHz | **flagged** (1.48 Ω against 0.96 Ω) | 5 V to 25 V, large swings for several ms, decaying by the end of the run | swings with it |
| SEPIC 36 V → 24 V / 3 A, 200 kHz | passes | within about 1 V, settles | about 24 V (switching spikes aside) |
| Flyback 120 V → 12 V / 4 A, 100 kHz (no damper suggested) | passes | no ring; a slow drift of the start value | 11.8 V to 12.2 V |
| Forward 36 V → 12 V / 5 A, 200 kHz | passes | 34.8 V to 36.6 V, settles | 11.75 V to 12.16 V, settles |
| Full bridge 36 V → 12 V / 20 A, 100 kHz | passes | 35.4 V to 36.6 V, settles | 11.67 V to 12.3 V, settles |
| Phase-shifted 360 V → 48 V / 20 A, 200 kHz | passes | within about 1.3 V, settles | 48.0 V to 48.3 V |

So the check holds for these seven (CONSISTENT): what it passes settled, what rang was flagged. These loops cross over above the filter's resonance, which is what V²/P assumes; the LLC's did not. A stage with a slow loop could still get past it (GUESS, no such case tried). The buck's 7 V dip on a 36 V bus is stable and no check speaks of it: a filter's droop on a load step is not reported anywhere yet.

The same runs found a fault in the files: the gm amplifier's COMP had no clamp. In the phase-shifted bridge at 48 V, COMP wound up to 33 V during the start-up and stayed high, so the output sat at 49 V to 53 V all run and looked like a stage that does not regulate. A real amplifier clamps. `ltspice_ni::controller` now clamps COMP to 0 and to 1.1 × the top of its useful range through a steep slope (a switch in the formula stopped LTspice: "time step too small"); the same run then regulates to 48.0 V. The buck family, SEPIC family, forward and bridge files use it, and so, by mistake, did the LLC's (next section); the PFC's amplifier is its own and has no clamp. Of the seven, the buck and the phase-shifted bridge were rerun with the final form of the clamp; the others with the same formula written out in one line.

## LTspice: light load and DCM (2026-11-06)

The corners: Vin max, from the suggested design (`write_corner_benches`). Open loop at the app's duty, 10 % load: does the output land where the app says? Closed loop at 10 % and at 1 %, each with its 50 % step, and a step between 10 % and 100 %. Efficiency in closed loop with no step, against tab 6. One run at a time.

### What was wrong, and is fixed

| Found | Cause | Fix |
|---|---|---|
| **Phase-shifted bridge: every duty about 10 % too low, at every load.** Open loop 43.7 V at full load, 41 V at 10 %, against 48 V. So the app's turns ratio left less room than it showed: at Vin min the pulse needed about 46 % where the app said 41.4 %. | Lk carries the magnetising current too, so Lk and Lm divide the primary voltage. The ZVS suggestion had lowered Lm to 113 µH beside 13 µH of Lk, k = 0.89. The bench behind the model had 2.5 %. | `design/psfb_stage.md` P11: V_sec = k·V_in/n, with k·Lk/n² in series with the output inductor. Open loop now 47.83 V (Vin max), 47.68 V (Vin min), 46.55 V (10 %). |
| **Phase-shifted closed loop locked up** with COMP at its ceiling and no pulses, until the output had fallen to about 0 V (10 % to 100 % step file: down to −1.4 V, then 48 A in the inductor). At 10 % load, bursts with an 18.8 A inductor peak instead of 5.4 A. This was also the earlier "starts at 9 V" nobody could explain. | The drive delays each turn-on by the 150 ns dead time and the blanking was also 150 ns, so a hard turn-on's spike landed just after the blanking and ended the pulse. No inductor current, no ZVS: every pulse the same. (That the 18.8 A bursts had the same cause is CONSISTENT: they went with the same change.) | `ltspice_bridge::t_blank`: blanking + dead time. Clean at 10 % and 1 %, and the step dips to 47.4 V. |
| **LLC closed loop held at 21.8 V: a fault from the COMP clamp of the previous round**, which also went into the LLC's amplifier (this note said it had not). Its COMP works around 1 V, and the clamp's top came from a current-sense setting the LLC does not use: 0.22 V. | The shared `feedback` block. | `feedback_range`: the LLC's clamps come from its frequency limits. Regulates again at 10 %, 1 % and through the step, on shortened runs (tset 3 ms). |
| **Synchronous buck, 1 % load: duty 24.7 %** where 20.3 % is right, peak 3.0 A against LTspice's 2.43 A. | The fed-back losses as a drop P/I_avg, with an average of 0.1 A under a 5 A ripple. | `design/ni_losses.md` L12: P/I_rms; the rest from the source. Now 20.3 % and 2.63 A. |
| `suggest_lm_for_zvs` gave up and kept the largest Lm once the divider was in (ZVS down to 91 % load, target 40 %). | It started at Lm/100, where the divider puts the output out of reach. | It walks down from the top. |

Also from P11: the transformer's volt-seconds on this bridge are now k·V_in·t_eff (they counted the commutation, when the primary is clamped), and the design settles over more passes (n and Lm depend on each other): the test's limit went from 8 to 14. It does settle.

### Closed loop at light load

The ranges are read from the saved run. For the inverting stage, Ćuk, Zeta, two-switch forward, active clamp, push-pull, half bridge, LLC and PFC only every other eighth of the run was read, so their extremes may be a little wider. The phase-shifted bridge's 10 % and 1 % columns are from the run before the transformer's volt-seconds changed (Lm 115 µH against the final 108 µH); its step and open-loop runs are final.

| Stage | 10 % | 1 % | 10 % → 100 % → 10 %: output range |
|---|---|---|---|
| Buck 60 → 12 V | regulates | COMP reaches 0 at the step's 0.5 %, output rises slowly (12.14 V) | 11.39 to 12.58 V |
| Sync buck | regulates | regulates | 11.42 to 12.57 V |
| Boost 24 → 48 V | regulates | regulates | 42.5 to 51 V read against PGND, slow to settle (3.8 ms run ends at 48.2 V) |
| Inverting 24 → 12 V | regulates | regulates | 10.4 to 12.5 V against PGND |
| SEPIC, Ćuk, Zeta 60 → 24 V | regulates at the divider's 23.90 V | regulates | Ćuk and Zeta about 22.3 to 25.1 V; the SEPIC's reading is spiky (20.8 to 27.6 V against PGND) |
| Flyback 375 → 12 V | regulates | COMP at its floor, output rises to 12.44 V | 11.5 to 12.3 V |
| Forward single, two-switch | regulates | COMP reaches 0 at the step's 0.5 % (12.07 V, rising), two-switch 12.01 V | 11.69 to 12.30 V |
| Active clamp | regulates | regulates | 11.70 to 12.18 V |
| Push-pull, half bridge, full bridge | regulates | regulates | 11.32 to 12.62 V (full bridge); push-pull and half bridge within 11.7 to 12.1 V where read |
| Phase-shifted 420 → 48 V | regulates | COMP at 0, 48.3 to 48.8 V | 47.37 to 48.57 V |
| LLC half bridge 420 → 24 V (shortened) | regulates, slow wobble to 23.91 V at the end | regulates | 22.04 to 25.44 V |
| Boost PFC 265 V → 400 V (cut off at 280 s, 0.4 s in) | 400 to 402 V | not run | 350 to 422 V |

The rising outputs at the lowest loads are the minimum pulse: after the blanking the file's pulse delivers more than the load takes, and the file has no pulse skipping, which a real controller would. The phase-shifted bridge reaches it soonest (blanking plus dead time). Tab 7's minimum on-time check looks at 100 % and 10 % load, not at 1 %. The flyback's COMP goes to −3.8 V there, which an optocoupler's transistor would not do: harmless beside its 16 µs time constant, left as it is.

### Open loop at 10 % load against the app's duty

| Stage | Output against target | Reading |
|---|---|---|
| Inverting | −12.01 V / 12 V | matches |
| Boost, SEPIC, Ćuk, Zeta | 47.5 V / 48 V, 23.8 V / 24 V, still drifting down slowly | −1 % |
| Buck, sync buck, small buck | +1.5 to +2.5 %, still rising | the file draws neither gate drive nor controller |
| Forward single, two-switch, active clamp | 12.36, 12.29, 12.18 V / 12 V | same |
| Phase-shifted | 46.6 V / 48 V | −3 %: the pulse starts late when the lagging leg loses ZVS (GUESS for what is left after P11) |
| Full bridge, half bridge, push-pull | 12.73, 12.74, 13.21 V / 12 V | the magnetising energy reaches the output in DCM: with Lm × 100 the full bridge gives 12.21 V. Not modelled: the app's duty is high by roughly 5 to 10 % there (an estimate from the output's error), the closed loop trims it, the currents hardly change |
| Flyback | 12.80 V at 10 ms, still rising, / 12 V | high; the cause was not separated from the fed-back losses the file does not draw |
| LLC half bridge | 24.42 V / 24 V (and 24.1 V at full load) | +1.7 % |

Peak currents agreed within about 3 % where they were compared (buck, boost, SEPIC family, inverting, forward and full bridge primaries). In a DCM stage a small error in the duty shows large in an open-loop output, so these spreads are the file's sensitivity as much as the model's error.

### Efficiency: LTspice against tab 6

| Stage | 10 % load | Full load |
|---|---|---|
| Buck | 93.1 / 91.6 % | 94.6 / 94.5 % |
| Sync buck | 94.8 / 93.5 % | 96.7 / 96.6 % |
| Boost | 97.5 / 97.2 % | 97.5 / 98.0 % |
| SEPIC | 90.8 / 89.8 % | 95.3 / 94.8 % |
| Forward | 86.1 / 83.0 % | 92.1 / 91.0 % |
| Full bridge | 93.6 / 90.2 % | 92.6 / 92.4 % |
| Phase-shifted (after the fixes) | 96.0 / 93.9 % | 88.6 / 86.3 % |
| Flyback | not measured (the bulk capacitor carries the run, and shrinking it let the return drift) | 92.8 / 89.5 %, 4.7 µF bulk |

So tab 6 reads lower than LTspice nearly everywhere, by little at full load and by up to 3.4 points at 10 %: on the careful side. Part of it is what the files leave out: gate drive and controller draw nothing there (CONFIRMED in the files). The rest is not separated. In the phase-shifted row the placeholder parts and the suggested transformer are poor (tab 3 says no thermal equilibrium, its saturation line then reads "Bsat 0 mT", which is misleading): that gap is about the same at both loads and is not a statement about a good design.

### Not done

The FRA at light load, so the loop's margins there are unmeasured: these are regulation and step results. Vin min corners other than the phase-shifted bridge. AC input on the flyback. Current doubler at a high Lk/Lm. PFC at 1 %, at low line, and its current shape at light load: only its output was read. The LLC's runs are shortened and show a slow wobble that has not been run out.
