# SEPIC: conducted emissions and input filter (slice 6, tab 8)

Code: `opd-core::sepic_emi` (sources), `opd-app/src/sepic_emi_tab.rs` (tab). Built 2026-11-03. Everything else is the non-isolated family's tab 8: `ni_emi` (filter build, CISPR 32 class A / B with the 50 µH LISN, CISPR 25 class 1-5 with the 5 µH LISN, the
spectrum, the suggestions, the Middlebrook interaction check; assumptions E1-E11 in `ni_emi.md`) and its shared panel (`ni_emi_tab::emi_panel`: schematic, filter editor, results, spectrum and filter-impedance plots).

## 1. The SEPIC's sources (assumptions for the manual)

- M1 DM source: the harmonics of the current drawn from the input, which is L1's current (the source supplies only its average, as in the other stages), from the tab 5 trace. L1 is in series with the input, so the current is continuous with a
  triangular ripple: a quiet source, like the boost's and unlike a buck's pulsed one (a test checks that the first harmonic is a fraction of the average input current).
- M2 CM source: the switch node's voltage into a parasitic capacitance to chassis (tab input, 5 pF start): 0 during the on-time, V_in + V_o' (V_o' = V_out + V_f + the fed-back drop) during the off-time, and in DCM V_in during the idle time
  (the node settles at the C1 voltage, W3 of `sepic_switching.md`). Harmonic k of the CCM pulse is √2·V·|sin(πk(1−D))|/(πk) (test).
- M3 The diode node's own swing (−V_in while the switch is on, V_o' while it is off) is a second dv/dt node and is NOT counted as a CM source (GUESS: its parasitic capacitance is usually smaller than the switch node's, which sits on the heatsink); a coupled
  inductor's winding-to-winding capacitance is not modelled either.
- M4 Edges: harmonics cut by min(1, 1/(π f t_edge)), t_edge the mean of the tab 4 rise and fall time. The stage is the fed-back one at the as-built inductances (tab 6), the input resistance V²/P comes from the tab 6 budget at Vin min.
- M5 Everything else (ideal filter parts, two LISNs, DM and CM added in the worse phase, every harmonic a steady line judged against the average limit, CISPR 25 limits from memory) as `ni_emi.md`.

## 2. Behaviour worth knowing

The Middlebrook check (filter output impedance below half the converter's input resistance, V²/P) is hard at a low input voltage: the start design (6-15 V, 18 W, about 2 Ω at 6 V) gets a suggestion that meets the emission limits (L_DM 12 µH, L_CM 1 mH, Y capacitors). Until 2026-11-04 its damping (n up to 8, R0 from L_DM alone) could not bring the filter's output impedance below 3 Ω at 1.6 kHz and the tab showed "may oscillate"; with R0 from L_DM + 2·L_LISN (`ni_emi.md` E12) and n up to 32 the suggestion is a 300 µF damping capacitor with 0.74 Ω and the check passes. Such a bulk capacitor across the input is typical practice (an electrolytic whose ESR is the resistor); check its size and ripple rating in the BOM. LTspice (closed loop, 9 V, with this filter and the C1 damper of `sepic_damper.md`): output 12.011 V flat before the step, 0.83 V dip, recovery to 12.02 V, the bus voltage stays within 25 mV.

## 3. Tests

`opd-core`: the CCM switch-node harmonics by hand, the DCM idle level, a quiet DM source, and for both standards the suggested filter meets the margin and the interaction check at both corners (24-48 V). `opd-app`: the tab draws, follows its suggestion to a design without problems (24-48 V), project round trip.
