# Switching step for the bridge family (tab 4, slice 5)

Code: `opd-core::bridge_switching` (model), `opd-app::bridge_switching_tab` (tab). Built 2026-11-01 (slice 5, step 4). Maintainer's choice
2026-11-01: the push-pull's leakage spike gets a clamp part with its loss; rectifiers diode or synchronous. Power stage:
`design/bridge_stage.md` (B1-B14), transformer `design/bridge_transformer.md` (T1-T9); the loss models are the forward tab 4's
(`design/forward_switching.md`, W1-W12) and the rectifiers' (`design/flyback_rectifiers.md`), adapted.

## 1. What it covers

| Part | Push-pull | Half bridge | Full bridge | Current | Off-state / reverse voltage |
|---|---|---|---|---|---|
| Main FETs (one part) | 2, low side | 2, high and low | 4 | primary current in its pulse | `Point::v_switch` (clamped) |
| Leakage clamp | one per FET (RC / RCD) | none (body diodes clamp) | none | leakage energy | clamp level |
| Rectifier diodes (one part) | 2 (centre tap), 2 (doubler) or 4 (full-bridge rectifier) | same | same | `Point::rectifier` | `Point::v_rectifier` |

The stage is tab 2's as built (ratio and Lm of tab 3, `bridge_built`) at the output inductance tab 3's choice runs at (`ni_l_eff`).

## 2. Main FET (each one), one pulse per period

