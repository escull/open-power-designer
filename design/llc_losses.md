# LLC losses and efficiency (slice 9, tab 6)

`opd_core::llc_budget`, `llc::operate_with`, tab `crates/opd-app/src/llc_losses_tab.rs`. Written 2026-11-05. The parts' own models: `design/llc_transformer.md`, `design/llc_switching.md`, `design/llc_capacitors.md`.

## 1. The budget
At one operating point: transformer core and copper, the separate inductor's core and copper, the main FETs (conduction, turn-off, turn-on, C_oss, dead-time body diode), the rectifiers, the capacitors' ESR (input, output, Cr), the gate drives. Efficiency = P_out/(P_out + P_loss). Temperatures: the magnetics from tab 3's own model, the FETs and rectifiers through the thermal paths (`budget::Path`), shared with the other families.

## 2. Feeding the losses back into the tank
The tank model is lossless, so the losses reach it in two ways.

Carried by the tank (`p_extra`): what is on the series power path, that is FET conduction, copper in the windings and the inductor, Cr and output-capacitor ESR, and the fitted rectifier beyond tab 1's drops.

**Changed 2026-11-24 (finding 51):** a positive carried loss is now a resistance in the tank, R = P / I_r,rms^2, solved exactly (`llc::operate_with`, `Point::r_series`); the clamp drop below is kept only for a negative carried part (a synchronous rectifier that drops less than tab 1's Vf). The drop was exact in energy and at full load (the bench of section 3, 0.2-0.4 % apart), but at light load most of the loss is the circulating magnetising current's while the load current is small, so P / I_load became a drop of several volts: at 300 V and 10 % load 1 W was 2.5 V of 12 V, the frequency fell from 80.5 to 67.6 kHz (the app's own table: 61 kHz), the magnetising current and the flux rose (B peak 120 mT against the 93.8 mT limit, core loss 1.9 W) and LTspice's open loop at the app's frequency gave 17.7 V. With the resistance the carried loss moves the frequency by under 3 % at any load. LTspice's open loop at the app's new frequencies: 12.010 V at 300 V, full load, 80.46 kHz (12.255 V at the old 78.74 kHz); 12.026 V at 10 % load, 81.99 kHz (17.67 V at the old 61.25 kHz). What follows is the old drop form, kept for the negative part:

    ΔV = P_carried / I_load      V_clamp = n·(V_o + drops·V_f + ΔV)

    ΔV = P_carried / I_load      V_clamp = n·(V_o + drops·V_f + ΔV)

The energy balance is exact: Vin·I_source = P_out + P_rect + P_carried. The gain the tank must provide rises by the drop, so the frequency falls. With a synchronous rectifier that drops less than tab 1's Vf, the carried part is smaller or negative and the clamp falls accordingly: the tank sees the fitted part's real drop.

From the source (`p_input`): core losses, the FETs' switching, C_oss and dead-time losses, the input capacitors' ESR. They raise the input current only.

Gate drives: their own supply, in the efficiency but not in the tank.

The loop (`solve`): one substitution, then secant steps until the tank carries what it finds. A table of solved points (`extra_power`): exact at Vin min and max at full load and at the sliders, a grid of 5 input voltages × 7 loads elsewhere. All later tabs read the stage carrying that table (`App::llc_fed`). The suggestions on tabs 2 and 3 stay on the lossless design, so they do not chase the losses.

## 3. Check against LTspice
Bare tank, ±180 V square drive, centre tap into a stiff 24.5 V, with a resistance R in series with Lr. At the frequency the model gives for 12.5 A:

| R | Model f | Sim I_out (model 12.5 A) | Sim I_r RMS (model) | Sim I_r peak (model) |
|---|---|---|---|---|
| 1 Ω | 169.476 kHz | 12.96 A | 2.149 A (2.089 A) | 3.21 A (3.12 A) |
| 3 Ω | 162.180 kHz | 12.84 A | 2.192 A (2.145 A) | 3.35 A (3.25 A) |

Test `carried_loss_matches_ltspice`. The output current is very steep in the frequency here: about 2.5 A per kHz, from the 1 Ω bench at 173.256 kHz (3.59 A) against 169.476 kHz. So 3-4 % in current is about 0.1 % in frequency, and the frequency is what a regulated converter settles. Solving the resistance exactly in the tank instead of as a drop gives the same to 0.2 %.

At R ≈ 1 mΩ the same bench at the model's lossless 173.256 kHz delivers 10.51 A, not 12.5 A. That is only steepness: near lossless the current is about 16 A per kHz, and the model gives 10.5 A at 173.385 kHz, 0.07 % away (RMS current within 1 %). Test `series_resistance_matches_ltspice`, with the resistance solved exactly in the tank (`Spec::r_series`, added for tab 7). The steepness itself comes from the load-independent gain at the resonance: `design/llc_control.md` section 2.

LTspice's own numbers depend on the time step at low loss: 9.4 A at a 20 ns maximum step, 10.3 A at 10 ns, 11.1 A at 2 ns with a short run, 10.51 A at 0.5 ns over 3 ms, where gear and trapezoidal agree to 0.01 %. Benches of this tank should use a fine step and a long run: 0.5 ns over 3 ms takes about 17 s here.

## 4. Worked numbers
360-420 V → 24 V / 12.5 A, 200 kHz resonance, ETD39 3C94 for the transformer and the inductor, made-up FETs (0.4 Ω) and 0.5 V Schottky diodes, starting capacitors. From the app's own numbers, not measured:

| Point | f | η | Loss | Xfmr | Inductor | FETs | Rectifiers | Caps | Drive | Carried / source |
|---|---|---|---|---|---|---|---|---|---|---|
| Half, 360 V, full | 168.7 kHz | 96.2 % | 12.00 W | 1.40 | 0.98 | 2.87 | 6.25 | 0.41 | 0.10 | 3.91 / 1.74 W |
| Half, 420 V, full | 222.6 kHz | 96.2 % | 11.99 W | 1.47 | 1.32 | 2.62 | 6.25 | 0.21 | 0.13 | 3.28 / 2.33 W |
| Half, 420 V, 20 % | 230.1 kHz | 94.8 % | 3.28 W | 0.95 | 0.28 | 0.64 | 1.25 | 0.03 | 0.14 | 0.67 / 1.23 W |
| Full, 360 V, full | 173.5 kHz | 96.1 % | 12.20 W | 1.83 | 0.86 | 2.66 | 6.25 | 0.40 | 0.21 | 3.93 / 1.81 W |
| Full, 420 V, full | 234.7 kHz | 96.1 % | 12.11 W | 1.68 | 1.40 | 2.27 | 6.25 | 0.23 | 0.28 | 3.11 / 2.47 W |
| Full, 420 V, 20 % | 241.2 kHz | 93.6 % | 4.12 W | 1.06 | 0.56 | 0.92 | 1.25 | 0.04 | 0.29 | 1.06 / 1.53 W |

The rectifiers are half of the loss here: at 24 V a 0.5 V diode is the obvious thing to change.

## 5. Assumptions and limits
- E1 A series resistance is replaced by an equal-power drop at the output clamp. The waveform's shape is that of the lossless tank at the new frequency. Checked for the resistance's own effect in section 3; not checked with a real transformer.
- E2 Core loss is taken from the source rather than as a resistor across Lm in the tank, so it does not change the magnetising current or the gain. FET switching and dead-time losses likewise.
- E3 The losses at the corners are exact, elsewhere interpolated on the grid; below 10 % load the grid's value is held. The sliders' point is solved exactly.
- E4 A point that does not settle keeps the lossless tank and is reported.
- E5 The turns ratio and tank suggestions do not include the drop. It shifts the unity-gain point by about 1 % here, less than the whole-turns rounding.
- E6 Not included: input filter, controller supply, PCB copper and connectors, fringing loss around the gap (X4 of the transformer note), the bus's bulk capacitor.
- E7 The thermal paths start from guesses (free air 30 K/W, 125 °C limit) and are shared with the other families in a project.
