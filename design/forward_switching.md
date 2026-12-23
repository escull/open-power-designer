# Switching step for the forward family (tab 4, slice 3)

Code: `opd-core::fwd_switching` (model), `opd-app::fwd_switching_tab` (tab). Built 2026-10-25 (slice 3, step 4).
Maintainer's choice 2026-10-25: rectifiers diode or synchronous. Power stage: `design/forward_stage.md` (F1-F10); the
loss models are the buck family's (`design/ni_switching.md`, S1-S12) and the output rectifiers'
(`design/flyback_rectifiers.md`), reused unchanged.

## 1. What it covers

| Part | Single-switch | Two-switch | Active clamp | Current | Off-state / reverse voltage |
|---|---|---|---|---|---|
| Main FET | one, low side | two, high and low side (same part) | one, low side | primary current in t_on | `Point::v_switch` |
| Reset part | reset diode with N3 | two reset diodes | clamp FET + capacitor | `Point::reset` | `Point::v_reset` |
| Rectifier | diode or FET | same | same | secondary current in t_on | `Point::v_rectifier` |
| Freewheeling rectifier | diode or FET | same | same | output inductor current in t_off | `Point::v_freewheel` |

The stage is tab 2's as built (ratios and Lm of tab 3) at the output inductance tab 3's choice runs at
(`ni_l_eff`: as built for a ferrite core, the chord at Vin min for a part or a powder core).

## 2. Main FET (each one)

With (lo, hi) the secondary current at the ends of t_on (0 to the peak in DCM), (m0, m1) the magnetising current
at its ends ((0, I_m); active clamp (−I_m/2, +I_m/2)), k the number of main FETs (2 for the two-switch stage):

    I_on  = lo/n + m0                 I_off = hi/n + m1
    V_on  = Vin  (two-switch: Vin/2 each)                     (W3)
    V_off = Vin + V_reset (single), Vin + Vf (two-switch, each), Vin + V_c = Vin/(1 − D) (active clamp)
    P_cond = I_sw,rms² · R_DS(on) · hot factor
    P_on   = ½ · V_on · max(I_on, 0) · t_rise · f
    P_off  = ½ · V_off · I_off · t_fall · f
    P_Coss = ½ · C_oss · V_on² · f
    P_rr   = (freewheeling diode recovery, below) / k
    P_FET  = P_cond + P_on + P_off + P_Coss + P_rr;   gate drive k · Qg · V_GS · f (in the driver)

t_rise and t_fall from the gate-charge model (S2 of the buck family).

## 3. Reset part

- Reset diode(s): P = k · (V_F · I_avg + r_d · I_rms²) with the reset current I_m/k_r → 0 (single-switch, k_r = N3/N1)
  or I_m → 0 (two-switch, each diode). The current reaches zero before the switch turns on: no recovery (W9).
- Clamp FET: it carries the magnetising swing +I_m/2 → −I_m/2 over the off-time.

      P_cond = I_rms² · R_DS(on) · hot factor,  I_rms² = (I_m/2)²/3 · (1 − D)
      P_body = V_SD · I_m/2 · t_dead · f          (its body diode conducts before it turns on: no turn-on loss)
      P_off  = ½ · (Vin + V_c) · I_m/2 · t_fall · f   (W10; t_fall with the main FET's gate resistance)
      drive  = Qg · V_GS · f

## 4. Output rectifiers

Each one is a diode or a synchronous FET, chosen on its own.

- Rectifier: the secondary current rises from lo to hi over t_on.
  - Diode: V_F·I_avg + r_d·I_rms², plus recovery ½·Qrr·V_R·f when it turns off with current (hi > 0, CCM and DCM),
    in the diode only (W7).
  - FET: `rectifier::sync_loss_at` over t_on with the ramp's ends swapped (the dead time before it turns on takes
    the low end).
- Freewheeling rectifier: the output inductor current falls from hi to lo (0 in DCM) over the buck's off-time, as
  the buck's diode. A diode in CCM recovers when the switch turns on: ½·Qrr·V·f in the diode, as much again in the
  main FET(s) (W7).

Suggestion per position: FET when the stage total (everything on tab 4, so the main FETs' share of the recovery is
included) saves at least `SR_MIN_SAVING` (1 %) of the output power and `SR_MIN_WATTS` (0.2 W) at Vin min or max,
full load. Thresholds shared with the flyback and the buck family (GUESS).

## 5. Checks (Vin min and max, full load; each rating at its worst corner)

- Main FET drive cannot switch; peak gate current above the driver limit.
- Main FET V_DS above the derated rating.
- Reset diode V_RRM or clamp FET V_DS above its derated rating; the clamp FET's drive cannot switch it.
- Rectifier and freewheeling rectifier reverse voltage (diode V_RRM or FET V_DS) above their derated ratings;
  synchronous FET drive not above its Miller plateau.

The active clamp's switch voltage in CCM is Vin/(1 − D) = Vin²/(Vin − n·(Vout + Vf)). It is lowest at
Vin = 2·n·(Vout + Vf) and rises towards both ends, so the corners are its worst cases. With the test design:
102.9 V at 36 V and 109.0 V at 75 V (test `checks`).

