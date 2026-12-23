// SPDX-License-Identifier: GPL-3.0-or-later
//! Help zone (maintainer's review 2026-10-24, item X1): a fixed panel at the bottom whose text follows the mouse and
//! the focused box. Widgets register their help with [`Help::help`] (tooltip and panel) or, in the shared input
//! helpers, from [`field`] by their label. The panel shows, in order: what is under the mouse, the box being
//! typed in, the tab's overview. It reads what the previous frame registered (one frame behind, unnoticeable).

use eframe::egui;

use crate::Tab;

const HOVER: &str = "opd-help-hover";
const FOCUS: &str = "opd-help-focus";

/// Tooltip plus the help panel.
pub trait Help {
    fn help(self, text: impl Into<String>) -> Self;
}

impl Help for egui::Response {
    fn help(self, text: impl Into<String>) -> Self {
        let text = text.into();
        if text.is_empty() {
            return self;
        }
        record(&self, &text);
        self.on_hover_text(text)
    }
}

/// Register `text` for the panel when `r` is under the mouse or has the keyboard focus.
pub fn record(r: &egui::Response, text: &str) {
    if r.hovered() {
        r.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(HOVER), text.to_string()));
    }
    if r.has_focus() {
        r.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FOCUS), text.to_string()));
    }
}

/// The help panel's text for this frame (what the last frame registered), clearing the hover for the next one.
fn current(ctx: &egui::Context, tab: Tab) -> (String, &'static str) {
    let hover: Option<String> = ctx.data_mut(|d| d.remove_temp(egui::Id::unique(HOVER)));
    if ctx.memory(|m| m.focused()).is_none() {
        ctx.data_mut(|d| d.remove::<String>(egui::Id::unique(FOCUS)));
    }
    let focus: Option<String> = ctx.data(|d| d.get_temp(egui::Id::unique(FOCUS)));
    match (hover, focus) {
        (Some(h), _) => (h, "under the mouse"),
        (None, Some(f)) => (f, "box being edited"),
        (None, None) => (tab_help(tab).to_string(), "this tab"),
    }
}

/// The panel itself (call before the central panel).
pub fn panel(ui: &mut egui::Ui, tab: Tab) {
    let (text, source) = current(ui.ctx(), tab);
    egui::Panel::bottom("help").resizable(false).show(ui, |ui| {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.strong("Help");
            ui.weak(format!("({source})"));
            ui.label(text);
        });
        ui.add_space(3.0);
    });
}

