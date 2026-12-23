// SPDX-License-Identifier: GPL-3.0-or-later
//! Report appendix: the models and equations behind every tab (maintainer's review 2026-10-24, item D1: "an appendix
//! is needed to detail the math used"). Plain text equations (Unicode, monospace) so the report pastes into
//! Word as it is. The source of truth is the design notes (`design/flyback_*.md`); each section names its note.

/// The appendix as an HTML fragment (headings, paragraphs and equation lines).
pub fn html() -> String {
    render(
        "<h2>Appendix: models and equations</h2>\
         <p class=\"note\">How each tab calculates. Symbols as in the app; SI units unless stated. Values marked GUESS \
         in the tabs are starting values. Details and checks: the design notes named in each section \
         (design/flyback_*.md in the repository).</p>",
        SECTIONS,
    )
}

/// The buck / boost family's appendix (slice 2): the same layout, sections B1-B8 from the design notes
/// `design/ni_*.md` and the tab 3 notes.
pub fn html_ni() -> String {
    render(
        "<h2>Appendix: models and equations</h2>\
         <p class=\"note\">How each tab calculates for the buck, synchronous buck, boost and inverting buck-boost. Symbols \
         as in the app; SI units unless stated; magnitudes for the inverting stage's negative output. Values marked GUESS \
         in the tabs are starting values; every assumption is listed, numbered, in the design notes named in each section \
         (design/ni_*.md in the repository).</p>",
        crate::appendix_ni::SECTIONS_NI,
    )
}

/// The SEPIC's appendix (slice 6): sections S1-S8 from the design notes `design/sepic_*.md`.
pub fn html_sepic() -> String {
    render(
        "<h2>Appendix: models and equations</h2>\
         <p class=\"note\">How each tab calculates for the SEPIC (separate or coupled inductors). Symbols as in the app; SI units unless stated. \
         Values marked GUESS in the tabs are starting values; every assumption is listed, numbered, in the design notes named in each section \
         (design/sepic_*.md in the repository).</p>",
        crate::appendix_sepic::SECTIONS_SEPIC,
    )
}

/// The boost PFC's appendix (slice 4): sections P1-P8 from the design notes `design/pfc_*.md`.
pub fn html_pfc() -> String {
    render(
        "<h2>Appendix: models and equations</h2>         <p class=\"note\">How each tab calculates for the single-phase boost PFC. Symbols as in the app; SI units unless stated;          line voltages RMS. Values marked GUESS in the tabs are starting values; every assumption is listed, numbered, in the          design notes named in each section (design/pfc_*.md in the repository).</p>",
        crate::appendix_pfc::SECTIONS_PFC,
    )
}

/// The forward family's appendix (slice 3): sections Fw1-Fw8 from the design notes `design/forward_*.md`.
pub fn html_fwd() -> String {
    render(
        "<h2>Appendix: models and equations</h2>\
         <p class=\"note\">How each tab calculates for the single-switch, two-switch and active-clamp forward. Symbols as in \
         the app; SI units unless stated. Values marked GUESS in the tabs are starting values; every assumption is listed, \
         numbered, in the design notes named in each section (design/forward_*.md in the repository).</p>",
        crate::appendix_fwd::SECTIONS_FWD,
    )
}

/// The bridge family's appendix (slice 5): sections Br1-Br8 from the design notes `design/bridge_*.md`.
pub fn html_bridge() -> String {
    render(
        "<h2>Appendix: models and equations</h2>\
         <p class=\"note\">How each tab calculates for the push-pull, half-bridge and full-bridge converters with a centre-tapped, \
         full-bridge-rectifier or current-doubler secondary. Symbols as in the app; SI units unless stated. Values marked GUESS in \
         the tabs are starting values; every assumption is listed, numbered, in the design notes named in each section \
         (design/bridge_*.md in the repository).</p>",
        crate::appendix_bridge::SECTIONS_BRIDGE,
    )
}

/// The LLC family's appendix (slice 9): sections Ll1-Ll8 from the design notes `design/llc_*.md`.
pub fn html_llc() -> String {
    render(
        "<h2>Appendix: models and equations</h2>\
         <p class=\"note\">How each tab calculates for the half-bridge and full-bridge LLC with a centre-tapped or full-bridge rectifier. Symbols as in the app; SI units unless stated. Values marked GUESS in the tabs are starting values; every assumption is listed, numbered, in the design notes named in each section (design/llc_*.md in the repository).</p>",
        crate::appendix_llc::SECTIONS_LLC,
    )
}

