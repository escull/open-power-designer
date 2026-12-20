# PFC report (slice 4, tab 9, part 1)

`opd-app::pfc_report`, appendix `appendix_pfc.rs`. Same layout as the buck family's report (`ni_report.rs`): status and
open problems of tabs 1-8, key results per line end, the BOM (screen, CSV) and one self-contained HTML report with SVG
plots and the appendix (sections P1-P8, taken from `pfc_*.md`). No reference design exists for the PFC.

## Assumptions (for the manual)
- R1 Key results and the report use the budget of tab 6 at both ends of the line range, full load, with the losses fed
  back when that switch is on (same cache as the tab).
- R2 The BOM lists the filter (both stages when the second is on), bridge, film capacitor, inductor of tab 3, FET with its
  gate resistor, boost diode, bus bank, controller, sense resistor, divider and the two compensators. Ratings are the
  stresses with the tabs' derating; resistors at twice their loss; the bridge and film capacitor at the line peak / derating.
- R3 Not in the BOM: fuse, inrush limiter, controller supply and start-up parts, snubbers. The sense-resistor loss is shown
  on tab 7 and counted in the tab 6 budget (P9 of `pfc_losses.md`).
- R3a The load step (tab 7's sliders, 50 % to 100 % by default) is a short table in section 7: dip, overshoot, recovery.
- R4 The report plots: inductor current over half a line cycle at low line, efficiency against line, current and voltage
  loop Bode plots (voltage loop at full load), emissions at high line against the average limit.

## Next
The LTspice export (part 2) is done: `pfc_ltspice.md`. Open: start-up in the report (not modelled).
