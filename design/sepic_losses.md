# SEPIC: losses, efficiency and thermal (slice 6, tab 6)

Code: `opd-core::sepic_budget` (model), `opd-app/src/sepic_losses_tab.rs` (tab). Built 2026-11-03. Same method as the non-isolated family's tab 6 (`ni_budget`, assumptions L1-L11 in `ni_losses.md`):
the budget collects every part's loss at one operating point and feeds the losses the stage has to carry back into its currents until they settle (`sepic::operate_with`, E9 of `sepic_stage.md`).

## 1. What it collects

- Inductors (tab 3 ferrite designs, as built): core and copper of L1 and L2, or of the coupled inductor (both windings' copper), from `sepic_inductor::evaluate` on the stage's currents.
- Main FET and diode (tab 4): conduction, turn-on, turn-off, C_oss, diode recovery, the diode's loss, the gate drive.
- Capacitors (tab 5): ESR losses of the input, coupling and output banks.
- Temperatures: FET and diode junctions from their thermal paths (the `budget::Thermal` of the other families), each inductor from its own thermal model (rise over ambient; limit = ambient + allowed rise).
- Ambient: the first inductor's (tab 3), else the thermal settings'.

## 2. Assumptions (for the manual)

- B1 The stage runs at the as-built inductances (turns and gap of tab 3) and at the C1 bank's capacitance; with no inductor designed, at the tab 2 values and their losses left out.
- B2 Feedback (as L11): the stage carries, as a drop in series with the output current path, the losses that lose volt-seconds on the power path: everything except the diode's ideal drop
  (V_f·I_o is already in the stage), the gate drive (its own supply) and what only draws from the source without a voltage across the power path (inductor core, C_oss, diode recovery, capacitor ESR of all three banks).
  The source delivers the stage's power plus the input-side losses: input power = output + losses − gate drive (a test checks it at the corners and at light load, separate and coupled).
- B3 The solve is one substitution then secant steps; a point that does not settle keeps the ideal currents and is reported ("The losses do not settle").
- B4 The suggestions (inductances, C1, turns, wire) come from the ideal stage so they do not move with the losses (as the other families); tabs 2-6 results use the stage with the fed-back losses. C1's suggestion carries a 5 % margin (`C1_MARGIN`)
  because the losses raise the currents a little (0.6 % in the start design) and a C1 sized exactly on the ideal stage would miss its ripple target.
- B5 Tabs 4 and 5 run on the as-built inductances and tab 2's C1 (`App::sepic_run_parts`); tab 3's design basis stays the tab 2 values.
- B6 Not included: input filter, controller supply, PCB copper and connectors, snubbers, the leakage inductance's loss in a coupled inductor, a current-sense resistor (comes with tab 7).

## 3. Tab

Efficiency and powers at the sliders' point, the feedback tick box (with the equivalent drop and duty), the loss table by group with shares, temperatures against limits, the thermal path editors (FET, diode), and sweeps of losses and efficiency
against Vin and load. The solved losses are cached (`SepicFeedback`) and re-solved 0.3 s after the inputs stop changing; the sliders' point follows at once.

## 4. Tests

`opd-core`: the budget equals the sum of tabs 4 and 5; inductor losses join (two separate, one coupled) and the stage runs at the as-built L; the feedback settles and balances (CCM, DCM, separate, coupled); hot parts are flagged.
`opd-app`: the feedback solves and carries the losses at the corners, a slider move re-solves only its point, the tab draws and the suggestions do not move, the start design has no C1 problem with losses fed back.