/// What each tab is for and how to use it.
pub fn tab_help(tab: Tab) -> &'static str {
    match tab {
        Tab::Requirements => {
            "Requirements: the DC input range (after the bridge or PFC), the converter settings (switching frequency, \
             max duty at Vin min, conduction mode) and the outputs. The main output (radio button) is the regulated one. \
             Currents below 1 A are in mA; type a unit to switch (\"20 mA\", \"0.02 A\"). Hover any box for its meaning."
        }
        Tab::PowerStage => {
            "Power stage. Buck / boost family: the inductance (suggested from the ripple target, or yours), the duty, mode \
             and ripple at both ends of the input range, every part's current and voltage at the sliders' point. Forward \
             family: the turns ratio (from the tab 1 max duty), magnetising inductance (from a magnetising-current target), \
             output inductance and, single-switch, the reset winding ratio; whether the core resets in time. Flyback: \
             reflected voltage V_R and magnetising inductance Lp. Suggested = from tab 1; Target = what you \
             design to (start from the suggestion); As built = what the transformer of tab 3 really gives (whole turns, \
             gap). The sliders set the operating point used by the plots here and on the following tabs."
        }
        Tab::Magnetics => {
            "Magnetics. Buck / boost family: the power inductor, designed on a gapped ferrite core (same rules as the transformer) or on a powder toroid (no gap: the turns give tab 2's inductance at full load, the permeability falls with the current; cores ranked smallest first, checked for µ at the peak, fill, temperature), or an off-the-shelf part from the library (Use a part: ranked by loss, checked against Isat, Irms, temperature and SRF). Flyback: core, material and the windings. Forward family: the transformer on top (no gap: the primary turns from the volt-seconds Vin·t_on, the flux running up from the remanence after the reset, or ±ΔB/2 with an active clamp; Lm comes from the core; the secondary turns round up so the duty stays within the max; a reset winding for the single-switch stage) and the output inductor below it, designed as the buck's at the secondary side (Vin/n − Vf), with the same three choices. Bridge family (push-pull, half and full bridge): the same two sections; the flux swings both ways around zero (±ΔB/2, plus the bias of a pulse mismatch), series half-windings are wound in pairs, and a current doubler has two identical output inductors. Turns, gap and wires follow the suggestions until you edit one. \
             The B peak limit is the lower of saturation and core loss (budget: share of the output power); the minimum \
             gap keeps Lp buildable. Losses and temperature are solved together; the drawing is to scale."
        }
        Tab::Switching => {
            "Switching. Buck / boost family: the main FET (datasheet values or the FET list) and its gate drive, then the \
             rectifier: a diode or a synchronous FET (the synchronous buck always has its low-side FET), both losses side \
             by side with a suggestion. Flyback: the main FET, gate drive, leakage and the RCD clamp, then the output \
             rectifiers: a diode or a synchronous rectifier (SR) per output, chosen here. Forward family: the main FET \
             (two in the two-switch stage) and its drive, the reset diode(s) or the active clamp's clamp FET, then the \
             rectifier and the freewheeling rectifier, each a diode or a synchronous FET with a suggestion. Bridge family: two or four main FETs (one part) with hard-switching losses, the push-pull's leakage-spike clamp (voltage against loss), and the rectifier diodes as diodes or synchronous FETs with a suggestion."
        }
        Tab::Capacitors => {
            "Capacitors. Buck / boost family: one input and one output bank; above each, its ripple limit, rated voltage \
             and what it needs (capacitance from the charge swing, ESR from the current swing). Flyback: the bulk (input) \
             bank and one bank per output. Forward family: the input bank (it also takes back the magnetising current the \
             reset returns), the output bank (as the buck's) and, with an active clamp, the clamp capacitor (ripple as a share \
             of the clamp voltage). Bridge family: the input bank, the output bank (the current doubler's two inductors \
             interleave) and the half bridge's split capacitor or the full bridge's blocking capacitor, whose capacitance \
             is the stage's (its ripple moves the mid-point). The tables are the parts you use; what the design needs is shown beside them \
             (needed capacitance, ripple limit, RMS current against the rating)."
        }
        Tab::Losses => {
            "Losses and thermal: every loss at the operating point and at the corners, efficiency, and the semiconductor \
             temperatures from the thermal resistances. \"Feed the losses back\" makes the power stage carry them. Buck / \
             boost family: inductor (whichever tab 3 choice), main FET, rectifier, capacitor ESR and gate drive; the \
             stage carries the losses as an equivalent drop on the inductor path (longer duty, larger currents). Forward family: \
             transformer and output inductor (tab 3), main FET(s), reset diode(s) or clamp FET, both output rectifiers, \
             capacitor ESR and gate drives; each semiconductor has its own thermal path. Bridge family: transformer, output inductor(s) (both of a current doubler), main FETs, the push-pull's leakage clamp, rectifiers, capacitor ESR and gate drives; the main FETs and the rectifiers each have a thermal path."
        }
        Tab::Control => {
            "Control. Buck / boost family: peak current mode or voltage mode, a gm or op-amp error amplifier, type II \
             (current mode) or type III (voltage mode) compensation; the crossover stays below a fifth of the RHP zero \
             (boost, inverting). Flyback: peak current mode; choose the feedback (optocoupler + TL431, take-over winding \
             on the primary 0 V, or a secondary-side controller); the sense resistor, slope compensation and type II \
             network follow the suggestions. Forward family: the buck family's loop on the output side; current mode \
             senses the main switch, so the magnetising current adds slope compensation; voltage mode is designed at Vin \
             max; the controller's largest duty is checked. Bridge family: the same loop on the output side; the current doubler's two inductors count as one buck with half the inductance at twice the frequency; the controller's largest duty is per switch. Boost PFC: average current mode, a fast current loop (f_sw/10) and a slow voltage loop (a few Hz, set by the distortion the bus ripple at twice the line frequency may cause). Bode plots at the operating point; margins checked at Vin \
             min / max, full and 10 % load."
        }
        Tab::Emi => {
            "EMI / filter: conducted emissions against the chosen limits (LISN model), and the input filter. Buck / boost \
             family (DC input): CISPR 32 class A / B (50 µH LISN) or CISPR 25 class 1-5 (5 µH LISN); line-side capacitor, \
             DM inductance, CM choke and Y capacitors to chassis, damping across the input bank. Forward family: the same \
             filter; the noise is the primary current (with the returned reset current) and the main switch's drain. Bridge family: the same filter; the noise is the primary current drawn in both pulses (pulsed at twice the switching frequency) and one switching node. Flyback: X and Y \
             capacitors, common-mode choke, differential-mode inductance and its damping."
        }
        Tab::Report => {
            "Report: status of every tab, the HTML report (print it to PDF from the browser), the bill of materials and \
             the LTspice files (open and closed loop) with their help page, all written next to the project file."
        }
    }
}

