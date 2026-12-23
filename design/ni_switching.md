# Switching step for the buck / boost family (tab 4)

Code: `opd-core::ni_switching` (model), `opd-app::ni_switching_tab` (tab). Built 2026-10-25 (slice 2, part 4).
Maintainer's scope choice: main FET + rectifier (diode or synchronous FET). Gate-drive and snubber extras later.

## What it covers

| Part | Where it sits | Current | Off-state voltage |
|---|---|---|---|
| Main FET | high side (buck, sync buck, inverting), low side (boost) | inductor current in t_on | `Point::v_switch` |
| Rectifier | diode, or a FET (sync buck: always the low-side FET) | inductor current in t_off | `Point::v_rectifier` |

## Main FET losses (CONSISTENT with standard hard-switching models; the gate times are the flyback's gate-charge model)

- Conduction: I_sw,rms² · R_DS(on) · hot factor.
- Turn-on: ½ · V_on · I_on · t_rise · f, with I_on the inductor valley (0 in DCM).
- Turn-off: ½ · V_sw · I_peak · t_fall · f.
- C_oss: ½ · C · V_on² · f, C = the main FET's C_oss + the synchronous FET's C_oss when one is fitted (it is
  charged through the main FET), so the rectifier's own `Loss::coss` is 0 here (no second count; flyback and forward count it in the rectifier, 2026-10-31). A diode's junction capacitance is left out.
- V_on: CCM, the off-state voltage; DCM, the node starts at the off-state voltage when the current reaches zero and
  rings towards the voltage it settles at (Vin − Vout for the buck, Vin for the boost and inverting): V_on =
  V_settled + (V_off − V_settled)·exp(−t_zero/τ), τ = 2·Q·√(L·C) with Q = 5 (GUESS, `RING_Q`), t_zero the idle time
  of tab 2. Continuous at the CCM/DCM boundary. Changed 2026-11-13; before, V_on jumped from V_off to V_settled
  there (a 31 mW step at 25 % load for a 9-15 V / 24 V / 1.5 A boost, 85 mW for an 18-36 V / -12 V inverting stage).
- Soft turn-on (synchronous rectifier only): the inductor current is negative at turn-on and swings the node in the
  dead time before the main FET turns on. Residue V_res = max(√(V² − L·I²/C), V − |I|·t_dead/C) (the energy and the
  time limit; the current is taken constant over the dead time); C_oss loss ½·C·V_res²·f, none when V_res = 0.
  Changed 2026-11-12: before, the criterion was the energy alone and the loss dropped to zero in one step (a 0.43 W
  cliff at 17 % load for 36-60 V, 12 V / 4 A, 30 ns dead time, which really leaves the node mostly unswung).
- Diode recovery (CCM, Qrr > 0): Qrr·V·f/2 in the diode (same GUESS as the flyback outputs) and the same again
  in the main FET's turn-on. GUESS split.
- Gate drive: Qg · V_GS · f, in the driver (not the FET).

## Rectifier

