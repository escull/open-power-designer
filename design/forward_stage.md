# Forward family power stage (tab 2, slice 3)

Code: `opd-core::forward` (model), `opd-app::stage_fwd_tab` (tab 2: turns ratio, Lm with its magnetising-current
target, L, reset ratio; corners; operating point, waveforms, checks). Built 2026-10-25 (slice 3, steps 2a and 2b). Own model.
Maintainer's choices 2026-10-25: all three
variants, one output first, reset ratio selectable (1:1 default), diode or synchronous rectifiers (tab 4).

## 1. What it does

Three stages with one output, a transformer N1:N2 (n = N1/N2) and an output inductor L:

- **Single-switch:** one switch; a reset winding N3 with a diode returns the magnetising energy to the input.
- **Two-switch:** two switches, high and low side; two diodes return the magnetising current to the input.
- **Active clamp:** one main switch; a clamp switch in series with a clamp capacitor across the primary (or the
  switch) holds the reset voltage for the whole off-time.

At one operating point (Vin, load) the model gives every part's current (min, max, average, RMS) and peak
voltage, the reset time, the magnetising current, the input current and the input and output capacitors' RMS
currents, and the losses the diodes' drops cause.

## 2. Output side: a buck at the secondary

While the switch is on, the secondary drives the output inductor through the rectifier diode; while it is off, the
inductor current freewheels through the second diode. With V' = Vin/n − Vf:

    on:  v_L = V' − Vout          off:  v_L = −(Vout + Vf)

