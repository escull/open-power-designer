# Flyback conducted emissions and input filter (tab 8, `opd-core::emi`)

Started 2026-10-23. The filter is sized from a conducted-noise estimate of the design itself, then checked for
filter / converter stability.

## 1. Noise sources (CONSISTENT)
At an operating point (stage as built, fed-back losses), every harmonic k·fsw up to 30 MHz, from the exact
Fourier coefficients of the piecewise-linear waveforms (`capacitors::harmonics`, RMS = √2·|c_k|):
- DM: the primary (FET) current.
- CM: the drain-source voltage.

The waveforms have ideal steps; each harmonic is multiplied by the edge envelope min(1, 1/(π·f·t_e)), t_e
= the mean of the tab 4 rise and fall times. That is the upper bound of a trapezoid's spectrum (no nulls).
Test: the drain voltage harmonics equal √2·V·|sin(πkD)|/(πk) for a pulse train.

## 2. Paths to the LISN (CONSISTENT: circuit analysis)
LISN per line: 50 Ω receiver ∥ 50 µH (the CISPR 16 network above 150 kHz).

Filter, from the line: LISN → X capacitor → CM choke + DM inductance → Y capacitors (line to earth) →
bridge (taken as conducting) → bulk bank (+ optional R-C damping) → converter.

- DM: the source current divides between the bulk bank Z_A and the branch L_DM + (C_X ∥ 2·Z_LISN); of the
  branch current, C_X ∥ 2·Z_LISN passes the LISN's share; one line reads I·Z_LISN.
- CM: the drain voltage drives C_par (drain to earth); the current returns through the two Y capacitors in
  parallel, or through the CM choke and the LISN's two lines in parallel (Z_LISN/2); one line reads half
  that current × Z_LISN, i.e. I_LISN·Z_LISN/2.
- Total per line = |DM| + |CM| (their phases differ between the lines and are not known: the worse case).
- Bulk ESR: the line-frequency value up to 120 Hz, the switching-frequency value from 10 kHz, log-linear in
  between.

## 3. Limits (CONSISTENT: published CISPR 32 / EN 55032 table, AC mains port)
| Class | 0.15-0.5 MHz QP / AV | 0.5-5 MHz QP / AV | 5-30 MHz QP / AV |
|---|---|---|---|
| B (residential) | 66→56 / 56→46 (falling with log f) | 56 / 46 | 60 / 50 |
| A (industrial) | 79 / 66 | 73 / 60 | 73 / 60 |

Every harmonic is a steady line, so its average reading equals its peak: the average limit decides.

## 4. Filter / converter interaction (Middlebrook)
Below its loop crossover a regulated converter draws constant power: input resistance −V²/P (smallest at
Vin min, full load). The filter's output impedance at the bulk node, (L_DM + C_X ∥ line) ∥ bulk bank,
must stay 6 dB below |V²/P| at every frequency (10 Hz-1 MHz checked), or the filter can oscillate.

## 5. Suggestions
The user chooses the X and Y capacitors, the parasitic capacitance and the margin (default 6 dB). Starting
from 1 µH, the suggestion steps L_DM and L_CM up the E12 ladder (to 100 mH), raising whichever of DM and
CM is the larger part of the worst harmonic, until every harmonic's total is the margin below the average
limit at Vin min and Vin max, full load. Then, only if the interaction check fails, an R-C damping branch
across the bulk: C_d = the bulk capacitance, R_d = 1.45·√(L/C) (Erickson's optimum for C_d = C).

## 6. Checks
Total above the average limit (worst harmonic, Vin min and max, full load); filter output impedance within
6 dB of V²/P; earth leakage through one Y capacitor at Vin max/√2 and 60 Hz above the user's limit
(default 0.25 mA, GUESS: it depends on the safety standard and the equipment class).

## 7. First result (2026-10-23, default example)
Unfiltered (X and Y caps only, no inductance): about 92-99 dBµV at 800 kHz, CM dominant. Suggested L_DM
390 µH, L_CM 27 mH (220 nF X, 2 × 2.2 nF Y, drain to earth 10 pF GUESS). Worst total 38.0 dBµV at 300 kHz
(−12.2 dB) at 85 V and 47.3 dBµV at 200 kHz (−6.3 dB) at 375 V. Filter |Z_out| peak 5 Ω at 490 Hz
against V²/P = 109 Ω: no damping needed. Earth leakage 0.22 mA.

The drain-to-earth capacitance decides the CM choke: 30 pF (an earthed heatsink) asked for 82 mH in the
unit test design; tie the heatsink to the primary return.

## 8. Not modelled yet
Leakage-inductance spike and ringing (they raise the spectrum above a few MHz), the transformer's
primary-secondary capacitance and a P-S Y capacitor, choke self-resonance and saturation, the bridge's
conduction angle, quasi-peak weighting of non-steady noise, radiated emissions, the filter parts' losses
and the bridge loss in the tab 6 budget.