/// Help for an input or result by its label (the shared input helpers use it); `None` for unknown labels.
pub fn field(label: &str) -> Option<&'static str> {
    Some(match label {
        // Tab 3.
        "Ambient" => "Ambient temperature around the part (°C): the losses and temperatures are solved from here.",
        "Allowed rise" => "Largest temperature rise above ambient you accept for the transformer (K); also sets its thermal loss budget (rise / Rth).",
        "Creepage margins (total)" => "Breadth lost to creepage margin tape at both ends of the coil former together (mm); 0 with triple-insulated wire.",
        "Insulation per winding" => "Insulation tape thickness after each winding section (mm).",
        "Insulation" => "Wire insulation: enamelled (outer diameter: IEC 60317 grade 2 maximum), TIW (triple-insulated: reinforced insulation on its own, so no margin tape), FIW (fully insulated) or litz (Strands = strands twisted into one bundle per turn; strand diameter = Ø bare). A library wire sets the bare diameter and strands too (and stops the wires following the suggestion).",
        "Coat" => "Outer minus bare diameter of a TIW / FIW wire, or the serving over a litz bundle (datasheet). Starting values are GUESSES (TIW 0.2 mm, FIW 0.06 mm); the layers, build height and leakage use the outer diameter. AC resistance still assumes enamel spacing.",
        "Strands" => "Parallel strands per turn: laid side by side in the layer, or twisted into one bundle for litz.",
        "Minimum gap" => "Smallest gap you accept: the suggestion adds primary turns until the gap reaches it (about 0.05 mm, GUESS).",
        // Tab 4: FET and drive.
        "V_DS(max)" => "FET drain-source voltage rating (datasheet).",
        "R_DS(on) at 25 °C" => "FET on-resistance at 25 °C (datasheet, at your gate voltage).",
        "R_DS(on) hot / 25 °C" => "On-resistance at the hot junction relative to 25 °C (datasheet curve; about 1.5-2 at 100-125 °C).",
        "Q_gs" => "Gate-source charge up to the Miller plateau (datasheet).",
        "Q_gd" => "Gate-drain (Miller) charge (datasheet): sets the voltage transition time.",
        "Q_g(th)" => "Gate charge up to the threshold voltage (datasheet or estimate).",
        "Q_g (total)" => "Total gate charge at the drive voltage (datasheet): gate drive loss Q_g·V_GS·fsw.",
        "C_oss (effective)" => "Effective output capacitance (energy related, datasheet): lost each turn-on.",
        "V_GS(th)" => "Gate threshold voltage (datasheet, typical).",
        "V_miller (plateau)" => "Miller plateau voltage at the peak current (datasheet gate-charge curve).",
        "V_SD (body diode)" => "Body diode forward voltage (datasheet).",
        "Gate drive V_GS" => "Gate drive voltage from the controller.",
        "Gate resistance (total)" => "Total gate resistance: external resistor plus the driver's and the FET's internal resistance.",
        "Driver peak current limit" => "Largest gate current the controller's driver can deliver (datasheet).",
        "V_DS derating" => "Share of the FET's V_DS rating you allow at the worst-case drain voltage (e.g. 0.8-0.9).",
        "Clamp voltage / V_R (k)" => "RCD clamp voltage as a multiple of V_R (k ≈ 1.5-2.5): higher clamps faster but stresses the FET more.",
        "Clamp capacitor ripple" => "Ripple on the clamp capacitor as a share of the clamp voltage (sets its capacitance).",
        // Tab 4: rectifiers.
        "V_F (fixed part)" => "Rectifier forward voltage at low current (datasheet); the slope resistance adds the rest.",
        "Slope resistance r_d" => "Rectifier forward slope resistance (V/A) from the datasheet curve.",
        "Q_rr (0 = Schottky)" => "Reverse-recovery charge (datasheet); 0 for a Schottky diode.",
        "V_RRM" => "Rectifier reverse voltage rating (datasheet).",
        "Voltage derating" => "Share of the voltage rating you allow at the worst-case reverse voltage.",
        "Dead time at turn-on" => "SR: time the body diode conducts before the FET turns on.",
        "Dead time at turn-off" => "SR: time the body diode conducts after the FET turns off.",
        "Controller consumption" => "SR controller's own power.",
        // Tab 5.
        "Lowest line voltage" => "Lowest AC line voltage (V RMS) the bulk capacitor must ride through.",
        "Lowest line frequency" => "Lowest line frequency (Hz): longest valley between charging peaks.",
        "Bridge drop (2 diodes)" => "Forward drop of the two conducting bridge diodes together.",
        "Hold-up time (0 = none)" => "Time the output must stay up after the line drops out (ms).",
        // Tab 6.
        "R_th junction to ambient" => "On its own copper: junction to ambient (datasheet, for its copper area) (K/W).",
        "R_th junction to case" => "Junction to the case or tab (datasheet) (K/W).",
        "R_th case to sink (pad)" => "Interface: gap pad, grease or insulating washer (K/W); the pad calculator gives thickness / (conductivity × area).",
        "R_th heatsink to ambient" => "Heatsink to ambient (heatsink datasheet, at your airflow) (K/W).",
        "Cold wall temperature" => "Temperature of the wall or chassis the part is clamped to (°C), held whatever the ambient.",
        "T_j limit" => "Highest junction temperature you allow (design limit below the datasheet maximum).",
        "Main FET R_th" => "Thermal resistance junction to ambient of the main FET with its heatsink or copper (K/W).",
        "Main FET T_j limit" => "Highest junction temperature you allow for the main FET.",
        "Rectifier R_th (each)" => "Thermal resistance junction to ambient of each rectifier (K/W).",
        "Rectifier T_j limit" => "Highest junction temperature you allow for the rectifiers.",
        // Tab 7.
        "Sense resistor Rs" => "Current-sense resistor: suggested so the sense peak (with the slope ramp) is 80 % of the limit.",
        "COMP / sense gain" => "How COMP maps to the sense threshold: a 384x-type controller divides (COMP − 1.4 V) by 3.",
        "Sense limit" => "Current-sense threshold at full COMP (datasheet, 1 V on a 384x).",
        "Slope comp. Se (at sense pin)" => "Slope compensation ramp at the sense pin, suggested for Q = 1 at fsw/2 (CCM above 50 % duty needs it).",
        "CTR" => "Optocoupler current transfer ratio at the LED current used (datasheet; it falls with age and temperature).",
        "Optocoupler pole" => "Optocoupler bandwidth with the pull-up used (datasheet, or measure): limits the crossover.",
        "Pull-up at COMP" => "Pull-up resistor from COMP to the controller's reference.",
        "COMP range" => "COMP voltage range the optocoupler must pull through.",
        "R_FBB" => "Divider bottom resistor (from the reference input to the return); suggested with R_FBT as the E96 pair closest to the output voltage.",
        "R_FBT" => "Divider top resistor (from the regulated output); setpoint V_ref·(1 + R_FBT/R_FBB), shown on the right.",
        "Clamped LED supply" => "Zener-clamped supply for the LED branch (keeps the output ripple out of the loop).",
        "LED V_F" => "Optocoupler LED forward voltage.",
        "R_D (LED)" => "LED resistor: sets the gain CTR·R_pull/R_D; at most the headroom limit.",
        "R_COMP" => "Type II network resistor: sets the mid-band gain (crossover).",
        "C_COMP" => "Type II network capacitor: the zero R_COMP·C_COMP, placed on the power stage pole.",
        "C_HF" => "High-frequency capacitor: the pole R_COMP·C_HF, placed on the ESR zero or the RHP zero.",
        "Max duty (controller)" => "Largest duty cycle the controller allows (datasheet; often 85-95 %, lower at high fsw). Tab 2 checks the duty at the corners against it; the LTspice controller uses it.",
        "Min on-time" => "Shortest on-time the controller can produce (datasheet: blanking plus propagation, 50-200 ns typical). Below it, it skips pulses: checked at Vin max (buck: Vin max, light load is the worst).",
        "Min off-time" => "Shortest off-time of the switch (datasheet; gate turn-off, bootstrap refresh). Sets the real maximum duty at high fsw: checked at Vin min.",
        // Tab 8.
        "X capacitor" => "X capacitor across the line (differential-mode filter).",
        "X capacitor ESR" => "X capacitor equivalent series resistance.",
        "CM choke" => "Common-mode choke inductance per winding.",
        "DM inductance (loop)" => "Differential-mode inductance of the whole loop (both lines together; the leakage of the CM choke counts).",
        "DM inductor resistance" => "Resistance of the DM inductance.",
        "Y capacitor (each, line to earth)" => "Y capacitor from each line to earth (limited by the earth leakage current).",
        "Drain to earth" => "Capacitance from the switching node to earth (heatsink, layout): the main common-mode source.",
        "Damping R (across bulk)" => "Damping network resistor for the filter's resonance.",
        "Damping C" => "Damping network capacitor in series with the damping resistor.",
        "Earth leakage limit" => "Largest earth leakage current allowed (safety standard), limits the Y capacitors.",
        "Margin to aim for" => "Margin below the emission limit to aim for (dB).",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_help_and_fields_are_found() {
        for tab in Tab::ALL {
            assert!(tab_help(tab).len() > 80, "{tab:?}");
        }
        for label in ["Minimum gap", "Sense resistor Rs", "R_COMP", "Y capacitor (each, line to earth)", "Ambient"] {
            assert!(field(label).is_some(), "{label}");
        }
        assert!(field("no such box").is_none());
    }
}