These are the buck's equations at the input V' (`design/ni_*` notes, `nonisolated` model), so the output side is
that model unchanged:

    CCM:  D = (Vout + Vf)/(V' + Vf) = n·(Vout + Vf)/Vin,   ΔI = (V' − Vout)·D·T/L
    DCM (ΔI > 2·Io):  t_on = √(2·Io·L·(Vout + Vf) / (f·(V' − Vout)·(V' + Vf))),  t_off = t_on·(V' − Vout)/(Vout + Vf)

The buck's switch current is the rectifier diode's (= the secondary winding's), the buck's diode current the
freewheeling diode's, the buck's inductor and output capacitor the forward's. The fed-back losses (tab 6) enter
the same way: an equivalent drop v_x on the output inductor path with v_x·I_L,avg = P_x.

## 3. Primary current and magnetising current

    I_m = Vin·t_on / Lm                                  (magnetising current rise during t_on)
    i_pri(t) = i_sec(t)/n + i_mag(t)

During t_on the secondary current ramps from I_lo to I_hi (CCM: Io ∓ ΔI/2; DCM: 0 to the peak), so the main switch
carries a ramp from I_lo/n + m0 to I_hi/n + m1 with (m0, m1) = (0, I_m) for the single- and two-switch stages and
(−I_m/2, +I_m/2) for the active clamp (the clamp makes the magnetising current swing symmetrically). Average and
RMS of straight pieces: avg = Σ t_k·(a_k + b_k)/2 / T, RMS² = Σ t_k·(a_k² + a_k·b_k + b_k²)/3 / T.

## 4. Reset

The core resets while the switch is off; the volt-seconds balance on the primary gives the reset time:

    Vin·t_on = V_reset·t_reset

| | V_reset (on the primary) | reset current | t_reset | limit |
|---|---|---|---|---|
| single-switch, k = N3/N1 | (Vin + Vf)/k | reset winding: I_m/k → 0 | Vin·t_on·k/(Vin + Vf) | t_on + t_reset ≤ T |
| two-switch | Vin + 2·Vf | primary: I_m → 0 through both diodes | Vin·t_on/(Vin + 2·Vf) | t_on + t_reset ≤ T |
| active clamp | V_c = Vin·D/(1 − D) | clamp switch: +I_m/2 → −I_m/2 | T − t_on | none (V_c grows with D) |

The largest duty the single-switch reset allows is D_max = 1/(1 + k·Vin/(Vin + Vf)) ≈ N1/(N1 + N3) (50 % for 1:1);
the two-switch's ≈ 50 %. When the reset does not finish, `reset_ok` is false (a problem on tab 2).

The active clamp's V_c follows from the volt-seconds with the clamp holding the primary for the whole off-time
(t_reset = T − t_on, in CCM and DCM: the clamp conducts whether or not the output inductor current has stopped).

## 5. Voltages

| Part | Single-switch | Two-switch | Active clamp |
|---|---|---|---|
| Main switch (off) | Vin + (Vin + Vf)/k | Vin + Vf (each) | Vin + V_c = Vin/(1 − D) |
| Reset diode (reverse) / clamp switch (off) | Vin·(1 + k) | Vin | Vin + V_c |
| Rectifier diode (reverse) | V_reset/n − Vf (CCM), V_reset/n + Vout (DCM, idle) | same with V_reset = Vin + 2·Vf | V_c/n − Vf (CCM), V_c/n + Vout (DCM) |
| Freewheeling diode (reverse) | Vin/n − Vf | same | same |

The rectifier sees the negative secondary voltage of the reset plus the inductor node: −Vf while the freewheeling
diode conducts, Vout once the inductor current has stopped (DCM); the larger is shown. No leakage spikes (F5).

## 6. Source and input capacitor

The source supplies the primary current during t_on and takes back the reset current during t_reset (single:
the reset winding's I_m/k → 0; two-switch: I_m → 0); the active clamp's magnetising current stays in the clamp loop.
The input capacitor carries the source's current minus its average (A1 of the buck family: the supply delivers
only its average): I_Cin,rms = RMS(i_source − I_source,avg).

## 7. Losses and energy balance

    P_rect = Vf·I_rect,avg,  P_free = Vf·I_free,avg,  P_reset = Vf·I_reset,avg (single) or 2·Vf·I_reset,avg (two)
    P_in = P_out + P_rect + P_free + P_reset + P_x = Vin·I_source,avg

The last equality is exact (test `balances`): the secondary takes (V' + Vf)·I_sec,avg = Vin/n·I_sec,avg from the
primary; the magnetising energy ½·Lm·I_m² per period comes back to the input except the reset diodes' share
(Vf / (Vin + Vf) of it, single-switch; 2·Vf/(Vin + 2·Vf), two-switch); the active clamp returns all of it (ideal).

## 8. Suggestions

    n_s  = D_max·Vin_min/(Vout + Vf)                  (the maximum duty at Vin min)
    Lm_s = n²·(Vout + Vf)/(k_m·Iout·f)                (I_m = k_m·Iout/n; equal to the mid-input formula,
                                                       since Vin·D = n·(Vout + Vf) in CCM at any input)
    L_s  = the buck's suggestion at V'_max = Vin_max/n − Vf (ripple target at the highest input)

D_max starts at 45 % (single-, two-switch) or 65 % (active clamp) (F7). Lm comes from the transformer of tab 3 (an
ungapped core: Lm = A_L·N1², `design/forward_transformer.md` §4); the suggestion is the target for it, and tab 3
runs the stage with the ratios and Lm as built.

## 9. Assumptions (numbered; the tabs refer to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| F1 | One output. | stated (maintainer, 2026-10-25) | Multiple outputs (coupled output inductor) later. |
| F2 | Ideal switches and transformer apart from the diode drops: no R_DS(on), winding resistance or core loss here (tabs 3, 4 and 6 add them and feed them back as P_x). | stated | As the buck family. |
| F3 | Reset by volt-seconds with the diode drops; the reset must finish within the period (single, two-switch). | CONSISTENT (textbook) | A core that does not reset walks to saturation: flagged. |
| F4 | All diodes share one drop Vf (rectifier, freewheeling, reset). | GUESS | Separate parts on tab 4 may differ; the reset diode's drop barely matters. |
| F5 | No leakage inductance: no turn-off spike, no reset delay, no duty loss on the secondary. | stated limitation | Real switches see a spike above the values of §5 (snubber / clamp design); the secondary's duty is shorter by the commutation time. |
| F6 | The active clamp's magnetising current swings symmetrically (−I_m/2 to +I_m/2), the clamp capacitor holds V_c without ripple, no resonant (ZVS) transition. | CONSISTENT (large clamp capacitor) | Clamp ripple adds to the switch voltage; ZVS lowers the turn-on loss (not credited). |
| F7 | Starting D_max 45 % (with a 1:1 reset) and 65 % (active clamp). | GUESS | Only the suggested turns ratio moves. |
| F8 | The output side is the buck model at V' (CCM / DCM from the output inductor current; synchronous rectifiers with diode emulation, tab 4). | CONSISTENT | — |
| F9 | The supply delivers only its average current (the input capacitor takes the rest). | GUESS (as the buck family's A1) | Safe side for the input capacitor. |
| F10 | Magnetising current unaffected by the load (no core saturation, constant Lm). | CONSISTENT for a ferrite below saturation | Tab 3 checks the flux. |

## 10. Modelling choices

- Reset time from the volt-seconds with the drops: t_reset is shorter than t_on by Vf/(Vin + Vf).
- Reset ratio N3/N1 selectable (1:1 default).
- Two-switch reset loss in both diodes over t_reset.
- Input capacitor from the source current in every phase.
- Active clamp in DCM: the primary current starts at −I_m/2.
- Rectifier reverse voltage includes Vout when the output inductor current has stopped (DCM).

## 11. Checks

- `forward::tests::balances`: every variant at Vin min / max, full and 5 % load, with and without fed-back losses:
  Vin·I_source = P_in to 1e-9; the suggested n gives D_max at Vin min.
- `forward::tests::reset_ratio`: N3 = N1/2 halves the reset time, doubles the reset current, switch at
  Vin + 2·(Vin + Vf); 60 % duty with a 1:1 reset fails; two-switch and active clamp voltages.

## 12. Hand check (single-switch, 36–75 V → 12 V / 4 A, 200 kHz, Vf 0.5 V, D_max 45 %, k_m 10 %, ripple 30 %)

    n = 0.45·36/12.5 = 1.296;  Lm = 1.296²·12.5/(0.1·4·200k) = 262.4 µH
    L at Vin max: V' = 75/1.296 − 0.5 = 57.37 V, D = 12.5/57.87 = 0.2160, L = (57.37 − 12)·0.2160·5 µs/1.2 A = 40.8 µH
    At Vin 48 V, full load: V' = 36.54 V, D = 0.3375, t_on = 1.6875 µs, ΔI = (36.54 − 12)·1.6875 µs/40.8 µH = 1.01 A
    I_m = 48·1.6875 µs/262.4 µH = 0.309 A; switch peak = (4 + 0.51)/1.296 + 0.309 = 3.79 A
    t_reset = 48·1.6875/48.5 = 1.670 µs (t_on + t_reset = 3.36 µs < 5 µs); reset diode average = 0.309/2·1.670 µs·200 kHz
    = 51.5 mA, its loss 25.8 mW; switch voltage 48 + 48.5 = 96.5 V.
