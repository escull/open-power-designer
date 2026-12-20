// SPDX-License-Identifier: GPL-3.0-or-later
//! The boost PFC's report appendix (slice 4): title, design note, body per section; one paragraph per line, lines
//! starting with "= " are equations. The source of truth is the design notes named in each section (design/pfc_*.md).

pub const SECTIONS_PFC: &[(&str, &str, &str)] = &[
    (
        "P1 Power stage (tab 2)",
        "design note: design/pfc_stage.md (assumptions P1-P7)",
        "Ideal average-current control: the low-frequency inductor current follows the rectified line and is in phase with it. Each switching period of the half line cycle is solved with the rectified voltage v (V_f: boost diode drop, V_br: bridge drop):
        = v(θ) = max(0, √2·Vac·|sin θ| − V_br),   D = (Vout + V_f − v)/(Vout + V_f),   ΔI = v·D/(L·fsw)
        Continuous while the line-frequency current i_L ≥ ΔI/2; otherwise discontinuous (near the zero crossings):
        = I_p = √(2·i_L/(fsw·L·(1/v + 1/(Vout + V_f − v))))
        Sizing by power balance: the cycle mean of v·i_L is the stage input power, so the diode's average current is the load current:
        = P_stage = Pout + P_loss + V_f·Iout,   Iout = Pout/Vout,   i_L(θ) = Ipk·|sin θ|
        Suggested inductance: the ripple target (share of the peak line current) at the worst line angle over the line range:
        = L = max over v and Vac of v·(Vout + V_f − v)/((Vout + V_f)·fsw·ripple·Ipk)",
    ),
    (
        "P2 Inductor (tab 3)",
        "design notes: design/pfc_inductor.md, design/inductor_parts.md, design/powder_cores.md",
        "Ferrite core with a gap, powder toroid or off-the-shelf part, designed against the stage's peak current (line-frequency peak plus half the ripple). Ferrite and powder: flux and turns as the buck family's inductor (B2). The inductance may swing with the current (powder, parts); the stage then runs at the chord of the flux linkage over each period's current swing:
        = L_stage = (Λ(I_hi) − Λ(I_lo))/(I_hi − I_lo),   Λ(i) = ∫₀ⁱ L(i') di'
        Losses are summed over the line cycle (copper at the line-frequency envelope plus the ripple, core loss from the ripple flux swing at each angle).",
    ),
    (
        "P3 Switch, boost diode and bridge (tab 4)",
        "design note: design/pfc_switching.md (assumptions S1-S8)",
        "Each period of the half line cycle is evaluated as in the buck family (B3) and averaged over the cycle (I_valley and I_peak are the period's inductor current extremes):
        = P_cond = <f·t_on·(lo² + lo·hi + hi²)/3>·R_DS(on)·k_hot
        = P_on = <½·V·I_valley·t_rise·fsw> (CCM; none in DCM),   P_off = <½·V·I_peak·t_fall·fsw>,   V = Vout + V_f
        = P_Coss = ½·C_oss·V_on²·fsw,   P_rr = ½·Qrr·V·fsw (diode) and as much in the FET (CCM),   P_gate = Qg·V_GS·fsw
        = Boost diode: P = V_F·I_avg + r_d·I_rms²,   bridge: P = V_br·<|i_in|>
        Ratings: the switch and the diode see Vout + V_f (no spike), the bridge √2·Vac,max, each held to its derating.",
    ),
    (
        "P4 Bus capacitor (tab 5)",
        "design note: design/pfc_capacitors.md (assumptions C1-C6)",
        "The boost diode delivers the load current plus a ripple at twice the line frequency and the switching-frequency current; each divides over the part types by complex admittance as in B4:
        = I_lf = Iout/√2 at 2·f_line,   I_hf = √(I_d,rms² − 1.5·Iout²) at fsw
        = ripple (pp) at 2·f_line = 2·Iout·|Z_bank(2·f_line)|  (ideal capacitor: Iout/(2π·f_line·C))
        Hold-up from the ripple valley down to the minimum bus voltage (η: efficiency while held up):
        = t = η·C·(V_start² − V_min²)/(2·Pout),   V_start = Vout − ripple/2
        Highest bus voltage Vout + ripple_lf/2 + ripple_hf/2 against derating × rated voltage.",
    ),
    (
        "P5 Losses and thermal (tab 6)",
        "design note: design/pfc_losses.md (assumptions P1-P8)",
        "The budget at a line voltage is the sum of the inductor, FET, boost diode, bridge, gate drive and bus capacitor ESR losses at full load. The stage carries the losses (all except the diode drop, the bridge drop and the gate drive, which are already in it), found by fixed-point passes:
        = P_stage = Pout + P_loss + V_f·Iout,   repeat until P_loss (carried) = P_loss (found)
        = η = Pout/(Pout + Σ losses),   PF = P_in/(Vac·I_in,rms)
        Junction temperatures from the thermal paths as B6 (free air, heatsink, cold wall); the inductor's temperature is its own model's.",
    ),
    (
        "P6 Control loops (tab 7)",
        "design note: design/pfc_control.md (assumptions D1-D10)",
        "Average current mode: a fast inner current loop and a slow outer voltage loop with a multiplier (input feed-forward). Current loop, V_m: PWM ramp, R_s: sense resistor in the bridge return, half a switching period of delay:
        = T_i(s) = G_ca(s)·R_s·Vout/(V_m·s·L)·e^(−s/(2·fsw))
        Type II op-amp compensator, crossover fsw/10, zero a fifth below it, pole at fsw/2:
        = G_ca mid-band = V_m·2π·f_ci·L/(Vout·R_s)
        Voltage loop: the line-current amplitude is proportional to the error amplifier output V_ea; power balance gives the plant (R_l = Vout/(load·Iout)):
        = G_p(s) = (Iout/V_ea,full)·R_l/(1 + s·R_l·C),   T_v = (V_ref/Vout)·G_p·G_c
        The 2·f_line bus ripple modulates the current amplitude: the third harmonic of the line current is
        = THD3 = ΔV_ea,pk/(2·V_ea,full),   ΔV_ea,pk = (V_ref/Vout)·(ripple_pp/2)·|G_c(2·f_line)|
        so the voltage crossover (2-20 Hz) is set by the allowed THD3. Load step (averaged model, resistive load, V_ea limited to 0..1.25·V_ea,full):
        = C·dv/dt = Iout·V_ea/V_ea,full − v/R_l,   gm·(V_ref − v·V_ref/V_set) into R_VZ + C_VZ with C_VP across
        Checks: phase margin ≥ 45°, gain margin ≥ 10 dB, sense peak within 80 % of the input limit, divider setpoint within 1 %.",
    ),
    (
        "P7 Conducted emissions and AC line filter (tab 8)",
        "design note: design/pfc_emi.md (assumptions M1-M9); transfers as the flyback (design/flyback_emi.md)",
        "Sources, at the line angle that gives each harmonic its maximum: the harmonics of the inductor ripple current (DM, valley → peak over t_on, back over t_off, zero in the DCM idle) and of the switch-node voltage (CM, 0 / Vout + V_f / the rectified line in the DCM idle), each cut by the edge envelope:
        = I_k (RMS) = √2·|c_k|·min(1, 1/(π·f_k·t_edge)),   t_edge = mean of the tab 4 rise and fall times
        LISN per line 50 Ω ∥ 50 µH; per line |DM| + |CM| against the CISPR 32 / EN 55032 mains-port average limit (class A or B, 150 kHz - 30 MHz). A film capacitor across the bridge output shunts the ripple before the bus capacitors (behind the boost diode, not in the noise path).
        Optional second stage: the DM chain is the LISN loop, X1, L1, X2, L2 and the film capacitor, each shunt a current divider; the CM chain runs from the drain capacitance through Y2 after L_CM2 and Y1 after L_CM1. Earth leakage sums the Y capacitors of both stages:
        = I_leak = Vac,max·2π·f_line·ΣC_Y
        The suggestion steps the larger of DM and CM at the worst harmonic through the E12 ladder, equal inductances in every stage, for the 6 dB margin. No Middlebrook check: an average-current PFC presents the resistance V²/P up to its current-loop crossover, not a negative one.",
    ),
    (
        "P8 Report (tab 9)",
        "this report",
        "Status and problems of every tab, the key results at the ends of the line range, the bill of materials with the design's stresses as ratings (capacitors and FETs with the tabs' derating, resistors at twice their loss).",
    ),
];
