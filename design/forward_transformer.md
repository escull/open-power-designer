# Forward transformer and output inductor (tab 3, slice 3)

Code: `opd-core::fwd_transformer` (model), `opd-app::xfmr_fwd_tab` (tab 3: the transformer on top, the output
inductor below). Built 2026-10-25 (slice 3, step 3). Maintainer's choices 2026-10-25: two sections on tab 3, the output
inductor with the buck family's three choices (ferrite core, powder toroid, off-the-shelf part); reset ratio
selectable (tab 2). Power stage: `design/forward_stage.md` (F1-F10). Parts reused from the flyback transformer
(`design/flyback_transformer.md`): core / material library, core-loss fit with the eddy term, wires with layers, FR
and insulation kinds, Rth, the temperature loop.

## 1. What it does

On a library core and material the transformer gets three windings: primary N1, secondary N2 and (single-switch
only) a reset winding N3. The tab suggests the turns, wires and the flux limit, checks the flux, window and
temperature at Vin min and max (full load), and feeds the ratios as built (N1/N2, N3/N1) and the magnetising
inductance from the core (Lm) back to the stage, so every result on tab 3 is for the transformer as built.

The output inductor is the buck family's tab 3 unchanged, fed from the secondary: a buck whose input is
V' = Vin/n − Vf with the ratio as built (F8).

## 2. Flux

A forward transformer stores no energy: the flux follows the volt-seconds on the primary,

    λ = Vin·t_on                       (= n·(Vout + Vf)·T in CCM, at any input; less in DCM)
    ΔB = λ / (N1·Ae)                   (swing, for the core loss)
    ΔB_min = λ / (N1·Amin)             (swing in the narrowest section, for the peak)

The reset takes the magnetising current, so H, back to zero. An ungapped ferrite then sits at its remanence B_r,
and the flux runs one way from there (X3). The active clamp drives the magnetising current negative, so the flux
swings both ways (X4):

    single-, two-switch:   B_pk = B_r + λ/(N1·Amin)
    active clamp:          B_pk = λ/(2·N1·Amin)

Core loss, per the transformer model: P_core = Pv(f, b_ac, T)·Ve + π·f²·b_ac²·Ae·Ve/(4·ρ), with b_ac = ΔB/2 (X2).

## 3. Flux limit and turns

The B peak limit is the lower of the following two, both at ambient + allowed rise. It is the inductor's rule,
`inductor::bpk_limit`:
- saturation: 80 % of Bsat;
- core loss: the B_pk whose swing gives a core loss equal to the budget.

The budget is the lower of k·Pout (k default 5 %) and ½·ΔT_max/Rth. Solve b_ac from P_core(b_ac) = budget by
bisection, then:

    single-, two-switch:   B_loss = B_r + 2·b_ac·Ae/Amin
    active clamp:          B_loss = b_ac·Ae/Amin

Turns (X1, X6):

    λ_max = max over Vin min / max, full load, of Vin·t_on            (ideal tab 2 stage)
    ΔB_allowed = B_lim − B_r (single, two-switch) or 2·B_lim (clamp)
    N1_flux = ⌈λ_max / (ΔB_allowed·Amin)⌉
    N2(N1) = ⌈N1/n⌉        (the ratio as built N1/N2 ≤ n: the duty at Vin min stays at or below the one n was set for)
    N1 = the first count in N1_flux … N1_flux + max(N1_flux/2, 2) with N1/N2(N1) ≥ 0.98·n, else the count there with
         the largest ratio (fewest turns on a tie)
    N3 = round(N1·k)        (k = N3/N1 from tab 2, single-switch)

No gap is suggested (X5).

## 4. Magnetising inductance

    Lm = µ0·µe·N1²·Ae/le,   µe = 1/(1/µi + lg/(F·le)),   F = 1 + lg/√Ae·ln(2·Lleg/lg)   (lg = 0: µe = µi)

Tab 2's Lm is the target (the magnetising-current share k_m). Tab 3 shows both, and runs the stage with the value
as built. The single- and two-switch stages need no particular Lm: more turns mean less magnetising current. The
active clamp's ZVS (not credited, F6) would want a lower one.

## 5. Windings

Build order (X7): the primary, or its inner half when split; the secondary; the outer half of a split primary; then
the reset winding, outermost.

