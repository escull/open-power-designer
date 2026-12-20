# Conducted emissions and input filter for the bridge family (tab 8, slice 5)

Code: `opd-core::bridge_emi` (noise sources), `opd-app::bridge_emi_tab` (tab); the filter, LISNs, standards, suggestion and checks are the
buck family's (`opd-core::ni_emi`, `design/ni_emi.md`) and the forward's tab 8 (`design/forward_emi.md`). Built 2026-11-01 (slice 5, step 8).
The tab shows the emission spectrum against CISPR 32 (class A or B) or CISPR 25 with the DC input filter (DM inductor and damping, CM choke
and Y capacitors) suggested to meet the standard with its margin, or the user's.

## 1. Noise sources (`bridge_emi::sources`)

- **Differential mode:** the harmonics of the current the stage draws from its input, tab 5's input trace: the primary current in both
  pulses (push-pull, full bridge) or in the upper switch's pulse (half bridge). With two equal pulses per period the odd harmonics of fsw
  vanish: the DM noise sits at 2·fsw and its multiples (the first harmonic is under a millionth of the second in the test), the filter
  and the standard's band start are judged on that. The half bridge's single pulse keeps the fundamental.
- **Common mode:** one switching node into its parasitic capacitance to chassis (J2):

  | Primary | Node | Pulse A | Zero-voltage interval | Pulse B |
  |---|---|---|---|---|
  | Push-pull | one switch's drain | 0 | Vin | 2·Vin |
  | Half bridge | the leg's mid-point | Vin | Vin/2 | 0 |
  | Full bridge | one leg's mid-point | Vin | Vin/2 | 0 |

  The node's mean is Vin (push-pull, no DC volt-seconds in the winding) or Vin/2 (legs).
- **Edges:** each harmonic is cut by min(1, 1/(π·f·t_edge)), t_edge the mean of tab 4's rise and fall time.

## 2. Assumptions

| # | Assumption | Status | Effect if wrong |
|---|---|---|---|
| J1 | The input bank of tab 5 is the filter's first capacitor; the LISN, standard limits and margin are the buck family's. | CONSISTENT | — |
| J2 | During the zero-voltage intervals the primary floats: a leg's mid-point sits at Vin/2, the push-pull's drain at Vin. | GUESS | Ringing of the leakage inductance with the node capacitance sits above it (tab 2's spike, tab 4's clamp): more CM noise at high frequency. |
| J3 | Only one node counts for CM. A full bridge's two legs swing in antiphase and cancel as far as their capacitances to chassis match; the user enters the unbalance as the drain capacitance. | stated | An unbalanced layout (heat sink on one leg) looks like one full leg. |
| J4 | Edge times are the gate-charge model's (tab 4, W2), identical for rise and fall. | CONSISTENT | The real dv/dt differs with layout and gate drive. |
| J5 | Not modelled: the transformer's primary-to-secondary capacitance, a large CM path when the output is earthed, the output rectifiers' recovery ringing, the clamp's pulses. | stated limitation | Add them to the drain capacitance as an estimate. |
| J6 | The converter's input resistance for the filter's damping is V²/P_in at Vin min, full load (tab 6's budget). | CONSISTENT (as H5 of the forward) | — |

## 3. Checks in code

`bridge_emi::tests`: the node's mean (Vin push-pull, Vin/2 legs) and a non-zero first CM harmonic; Parseval for the DM harmonics against
the stage's `i_cin_rms` over all nine pairings (and the odd harmonics vanishing where two equal pulses come per period); for each primary
and both standards the suggested filter meets the margin and passes the checks at both corners, and no filter fails.
`opd-app bridge_emi_tab::tests::bridge_tab_8` (three primaries: the suggested filter clears CISPR 32 B and CISPR 25 class 3, no filter is
flagged, the filter survives save and open), `render::tab_8_draws`.