Reuses `rectifier::diode_loss_at` and `sync_loss_at` (split out of the flyback output-rectifier functions; the
flyback results are unchanged, tests green). The current while it conducts runs from the inductor peak to its
valley (0 in DCM). Body-diode loss in the dead times uses |current|, so the negative end of a light-load sync buck
(the other FET's body diode) counts too. A synchronous FET in a buck / boost / inverting stage is taken to run
with diode emulation (stays in DCM at light load). GUESS, as most controllers do.

Suggestion: synchronous FET when the stage total (switch + drive + rectifier, so the extra C_oss is included)
saves at least `SR_MIN_SAVING` of the output power and `SR_MIN_WATTS`, at Vin min or max (the larger saving),
full load. Thresholds shared with the flyback (GUESS).

## Checks (Vin min and max, full load)

Drive cannot switch; peak gate current over the driver limit; switch V_DS over the derated rating; rectifier
reverse voltage (diode V_RRM or the FET's V_DS) over its derated rating; synchronous FET drive not above its
Miller plateau.

## Assumptions (numbered, for the methods manual)

| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| S1 | Ideal stage waveforms of tab 2 (straight ramps, constant inductance, tab 1 Vf for the rectifier drop). | CONSISTENT | Tab 6 feeds the losses back; a swinging inductor changes the ramps. |
| S2 | Switching times from the gate-charge model: t_rise = (Qgs − Qg(th))·Rg/(V_GS − (V_miller + V_th)/2) + Qgd·Rg/(V_GS − V_miller); t_fall = Qgd·Rg/V_miller + (Qgs − Qg(th))·Rg/((V_miller + V_th)/2). Linear V-I overlap: ½·V·I·t·f. | CONSISTENT (standard first-order model) | Real overlap depends on the source inductance and driver; usually within a factor of 2. |
| S3 | C_oss is one effective (energy-equivalent) value; the energy ½·C·V² is lost at each hard turn-on, including the synchronous FET's C_oss charged through the main FET. | CONSISTENT | Datasheet C_o(er) is the right value to enter. |
| S4 | DCM turn-on from the envelope of the ring: V_settled + (V_off − V_settled)·exp(−t_zero/τ), τ = 2·Q·√(L·C), Q = 5; the phase of the ring (valley timing) is not modelled. | GUESS (Q) | Real turn-on can land anywhere on the ring: loss between 0 and the value with the ring peak. |
| S5 | Soft turn-on when the inductor current at turn-on is negative and ½·L·I² ≥ ½·(C_oss,main + C_oss,sync)·V²; then turn-on and C_oss losses are 0. | CONSISTENT (energy and time limits, constant-current swing; the swing time is the dead time before the main FET turns on) | Residue V_res replaces the old on/off switch (see above). The resonant swing is not integrated; the larger of the two limits is used. |
| S6 | Diode recovery: Qrr·V·f in total, half in the diode, half in the main FET's turn-on; only in CCM with current still flowing. Qrr constant (no di/dt or temperature dependence). | GUESS | Fast diodes at high di/dt lose more; Schottky (Qrr = 0) has none but has junction capacitance (not modelled). |
| S7 | Synchronous FET: body diode conducts for the two dead times (V_SD·abs(I)), channel I²·R_DS(on)·hot factor in between; its body-diode recovery is not modelled (no Qrr in the FET data). | CONSISTENT / stated limitation | Recovery adds loss in the main FET at each hard turn-on in CCM. |
| S8 | A synchronous FET in a buck, boost or inverting buck-boost uses diode emulation (DCM at light load); the synchronous buck is forced continuous. | GUESS (most controllers) | A forced-PWM controller keeps CCM: negative current, different light-load losses. |
| S9 | R_DS(on) at temperature = datasheet 25 °C value × a fixed hot factor (default 1.5 main, 1.5 synchronous). | GUESS | Tab 6 will tie it to the junction temperature. |
| S10 | Rating checks at Vin min and max, full load, on the ideal off-state voltages; switch-node ringing is covered only by the derating (default 80 %). | stated limitation | Measure the ring; add a snubber if it exceeds the derating margin. |
| S11 | Suggestion thresholds for the synchronous FET: saves ≥ 1 % of the output power and ≥ 0.2 W, at Vin min or max. | GUESS (shared with the flyback) | Only the suggestion changes; the user chooses. |
| S12 | Starting parts are made-up (100 V, 8 mΩ example FET; Schottky at the tab 1 Vf; V_GS 10 V, R_g 5 Ω, driver 2 A, dead times 30 ns). | GUESS (placeholders) | Replace with datasheet values. |

## Not modelled (shown on the tab)

Synchronous FET body-diode recovery (no Qrr in the FET data), diode junction capacitance, switch-node ringing and
snubbers, bootstrap supply, minimum on/off times. Tab 2 keeps the tab 1 Vf; feeding the real rectifier drop and
these losses back into the stage is tab 6's job.

## Hand check (buck 18–36 V → 12 V / 4 A, 300 kHz, example parts, Vin 36 V full load)

D = 12.5/36.5 = 0.342, I_sw,rms ≈ 2.36 A → conduction 2.36² · 8 mΩ · 1.5 = 66 mW (tab: 65.99 mW). Diode
0.5 V · 4 A · (1 − D) ≈ 1.31 W (tab: 1.315 W). Unit tests check every term by hand (`ni_switching::tests`).
