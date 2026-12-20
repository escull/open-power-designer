# PFC bus capacitor (slice 4, tab 5)

`opd-core::pfc_capacitors`, app `pfc_caps_tab.rs`. Textbook model.

## Assumptions (for the manual)
- C1 The bus carries a constant load current Iout = Pout/Vout. The boost diode delivers Iout plus a ripple at 2·f_line
  (amplitude Iout, RMS Iout/√2) and the switching-frequency part √(Id,rms² − 1.5·Iout²) (`pfc::Operation`).
- C2 Each current divides over the part types by complex admittance (ESR, ESL, C), at 2·f_line with the parts' low-frequency
  ESR and at f_sw with their ESR. Loss = I²·Re(Z) per type.
- C3 Ripple at 2·f_line (pp) = 2·Iout·|Z_bank|; for an ideal capacitor Iout/(2π·f_line·C). Switching ripple (pp) ≈
  2√2·I_hf·|Z_bank(f_sw)| (GUESS, sine shape).
- C4 Hold-up starts from the ripple valley Vout − ripple/2 and ends at the minimum bus voltage:
  t = η·C·(V_start² − V_min²)/(2·Pout), η = efficiency while held up (default 95 %).
- C5 Needs: C for the ripple limit = Iout/(2π·f_line·ripple_max); C for hold-up from the valley at the ripple limit.
- C6 Highest bus voltage = Vout + half the 2f ripple + half the switching ripple, held to derating (95 %) × rated voltage.
- Made-up part: 450 V, 220 µF electrolytic, ESR 0.7 Ω at 100 Hz, 0.35 Ω at 100 kHz, 1.2 A rms; the starting count is the
  smallest that meets C5. Not modelled: ageing, temperature/life, inrush, load step.

## Tests
Ideal capacitor (ripple and hold-up formulas), current sharing and loss, starting bank vs shortfall, voltage rating; app: tab
draws, round trip.

## Next
Tab 6 losses and thermal (FET/diode/bridge from tab 4, inductor from tab 3, bank loss here; feed the total into `Spec.p_loss`).