fn render(intro: &str, sections: &[(&str, &str, &str)]) -> String {
    let mut h = String::from(intro);
    for (title, note, body) in sections {
        h.push_str(&format!("<h3>{title}</h3><p class=\"note\">{note}</p>"));
        for line in body.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match line.strip_prefix("= ") {
                Some(eq) => h.push_str(&format!("<p class=\"eq\">{}</p>", esc(eq))),
                None => h.push_str(&format!("<p>{}</p>", esc(line))),
            }
        }
    }
    h
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Title, design note, body: one paragraph per line; lines starting with "= " are equations.
const SECTIONS: &[(&str, &str, &str)] = &[
    (
        "A1 Power stage (tab 2)",
        "design/flyback_multi_output.md; the single-output flyback equations with the substitutions below",
        "With ideal coupling every winding is clamped to its output plus rectifier drop during the off-time, so the primary sees one reflected voltage and the outputs act as one equivalent output:
        = V_R = N1·(Vout_k + Vf_k)/Ns_k   (the same for every output k)
        = P_sec = Σ_k (Vout_k + Vf_k)·I_k,   turns ratio n_k = N1/Ns_k = V_R/(Vout_k + Vf_k)
        Suggestions from the main (regulated) output and the maximum duty at Vin min:
        = V_R = Vin_min·Dmax/(1 − Dmax)
        = DCM:  I_pk = 2·P_sec/(Vin_min·Dmax),   Lp = Dmax·Vin_min/(I_pk·fsw)
        = CCM:  D_min = V_R/(V_R + Vin_max),   Lp = Vin_max·D_min/(fsw·ΔI),   ΔI = ripple × P_sec/(Vin_max·D_min)
        = Boundary:  V_R = (Vin_min + Vin_max)/2,   Lp = V_R²/(8·P_sec·fsw)
        Every secondary current has the shape of the equivalent secondary current, scaled to its own load. With the losses fed back (tab 6) the stage carries P_sec + P_x, P_x solved so that it equals the losses it causes.",
    ),
    (
        "A2 Transformer (tab 3)",
        "design/flyback_transformer.md; material loss fits, IEC 60317 wire sizes, Dowell AC resistance",
        "Peak flux in Amin and AC flux in Ae:
        = B_pk = Lp·I_pk/(N1·Amin),   ΔB = Vin·t_on/(N1·Ae),   b_ac = ΔB/2
        Primary turns: the fewest that keep B_pk at or below the limit, then more until the gap reaches its minimum and every output is within 5 %:
        = N1 = ⌈Lp·I_pk/(B_lim·Amin)⌉,   Ns_k = round(N1/n_k)
        = B_lim = min(0.8·Bsat(T_a + ΔT_max),  B where P_core = min(5 % of P_out, ½·ΔT_max/Rth))
        = b_ac = (ΔI/I_pk)·B_pk·Amin/(2·Ae)   (ΔI/I_pk = 1 in DCM)
        Core loss (Steinmetz fit per frequency range, plus eddy current where the resistivity is known):
        = P_hyst = Cm·f^x·b_ac^y·(ct − ct1·T + ct2·T²)·Ve
        = P_eddy = π·f²·b_ac²·Ae·Ve/(4·ρ(f, T))
        Gap and inductance (fringing factor F):
        = µe = 1/(1/µi + lg/(F·le)),   F = 1 + lg/√Ae·ln(2·Lleg/lg),   Lp = µ0·µe·N1²·Ae/le
        Copper (per winding, per section of the build): R_dc = ρ_Cu(T)·(N·MLT + 1.5·b)/A_Cu, R_ac = FR·R_dc (Dowell), loss R_dc·I_avg² + R_ac·(I_rms² − I_avg²).
        FR (Dowell, one sinusoid at fsw), l = layers of the section, r = its field ratio (1 from zero field, ½ centred):
        = x = d·√(π/4)/δ·√η,   FR = x/2·[(sinh x + sin x)/(cosh x − cos x) + k·(sinh x − sin x)/(cosh x + cos x)],   k = 4·l²·r·(r−1) + (4·l² − 1)/3
        δ = √(ρ/(π·f·µ0)), η = share of the breadth the conductors of one layer cover. Litz: the strand diameter, √n strands across and l·√n layers deep.
        Wire outer diameter: enamelled, the grade 2 maximum of IEC 60317-0-1; TIW / FIW d + coat; litz bundle 1.155·√n·d_out + serving. Turns per layer ⌊b/(d_out·strands)⌋, layers = ⌈turns / turns per layer⌉.
        Temperature (fully wound core): T = T_a + (P_core + P_Cu)·Rth, solved by iteration with temperature-dependent losses:
        = Rth = 30.5×10⁻³·Ve^−0.54   (K/W, Ve in m³)
        Leakage (low frequency): the magnetising force per primary ampere m(x) along the build, linear across each section, flat across the insulation:
        = L_leak = µ0·MLT/b · ∫ m(x)² dx
        Per winding (cross-regulation): pairwise L_ij (winding i drives, j returns, others open) and a star of series branches L_i + L_j ≈ L_ij by non-negative least squares.",
    ),
    (
        "A3 Main FET, gate drive and clamp (tab 4)",
        "design/flyback_switching.md",
        "Gate timing (Q_1 = Q_gs − Q_g(th), V_mid = (V_miller + V_GS(th))/2):
        = t_rise = Q_1·R_g/(V_GS − V_mid) + Q_gd·R_g/(V_GS − V_miller)
        = t_fall = Q_gd·R_g/V_miller + Q_1·R_g/V_mid
        Losses (V_on: Vin + V_R in CCM, Vin in DCM; V_off = Vin + V_clamp):
        = P_cond = I_rms²·R_DS(on)·hot factor
        = P_on = ½·V_on·I_min·t_rise·fsw,   P_off = ½·V_off·I_pk·t_fall·fsw,   P_Coss = ½·C_oss·V_on²·fsw
        = P_drive = Q_g·V_GS·fsw
        RCD clamp, designed at the largest peak current for V_c = k·V_R; at any other point with that R:
        = V_c = (V_R + √(V_R² + 2·R·L_leak·I_pk²·fsw))/2,   P_clamp = V_c²/R
        Check: V_DS,peak = Vin_max + V_c ≤ derating × V_DS(max).",
    ),
    (
        "A4 Output rectifiers (tab 4)",
        "design/flyback_rectifiers.md",
        "= Diode: P = V_F·I_avg + r_d·I_rms² (+ ½·Q_rr·V_rev·fsw in CCM)
        = SR: P = I²·R_DS(on)·hot factor while on + V_SD × charge in the dead times;  drive Q_g·V_GS·fsw + controller
        = V_rev = Vout + Vin_max/n   (checked against derating × V_RRM or V_DS(max))
        The suggestion picks an SR when it saves enough of the output power (tab 4 states the threshold).",
    ),
    (
        "A5 Capacitors (tab 5)",
        "design/flyback_capacitors.md",
        "Each bank's current is shared over the harmonics of the real (piecewise-linear) waveform, each part by its impedance:
        = Z_part(f) = ESR + j·(2πf·ESL − 1/(2πf·C)),   P = Σ I_rms,part²·ESR
        Output ripple: the bank voltage from the harmonics without the ESL edge spikes. Bulk capacitor at the lowest line (ideal bridge, constant-power load):
        = C ≥ 2·P_in·t_d/(V_pk² − Vin_min²),   V_pk = √2·V_ac,min − V_bridge,   t_d = 1/(4·f_line) + asin(Vin_min/V_pk)/(2π·f_line)
        Hold-up time t_h, when set: C ≥ 2·P_in·t_h/(V_pk² − Vin_min²).",
    ),
    (
        "A6 Losses and thermal (tab 6)",
        "design/flyback_losses.md",
        "= η = P_out/(P_out + Σ losses)
        Junction temperature per device and mount:
        = Free air: T_j = T_a + P·R_θJA
        = Heatsink: T_case = T_a + P·(R_θCS + R_θSA),   T_j = T_case + P·R_θJC
        = Cold wall: T_case = T_wall + P·R_θCS,   T_j = T_case + P·R_θJC
        = Pad: R_θCS = thickness/(conductivity × area)",
    ),
    (
        "A7 Control loop (tab 7)",
        "design/flyback_control.md; peak current mode, Ridley's model for the sampling effects",
        "Power stage as a current source into the outputs (all referred to the main winding, n = V_R/(Vout + Vf)), Ri = a_cs·Rs, Se_c = a_cs·Se:
        = CCM:  gm = n·(1 − D)/Ri,   g_out = n²·(1 − D)²/Vin · [I_m + (1 − D)·(Se_c·Ts/Ri + Vin·Ts/(2·Lp))]
        = DCM:  gm = Lp·I_pk·fsw/(V·(Ri + Se_c·Lp/Vin)),   g_out = I_out/V
        = Vout/COMP = gm/(g_load + g_out + Y_caps(s)) × (1 − s/ω_z) / (1 + s/(ω_n·Q) + s²/ω_n²)   (CCM)
        = ω_z = (1 − D)·V_R/(D·Lp·I_m),   ω_n = π·fsw,   Q = 1/(π·(Mc·(1 − D) − 0.5)),   Mc = 1 + Se_c/(Ri·Vin/Lp)
        Compensator, Z_f = (R_COMP + 1/(s·C_COMP)) ∥ 1/(s·C_HF):
        = Optocoupler + TL431:  CTR·R_pull/R_D · Z_f/R_FBT (+ CTR·R_pull/R_D with the fast lane) / (1 + s/ω_opto)
        = Error amplifier (take-over winding or secondary-side controller):  Z_f/R_FBT
        = Setpoint V = V_ref·(1 + R_FBT/R_FBB)   (E96 pair closest to the target)
        Suggestions at Vin min, full load: slope for Q = 1, Rs for 80 % of the sense limit, crossover the lowest of RHPZ/5, fsw/10 (and the optocoupler pole/2), zero on the power-stage pole, pole on the ESR zero or the RHPZ. Checks at Vin min / max, full and 10 % load: phase margin ≥ 45°, gain margin ≥ 10 dB.",
    ),
    (
        "A8 Conducted emissions and input filter (tab 8)",
        "design/flyback_emi.md; CISPR 32 / EN 55032 limits",
        "Sources: every harmonic k·fsw of the primary current (DM) and the drain voltage (CM), from the exact Fourier coefficients, times the edge envelope min(1, 1/(π·f·t_e)).
        LISN per line 50 Ω ∥ 50 µH. DM: the current divides between the bulk bank and L_DM + (C_X ∥ 2·Z_LISN). CM: the drain voltage drives C_par to earth, returning through the Y capacitors or the CM choke and the two LISN lines.
        = Per line: |DM| + |CM|   (phases unknown: the worse case);  each harmonic is a steady line, so the average limit decides
        Filter / converter interaction (Middlebrook): the filter's output impedance at the bulk node must stay 6 dB below |V²/P| (the converter's negative input resistance at Vin min, full load); else an R-C damping branch C_d = C_bulk, R_d = 1.45·√(L/C).",
    ),
    (
        "A9 LTspice files (tab 9)",
        "design/flyback_ltspice.md",
        "Linear coupled inductors (K = 1) with the leakage as series inductors (primary L_LK, each secondary L_LKS in its return leg), AC resistance as R_ac − R_dc in parallel with a small inductor, the core loss as one resistor across the primary at the operating point. FET as a VDMOS fitted to the tab 4 values; rectifiers as ideal diodes (V_F, R_on). Closed loop: behavioural current-mode controller with the chosen feedback; FRA for the loop gain. Run length max(5/fc, 300 periods) before the load step.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn appendix_has_every_tab_and_escapes() {
        let h = super::html();
        for k in 1..=9 {
            assert!(h.contains(&format!("<h3>A{k} ")), "A{k}");
        }
        assert!(h.contains("class=\"eq\"") && !h.contains("<p>= "));
        assert!(h.contains("R_θCS"));
        let n = super::html_ni();
        for k in 1..=8 {
            assert!(n.contains(&format!("<h3>B{k} ")), "B{k}");
        }
    }
}
