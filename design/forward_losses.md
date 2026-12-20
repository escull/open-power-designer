# Losses, efficiency and temperatures for the forward family (tab 6, slice 3)

Code: `opd-core::fwd_budget` (model), `opd-app::fwd_losses_tab` (tab). Built 2026-10-26 (slice 3, step 6). The
method is the buck family's (`design/ni_losses.md`, L1-L10): collect every tab's losses at one operating point,
let the stage carry them, solve until they settle, and give each semiconductor a thermal path. This note covers
what differs for the forward family.

## 1. What the budget collects

| Group | Items | From |
|---|---|---|
| Transformer | core, copper (all windings) | tab 3 top: `fwd_transformer::evaluate` at the point, its own temperature loop |
| Output inductor | core, copper | tab 3 bottom: the buck family's choice (ferrite / powder / part) at V' = Vin/n − Vf |
| Main FET | conduction, turn-on, turn-off, C_oss, diode recovery (× 2 for the two-switch stage) | tab 4 |
| Reset / clamp | reset diode(s) or clamp FET (device losses) | tab 4 |
| Rectifiers | rectifier and freewheeling rectifier, diode or synchronous FET (device losses) | tab 4 |
| Capacitors | input, output, clamp ESR | tab 5 |
| Gate drive | main FET(s), clamp FET, synchronous FETs (gate and controller) | tab 4 |
| Current sense | sense resistor in the main switch's path, R_s·I_sw,rms² (current mode only; added with tab 7) | tab 7 |

    P_loss = Σ items;  efficiency η = P_out / (P_out + P_loss)

## 2. Feeding the losses back (E1-E4)

The stage carries P_x, the losses that cost volt-seconds on the power path (E11), less what it already holds:

    P_x    = P_loss − Vf·I_rect − Vf·I_free − P_reset,drop − P_drive − P_in,x
    P_in,x = transformer core + output inductor core + k·(C_oss + diode recovery) + (reset part − P_reset,drop)
             + ESR of the input, output and clamp banks

(Vf·I: the tab 1 diode drops already in the ideal stage; P_reset,drop = Vf·I_reset,avg of the reset diode(s); k = 2
main switches in the two-switch stage; the gate drives from their own supply.) P_in,x is drawn from the source only,
as a DC input current P_in,x/Vin on top, without lengthening the duty: a core loss is a resistance across a winding,
whose average voltage is zero; C_oss and recovery charge are taken from the input at each edge; the reset / clamp path
and the capacitors carry no DC drop of the power path (as the averaged switch models place them; `design/ni_losses.md`
L11). `forward::operate_with` puts P_x on
the output side as a series drop v_x = P_x/I_L,avg on the output inductor path (the buck's), so the duty and every
current grow: in CCM

    D = n·(Vout + Vf + v_x)/Vin

and the source delivers Vin·I_source = P_out + the diode drops + P_x + P_in,x exactly (test). P_x is solved by one substitution
then secant steps (3 passes in the tests) at Vin min / max full load and the sliders' point, and on a 7 × 8 grid of
Vin and load for everything else (bilinear in between).

The output side's models (tab 3's inductor, powder core, part) are indexed by V', not Vin: they get the same table
with each Vin moved to V' = Vin/n − Vf (`fwd_budget::output_side_extra`; the corners and the sliders' point map
exactly).

Every forward tab then uses the stage carrying the losses: tab 2's operating point and checks, tab 3's results and
checks (the transformer as built), tabs 4 and 5. The suggestions stay on the ideal stage (L5), except the turns
ratio (E10).

## 3. Temperatures (E5-E8)

    T_j = T_a + P·R_ja                     (free air)
    T_c = T_a + P·(R_cs + R_sa), T_j = T_c + P·R_jc   (heatsink)
    T_c = T_wall + P·R_cs,       T_j = T_c + P·R_jc   (cold wall)

One path per kind of device, each device's own loss on it: main FET (each of two in the two-switch stage), reset
diode (each of two) or clamp FET, rectifier, freewheeling rectifier. The transformer and the output inductor keep
their own thermal models of tab 3 (T = T_a + P(T)·R_th; limit = ambient + allowed rise).

## 4. Checks (Vin min and max, full load, with the fed-back losses)

- Each device's junction above its limit.
- Transformer or output inductor above its limit, or no thermal equilibrium (runaway).
- The losses do not settle (the stage cannot carry them).

