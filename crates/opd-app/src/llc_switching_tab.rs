// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 4 for the LLC family (slice 9): the main FETs (two or four, one part) with their drive, and the secondary rectifiers, each a diode or a synchronous FET, with both losses
//! side by side and a suggestion (`opd_core::llc_switching`, `design/llc_switching.md`).

use eframe::egui;
use egui_plot::{Line, LineStyle, VLine};
use opd_core::llc::{self, Secondary, Spec, Variant};
use opd_core::llc_switching::{self as lsw, Build, Problem};
use opd_core::rectifier::{SR_MIN_SAVING, SR_MIN_WATTS};
use opd_core::switching::Fet;

use crate::bridge_switching_tab::rect_block;
use crate::rectifier_tab::sr_picker;
use crate::switching_tab::fet_fields;
use crate::{eng, number, plot_frame, winding_colour, App};

/// The switching build the user owns, and the search boxes of its FET pickers (main, rectifier).
#[derive(Debug, Clone)]
pub struct LlcSwitching {
    pub build: Build,
    pub filters: [String; 2],
}

impl Default for LlcSwitching {
    fn default() -> Self {
        LlcSwitching { build: Build::new(&Spec::starter(Variant::Half, Secondary::CenterTap)), filters: Default::default() }
    }
}

pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::DriveCannotSwitch => "Gate drive cannot switch the main FET: needs VGS > Vmiller > VGS(th) and R_g > 0".into(),
        Problem::GateCurrent { i, limit } => format!("Peak gate current {} above the driver limit {}", eng(*i, "A"), eng(*limit, "A")),
        Problem::DeadTimeShort { t_fall, dead } => format!("The gate needs {} to turn the FET off, longer than the dead time {}: the other FET of the leg turns on into it: a smaller gate resistance or a longer dead time on tab 2", eng(*t_fall, "s"), eng(*dead, "s")),
        Problem::VdsOverRating { vin, v, limit } => format!("Switch V_DS {} at Vin {vin} V above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
        Problem::RectifierOverRating { v, limit } => format!("Rectifier: {} above the derated rating {}", eng(*v, "V"), eng(*limit, "V")),
        Problem::SyncDrive => "Rectifier: synchronous FET drive not above its Miller plateau".into(),
        Problem::CossAboveCeq { fet, c_eq } => format!("The FET's Coss ({}) is above the effective Coss tab 2 uses for the zero-voltage transitions ({}, FET plus stray): raise it on tab 2 or the zero-voltage numbers are optimistic", eng(*fet, "F"), eng(*c_eq, "F")),
    }
}

/// Stage losses at one point of a plot.
type Sweep = Vec<(f64, lsw::Result)>;

impl App {
    pub(crate) fn llc_switching_problems(&self) -> Vec<String> {
        if !self.llc_xf_ready() {
            return Vec::new();
        }
        let s = self.llc_fed();
        let key = crate::memo::fingerprint(&(&s, &self.llc_sw.build));
        self.memo.get("llc_switching_problems", key, || lsw::check(&s, &self.llc_sw.build).iter().map(problem_text).collect())
    }

    /// Losses against Vin at the slider's load and against load at the slider's Vin, cached.
    fn llc_switching_sweeps(&self, s: &Spec) -> (Sweep, Sweep) {
        const N: usize = 21;
        let (vin, load) = (self.vin, self.load);
        let key = crate::memo::with_point(crate::memo::fingerprint(&(s, &self.llc_sw.build)), vin, load);
        self.memo.get("llc_switching_sweeps", key, || {
            let at = |v: f64, x: f64| {
                let p = llc::operate(s, v, x);
                (!p.no_solution).then(|| lsw::evaluate(s, &self.llc_sw.build, &p))
            };
            let by_vin = (0..N).map(|i| s.vin_min + (s.vin_max - s.vin_min) * i as f64 / (N - 1) as f64).filter_map(|v| at(v, load).map(|r| (v, r))).collect();
            let by_load = (0..N).map(|i| 0.05 + 0.95 * i as f64 / (N - 1) as f64).filter_map(|x| at(vin, x).map(|r| (x * 100.0, r))).collect();
            (by_vin, by_load)
        })
    }

