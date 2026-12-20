// SPDX-License-Identifier: GPL-3.0-or-later
//! The buck / boost family's report appendix (slice 2): title, design note, body per section; one paragraph per
//! line, lines starting with "= " are equations. The source of truth is the design notes named in each section.

pub const SECTIONS_NI: &[(&str, &str, &str)] = &[
    (
        "B1 Power stage (tab 2)",
        "design note: the non-isolated stage model (opd-core nonisolated)",
        "Each stage is one inductor between an on-time voltage a and an off-time voltage b:
        = buck, synchronous buck:  a = Vin − Vout,  b = Vout + Vf   (Vf = 0 for the synchronous buck)
        = boost:  a = Vin,  b = Vout + Vf − Vin
        = inverting buck-boost:  a = Vin,  b = |Vout| + Vf
        CCM (volt-second balance) and the inductor's average current:
        = D = b/(a + b),   ΔI = a·D/(L·fsw),   I_L = Io (buck) or Io/(1 − D) (boost, inverting)
        DCM (charge balance on the output):
        = t_on² = 2·Io·L·b/(a·(a + b)·fsw) (buck),   t_on² = 2·Io·L·b/(a²·fsw) (boost, inverting),   t_off = t_on·a/b
        The switch carries the inductor current in t_on, the rectifier in t_off; the synchronous buck is always continuous. Suggested inductance: the ripple target where the ripple share is largest (Vin max; the boost at D = 1/3 or the nearest end of the range):
        = L = a·D/(fsw·ripple·I_L)
        Right-half-plane zero (CCM):
        = boost: f = (1 − D)²·Vout/(2π·L·Io),   inverting: f = (1 − D)²·Vout/(2π·D·L·Io)",
    ),
    (
        "B2 Inductor (tab 3)",
        "design notes: design/inductor_parts.md, design/powder_cores.md; the ferrite core uses the transformer model (design/flyback_transformer.md)",
        "Ferrite core with a gap: one winding on the transformer model; flux and turns as for the transformer:
        = B_pk = L·I_pk/(N·Amin),   ΔB = L·ΔI/(N·Ae),   b_ac = ΔB/2
        Off-the-shelf part: the datasheet L(I) curve; the stage runs at the chord of the flux linkage over the current swing:
        = L_stage = (Λ(I_hi) − Λ(I_lo))/(I_hi − I_lo),   Λ(i) = ∫₀ⁱ L(i') di'
        = P = DCR(T)·I_rms² + k·f^a·ΔI^b,   Rth = ΔT_rated/(DCR(25 °C + ΔT_rated)·Irms_rated²)   (GUESS)
        Powder toroid (distributed gap): permeability roll-off and loss in the makers' published forms:
        = µ/µi = 1/(a + b·H^c),   H = N·I/le,   L(I) = AL·N²·µ(H)/µi
        = Pv = k·B^x·f^y (B = peak AC flux),   ΔT = (P/A)^0.833   (mW, cm²)",
    ),
    (
        "B3 Switch and rectifier (tab 4)",
        "design note: design/ni_switching.md (assumptions S1-S12)",
        "Gate-charge switching times:
        = t_rise = (Qgs − Qg(th))·Rg/(V_GS − (V_miller + V_th)/2) + Qgd·Rg/(V_GS − V_miller)
        = t_fall = Qgd·Rg/V_miller + (Qgs − Qg(th))·Rg/((V_miller + V_th)/2)
        Main FET losses (I_on = inductor valley, 0 in DCM; V_on in DCM = V_settled + (V_off − V_settled)·exp(−t_zero/τ), τ = 2·Q·√(L·C), Q = 5, the ring's envelope):
        = P_cond = I_sw,rms²·R_DS(on)·k_hot,   P_on = ½·V_on·I_on·t_rise·fsw,   P_off = ½·V_sw·I_pk·t_fall·fsw
        = P_Coss = ½·(C_oss + C_oss,sync)·V_on²·fsw,   P_rr = ½·Qrr·V·fsw (and as much in the diode),   P_gate = Qg·V_GS·fsw
        Soft turn-on (synchronous rectifier, negative current at turn-on): the node is swung in the dead time before
        = the main FET turns on; with C = C_oss + C_oss,sync the voltage left is V_res = max(√(V_on² − L·I_on²/C), V_on − |I_on|·t_dead/C)
        = (energy and time limits), P_Coss = ½·C·V_res²·fsw, and no loss at all when V_res = 0 (full soft turn-on)
        Rectifier: diode V_F·I_avg + r_d·I_rms²; synchronous FET: channel I²·R_DS(on)·k_hot between the dead times, body diode V_SD·|I| in them, gate drive Qg·V_GS·fsw.",
    ),
    (
        "B4 Capacitors (tab 5)",
        "design note: design/ni_capacitors.md (assumptions A1-A9); sharing as the flyback (design/flyback_capacitors.md)",
        "The input bank carries the AC part of the switch current (buck, inverting) or of the inductor current (boost); the output bank the AC part of the inductor current (buck) or of the rectifier current (boost, inverting). Each harmonic n of that current divides between the part types by admittance:
        = I_k,n = I_n·|Y_k(f_n)/Σ_j Y_j(f_n)|,   Z_k = (ESR + j(2πf·ESL − 1/(2πf·C)))/count,   P_k = I_k²·ESR/count
        What a bank needs for a ripple limit ΔV (from the charge swing and the current swing of its own current):
        = C ≥ Q_pp/ΔV,   ESR ≤ ΔV/I_pp,   Q_pp = max − min of ∫(i − ī) dt
        = buck output: Q_pp = ΔI_L/(8·fsw),   buck input (CCM): Q_pp ≈ Io·D·(1 − D)/fsw
        Bank ESR shown = Re(Z_bank(fsw)). Voltage check: DC ≤ derating × rating.",
    ),
    (
        "B5 Losses, efficiency and temperatures (tab 6)",
        "design note: design/ni_losses.md (assumptions L1-L10)",
        "Efficiency from the sum of the tabs' losses at the same operating point (the real rectifier loss replaces the ideal Vf·I drop):
        = η = P_out/(P_out + P_loss)
        The losses the stage carries act as an equivalent drop v_x on the inductor path in both phases:
        = a → a − v_x,   b → b + v_x,   v_x·I_L,avg = P_x
        = Vin·I_source = P_out + Vf·I_rect + v_x·I_L,avg   (exact, CCM and DCM)
        = P_x = P_loss − Vf·I_rect − P_input caps − P_gate drives
        The synchronous buck stays in CCM, its light-load current mostly ripple: v_x·I_L,rms = P_x there, the rest of P_x a DC input current.
        P_x is solved by substitution and secant steps until it equals the losses it causes; a table over Vin and load holds the solution for every tab.
        Junction temperatures:
        = free air: T_j = T_a + P·R_ja;   heatsink: T_j = T_a + P·(R_jc + R_cs + R_sa);   cold wall: T_j = T_wall + P·(R_jc + R_cs)",
    ),
    (
        "B6 Control loop (tab 7)",
        "design note: design/ni_control.md (assumptions C1-C12)",
        "Voltage mode, CCM (canonical averaged circuit, Z_o = R ∥ Z_C of the output bank):
        = G_vc = (1/V_m)·e(s)·M·Z_o/(Z_o + s·L_e + R_e)
        = buck: e·M = Vin, L_e = L;   boost: e·M = V/D'·(1 − s·L/(D'²·R)), L_e = L/D'²;   inverting: e·M = V/(D·D')·(1 − s·D·L/(D'²·R)), L_e = L/D'²
        Peak current mode (and voltage mode in DCM): a current source into the load and the bank, with the RHP zero and the sampling double pole:
        = G_vc = g_m/(1/R + g_out + Y_C(s))·(1 − s/ω_z)·F_h(s),   g_m = ∂I_o/∂v_c,   g_out = −∂I_o/∂V_out
        = F_h = 1/(1 + s/(ω_n·Q) + s²/ω_n²),   ω_n = π·fsw,   Q = 1/(π·(m_c·D' − 0.5)),   m_c = 1 + S_e/S_n
        Compensator Z_f = (R_c + 1/sC_c) ∥ 1/sC_hf; Z_t = R_t ∥ (R_ff + 1/sC_ff):
        = op-amp: G_c = Z_f/Z_t;   gm amplifier: G_c = g_m,ea·Z_f·R_b/(R_b + Z_t)
        Suggestions at Vin min, full load (voltage mode CCM at the corner with the highest stage gain: Vin max for the buck): crossover min(fsw/10, f_RHPZ/5); slope for Q = 1; type II for current mode (zero on the stage pole), type III for voltage mode (zeros at f_0/2 and f_0); R_c for unity loop gain at the crossover.",
    ),
    (
        "B7 Conducted emissions and input filter (tab 8)",
        "design note: design/ni_emi.md (assumptions E1-E10); transfers as the flyback (design/flyback_emi.md)",
        "Sources: the harmonics of the stage's input current (DM) and of the switch node voltage through its capacitance to chassis (CM), each cut by the edge envelope:
        = I_k (RMS) = √2·|c_k|·min(1, 1/(π·f_k·t_edge))
        LISN per line 50 Ω ∥ L_LISN (50 µH for CISPR 32, 5 µH for CISPR 25); total per line |DM| + |CM| against the average limit.
        Suggested filter: the smallest E12 inductances that meet the margin (Y capacitors before a CM choke); damping across the input bank at Erickson's optimum:
        = C_d = n·C,   R_d = √(L/C)·√((2 + n)(4 + 3n)/(2n²(4 + n)))
        Stability (Middlebrook): the filter's output impedance at least 6 dB below the converter's input resistance
        = |Z_out| < ½·Vin_min²/P_in",
    ),
    (
        "B8 Report (tab 9)",
        "this report",
        "Status and problems of every tab, the key results at Vin min and max, the bill of materials with the design's stresses as ratings (capacitors and FETs with the tabs' derating, resistors at twice their loss).",
    ),
];
