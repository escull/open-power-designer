# Conducted emissions and the DC input filter for the buck / boost family (tab 8)

Code: `opd-core::ni_emi` (sources, standards, suggestion, checks), shared transfer functions in `opd-core::emi` (now
with the LISN inductance as a parameter: `z_lisn_l`, `dm_transfer_l`, `cm_transfer_l`, `z_filter_out_l`; the flyback
calls them with 50 µH, unchanged), `opd-app::ni_emi_tab` (tab). Built 2026-10-25 (slice 2, part 4). Maintainer's choice:
CISPR 32 and CISPR 25, selectable.

## 1. Circuit

DC source → two LISNs (one per line) → line-side capacitor C_line (+ESR) → CM choke L_CM + DM inductance L_DM
(+DCR) → Y capacitors C_Y (each line to chassis) → the converter's input bank (tab 5) with an optional damping
branch R_d + C_d → converter. Common-mode source: the switch node through C_par to chassis.

## 2. Sources

- DM: the harmonics of the current the stage draws from its input: the switch current (buck, sync buck, inverting:
  pulses) or the inductor current (boost: a triangle), the same trace as tab 5 (`ni_capacitors::traces`).
- CM: the switch node voltage over one period: buck Vin (t_on) / −Vf (t_off) / Vout (DCM idle); sync buck 0 instead
  of −Vf; boost 0 / Vout + Vf / Vin; inverting Vin / −(Vout + Vf) / 0.
- Harmonic k (k·f_sw up to the standard's top frequency): RMS = √2·|c_k|, c_k the exact Fourier coefficient of the
  piecewise-linear trace, times the edge envelope min(1, 1/(π·f·t_edge)), t_edge = mean of the tab 4 rise and fall
  times. Check (unit test): buck switch node harmonics = √2·(Vin + Vf)·|sin(πkD)|/(πk).

## 3. Transfers (as the flyback, `design/flyback_emi.md`)

LISN per line Z_LISN = 50 Ω ∥ jωL_LISN (L_LISN = 50 µH CISPR 16 / CISPR 32, 5 µH CISPR 25).
DM: the input current splits between the input bank (‖ damping) and the path L_DM → (C_line ∥ 2·Z_LISN); one line
reads I_LISN·Z_LISN. CM: V_sw drives C_par; the current returns through 2·C_Y or through L_CM and Z_LISN/2; one line
reads half of the LISN share. Total per line = |DM| + |CM| (worse phase), in dBµV.

## 4. Limits

- CISPR 32 class A / B (AC mains port table, used for a DC-DC inside such equipment): 150 kHz-30 MHz, quasi-peak and
  average (class B falls with log f from 150 to 500 kHz).
- CISPR 25 class 1-5, voltage method, the broadcast bands below 108 MHz (class 5 quasi-peak / average in dBµV; each
  lower class adds the step):

| Band | MHz | QP class 5 | AV class 5 | Step per class |
|---|---|---|---|---|
| LW | 0.15-0.30 | 57 | 50 | 10 |
| MW | 0.53-1.8 | 41 | 34 | 8 |
| SW | 5.9-6.2 | 40 | 33 | 6 |
| CB | 26-28 | 31 | 24 | 6 |
| VHF | 30-54 | 31 | 24 | 6 |
| VHF | 68-87 | 25 | 18 | 6 |
| FM | 76-108 | 25 | 18 | 6 |

  Outside the bands no limit applies. Overlapping bands take the stricter.

## 5. Suggestion

1. The smallest L_DM and L_CM on a ladder (0, then E12 from 100 nH to 8.2 mH) that put every harmonic's total the
   margin (default 6 dB) below the average limit at Vin min and max, full load: at the worst harmonic, step L_DM
   when DM is the larger part, else (common mode) first add Y capacitors (4.7 nF each) if there are none, then step
   L_CM.
2. Damping when the filter's output impedance comes within 6 dB of R_in = Vin_min² / P_in (P_in from the tab 6
   budget): C_d = n·C (C = the input bank), n the smallest of 1, 2, 4, 8, 16, 32 that clears it, R_d at Erickson's optimum
   R0·√((2 + n)(4 + 3n)/(2n²(4 + n))), R0 = √((L_DM + 2·L_LISN)/C) (Fundamentals of Power Electronics, §10.4.2; the two LISN inductors are in series with the bank in the interaction check, E12).

