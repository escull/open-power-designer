# Boost PFC conducted emissions and AC line filter (slice 4, tab 8)

Code: `opd-core::pfc_emi` (sources, film capacitor, suggestion, checks) on top of the flyback's shared transfers in
`opd-core::emi` (`dm_transfer`, `cm_transfer`, `suggest`, `check`, `leakage`; design note `flyback_emi.md`), app
`pfc_emi_tab.rs`. Built 2026-10-31. Textbook model, checked by tests and LTspice.

## 1. Circuit
Line → LISN (per line 50 Ω ∥ 50 µH) → X capacitor → CM choke + DM inductance → Y capacitors to earth → bridge → film
capacitor `c_hf` across the bridge output → boost inductor / FET / diode. The bus electrolytics (tab 5) sit behind the
boost diode and are not in the noise path. Standard: CISPR 32 / EN 55032 mains port, class A or B (150 kHz-30 MHz,
average limit decides).

## 2. Sources
- DM: harmonics of the inductor current over one switching period (valley → peak over t_on, back over t_off, zero for
  the DCM idle time), from `pfc::line_points` at 48 angles of the half line cycle. RMS = √2·|c_k|·edge, edge =
  min(1, 1/(π·f·t_edge)), t_edge the mean of the tab 4 rise and fall times. Each harmonic keeps its largest value over
  the line angles.
- CM: the switch node: 0 while the FET conducts, V_out + V_f while the diode conducts, the rectified line voltage during
  the DCM idle time; same harmonics, edge cut and worst angle.
- Checks (unit tests): a symmetric triangle of amplitude A has |c_k| = 4A/(π²k²) for odd k, 0 for even; the switch node
  pulse has RMS-coefficient (V_out + V_f)·|sin(πk(1−D))|/(πk).
- Both lines (90 V and 265 V) pass through v = V_out/2 where the ripple is V_out/(4·f·L) whatever the line, so their DM
  harmonics are equal; the corner differences come from the filter's loading.

## 3. Suggestion and checks
The smallest E12 L_DM and L_CM (1 µH-100 mH; the larger of DM and CM at the worst harmonic is stepped first) that put every
harmonic's total the margin (6 dB) below the average limit at Vac min and max, full load. Checks: emission over the
limit at either corner; earth leakage through one Y capacitor at Vac max above the limit (0.25 mA). Reported only:
filter resonance, emulated input resistance, the capacitors' reactive current and a light-load power-factor estimate.

## 3b. Optional second stage (added 2026-10-31)
"Two filter stages" adds X₂ / L_DM2 / L_CM2 / Y₂ next to the converter. DM chain from the line: LISN loop, X₁, L₁, X₂, L₂,
film capacitor with the ripple source; CM chain from the drain: C_par, Y₂ after L_CM2, Y₁ after L_CM1, LISN. Each shunt
takes its share of the current (a cascade of current dividers). With the second stage off the transfers equal the
flyback's single-stage ones (unit test, 1e-12). The suggestion gives both stages the same L_DM and L_CM (M9). The Y
capacitors of both stages add to the earth leakage, so switching the stage on halves stage 1's Y capacitors between the two.
A choke with no Y capacitor after it resonates with the drain capacitance (356 kHz for 10 mH and 20 pF) and makes CM worse
(unit test), hence the split. Default design: one stage L_DM 330 µH + L_CM 39 mH; two stages (Y 1.1 nF each) L_DM 27 µH +
L_CM 4.7 mH per stage.

## 4. Assumptions (for the manual)
| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| M1 | Ideal waveforms: edges cut only by the envelope in §2; no switch-node ringing, no diode recovery spikes, no DCM ring. | CONSISTENT (stated) | Real spectra above a few MHz are higher. |
| M2 | Each harmonic is its largest value over the line cycle (peak hold); the average limit is compared with it. | CONSISTENT (conservative) | The average detector reads lower where the ripple varies across the cycle. |
| M3 | DM and CM added in the worse phase on each line; two LISNs; ideal filter parts (no self-resonance, lossless choke). | CONSISTENT (conservative) | Real attenuation stops growing above the parts' self-resonance. |
| M4 | DCM idle level of the switch node = the rectified line voltage (the ring is not modelled). | CONSISTENT | Ringing adds lines near the ring frequency. |
| M5 | The average-current PFC presents a **resistor** V_ac²/P to its filter from the voltage-loop bandwidth up to the current-loop crossover, so there is no negative-resistance (Middlebrook) instability and no damping branch is suggested. The resistance is plotted against the filter's output impedance for reference only. | CONSISTENT (textbook: resistor emulation) | An interaction of the filter's resonance with the current loop near its crossover is not checked (the loop of tab 7 does not include the filter). |
| M6 | The inductance used is tab 2's (as tabs 4-7): a swinging core would give more ripple at high current. | stated | Larger DM harmonics at the line peak. |
| M7 | Starting values: class B, 6 dB margin, X 470 nF, Y 2 × 2.2 nF, film capacitor 470 nF (ESR 10 mΩ, 15 nH), L_DM resistance 50 mΩ, drain to earth 20 pF, leakage 0.25 mA. | GUESS (placeholders) | The filter scales with them: C_par moves the CM choke almost linearly. |
| M9 | Two stages are equal in L_DM and L_CM; stage 2 starts with the same X capacitor and half of the Y capacitance (1.1 nF), the first stage keeping the other half (same total leakage); the per-stage winding resistance is the first stage's. | GUESS (placeholders) | Unequal stages (a small CM stage plus a big DM stage) can be cheaper; edit the fields. |
| M8 | Not modelled: radiated emissions, quasi-peak versus average weighting of the line modulation, spread spectrum, harmonics above 30 MHz, the line current harmonics (EN 61000-3-2) and the filter's own damping of the current loop. | stated limitation | — |

## 5. Result for the default design (90-265 V, 400 V bus, 600 W, 65 kHz, ripple 30 %)
Without a filter the worst total is 91.5 dBµV at 520 kHz (+45 dB). The suggestion is L_DM 330 µH, L_CM 39 mH
(worst total 47.1 dBµV at 195 kHz, −6.7 dB; DM 41 and CM 41 dBµV). The CM choke is large because the leakage limit holds the
Y capacitors to about 2.2 nF and the switch node swings 400 V: two stages or a lower C_par are the practical routes (the tab says so).

## Open
- Unequal-stage suggestion (DM and CM split optimised). (The schematic draws both stages since 2026-10-31.)
- Filter-to-current-loop interaction: DONE 2026-11-01 as pfc_control D12 (problem on tab 7). (The sense-resistor loss has been in the tab 6 budget since b919a0f.)
- Tab 9: report + LTspice (the filter and the noise sources are the natural LTspice EMI deck).
