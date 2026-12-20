# Capacitors for the buck / boost family (tab 5)

Code: `opd-core::ni_capacitors` (model), `opd-app::ni_caps_tab` (tab). Built 2026-10-25 (slice 2, part 4). Reuses
the flyback's bank model (`capacitors::bank_currents`, `bank_voltage`, `design/flyback_capacitors.md`).

## 1. What it does

Two banks, input and output. Each bank is a list of part types; each part type is `count` identical capacitors
in parallel with C, ESR, ESL and an RMS current rating per part. A bank also has a rated voltage (that of its
lowest-rated part). For each bank the tab shows:

- what the design needs: capacitance and ESR for the ripple limit (section 4),
- the bank's capacitance and effective ESR at the switching frequency,
- ripple (peak-to-peak) and RMS current at the operating point, current and ESR loss per part type,
- the ripple waveform over one period,
- checks: empty bank, current per part over its rating, ripple over the limit (Vin min and max, full load), DC
  voltage over the derated rating.

## 2. Capacitor currents (from the ideal stage of tab 2)

With the inductor current rising from I_v to I_p during t_on and falling back during t_off (I_v = 0 and an idle
time in DCM):

| Topology | Input bank current (AC part of) | Output bank current (AC part of) |
|---|---|---|
| buck, sync buck | switch current: I_L during t_on, 0 otherwise (pulsed) | inductor current (triangle) |
| boost | inductor current (triangle) | rectifier current: I_L during t_off, 0 otherwise (pulsed) |
| inverting buck-boost | switch current (pulsed) | rectifier current (pulsed) |

The "AC part" is the waveform minus its average over the period. Check: its RMS equals the stage's
`i_cin_rms` / `i_cout_rms` on tab 2 to 1e-9 for every topology, CCM and DCM (unit test).

## 3. Sharing, losses and ripple (same maths as the flyback, `design/flyback_capacitors.md`)

The current waveform is split into its Fourier harmonics (exact coefficients of the piecewise-linear trace, 200
harmonics; the remaining RMS is shared like the 200th). Each harmonic n divides between the part types in
proportion to their admittance at f_n = n·f_sw:

  I_k,n = I_n · |Y_k(f_n) / Σ_j Y_j(f_n)|,  Z_k(f) = (ESR + j(2πf·ESL − 1/(2πf·C))) / count

Part-type RMS current I_k = √(Σ_n I_k,n²), per part I_k / count, loss I_k²·ESR / count.

Ripple voltage: v(t) = Σ_n 2·Re(σ_n · c_n · Z_bank(f_n) · e^(j2πf_n t)), with ESL left out and Lanczos factors σ_n
so the ESR steps do not ring. Sampled at 400 points per period; peak-to-peak is the ripple.

## 4. What the bank needs

From the capacitor current i(t) over one period at Vin min and Vin max, full load (the larger need is shown):

- Charge swing Q_pp = max − min of ∫(i − ī) dt, computed exactly from the piecewise-linear trace (the extremes
  are at corners or where i crosses its average).
- Capacitance needed (zero ESR): C ≥ Q_pp / ΔV_limit.
- ESR needed (infinite capacitance): ESR ≤ ΔV_limit / I_pp, I_pp = peak-to-peak capacitor current.

These match the textbook formulas where those apply: buck output C = ΔI_L / (8·f·ΔV) (exact, unit test); buck
input Q_pp = Io·D·(1 − D)/f in CCM with small ripple; boost output Q_pp ≥ Io·D/f (the textbook value is a lower
bound: the off-time current above Io keeps charging a little longer).

Ripple limits: output as a share of Vout (default 1 %), input as a share of Vin min (default 2 %).

Bank ESR shown = Re(Z_bank(f_sw)): the real part of the parallel impedance at the switching frequency, not the
parallel of the ESRs (a polymer next to a ceramic of much higher reactance does not get the ceramic's ESR).

## 5. Voltage rating

Bank DC voltage: input Vin max, output |Vout|. Check: DC ≤ derating × rated voltage (default derating 80 %).
Starting ratings and the "Use … V" button: the smallest standard rating (4, 6.3, 10, 16, 25, 35, 50, 63, 80, 100,
160, 200, 250, 400, 450, 630 V) that satisfies the derating. Adding a library part sets the bank rating to the
lower of the bank's and the part's.

## 6. Assumptions (numbered; the tab refers to them)

| # | Assumption | Label | Effect if wrong |
|---|---|---|---|
| A1 | The source supplies only its average current; all the switching-frequency current flows in the input bank (source and wiring impedance high at f_sw). | GUESS, usual design assumption | With a low-impedance source or a large upstream bank, less current and ripple here (the tab is on the safe side). With an input filter, see tab 8. |
| A2 | The load draws a constant current; all the AC current flows in the output bank. | GUESS, usual design assumption | A resistive or capacitive load takes a little of it: tab is on the safe side. |
| A3 | Ideal stage waveforms of tab 2 (straight current ramps, ideal switching edges, inductance constant over the ripple). | CONSISTENT | Real edges add high-frequency current; a swinging inductor (powder core, tab 3) changes the ramp shape. |
| A4 | ESR constant with frequency (the value at f_sw is used for every harmonic); no dielectric loss beyond ESR. | GUESS | ESR usually falls with frequency up to a few hundred kHz: losses at the higher harmonics are slightly overstated. |
| A5 | Ripple voltage without the ESL: the ESL turns the ideal current steps into edge spikes that depend on layout and switching speed, like a bandwidth-limited ripple measurement. | CONSISTENT (stated choice) | Measured ripple with full bandwidth shows extra spikes of ESL·di/dt. |
| A6 | "Needs" gives C at zero ESR and ESR at infinite C; a real bank needs margin on both, and the ripple of the bank itself is the number to check. | CONFIRMED (by construction) | — |
| A7 | Capacitance as typed: a ceramic's loss of capacitance with DC bias (often 30-70 % at its working voltage), temperature and ageing is not modelled; enter the effective value at the working bias. | stated limitation | Real ripple higher than shown if the nominal value is typed. |
| A8 | Starting banks are typical made-up parts (input 2 × 4.7 µF X7R 3 mΩ 1 nH; output 100 µF polymer 15 mΩ 3 nH + 22 µF X7R 3 mΩ 1 nH); ratings from section 5. | GUESS (placeholders) | Replace with datasheet values. |
| A9 | Load-step response (output bank against the control loop) is not checked here; it needs the loop of tab 7. | stated limitation | Planned with tab 7. |

## 7. Not modelled

DC-bias / temperature derating of ceramics (A7), ESR versus frequency and temperature (A4), the load step (A9),
ripple-current derating with temperature, electrolytic lifetime, the input filter's share of the current (tab 8).

## 8. Hand check (buck 18–36 V → 12 V / 4 A, 300 kHz, starting banks, Vin 36 V full load)

D = 0.342. Input: Q_pp = 4 · 0.342 · 0.658 / 300 kHz = 3.00 µC (tab: 3.002 µC), C needed for 360 mV = 8.34 µF
(tab: 8.340 µF), RMS Io·√(D(1 − D)) = 1.90 A (tab: 1.903 A). Output: ΔI_L = 0.830 A, C needed for 120 mV =
0.830 / (8 · 300 kHz · 0.12 V) = 2.88 µF (tab: 2.883 µF).
