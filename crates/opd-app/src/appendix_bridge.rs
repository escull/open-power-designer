// SPDX-License-Identifier: GPL-3.0-or-later
//! The bridge family's report appendix (slice 5): title, design note, body per section; one paragraph per line, lines starting with
//! "= " are equations. The source of truth is the design notes named in each section.

pub const SECTIONS_BRIDGE: &[(&str, &str, &str)] = &[
    (
        "Br1 Power stage (tab 2)",
        "design note: design/bridge_stage.md (B1-B14)",
        "The primary (push-pull, half bridge, full bridge) drives the transformer with alternating pulses of t_on, ±V_p, with a zero-voltage interval of T/2 − t_on after each; the secondary (centre-tapped, full-bridge rectifier, current doubler) makes the output side a buck unit:
        = V_p = Vin (push-pull, full bridge) or Vin/2 (half bridge),   V_sec = V_p/n
        = phase-shifted bridge: Lk and Lm divide the primary voltage, V_sec = k·Vin/n with k = Lm/(Lm + Lk), and the unit's inductance is L + k·Lk/n²
        = centre tap: unit period T/2, V' = V_sec − Vf, one inductor at 2·fsw;   full-bridge rectifier: V' = V_sec − 2·Vf;   current doubler: unit period T, current Io/2, two inductors at fsw half a period apart
        = CCM: D_unit = (Vout + Vf_unit)/V',   t_on = D_unit·T_unit,   ΔI = (V' − Vout)·t_on/L
        The magnetising current swings I_m/2 either way over a pulse and is held between pulses; the secondary carries n·i_m while the primary is open:
        = I_m = V_p·t_on/Lm,   primary: w/n + i_m during a pulse, 0 otherwise
        Switch off-state voltage: push-pull 2·Vin plus the leakage spike, bridges Vin plus a body-diode drop:
        = v_spike = I_off·√(L_leak/C_node)
        A pulse mismatch δ puts a DC voltage across the primary loop (zero where a capacitor blocks it) and DC bias in the core:
        = V_dc = V_p·δ·t_on/T,   I_dc = V_dc/R_loop
        Suggestions: the turns ratio for the max duty per switch at Vin min, Lm for the magnetising current, L for the ripple target:
        = n = c·D_max·(V_p/Vin)·Vin_min/(Vout + Vf_unit + v_x)   (c = 2 centre tap and full-bridge rectifier, 1 doubler),   Lm = n²·(Vout + Vf_unit)·T_unit/(k_m·I_unit)
        (v_x = P_x/Iout with the losses fed back, L7; 0 otherwise.)",
    ),
    (
        "Br2 Transformer (tab 3, top)",
        "design note: design/bridge_transformer.md (T1-T9); the core, loss, winding and thermal models are the flyback transformer's (design/flyback_transformer.md)",
        "The flux swings both ways around zero, by the volt-seconds of one pulse; N1 is one half of a push-pull primary, N2 one half of a centre-tapped secondary:
        = λ = V_p·t_on (phase-shifted bridge: k·Vin·t_eff),   ΔB = λ/(N1·Ae),   B_pk = (λ/2 + Lm·I_dc)/(N1·Amin)
        = P_core = Pv(f, ΔB/2, T)·Ve + π·f²·(ΔB/2)²·Ae·Ve/(4·ρ)
        Turns from the B peak limit (the lower of 80 % of Bsat and the core-loss budget), the secondary rounded up so the ratio as built does not exceed n:
        = N1 = ⌈λ_max/(2·B_lim·Amin)⌉,   N2 = ⌈N1/n⌉,   Lm = µ0·µe·N1²·Ae/le
        Series half-windings are wound as pairs: layers, height and DC resistance of (halves × N) turns, each half carrying its own current. Copper loss per winding from its RMS current with the AC resistance factor; temperature T = Ta + P(T)·Rth by iteration.",
    ),
    (
        "Br3 Output inductor(s) (tab 3, bottom)",
        "design notes: as the buck family's inductor (design/inductor_parts.md, design/powder_cores.md, the transformer model for a ferrite core)",
        "The buck family's inductor choices (gapped ferrite, powder toroid, off-the-shelf part) on the output side, a buck at the secondary voltage less the diode drops with the ratio as built. A current doubler has two identical inductors, each carrying half the output current.",
    ),
    (
        "Br4 Switches and rectifiers (tab 4)",
        "design note: design/bridge_switching.md (Y1-Y11); the loss models are the buck family's (design/ni_switching.md) and the rectifiers' (design/flyback_rectifiers.md)",
        "Main FETs (two or four, one part), hard-switched at the rail:
        = I_on = lo/n − I_m/2 + I_dc,   I_off = hi/n + I_m/2 + I_dc,   V_on = Vin
        = P_cond = I_rms²·R_DS(on)·k_hot,   P_on = ½·Vin·I_on·t_rise·fsw,   P_off = ½·(Vin + overshoot)·I_off·t_fall·fsw,   P_Coss = ½·C_oss·Vin²·fsw
        Phase-shifted bridge: the node capacitance C = 2·C_node takes the current as the channel closes (I_off: the leg's turn-off current):
        = P_off = I_off²·t_fall²/(24·C)·fsw while the drain stays below Vin within t_fall; the full overlap with the rail clamp otherwise
        Push-pull leakage clamp (RC / RCD across each switch) at V_c = 2·Vin·(1 + margin), absorbing the leakage energy:
        = P_clamp = ½·L_leak·I_off²·fsw·V_c/(V_c − 2·Vin)
        Rectifier devices (two or four), each carrying the pulse current once per period:
        = diode: P = V_F·I_avg + r_d·I_rms² + ½·Qrr·V_R·fsw (CCM), and as much again shared by the main FETs;   synchronous FET: I_rms²·R_DS(on)·k_hot + body diode in the dead times + ½·C_oss·V_R²·fsw
        A synchronous FET is suggested where it saves at least 1 % of the output power and 0.2 W.",
    ),
    (
        "Br5 Capacitors (tab 5)",
        "design note: design/bridge_capacitors.md (C1-C8); banks, sharing and ripple as the buck family's (design/ni_capacitors.md)",
        "Each bank carries the AC part of its current; the source supplies the input's average, the load the output's:
        = input: the primary current in both pulses (upper switch only for the half bridge);   output: the output inductor current(s);   mid: the primary current (blocking capacitor) or half of it (each half-bridge split capacitor)
        = C_need = Q_pp/ΔV_limit,   ESR_need = ΔV_limit/I_pp
        The half bridge's split capacitor and the full bridge's blocking capacitor take the DC voltage of a pulse mismatch and the ripple of the pulse charge; their capacitance is the stage's (tab 2).",
    ),
    (
        "Br6 Losses, efficiency and temperatures (tab 6)",
        "design note: design/bridge_losses.md (L1-L8); as the forward family's (design/forward_losses.md, E1-E11)",
        "The budget collects the transformer, output inductor(s), main FETs, leakage clamp, rectifiers, capacitor ESR, gate drives and the sense resistor:
        = P_loss = Σ items,   η = P_out/(P_out + P_loss)
        With the losses fed back, those that cost volt-seconds on the power path lengthen the pulses, as a drop on the output inductor path (split between a doubler's two units); the others are drawn from the source as a DC input current only:
        = P_x = conduction + copper + switch turn-on / turn-off + rectifier excess over Vf·I + sense resistor,   v_x = P_x/I_L
        = P_in,x = cores + C_oss + recovery + clamp + ESR,   I_source += P_in,x/Vin
        Solved by substitution and secant steps at the corners and the sliders' point, bilinear on a 7 × 8 grid elsewhere. Junction temperatures from each device's thermal path:
        = T_j = T_a + P·R_ja   (free air),   T_j = T_a + P·(R_jc + R_cs + R_sa)   (heatsink)",
    ),
    (
        "Br7 Control loop (tab 7)",
        "design note: design/bridge_control.md (H1-H8); the loop is the buck family's (design/ni_control.md, C1-C14)",
        "The buck family's loop on the output side (no RHP zero); a current doubler's two interleaved inductors are one buck with L/2 at twice the frequency carrying the whole current. Current mode senses the primary current: referred to the output inductor current the sense resistor is R_s/n (R_s/(2n) for the doubler), and the magnetising current adds a ramp that starts at −I_m/2 each pulse:
        = R_i = a_cs·R_s/n,   S_e,c = a_cs·(S_e + k·R_s·V_p/Lm),   k = 1 for the sampling, ½ at the operating point
        = m_c = 1 + S_e,c/S_n,   S_n = R_i·(V' − Vout)/L,   Q = 1/(π·(m_c·(1 − D) − 0.5))
        Slope for Q = 1 at Vin min, the magnetising ramp first:
        = ramp = max(0, (m_c − 1)·ΔI_L/n − I_m),   R_s = 0.8·V_cs,max/(I_sw,pk + ramp),   S_e = ramp·R_s/t_on
        Voltage mode is designed at the input where the stage's gain is highest (Vin max). Crossover a tenth of the output stage's frequency; type II (current mode) or type III (voltage mode); R_c for unity loop gain there. Checks at Vin min / max, full and 10 % load, plus the controller's largest duty per switch.",
    ),
    (
        "Br8 Conducted emissions and input filter (tab 8)",
        "design note: design/bridge_emi.md (J1-J6); filter, LISN, limits and suggestion as the buck family's (design/ni_emi.md, E1-E11)",
        "DM source: the current drawn from the input (two equal pulses per period: the even harmonics of fsw). CM source: one switching node through C_par to chassis:
        = push-pull drain: 0 (own pulse),   Vin (zero-voltage intervals),   2·Vin (other pulse);   bridge leg mid-point: Vin,   Vin/2,   0
        = harmonic k: √2·|c_k|·min(1, 1/(π·f·t_edge))
        Per line: |DM| + |CM| into 50 Ω ∥ L_LISN, against the average limit. Not modelled: the transformer's primary-to-secondary capacitance, the leakage spike's ringing, the legs' cancellation in a full bridge beyond the capacitance unbalance.",
    ),
];
