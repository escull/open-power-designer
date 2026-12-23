# Smallest core that fits (flyback and forward tab 3, buck-family inductor)

Code: `opd-core::magnetics::smallest_core`, `Suggestion::apply`; GUI: button "Smallest core that fits" under
"Follow suggestions" on the flyback magnetics tab (`Magnetics::smallest_core` in `opd-app/src/main.rs`).
Built 2026-10-30 for the flyback transformer; the same day for the forward transformer (`FwdXfmr::smallest_core`,
suggestions on the ideal spec, checks on the spec with the fed-back losses, as the tab does) and for the ferrite
inductor (`Inductor::smallest_core`, buck family and the forward's output inductor). All three share
`magnetics::find_core` (candidate order, material choice) and differ only in the closure that sets the flux limit,
applies the suggestion and checks. Not for the powder-core and off-the-shelf-part inductors (they have their own
candidate lists). Tests: `smallest_flyback_core_passes`, `smallest_inductor_and_forward_core_pass`.

## Method
1. Candidates: the sizes of the **current family** (the user picks the family; a search across families would
   mix planar, ring and pot cores whose windings are not comparable), sorted by Ve ascending.
2. For each: material = the current one if the size is made in it, else the first material whose loss fit covers
   fsw; sizes with neither are skipped.
3. Flux limit: `bpk_limit` of that core (when "suggested" is on, as on the tab), else the typed value.
4. Turns, gap and wires: `suggest` for that core, applied to a copy of the build.
5. Pass = `check` returns no problem (window, wire width, flux, temperature, minimum gap, output voltage error,
   Lp reachable, loss fit). The first pass is taken, applied with "Follow suggestions" on, and the result line
   says which size and how many sizes the family has. No pass: a message and nothing changes.

## Assumptions
- S1: "smallest" = smallest Ve. Ve and cost/height do not always order the same way (a low-profile size can be
  bigger in Ve and smaller in height); the user can still pick by hand.
- S2: pass/fail is `check`'s, so the thresholds are the tab's own (allowed rise, flux limit, 5 % output
  error, minimum gap). With the margin box at 0 the smallest size can sit right at a limit.
- S5 (margin, added 2026-10-31): a "% margin" box next to each button (0-50 %, default 0, not saved with the
  project). The search then looks for a size that passes with the allowed temperature rise, the window height
  (`Core::hw`) and the peak-flux limit each multiplied by 1 - margin; the turns are suggested at the reduced flux
  limit too. The core returned is the library's (unscaled), and the tab afterwards uses its normal limits, so
  the pick has real headroom on rise, window fill and flux. Not scaled: output-voltage error, minimum gap, the loss
  fit range. Code: `find_core(.., margin, ..)`, `tighten_bpk`. Test `margin_picks_a_larger_core_with_headroom`.
- S3: the suggestion for each size is the same one the tab would make; no search over split or insulation. Strands: see S7.
- S4: spec is the one with the fed-back losses (as `sync` uses), so the result matches what the tab then shows.

- S11 (loss ranking, 2026-11-23, finding 43): the size order stays S1 (smallest Ve with any passing winding), but of the
  passing windings of that size (strand counts up to N, and with "litz" the ladder) the search returns the one with
  the lowest worst-corner total loss (Vin min / max, full load, core + copper at the solved temperature); ties keep the
  simpler winding. `magnetics::find_core_by_loss` (the first-fit `find_core_strands` is unchanged and still the base);
  used by the flyback, buck / boost, SEPIC family, PFC and forward / bridge / LLC searches and the LLC resonant
  inductor. A bigger core with a lower loss is NOT looked at (design decision open). Test
  `find_core_by_loss_picks_the_lowest_loss_winding`. SEEN on screen on every family (walk-through log, 23-24 Nov): the primary
  copper falls 15-80 % where litz is allowed; the total falls 4-10 % where core loss dominates and 41 % where copper does.
- S12 (litz start, 2026-11-23): a primary that is litz already also tries the smaller ladder bundles, after the larger
  ones, so the ranking can go below the starting bundle (LLC full bridge: 40 strands of 0.07 mm -> 10 of 0.15 mm,
  1.999 W -> 1.854 W). Test `litz_start_also_tries_smaller_bundles`.
- S13 (one winding for every caller, 2026-11-23, finding 50): the turns of a SEPIC-family inductor come from
  `sepic_inductor::suggest_fed(ideal, fed, build)`: the ideal stage's suggestion, then turns added until the flux checks
  of the fed-back stage pass (as the forward transformer's `suggest_fed`, finding 33b). The per-frame sync, the tab
  panel and the search all call it; before, the sync used the ideal stage and the panel the fed one, and the winding
  flipped by a turn within a frame (status bar and BOM against tab 3). The buck / boost inductor has the same split
  (ideal sync, fed checks) and was not seen to flip; the PFC has none (one spec).
- S14 (what the search does not see): only tab 3's checks. The turns ratio or the leakage it picks can move a later tab
  (active clamp: ratio 5.000 -> 5.286 raised the clamp voltage from 157 V to 183.6 V against the 160 V derated rating
  of the clamp capacitor; push-pull: leakage estimate 573 -> 849 nH against 500 nH assumed). Read the other tabs.

## Check
Unit test `smallest_core_is_the_first_that_passes` (made-up family: every smaller size fails, none passes for a
tiny one) and `smallest_flyback_core_passes` (real library: the default 85-375 V design lands on ETD39/20/13 with
3C90 where the tab started on ETD44; the next size down fails).
- S6 (all families, added 2026-10-31): an "all families" box next to the margin box. Candidates become every
  family's sizes (rings are not in the library list), still ordered by Ve; the tab switches to the family of the
  core found. Departs from the method's step 1 on purpose, at the maintainer's request via the box (default off). The
  winding model uses only Hw, Lav, Amin, Ve, so every shape gets the same treatment; pot, planar and U shapes
  are only as good as that model (S1: smallest Ve, not height or footprint). Test `all_families_and_margin_search`.
- S7 (parallel strands, added 2026-10-31): a "strands up to N" box (1 = off, default; not saved) on the flyback
  tab. A size that fails is retried with the primary at 2, 3, ... N parallel strands (from the build's own count)
  before the next size; `suggest` picks the strand diameter for each count. First (size, strands) that passes wins;
  the result line says "primary N strands in parallel" and the count is set on the primary. Primary only, flyback
  only for now (secondaries, forward, inductors not). Code: `find_core_strands`, `CoreFit::strands`. Test
  `strands_search_is_never_larger` (library: default design lands on ETD34 with 2 strands). Litz is the planned
  next step (S1 ordering by Ve ignores that more strands cost more).
- S8 (litz, added 2026-10-31): a "litz" tick next to the strands box. For each size, after the parallel strands
  (S7) fail, the primary is tried as litz of 10, 20, 40, 60, 100, 150, 200, 300 strands (`LITZ_LADDER`, GUESS:
  catalogue steps), the strand diameter chosen by `suggest` as for any litz winding (bundle model in
  flyback_transformer.md). Only when the primary is enamelled or already litz: TIW / FIW wire is for isolation and
  is never swapped. The result line says "primary litz of N strands". Litz cost and the real bundle fill are not in
  the order (S1 is still smallest Ve). On the default design it finds nothing better than 2 parallel strands
  (ETD34 either way).
- S9 (forward, 2026-10-31): the forward transformer tab has the same "strands up to N" and "litz" boxes (S7, S8),
  primary only; `fwd_transformer::suggest` already reads the strands and insulation from the build. Inductors
  (buck family, forward output, PFC) still search without strands.
- S10 (inductors, 2026-10-31): the ferrite inductor tabs (buck family, forward output inductor, PFC boost) have the
  same two boxes; the one winding is treated as the primary. Powder-core and off-the-shelf-part inductors still do
  not (their own candidate lists). Secondary windings of the transformers are still single-strand.
