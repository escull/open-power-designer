// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9 for the boost PFC (slice 4): status and problems of every tab, key results, the bill of materials and the HTML
//! report with the PFC appendix (`appendix_pfc.rs`). Design notes `design/pfc_*.md`.

use std::f64::consts::PI;
use std::fmt::Write as _;

use eframe::egui;
use opd_core::control::{BodePoint, PM_MIN};
use opd_core::emi;
use opd_core::inductor_part::Swing;
use opd_core::pfc::{self, Spec};
use opd_core::pfc_budget::{self as pb, Budget, Choke, Group, Parts};
use opd_core::pfc_capacitors as pcap;
use opd_core::pfc_control as pc;
use opd_core::pfc_emi as pe;
use opd_core::pfc_switching as psw;

use crate::report::{esc, kv, series, svg_plot, table, today, BomLine, Refs, Series};
use crate::{eng, App, Status, Tab};

impl App {
    pub(crate) fn pfc_tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => self.pfc_requirement_problems(),
                Tab::PowerStage => self.pfc_problems(),
                Tab::Magnetics => self.pfc_ind_problems(),
                Tab::Switching => self.pfc_switching_problems(),
                Tab::Capacitors => self.pfc_caps_problems(),
                Tab::Losses => self.pfc_losses_problems(),
                Tab::Control => self.pfc_control_problems(),
                Tab::Emi => self.pfc_emi_problems(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The budget at `vac`, full load, with the losses fed back when that is on (cached).
    pub(crate) fn pfc_budget_at(&self, vac: f64) -> Budget {
        let caps = self.pfc_caps_models();
        let key = crate::memo::fingerprint(&(self.pfc_losses_key(&caps), vac.to_bits(), self.feedback));
        self.memo.get("pfc_budget_at", key, || {
            let s = self.pfc_spec();
            let parts = Parts { choke: self.pfc_choke(), switching: &self.pfc_sw.build, capacitors: &caps, thermal: &self.thermal, vmin_holdup: self.pfc.req.vmin_holdup, sense: self.pfc_ctl_build().rs };
            if self.feedback {
                pb::solve(&s, self.pfc.l, &parts, vac).0
            } else {
                pb::budget_with(&s, self.pfc.l, &parts, vac)
            }
        })
    }

    /// Largest inductor current peak over the line range (A).
    fn pfc_i_pk(&self) -> f64 {
        let (s, l) = (self.pfc_spec(), self.pfc.l);
        [s.vac_min, s.vac_max].iter().map(|&v| pfc::operate(&s, l, v).inductor.max).fold(0.0, f64::max)
    }

    /// The inductor of tab 3 in words: (part, value, rating).
    pub(crate) fn pfc_inductor_line(&self) -> Option<(String, String, String)> {
        let i_pk = self.pfc_i_pk();
        Some(match self.pfc_choke() {
            Choke::None => return None,
            Choke::Ferrite(b) => (
                "Boost inductor (ferrite, gapped)".into(),
                format!("{} {}, {} turns of {} × {:.2} mm, gap {:.2} mm", b.core.name(), b.material.name, b.primary.turns, b.primary.strands, b.primary.d * 1e3, b.gap * 1e3),
                format!("L {}, I_pk {}", eng(opd_core::magnetics::inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap), "H"), eng(i_pk, "A")),
            ),
            Choke::Part(p, _) => (
                format!("{} {}", p.maker, p.name).trim().to_string(),
                format!("{} ({})", eng(p.l, "H"), p.size),
                format!("Isat {}, Irms {}; I_pk {}", eng(p.isat, "A"), eng(p.irms, "A"), eng(i_pk, "A")),
            ),
            Choke::Powder(b) => (
                "Boost inductor (powder toroid)".into(),
                format!("{} {} {}, {} turns of {} × {:.2} mm", b.core.maker, b.core.name, b.material.name, b.wire.turns, b.wire.strands, b.wire.d * 1e3),
                format!("L {} (no bias), I_pk {}", eng(b.l_at(0.0), "H"), eng(i_pk, "A")),
            ),
        })
    }

