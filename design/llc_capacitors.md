# LLC capacitors (slice 9, tab 5)

`opd_core::llc_capacitors`, tab `crates/opd-app/src/llc_caps_tab.rs`. Written 2026-11-05. The tank comes from `design/llc_stage.md`. Banks, current sharing and ripple are the shared capacitor model (`capacitors::bank_currents`, `bank_voltage`; `design/ni_capacitors.md`).

## 1. What each bank carries
Waveforms from the exact tank (`llc::trace`, 200 samples per half period), one period of the point's own operating frequency:

| Bank | Current | Limit |
|---|---|---|
| Input | AC part of the source-node current: i_r during the upper switch's half period (half bridge), or i_r rectified by the bridge (full bridge) | ripple as a share of Vin min (2 %), voltage at Vin max |
| Output | AC part of the rectified output current, half-sine pulses at 2·f; the load is constant | ripple as a share of Vout (1 %), voltage |
| Resonant Cr | i_r | capacitance against tab 2 (5 %), peak voltage, part current |

The traces agree with the stage: AC RMS of the input and output traces against `Point::i_cin_rms` and `i_cout_rms`, Cr's against `ir.rms`, the input's mean against `i_source`, the output's against the load (`traces_match_the_stage`, within 0.2 %).

## 2. The output capacitor's load
There is no output inductor, so the bank takes the whole AC part of the rectifier's pulses. For a half sine I_ac = I_o·√(π²/8 − 1) ≈ 0.48·I_o at the resonance, and more below it: 8.2 A RMS for a 12.5 A output at 360 V here. This usually sets the bank, through the part's ripple-current rating and the ESR need (ripple limit / pulse peak). Enter the parts' ratings: 0 means not checked, and the starting parts have none.

## 3. Resonant capacitor
Cr is part of the tank, so its AC voltage is not a ripple to limit: it is what the design asks for. The parts entered are the Cr the tank is built with: `App::llc_built` takes the bank's capacitance, so tab 2's corners and operating point follow it once the tab has been opened. Before that, tab 2's design value is used.

Voltage: the half bridge's single Cr holds Vin/2 plus its AC voltage; the full bridge's holds no DC (test against the mean of the trace). The rating is checked against the peak at Vin min and max, full load. The AC voltage RMS is shown so it can be compared with the part's AC rating at the operating frequency, which falls well below its DC rating; there is no field for that rating.

Starting bank (`e12_parallel`): the fewest parallel parts of one E12 value within 5 % of tab 2's Cr. "Size the parts for tab 2's Cr" applies the same rule again, when tab 2 has moved.

## 4. Checks
Empty bank; part current above its rating; input or output ripple above the limit at Vin min or max, full load; voltage above the derated rating (Vin max, Vout, Cr's peak); Cr's parts more than 5 % from tab 2.

Worked numbers, 360-420 V → 24 V / 12.5 A, 200 kHz resonance, starting banks. From the app's own numbers, not measured:

| Point | I_in | I_out | I_Cr | Input ripple | Output ripple | Cr AC RMS / peak | ESR loss in / out / Cr |
|---|---|---|---|---|---|---|---|
| Half, 360 V | 1.25 A | 8.15 A | 2.13 A | 3.2 V | 107 mV | 102 / 326 V | 0.02 / 0.32 / 0.05 W |
| Half, 420 V | 1.23 A | 5.60 A | 2.02 A | 2.4 V | 68 mV | 73 / 313 V | 0.02 / 0.15 / 0.04 W |
| Full, 360 V | 1.15 A | 8.50 A | 1.43 A | 1.4 V | 109 mV | 136 / 197 V | 0.01 / 0.35 / 0.04 W |
| Full, 420 V | 1.07 A | 6.14 A | 1.29 A | 1.0 V | 73 mV | 91 / 127 V | 0.01 / 0.18 / 0.03 W |

Starting banks here: half bridge Cr 2 × 10 nF for 19.1 nF (resonance 2.3 % low), full bridge 1 × 10 nF for 9.55 nF; input 1 µF film; output 3 × 100 µF polymer plus a 22 µF ceramic.

## 5. Assumptions and limits
- K1 The source supplies only the average. The bank is the high-frequency one: the bus's bulk capacitor and its hold-up belong to the stage in front, and the bus's low-frequency ripple is not an input to the tank.
- K2 The load draws a constant current; a load step and the bank's role in the loop are tab 7's.
- K3 A single series Cr. The split pair (two capacitors across the input, each half the value) changes the input bank's current and each part's voltage, and is not modelled.
- K4 Cr's tolerance, its change with temperature and with DC bias are not swept. Enter the effective value of a ceramic.
- K5 Cr's peak is checked at Vin min and max, full load. Start-up and overload can go well above it, and the controller's limits are what protect it there. The starting rating has no allowance for that.
- K6 The bank model's ESR is one value per part, taken as constant over the harmonics and the frequency range; the ESL edge spikes are left out of the ripple.
- K7 Tank waveforms without the dead time (L3 of the stage note).
- K8 The starting parts are made-up typical values, with no ripple-current rating, so that check is off until a rating is entered.
