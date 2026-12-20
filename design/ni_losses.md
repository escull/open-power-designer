# Losses, efficiency and temperatures for the buck / boost family (tab 6)

Code: `opd-core::ni_budget` (budget, solve, table, checks), `opd-core::nonisolated::operate_with` (the stage carrying
losses), `opd-app::ni_losses_tab` (tab). Built 2026-10-25 (slice 2, part 4). Same structure as the flyback's tab 6
(`design/flyback_losses.md`).

## 1. What it collects

At one operating point (Vin, load), from the same stage point for every part:

| Group | Items | From |
|---|---|---|
| Inductor | core, copper | the tab 3 choice: ferrite core (`inductor::evaluate`), off-the-shelf part (`inductor_part::evaluate`), powder toroid (`powder::evaluate`), each with its own thermal model |
| Main FET | conduction, turn-on, turn-off, C_oss, diode recovery | tab 4 (`ni_switching::evaluate`, design/ni_switching.md) |
| Rectifier | the fitted diode or synchronous FET (device loss) | tab 4 |
| Capacitors | input and output bank ESR | tab 5 (`ni_capacitors::evaluate`, design/ni_capacitors.md) |
| Gate drive | main FET, synchronous FET | tab 4 |

Efficiency η = P_out / (P_out + P_loss). P_loss is the sum of the table; the real rectifier loss replaces the ideal
Vf·I drop of tab 2 (it is not counted twice).

Temperatures: inductor from its own model (tab 3); semiconductors T_j = T_amb + P·R_ja (free air), or through
case, pad and heatsink / cold wall (`budget::Path`, shared with the flyback): T_c = T_amb + P·(R_cs + R_sa),
T_j = T_c + P·R_jc (heatsink); T_c = T_wall + P·R_cs, T_j = T_c + P·R_jc (cold wall).

## 2. Feeding the losses back into the stage

The losses the stage itself carries, P_x, make the duty longer and (boost, inverting) the currents larger. They
are modelled as an equivalent voltage drop v_x on the inductor's current path in both switching phases:

  on-time inductor voltage a → a − v_x, off-time voltage b → b + v_x, with v_x · I_L,avg = P_x.

Then for every topology, CCM and DCM: Vin · I_source = P_out + Vf · I_rect,avg + v_x · I_L,avg (energy balance of
the same circuit with a series drop; unit test `carries_fed_back_losses` to 1e-9). I_L,avg depends on v_x (boost,
inverting, DCM), so v_x is found by fixed-point iteration (converges in a few steps; stops if v_x would eat the
whole on-time voltage).

P_x = P_loss − Vf·I_rect,avg (already in the stage) − the input-side losses (L11) − gate drive (from its own
supply). It is negative when a synchronous FET loses less than the tab 1 Vf·I: the stage gets a little easier than
the ideal one (unit test `sync_corrects_the_vf_drop`).

**Split (L11, added 2026-10-26).** Only losses that cost volt-seconds on the power path lengthen the duty: copper and
conduction (I²R), the switch's turn-on and turn-off overlap (the switch node moves slowly while the current
commutates), the rectifier beyond its ideal drop, the sense resistor. These are P_x. The others average no voltage
across the power path and are only drawn from the source, as a DC input current P_in,x/Vin on top:

  P_in,x = inductor core + C_oss + diode recovery + input and output capacitor ESR

(a core loss is a resistance across the winding, whose average voltage is zero; C_oss and the recovery charge are
energy taken from the input at each edge; the output capacitor ESR carries only the ripple). This is how the averaged
switch models place them (core loss as a resistor across the magnetising branch on the input side, switching loss as
a current sink at the input; Erickson & Maksimović ch. 3, Colorado State ECE562 lectures 42/44). Before the split all
losses were in P_x: at light load P/I_L made the duty too long (a forward's 10 % load duty went from 62.5 % at full
load to 69 %). `ExtraPower::input` carries the second table; `operate` adds it to I_source and P_in.

Then Vin·I_source = P_out + Vf·I_rect,avg + P_x + P_in,x (test `feedback_settles_and_balances`).

Solving: P_x depends on the point it produces, so the budget is re-run with P_x fed back: one substitution, then
secant steps until |P_x,needed − P_x,used| < 1e-6 of the output power (typically 3-6 passes). The solved values go
into a table over Vin (7 points) × load (1, 10, 25, 40, 55, 70, 85, 100 %), with the full-load corners and the
sliders' point exact; elsewhere bilinear interpolation. Every tab (2-5) then uses the stage with this table.

## 3. Assumptions (numbered; the tab refers to them)

| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| L1 | The losses the stage carries act like a series drop on the inductor path in both phases (spread evenly, proportional to the inductor current). | CONSISTENT (exact for the energy balance; the split between phases is a modelling choice) | The duty is right to first order; the exact on/off split of each loss (e.g. switch losses only in t_on) shifts D slightly. |
| L2 | Each part's losses are computed on the stage point that already carries the fed-back losses (self-consistent at the corners and the sliders). | CONSISTENT | — |
| L3 | Not carried by the stage: the ideal Vf·I drop (already in it), the input capacitors' ESR (fed from the source), the gate drives (from their own supply, e.g. a bias regulator off Vin). | GUESS for the gate drive | If the drivers are supplied from the output (bootstrapped from Vout), their power does pass through the stage: a small underestimate. |
| L4 | Between the solved points the fed-back losses are interpolated (bilinear on 7 × 8 points); below 10 % load the grid is coarse. | CONSISTENT | Light-load efficiency curves are approximate between grid points; the corners and the sliders' point are exact. |
| L5 | The suggestions (inductance on tab 2, turns / gap / wire on tab 3) are made from the ideal stage, without the fed-back losses, so they do not chase the losses; results and checks use the fed-back stage. | stated choice | A check on tab 3 can show a few % more current than the suggestion assumed. |
| L6 | The inductance the stage runs at: ferrite as built (whole turns, gap); part and powder the chord of L(I) over the current swing, solved at each point in the budget. Tabs 4 and 5 use one value: the chord at Vin min, full load. | CONSISTENT | For a strongly swinging part, tabs 4 / 5 at light load use a slightly low L (more ripple than real: on the safe side). |
| L7 | Thermal paths start as free air 30 K/W, T_j limit 125 °C (shared with the flyback's tab 6); one path for the main FET and one for the rectifier. | GUESS (placeholders) | Enter the real R_th; on a PCB, R_ja depends strongly on copper area. |
| L8 | One ambient for all parts: the inductor's (tab 3) when it has one, else the thermal settings'. Parts do not heat each other. | GUESS | Parts close together run hotter than shown. |
| L9 | Not included: input filter, controller supply, PCB copper and connector losses, snubbers, bootstrap diode. | stated limitation | Real efficiency is lower by these. |
| L10 | Semiconductor losses at a fixed R_DS(on) hot factor (tab 4), not iterated with the junction temperature. | GUESS | At high T_j the conduction loss is underestimated if the factor is too low; check that the factor matches the T_j shown. |
| L11 | (added 2026-10-26) The fed-back losses are split: conduction, copper, switch overlap, rectifier excess and sense resistor act as the drop (they lengthen the duty); inductor core, C_oss, diode recovery and capacitor ESR are only drawn from the source (a DC input current P/Vin). The overlap losses are taken as volt-second losses; diode recovery as an input-side charge. | CONSISTENT (the averaged switch models' placement) | The overlap's volt-second loss depends on how the edges are shaped; recovery also stretches the edge a little (both small effects on D). |
| L12 | (added 2026-11-06) The synchronous buck stays in CCM, so at light load its current is ripple around a small mean. Its drop is v_x = P_x/I_rms, not P_x/I_avg; what that leaves of P_x comes from the source as a DC input current. Near full load the two are the same. | CONSISTENT (LTspice, 60 V → 12 V at 1 % load: duty 20.3 % against 24.7 % before; peak 2.63 A against LTspice's 2.43 A, 3.0 A before; COMP 0.039 V against 0.035 V, 0.045 V before) | Only the split between drop and input current; the power is unchanged. |

## 4. Checks (Vin min and max, full load, with the fed-back losses)

Main FET and rectifier junction above their limits; inductor above its limit (ferrite and powder: ambient +
allowed rise of tab 3; part: its maximum temperature when given) or without thermal equilibrium; losses that do
not settle (the stage cannot carry them).

## 5. Hand check (buck 18–36 V → 12 V / 4 A, 300 kHz, ferrite inductor on tab 3, tab 4 / 5 starting parts, Vin 36 V full load)

Diode T_j = 40 + 1.297 W × 30 K/W = 78.9 °C (tab 79 °C); FET T_j = 40 + 0.565 × 30 = 57 °C (tab 57 °C).
Before the split (L11): carried P_x = 2.707 − 0.5 V × 4 A × (1 − 0.351) − 0.0055 − 0.090 = 1.313 W (tab 1.314 W); η = 48 / 50.71 =
94.7 % (tab 94.7 %).

After the split (L11), the same converter without the core library (the app test `feedback_for_a_buck`: no inductor
designed, starting parts, current mode with the suggested sense resistor), Vin 36 V full load, solved:

    P_in,x = C_oss 0.0266 + recovery 0 + ESR 0.0056 + 0.0034 = 0.0356 W   (model 0.0357 W)
    P_x = 1.6983 − Vf·I 1.3107 − gate 0.030 − 0.0357 = 0.3219 W           (model 0.3220 W)
    η = 48 / (48 + 1.6983) = 96.58 %                                        (model 96.58 %)
