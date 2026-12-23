# Powder-core inductors (tab 3, "Design on a powder core")

Maintainer's request 2026-10-24: besides gapped ferrite and ready-made parts, design on powder cores (vendors in order:
Magnetics, then Coilcraft, Würth, Bourns for parts). Code: `opd-core::powder` (model), `opd-core::library`
(CSV), `opd-db` tables `powder_materials` and `powder_cores` (schema 4), `opd-app` `inductor_powder_tab.rs`
(tab 3) and the Library window's Powder materials / Toroids tables.

## Data
- **Material** (one row per permeability, as the makers fit them): name, maker, µi, Bsat, AL tolerance, highest
  temperature, and two fits in the form the makers publish:
  - roll-off with DC bias: percent of µi = 1/(a + b·H^c), H in oersted;
  - core loss: P (mW/cm³) = a·B^b·f^c, B = peak AC flux (T), f in kHz.

  Stored in SI (µ/µi = 1/(A + B·H^c) with H in A/m; Pv in W/m³ with f in Hz); the CSV and the editor use the
  published units, so values can be typed straight from a catalogue.
- **Toroid**: name, maker, OD / ID / HT over the coating, le, Ae, Ve, and the materials it is made in (empty = every
  material of the same maker). Blank le / Ae / Ve on import, or the editor's button: from the dimensions
  (rectangular section, le = π(OD − ID)/ln(OD/ID), Ae = HT·(OD − ID)/2; makers' values are a little lower).
- Library data is vendor-derived: it stays in the user's `components.sqlite`. The three materials and three toroids
  a library starts with are made up.

## Model
- **Inductance.** AL = µ0·µi·Ae/le; L(i) = AL·N²·µ(N·i/le)/µi. The flux linkage Λ(i) = ∫L di by Simpson's rule;
  the stage sees the chord over its current swing, solved like a swinging part (`inductor_part::Swing`).
- **Turns.** The fewest with the full-load chord L at Vin min and Vin max (nominal AL) at or above tab 2's L. With
  strong roll-off, more turns can lower L (µ falls faster than N² rises): then the core is left out.
- **Wire.** The thickest round wire that keeps the window fill (insulated wire area / hole area) within the limit
  (default 45 %, GUESS), but no thicker than 2 A/mm² at the full-load RMS current needs (GUESS: more copper
  rarely pays and thick wire is hard to wind on a toroid).
- **Winding (own model, GUESS in its details).** Layers on the inside: layer k holds the turns that fit around
  the diameter ID − (2k + 1)·d; the outside spreads the same turns over the outer circumference (at least one wire
  thick). Turn length = section perimeter + π·r·(1 + outside/inside thickness), r = the layer's centre offset.
  Gives the wire length, layers, the hole left, wound OD and height, and the wound surface area.
- **Losses.** Core: the material fit at half the flux swing ΔB = ΔΛ/(N·Ae), times Ve. Copper: Rdc at the
  winding temperature for the DC part, FR·Rdc for the ripple, FR = Dowell's formula (`powder::toroid_fr`, since
  2026-11-01; see "FR" below).
- **Temperature.** ΔT = (P[mW] / A[cm²])^0.833 with the wound surface area (natural convection; the rule powder-core
  catalogues give), solved with the copper's temperature.
- **Checks** (Vin min and max, full load): turns fit through the hole; fill within the limit; full-load L at or above
  the target; µ/µi at the peak current, with AL at its tolerance minimum, at or above the limit (default 50 %,
  GUESS); B peak below Bsat; thermal equilibrium; rise within the limit; temperature below the material's maximum.
- **List.** Every toroid × material the library allows, with the suggested turns and wire: without problems
  first, then the smallest core (Ve), then the lower worst-corner loss. Recomputed only when the requirements, tab
  2's L or the settings change. Choosing one follows the suggestion until the turns, wire or strands are edited.

## Search: "Smallest core that fits" (added 2026-11-01)
Code: `powder::smallest`, tab button with a "% margin" and a "strands up to N" box (`PowderChoice::smallest`).
- P1: candidates = every toroid of the library, ordered by Ve ascending; a toroid is taken when at least one material it is
  made in gives a build (suggested turns and wire) that passes `check` (both corners, full load). Of the materials that pass on
  it, the lower worst-corner loss wins (the same order as the list). The list below the button already ranked clean builds
  first, so the button without margin lands on the list's best clean row of the smallest size; what it adds is the
  margin, the strands retry and the one-click apply.