Found while building: with no Y capacitors, a CM choke alone resonates with the few pF of switch-node capacitance
(only the LISN's 25 Ω damps it in the ideal model) and raises the peak (89 against 71 dBµV with 1 mH at 2.1 MHz):
hence the Y capacitors first.

## 6. Checks

At Vin min and max, full load: any harmonic's total above the average limit; the filter's output impedance within
6 dB of R_in over 10 Hz-1 MHz (Middlebrook).

## 7. Assumptions (numbered; the tab refers to them)

| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| E1 | Ideal stage waveforms: steps softened only by the edge envelope; no switch-node ringing, no diode recovery spikes. | CONSISTENT (stated) | Real spectra above a few MHz are usually higher. |
| E2 | CISPR 25 band limits as in §4, written from memory of CISPR 25 (2016). | GUESS | Check against the standard; wrong numbers move the suggested filter. |
| E3 | Every harmonic is a steady line: its average equals its peak, so the average limit decides. | CONSISTENT | Spread-spectrum or burst modes need the quasi-peak / peak detectors. |
| E4 | Switch node as in §2 (the DCM idle level after ringing has settled). | CONSISTENT | DCM ringing adds lines near the ring frequency. |
| E5 | Two LISNs, DM and CM added in the worse phase. | CONSISTENT (conservative) | Real totals can be lower. |
| E6 | Ideal filter parts: inductors and capacitors without self-resonance, a lossless CM choke, ESR constant. | GUESS | Above the parts' self-resonance the attenuation stops growing; real chokes are lossy at MHz (helps damping). |
| E7 | The converter input resistance V²/P is negative and flat up to the loop crossover; the Middlebrook check uses its magnitude at Vin min, full load (lowest). | CONSISTENT (standard) | — |
| E8 | Starting filter: CISPR 32 class B, 6 dB margin, 1 µF / 10 mΩ line-side capacitor, 20 mΩ DM inductor resistance, 5 pF switch node to chassis, no Y capacitors. | GUESS (placeholders) | The DM inductance needed scales with 1/C_line: a larger line-side capacitor gives a smaller inductor. |
| E9 | Y capacitors 4.7 nF each when common mode needs them. | GUESS (common value) | DC systems often have no chassis connection: then C_par and the Y capacitors are 0 and common mode drops out. |
| E10 | Not modelled: radiated emissions, the source's own impedance (the LISN replaces it), harmonics above the standard's top frequency, the CISPR 25 current-probe method. | stated limitation | — |
| E11 | Filter "None" (added 2026-10-25, maintainer's buck run E3: some designs need no filter): every filter part is taken as 0 (line capacitor, inductors, Y capacitors, damping) while the values stay stored; the switch node's capacitance stays (a parasitic). The spectrum, the Middlebrook check (LISN + input bank), the BOM, the report and the LTspice files use the input bank alone; the suggestion is still computed for a fitted filter and shown. | stated choice | The LISN's 50 µH (5 µH) and the input bank then form the only input resonance: the Middlebrook check still applies to it. |
| E12 | Damping optimum (changed 2026-11-04): R0 uses the DM inductor plus the two LISN inductors (50 µH each for CISPR 32, 5 µH for CISPR 25), because the Middlebrook check (`interaction`) sees them in series with the input bank; with the DM inductor alone (the earlier rule) the low-voltage SEPIC start design got R_d 0.48 Ω and a peak of 3.4 Ω against R_in 1.8 Ω. The ladder now goes to n = 32 (a bulk capacitor of 32 x the bank, e.g. an electrolytic whose ESR is the damping resistor). Test `low_input_resistance_is_damped`. A damping capacitor this large is a real part: look at its size and ripple rating. |

## 8. Hand check (buck 18–36 V → 12 V / 4 A, 300 kHz, CISPR 32 class B, Vin 36 V full load)

Without a filter the fundamental (input current ≈ 1.9 A RMS) splits between the 9.4 µF input bank (≈ 56 mΩ at 300
kHz) and the 100 Ω LISN loop: ≈ 1 mA into the LISN, ≈ 50 mV ≈ 94 dBµV against a 50 dBµV average limit. Getting
about 50 dB more with the 1 µF line-side capacitor needs (2πf)²·L·C ≈ 316, L ≈ 90 µH; the suggestion is 150 µH (with
the 6 dB margin and the worst corner). Suggested filter: L_DM 150 µH, L_CM 1.2 mH, C_Y 2 × 4.7 nF, damping 1.7 Ω +
75 µF (n = 8); worst total 44.2 dBµV at 300 kHz (−6.0 dB), Z_out peak 6.7 dB below R_in = 6.46 Ω.

## The interaction check in LTspice (2026-11-05)
Seven closed-loop stages at Vin min with the suggested filter and a load step: what the check passes settled, and the one that rang (boost, 12 V) is flagged. Table and limits in `design/hardening.md`. The LLC has its own check (`design/llc_emi.md`): its loop crosses over below the filter's resonance.
