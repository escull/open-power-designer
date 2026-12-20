# Conducted emissions and the DC input filter for the forward family (tab 8, slice 3)

Code: `opd-core::fwd_emi` (noise sources), `opd-app::fwd_emi_tab` (tab). Built 2026-10-26 (slice 3, step 8). The
filter, the LISNs, the standards (CISPR 32 class A / B, CISPR 25 class 1-5), the transfers, the suggestion, the
checks and the screen are the buck family's (`design/ni_emi.md`, its E1-E11 apply; `ni_emi`), unchanged. The screen
was moved into a shared panel (`ni_emi_tab::emi_panel`) for this; the buck family's tab looks and works as before.
This note covers the forward's noise sources.

## 1. Sources

Harmonic k (k·f_sw up to the standard's top frequency): RMS = √2·|c_k| × min(1, 1/(π·f·t_edge)), c_k the exact Fourier
coefficient of the piecewise-linear trace, t_edge the mean of tab 4's rise and fall times (as the buck family's).

- **DM**: the current the stage draws from its input, tab 5's input trace (`fwd_capacitors::traces`; K1):

      lo/n + m0 → hi/n + m1 over t_on;   −i_r → 0 over t_reset (single / two-switch);   0 for the rest

  (lo, hi: the output inductor current at the ends of t_on; m0, m1 = 0, I_m or −I_m/2, +I_m/2 for the active clamp;
  i_r the reset current returned to the source.)

- **CM**: the main switch's drain voltage into C_par (to chassis):

| Stage | t_on | while the core resets | after the reset |
|---|---|---|---|
| single-switch | 0 | Vin + (Vin + Vf)·N1/N3 (over t_reset) | Vin |
| two-switch (low-side drain) | 0 | Vin + Vf (over t_reset) | Vin/2 |
| active clamp | 0 | Vin + V_c = Vin/(1 − D) (the whole off-time) | — |

Checks: the drain averages Vin in the single-switch and active-clamp stages (the primary winding holds no DC
volt-seconds, with the reset diode drop); the active clamp's drain harmonics are √2·Vin/(1 − D)·|sin(πkD)|/(πk).

## 2. Assumptions (numbered; the tab refers to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| H1 | DM from tab 5's input trace: the primary current and the reset current returned; the source supplies only the average (K1). | CONSISTENT | — |
| H2 | Drain levels as in §1 after the transitions have settled: no leakage-inductance spike at turn-off (F5, K6), no ringing of Lm with the drain capacitance after the reset (the single-switch drain is taken to settle at Vin, the two-switch winding ends half-way). | CONSISTENT (stated) | The turn-off spike and the post-reset ringing add lines at their ring frequencies (typically several MHz): real spectra there are higher. |
| H3 | Common mode only from the low-side switch's drain: in the two-switch stage the high-side switch's tab (its drain) sits at Vin, and its source, which swings, is taken to have no capacitance to chassis. | GUESS | With equal capacitances at both winding ends the two-switch stage's swings cancel (their sum stays at Vin): less common mode than shown. |
| H4 | The transformer's primary-to-secondary capacitance is not modelled. With the output earthed it is often the largest common-mode path of an isolated converter. | stated limitation | Add an estimate of it to C_par (the drain's swing drives it); a shield winding or a Y capacitor across the barrier returns it. |
| H5 | Spectra at Vin min and max, full load, on the fed-back stage (tab 6). | stated choice (as the buck family's) | — |
| H6 | The buck family's E1-E11: ideal filter parts, two LISNs, DM + CM in the worse phase, every harmonic a steady line (the average limit decides), CISPR 25 limits from memory (GUESS), starting filter values (GUESS). | as E1-E11 | See `design/ni_emi.md`. |

## 3. Hand check (36-75 V → 12 V / 4 A, 200 kHz, starting banks, CISPR 32 class B, no filter, Vin 75 V)

Two-switch, fundamental 200 kHz: DM 0.897 A RMS splits between the 9.4 µF input bank (0.085 Ω) and the LISN loop
(two lines of 50 Ω ∥ j62.8 Ω = 39.1 Ω each, 78 Ω): 0.97 mA into the LISN, 38 mV on one line. CM: 13.2 V (drain) through
5 pF (159 kΩ) adds about 1.6 mV. Total about 40 mV = 92.0 dBµV (model 91.9 dBµV, 38 dB over the 53.6 dBµV average
limit at 200 kHz).

Suggested filters (1 µF line-side capacitor, 6 dB margin):

| Stage | Standard | L_DM | L_CM | C_Y | Damping | Worst total (Vin min / max) |
|---|---|---|---|---|---|---|
| single-switch | CISPR 32 B | 330 µH | 2.7 mH | 2 × 4.7 nF | 5.4 Ω + 18.8 µF | −6.7 / −9.7 dB |
| two-switch | CISPR 32 B | 330 µH | 1.2 mH | 2 × 4.7 nF | 5.4 Ω + 18.8 µF | −6.1 / −9.1 dB |
| active clamp | CISPR 32 B | 180 µH | 3.3 mH | 2 × 4.7 nF | 4.0 Ω + 18.8 µF | −6.2 / −6.6 dB |
| single-switch | CISPR 25 class 3 | 39 µH | 180 µH | 2 × 4.7 nF | 3.0 Ω + 9.4 µF | −6.6 / −7.0 dB |
| two-switch | CISPR 25 class 3 | 47 µH | 100 µH | 2 × 4.7 nF | 3.2 Ω + 9.4 µF | −6.4 / −7.7 dB |
| active clamp | CISPR 25 class 3 | 27 µH | 150 µH | 2 × 4.7 nF | 2.5 Ω + 9.4 µF | −6.1 / −6.5 dB |

The DM inductance is large because the line-side capacitor is the 1 µF guess (E8): it scales with 1/C_line, so a few
µF of ceramics brings it down several times. The common mode needs less choke in the two-switch stage (its drain
swings to Vin + Vf only, not about 2·Vin).

With the core library (tab 3's ETD29 design, losses fed back, CISPR 32 B): 390 / 330 / 220 µH and 2.2 / 1.2 / 3.3 mH,
all three clean.

## 4. Checks in code

- `fwd_emi::tests::drain_by_hand`: drain mean = Vin (single-switch, active clamp); active clamp harmonics by hand;
  the two-switch levels.
- `dm_holds_the_input_ripple`: Parseval, the DM harmonics hold the input bank's RMS² (2000 harmonics, ideal edges).
- `suggestion_meets_the_margin`: every stage, CISPR 32 B and CISPR 25 class 3: the suggestion meets the margin and
  passes the checks at both corners; no filter is flagged.
- `opd-app fwd_emi_tab::tests::forward_tab_8`: with the losses fed back, done under both standards; no filter flagged;
  the filter survives save and open. `render::tab_8_draws`. `fwd_losses_tab::tests::forward_tab_6_with_magnetics`:
  tab 8 clean with the core library.