    pub(crate) fn pfc_bom(&self) -> Vec<BomLine> {
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let s = self.pfc_spec();
        let caps = self.pfc_caps_models();
        let f = self.pfc_emi_build();
        let e = &f.emi;
        let vac_pk = 2f64.sqrt() * s.vac_max;
        let x_rating = format!("≥ {:.0} V AC", s.vac_max.max(275.0));
        let y_rating = format!("≥ {:.0} V AC", s.vac_max.max(250.0));
        // Input filter, line side first.
        if e.cx > 0.0 {
            add(refs.next("C"), "X capacitor (X2)", eng(e.cx, "F"), x_rating.clone(), 1, "across the line, first stage");
        }
        if e.l_cm > 0.0 {
            add(refs.next("L"), "Common-mode choke", eng(e.l_cm, "H"), "line current".into(), 1, "first stage; its leakage counts towards the DM inductance");
        }
        if e.l_dm > 0.0 {
            add(refs.next("L"), "DM inductance (loop)", eng(e.l_dm, "H"), "line current".into(), 1, "first stage, or the CM choke's leakage");
        }
        if e.cy > 0.0 {
            add(refs.take("C", 2), "Y capacitor (Y2)", eng(e.cy, "F"), y_rating.clone(), 2, "line and neutral to earth, first stage");
        }
        if let Some(s2) = &f.second {
            if s2.cx > 0.0 {
                add(refs.next("C"), "X capacitor (X2)", eng(s2.cx, "F"), x_rating.clone(), 1, "second stage");
            }
            if s2.l_cm > 0.0 {
                add(refs.next("L"), "Common-mode choke", eng(s2.l_cm, "H"), "line current".into(), 1, "second stage");
            }
            if s2.l_dm > 0.0 {
                add(refs.next("L"), "DM inductance (loop)", eng(s2.l_dm, "H"), "line current".into(), 1, "second stage");
            }
            if s2.cy > 0.0 {
                add(refs.take("C", 2), "Y capacitor (Y2)", eng(s2.cy, "F"), y_rating.clone(), 2, "second stage");
            }
        }
        let sw = &self.pfc_sw.build;
        add(refs.next("BR"), "Bridge rectifier", format!("V_RRM {}", eng(sw.bridge_vrrm, "V")), format!("≥ {:.0} V reverse", vac_pk / sw.derating), 1, "four diodes");
        if f.c_hf > 0.0 {
            add(refs.next("C"), "Film capacitor after the bridge", eng(f.c_hf, "F"), format!("≥ {:.0} V", vac_pk / sw.derating), 1, "shunts the switching ripple (tab 8)");
        }
        match self.pfc_inductor_line() {
            Some((part, value, rating)) => add(refs.next("L"), &part, value, rating, 1, "tab 3"),
            None => add(refs.next("L"), "Boost inductor (not designed yet)", eng(self.pfc.l, "H"), String::new(), 1, "tab 3"),
        }
        let p = pfc::operate(&s, self.pfc.l, s.vac_min);
        add(refs.next("Q"), &sw.fet.name, format!("{}, {}", eng(sw.fet.vds_max, "V"), eng(sw.fet.rds_on, "Ω")), format!("off-state {:.0} V", s.vout + s.vf), 1, "boost FET");
        add(refs.next("R"), "Gate resistor (total)", eng(sw.rg, "Ω"), String::new(), 1, "driver + external + FET internal");
        add(refs.next("D"), &sw.diode.name, format!("V_F {}", eng(sw.diode.vf, "V")), format!("V_RRM {}, reverse {:.0} V", eng(sw.diode.v_rrm, "V"), s.vout + s.vf), 1, "boost diode");
        for q in &caps.bank.parts {
            add(refs.take("C", q.count), &q.name, eng(q.c, "F"), format!("{:.0} V rated, ESR {}", caps.bank.v_rated, eng(q.esr, "Ω")), q.count, "bus capacitor bank");
        }
        let c = self.pfc_ctl_build();
        add(refs.next("U"), "PFC controller (average current mode)", "-".into(), String::new(), 1, &format!("reference {}, multiplier input {}", eng(c.v_ref, "V"), eng(c.v_ea_full, "V")));
        let st = self.pfc_ctl_stage();
        add(refs.next("R"), "Current-sense resistor", eng(c.rs, "Ω"), format!("≥ {}", eng(2.0 * pc::sense_loss(&st, &c), "W")), 1, "in the bridge return");
        add(refs.next("R"), "R_FBT (bus divider top)", eng(c.r_fbt, "Ω"), "1 %".into(), 1, "from the bus");
        add(refs.next("R"), "R_FBB (bus divider bottom)", eng(c.r_fbb, "Ω"), "1 %".into(), 1, "");
        add(refs.next("R"), "R_CI (current amplifier input)", eng(c.current.r_in, "Ω"), String::new(), 1, "");
        add(refs.next("R"), "R_CZ (current compensation)", eng(c.current.r_z, "Ω"), String::new(), 1, "");
        add(refs.next("C"), "C_CZ (current compensation)", eng(c.current.c_z, "F"), String::new(), 1, "");
        add(refs.next("C"), "C_CP (current compensation)", eng(c.current.c_p, "F"), String::new(), 1, "");
        add(refs.next("R"), "R_VZ (voltage compensation)", eng(c.voltage.r_z, "Ω"), String::new(), 1, "");
        add(refs.next("C"), "C_VZ (voltage compensation)", eng(c.voltage.c_z, "F"), String::new(), 1, "");
        add(refs.next("C"), "C_VP (voltage compensation)", eng(c.voltage.c_p, "F"), String::new(), 1, "");
        let _ = p;
        v
    }

