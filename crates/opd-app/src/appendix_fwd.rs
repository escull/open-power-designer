// SPDX-License-Identifier: GPL-3.0-or-later
//! The forward family's report appendix (slice 3): title, design note, body per section; one paragraph per line,
//! lines starting with "= " are equations. The source of truth is the design notes named in each section.

pub const SECTIONS_FWD: &[(&str, &str, &str)] = &[
    (
        "Fw1 Power stage (tab 2)",
        "design note: design/forward_stage.md (F1-F10)",
        "A transformer N1:N2 (n = N1/N2) and an output inductor L. The output side is a buck fed from the secondary at V' = Vin/n − Vf:
        = on: v_L = V' − Vout,   off: v_L = −(Vout + Vf)
        = CCM: D = n·(Vout + Vf)/Vin,   ΔI = (V' − Vout)·D/(L·fsw)
        = DCM (ΔI > 2·Io): t_on = √(2·Io·L·(Vout + Vf)/(fsw·(V' − Vout)·(V' + Vf)))
        The primary carries the secondary current / n plus the magnetising current, which rises by I_m during t_on:
        = I_m = Vin·t_on/Lm,   i_sw: lo/n + m0 → hi/n + m1,   (m0, m1) = (0, I_m) or (−I_m/2, +I_m/2) for the active clamp
        The core resets while the switch is off (volt-seconds on the primary):
        = Vin·t_on = V_reset·t_reset
        = single-switch (k = N3/N1): V_reset = (Vin + Vf)/k,   switch Vin + V_reset
        = two-switch: V_reset = Vin + 2·Vf,   each switch Vin + Vf
        = active clamp: V_c = Vin·D/(1 − D) over the whole off-time,   switch Vin/(1 − D)
        The single- and two-switch stages need t_on + t_reset ≤ T. Suggestions: the turns ratio for the tab 1 max duty at Vin min, Lm for a magnetising current k_m of Iout/n, L for the ripple target at Vin max:
        = n = D_max·Vin_min/(Vout + Vf + v_x),   Lm = n²·(Vout + Vf)/(k_m·Iout·fsw)
        (v_x = P_x/Iout with the losses fed back, E10; 0 otherwise.)",
    ),
    (
        "Fw2 Transformer (tab 3, top)",
        "design note: design/forward_transformer.md (X1-X10); the core, loss, winding and thermal models are the flyback transformer's (design/flyback_transformer.md)",
        "The flux follows the volt-seconds; an ungapped ferrite starts from its remanence after the reset, the active clamp swings both ways:
        = λ = Vin·t_on,   ΔB = λ/(N1·Ae)
        = single-, two-switch: B_pk = B_r + λ/(N1·Amin),   active clamp: B_pk = λ/(2·N1·Amin)
        = P_core = Pv(f, ΔB/2, T)·Ve + π·f²·(ΔB/2)²·Ae·Ve/(4·ρ)
        Turns from the B peak limit (the lower of 80 % of Bsat and the core-loss budget), the secondary rounded up so the ratio as built does not exceed n, the reset winding from k:
        = N1 = ⌈λ_max/(ΔB_allowed·Amin)⌉,   N2 = ⌈N1/n⌉,   N3 = round(k·N1)
        = Lm = µ0·µe·N1²·Ae/le
        Copper losses per winding from its RMS current with the AC resistance factor; temperature T = Ta + P(T)·Rth by iteration. The stage then runs with the ratios and Lm as built.",
    ),
    (
        "Fw3 Output inductor (tab 3, bottom)",
        "design notes: as the buck family's inductor (design/inductor_parts.md, design/powder_cores.md, the transformer model for a ferrite core)",
        "The buck family's inductor choices (gapped ferrite, powder toroid, off-the-shelf part) on the output side, a buck at V' = Vin/n − Vf with the ratio as built.",
    ),
    (
        "Fw4 Switches and rectifiers (tab 4)",
        "design note: design/forward_switching.md (W1-W12); the loss models are the buck family's (design/ni_switching.md) and the rectifiers' (design/flyback_rectifiers.md)",
        "Main FET (each one; two in the two-switch stage):
        = I_on = lo/n + m0,   I_off = hi/n + m1,   V_on = Vin (two-switch Vin/2)
        = P_cond = I_rms²·R_DS(on)·k_hot,   P_on = ½·V_on·I_on·t_rise·fsw,   P_off = ½·V_off·I_off·t_fall·fsw,   P_Coss = ½·C_oss·V_on²·fsw
        Reset part: diode(s) V_F·I_avg + r_d·I_rms² (the reset current ends before the next turn-on: no recovery); clamp FET:
        = P_cond = (I_m/2)²/3·(1 − D)·R_DS(on)·k_hot,   P_body = V_SD·(I_m/2)·t_dead·fsw,   P_off = ½·(Vin + V_c)·(I_m/2)·t_fall·fsw
        Rectifier (secondary current over t_on) and freewheeling rectifier (inductor current over t_off), each a diode or a synchronous FET:
        = diode: P = V_F·I_avg + r_d·I_rms² + ½·Qrr·V_R·fsw (when it turns off with current)
        A synchronous FET is suggested where it saves at least 1 % of the output power and 0.2 W.",
    ),
    (
        "Fw5 Capacitors (tab 5)",
        "design note: design/forward_capacitors.md (K1-K8); banks, sharing and ripple as the buck family's (design/ni_capacitors.md)",
        "Each bank carries the AC part of its current; the source supplies the input's average, the load the output's:
        = input: the primary current over t_on, the returned reset current over t_reset;   output: the output inductor current;   clamp: +I_m/2 → −I_m/2 over t_off
        = C_need = Q_pp/ΔV_limit,   ESR_need = ΔV_limit/I_pp
        Clamp capacitor (active clamp): its ripple limit bounds the Lm–C resonance:
        = Q_pp = I_m·t_off/8,   ΔV_c/V_c = t_off²/(8·Lm·C) = (ω0·t_off)²/8,   ω0 = 1/√(Lm·C)",
    ),
    (
        "Fw6 Losses, efficiency and temperatures (tab 6)",
        "design note: design/forward_losses.md (E1-E11); as the buck family's (design/ni_losses.md, L1-L11)",
        "The budget collects the transformer, output inductor, main FET(s), reset part, both rectifiers, capacitor ESR, gate drives and the sense resistor:
        = P_loss = Σ items,   η = P_out/(P_out + P_loss)
        With the losses fed back, those that cost volt-seconds on the power path lengthen the duty, as a drop on the output inductor path; the others are drawn from the source as a DC input current only (E11):
        = P_x = conduction + copper + switch turn-on / turn-off + rectifier excess over Vf·I + sense resistor,   v_x = P_x/I_L
        = P_in,x = cores + C_oss + recovery + reset part beyond its drop + ESR,   I_source += P_in,x/Vin
        = D = n·(Vout + Vf + v_x)/Vin   (CCM)
        Solved by substitution and secant steps at the corners and the sliders' point, bilinear on a 7 × 8 grid elsewhere. Junction temperatures from each device's thermal path:
        = T_j = T_a + P·R_ja   (free air),   T_j = T_a + P·(R_jc + R_cs + R_sa)   (heatsink)",
    ),
    (
        "Fw7 Control loop (tab 7)",
        "design note: design/forward_control.md (G1-G8); the loop is the buck family's (design/ni_control.md, C1-C14)",
        "The buck family's loop on the output side (no RHP zero). Current mode senses the main switch: referred to the output inductor current the sense resistor is R_s/n, and the magnetising current adds a ramp:
        = R_i = a_cs·R_s/n,   S_e,c = a_cs·(S_e + k·R_s·Vin/Lm),   k = 1 (k = ½ in the operating point of the active clamp)
        = m_c = 1 + S_e,c/S_n,   S_n = R_i·(V' − Vout)/L,   Q = 1/(π·(m_c·(1 − D) − 0.5))
        Slope for Q = 1 at Vin min, the magnetising ramp first:
        = ramp = max(0, (m_c − 1)·ΔI_L/n − I_m),   R_s = 0.8·V_cs,max/(I_sw,pk + ramp),   S_e = ramp·R_s/t_on
        Voltage mode is designed at the input where the stage's gain is highest (Vin max). Crossover fsw/10; type II (current mode) or type III (voltage mode); R_c for unity loop gain there. Checks at Vin min / max, full and 10 % load, plus the controller's largest duty.",
    ),
    (
        "Fw8 Conducted emissions and input filter (tab 8)",
        "design note: design/forward_emi.md (H1-H6); filter, LISN, limits and suggestion as the buck family's (design/ni_emi.md, E1-E11)",
        "DM source: the current drawn from the input (primary current over t_on, reset current returned). CM source: the main switch's drain through C_par to chassis:
        = drain: 0 (t_on),   the off-state voltage while the core resets,   then Vin (single-switch) or Vin/2 (two-switch)
        = harmonic k: √2·|c_k|·min(1, 1/(π·f·t_edge))
        Per line: |DM| + |CM| into 50 Ω ∥ L_LISN, against the average limit. Not modelled: the transformer's primary-to-secondary capacitance, the leakage spike and the post-reset ringing.",
    ),
];
