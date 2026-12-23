# Design note: flyback switching step (slice S1, tab 4 "Switching")

Status: started 2026-10-22, maintainer to review.
Code: `opd-core/src/switching.rs` (model), `opd-core/src/library.rs` (FET import), GUI tab 4.

## 1. Modelling choices
| Item | Open Power Designer |
|---|---|
| Hand-over | exact values at the slider's operating point; checks at Vin min / max, full load |
| V_DS at turn-off | Vin + V_clamp: the leakage energy charges the clamp above V_R |
| V_DS at turn-on | CCM: Vin + V_R; DCM: Vin (the drain rings around Vin; valley switching not modelled) |
| Coss loss | ½·Coss·V_on²·f at the turn-on voltage (Coss = the user's effective value, see §3) |
| RDS(on) | datasheet value × a hot factor (default 1.5 for ~100 °C, GUESS rule of thumb; user-editable) |
| Gate timing | same model, any R_g; checks VGS > Vmiller > VGS(th) |
| Gate current | peak VGS / R_g shown; check against a driver limit (user value) |
| Clamp factor | default k = 2 (GUESS, common practice): clamp loss = leakage energy × k/(k − 1), so 1.5 triples it, 2 doubles it |
| Clamp | designed from the power stage: V_sn = k·V_R at the largest peak current; R, C, clamp power; at other points the clamp voltage follows from the fixed R |
| Leakage | estimated from the tab 3 winding build (default; `flyback_transformer.md` §7), or % of Lp (1 %), or a measured value |
| Ratings | V_DS peak ≤ derating × V_DS(max) (default 90 %) |
| FET data | an imported FET table, an editable custom entry, and the user's own saved list (`my_fets.csv` in the app-data folder, library parts are never overwritten) |

Clamp at an operating point with the designed R: the clamp takes the leakage energy plus the extra
charge while V_c > V_R, so V_c·(V_c − V_R)/R = ½·L_leak·I_pk²·f, i.e.
V_c = (V_R + √(V_R² + 2·R·L_leak·I_pk²·f)) / 2, power V_c²/R. At the design point this gives k·V_R.

## 2. Losses kept separate (for tab 6)
FET: conduction, turn-on, turn-off, Coss; driver loss (in the controller); clamp (resistor); rectifiers
moved to `flyback_rectifiers.md` (diode or SR, 2026-10-23). The leakage energy is not double counted: it goes to the clamp.

## 3. Not modelled yet
Synchronous rectification: built separately 2026-10-23 (`flyback_rectifiers.md`, QF4 fixed there); reverse recovery (QF7), valley switching / QR,
voltage-dependent Coss (Co(er) curve), gate driver internal resistance (fold it into R_g), FET
junction temperature (tab 6).

## 4. First result (2026-10-22, app defaults, ETD34 as built, made-up 800 V FET)
At 85 V, full load: FET 2.9 W (conduction 2.1 W with R_DS(on) 1.2 Ω × 1.5), V_DS peak 187 V (≈ 470 V at
375 V, limit 720 V). Clamp: with k = 1.5 and 2 % leakage (22.6 µH) the clamp resistor takes 10.8 W
(3.6 W leakage energy × 3); with the new defaults (k = 2, 1 %) about 3.6 W. The leakage estimate is the
most important missing input for this tab.

## 5. Checks
Drive: VGS ≤ Vmiller or Vmiller ≤ VGS(th). V_DS peak above the derated rating at Vin min or max.
Clamp factor k ≤ 1 (no clamp design possible). Gate current above the driver limit.