## 5. Assumptions (numbered; the tab refers to them)

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| E1 | The losses that lengthen the duty (E11) are carried on the output side, as a series drop on the output inductor path. Primary-side ones (FET conduction and overlap, transformer copper, sense resistor) are energy-equivalent there: the duty and the reflected currents grow as if the output asked for that power. | CONSISTENT (energy balance exact) | The primary current's shape is slightly different with a primary-side drop; the totals agree. |
| E2 | The magnetising energy is returned (single / two-switch) or circulates (active clamp); only the reset diodes' drop and the clamp FET's own losses are lost. | CONSISTENT | The leakage energy is not counted (E9). |
| E3 | Not carried by the stage: the ideal diode drops (already in it), the input-side losses (E11: drawn from the source), the gate drives (own supply). | stated choice (as L3) | A gate drive fed from the input adds its power to the input. |
| E4 | Between the solved points the fed-back losses are bilinear on a 7 × 8 Vin × load grid; coarse below about 10 % load. | CONSISTENT (as L4) | Light-load curves within a few % of the solved value. |
| E5 | One thermal path per kind of device; two of a kind (two-switch) each get the path and half the losses. | stated choice | Parts on one heatsink heat each other: add the neighbour's loss to its path. |
| E6 | R_DS(on) from tab 4's fixed hot factor, not from the junction temperature found here (W11). | GUESS | A hot FET loses more; iterate by hand with the hot factor. |
| E7 | Starting thermal paths: free air 30 K/W, 125 °C limit (GUESS, as L7). | GUESS | Enter your own. |
| E8 | Ambient: the transformer's (tab 3), else the output inductor's, else the thermal settings'. The semiconductors use the same one. | stated choice | One ambient for the whole converter. |
| E9 | Not included: input filter, controller supply, PCB copper and connectors, snubbers, the leakage inductance's energy (into the clamp or the reset path, F5). | stated limitation | Typically a few % of the losses more; the leakage energy can matter at high frequency. |
| E11 | (added 2026-10-26) Split of the fed-back losses as above: the cores, C_oss, recovery, the reset / clamp part and the ESR raise the input current, not the duty. Before it, every loss was a drop P/I_L and at light load the duty grew too much (active clamp with the ETD29 transformer at Vin min: 62.5 % full load, 69.2 % at 10 %; now 64.7 % and 64.6 %), which cost the loop 2 dB of gain margin there. | CONSISTENT (as L11) | As L11. |
| E10 | With the losses fed back, tab 2's turns-ratio suggestion leaves room for them at Vin min, full load: n = D_max·Vin_min/(Vout + Vf + v_x), v_x = P_x/Iout. A deadband (0.01 %) stops the suggestion and the losses re-solving each other; the tab 2 duty check has 0.1 % slack. Without it, a design that follows the suggestion would sit a few % above D_max as soon as the losses are fed back. | stated choice (departs from L5 for the turns ratio only) | Off (no feedback): the ideal suggestion, as before. |

## 6. Hand check (36-75 V → 12 V / 4 A, 200 kHz, Vf 0.5 V; made-up semiconductors, starting banks, no magnetics)

Single-switch, Vin 48 V, full load, one pass (the ideal stage):

    tab 4 total 2.837 W + tab 5 ESR 0.0047 W = 2.842 W;  η = 48 / (48 + 2.842) = 94.41 %
    P_in,x = C_oss 0.0576 + ESR 0.0038 + 0.0009 + reset part beyond its drop (≈ 0) = 0.0622 W   (model 0.0622 W)
    P_x = 2.8457 − 0.685 − 1.315 − 0.0266 − 0.060 − 0.0622 = 0.697 W   (model 0.6969 W, solved)
    duty 33.75 % → 34.22 % with the losses carried (34.26 % before the split, E11)

With the core library (the tab 3 test's ETD29 design), every variant at 48 V, full load, solved:

| Stage | Losses | η | Transformer core / copper | Output inductor | Transformer T |
|---|---|---|---|---|---|
| single-switch | 3.67 W | 92.9 % | 0.39 / 0.21 W | 0.20 W | 53 °C |
| two-switch | 3.88 W | 92.5 % | | | |
| active clamp | 3.41 W | 93.4 % | | | |

The output diodes are about half of the losses (Schottky placeholders at the tab 1 Vf): tab 4 suggests synchronous
FETs for both at this output.

## 7. Checks in code

- `fwd_budget::tests::collects_the_tabs`: the budget = tab 4 total + tab 5 ESR at the same point, every variant; the
  temperatures follow the paths; two of a kind share the losses.
- `feedback_settles_and_balances`: the solve settles in fewer than 12 passes; the source delivers output + losses −
  (input capacitors, drives); the duty grows.
- `output_side_table`: the table moved to V' gives the same losses at the same points.
- `hot_parts_are_flagged`: a hot main FET and freewheeling diode are flagged, the others not.
- `opd-app fwd_losses_tab::tests::forward_tab_6`: the suggestions and the losses settle together, then tab 2 has no
  duty problem; tab 6 is done; a hot freewheeling diode flagged; the paths survive save and open.
  `forward_tab_6_with_magnetics` (with the core library): transformer and inductor in the budget, every tab clean.
  `render::tab_6_draws`: headless draw.
