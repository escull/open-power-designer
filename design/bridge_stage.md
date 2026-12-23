# Hard-switched isolated bridges: power stage (slice 5, step 2a)

Code: `opd-core::bridge` (model). Built 2026-11-01. Own model. Maintainer's choices 2026-11-01: push-pull, half bridge and full bridge;
centre-tapped, full-bridge rectifier AND current doubler secondaries, with flux balance, half-bridge capacitors, push-pull off-state
spike and dead time.

## 1. What it does

Three primaries (the transformer is driven by alternating pulses of `t_on`, with a zero-voltage interval of T/2 − t_on after each) and
three secondaries (nine combinations), one output. At an operating point (Vin, load) the model gives the current of every part (min, max,
average, RMS), the switch and rectifier voltages, the magnetising current, the input and output capacitor currents, the flux-balance
numbers and the losses of the rectifier drops. Waveforms are built from straight pieces over one period and summarised exactly
(`pieces`); the cut points come from the unit's times. T = 1 / f_sw of one switch.

## 2. Assumptions (for the manual)

- B1 Ideal apart from the rectifier diode drop V_f: no switch, winding or inductor resistance, no leakage in the waveforms, no
  snubbers. The input voltage across the primary during a pulse is V_p = Vin (push-pull, full bridge) or Vin/2 (half bridge).
- B2 n = N1/N2 with N2 = ONE half of the centre-tapped secondary (centre tap) or the WHOLE secondary (full-bridge rectifier and current
  doubler). V_sec = V_p/n is the voltage across the conducting section.
- B3 The output side is a buck unit (a pulse is the buck's on-time):
  centre tap: unit period T/2, current Io, V' = V_sec − V_f, freewheel drop V_f, one inductor at 2·f_sw;
  full-bridge rectifier: unit period T/2, current Io, V' = V_sec − 2·V_f, freewheel drop 2·V_f (two diodes in series in both
  states), one inductor at 2·f_sw;
  current doubler: unit period T, current Io/2, V' = V_sec − V_f, freewheel drop V_f, two inductors at f_sw, half a period apart, each
  with the unit's ripple target (B7). The unit duty is t_on/T_unit; the duty per switch `t_on/T` is at most one half in every case.
- B4 Magnetising current: i_m swings linearly −I_m/2 … +I_m/2 over a pulse (I_m = V_p·t_on/Lm peak to peak) and is held
  between pulses (the secondary, shorted by the rectifiers, carries n·i_m while the primary is open). Net secondary ampere-turn current w:
  the energising inductor's current in a pulse, n·i_m between pulses. Primary current = w/n + i_m during a pulse, 0 otherwise. Diode
  currents follow: centre tap and full-bridge rectifier: the conducting half's diode carries i_L in its pulse and (i_L + n·i_m)/2 between
  pulses (its pair mate (i_L − n·i_m)/2); current doubler: the diode that returns both inductors' current carries i_L1 + i_L2 in a pulse
  and i_L2 + n·i_m between pulses. In the full-bridge rectifier the four diodes are two identical pairs.
