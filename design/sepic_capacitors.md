# SEPIC: capacitors (slice 6, tab 5)

Code: `opd-core::sepic_capacitors` (model), `opd-app/src/sepic_caps_tab.rs` (tab). Built 2026-11-03. Same bank model as the non-isolated family's tab 5 (`capacitors::bank_currents` / `bank_voltage`: current shared over the
harmonics of the real waveform by each part's impedance, ripple from ESR and C without the ESL edge spikes; `ni_capacitors::{Bank, Need, need, standard_rating}`), with three banks.

## 1. Assumptions (for the manual)

- C1 Input bank: the AC part of the L1 current; the source supplies only its average (as the other families).
- C2 Output bank: the AC part of the diode current i1 + i2 (pulsed in the off-time, 0 in the on-time); the load draws a constant current.
- C3 Coupling capacitor C1: the current from the switch node to the diode node, −i2 while the switch conducts and i1 while it is off. Its average is zero in steady state (a test checks it, CCM and DCM, separate and
  coupled). Its DC voltage is V_in (plus half its ripple for the rating).
- C4 What a bank needs: capacitance from the charge swing of the AC current over the allowed ripple (zero ESR), ESR from the allowed ripple over the current swing (infinite C), at the worse of Vin min and max, full load. The ripple
  limits: input and C1 as a share of Vin min (defaults 2 % and the tab 2 C1 target, 10 %), output as a share of Vout (1 %). The starting C1 bank adds up to the tab 2 C1, so with that C1 the C1 "needs" capacitance is met exactly
  (tab 2's suggestion uses the same ripple rule).
- C5 The C1 bank must add up to the tab 2 C1 within 10 %: the stage model's currents and ripple assume that capacitance. Otherwise a problem is shown; "Scale the bank to tab 2's C1" rescales every part by one factor.
- C6 Ratings: input at Vin max, C1 at Vin max plus half its ripple, output at Vout, each within the derating (80 %) of the lowest-rated part; RMS current per part against its rating.
- C7 Not modelled: ceramic capacitance loss with DC bias and temperature (enter the effective value), ageing, load step, ESL edge spikes.

## 2. Tests

`opd-core`: the traces' AC RMS equal the stage's input, C1 and output RMS currents (separate, DCM, coupled; CCM and DCM points) and C1's average is zero; a pure-capacitance C1 ripples by the stage model's C1 ripple (within 3 %, the
sampling); a bank of pure capacitance at the "needed" value meets its limit; the checks. `opd-app`: the tab draws, the starting banks fit the stage C1 and the ratings, project round trip.