    pub(crate) fn llc_switching_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{}: switches and rectifiers", self.topology.name()));
        if !self.llc_xf_ready() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        self.op_sliders(ui);
        ui.add_space(4.0);
        let s = self.llc_fed();
        let (vin, load) = (self.vin, self.load);
        let p = self.llc_point();
        let lists = (self.sw.my_fets.clone(), self.sw.fets.clone());
        let library: Vec<Fet> = lists.0.iter().chain(&lists.1).cloned().collect();
        let diodes = self.db.as_ref().and_then(|d| d.borrow().diodes().ok()).unwrap_or_default();
        let db = self.db.clone();
        let (by_vin, by_load) = self.llc_switching_sweeps(&s);
        let sw_message = self.sw.message.clone();
        let g_key = crate::memo::fingerprint(&(&s, &self.llc_sw.build));
        let g = self.memo.get("llc_switching_suggest", g_key, || lsw::suggest(&s, &self.llc_sw.build));
        let st = &mut self.llc_sw;
        let r = lsw::evaluate(&s, &st.build, &p);
        let at = format!("At Vin {vin} V, {:.0} % load, {}", load * 100.0, eng(p.fs, "Hz"));
        let k = r.switches;

        let mut save = false;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong(format!("Main FETs ({k}, the same part)"));
            sr_picker(ui, 13, &mut st.build.fet, [("Your FETs", &lists.0), ("Library", &lists.1)], &mut st.filters[0]);
            fet_fields(ui, "lsw-fet", &mut st.build.fet, &library);
            ui.horizontal(|ui| {
                let saved = lists.0.iter().any(|f| f.name == st.build.fet.name);
                if ui.add_enabled(db.is_some(), egui::Button::new(if saved { "Replace in my list" } else { "Save to my list" })).clicked() {
                    save = true;
                }
            });
            ui.small(&sw_message);
            ui.add_space(6.0);
            ui.strong("Gate drive and ratings");
            let b = &mut st.build;
            egui::Grid::new("lsw-drive").num_columns(2).striped(true).show(ui, |ui| {
                number(ui, "Gate drive V_GS", &mut b.vgs, 1.0, "V");
                number(ui, "Gate resistance (total)", &mut b.rg, 1.0, "Ω");
                number(ui, "Driver peak current limit", &mut b.i_drive_max, 1.0, "A");
                number(ui, "R_DS(on) hot / 25 °C", &mut b.rds_hot_factor, 1.0, "×");
                number(ui, "V_DS derating", &mut b.derating, 100.0, "%");
            });
            ui.small(match s.variant {
                Variant::Half => "The high-side FET needs a floating drive (bootstrap or gate transformer): not modelled. Dead time and effective Coss: set on tab 2.",
                Variant::Full => "The two high-side FETs need floating drives (bootstrap or gate transformers): not modelled. Dead time and effective Coss: set on tab 2.",
            });