## 6. Assumptions (numbered; the tab refers to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| W1 | Ideal stage waveforms of tab 2 as built (straight ramps; the tab 1 Vf for every diode in the stage). | CONSISTENT | Tab 6 feeds the losses back. |
| W2 | Switching times from the gate-charge model, linear V-I overlap (S2 of the buck family). | CONSISTENT (first-order) | Within about a factor of 2. |
| W3 | At turn-on the drain has settled at Vin after the reset (two-switch: the two FETs share Vin, Vin/2 each); the Lm–C_oss ring after the reset is ignored. | GUESS | The turn-on can land anywhere on the ring, from Vin − V_reset to Vin + V_reset (single-switch); valley turn-on would cut the loss. |
| W4 | C_oss is one energy-equivalent value; ½·C·V_on² is lost at each turn-on. A synchronous rectifier's own C_oss is counted in that rectifier: ½·C_oss·V_block²·f (V_block = the rectifier's or freewheeling rectifier's off-state voltage of tab 2), as device loss (2026-10-31; before, left out). Diodes' junction capacitances are left out. | CONSISTENT | The rectifier's capacitance is charged from the transformer and the output inductor; where the energy is dissipated is not resolved (all put in the rectifier, safe side for its temperature). |
| W5 | No leakage inductance: the turn-off goes to the clamped off-state voltage of tab 2; the spike above it is covered only by the derating (default 80 %). | stated limitation (F5) | Measure the spike; a snubber or a lower-leakage build. |
| W6 | Active clamp: the main FET turns on hard at Vin with I_on = lo/n − I_m/2 (a negative I_on: no overlap loss); its C_oss loss is still counted (ZVS not credited, F6). | CONSISTENT (safe side) | With enough magnetising current the turn-on is soft: less loss. |
| W7 | Diode recovery: the freewheeling diode (CCM) Qrr·V·f in total, half in the diode, half in the main FET(s). The rectifier diode recovers as the switch turns off, with current flowing: ½·Qrr·V_R·f in the diode only. Qrr constant. | GUESS (as S6) | Fast diodes at high di/dt lose more. |
| W8 | Synchronous FETs: driven by a controller with diode emulation (they stop at zero current, DCM at light load); body diode in the two dead times; no body-diode recovery; the controller's own consumption counted. Self-driven gates from the transformer are not modelled. | GUESS / stated limitation | A self-driven rectifier conducts by its body diode while the transformer resets. |
| W9 | Reset diodes: the reset current ends before the switch turns on (tab 2 checks it), so no recovery. | CONSISTENT | If the reset does not finish, tab 2 already reports it. |
| W10 | Clamp FET: turns on with its body diode conducting (no turn-on loss), off at I_m/2 with a linear overlap (an upper bound: the main FET's C_oss takes the current); driven through the main FET's gate resistance. | GUESS | Small either way: I_m/2 is a few % of the load current. |
| W11 | R_DS(on) at temperature = 25 °C value × a fixed hot factor. Ratings at Vin min and max, full load. | GUESS (as S9) / stated | Tab 6 will tie R_DS(on) to the junction temperature. |
| W12 | Starting parts are made-up: a 250 V, 30 mΩ main FET, a 150 V, 150 mΩ clamp FET, a 200 V ultrafast reset diode (Qrr 15 nC), Schottky output diodes at the tab 1 Vf (100 V), 150 V SR FETs; V_GS 10 V, R_g 5 Ω, driver 2 A, dead times 50 ns. | GUESS (placeholders) | Replace with datasheet values. |

Not modelled (said on the tab): the synchronous FETs' body-diode recovery, diode junction
capacitance, the leakage spike and snubbers, the high-side and clamp FETs' floating drive, minimum on/off times.

## 7. Hand check (single-switch, 36-75 V → 12 V / 4 A, 200 kHz, Vf 0.5 V, D_max 45 %, k_m 10 %, example parts, Vin 48 V full load)

    n = 1.296, D = 0.3375, I_sw,rms = 1.892 A, I_on = 2.695 A, I_off = 3.786 A, V_off = 96.5 V
    t_rise = 9.05 ns, t_fall = 11.38 ns
    P_cond = 1.892² · 30 mΩ · 1.5 = 0.161 W
    P_on   = ½ · 48 · 2.695 · 9.05 ns · 200 kHz = 0.117 W
    P_off  = ½ · 96.5 · 3.786 · 11.38 ns · 200 kHz = 0.416 W
    P_Coss = ½ · 250 pF · 48² · 200 kHz = 0.058 W
    reset diode 0.5 V · 51.5 mA = 25.8 mW (= tab 2's hand check)
    rectifier diode 0.5 V · 4 A · 0.3375 = 0.675 W; freewheeling diode 0.5 V · 4 A · 0.6625 = 1.325 W
    total on tab 4: 2.84 W

Both synchronous FETs are suggested. They save 0.60 W at 36 V (rectifier, 1.25 % of 48 W) and 1.18 W at 75 V
(freewheel, 2.5 %).

## 8. Checks in code

- `fwd_switching::tests::single_switch_by_hand`: every term of §2-4 against the operating point; diode conduction
  = the stage's drop losses; the total adds up.
- `two_switch`: V_on = Vin/2, V_off = Vin + Vf each; both FETs and both reset diodes counted; the recovery shared.
- `active_clamp`: I_on = lo/n − I_m/2; V_off = Vin/(1 − D); the clamp FET's conduction, body diode, turn-off and
  drive by hand.
- `sync_rectifier`: no dead times: I_rms²·R; a dead time before turn-on takes the ramp's low end.
- `suggestion`: 12 V / 4 A suggests both FETs; at 0.3 A both stay diodes.
- `checks`: the made-up parts pass every variant; each rating is flagged at its worst corner; the drive checks.
- `opd-app fwd_switching_tab::tests::forward_tab_4`: every variant has no problems and is done; a 60 V FET is
  flagged at Vin 75 V; the build survives save and open. `render::tab_4_draws`: draws headless with diodes and
  with FETs.