The primary and secondary MMFs cancel (ideal sharing, the transformer model's `sections` with one output), so a
simple build has field ratio 1 for each, and a split one ½ for the secondary. The reset winding carries current only
while the others carry none, so it sits in no field of theirs: field ratio 1.

Currents from the stage at the operating point (X8):
- primary: the switch current with the magnetising ramp, plus the reset ramp I_m → 0 for the two-switch stage and
  the clamp swing for the active clamp;
- secondary: the rectifier diode's current;
- reset winding: the reset diode's I_m/k → 0.

Each winding's loss is R_dc·I_avg² + R_ac·(I_rms² − I_avg²), with FR from its layers and field ratio.

Wire suggestion: the corner (Vin min / max, full load) with the largest primary RMS. The window height left after
the insulation is shared as the flyback's (`magnetics::share_wires`): each winding first gets its thinnest wire's
height, the rest goes by ampere-turns, and then the leftover goes to whichever winding's loss drops most.

Temperature: T = Ta + (P_core(T) + P_cu(T))·Rth, Rth = 30.5e-3·Ve^−0.54 (fully wound core in free air), solved by
fixed-point iteration.

## 6. Checks (`fwd_transformer::check`, at Vin min and max, full load, as built)

- The windings the variant needs (2 or 3).
- Loss fit present and covering f.
- As built:
  - the secondary reaches the output (duty < 1);
  - the core resets (t_on + t_reset ≤ T);
  - the duty is at most the tab 1 maximum.
- Every wire fits the breadth; the build fits the window height.
- B_pk ≤ Bsat(T) (saturation) and ≤ the limit.
- Thermal equilibrium; rise ≤ allowed.

The output inductor's checks are the buck family's at the secondary side. Their texts quote the converter's Vin,
not V'.

## 7. Hand check (made-up core: Ae 76 mm², Amin 71 mm², le 72 mm, µi 2000; 36-75 V → 12 V / 4 A, 200 kHz, Vf 0.5 V)

Single-switch, D_max 45 %, B_lim 250 mT (set by hand), B_r 100 mT (test `suggestion_meets_the_limit`):

    n = 0.45·36/12.5 = 1.296;  λ = 1.296·12.5 V·5 µs = 81.0 µV·s (CCM at both corners)
    N1_flux = ⌈81.0e-6 / (0.150·71e-6)⌉ = ⌈7.61⌉ = 8;  N2 = ⌈8/1.296⌉ = 7 → n 1.143 (11.8 % low)
    N1 = 9: N2 = ⌈6.94⌉ = 7 → n 1.286 (0.8 % low) → 9 : 7 : 9
    B_pk = 0.100 + 81.0e-6·(1.286/1.296)/(9·71e-6) = 0.100 + 0.126 = 0.226 T
    Lm = 4π·1e-7·2000·81·76e-6/72e-3 = 215 µH

λ as built is n_built·12.5 V·5 µs = 80.4 µV·s, so the flux is a little below the one the turns were chosen for.

## 8. Assumptions (numbered; the tabs refer to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| X1 | Turns from the ideal stage's volt-seconds at full load, Vin min / max. No transient at Vin max with the controller's max duty (a load step can hold D_max at any input for a few periods); no fed-back losses yet (tab 6). | stated limitation | A step at high input can push the flux up to D_max·Vin_max·T/(N1·Amin): check the controller's soft duty limit or volt-second clamp; tab 6 will add the drop. |
| X2 | Core loss from the sine-wave fit at b_ac = ΔB/2 for the unipolar (or clamp) waveform; no duty correction (iGSE). | CONSISTENT (as all the models here) | At duties far from 50 % the loss is higher than shown. |
| X3 | The single- and two-switch flux starts from the remanence B_r (default 100 mT) every period; the user sets it. | GUESS (power ferrites at 80-100 °C; read it from the material's B-H loop) | Lower B_r allows fewer turns; with a gap B_r falls. |
| X4 | The active clamp's flux swings ±ΔB/2 around zero (F6). | CONSISTENT (large clamp capacitor) | A DC offset from clamp ripple or unequal times moves the peak. |
| X5 | No gap suggested; Lm from µi with no tolerance. | CONSISTENT | Ferrite µi is ±25 %: the magnetising current with it. |
| X6 | N2 rounds up; N1 grows up to 1.5× (or +2) until N1/N2 is within 2 % of n. | GUESS (rule) | More turns cost copper; otherwise the duty at Vin min falls with the ratio (more peak current, more secondary voltage). |
| X7 | Winding order P (½P), S, (½P), reset outermost; the magnetising MMF is left out of the field profile; the reset winding is not bifilar with the primary. | GUESS | A bifilar reset winding couples better (less reset-diode spike) and changes its FR; the magnetising MMF is a few % of the load's. |
| X8 | The windings carry the stage's currents as built (ratio, reset ratio and Lm from tab 3). | stated | — |
| X9 | Rth and the temperature loop of the transformer model (fully wound, natural convection; core and windings at one temperature). | CONSISTENT (the flyback's) | As the flyback. |
| X10 | The output inductor runs at V' = Vin/n − Vf with the ratio as built, for tab 2's L; no fed-back losses yet. | stated | — |

Not modelled yet: leakage inductance (F5; the winding model's estimate will feed the switch voltage spike on
tab 4), the reset diode's and clamp's ratings (tab 4), multiple outputs (F1).

## 9. Checks in code

- `fwd_transformer::tests::suggestion_meets_the_limit`, every variant:
  - the suggested N1 is in N1_flux … 1.5·N1_flux and no smaller count is within 2 %;
  - N2 rounds up; N3 = N1 (k = 1);
  - Lm = µ0·µi·N1²·Ae/le;
  - no problems;
  - the hand check of §7 (9 : 7 : 9).
- `clamp_swings_both_ways`: for the same λ the clamp needs half the turns without remanence; the remanence adds
  to the single-switch peak.
- `evaluate_uses_the_stage_currents`:
  - the windings carry the stage's primary, secondary and reset currents;
  - the losses add up; T = Ta + P·Rth;
  - ΔB = λ/(N1·Ae).
- `checks`: each is flagged:
  - a reset winding with 2·N1 turns at 45 % (not reset);
  - 2 turns (saturation);
  - one secondary turn fewer (duty above the max);
  - a missing reset winding.
- `opd-app xfmr_fwd_tab::tests::forward_tab_3`, all three stages on an ETD29 from the user's library (skipped
  without it):
  - no transformer problems; the ratio as built ≤ n;
  - the output inductor sees Vin/n − Vf as built;
  - the problem texts quote Vin;
  - tab 3 is started;
  - the transformer survives save and open.
