# SEPIC: power stage (slice 6, step 2)

Code: `opd-core::sepic` (model). Built 2026-11-03. Own model. Maintainer's choice 2026-11-02: SEPIC first (Cuk and Zeta later),
coupled and separate inductors.

## 1. What it does

One output, one switch to ground, one diode into the output capacitor; L1 from the source to the switch node, the coupling capacitor C1 from the
switch node to the diode node, L2 from the diode node to ground. At an operating point (V_in, load) the model gives the currents of both inductors,
the switch, the diode, C1, and the input and output capacitors (min, max, average, RMS), C1's ripple voltage, the off-state voltages, the powers, the
right-half-plane zero and C1's series resonance. Waveforms are straight pieces over one period, summarised exactly (`nonisolated::summary`).

## 2. Assumptions (for the manual)

- E1 Ideal apart from the diode drop V_f: no switch, inductor, capacitor or wiring resistance; C1 large enough that its voltage is V_in plus a small ripple;
  the output voltage constant. V_o' = V_out + V_f.
- E2 Sign conventions: i1 flows from the source into the switch node; i2 flows from ground up through L2 into the diode node (both positive in CCM). With the
  switch on, i1 and i2 both flow through the switch; with the switch off both flow through the diode.
- E3 Voltages: L1 and L2 see V_in during the on-time and −V_o' during the off-time. CCM: D = V_o'/(V_o' + V_in). Ripples Δi1 = V_in·t_on/l1,
  Δi2 = V_in·t_on/l2 (peak to peak), averages I_in = V_o'·I_o/V_in and I_o. The lowest values are the average minus Δ·(t_on + t_off)/(2T), which is
  half the ripple in CCM.
- E4 Discontinuous mode: the diode current i1 + i2 reaches zero before the period ends; in the rest of the period both inductors hold their current and
  i1 = −i2 (KCL at the diode node). Charge balance on the output capacitor: I_o = t_off·(Δi1 + Δi2)/(2T) with t_off = t_on·V_in/V_o' (volt-second balance of
  L1) gives t_on = √(2·I_o·(l1∥l2)·V_o'/f)/V_in. "L2 minimum = −L1 minimum" is the physics: the test `balances` checks i1 = −i2 at the start of the on-time.
- E5 Mode test: CCM when t_on + t_off ≥ T with the DCM times, which is the same as the diode current staying above zero at the end of the off-time
  (I_in + I_o ≥ (Δi1 + Δi2)/2 at the CCM duty); a test checks this boundary against the second form and that the mode changes at most once as the load rises.
- E6 Coupled windings: two windings of equal self-inductance L_w on one core, coupling k. Both windings see the same voltage at every instant (E3), so
  their ripples are equal and the voltage across the leakage is zero: each winding's current ripple is V·t/(L_w·(1 + k)). The ripple inductance is
  l = L_w·(1 + k): 2·L_w for k = 1 L_w for k = 0 (separate inductors). The split of the ripple between the windings
  is equal because the windings are equal (the ideal-coupling limit leaves the split to the leakage). The inductance box is the winding's self-inductance
  L_w; `k` defaults to 1.
- E7 Minimum inductance (suggestion): the ripple of a SEPIC grows with V_in (Δi = V_in·D/(f·l) with D = V_o'/(V_o' + V_in) rises, I_in = V_o'·I_o/V_in falls),
  so the worst case is V_in max. Separate: L1 = V_in,max·D/(f·r1·I_in), L2 = V_in,max·D/(f·r2·I_o). Coupled: the stricter of the two,
  divided by (1 + k) (equal windings: equal ripple).
- E8 C1 (suggestion): ΔV_C1 = I_in·(1 − D)/(C1·f) = V_o'·I_o/((V_o' + V_in)·C1·f), largest at V_in min; target 10 % of V_in min (its start
  value 10 µF is exactly that rule for the start design). The model's ripple is the peak-to-peak value of the integral of C1's current (extremes at piece ends and at zero
  crossings), which is I_in·(1 − D)/(C1·f) while both inductor currents stay positive, and larger when a current changes sign inside a phase (light load, small L).
- E9 Fed-back losses (from the loss step, later): a drop v_x in series with the output current path, v_x·I_o = P_x, added to V_o'. The power balance
  V_in·I_in = V_out·I_o + V_f·I_o + P_x then holds exactly, in CCM and DCM, without iteration; P_x may be negative. Losses drawn from the source besides (`ExtraPower::input`)
  add a DC input current as in the other stages.
- E10 Right-half-plane zero: from the averaged model (states i1, i2, v_C1, v_out; load R = V_out/I_o; ideal L1, L2 independent): the zeros satisfy
  C1·s³ − Rr·(a + b)·C1·s² + D·b·s − Rr·a·b = 0 with a = 1/l1, b = 1/l2, Rr = R·(1 − D)²/D; the model returns the smallest positive real root in Hz (CCM only).
  C1 → 0 gives R·(1 − D)²/(D²·l1), the simple textbook formula; C1 → ∞ gives the inverting
  buck-boost's zero with l1∥l2, R·(1 − D)²/(D·(l1∥l2)). For the start design (6 V, 22 µH ×2 coupled, 10 µF) the real zero is between the two (CONSISTENT; derivation by hand, the cubic checked only in
  its two limits by tests). For coupled windings the formula is applied to the ripple inductances (GUESS: the mutual coupling changes the small-signal dynamics; k = 1 has no
  independent differential mode at all). To check later against an LTspice AC run.