    pub(crate) fn pfc_report_html(&self) -> String {
        let s = self.pfc_spec();
        let l = self.pfc.l;
        let r = &self.pfc.req;
        let caps = self.pfc_caps_models();
        let mut h = String::new();
        let title = match self.name.trim() {
            "" => "Boost PFC design report".to_string(),
            name => format!("{name}: boost PFC design report"),
        };
        let _ = write!(h, "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>\
            body{{font-family:sans-serif;font-size:13px;margin:24px;max-width:960px;color:#222}}\
            h1{{font-size:22px}}h2{{font-size:17px;margin-top:28px;border-bottom:1px solid #ccc}}\
            table{{border-collapse:collapse;margin:6px 0}}td,th{{border:1px solid #ccc;padding:3px 7px;text-align:left}}\
            th{{background:#f2f2f2}}h3{{font-size:14px;margin:16px 0 4px}}.eq{{font-family:Consolas,monospace;margin:2px 0 2px 18px}}.bad{{color:#b00}}.ok{{color:#070}}.note{{color:#666;font-size:11px}}\
            @media print{{h2{{page-break-after:avoid}}svg,table{{page-break-inside:avoid}}}}</style></head><body>", esc(&title));
        let _ = write!(h, "<h1>{}</h1><p>{} · Open Power Designer · file {}</p>", esc(&title), today(), esc(self.file_path.trim()));
        h.push_str("<p class=\"note\">Values marked GUESS in the tabs are starting values to replace with datasheet data. Every model, equation and \
            assumption is in the appendix and, numbered, in the design notes (design/pfc_*.md in the repository). The PFC has no reference \
            design to check against: the models are textbook and checked by energy balance.</p>");

        // Status.
        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.pfc_tab_problems() {
            let mark = match st {
                Status::Done => "done",
                Status::Problems => "problems",
                Status::NotStarted => "not started",
            };
            rows.push(vec![format!("{} {}", tab as usize + 1, tab.title()), mark.to_string(), texts.len().to_string()]);
            for t in texts {
                let _ = write!(list, "<li class=\"bad\">{} – {}</li>", esc(tab.title()), esc(&t));
            }
        }
        h.push_str(&table(&["Tab", "Status", "Open problems"], &rows));
        if list.is_empty() {
            h.push_str("<p class=\"ok\">No open problems.</p>");
        } else {
            let _ = write!(h, "<ul>{list}</ul>");
        }
        if !self.pfc_requirement_problems().is_empty() || s.problem().is_some() {
            h.push_str("<p class=\"bad\">The requirements are incomplete: the rest of the report is left out.</p></body></html>");
            return h;
        }

        // 1-2 Requirements and stage.
        h.push_str("<h2>1 Requirements</h2>");
        h.push_str(&kv(&[
            ("Topology", "Single-phase boost PFC, continuous conduction (average current mode)".to_string()),
            ("Line", format!("{} – {} V RMS, {} Hz", r.vac_min, r.vac_max, r.f_line)),
            ("Bus", format!("{} at {}", eng(r.vout, "V"), eng(r.pout, "W"))),
            ("Switching frequency", eng(r.fsw, "Hz")),
            ("Ripple target (peak-to-peak, share of the peak line current)", format!("{:.0} %", r.ripple * 100.0)),
            ("Ripple target held at", (if r.size_low_line { "the lowest line voltage only" } else { "the worst point of the whole line range" }).to_string()),
            ("Boost diode / bridge drop (tab 1)", format!("{} / {}", eng(r.vf, "V"), eng(r.v_bridge, "V"))),
            ("Hold-up", format!("{} down to {}", eng(r.holdup_time, "s"), eng(r.vmin_holdup, "V"))),
        ]));
        h.push_str("<h2>2 Power stage</h2>");
        h.push_str(&kv(&[("Inductance (tab 2 target)", eng(self.pfc_suggest_l(), "H")), ("Inductance used", eng(l, "H"))]));
        let mut rows = Vec::new();
        for vac in [s.vac_min, s.vac_max] {
            let o = pfc::operate(&s, l, vac);
            rows.push(vec![
                format!("{vac} V"),
                eng(o.ipk, "A"),
                eng(o.iin_rms, "A"),
                format!("{:.3}", o.pf),
                format!("{:.1} %", o.ccm_fraction * 100.0),
                format!("{:.0} – {:.0} %", o.duty_min * 100.0, o.duty_max * 100.0),
                eng(o.inductor.max, "A"),
                eng(o.ripple_pp, "A"),
            ]);
        }
        h.push_str(&table(&["Line", "Peak line current", "RMS line current", "PF (bridge drop only)", "CCM share of the cycle", "Duty", "I_L peak (ripple included)", "Largest ripple (pp)"], &rows));
        let pts = pfc::line_points(&s, l, s.vac_min, 90);
        let ch = |sel: fn(&pfc::LinePoint) -> f64| pts.iter().map(|p| [p.theta * 180.0 / PI, sel(p)]).collect::<Vec<_>>();
        h.push_str(&svg_plot(&format!("Inductor current over half a line cycle at {} V, full load", s.vac_min), "line angle (°)", "I (A)", false, None, &[
            series("Peak (ripple included)", "#d62728", ch(|p| p.il_max)),
            series("Average (line current)", "#1f77b4", ch(|p| p.il_avg)),
            series("Valley", "#2ca02c", ch(|p| p.il_min)),
        ]));

        // 3 Inductor.
        h.push_str("<h2>3 Inductor</h2>");
        let bud_lo = self.pfc_budget_at(s.vac_min);
        match (self.pfc_inductor_line(), bud_lo.choke) {
            (Some((part, value, rating)), Some(c)) => h.push_str(&kv(&[
                ("Part", part),
                ("Build / value", value),
                ("Ratings and stress", rating),
                (&format!("Losses at {} V, full load (core / copper)", s.vac_min), format!("{} / {}", eng(c.core, "W"), eng(c.copper, "W"))),
                ("Temperature (its own model)", c.t.map_or("runs away / no rating".into(), |t| format!("{t:.0} °C"))),
            ])),
            _ => h.push_str("<p class=\"bad\">No inductor chosen on tab 3.</p>"),
        }

        // 4 Switching.
        let b = &self.pfc_sw.build;
        h.push_str("<h2>4 Switch, boost diode and bridge</h2>");
        h.push_str(&kv(&[
            ("Boost FET", format!("{} ({}, {}, {})", b.fet.name, eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω"), b.fet.package)),
            ("Gate drive", format!("{} V, {} total", b.vgs, eng(b.rg, "Ω"))),
            ("Boost diode", format!("{} (V_F {}, V_RRM {})", b.diode.name, eng(b.diode.vf, "V"), eng(b.diode.v_rrm, "V"))),
            ("Bridge", format!("V_RRM {}, drop {}", eng(b.bridge_vrrm, "V"), eng(r.v_bridge, "V"))),
        ]));
        let mut rows = Vec::new();
        for vac in [s.vac_min, s.vac_max] {
            let x = psw::evaluate(&s, l, b, vac);
            rows.push(vec![
                format!("{vac} V"),
                eng(x.p_fet, "W"),
                format!("{} / {} / {} / {} / {}", eng(x.p_cond, "W"), eng(x.p_on, "W"), eng(x.p_off, "W"), eng(x.p_coss, "W"), eng(x.p_recovery, "W")),
                eng(x.diode.total(), "W"),
                eng(x.p_bridge, "W"),
                eng(x.p_driver, "W"),
                eng(x.i_peak, "A"),
            ]);
        }
        h.push_str(&table(&["Line (full load)", "FET", "conduction / turn-on / turn-off / C_oss / recovery", "Boost diode", "Bridge", "Gate drive", "FET peak current"], &rows));

        // 5 Capacitors.
        h.push_str("<h2>5 Bus capacitor</h2>");
        let rows: Vec<Vec<String>> = caps
            .bank
            .parts
            .iter()
            .map(|q| vec![q.name.clone(), q.count.to_string(), eng(q.c, "F"), eng(q.esr, "Ω"), eng(q.esr_lf, "Ω"), format!("{:.0} V", caps.bank.v_rated)])
            .collect();
        h.push_str(&table(&["Part", "×", "C", "ESR (switching)", "ESR (100 Hz)", "Rated"], &rows));
        let mut rows = Vec::new();
        for vac in [s.vac_min, s.vac_max] {
            let x = pcap::evaluate(&s, l, &caps, r.vmin_holdup, vac);
            rows.push(vec![format!("{vac} V"), eng(x.c, "F"), eng(x.ripple_lf, "V"), eng(x.ripple_hf, "V"), eng(x.v_peak, "V"), eng(x.t_holdup, "s"), eng(x.loss, "W")]);
        }
        h.push_str(&table(&["Line (full load)", "Bank C", "Ripple at 2 × line (pp)", "Switching ripple (pp)", "Highest bus voltage", "Hold-up", "ESR loss"], &rows));

        // 6 Losses.
        h.push_str("<h2>6 Losses and efficiency</h2>");
        let bud_hi = self.pfc_budget_at(s.vac_max);
        let groups = [(Group::Inductor, "Inductor"), (Group::Fet, "Boost FET"), (Group::Diode, "Boost diode"), (Group::Bridge, "Input bridge"), (Group::Capacitors, "Bus capacitor (ESR)"), (Group::Driver, "Gate drive"), (Group::Sense, "Current sense")];
        let rows: Vec<Vec<String>> = groups
            .iter()
            .map(|(g, n)| vec![n.to_string(), eng(bud_lo.group(*g), "W"), format!("{:.1} %", 100.0 * bud_lo.group(*g) / bud_lo.p_loss.max(1e-12)), eng(bud_hi.group(*g), "W"), format!("{:.1} %", 100.0 * bud_hi.group(*g) / bud_hi.p_loss.max(1e-12))])
            .collect();
        h.push_str(&table(&["Full load", &format!("{} V", s.vac_min), "Share", &format!("{} V", s.vac_max), "Share"], &rows));
        let rows: Vec<Vec<String>> = [&bud_lo, &bud_hi]
            .iter()
            .map(|x| {
                vec![
                    format!("{} V", x.vac),
                    eng(x.p_out, "W"),
                    eng(x.p_loss, "W"),
                    format!("{:.1} %", x.efficiency * 100.0),
                    format!("{:.3}", x.pf),
                    format!("{:.0} °C", x.tj_fet),
                    format!("{:.0} °C", x.tj_diode),
                    x.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")),
                ]
            })
            .collect();
        h.push_str(&table(&["Line (full load)", "P out", "Losses", "Efficiency", "PF (ideal current)", "FET T_j", "Diode T_j", "Inductor"], &rows));
        let eff: Vec<[f64; 2]> = (0..=6)
            .map(|i| {
                let v = s.vac_min + (s.vac_max - s.vac_min) * i as f64 / 6.0;
                [v, self.pfc_budget_at(v).efficiency * 100.0]
            })
            .collect();
        h.push_str(&svg_plot("Efficiency against line voltage, full load", "Vac (V)", "η (%)", false, None, &[series("Efficiency", "#1f77b4", eff)]));

        // 7 Control.
        let c = self.pfc_ctl_build();
        let st = self.pfc_ctl_stage();
        h.push_str("<h2>7 Control loops</h2>");
        h.push_str(&kv(&[
            ("Divider", format!("R_FBT {} / R_FBB {}, reference {} (setpoint {})", eng(c.r_fbt, "Ω"), eng(c.r_fbb, "Ω"), eng(c.v_ref, "V"), eng(c.setpoint(), "V"))),
            ("Current sense", format!("{} in the bridge return, peak {} of the {} input limit, loss {}", eng(c.rs, "Ω"), eng(pc::v_cs_peak(&st, &c), "V"), eng(c.v_cs_max, "V"), eng(pc::sense_loss(&st, &c), "W"))),
            ("Current amplifier (op-amp, type II)", format!("R_CI {}, R_CZ {}, C_CZ {}, C_CP {}, PWM ramp {}", eng(c.current.r_in, "Ω"), eng(c.current.r_z, "Ω"), eng(c.current.c_z, "F"), eng(c.current.c_p, "F"), eng(c.v_ramp, "V"))),
            ("Voltage amplifier (gm, type II)", format!("g_m {}, R_VZ {}, C_VZ {}, C_VP {}", eng(c.voltage.gm, "S"), eng(c.voltage.r_z, "Ω"), eng(c.voltage.c_z, "F"), eng(c.voltage.c_p, "F"))),
            ("Third harmonic from the bus ripple (THD3)", format!("{:.2} % (at most {:.1} %)", pc::thd3(&st, &c), c.thd_max)),
            ("Line current distortion from the current loop's tracking (THD / PF)", self.pfc_tracking(&st, &c).iter().map(|t| format!("{:.0} V: {:.1} % / {:.3}", t.vac, t.thd, t.pf)).collect::<Vec<_>>().join("; ") + &format!(" (at most {:.0} %)", pc::TRACKING_THD_MAX)),
        ]));
        let (ipts, im) = pc::current_loop(&st, &c, l, 300);
        let mut rows = vec![vec!["Current loop".into(), format!("L = {}", eng(l, "H")), im.fc.map_or("none".into(), |f| eng(f, "Hz")), im.pm.map_or("–".into(), |x| format!("{x:.0}°")), im.gm.map_or("–".into(), |x| format!("{x:.1} dB"))]];
        let mut vpts = Vec::new();
        for load in pc::LOADS {
            let (p, m) = pc::voltage_loop(&st, &c, load, 300);
            rows.push(vec!["Voltage loop".into(), format!("{:.0} % load", load * 100.0), m.fc.map_or("none".into(), |f| eng(f, "Hz")), m.pm.map_or("–".into(), |x| format!("{x:.0}°")), m.gm.map_or("–".into(), |x| format!("{x:.1} dB"))]);
            if vpts.is_empty() {
                vpts = p;
            }
        }
        h.push_str(&table(&["Loop", "At", "Crossover", "Phase margin", "Gain margin"], &rows));
        let (lo, hi) = (self.pfc_ctl.step_lo, self.pfc_ctl.step_hi);
        if let Some(r) = pc::load_step(&st, &c, lo, hi) {
            let rec = |t: Option<f64>| t.map_or(format!("not within ±{:.0} % in {}", pc::RECOVER_BAND * 100.0, eng(r.segment, "s")), |t| eng(t, "s"));
            h.push_str(&format!("<h3>Load step, {:.0} % to {:.0} % and back (bus voltage)</h3>", lo * 100.0, hi * 100.0));
            h.push_str(&kv(&[
                ("Step up: lowest bus voltage", format!("{} (−{:.1} % of {}) after {}", eng(r.dip_v, "V"), r.dip_pct, eng(r.setpoint, "V"), eng(r.t_dip, "s"))),
                ("Step up: back within ±2 %", rec(r.t_recover_up)),
                ("Step down: highest bus voltage", format!("{} (+{:.1} %) after {}", eng(r.over_v, "V"), r.over_pct, eng(r.t_over, "s"))),
                ("Step down: back within ±2 %", rec(r.t_recover_down)),
            ]));
            h.push_str("<p class=\"note\">Averaged model of the slow loop (the 2 × line-frequency ripple is on top); no over- or under-voltage comparators, which real controllers add.</p>");
        }
        let line = |pts: &[BodePoint], sel: fn(&BodePoint) -> f64| pts.iter().map(|q| [q.f, sel(q)]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Current loop gain", "f", "Gain (dB)", true, None, &[
            series("Loop", "#222222", line(&ipts, |q| q.loop_db)),
            series("Power stage", "#ff7f0e", line(&ipts, |q| q.plant_db)),
            series("Compensator", "#2ca02c", line(&ipts, |q| q.comp_db)),
        ]));
        h.push_str(&svg_plot("Current loop phase", "f", "Phase (°)", true, None, &[
            series("Loop", "#222222", line(&ipts, |q| q.loop_deg)),
            Series { name: "−180°".into(), colour: "#d62728", pts: vec![[ipts[0].f, -180.0], [ipts[ipts.len() - 1].f, -180.0]], dashed: true },
        ]));
        h.push_str(&svg_plot("Voltage loop gain, full load", "f", "Gain (dB)", true, None, &[
            series("Loop", "#222222", line(&vpts, |q| q.loop_db)),
            series("Power stage", "#ff7f0e", line(&vpts, |q| q.plant_db)),
            series("Compensator", "#2ca02c", line(&vpts, |q| q.comp_db)),
        ]));
        h.push_str(&svg_plot("Voltage loop phase, full load", "f", "Phase (°)", true, None, &[
            series("Loop", "#222222", line(&vpts, |q| q.loop_deg)),
            Series { name: "−180°".into(), colour: "#d62728", pts: vec![[vpts[0].f, -180.0], [vpts[vpts.len() - 1].f, -180.0]], dashed: true },
        ]));

        // 8 EMI.
        let f = self.pfc_emi_build();
        let e = &f.emi;
        h.push_str("<h2>8 Conducted emissions and AC line filter</h2>");
        let stage = |x: &str, cx: f64, ldm: f64, lcm: f64, cy: f64| format!("{x}: X {}, L_DM {}, CM choke {}, Y {} (each)", eng(cx, "F"), eng(ldm, "H"), eng(lcm, "H"), eng(cy, "F"));
        let mut filter = stage("stage 1", e.cx, e.l_dm, e.l_cm, e.cy);
        if let Some(s2) = &f.second {
            filter = format!("{filter}; {}", stage("stage 2", s2.cx, s2.l_dm, s2.l_cm, s2.cy));
        }
        h.push_str(&kv(&[
            ("Limit", format!("CISPR 32 / EN 55032 mains port, class {:?}, average; margin aimed for {:.0} dB (LISN 50 Ω ∥ 50 µH)", e.class, e.margin)),
            ("Filter", filter),
            ("Film capacitor after the bridge", eng(f.c_hf, "F")),
            ("Switch node to chassis (GUESS unless measured)", eng(e.c_par, "F")),
            ("Earth leakage at the highest line (limit)", format!("{} ({})", eng(pe::leakage(&f, s.vac_max), "A"), eng(e.leakage_max, "A"))),
        ]));
        let corners = self.pfc_emi_corners();
        let mut rows = Vec::new();
        for (vac, src) in &corners {
            if let Some((ln, over)) = emi::worst(&pe::spectrum(src, &f), e.class, |x| x.total) {
                rows.push(vec![format!("{vac} V"), eng(ln.f, "Hz"), format!("{:.1} dBµV", ln.total), format!("{:.1} / {:.1}", ln.dm, ln.cm), format!("{over:+.1} dB")]);
            }
        }
        h.push_str(&table(&["Line (full load)", "Worst harmonic", "Total", "DM / CM (dBµV)", "To the average limit"], &rows));
        if let Some((_, src)) = corners.last() {
            let lines = pe::spectrum(src, &f);
            let lim: Vec<[f64; 2]> = (0..=300).map(|i| 150e3 * (emi::F_MAX / 150e3).powf(i as f64 / 300.0)).filter_map(|f| emi::limits(e.class, f).map(|(_, a)| [f, a])).collect();
            h.push_str(&svg_plot(&format!("Conducted emissions per line at {} V, full load", s.vac_max), "f", "dBµV", true, Some((0.0, 100.0)), &[
                series("Total", "#222222", lines.iter().map(|x| [x.f, x.total]).collect()),
                series("DM", "#ff7f0e", lines.iter().map(|x| [x.f, x.dm]).collect()),
                series("CM", "#2ca02c", lines.iter().map(|x| [x.f, x.cm]).collect()),
                Series { name: "Average limit".into(), colour: "#d62728", pts: lim, dashed: true },
            ]));
        }

        // BOM.
        h.push_str("<h2>Bill of materials</h2>");
        let rows: Vec<Vec<String>> = self.pfc_bom().into_iter().map(|x| vec![x.reference, x.part, x.value, x.rating, x.qty.to_string(), x.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress (capacitors and FETs with the tabs' derating, resistors at twice their loss); \
            part names marked \"made-up\" are examples, not real devices. Not in the BOM yet: input fuse, inrush limiter, controller supply \
            and start-up parts, snubbers. The sense-resistor loss is in the efficiency (tab 6). Not in the report: start-up.</p>");
        h.push_str(&crate::appendix::html_pfc());
        h.push_str("</body></html>");
        h
    }

    /// The LTspice export of the stage at the sliders' operating point (the line voltage of tab 2's plot, the load slider),
    /// with the fed-back losses when that is on.
    pub(crate) fn pfc_ltspice_export(&self) -> opd_core::ltspice_pfc::Export {
        let mut spec = self.pfc_spec();
        let l = self.pfc.l;
        let vac = if self.pfc.view_vac > 0.0 { self.pfc.view_vac } else { spec.vac_min };
        let bud = self.pfc_budget_at(vac);
        if self.feedback {
            spec.p_loss = bud.p_extra_used;
        }
        let o = pfc::operate(&spec, l, vac);
        let (l_r, r_core) = match bud.choke {
            Some(c) => opd_core::ltspice_pfc::inductor_resistances(&spec, l, vac, c.copper, c.core),
            None => (0.0, None),
        };
        let b = &self.pfc_sw.build;
        let ctl = self.pfc_ctl_build();
        let st = self.pfc_ctl_stage();
        let f_ci = pc::current_loop(&st, &ctl, l, 200).1.fc;
        let f_cv = pc::voltage_loop(&st, &ctl, self.load.clamp(0.1, 1.0), 200).1.fc;
        opd_core::ltspice_pfc::Export {
            vac,
            load: self.load.clamp(0.1, 1.0),
            ipk_full: o.ipk,
            i_pk: self.pfc_i_pk(),
            l,
            l_r,
            r_core,
            filter: self.pfc_emi_build(),
            bus: self.pfc_caps_models().bank.parts,
            fet: b.fet.clone(),
            rds_hot: b.fet.rds_on * b.rds_hot_factor,
            vgs: b.vgs,
            rg: b.rg,
            diode_vf: b.diode.vf,
            diode_rd: b.diode.rd,
            f_ci,
            f_cv,
            step: crate::report::LOAD_STEP,
            ctl,
            spec,
        }
    }

    /// Key results in the tab: per line end, then the loop and emission summary.
    pub(crate) fn pfc_key_results(&self, ui: &mut egui::Ui) {
        let s: Spec = self.pfc_spec();
        if !self.pfc_requirement_problems().is_empty() || s.problem().is_some() {
            ui.label("Complete the requirements (tab 1) and the power stage (tab 2) first.");
            return;
        }
        egui::Grid::new("pfc-rep-key").num_columns(7).striped(true).show(ui, |ui| {
            for hd in ["Line, full load", "Efficiency", "PF (ideal current)", "Losses", "FET T_j", "Diode T_j", "Inductor"] {
                ui.strong(hd);
            }
            ui.end_row();
            for vac in [s.vac_min, s.vac_max] {
                let b = self.pfc_budget_at(vac);
                ui.label(format!("{vac} V"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(format!("{:.3}", b.pf));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(format!("{:.0} °C", b.tj_fet));
                ui.monospace(format!("{:.0} °C", b.tj_diode));
                ui.monospace(b.choke.and_then(|c| c.t).map_or("-".into(), |t| format!("{t:.0} °C")));
                ui.end_row();
            }
        });
        let st = self.pfc_ctl_stage();
        let c = self.pfc_ctl_build();
        let (_, im) = pc::current_loop(&st, &c, self.pfc.l, 200);
        let pm_min = pc::LOADS
            .iter()
            .filter_map(|&ld| pc::voltage_loop(&st, &c, ld, 200).1.pm)
            .chain(im.pm)
            .fold(f64::MAX, f64::min);
        let f = self.pfc_emi_build();
        let emi_worst = self
            .pfc_emi_corners()
            .iter()
            .filter_map(|(_, src)| emi::worst(&pe::spectrum(src, &f), f.emi.class, |x| x.total).map(|w| w.1))
            .fold(f64::MIN, f64::max);
        let pm = if pm_min < f64::MAX { format!("{pm_min:.0}°") } else { "–".into() };
        let colour = if pm_min < PM_MIN { egui::Color32::RED } else { ui.visuals().text_color() };
        ui.colored_label(colour, format!("Smallest phase margin {pm}, worst conducted emission {emi_worst:+.1} dB to the average limit."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    fn app() -> App {
        let mut app = App::new(None);
        app.topology = Topology::BoostPfc;
        app.sync_pfc();
        app.sync_pfc_ind();
        app
    }

    /// The default design: the report is complete HTML with plots and the appendix, every tab is in its status table,
    /// the BOM holds the filter, power stage and control parts.
    #[test]
    fn report_of_the_default_design() {
        let mut app = app();
        app.sync_pfc_control();
        let h = app.pfc_report_html();
        for k in ["Status", "1 Requirements", "2 Power stage", "3 Inductor", "4 Switch", "5 Bus capacitor", "6 Losses", "7 Control", "8 Conducted", "Bill of materials", "Appendix: models", "P8 Report", "<svg", "Load step, 50 % to 100 %", "Step up: lowest bus voltage"] {
            assert!(h.contains(k), "{k}");
        }
        assert!(h.ends_with("</body></html>"));
        let bom = app.pfc_bom();
        for k in ["Bridge rectifier", "Common-mode choke", "Y capacitor", "PFC controller", "Current-sense resistor", "Film capacitor"] {
            assert!(bom.iter().any(|b| b.part.contains(k)), "{k}");
        }
        assert_eq!(app.pfc_tab_problems().len(), 8);
        let csv = app.bom_csv();
        assert!(csv.starts_with("Reference,Part,Value"));
    }

    /// With the second filter stage the BOM holds both stages' parts.
    #[test]
    fn two_stage_bom() {
        let mut app = app();
        let one = app.pfc_bom().iter().filter(|b| b.part.contains("Common-mode")).count();
        app.pfc_emi.build.emi.cy /= 2.0;
        app.pfc_emi.build.second = Some(opd_core::pfc_emi::Second { cy: app.pfc_emi.build.emi.cy, ..Default::default() });
        let two = app.pfc_bom().iter().filter(|b| b.part.contains("Common-mode")).count();
        assert_eq!((one, two), (1, 2));
    }

    /// The LTspice files of the default design (and with the second filter stage): the export holds the tab values, the
    /// drawings are connected and the help page names both files.
    #[test]
    fn ltspice_files() {
        let mut app = app();
        app.sync_pfc_control();
        for second in [false, true] {
            if second {
                app.pfc_emi.build.emi.cy /= 2.0;
                app.pfc_emi.build.second = Some(opd_core::pfc_emi::Second { cy: app.pfc_emi.build.emi.cy, ..Default::default() });
            }
            let e = app.pfc_ltspice_export();
            assert_eq!(e.vac, app.pfc_spec().vac_min);
            assert!(e.ipk_full > 0.0 && e.l > 0.0 && e.l_r >= 0.0, "{} {} {}", e.ipk_full, e.l, e.l_r);
            assert_eq!(e.filter.second.is_some(), second);
            let p = opd_core::ltspice_pfc::drawing_problems(&e);
            assert!(p.is_empty(), "{p:?}");
            let help = opd_core::ltspice_pfc::help_html(&e, "x", "a.asc", "b.asc");
            assert!(help.contains("a.asc") && help.contains("b.asc"));
        }
    }

    #[test]
    fn tab_9_draws() {
        let mut app = app();
        app.tab = Tab::Report;
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.report_tab(ui));
        });
        out.textures_delta.clear();
    }
}
