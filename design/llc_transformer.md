# LLC transformer and resonant inductor (slice 9, tab 3)

`opd_core::llc_transformer`, tab `crates/opd-app/src/xfmr_llc_tab.rs`. Written 2026-11-05. The tank comes from `design/llc_stage.md`.

## 1. What the magnetics must deliver
The tank's elements become hardware here:
- turns ratio n = N1/N2 (N2: one half of a centre-tapped secondary, else the whole winding);
- Lm: the open-circuit primary inductance is L_p = Lm + L_leak, so the core is gapped to Lm + L_leak;
- Lr = L_leak + L_ext: the transformer's leakage plus a separate inductor where the leakage is too small.

Cr stays tab 2's value. As built (`as_built`): n from the turns, Lm = L_p − L_leak, Lr = L_leak + L_ext. Tab 2's corners and operating point then use these.

## 2. Transformer
Flux. The flux follows the magnetising current, not the input voltage:

    λ(t) = Lm·i_m(t)     B_pk = Lm·I_m,pk/(N1·Amin)     ΔB = 2·Lm·I_m,pk/(N1·Ae)

Near the resonance Lm is clamped at n·V' for the whole half period, so 2·Lm·I_m,pk = n·V'/(2·f) (test `flux_follows_the_clamp_at_the_resonance`). The linkage does not depend on N1 for a given n and Lm, and is largest at the lowest operating frequency.

Turns (`suggest`). N1 is the fewest turns with B_pk at or below the limit at the largest linkage over Vin min and max, full load. It is raised (up to 1.5×) until the whole-turns ratio is within 2 % of n. N2 = N1/n rounded, either way: a ratio too large asks for more gain, too small for less.

Flux limit (`bpk_limit`). The lower of 80 % of Bsat at ambient + allowed rise, and the peak flux whose swing gives a core loss equal to the budget at the resonance. The budget is the lower of a share of the output power and half of (allowed rise)/Rth, as the other transformers.

Wires. Lowest loss that fits the window at the corner with the largest primary RMS, the window shared by ampere-turns (`magnetics::share_wires`), at that corner's frequency. The tab starts on litz: at these frequencies and currents solid wire is rarely the answer.

Gap. `gap_for(core, µi, N1, Lm + L_leak)`, up to 5 mm.

Losses (`evaluate`). Core loss from the material's fit plus the eddy term, with b_ac = ΔB/2 at the operating frequency. Winding loss Rdc·I_avg² + Rac·(I_rms² − I_avg²) at the operating frequency, from the exact tank's RMS currents. T = Ta + P(T)·Rth by fixed-point iteration.

Currents. The primary carries the resonant current (no DC). A centre-tap half carries the rectifier pulse (mean I_out/2, wound as a pair: both halves count for the layers and resistance). A full-bridge rectifier's winding carries AC (no DC).

## 3. Leakage
`leakage` uses the same field-energy estimate as the phase-shifted bridge: L = µ0·MLT/b·∫m²dx over concentric layers, `bridge_transformer::leakage_of`. A sectioned bobbin (primary and secondary side by side) is not covered, and that is how many LLC transformers get their Lr. So the tab takes a measured leakage in place of the estimate (`leak_measured`), and the inductor can be turned off.

## 4. Separate inductor
L_ext = Lr − L_leak, or none below 2 % of Lr (`ext_needed`). At the largest resonant current over Vin min and max, full load (`res_point`):

    N = L_ext·I_pk/(B_limit·Amin)     B_pk = L·I_pk/(N·Amin)     ΔB = 2·L·I_pk/(N·Ae)

The flux swings both ways around zero. Wire: lowest loss that fits the window, one section. Gap from `gap_for`. Same loss and temperature model as the transformer.

## 5. Checks
Transformer (`check`, Vin min and max, full load): no loss data, frequency outside the fit, wire at the end of the scan, ratio more than 5 % off, Lm more than 10 % off, leakage above 1.1 × Lr, resonance more than 5 % off, no delivery as built, wire too wide, window overfull, saturation, above the flux limit, too hot, no thermal equilibrium.

Inductor (`res_check`, worst current): loss data, frequency, inductance more than 10 % off, wire too wide, window, saturation, flux limit, temperature.

"Smallest core that fits" judges the transformer at tab 2's tank, because the inductor makes up what the leakage lacks; it also rejects a size whose leakage is above the limit.

Worked numbers, library 3C94 at 300 W half bridge, 360-420 V → 24 V / 12.5 A, 200 kHz resonance (from the app's own numbers, not measured on hardware):

| Core | N1:N2 | Gap | B_pk | P_core | P_primary | P_secondary | T |
|---|---|---|---|---|---|---|---|
| ETD29 | 40:5 | 1.30 mm | 91 mT | 0.58 W | 0.88 W | 1.42 W | 101 °C (flagged) |
| ETD34 | 40:5 | 1.68 mm | 71 mT | 0.44 W | 0.63 W | 1.19 W | 80 °C |
| ETD39 | 32:4 | 1.27 mm | 66 mT | 0.69 W | 0.27 W | 0.43 W | 60 °C |
| ETD49 | 24:3 | 1.11 mm | 52 mT | 0.84 W | 0.23 W | 0.18 W | 52 °C |

The tank model behind these is checked against LTspice (`design/llc_stage.md`). The transformer's own numbers are not checked against a built part.

## 6. Assumptions and limits
- X1 All the leakage is on the primary side of the T model, in series with the tank; a secondary's leakage is referred through n² into it. A measured value taken with the secondary shorted is Lr·Lm/(Lr + Lm), slightly below Lr; the difference is ignored.
- X2 Core loss uses the sinusoidal fit at the operating frequency, though the flux waveform is a triangle-like shape near the resonance and a flat-topped one below it.
- X3 Winding FR is taken at the operating frequency: the harmonics of the rectifier pulse in the secondary are not counted separately.
- X4 The fringing field around the gap adds copper loss that is not modelled. It matters at large gaps (a full bridge reaches 3-4 mm here); keep the winding clear of the gap or split the gap.
- X5 The leakage estimate covers concentric windings only (uniform field along the breadth, no edge effects).
- X6 Flux checked at Vin min and max at full load only. Start-up and overload, which can run well below these frequencies, are not covered: the controller's frequency clamp and soft start are what protect the core there.
- X7 Rth from the core volume as the other transformers. The inductor is thermally separate from the transformer.
- X8 One inductor core, whole winding in one section; distributed-gap and planar builds are not modelled.
- X9 Tolerances on Lr, Lm, Cr and the gap are not swept.
