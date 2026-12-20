# LLC conducted emissions and input filter (slice 9, tab 8)

`opd_core::llc_emi` (noise sources), tab `crates/opd-app/src/llc_emi_tab.rs`. Written 2026-11-05. The filter, LISNs, standards, suggestion and checks are the shared ones (`opd_core::ni_emi`, `design/ni_emi.md`). The tab shows the spectrum against CISPR 32 (class A or B) or CISPR 25, with the DC input filter (DM inductor and damping, CM choke and Y capacitors) suggested to meet the standard with its margin, or the user's.

## 1. Noise sources
All harmonics are of the point's own operating frequency, so they move with Vin and load.

- Differential mode: the harmonics of the current the stage draws from its input, tab 5's input trace from the exact tank. Half bridge: the upper switch's half period, nearly a half sine, so it holds the fundamental. Full bridge: the tank's current rectified by the bridge, so the odd harmonics vanish and the noise sits at 2·f.
- Common mode: one leg's mid-point into its parasitic capacitance to chassis, a 50 % square wave between the rails. First harmonic √2·Vin/π RMS, no even harmonics.
- Edges: each harmonic is cut by min(1, 1/(π·f·t_edge)). t_edge is the node's own swing time (2·C_eq·Vin/I_off) while the turn-on is at zero voltage, else tab 4's hard switching time.

Parseval: with ideal edges the DM harmonics hold the input current's AC power (the stage's `i_cin_rms`) to 0.5 % (test).

A bug this turned up: `capacitors::harmonics` took a step written as two points a rounding error apart as a real slope over about 1e-21 s, and the cancellation left the coefficients up to 20 % wrong. The LLC's traces were the first to produce such a pair. Now a piece under 1e-12 of the period counts as a step (test `harmonics_take_a_rounding_gap_as_a_step`). The displayed tab 5 numbers did not change in the digits shown.

## 2. Worked numbers
360-420 V → 24 V / 12.5 A, 200 kHz resonance, ETD39 3C94, starting capacitors (1 µF film at the input), losses fed back. From the app's own numbers, not measured:

| Stage | Standard | Without a filter | Suggested L_dm | L_cm | C_y | Damping R / C |
|---|---|---|---|---|---|---|
| Half | CISPR 32 B | +59 dB at 0.16 MHz | 5.6 mH | 8.2 mH | 4.7 nF | 109 Ω / 1 µF |
| Half | CISPR 25 class 3 | +45 dB at 0.16 MHz | 560 µH | 0.56 mH | 4.7 nF | 35 Ω / 1 µF |
| Full | CISPR 32 B | +58 dB at 0.34 MHz | 390 µH | 8.2 mH | 4.7 nF | 32 Ω / 1 µF |
| Full | CISPR 25 class 3 | +40 dB at 0.68 MHz | 12 µH | 0.56 mH | 4.7 nF | none |

The half bridge's DM inductor is large because its source current has the full fundamental in the band. A 47 µF, 0.5 Ω bulk capacitor added to the input bank brings 5.6 mH down to 3.3 mH, and the full bridge's 390 µH to 270 µH. A split pair of resonant capacitors would remove most of the half bridge's fundamental, and that is not modelled (K3).

## 3. The filter with the stage
The check the other families use compares the filter's output impedance with V²/P, a resistance. It does not describe an LLC, and in LTspice it passed a filter that rang. Tab 8 uses this instead.

The stage's input admittance comes from the linearised tank (`llc::linearize`, `llc_control::Plant::y_in`), with the input voltage as one more input and the mean input current as one more output. With δT = H·δv, H from tab 7's loop, and δv = Z_o·δi_out:

    Y_in = G_is + (G_it·H + G_iv)·Z_o·G_os / (1 − Z_o·(G_ot·H + G_ov))

At low frequency the loop holds the output and it tends to the regulated −P/Vin² (test). In the frequency-held stage the tank carries the output capacitor to the bus: about 1.5 µF at 1 kHz here.

Open-loop, against LTspice (bus modulated by ±5 V, frequency held, the input current's component by Fourier integration, 1 Ω in series; test `input_admittance_matches_ltspice`):

| Vin | f_mod | LTspice | Model |
|---|---|---|---|
| 360 V | 300 Hz | 3.75 mS, 47° | 3.76 mS, 48° |
| 360 V | 1 kHz | 9.73 mS, 69° | 10.09 mS, 71° |
| 360 V | 3 kHz | 37.6 mS, 63° | 38.2 mS, 65° |
| 360 V | 10 kHz | 38.2 mS, −69° | 38.6 mS, −71° |
| 420 V | 1 kHz | 7.01 mS, 67° | 7.08 mS, 67° |
| 420 V | 10 kHz | 47.7 mS, −16° | 48.4 mS, −15° |

The check (`filter_loop`): T = Z_out·Y_in. Filter and stage are each stable alone, so together they are stable while 1 + T does not wind round the origin (Nyquist), counted over 30 Hz to a quarter of the operating frequency, at Vin min and max, full and lightest load. The smallest |1 + T| must stay at least 0.5: 6 dB of gain margin and at least 29° of phase margin (GUESS as a design rule; the usual figure for this kind of margin).

The suggestion: the shared one, then the damping branch raised (n = C_d/C of 1 to 64 at Erickson's optimum R_d) until every corner keeps the margin. If none does, it stays flagged: a larger input bank or a smaller inductor is the answer.

The check against the case that rang, half bridge, CISPR 32 class B, closed loop in LTspice (4 ms settling, 10 ns steps, load stepping 50-100 %):

| Filter on the 1 µF bank | Smallest \|1 + T\|, full load | LTspice |
|---|---|---|
| 5.6 mH, 109 Ω + 1 µF (the plain suggestion) | 0.14 at 1.18 kHz; 0.045 at 1.24 kHz at 20 % load | rings at about 1.25 kHz, bus ±11 V, growing at full load |
| 5.6 mH, 46 Ω + 4 µF (the suggestion now) | 0.59 at 918 Hz | bus ±3 V after each step, down to ±0.5 V within about 2 ms, at both loads |

The model calls the old filter stable with a small margin where LTspice grows at full load: near the boundary it does not settle which side. The margin is what the check relies on, and the frequency is right.

## 4. Assumptions and limits
- M1 The input bank of tab 5 is the filter's first capacitor. Enter the bus's bulk capacitor there if it is to count.
- M2 The standard is applied at the DC input. For an LLC after a PFC stage the measurement is at the AC line, through the PFC stage and its filter, so these numbers are the DC bus's share, not a compliance prediction.
- M3 The corners are Vin min and max at full load. The frequency moves up at light load, which moves the harmonics; it is not swept.
- M4 A full bridge's two legs swing in antiphase and cancel as far as their capacitances match: enter the unbalance as the node capacitance. The default is the shared 5 pF guess.
- M5 Not modelled: the transformer's primary-to-secondary capacitance, a large common-mode path when the output is earthed; ringing at the rectifier's turn-off, or the tank's ringing above the resonance.
- M6 The envelope uses one edge time for both edges, the mean of the gate's rise and fall when switching hard.
- M7 The loop check takes the filter's own model with the standard's LISN inductance, one DM inductor value, and no common-mode leakage in the DM path. The stage's half-bridge capacitor DC level is taken to follow the bus at once.
- M8 The damping capacitor's voltage rating is the BOM's; the branch's loss at the ripple is not added to tab 6.
