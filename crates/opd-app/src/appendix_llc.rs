// SPDX-License-Identifier: GPL-3.0-or-later
//! The LLC family's report appendix (slice 9): title, design note, body per section; one paragraph per line, lines starting with "= " are equations. The source of truth is the design notes named in each section.

pub const SECTIONS_LLC: &[(&str, &str, &str)] = &[
    (
        "Ll1 Power stage (tab 2)",
        "design note: design/llc_stage.md (L1-L5)",
        "The bridge drives the series tank by ±V_s (half bridge V_s = Vin/2, full bridge V_s = Vin). The output clamps the magnetising inductance while a rectifier conducts, so the tank is piecewise linear and solved exactly in the time domain:
        = power mode: Lm clamped at ±V_cl,   V_cl = n·(Vout + drops·Vf),   Lr and Cr ring round V_s ∓ V_cl,   ω1 = 1/√(Lr·Cr)
        = free mode: i_r = i_m,   Lr + Lm ring with Cr round V_s,   ω2 = 1/√((Lr + Lm)·Cr),   until the voltage across Lm reaches the clamp
        The periodic steady state has half-wave symmetry. The operating frequency for a Vin and a load is found by a Newton solve on the state and the frequency together, from four equations:
        = x(T/2) = −x(0),   mean output current = load current
        The zero-voltage turn-on needs the current at the switching instant to swing the node within the dead time:
        = t_tr = 2·C_eq·Vin/I_off ≤ t_dead
        Suggestions: unity gain at the middle of the input range; the largest Q whose first-harmonic peak gain reaches the margin times the gain needed at Vin min, full load; Lm capped for the zero-voltage swing, Lr and Cr scaled to hold Lm/Lr at the resonance:
        = n = Vin,avg·(V_s/Vin)/(Vout + drops·Vf),   Lm ≤ n·V'·t_dead/(8·C_eq·Vin,max·f·margin)",
    ),
    (
        "Ll2 Transformer (tab 3, top)",
        "design note: design/llc_transformer.md (X1-X9); the core, loss, winding and thermal models are the flyback transformer's (design/flyback_transformer.md)",
        "The flux follows the magnetising current, largest at the lowest operating frequency:
        = λ = Lm·I_m,pk,   B_pk = λ/(N1·Amin),   ΔB = 2·λ/(N1·Ae)
        = P_core = Pv(f, ΔB/2, T)·Ve + π·f²·(ΔB/2)²·Ae·Ve/(4·ρ)
        Turns from the B peak limit, raised until the whole-turns ratio is within 2 % of n; the gap sets the primary inductance:
        = N1 = ⌈λ_max/(B_lim·Amin)⌉,   N2 = round(N1/n),   L_p = Lm + L_leak
        The leakage is estimated from the winding build (concentric windings), or a measured value takes its place:
        = L_leak = µ0·MLT/b·∫m²dx
        As built: n from the turns, Lm = L_p − L_leak, Lr = L_leak + L_ext.",
    ),
    (
        "Ll3 Resonant inductor (tab 3, bottom)",
        "design note: design/llc_transformer.md section 4",
        "What Lr needs beyond the leakage, none below 2 % of Lr; the flux swings both ways around zero with the resonant current:
        = L_ext = Lr − L_leak,   N = ⌈L_ext·I_pk/(B_lim·Amin)⌉,   B_pk = L·I_pk/(N·Amin)",
    ),
    (
        "Ll4 Switches and rectifiers (tab 4)",
        "design note: design/llc_switching.md (S1-S8)",
        "Main FETs (two or four, one part), at the point's own frequency. At turn-off the node capacitance takes the current as the channel closes:
        = E_off = I²·t_fall²/(24·C),   C = 2·C_eq,   when the rail is not reached within t_fall
        = P_cond = I_rms²·R_DS(on)·k_hot,   P_body = V_SD·I_off·(t_dead − t_tr)·f,   P_on, P_Coss only when the zero-voltage swing fails, at the voltage left on the drain
        Rectifiers (two or four). A diode's recovery only where the half period ends with it still conducting, above the resonance. A synchronous FET's body diode carries the half sine's slow start and end:
        = diode: V_F·I_avg + r_d·I_rms²,   synchronous FET: I_rms²·R_DS(on)·k_hot + V_SD·(½·s·t_on² + ½·s·t_off² + I_end·t_off)·f + ½·C_oss·V_R²·f,   s = π·I_pk/t_cond",
    ),
    (
        "Ll5 Capacitors (tab 5)",
        "design note: design/llc_capacitors.md (K1-K8); banks, sharing and ripple as the buck family's (design/ni_capacitors.md)",
        "Each bank carries the AC part of its current from the exact tank; the source supplies the input's average, the load the output's:
        = input: i_r in the upper switch's half period (half bridge), or rectified by the bridge (full bridge);   output: the rectified output current;   Cr: i_r
        The output bank has no inductor in front of it, so it carries the pulses' whole AC part. Cr is part of the tank: its parts set the tank's Cr as built; its peak voltage holds Vin/2 under the AC part in a half bridge.",
    ),
    (
        "Ll6 Losses, efficiency and temperatures (tab 6)",
        "design note: design/llc_losses.md (E1-E7)",
        "The budget collects the transformer, resonant inductor, main FETs, rectifiers, capacitor ESR and gate drives:
        = P_loss = Σ items,   η = P_out/(P_out + P_loss)
        With the losses fed back, those on the tank's series path act as a drop at the output clamp; the others are drawn from the source:
        = P_x = conduction + copper + Cr and output ESR + rectifier excess over the tab 1 drop,   ΔV = P_x/I_load
        = P_in,x = cores + FET switching and dead-time losses + input ESR,   I_source += P_in,x/Vin
        Solved by substitution and secant steps at the corners and the sliders' point, bilinear on a 5 × 7 grid elsewhere.",
    ),
    (
        "Ll7 Control loop (tab 7)",
        "design note: design/llc_control.md (F1-F8)",
        "The plant is the exact half-period map linearised by finite differences, with the tank's ohmic losses as a real series resistance, and the output bank with the load:
        = δx' = A·δx + B·δT + E·δv,   δi = C·δx + D_t·δT + D_v·δv
        = δv/δT = Z·G_t/(1 − Z·G_v),   z = e^(s·T/2),   δT = −(T/2f)·δf,   δf = K_vco·δCOMP
        The tank is close to a voltage source with output resistance about R/n²; its effective inductance forms a double pole with the output capacitor. Type II: the zero at the lowest double pole of the corners, the crossover a fifth of that, the gain lowered until every corner keeps its margins.",
    ),
    (
        "Ll8 Conducted emissions and input filter (tab 8)",
        "design note: design/llc_emi.md (M1-M6); filter, LISN, limits and suggestion as the buck family's (design/ni_emi.md, E1-E11)",
        "Harmonics of the point's own frequency. DM source: the current drawn from the input. CM source: one leg's mid-point, a 50 % square wave, through C_par to chassis:
        = harmonic k: √2·|c_k|·min(1, 1/(π·f·t_edge)),   t_edge = t_tr at zero-voltage switching
        Per line: |DM| + |CM| into 50 Ω ∥ L_LISN, against the average limit, applied at the DC input. Behind a PFC stage the measurement is at the AC line. Not modelled: the transformer's primary-to-secondary capacitance, ringing at the rectifier's turn-off.",
    ),
];
