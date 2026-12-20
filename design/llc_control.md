# LLC control loop (slice 9, tab 7)

`opd_core::llc_control`, `llc::linearize`, tab `crates/opd-app/src/llc_control_tab.rs`. Written 2026-11-05.

## 1. The plant
The output is regulated by the operating frequency. The plant comes from the exact tank, not from a first-harmonic model:

    δx[k+1] = A·δx[k] + B·δT[k] + E·δv[k]        tank state x = (i_r, i_m, v_c/Z0) at the drive's edges
    δi[k]   = C·δx[k] + D_t·δT[k] + D_v·δv[k]    mean output current over the half period

A, B, E, C and the D terms are centred finite differences of the exact half-period map (`llc::linearize`), so the model holds the tank's beat dynamics and every mode change. With z = e^{s·T/2}:

    δi = G_t(z)·δT + G_v(z)·δv        δv = Z(s)·δi        Z = 1 / (1/R_load + Y_bank(s))
    δv/δT = Z·G_t / (1 − Z·G_v)       δT = −(T_half/f)·δf  δf = K_vco·δ(COMP)

A controller raises the frequency when the output is high, so the plant is taken as δv/(−δf)·K_vco: positive at low frequency on the working side of the gain peak.

## 2. Why it needs the series resistance
In the lossless tank, at the resonance, the gain does not depend on the load: for a stiff output the current at that frequency is undetermined. The map says so directly: the tank's slowest eigenvalue has magnitude 1.0000 at the resonance (and 0.99 a little away from it), and the plain iteration from a perturbed state stops at whatever current it reaches (13.13 A against 12.5 A here, for good). At 0.1 % below that frequency, with nothing to dissipate, it climbs without limit for a long way (413 A here). So the tank is solved with its ohmic losses as a real series resistance (`Spec::r_series`, `Tank::ring`: damped sinusoids): copper, FET channels, Cr and output capacitor ESR and synchronous channels, over I_r². Without any of it the model floors at 1 mΩ.

This is also why current against frequency is so steep near the resonance: about 16 A per kHz at 360 V in the near-lossless tank here, about 2.5 A per kHz with 1 Ω.

With the resistance in, the tank is close to a stiff voltage source: its output resistance is about R/n² (20-60 mΩ at 1 Ω, n = 8). Its effective inductance forms a double pole with the output capacitor, 3-10 kHz here.

## 3. Check against LTspice
The real switched tank in LTspice: ±180 V and ±210 V drive with its frequency modulated by ±300 Hz (behavioural phase integrator), 1 Ω in series, centre tap with 0.5 V diodes, 322 µF with 5 mΩ, 1.92 Ω load, 2 ns steps, the output's component at the modulating frequency by Fourier integration over whole cycles. Test `plant_matches_ltspice`:

| Vin | f_mod | LTspice | Model |
|---|---|---|---|
| 360 V | 300 Hz | 0.0898 mV/Hz, −2° | 0.091, −2° |
| 360 V | 1 kHz | 0.0922, −6° | 0.093, −6° |
| 360 V | 3 kHz | 0.1184, −23° | 0.121, −22° |
| 360 V | 10 kHz | 0.0365, −163° | 0.038, −166° |
| 420 V | 300 Hz | 0.0671, −3° | 0.068, −2° |
| 420 V | 3 kHz | 0.0697, −26° | 0.070, −25° |
| 420 V | 10 kHz | 0.0477, −105° | 0.049, −104° |

The steady output there was 23.95 V and 23.99 V at the model's frequency for 24 V. The closed loop has not been simulated.

## 4. The compensator
The shared error amplifier and network (`ni_control::Build::comp_at`, both amplifiers, type II). Suggestion (`suggest`), over Vin min and max at full and the lightest load:
- divider for the output;
- zero at the lowest double pole of the corners (where the plant's phase reaches −90°);
- crossover a fifth of that, at the corner with the most gain there;
- pole at a tenth of the lowest operating frequency;
- then the gain comes down until every corner keeps its margins plus 5° and 2 dB, for the standard values. A lightly damped double pole peaks above the crossover and sets this.

Below the double pole the plant is flat, so the loop is an integrator with about 90° of margin.

Checks at the same corners: setpoint, the wrong side of the gain peak (a higher frequency raises the output), a tank mode that does not decay, no crossover, phase margin at least 45°, gain margin at least 10 dB.

Worked numbers, 360-420 V → 24 V / 12.5 A, 200 kHz resonance, ETD39 3C94, starting parts, K_vco 50 kHz/V (a guess). From the app's own numbers:

| Corner | f | R series | R out | DC gain | Double pole | Crossover | PM | GM |
|---|---|---|---|---|---|---|---|---|
| Half, 360 V, full | 169 kHz | 0.84 Ω | 30 mΩ | 13.4 dB | 6.1 kHz | 558 Hz | 91° | 14 dB |
| Half, 420 V, full | 224 kHz | 0.80 Ω | 50 mΩ | 9.8 dB | 9.9 kHz | 367 Hz | 90° | 30 dB |
| Half, 360 V, 20 % | 173 kHz | 0.70 Ω | 31 mΩ | 13.8 dB | 6.5 kHz | 589 Hz | 92° | 14 dB |
| Half, 420 V, 20 % | 237 kHz | 0.71 Ω | 101 mΩ | 5.1 dB | 10.8 kHz | 212 Hz | 89° | 46 dB |
| Full, 360 V, full | 175 kHz | 1.90 Ω | 17 mΩ | 13.1 dB | 9.2 kHz | 866 Hz | 91° | 13 dB |
| Full, 420 V, 20 % | 255 kHz | 1.56 Ω | 117 mΩ | 2.5 dB | 20.3 kHz | 254 Hz | 88° | 58 dB |

So the suggestion is deliberately slow: a crossover of a few hundred hertz, with the gain margin at the double pole the limit. A faster loop needs more phase around that pole (a type III network, or current-mode or charge control), which is not modelled here. Tab 7 has no load-step estimate.

## 5. Assumptions and limits
- F1 Direct frequency control with a linear oscillator (K_vco). Charge control and hybrid hysteretic control are different plants and are not modelled.
- F2 The series resistance is taken as one lumped R in series with Lr, including what is really on the secondary side.
- F3 The diode drop is constant in the map. The output voltage in the map is V_o + drops·V_f.
- F4 The output-side coupling treats the half-period mean current as the current into the bank; the ripple's interaction with the operating point is not included. Good to about a quarter of the operating frequency, the sweep's top.
- F5 Core loss, Coss and the dead time are not in the map.
- F6 The optocoupler, the amplifier's own poles, frequency limits and burst mode are not modelled.
- F7 Starting values for K_vco, the reference and g_m are guesses.
- F8 The bus ripple's path to the output (audio susceptibility) is not modelled.
