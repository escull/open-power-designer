// SPDX-License-Identifier: GPL-3.0-or-later
//! The SEPIC's report appendix (slice 6): title, design note, body per section; one paragraph per line, lines starting with "= " are
//! equations. The source of truth is the design notes named in each section (design/sepic_*.md).

pub const SECTIONS_SEPIC: &[(&str, &str, &str)] = &[
    (
        "S1 Power stage (tab 2)",
        "design note: design/sepic_stage.md (assumptions E1-E12)",
        "One switch to ground, one diode into the output, L1 from the source to the switch node, the coupling capacitor C1 from the switch node to the diode node, L2 from the diode node to ground. With V_o' = V_out + V_f (+ the fed-back loss drop) and C1 charged to V_in:
        = both inductors see V_in in the on-time and −V_o' in the off-time:  D = V_o'/(V_o' + V_in),   Δi1 = V_in·t_on/L1,   Δi2 = V_in·t_on/L2
        = averages: I_L1 = V_o'·I_o/V_in,   I_L2 = I_o;   switch and diode carry i1 + i2
        DCM (the diode current reaches zero, i1 = −i2 circulates while idle), from the charge balance on the output:
        = t_on = √(2·I_o·(L1∥L2)·V_o'/fsw)/V_in,   t_off = t_on·V_in/V_o'
        Coupled windings of equal self-inductance L_w and coupling k carry the same ripple and behave as separate inductors of L_w·(1 + k):
        = Δi = V·t/(L_w·(1 + k))
        Suggested inductances at V_in max, where the ripple is largest, and C1 at V_in min:
        = L1 = V_in,max·D/(fsw·r1·I_L1),   L2 = V_in,max·D/(fsw·r2·I_o),   C1 = V_o'·I_o/((V_o' + V_in,min)·fsw·ΔV_C1)
        Right-half-plane zero (CCM): the smallest positive root of
        = C1·s³ − R_r·(a + b)·C1·s² + D·b·s − R_r·a·b = 0,   a = 1/L1,  b = 1/L2,  R_r = R·(1 − D)²/D",
    ),
    (
        "S2 Inductors (tab 3)",
        "design note: design/sepic_inductor.md (assumptions S1-S6); ferrite core as the transformer model (design/flyback_transformer.md)",
        "Separate inductor on a gapped ferrite core: flux from its own current, as the power inductor of the buck / boost family:
        = B_pk = L·I_pk/(N·Amin),   ΔB = L·ΔI/(N·Ae),   b_ac = ΔB/2
        Coupled inductor: two windings of N turns, self-inductance L_w = N²·A_L, mutual inductance M = k·L_w; their ampere-turns add and the flux common to both is M·(i1 + i2)/N:
        = B_pk = k·L_w·(i1 + i2)_pk/(N·Amin),   ΔB = k·L_w·Δ(i1 + i2)/(N·Ae)   (k = 1: ΔB = V·t_on/(N·Ae))
        Each winding carries its own current for the copper loss; the windings are stacked and winding 2 sits in the field of winding 1 (field ratio (Δi1 + Δi2)/Δi2). Turns: the fewest for B_pk at or below the limit, more until L is reachable without a gap, more until the gap reaches its minimum.",
    ),
    (
        "S3 Switch and diode (tab 4)",
        "design note: design/sepic_switching.md (assumptions W1-W7)",
        "Gate-charge switching times as the other stages. The switch carries i1 + i2 in the on-time (I_on = the valley of i1 + i2, 0 in DCM):
        = P_cond = I_sw,rms²·R_DS(on)·k_hot,   P_on = ½·V_on·I_on·t_rise·fsw,   P_off = ½·V_sw·I_pk·t_fall·fsw,   P_Coss = ½·C_oss·V_on²·fsw,   P_gate = Qg·V_GS·fsw
        = V_on = V_in + V_o' (CCM), V_in (DCM: the node settles at the C1 voltage);   diode: V_F·I_avg + r_d·I_rms²,   P_rr = ½·Qrr·V_R·fsw (CCM, and as much in the FET)",
    ),
    (
        "S4 Capacitors (tab 5)",
        "design note: design/sepic_capacitors.md (assumptions C1-C7); sharing as the flyback (design/flyback_capacitors.md)",
        "Three banks. The input bank carries the AC part of L1's current, the output bank the AC part of the diode current i1 + i2, C1 the current −i2 (on) and i1 (off) with zero average. Each harmonic divides between the part types by admittance:
        = I_k,n = I_n·|Y_k(f_n)/Σ_j Y_j(f_n)|,   P_k = I_k²·ESR/count
        = C ≥ Q_pp/ΔV,   ESR ≤ ΔV/I_pp,   Q_pp = max − min of ∫(i − ī) dt
        C1's ripple is the stage's: ΔV_C1 = I_L1·(1 − D)/(C1·fsw) while both currents stay positive. DC voltages: V_in (+ half the C1 ripple) for C1, V_in max, V_out; each within the derating of the rating.",
    ),
    (
        "S5 Losses, efficiency and temperatures (tab 6)",
        "design note: design/sepic_losses.md (assumptions B1-B6); method as design/ni_losses.md",
        "Efficiency from the sum of the tabs' losses at one operating point, the stage running at the as-built inductances and the C1 bank:
        = η = P_out/(P_out + P_loss)
        The losses the stage carries act as a drop v_x in series with the output current path, added to V_o':
        = V_in·I_source = P_out + V_f·I_o + v_x·I_o + (input-side losses)   (exact, CCM and DCM)
        = P_x = P_loss − V_f·I_o − P_gate drive − P_core − P_Coss − P_rr − P_ESR
        solved by substitution and secant steps until it equals the losses it causes; a table over V_in and load holds the solution for every tab. Junction temperatures from the thermal paths as the other stages.",
    ),
    (
        "S6 Control loop (tab 7)",
        "design note: design/sepic_control.md (assumptions K1-K10)",
        "CCM, averaged four-state model (i1, i2, v_C1, v_out; windings' inductance matrix [[L1, M], [M, L2]], winding resistances, C1's ESR, the real output bank):
        = v̂1 = −(1−D)(v̂_C1 + e·î1 + v̂_o) + d̂·(V_C1 + e·I1 + V_o'),   v̂2 = D·v̂_C1 − D·e·î2 − (1−D)·v̂_o + d̂·(V_C1 − e·I2 + V_o')
        = s·C1·v̂_C1 = (1−D)·î1 − D·î2 − d̂·(I1 + I2),   Y_out·v̂_o = (1−D)(î1 + î2) − d̂·(I1 + I2)
        Voltage mode: d̂ = v̂_c/V_m (DC gain V_in/(1−D)² per ramp volt). Peak current mode: the peak of the sensed switch current i1 + i2 is (v_c − S_e·D·T)/R_i and its average is the peak minus ½·m_on·D·T, so
        = d̂·(S_e·T/R_i + ½·T·m_on) = v̂_c/R_i − (î1 + î2) − ½·T·D·m̂_on,   F_h = 1/(1 + s/(ω_n·Q) + s²/ω_n²),   ω_n = π·fsw,   Q = 1/(π·(m_c·D' − ½))
        DCM: a current source g_m·v_c into the load and the bank, from I_o = V_in²·t_on²·fsw/(2·(L1∥L2)·V_o'). Compensator, suggestions and checks as design/ni_control.md.",
    ),
    (
        "S7 Conducted emissions and input filter (tab 8)",
        "design note: design/sepic_emi.md (assumptions M1-M5); filter model as design/ni_emi.md",
        "Sources: the harmonics of L1's current (DM, continuous, a quiet input) and of the switch-node voltage through its capacitance to chassis (CM: 0 in the on-time, V_in + V_o' in the off-time, V_in idle in DCM), each cut by the edge envelope:
        = I_k (RMS) = √2·|c_k|·min(1, 1/(π·f_k·t_edge))
        LISN per line 50 Ω ∥ L_LISN (50 µH for CISPR 32, 5 µH for CISPR 25); total per line |DM| + |CM| against the average limit. Suggested filter: the smallest E12 inductances that meet the margin (Y capacitors before a CM choke), damping across the input bank at Erickson's optimum; stability (Middlebrook): the filter's output impedance at least 6 dB below the converter's input resistance
        = |Z_out| < ½·V_in,min²/P_in",
    ),
    (
        "S8 Report (tab 9)",
        "this report; design note: design/sepic_report.md",
        "Status and problems of every tab, the key results at Vin min and max, the bill of materials with the design's stresses as ratings (capacitors and FETs with the tabs' derating, resistors at twice their loss), and the LTspice files (open loop, closed loop) at the operating point of the sliders.",
    ),
];
