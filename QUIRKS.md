# Modelling choices

Decisions that are easy to get wrong in a power-supply calculator, and what this program does.

| Topic | Here |
|---|---|
| Constants | exact π and µ0; the switching frequency is not rounded |
| Flyback with several outputs | every output is a secondary: N_s = round(N1·(Vout + Vf) / V_R) |
| Flyback right-half-plane zero | uses the reflected voltage and the total secondary power |
| Gap | sized from the target inductance, fringing included |
| Temperature | solved with the losses (T = T_ambient + P(T)·R_th), not taken at the allowed rise |
| Copper loss | R_dc·I_avg² + R_ac·I_ac²: the AC factor is not applied to the DC part |
| Proximity effect | a field ratio per winding section, so split and multi-output builds differ from a lone winding |
| Wire suggestion | the lowest-loss wire that fits the winding's share of the window |
| FET turn-off voltage | Vin + clamp voltage; turn-on at Vin + V_R in continuous and Vin in discontinuous conduction |
| Synchronous rectifier body diode | the secondary current and the dead times |
| Gate drive | checks VGS > Vmiller > VGS(th) and the peak gate current |
| RCD clamp | designed from the power stage; k > 1 checked; clamp power and peak voltage shown; k = 2 by default |
| FET output capacitance | a linear capacitor at one voltage (enter an effective value) |
| Capacitor current sharing | over all harmonics, with I²·ESR losses and ripple from the bank impedance |
| Bulk capacitor RMS current | closed-form integrals for an ideal bridge |