            let ui = &mut cols[1];
            ui.strong(&at);
            egui::Grid::new("lsw-swres").num_columns(2).striped(true).show(ui, |ui| {
                let flag: std::cell::Cell<Option<egui::Color32>> = std::cell::Cell::new(None);
                let mut row = |a: &str, x: String| {
                    ui.label(a);
                    match flag.take() {
                        Some(c) => ui.colored_label(c, egui::RichText::new(x).monospace()),
                        None => ui.monospace(x),
                    };
                    ui.end_row();
                };
                match r.times {
                    Some(t) => {
                        row("Rise / fall time", format!("{} / {}", eng(t.t_rise, "s"), eng(t.t_fall, "s")));
                        row("Peak gate current", eng(t.i_gate_peak, "A"));
                    }
                    None => row("Switching times", "drive cannot switch".into()),
                }
                row("Current at turn-off", format!("{}{}", eng(r.i_off, "A"), if r.i_off > 0.0 { "" } else { " (capacitive: the body diode conducts and recovers)" }));
                row("Node swing / dead time", if p.i_off > 0.0 { format!("{} / {}", eng(p.zvs.t_tr, "s"), eng(s.dead_time, "s")) } else { "no swing".into() });
                row("Turn-on", if r.soft { "zero voltage".into() } else { format!("hard, {} left on the drain, {} of current", eng(r.v_on, "V"), eng(r.i_on, "A")) });
                let (t, c) = crate::derating_ui::limit_line(r.v_stress, st.build.derating * st.build.fet.vds_max);
                flag.set(c);
                row("V_DS off-state peak", t);
                row("Rectifier turn-off", if r.rect_soft { "by itself at zero current".into() } else { format!("cut off at {}", eng(p.i_rect_off, "A")) });
            });
            ui.add_space(6.0);
            egui::Grid::new("lsw-swloss").num_columns(2).striped(true).show(ui, |ui| {
                let mut row = |a: &str, x: f64, strong: bool| {
                    if strong { ui.strong(a) } else { ui.label(a) };
                    ui.monospace(eng(x, "W"));
                    ui.end_row();
                };
                row("FET conduction (each)", r.p_cond, false);
                row("FET turn-off (each)", r.p_off, false);
                row("FET turn-on (each)", r.p_on, false);
                row("C_oss (each)", r.p_coss, false);
                row("Body diode in the dead time (each)", r.p_body, false);
                row("FET total (each)", r.p_fet, true);
                row("Gate drive (in the driver)", r.p_driver, false);
                row("Rectifiers (fitted, all)", r.n_rect as f64 * r.rect.fitted.total(), false);
                row("All of tab 4", r.total(), true);
            });
        });
        if save {
            self.sw.save_fet(st.build.fet.clone());
        }
        ui.separator();
        ui.heading(format!("Rectifier devices ({}, the same part)", r.n_rect));
        ui.small(format!(
            "Each is a diode or a synchronous FET. A FET is suggested when it saves at least {:.0} % of the output power and {} at Vin min or max, full load (GUESS thresholds, as for the flyback outputs). With the losses fed back (tab 6) the tank sees the fitted part's real drop; without them, tab 1's Vf.",
            SR_MIN_SAVING * 100.0,
            eng(SR_MIN_WATTS, "W")
        ));
        ui.add_space(6.0);
        rect_block(
            ui,
            &at,
            &mut st.build.rectifier,
            &r.rect,
            &g,
            &lists,
            &mut st.filters[1],
            &diodes,
            &db,
            "A diode's recovery is charged only where the half period ends with it still conducting (above the resonance). The main FETs do not share it: they turn on softly and the charge flows through the tank.",
        );
        ui.small("Turn-off: the node capacitance (2 × the effective Coss of tab 2) takes the current while the channel closes, so the drain voltage rises slowly and the overlap is small. Not modelled: the synchronous FETs' body-diode recovery, diode junction capacitance, the floating gate drives. Starting parts are made-up values.");
        ui.separator();
        plots(ui, &by_vin, &by_load, vin, load);
        ui.separator();
        let problems = self.llc_switching_problems();
        if problems.is_empty() {
            ui.colored_label(crate::ok_green(ui), "✔ No problems (the parts' ratings and drive)");
        }
        for t in problems {
            ui.colored_label(egui::Color32::RED, format!("⚠ {t}"));
        }
    }
}