- E11 Series resonance of C1: with the differential-mode inductance l1 + l2 − 2·M (M = k·L_w for coupled windings, 0 for separate): f = 1/(2π√(C1·(l1 + l2 − 2M))). Ideally coupled windings have no such mode (the leakage is the only inductance left), so it is `None` for k = 1.
- E12 Off-state voltages: switch V_in + V_out + V_f + ΔV_C1/2 (peak), diode V_in + V_out + ΔV_C1/2 (peak, the diode drop is not in it). No leakage spike, no snubber.


## 3. Checks against LTspice (26.0.2, 2026-11-03; hand-written netlists, not the app's export)

Ideal switch (1 mΩ) and diode (V_fwd 0.7 V, 1 mΩ), 6 V in, 300 kHz, L1 = L2 = 22 µH with 40 mΩ in series, C1 10 µF with 30 mΩ, open loop at a fixed duty,
last 60 µs of 6 ms (netlist generator in the session scratchpad; for coupled windings the `K` statement needs L2 written from ground to the node, so that both dots
face the voltage that is the same at both windings):

| Case | Measured | Model |
|---|---|---|
| CCM, D = 0.679, 6 Ω | Δi1 = 0.601 A, Δi2 = 0.595 A, I_o = 1.908 A, I_in = 4.04 A at V_out = 11.45 V (not yet settled) | V_in·D·T/l = 0.617 A (the 40 mΩ drops take the rest), I_in = V_o'·I_o/V_in = 3.86 A (the sim adds conduction loss) |
| boundary, 60 Ω, 4.7 µF: V_out = 11.95 V | i1 min 0.114, i2 min −0.109, diode peak 1.236 A | 0.111, −0.110, 1.235 A (t_on + t_off = 1.001·T: i1 min = −i2 min) |
| DCM, 200 Ω | V_out = 22.01 V, I_in = 0.4186 A, i1 min = 0.1542, i2 min = −0.1546, diode peak 1.230 A | 22.08 V, 0.4191 A, 0.1544, −0.1544, 1.235 A (t_zero = 0.47 µs) |
| coupled, L_w = 11 µH, k = 0.95 | same V_out, I_in as the separate-inductor run; Δi1 = 0.737 A, Δi2 = 0.489 A (sum 1.226 A) | each V_in·D·T/(L_w·(1 + k)) = 0.633 A (sum 1.266 A) |

The DCM model matches to 0.3 % (V_out given the duty) and to 1 % in the currents, including i1 = −i2 at the start of the on-time (E4). For coupled windings the SUM of the two
ripples agrees to 3 % (it is set by the common flux), but the split is not equal: it is decided by the leakage against the voltage that differs between the windings (the
resistance drop in L1 is 0.16 V, C1's ripple 0.6 V). So E6's equal split is the ideal case; for the loss tab the windings' RMS currents differ a little from equal (ripple is small
against the DC current, so the RMS changes in the second order). Also: C1's measured ripple (0.61 V) is the formula value (0.43 V) plus its ESR times the current step.
No run was done for the right-half-plane zero (needs an AC analysis of an averaged or switching model).

## 5. Open

- Tabs 1-2 (requirements, inductors and C1 with the core search), tabs 3-9 (magnetics, losses, switching, capacitors, control, EMI, report) and the LTspice export.
- The coupled-inductor small-signal behaviour (E10, E11) is the weakest part: check with an LTspice AC run of the exported file.
- Coupled inductors need a core design for a two-winding inductor (one core, flux from i1 + i2 for equal windings, the winding currents separately for the copper loss).

## 5. The tabs (2026-11-03)

Tab 1 is the DC-input requirements form of the non-isolated family (one output, ripple target, switching frequency); `Topology::Sepic` has its own
`Family::Sepic` so every later tab can differ. Tab 2 (`opd-app/src/stage_sepic_tab.rs`, saved in the project as `sepic`): separate or coupled inductors
(coupled: one winding inductance, coupling k, default 0.95), L1, L2 and C1 each suggested (E7, E8) and typed, follow boxes, a corner table (mode, duty,
both ripples, C1 ripple, RHPZ at Vin min and max), the operating point at the sliders (every part's I min / max / avg / rms and voltage, C1 average and
ripple), and two plots over two periods (L1, L2, C1; switch, diode). Both ripple targets are the tab 1 value; the C1 ripple target (10 % of Vin min) is on
tab 2. Problems flagged: duty above 90 % (the controller's limit comes with the control tab), C1 ripple above 30 % of Vin min (the model assumes a steady
C1 voltage, E1). Tests: tab draws, suggestion meets the ripple target, project round trip.