- P2: margin m: the toroid has to pass with the allowed rise, the window fill and Bsat each multiplied by 1 - m.
  Not scaled: the lowest-µ limit (a user rule of thumb), the inductance target, the material's highest temperature. The
  build that is applied is the suggestion at the normal limits (checked again; if that failed, the tight build stands), so
  the headroom shows as a larger toroid, as for the ferrite search (`core_search.md` S5).
- P3: strands (default 1 = off, not saved): a toroid that fails is retried with 2, 3, ... N parallel strands (from the
  Strands box) before the next one; the count found goes into the Strands box so following the suggestion keeps it.
  In the example library no case needs it; its benefit is not demonstrated (GUESS: it helps when the fill limit, not the
  current density, sets the wire).
- P4: suggestions come from the ideal stage, checks from the stage with the fed-back losses (as the tab). Tests:
  `smallest_toroid_is_the_first_that_passes`, `margin_picks_a_larger_toroid_that_still_passes_normally`,
  `strands_search_keeps_its_count_on_the_build`, app `smallest_core_applies_and_stays` (pick unchanged after the next
  frames' follow step).
- P5 (PFC, same day): the PFC's powder tab has the same button and boxes (`pfc_powder::smallest`, same `powder::search`
  with the PFC's suggest / check / loss). It judges the ripple target at both line ends over the whole line cycle, so a
  search over several toroids can take a few seconds. Test `smallest_toroid_passes_and_margin_moves_it_up` (the small toroid
  fails, the mid one passes, a 30 % margin takes the big one). Found and fixed on the way: `pfc_powder::suggest_turns` panicked
  (`clamp` with min 2001 > max 2000) once the turns had reached the 2000 limit; it now gives up (`None`) as intended.

## FR: Dowell, not the transformer fit (changed 2026-11-01)
- D1: the first version used the ferrite transformer's fit (`magnetics::wire_fr`) with the inner circumference as the breadth.
  Its more-than-2-layers branch, FR = 1 + 0.5 (d/d_opt)^6 / k², was checked on ferrite transformer windings only. On a
  toroid it jumped from 18 at 2 layers to 767 at 3 for 1.47 mm wire at 100 kHz (Dowell: 15.7, 29.7), so the ripple loss of the
  PFC powder pick was 2 W instead of 0.13 W and the searches leaned towards bigger toroids. Found 2026-11-01 on the screen check.
- D2: now FR = Δ·[(sinh 2Δ + sin 2Δ)/(cosh 2Δ − cos 2Δ) + (2(m² − 1)/3)·(sinh Δ − sin Δ)/(cosh Δ + cos Δ)], Δ = h/δ·√η,
  h = d·√(π/4) (round wire as the square of equal area), δ = √(ρ(T)/(π f µ0)), m = layers. Porosity η = the share of the
  inner circumference that the first (fullest) layer's conductors cover. Litz: √n strands across and √n deep (m × √n), the
  twisting's own proximity effect left out (as the transformer fit). Large Δ: the two quotients are 1 (no overflow); FR >= 1.
- D3: assumptions. A textbook model, NOT matched to a measurement on a toroid (GUESS for the geometry: a toroid's layers
  are not flat sheets, and the outer layers sit on a longer circumference). One sinusoid at fsw: a triangular ripple has
  harmonics (3rd, 5th, ...) with larger FR, so the ripple loss is somewhat low (not by an order of magnitude). The 50 Hz
  part (PFC) and the DC part keep FR = 1.
- D4: tests `toroid_fr_is_dowell` (values from an independent evaluation: 5.3 / 15.9 / 58.4 at 1 / 2 / 4 layers for the
  PFC pick's winding; thin-wire limit 1; no overflow; no jump between layers), `litz_beats_solid_wire_of_the_same_copper_in_a_toroid`.
  Only the powder models (buck family, forward output inductor, PFC) changed then. Since 2026-12-20 the ferrite
  transformer and inductor use the same Dowell function (`magnetics::dowell`), with the field ratio of each section.

## Open
- Iron-powder ageing (thermal ageing of the binder raises core loss over years): the vendors so far make alloy
  powders, which do not age this way; add an ageing model with the first iron-powder vendor.
- Permeability against temperature and frequency, and the loss fit's frequency range, are not modelled.
- Later tabs (losses, control, LTspice) should use the powder build: its loss in the budget, its chord L.