With (lo, hi) the output inductor's current at the ends of the pulse (0 to the peak in DCM), I_m the magnetising current and I_dc the DC bias:

    I_on  = lo/n − I_m/2 + I_dc          I_off = hi/n + (I_m/2 + I_dc)
    V_on  = Vin (the rail: hard switching)
    V_off = Vin + overshoot              (overshoot = peak off-state voltage − its dc level)
    P_cond = I_sw,rms² · R_DS(on) · hot factor
    P_on   = ½ · V_on · max(I_on, 0) · t_rise · f
    P_off  = ½ · V_off · I_off · t_fall · f     (the phase-shifted bridge: a capacitive overlap, Y7)
    P_Coss = ½ · C_oss · V_on² · f
    P_rr   = (all rectifier diodes' recovery) / k           (k = number of main FETs)
    P_FET  = P_cond + P_on + P_off + P_Coss + P_rr;   gate drive k · Qg · V_GS · f (in the driver)

## 3. Leakage clamp (push-pull)

Each push-pull switch blocks 2·Vin plus the spike of tab 2 (B10: I_off·√(L_leak/C_node), unclamped, undamped bound). A clamp holds the
voltage at V_c = 2·Vin·(1 + margin) (default margin 50 %) when the unclamped peak is above it, and absorbs the leakage energy:

    P_clamp = ½ · L_leak · I_off² · f · V_c / (V_c − 2·Vin)        (the RCD clamp formula, 2·Vin the opposing level)

A clamp above the unclamped spike does nothing. The bridges need none: the opposite switch's body diode clamps to the rail (B10).
Tighter clamp = lower FET rating, more loss. The part (R, C, diode) is not sized here; the voltage and the loss are what the loss
budget and the FET rating need.

## 4. Rectifier diodes

One part for all N_d devices (2 or 4); each carries `Point::rectifier` once per period and blocks `v_rectifier`.
- Diode: V_F·I_avg + r_d·I_rms² each, recovery ½·Qrr·V_R·f in the diode when the stage is in CCM (each diode turns off once per
  period with current flowing), and as much again in the main FETs.
- Synchronous FET: I_rms²·R_DS(on)·hot factor; body diode V_SD·I_rms·(dead_on + dead_off)·f; ½·C_oss·V_R²·f; gate drive and
  controller (Y6).

Suggestion: FETs when the stage total saves at least `SR_MIN_SAVING` (1 %) of the output power and `SR_MIN_WATTS` (0.2 W) at Vin
min or max, full load.

## 5. Checks (Vin min and max, full load; each rating at its worst corner)

Main FET drive cannot switch; peak gate current above the driver limit; FET V_DS (clamped) above the derated rating; rectifier
reverse voltage above the derated rating; synchronous FET drive not above its Miller plateau.

## 6. Assumptions

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| Y1 | Ideal stage waveforms of tab 2 as built; the tab 1 Vf for every diode. | CONSISTENT | Tab 6 feeds the losses back. |
| Y2 | Switching times from the gate-charge model, linear V-I overlap. | CONSISTENT (first order) | Within about a factor of 2. |
| Y3 | Every FET turns on hard at the rail voltage Vin (dead-time resonance, ZVS and the leakage ring after turn-off are ignored). | GUESS | Zero-voltage turn-on would cut P_on and P_Coss. |
| Y4 | C_oss is one energy-equivalent value; ½·C·Vin² lost at each turn-on. The push-pull's second half-winding charges the idle FET to 2·Vin: not counted. | CONSISTENT | A little more loss in the push-pull. |
| Y5 | Clamp loss from the RCD formula with the dc off-state level (2·Vin) as the opposing voltage; leakage L and node capacitance are tab 2's inputs, not the build's estimate; the clamp stays charged to V_c. | GUESS | A real clamp's loss depends on the resistor and the leakage's coupling. The loss grows quickly as V_c nears 2·Vin. |
| Y6 | Synchronous FETs run with diode emulation; their body diode conducts the dead times at the diode's RMS current; no body-diode recovery; the controller's consumption is counted; self-driven gates are not modelled. | GUESS / stated limitation | Real SR edges differ. |
| Y7 | Phase-shifted bridge: the node capacitance (2·C_node) takes the current as the channel closes, so the turn-off loss is the capacitive overlap of `switching::turn_off_energy`, the same model as the LLC's (`design/llc_switching.md`), averaged over the two legs, not ½·V·I·t_fall. Changed 2026-11-05: it had kept the hard-switched form (a test holds it below half of that). | CONSISTENT (the model was checked by integration, and the LLC's loss budget against LTspice; not separately for this bridge) | The hard-switched form is the upper bound. |
| Y7 | Diode recovery: Qrr constant; ½·Qrr·V_R·f in each diode, as much again shared by the main FETs; in CCM only. | GUESS | Fast diodes at high di/dt lose more. |
| Y8 | R_DS(on) at temperature = 25 °C value × a fixed hot factor. | GUESS | Tab 6 will tie it to the junction temperature. |
| Y9 | The bridges' off-state voltage is Vin + a body-diode drop (B10); no ringing above it. | stated limitation | Measure the spike. |
| Y10 | The dead time is tab 2's (B9) and enters the checks there; the floating drives of the high-side FETs are not modelled. | stated | — |
| Y11 | Starting parts are made-up: a 250 V, 30 mΩ main FET, 100 V Schottky diodes at the tab 1 Vf, a 150 V SR FET; V_GS 10 V, R_g 5 Ω, driver 2 A. | GUESS (placeholders) | Replace with datasheet values. |

## 7. Observed on the starter (36-60 V → 12 V / 20 A, 100 kHz, push-pull, 0.5 µH leakage, centre tap, 48 V full load)

Unclamped off-state voltage 595 V (leakage 0.5 µH at 10 A); clamped at 144 V (margin 50 %) it costs 7.5 W per clamp, 15 W of 240 W
in total. The leakage energy alone is 25 µJ per turn-off (2.5 W per switch). A push-pull needs a low-leakage (interleaved) build:
the stage's leakage input is what to lower first. Synchronous FETs are suggested (saves 4.5 W, 1.9 %).

## 8. Checks in code

`bridge_switching::tests`: `full_bridge_by_hand` (every term against the operating point, no clamp in a bridge, diode conduction =
the stage's drop loss), `push_pull_clamp` (unclamped = tab 2's spike, clamped level and formula, tighter clamp = more loss, a loose
clamp does nothing), `all_pairings` (nine pairings: conduction, shared recovery, totals), `checks`, `suggestion`.
`opd-app bridge_switching_tab::tests::bridge_tab_4` (nine pairings: no problems and done; a 60 V FET flagged at Vin max; the build
survives save and open), `render::tab_4_draws` (headless, diodes and FETs).