/// Losses against Vin (at the slider's load) and against load (at the slider's Vin).
fn plots(ui: &mut egui::Ui, by_vin: &Sweep, by_load: &Sweep, vin: f64, load: f64) {
    let curve = |pts: &Sweep, f: &dyn Fn(&lsw::Result) -> f64| -> Vec<[f64; 2]> { pts.iter().map(|(x, r)| [*x, f(r)]).collect() };
    let text = ui.visuals().text_color();
    let losses = |p: &mut egui_plot::PlotUi, pts: &Sweep, mark: f64| {
        let line = |name: &str, f: &dyn Fn(&lsw::Result) -> f64| Line::new(name, curve(pts, f)).allow_band(false);
        let k = |r: &lsw::Result| r.switches as f64;
        p.line(line("Total", &|r| r.total()).color(text).width(2.0));
        p.line(line("Switch conduction", &|r| k(r) * r.p_cond).color(winding_colour(0)).width(1.5));
        p.line(line("Switching, C_oss, body diode", &|r| k(r) * (r.p_on + r.p_off + r.p_coss + r.p_body)).color(winding_colour(1)).width(1.5));
        p.line(line("Rectifiers", &|r| r.n_rect as f64 * r.rect.fitted.total()).color(winding_colour(2)).width(1.5).style(LineStyle::dashed_loose()));
        p.vline(VLine::new("Operating point", mark).color(egui::Color32::GRAY).style(LineStyle::dotted_loose()));
    };
    let left_legend = || egui_plot::Legend::default().position(egui_plot::Corner::LeftTop);
    ui.strong("Losses");
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        ui.label(format!("Against Vin, at {:.0} % load", load * 100.0));
        plot_frame("lsw-loss-vin", egui::Id::unique("lsw-vin"), 170.0, "Vin (V)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, by_vin, vin));
        let ui = &mut cols[1];
        ui.label(format!("Against load, at Vin {vin} V"));
        plot_frame("lsw-loss-load", egui::Id::unique("lsw-load"), 170.0, "Load (%)", "P (W)").legend(left_legend()).show(ui, |p| losses(p, by_load, load * 100.0));
    });
}

#[cfg(test)]
mod tests {
    use crate::{App, Status, Tab};
    use opd_core::llc::Secondary;
    use opd_core::rectifier::Kind;
    use opd_core::topology::Topology;

    /// 360-420 V → 24 V / 12.5 A in both bridges and rectifiers with the made-up parts: tab 4 has no problems and is done; a 500 V switch and a 30 V rectifier are flagged; the
    /// choice survives save and open; the tab draws with diodes and with synchronous FETs.
    #[test]
    fn llc_tab_4() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let mut app = crate::stage_llc_tab::tests::design(t);
                app.llc.secondary = sec;
                app.sync_llc();
                app.vin = app.spec.vin_min;
                assert!(app.llc_switching_problems().is_empty(), "{t:?}/{sec:?}: {:?}", app.llc_switching_problems());
                assert_eq!(app.status(Tab::Switching), Status::Done, "{t:?}/{sec:?}");
                for sync in [false, true] {
                    app.llc_sw.build.rectifier.kind = if sync { Kind::Sync } else { Kind::Diode };
                    let ctx = eframe::egui::Context::default();
                    for _ in 0..2 {
                        let mut out = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
                            eframe::egui::CentralPanel::default().show(ui, |ui| app.llc_switching_tab(ui));
                        });
                        out.textures_delta.clear();
                    }
                }
                app.llc_sw.build.fet.vds_max = 500.0;
                let p = app.llc_switching_problems();
                assert!(p.iter().any(|x| x.starts_with("Switch V_DS") && x.contains("Vin 420 V")), "{t:?}/{sec:?}: {p:?}");
                assert_eq!(app.status(Tab::Switching), Status::Problems);
                app.llc_sw.build.rectifier.kind = Kind::Diode;
                app.llc_sw.build.rectifier.diode.v_rrm = 30.0;
                assert!(app.llc_switching_problems().iter().any(|x| x.starts_with("Rectifier:")), "{t:?}/{sec:?}");
                app.llc_sw.build.rg = 3.3;
                let mut other = App::new(None);
                let notes = other.apply_project(app.to_project());
                assert!(notes.is_empty(), "{notes:?}");
                assert_eq!(other.llc_sw.build, app.llc_sw.build, "{t:?}/{sec:?}");
            }
        }
    }
}
