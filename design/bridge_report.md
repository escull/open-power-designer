# Report, BOM and appendix for the bridge family (tab 9, slice 5)

Code: `opd-app::bridge_report` (status, key results, BOM, HTML report), `opd-app::appendix_bridge` (sections Br1-Br8), `report.rs` (the family
dispatch). Built 2026-11-01 (slice 5, step 9a). The LTspice export is step 9b.

## What tab 9 holds

- **Status** of every tab with its open problems (one row per tab, the problems listed).
- **Key results** at Vin min and max, full load: efficiency, losses, main FET and rectifier junction temperatures, transformer and inductor
  temperatures, the smallest phase margin and the worst conducted emission to the average limit.
- **BOM** (also as CSV next to the project file): input filter parts (tab 8), the input bank, the half bridge's two split capacitors or the
  full bridge's blocking capacitor, the transformer (turns and wire per half-winding), the output inductor (two for a current doubler), the main
  FETs (2 or 4) and their gate resistors, the push-pull's leakage clamp (one per switch, with its voltage and loss), the rectifier devices (2 or 4,
  diodes or synchronous FETs), the output bank, the controller, the sense resistor (current mode), the divider, the compensation and the
  isolated feedback (not designed, H7). Ratings are the stress at the worst full-load corner; a push-pull's switch voltage is the clamped one.
- **HTML report** (print it to PDF from the browser): requirements, the power stage with corner table and plots (currents, switching node),
  transformer and inductor, switches and rectifiers, capacitors, loss budget and temperatures with an efficiency plot, the loop's Bode plots
  and margins, the emission spectrum against the limit, the BOM and the appendix Br1-Br8 (the equations of every tab, with the design notes'
  numbering).

## Checks in code

`bridge_report::tests`: for all nine pairings the report is complete HTML, has its six plots and the appendix; the
BOM holds the right counts (main FETs 2 or 4, rectifiers 2 or 4, one or two inductors, the clamp only in the push-pull, split capacitors only in
the half bridge, the blocking capacitor only in the full bridge) and the CSV has one line per part; with the core library the transformer and
output inductor are in the report and the BOM (`OPD_REPORT_OUT=<dir>` keeps the reports); tab 9 draws headless.