- B5 Discontinuous mode (changed 2026-11-26, finding 52): for the centre-tap and full-bridge-rectifier stages the output side is solved
  with the magnetising current in it (`bridge::mag_half`), no longer as a plain buck whose inductor current dies to zero. Referred to
  the secondary (m = n * i_m, L_m' = Lm / n^2): in the zero-voltage interval both diodes carry (i + m)/2 and (i - m)/2 while the
  inductor current i >= m; when i falls to m the second diode stops and the single loop forces i = m, so the magnetising inductance and
  the output inductor discharge together in series, at b / (L + L_m'): the magnetising energy goes to the output. If the pulse ends
  with i below m the two loops merge at once, conserving the flux linkage, i = (L i + L_m' m) / (L + L_m'). The state at the start
  of the next pulse is (x, -x), x = the current the interval ends with (x_end(x) - x falls with x, one bisection). The pulse is then
  solved for the load current (bisection on t_on). Only where the plain unit is discontinuous (the continuous mode is unchanged; the
  current doubler keeps the plain unit, and so does the phase-shifted bridge, whose primary freewheels through Lk). Checked against
  LTspice at 10 % load (walk-through half bridge 100-200 V, 12 V / 4 A, 598 uH, 17.54 uH): the plain unit's duty 14.2 % read 24.7 %
  high at 200 V; this model's 10.98 % reads +2.8 % (the sheet's switch edges on a 1.1 us pulse); push-pull +18.5 % -> +2.8 %, full bridge
  +27.0 % -> +5.2 %. Test `magnetising_energy_shortens_the_discontinuous_pulse`. Also used (2026-11-26, same day) where the plain unit is continuous but its lowest current is below the magnetising peak: the loops merge,
  the point stays flagged invalid (B8), and LTspice at 10 % load and low line reads +0.3 % / 0.0 % / -3.1 % (half bridge, push-pull, full bridge;
  +13 % before). Not covered: the current doubler, loads below 10 %. Previous text: "the diode that would go negative carries nothing
  The pulse starts at its physical −I_m/2 + i_L/n.
- B6 Starting maximum duty per switch for the turns-ratio suggestion: 0.45 (push-pull, full bridge), 0.42 (half bridge) (GUESS).
  n suggestion: n = c·D_max·(V_p/Vin)·Vin,min/(Vout + V_f,unit) with c = 2 for centre
  tap and full-bridge rectifier, 1 for the doubler (its unit is a whole period).
- B7 Suggested L: the buck rule on the unit (`nonisolated::suggest_l`) at Vin max, ripple target of the unit current: for the
  doubler each inductor's own ripple against Io/2. The output capacitor sees the sum of the two inductors' currents, which partly
  cancels (interleaving): computed from the waveforms, not from the buck formula.
- B8 Invalid point (`mag_ok` false): a diode current that would be negative in the zero-voltage interval (the magnetising current too
  large for the load current), or a pulse longer than half a period. Continuous mode checks the whole interval, discontinuous mode only
  its start. Suggested Lm keeps the magnetising current at 10 % of the reflected pulse current.
  Suggested Lm = n²·(Vout + V_f,unit)·T_unit / (k_m·I_unit): independent of Vin.
- B9 Dead time: both switches of a pair are off during the zero-voltage interval, so T/2 − t_on must hold the dead time:
  `dead_margin = T/2 − t_on − t_dead` (negative = shoot-through risk). The dead time does not shorten the pulse here (GUESS: the
  controller's pulse is the one that reaches the transformer).
- B10 Switch off-state voltage: push-pull 2·Vin plus the unclamped turn-off spike I_off·√(L_leak/C_node) (I_off = the switch's peak
  current; worst case, an RC clamp or snubber lowers it: tab 4); half and full bridge Vin plus a body-diode drop, because the opposite
  switch's body diode clamps the leakage energy to the rail. The leakage inductance is NOT in the waveforms (B1).
- B11 Flux balance: a relative mismatch δ between the two pulse widths (volt-seconds) puts a DC voltage V_dc = V_p·δ·t_on/T across the
  primary loop. Without a blocking capacitor the DC bias current is I_dc = V_dc/R_loop (push-pull always; full bridge without a series
  capacitor); the magnetising peak becomes I_m/2 + I_dc (`i_mag_peak`, to be compared with the core in tab 3). Current-mode control
  would remove it in the real push-pull; not modelled.
- B12 Blocking capacitors: the half bridge's split capacitors (each C_split) always block the DC (the mid-point takes V_dc) and the
  mid-point ripple is the pulse's average current × t_on / (2·C_split); the full bridge's optional series capacitor C_block takes V_dc and
  its ripple is the pulse's average current × t_on / C_block. The push-pull has none.
- B13 Input current: push-pull and full bridge draw |i_p| from the source node in both pulses, the half bridge only its upper switch's
  current (the capacitors carry the rest). The input capacitor current is the node current less its average; the source current is the
  average (+ fed-back losses drawn from the source, as the forward). 
- B14 Rectifier loss = V_f × the sum of the diodes' average currents (centre tap V_f·Io, full-bridge rectifier 2·V_f·Io, doubler by its
  waveforms). Fed-back losses (tab 6) enter the unit as an equivalent drop on the inductor path, split between the doubler's two units.

## 3. Not tabulated
A half-bridge voltage across the diode inductor is not tabulated here (the unit gives it).

## 4. Tests
`bridge.rs`: energy balance of all nine pairings at both ends of the range, CCM and DCM (source power = output + diode drops within
0.2 %), diode averages carry the load, the suggestion reaches the maximum duty for every pairing, switch voltages, flux balance with and
without blocking capacitors, the invalid state, the dead-time margin.

## 5. Tab 2 (step 2b, 2026-11-01)
Code: `opd-app::stage_bridge_tab` (tab 2), `Topology::PushPull / HalfBridge / FullBridge` with `Family::Bridge`, `BridgeDesign` saved in the
project (`project.bridge`). The tab: secondary type, turns ratio, Lm (with its magnetising-current target), L, a collapsed "bridge details"
group (dead time, leakage, node capacitance, body drop, pulse mismatch, loop resistance, split / blocking capacitor), corner table (duty,
dead margin, switch voltage and current, I_m, DC bias, the lowest load down to which the point is valid), operating-point sliders, parts
table, summary and the waveforms (`bridge::trace`: output inductor(s), primary, rectifier diode over two periods). Problems: a secondary that
cannot reach the output (duty 0) or needs a pulse of half a period or more, dead margin below 0, the magnetising current too large for the
load current (the lowest valid load above 50 %, `bridge::min_valid_load` steps the load down by 10 % until the
first failure), duty above the tab 1 maximum, a DC bias above half the magnetising peak. Tab 1 asks for the max duty per switch and the output
inductor ripple; tabs 3-9 say "not built yet" and stay NotStarted. Found on the way: the forward tab 2 accepted a duty of 0 (a secondary that cannot
reach the output) as fine; it now reports it like the bridge tab.

## 6. Next
Step 3 DONE 2026-11-01: tab 3 (`design/bridge_transformer.md`). Step 4 DONE 2026-11-01: tab 4 (`design/bridge_switching.md`). Step 5 DONE 2026-11-01: tab 5 (`design/bridge_capacitors.md`). Step 6 DONE 2026-11-01: tab 6 (`design/bridge_losses.md`). Step 7 DONE 2026-11-01: tab 7 (`design/bridge_control.md`). Step 8 DONE 2026-11-01: tab 8 (`design/bridge_emi.md`). Next: tab 9 (report, LTspice export).
Step 9b DONE 2026-11-01: LTspice export (`design/bridge_ltspice.md`, S1-S9). The bridge slice is complete.

- B5b (2026-11-26, finding 53) The current doubler's discontinuous output stage with the magnetising current: `bridge::dbl_half` / `dbl_solve`. States i1, i2, m (secondary-referred); diodes i_D1 = i1 + m and i_D2 = i2 - m between the pulses (D2 carries i1 + i2 in the pulse that energises L1). After the pulse the idle inductor is below m: D2 stops, L2 and the winding merge (i2 = m = j = (L i2 + Lm' m) / (L + Lm')) and discharge in series at b / (L + Lm'), L1 freewheels at b / L, until i1 + m = 0 (both diodes off, i1 = -m, i2 = m constant). The half period maps to the next with the inductors swapped and m reversed: start state (x, -x, -x) (x = K / 2, K = ((Vs - b) t_on - b tau) / (L + Lm'), tau = t_on sigma / rho) or (x, y, -x), with the mean output current by closed form and the pulse by bisection below the pulse where each inductor's volt-seconds balance over the whole period (t_on = b T / Vs). Not solved: the regime where both diodes conduct first (the idle inductor still above m at the pulse's end): the plain unit stands. The energy lost at the merge is added to the input power. Checked against a time-stepped circuit (test `doubler_closed_forms_match_the_stepped_circuit`); against LTspice at 10 % load it agrees to 1-4 % (+2.6 / -1.1 % full bridge, +4.3 / -1.6 % push-pull, 375 / 100 V) when the sheet's switch-node capacitance is cut so that the commutation time is negligible; with the sheet's own capacitance the pulse is lengthened by the node swing (about 0.5 us at 375 V on 0.1-0.2 A of primary current) and the sheet reads +20 to +125 %, which the stage does not model (finding 54).

