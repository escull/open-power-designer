# PFC losses and thermal (slice 4, tab 6)

`opd-core::pfc_budget`, app `pfc_losses_tab.rs`. Same shape as the buck family's tab 6 (`design/ni_losses.md`), one operating
point per line voltage (full load). 

## Assumptions (for the manual)
- P1 The budget at a line voltage is the sum of the tab 3 inductor (core + copper from its own model: ferrite, powder or part),
  the tab 4 FET / boost diode / bridge / gate drive, and the tab 5 bus capacitor ESR loss. Tabs 4 and 5 use the stage's used L
  (tab 2); so does the budget, so one pass on the ideal stage equals their sum.
- P2 Feedback: the stage carries `Spec::p_loss` = everything except the bridge (its drop is already in the rectified line
  voltage), the gate drive (own supply) and the diode's V_F·Iout (already in `Spec::p_stage`). Fixed-point passes from the ideal
  stage until the carried and the found loss agree to 1e-6·Pout (a few passes: losses are per cent of Pout). Losses enter as
  extra stage power, so the line current grows slightly; the inductor, FET, diode and capacitor models are re-run with it.
- P3 Efficiency = Pout / (Pout + all losses, gate drive and bridge included). Check: line power = Pout + losses − gate drive.
- P4 Tabs 2-5 keep the ideal stage (no `p_loss`); only this tab feeds back (one value per line voltage would be needed
  otherwise). The effect on the currents is the loss share, 1-3 %. A per-line table like the buck family's is open.
- P5 Junction temperatures from the thermal paths (shared with the other topologies' settings: free air, heatsink, cold wall);
  boost diode uses the first rectifier path. The inductor's temperature is its own model's.
- P6 Ambient = the inductor's (tab 3) when there is one, else the thermal setting. Starting thermal values are guesses
  (30 K/W free air, 125 °C).
- P7 Not included: input filter and fuse, inrush limiter, controller supply, PCB copper, connectors, snubbers.
- P8 Problems: FET or diode over its Tj limit, inductor over its limit or without thermal equilibrium, losses that do not
  settle, at both line ends, full load. The bridge has no thermal model.
- P9 The tab 7 current-sense resistor (bridge return) adds R_s·I_in,rms² at each line voltage (own group "Current sense"); the line supplies it like the other cell losses, so it is in the feedback balance (P2).

## Tests
`pfc_budget.rs`: one pass = tab 4 + tab 5 sums, part losses counted, feedback settles and the line power balances (with and
without a part, three line voltages), low line loses more, hot parts flagged. App: tab draws headless.

## Next
Tab 7 control: done, see `pfc_control.md`. Next 8 EMI, 9 report + LTspice.
