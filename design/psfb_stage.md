# Phase-shifted full bridge: power stage (slice 8, step 2)

Code: `opd-core::psfb` (the stage on top of `opd-core::bridge`'s output side), LTspice
bench in this note's section 4. Own derivation; the sheet is only a check of the nominal numbers.

## 1. What the converter does (own derivation, LTspice-confirmed)

Two legs: the *leading* leg A (Q1 high, Q2 low) and the *lagging* leg B (Q3, Q4), the transformer between their mid-points through the series inductance Lk (the
transformer's leakage plus any resonant inductor, referred to the primary). Each leg's two FETs alternate at 50 % less the dead time; leg B is delayed by the phase
shift. Per half period H = T/2 (frame: t = 0 at the lagging leg's transition, the polarity of the transformer alternates each half):

| interval | what happens | primary voltage | primary current |
|---|---|---|---|
| commutation, 0 … t_c | the primary current reverses through Lk under the full input voltage while the secondary rectifiers hand over (D_b → D_a); the secondary voltage is zero | +V_in across Lk | linear from −(i_L,0/n + I_m/2) to +(i_L,valley/n − I_m/2) |
| power, t_c … t_pw | the secondary conducts: the output inductor sees V_in/n − V_o | +V_in | i_L/n + i_m, i_m rising −I_m/2 … +I_m/2 |
| freewheel, t_pw … H | the bridge is shorted by Q2+Q4 (or Q1+Q3); D_a alone still carries the whole inductor current, V_p ≈ 0 | 0 | i_L/n + I_m/2 (slowly decaying: the inductor falls at −V_o/L) |

(LTspice: the freewheel primary current follows i_L/n + I_m/2, D1 alone carrying i_L, D2 off; at the lagging leg's transition the current reverses within about
t_c and D1 hands over to D2.) Facts used by the model:

- P1 Effective duty. The output inductor's volt-seconds fix the secondary pulse t_eff (the output side is the bridge family's buck unit at V_sec = V_in/n): D_eff = 2·t_eff/T,
  from the output voltage, as for the hard-switched bridge. The power interval of the primary is longer by the commutation: **t_pw = t_eff + t_c**, so the bridge must be
  driven with the phase shift T/2 − t_pw (not T/2 − t_eff): the *duty loss* ΔD = 2·t_c/T.
- P2 Commutation time. During it the primary current reverses by Δi = (i_L(0) + i_L(H)) / n where the inductor current at its start is the valley plus what the output
  inductor fell during t_c: Δi = (2·valley + s·t_c)/n, s = (V_o + V_f)/L_out. Lk·Δi = V_in·t_c gives t_c = 2·Lk·valley/(n·V_in − Lk·s) (≈ 2·Lk·I_o/(n·V_in), the textbook
  ΔD = 4·Lk·I_o/(n·V_in·T)). The magnetising current cancels in Δi. LTspice (Lk 20 µH, 400 V, 50 A, n 24): ≈ 190 ns predicted, the current reversal measured over about
  0.2 µs.
- P3 Magnetising current. I_m = k·V_in·t_eff/Lm peak to peak (the voltage across Lm is k·V_in while the secondary conducts, P11); constant during the freewheel and the commutation.
- P4 Rectifier currents (centre tap, full-bridge rectifier). Each diode (pair) conducts one half period plus a commutation: ramps up 0 → valley in t_c, follows i_L, ramps down
  to 0 in the next commutation: the same as the hard-switched bridge's diode in the pulse, but it also carries the freewheel current alone (the hard-switched model shares it
  between both halves).
- P5 FET currents. Each FET conducts one half period; the four have the same RMS (each carries one half period of the primary current). Turn-off currents: the leading leg
  turns off at the end of the power interval with I_lead = i_L,peak/n + I_m/2, the lagging leg at the end of the freewheel with I_lag = (valley + s·t_c)/n + I_m/2 (it falls with
  the inductor current, so it is smaller and falls with the load).
- P6 Source current: the primary current from the start of the commutation to the end of the power interval, zero in the freewheel. Input capacitor RMS about its average.

## 2. Zero-voltage switching (own derivation, LTspice-checked)

A leg transition charges one Coss and discharges the other (c_tot = 2·C_eq, C_eq the effective Coss of one FET plus stray). With series inductance L and current I at the switching
instant the node voltage is v(t) = I·Z0·sin(ωt), Z0 = √(L/c_tot), ω = 1/√(L·c_tot): ZVS needs I·Z0 ≥ V_in (the energy ½L·I² ≥ ½·c_tot·V_in²) and the transition time
t_tr = asin(V_in/(I·Z0))/ω must fit in the dead time. With a very large L the same formula gives t_tr = c_tot·V_in/I.

- Leading leg: L = Lk + n²·L_out (the output inductor, reflected, is in the loop through the conducting rectifier): large energy, ZVS down to a few % load.
- Lagging leg: the conducting rectifier clamps the transformer, so only Lk carries the energy: L = Lk, I = I_lag. This is the leg that loses ZVS at light load, and a bigger
  Lk (more duty loss) or a larger magnetising current (smaller Lm) buys range.
- When ZVS fails the node reaches only v_pk = I·Z0 (or v(t_dead)) and the FET turns on with V_ds = V_in − v: the switching tab charges ½·C·V_ds² per turn-on.
LTspice (400 V, 50 A, Lk 20 µH, C_eq 350 pF, dead time 150 ns): the lagging node rises 0 → 400 V in about 130 ns (model: 111 ns plus the gate and the sampling) and the lagging FET
turns on at V_ds ≈ 0; with Lk = 3.7 µH (5× too little for 50 A) it does not (about 180 V left at the end of the dead time).

## 3. Limits and what is not modelled (assumptions)
- P7 CCM of the output inductor is the normal case; DCM (valley 0) is handled as t_c = 0 with the inductor current zero in the tail (the magnetising current only), no ringing.
- P8 Ideal rectifiers and switches except the drops of the bridge model; the secondary leakage is included in Lk (referred), the secondary ringing and its clamp are not
  modelled; the current doubler secondary is not in this first version (centre tap and full-bridge rectifier are).
- P9 C_eq is a single effective capacitance (a nonlinear Coss would use its charge-equivalent value at V_in: GUESS-level input from the FET data).
- P10 Duty limit: the phase shift must be ≥ 0 (t_pw ≤ H) and the dead time fits in what is left; otherwise the point is flagged.
- P11 (added 2026-11-06) Lk carries the magnetising current too, so Lk and Lm divide the primary voltage, and Lk‖Lm sits in series with the output inductor, in the freewheel as well (the primary then stays slightly positive and the second rectifier stays off, as section 1's LTspice says). So the output side is a buck at **V_sec = k·V_in/n, k = Lm/(Lm + Lk)**, with **L + k·Lk/n²**, in CCM and DCM. P3's I_m uses k·V_in, and the transformer's volt-seconds are k·V_in·t_eff (the primary is clamped through the commutation). The rectifier's reverse voltage keeps the undivided V_in. CONFIRMED in LTspice on 360-420 V → 48 V / 20 A, 200 kHz, Lk 12.3 µH, Lm 108 µH (k = 0.898), open loop at the app's duty: 47.83 V (Vin max) and 47.68 V (Vin min) at full load, 46.55 V at 10 %; before this a like stage (Lk 13.4 µH, Lm 113 µH, k = 0.894) gave 43.66 V, 43.57 V and 41 V (`design/hardening.md`). The earlier checks had Lk/Lm at 2.5 % or less, too small to show it. Current doubler: same formula, not simulated at a high Lk/Lm (GUESS for that secondary). `suggest_lm_for_zvs` now walks down from the top: at the far end of its range the divider puts the output out of reach.

## 4. LTspice bench
The bench of this note (4 ideal switches + Coss + body diodes, Lk in series, centre-tapped secondary through coupled inductors K = 0.99999, 12 V / 50 A, 100 kHz, n = 24, Lm 780 µH)
was run with Lk = 3.7 µH and 20 µH; waveforms read with a small raw-file reader (period means are meaningless for AC currents: read the dump).

## 5. Model against the LTspice bench (2026-11-04)
Bench: 400 V in, V_out 11.65 V, centre tap, n 24, Lm 780 µH, L_out 2.1 µH, Lk 20 µH, C_eq 350 pF, dead time 150 ns, 100 kHz (the model fed the simulation's own output voltage and current).

| | LTspice | model |
|---|---|---|
| 48.6 A: inductor min / max | 44.43 / 52.80 A | 44.58 / 52.58 A |
| primary RMS / peak | 2.313 A / 3.26 A | 2.335 A / 3.11 A |
| rectifier diode RMS / average | 34.17 / 24.27 A | 34.20 / 24.29 A |
| commutation (current reversal, rectifier hand-over) | about 190–200 ns | 188 ns |
| lagging leg: node swing / turn-on | 0 → 400 V in about 130 ns, ZVS | 117 ns, ZVS (79.8 µJ against 56 µJ needed) |
| 9.9 A (about 20 % load): inductor min / max | 5.91 / 13.70 A | 5.72 / 13.72 A |
| 9.9 A: primary RMS | 0.929 A | 0.947 A |
| 9.9 A: lagging node when its FET turns on | about 193 V (hard turn-on) | 188 V (energy 13.6 µJ against 56 µJ: no ZVS, V_ds on 212 V) |
The leading leg keeps ZVS at both points in the simulation; the model flags it only at the light point because its transition (189 ns) is longer than the 150 ns dead time. The sim's phase
shift (gating delay 1.1 µs) against the model's 1.21 µs: the model's value is the delay of the *power interval*; the difference is the leading leg's transition time and the dead time (the
gating of the real controller would be tuned by the loop).

## 6. In the app (slice 8, step 3, 2026-11-05)
The phase-shifted bridge is a fourth `bridge::Variant` (`PhaseShifted`), so the nine bridge-family tabs serve it; `bridge::core` hands the point to `psfb::bridge_point`, which takes the full bridge's
point and replaces the currents, the pulse timing and `mag_ok` and attaches the PSFB numbers (`Point::ps`). `l_leak` is Lk, `c_node` the effective Coss C_eq, `lm` the magnetising inductance.
- Tab 1: max duty is the duty per switch of the primary's power interval (the phase-shift duty of the half period is twice it).
- Tab 2: n from `psfb::suggest_n` (commutation included, so lower than the hard-switched rule); Lk from `suggest_lk_capped` (energy for the lagging leg at the chosen load, with 30 % margin, within a
  10 % duty-loss budget); where the budget caps Lk, Lm is lowered by `suggest_lm_for_zvs` (magnetising current adds to the lagging leg's current). Corners table with duty loss, phase shift and the
  load down to which each leg keeps ZVS; problems when a leg misses the target or the phase shift is negative. The hard-switched bridge's limit on the magnetising current does not apply (it circulates in the
  shorted primary). Secondary: centre tap or full-bridge rectifier (the doubler is coerced to the centre tap).
- Tab 4: per-leg turn-off currents; a leg with ZVS turns on lossless, one without pays ½·V_ds·I·t_rise·f plus ½·Coss·V_ds²·f at what is left of the drain voltage (GUESS: the transition current as the overlap current).
  Turn-off: the node capacitance takes the current as the channel closes, so the capacitive overlap of `switching::turn_off_energy`, not ½·V·I·t_fall (2026-11-05, `design/bridge_switching.md` Y7).
  The FET's Coss is not yet fed back into C_eq (tab 2's value is the user's).
- Tab 9, LTspice: leg B (lagging) follows the clock PH, leg A (leading) toggles when each power pulse ends (XA = PH xor pulse, 20 ns glitch hold), dead time `tdead` delays each turn-on, Lk is `L_LK` in series
  with the primary. Open loop (Vin 48 V, 12 V / 20 A, Lk 0.26 µH, diode rectifiers): V(OUT) settles to 12.06 V against the 12 V target. Closed loop (peak-current-mode controller, the pulse width is the
  power interval): regulates 12.00 V, a 10 A → 20 A load step dips to 11.58 V and recovers.
- Not done: on-screen review (a screen capture on 2026-11-05 returned blank windows even for known-good projects: not looked at), a synchronous-rectifier LTspice run.

## 7. Gaps closed after step 3 (2026-11-05)
- Control (tab 7): the commutation through Lk takes ΔV = 4·Lk·f_sw·I_o/n² off the output, growing with the load current: a non-dissipative series resistance R_lk = 4·Lk·f_sw/n² (derivation: ΔD = 2·t_c/T with
  t_c ≈ 2·Lk·I_o/(n·V_in), times V_in/n). `bridge_control::plant` adds it to the loss resistance (`lk_resistance`); in voltage mode a larger Lk lowers the low-frequency gain (test). The LTspice loop contains Lk itself.
- EMI (tab 8): the noise node is a leg mid-point, a 50 % square wave between the rails (the two legs differ only in phase); zero-voltage edges are slower than hard ones, so the edge envelope uses the
  resonant transition time of the faster zero-voltage leg (test: harmonics fall below the hard-switched bridge's). The DM input current is the primary current from the start of the commutation to the end of the
  power interval (`psfb::input_trace`, also used for the input bank; its average equals the source current to 1 %).
  a resonant inductor; the Lk hint says so.

## 8. Current doubler secondary (2026-11-05)
One secondary winding, two rectifiers, two output inductors L1, L2 (each Iout/2 on average, ripple at f_sw, half a period apart). Same stage model with these changes (`psfb::Wave`: `period`, `doubler`, `il_tot`, `iw`):
- The winding current is the charging inductor's: i_w = i_L1 in the power interval (L2 in the next half), freewheeling with i_w following i_L1 (the winding is clamped by the on rectifier, ampere-turn balance as for the centre tap).
  The primary current is i_w/n + i_m, so with the doubler's turns ratio (half the centre tap's for the same output) it equals the centre-tapped stage's primary current.
- The inductor that charges keeps falling through the other half, so at the start of the commutation it is above its valley: Lk·Δi = V_in·t_c with Δi = (valley + a0 + s·t_c)/n, a0 = peak − s·(h − t_eff) (the valley for a centre tap,
  where this reduces to 2·valley). Test: with the same Lk the commutation is within 15 % of the centre-tapped stage's.
- Each rectifier carries the SUM of both inductors for its half period plus the commutation ramps (the other one is off): the same shape as the centre tap's diode, average Iout/2 (test).
- ZVS: the leading leg's inductance is Lk + n²·L of ONE inductor (only the charging inductor is coupled through the winding), the lagging leg's Lk.
- Control: the duty loss acts as Lk·f_sw/n² (with the doubler's n), a quarter of the centre tap's 4·Lk·f_sw/n² formula's coefficient.
- LTspice (48 V, 12 V / 20 A, diode rectifiers, no change to the export's gating): open loop 11.85 V against 12 V (the centre tap gave 12.06: GUESS, the gating delay versus the model's power interval and the two inductors' unequal average
  currents, 10.5 A and 9.2 A), winding peak equals the charging inductor's peak as modelled; closed loop 12.00 V, a 10 A to 20 A load step dips to 11.2 V and recovers.

## 9. Synchronous rectifiers (2026-11-05; corrects section 7)
Section 7 argued that with synchronous rectifiers the freewheel would not share (ampere-turn balance with a constant primary current). The LTspice run showed otherwise: with both devices on
the winding is shorted through low resistances, and the circulating current decays with the time constant Lk/R_loop (at the 48 V test design about 3.3 µs against a freewheel of 1 µs: the primary
current fell from 8.9 to 6.3 A while the other device took up to 3.6 A of the 19 A). The model (`psfb::Wave`, `bridge::Spec::r_fw`):
- Diode rectifiers (`r_fw = None`): the winding current follows the inductor in the freewheel, the other rectifier stays off (unchanged, section 1).
- Synchronous (`r_fw = Some(R)`, from tab 4's hot R_DS(on): 2 bridge FETs + n²·(one rectifier path for the centre tap and full-bridge rectifier, both for the doubler)): g(x) = g0·exp(−(x − t_pw)/τ), τ = Lk/R,
  g0 the charging inductor's current at the end of the power interval; the primary current is g/n + i_m. The rectifiers split the freewheel as (i_L ± g)/2 (centre tap, full-bridge rectifier) or
  (i_other + g, i_charging − g) (doubler); the commutation uses g at the end of the freewheel (Lk·Δi = V_in·t_c solved by iteration, which also replaces the old closed form for diodes: same equation).
  R = 0 holds the winding current (small reverse conduction in the other device), a large R shares evenly.
- LTspice (48 V, 12 V / 20 A, QMAIN / QREC fitted parts, Lk 0.52 µH / 0.45 µH): centre tap: rectifier RMS 13.73 A against 13.84 A scaled to the simulation's load, primary RMS 8.48 against 8.61 A (+1.6 %);
  doubler: rectifier 13.30-13.44 against 13.64 A, primary 8.24 against 8.67 A (+5 %: the simulation's decay is faster than the nominal resistances predict, time constant about 3.3 µs against 5 µs; the fitted
  VDMOS models probably conduct with more than the nominal R_DS(on): not checked). Closed loops regulate 12.00 V with a 10 A to 20 A step (dip 11.57 V centre tap, 11.2 V doubler).
- Open: the rectifier gating in the export keeps both devices on in the freewheel (as simulated); a controller that turns the other device off after a delay would behave like the diode case.

## 10. Screen review by text (2026-11-05)
Pixel captures of the app came back blank: the Windows lock screen (`LockApp`) was running, so nothing renders. Instead the ignored test `bridge_report::tests::psfb_screen_text` draws each tab headless and writes the text
the shapes would show (`OPD_SCREEN_PROJECT=<file.opd> OPD_SCREEN_OUT=<dir> cargo test psfb_screen_text -- --ignored`; the project from `write_psfb_project`, a 1.2 kW 380-420 V → 12 V / 100 A design). What it found and what was done:
- Tab 3 as built had Lm 23 mH (ungapped) against the 495 µH tab 2 designs for: the lagging leg then keeps ZVS only down to 67 % load against the 40 % target, silently (every later tab uses the as-built Lm). Now: the
  suggested gap is the one that gives tab 2's Lm (3.69 mm here; "Follow suggestions" applies it, a button sets it), and a tab 3 problem names the as-built Lm, the lagging-leg ZVS range and the gap.
- Wrong or generic wording for this topology: the stage footnote ("the leakage inductance is only in the switch voltage"), "Pulse / zero-voltage interval" (now power interval / freewheel), tab 4's "V_DS at turn-on (the rail, hard switching)" and
  "not modelled: zero-voltage switching", tab 5's note on leakage current steps, tab 7's model note (now mentions R_lk), tab 8's note (soft edges), the report (power-stage table showed "dead margin" and "leakage"): all made specific.
- Report: Lk and C_eq labelled as such, phase shift with duty loss, a ZVS table per leg, the transformer's leakage estimate, and a BOM line for the resonant inductor (Lk less the estimated leakage).
- A rounding-level negative minimum in the rectifier current showed as "-0.000 pA": clamped.
Not a bug but a fixture limit: the test design's ETD44 core, 3 mm solid wire and made-up 250 V FET / 100 V Schottky parts run hot and over their ratings (the tabs say so).
Still not seen as pixels (layout, colours, plot appearance).
