# LLC LTspice export and report (slice 9, tab 9)

`opd_core::ltspice_llc`, `crates/opd-app/src/llc_report.rs`, `appendix_llc.rs`. Written 2026-11-05. The report and BOM follow the other families' layout. The drawing uses the shared sheet, the input block and the feedback block.

## 1. What the schematics hold
- Input: DC source, LISNs, tab 8's filter, tab 5's input bank.
- Primary: one or two legs of VDMOS FETs fitted to tab 4's part, each on its own behavioural driver and gate resistor; L_R (the leakage and the separate inductor together, with the inductor's AC resistance); C_R (tab 5's parts as one capacitor with their ESR and ESL); L_P = Lm with the primary's AC resistance; the core losses of the transformer and inductor as one resistor across L_P; the node capacitance beyond the FET model's Coss up to tab 2's C_eq.
- Secondary: centre tap or one winding with a four-device rectifier, K = 1; the output bank; the load.
- Open loop: two pulses at the point's operating frequency (with the fed-back losses), half a period apart less the dead time.
- Closed loop: `B_SAW = idtmod(limit(fop + kvco·(comp0 − V(COMP)), fmin, fmax), 0, 1)`, a sawtooth whose rate is the frequency, so COMP rising lowers the frequency; two pulses cut from it with half the dead time at each end. tab 7's amplifier and network behind an ideal isolator, FRA, a load step. `idtmod` needs no special start: a capacitor integrating the frequency has no DC solution and needed `uic`.

## 2. Check in LTspice
Half bridge, centre tap, ETD39 3C94, 360 V, full load, 168.7 kHz, the app's own export (17 s):

| | LTspice | Model |
|---|---|---|
| V(OUT) mean | 23.66 V | 24 V |
| I_r RMS | 2.146 A | 2.156 A |
| I_r peak | 3.25 A | 3.19 A |

V(OUT) is 1.4 % low. The model leaves the dead time out of the tank, which is CONSISTENT with that but not proven. A closed loop trims it with a small frequency change.

Full bridge, centre tap, 360 V, full load, 173.5 kHz (14 s): V(OUT) 23.77 V, I_r 1.420 A RMS (model 1.440 A), 1.978 A peak (2.013 A), output ripple 118 mV p-p (tab 5: 109 mV).

Closed loop, with the input filter left out (below), a shortened run (tset 3 ms, 10 ns steps, FRA replaced by a short: its `delay` must match `tset`), the load stepping between 50 % and 100 %:

| Stage | Setpoint | V(OUT) settled | During the step | COMP, relative to PGND |
|---|---|---|---|---|
| Half bridge, centre tap | 23.90 V | 23.90 V | 23.85-23.95 V sampled | about 1.0 V, within 0.1 V |
| Full bridge, full-bridge rectifier | 23.90 V | 23.91-23.94 V | 23.85-23.95 V sampled | about 1.0 V, within 0.1 V |

So the loop has the right sign, regulates to the divider's setpoint and settles with no sign of oscillation. These are coarse samples of a short run, not a measurement of the margins: the FRA has not been run, so tab 7's crossover and phase margin are not checked in closed loop. What is checked against LTspice is the plant (`design/llc_control.md` section 3).

**The input filter.** The first version of tab 8 suggested a filter that rang in this file, and its check passed it: half bridge, CISPR 32 class B, 5.6 mH with 109 Ω + 1 µF on the 1 µF bank: about 1.25 kHz, the bus by ±11 V, the output by up to ±2 V, growing through 4 ms at full load and decaying at half load. Tab 8 now checks the filter against the stage's input admittance with the loop closed and raises the damping (46 Ω + 4 µF here): the same run settles, the bus ±3 V after each step and ±0.5 V about 2 ms later (`design/llc_emi.md` section 3).

Two more findings from these runs:
- Measured against the 0 V ground, every primary-side signal carries the primary return's common-mode swing through the filter: read `V(COMP,PGND)`, not `V(COMP)`.
- The first full-bridge start values were wrong (the tank's far end held at Vin/2 with the rest at 0), which threw the output to over 400 V; the tank now starts at its mean level.

## 3. Assumptions and limits
- Z1 Tank elements lumped as in tab 3: all the series inductance in L_R, one value at the operating point.
- Z2 K = 1 with no secondary leakage: the secondary's leakage is part of L_R.
- Z3 A synchronous rectifier is drawn as an ideal diode (no forward drop) with the FET's channel resistance: no gate drive, timing, or body-diode conduction, unlike the other families' exports. Tab 4 carries those losses in the budget.
- Z4 Behavioural oscillator with direct frequency control, limited to fmin..fmax; no charge control and no burst mode.
- Z5 Ideal isolator: no optocoupler gain or pole.
- Z6 Time step: 5 ns maximum. The tank's own numbers depend on the step (`design/llc_losses.md` section 3), and the closed-loop file is slow as a result: its full 3 × 5/f_c run takes well over 10 minutes on this machine. Shorten `tset` for a first look.
- Z7 Core losses as one fixed resistor from the clamp voltage: it does not follow the operating point.
- Z8 Winding AC resistances at the point's frequency, one value.
