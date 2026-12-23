# Off-the-shelf inductors (tab 3, "Use a part")

Maintainer's request 2026-10-24: besides designing an inductor on a ferrite core, pick a ready-made part. Code:
`opd-core::inductor_part` (model), `opd-core::library` (CSV), `opd-db` table `inductors`, `opd-app`
`inductor_part_tab.rs` (tab 3) and the Library window's Inductors table.

## Data per part (datasheet values)
Name, maker, size; nominal L and tolerance; Isat and the inductance drop it is defined at; rated Irms and the
rise it is rated for; DCR typical and maximum at 25 °C; SRF; highest operating temperature. Optional: the
L-versus-current curve as points read off the datasheet graph, and a core-loss estimate P = k·f^a·ΔI^b
(W, Hz, A peak-to-peak). Some makers give K1·f^x·(K2·ΔI)^y: then k = K1·K2^y, a = x, b = y.

CSV (import and export, any column order, blank = not given):
`Name,Maker,Size,L (uH),Tolerance (%),Isat (A),Isat drop (%),Irms (A),Irms rise (K),DCR (mOhm),DCR max (mOhm),SRF (MHz),Tmax (C),Loss k,Loss a,Loss b,L(I) (A:uH;...)`
with the curve as `0:22;4:20;6:15.4`. Library data is vendor-derived: it stays in the user's
`components.sqlite`, never in the repository. The three parts the library starts with are made up.

## Model
- **Swinging inductance.** With L(i) the current moves by di = v·dt/L(i), so over a slope ∫L di = v·t. The stage
  model (`nonisolated::operate`) takes one inductance; the part's is the chord of the flux linkage
  Λ(i) = ∫₀ⁱ L di over the swing, (Λ(hi) − Λ(lo))/(hi − lo), solved together with the swing by a damped
  fixed-point iteration (DCM: from 0 to the peak). Exact for the ripple amplitude; the waveform shape inside
  the slope is still drawn straight (CONSISTENT, small for gentle curves). L(i) is linear between the points,
  flat before the first, the last slope after the last (floor 1 % of nominal). No curve: flat L.
- **Losses.** Copper: DCR typical × (1 + 0.00393·(T − 25)) × I_rms² (DC only; datasheets give no AC
  resistance). Core: the part's law with the ripple, else "not given" (the list marks the loss "+ core?").
- **Temperature (GUESS).** The rated Irms gives the rated rise with the DC loss alone, so
  Rth = rise / (DCR·(1 + 0.00393·rise)·Irms²); T = ambient + total loss × Rth, iterated with the hot DCR.
  Makers measure on their own board; treat it as an estimate.
- **Checks** at Vin min and max, full load: peak current with the inductance at its tolerance minimum ≤ Isat;
  I_rms ≤ rated Irms; T ≤ Tmax; SRF ≥ 10 × fsw (rule of thumb, GUESS).
- **List.** Parts with nominal L between a range (default 80-200 %) of the tab 2 suggestion, without problems
  first, then by the larger total loss of the two corners. Choosing a part sets tab 2's inductance to its
  nominal value (follow off); the part's values are saved in the project.

## Search: "Best part that fits" (added 2026-11-01)
Code: `inductor_part::best_part`, button and "% margin" box on the tab. The library has no part volume (the size is a
text), so there is no "smallest": it takes the first part of the list that passes every check, i.e. the lowest worst-corner
loss among the parts in the L range. With margin m the part has to pass with Isat, the rated Irms and the allowed
temperature rise (Tmax - ambient) each multiplied by 1 - m; the SRF rule is unchanged. The part is then used with its
normal ratings and tab 2's inductance set to its nominal value. Without margin it equals the top clean row of the list.
Test `best_part_keeps_the_margin`. The PFC's part tab has the same button (`pfc_part::best_part`, same
`inductor_part::with_margin`; test of the same name).

## Open
- Later tabs (losses, control, LTspice) should use the part: its loss in the budget, its chord L.
- Powder cores: done 2026-10-25, `design/powder_cores.md` (they share the chord solver through `inductor_part::Swing`).
