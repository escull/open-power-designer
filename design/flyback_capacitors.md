# Design note: capacitors (tab 5 "Capacitors")

Status: built 2026-10-22, maintainer to review. Code: `opd-core/src/capacitors.rs`,
`opd-app/src/caps_tab.rs`; the ESR losses go into the tab 6 budget.

## 1. Modelling choices
| Item | Open Power Designer |
|---|---|
| Current sharing | over the harmonics of the real capacitor current (exact Fourier coefficients of the piecewise-linear waveform, 200 harmonics; the rest of the RMS shared like the 200th), handed over from the power stage |
| Losses, ripple | I²·ESR per part (line ripple with the 2·f_line ESR), output ripple from the bank impedance |
| Banks | any number of part types × count, at the input and at every output |
| Bulk C | same, from the lowest line voltage (V_pk = √2·V_ac − bridge) down to the converter's Vin min, at the real input power (output + losses); plus a hold-up time |
| Bulk RMS | exact for an ideal bridge with a constant-power load: C·dv/dt of the half-sine while charging, P/v while discharging (closed-form integrals; a brute-force simulation agrees to 0.2 %) |

Worked example (100 W, 85 V, 20 %, 47 Hz): C = 416.3 µF, RMS 2.31 A.

## 2. Ripple
The bank voltage is Σ 2·Re(σ_n·c_n·Z_n·e^(jω_n t)) **without the ESL**: our waveforms have ideal current
steps, which the ESL would turn into edge spikes set by the switching speed and the layout (as a
bandwidth-limited ripple measurement leaves them out). σ_n = Lanczos factors so the ESR steps do not
ring. Check: ripple ≈ ESR·I_pk + Iout·t_on/C for a single part (unit test, within 10 %).
Limit: a fraction of Vout (default 1 %), checked at Vin min / max, full load.

## 3. Defaults (GUESS, typical values; replace with datasheet values)
Input: 220 µF 400 V electrolytic, ESR 0.15 Ω (fsw) / 0.6 Ω (100 Hz), ESL 20 nH. Output: 2 × 470 µF
polymer 8 mΩ / 5 nH + 10 µF ceramic 3 mΩ / 2 nH. AC input on: 85 V RMS, 47 Hz, 2 V bridge.
(2026-10-23, review pass: chosen so the default example passes every check. The first defaults, 100 µF
0.3 / 1.2 Ω and 1 × 1000 µF 30 mΩ electrolytic, failed: bulk 100 µF < 165 µF needed, 12 V ripple 228 mV and
5 V ripple 114 mV p-p at 85 V against 120 / 51 mV.)

## 4. Not modelled yet
ESR against frequency and temperature (one value at fsw, one at 2·f_line), capacitance against DC bias
(ceramics) and temperature, ESL spikes, the line impedance and inrush, the input bridge losses, an EMI
filter (tab 8), load steps (control, tab 7).
