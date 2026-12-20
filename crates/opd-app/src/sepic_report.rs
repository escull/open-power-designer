// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9 for the SEPIC (slice 6): status and problems of every tab, key results, the bill of materials, the HTML report with the SEPIC's
//! appendix (`appendix_sepic.rs`) and the LTspice export (`opd_core::ltspice_ni` with its SEPIC stage; `design/sepic_report.md`).

use std::fmt::Write as _;

use eframe::egui;
use opd_core::control::{BodePoint, PM_MIN};
use opd_core::ni_budget::Group;
use opd_core::ni_emi as ne;
use opd_core::sepic;
use opd_core::sepic_capacitors as sc;
use opd_core::sepic_control::{self as sctl, Mode};
use opd_core::sepic_inductor::Which;
use opd_core::sepic_switching as ssw;

use crate::report::{esc, kv, series, svg_plot, table, today, BomLine, Refs, Series};
use crate::{eng, App, Status, Tab};

/// One period of the inductor, switch and diode currents (twice), for the report plot.
fn waves(p: &sepic::Point, fsw: f64) -> [Vec<[f64; 2]>; 4] {
    let t = 1.0 / fsw;
    let (lo1, hi1, lo2, hi2) = (p.l1.min, p.l1.max, p.l2.min, p.l2.max);
    let (mut l1, mut l2, mut sw, mut di) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for k in 0..2 {
        let t0 = k as f64 * t;
        let (a, b, c) = (t0, t0 + p.t_on, t0 + p.t_on + p.t_off);
        l1.extend([[a, lo1], [b, hi1], [c, lo1], [t0 + t, lo1]]);
        l2.extend([[a, lo2], [b, hi2], [c, lo2], [t0 + t, lo2]]);
        sw.extend([[a, 0.0], [a, lo1 + lo2], [b, hi1 + hi2], [b, 0.0], [t0 + t, 0.0]]);
        di.extend([[a, 0.0], [b, 0.0], [b, hi1 + hi2], [c, lo1 + lo2], [c, 0.0], [t0 + t, 0.0]]);
    }
    let us = |v: Vec<[f64; 2]>| v.into_iter().map(|q| [q[0] * 1e6, q[1]]).collect();
    [us(l1), us(l2), us(sw), us(di)]
}

impl App {
    pub(crate) fn sepic_tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => {
                    let mut v = if self.requirements_ok() { Vec::new() } else { vec!["Requirements incomplete (input range, frequency or outputs)".to_string()] };
                    v.extend(self.requirement_warnings());
                    v
                }
                Tab::PowerStage => self.sepic_problems(),
                Tab::Magnetics => self.sepic_ind_problems(),
                Tab::Switching => self.sepic_switching_problems(),
                Tab::Capacitors => self.sepic_caps_problems(),
                Tab::Losses => self.sepic_losses_problems(),
                Tab::Control => self.sepic_control_problems(),
                Tab::Emi => self.sepic_emi_problems(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The tab 3 designs in words: (part, value, rating) for each, empty before they exist.
    pub(crate) fn sepic_inductor_lines(&self) -> Vec<(String, String, String)> {
        if !self.sepic_ind_started() {
            return Vec::new();
        }
        let (s, parts) = (self.sepic_spec(), self.sepic_run_parts());
        let i_pk = |which: Which| {
            let st = opd_core::sepic_inductor::Stage { spec: &s, parts: &parts, which };
            [s.vin_min, s.vin_max].iter().map(|&v| st.op(v, 1.0).windings.iter().map(|w| w.max).fold(0.0, f64::max)).fold(0.0, f64::max)
        };
        self.sepic_whiches()
            .into_iter()
            .zip(&self.sepic_ind)
            .map(|(which, i)| {
                let b = &i.build;
                let l = opd_core::magnetics::inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap);
                let wires = if which == Which::Coupled {
                    format!("{} turns each of {} × {:.2} mm (winding 1) and {} × {:.2} mm (winding 2)", b.primary.turns, b.primary.strands, b.primary.d * 1e3, b.primary.strands, b.secondaries.first().map_or(0.0, |w| w.d) * 1e3)
                } else {
                    format!("{} turns of {} × {:.2} mm", b.primary.turns, b.primary.strands, b.primary.d * 1e3)
                };
                let name = match which {
                    Which::L1 => "L1 (ferrite, gapped)",
                    Which::L2 => "L2 (ferrite, gapped)",
                    Which::Coupled => "Coupled inductor (ferrite, gapped, two windings)",
                };
                (name.to_string(), format!("{} {}, {wires}, gap {:.2} mm", b.core.name(), b.material.name, b.gap * 1e3), format!("L_w {}, I_pk {}", eng(l, "H"), eng(i_pk(which), "A")))
            })
            .collect()
    }

    pub(crate) fn sepic_bom(&self) -> Vec<BomLine> {
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let s = self.sepic_spec();
        let parts = self.sepic_run_parts();
        let caps = self.sepic_caps_models();
        let e = &self.sepic_emi.build.fitted();
        if e.c_line > 0.0 {
            add(refs.next("C"), "Line-side filter capacitor", eng(e.c_line, "F"), format!("≥ {:.0} V", s.vin_max / caps.derating), 1, "across the input lines");
        }
        if e.l_cm > 0.0 {
            add(refs.next("L"), "Common-mode choke", eng(e.l_cm, "H"), "input current".into(), 1, "its leakage counts towards the DM inductance");
        }
        if e.l_dm > 0.0 {
            add(refs.next("L"), "DM filter inductor", eng(e.l_dm, "H"), "input current".into(), 1, "both lines together");
        }
        if e.cy > 0.0 {
            add(refs.take("C", 2), "Y capacitor (line to chassis)", eng(e.cy, "F"), format!("≥ {:.0} V", s.vin_max / caps.derating), 2, "");
        }
        if e.rd > 0.0 && e.cd > 0.0 {
            add(refs.next("R"), "Filter damping resistor", eng(e.rd, "Ω"), String::new(), 1, "or the damping capacitor's own ESR");
            add(refs.next("C"), "Filter damping capacitor", eng(e.cd, "F"), format!("≥ {:.0} V", s.vin_max / caps.derating), 1, "across the input bank");
        }
        for (i, p) in caps.input.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.sepic_caps_build().input.parts, i, p), format!("{:.0} V rated, ESR {}", caps.input.v_rated, eng(p.esr, "Ω")), p.count, "input bank");
        }
        // Inductors.
        let lines = self.sepic_inductor_lines();
        if lines.is_empty() {
            if self.sepic.coupled {
                add(refs.next("L"), "Coupled inductor (not designed yet)", eng(self.sepic.l1, "H"), format!("k {}", self.sepic.k), 1, "tab 3, two equal windings");
            } else {
                add(refs.next("L"), "L1 (not designed yet)", eng(self.sepic.l1, "H"), String::new(), 1, "tab 3");
                add(refs.next("L"), "L2 (not designed yet)", eng(self.sepic.l2, "H"), String::new(), 1, "tab 3");
            }
        }
        for (part, value, rating) in lines {
            add(refs.next("L"), &part, value, rating, 1, "tab 3");
        }
        // Coupling capacitor.
        let hi = sepic::operate(&s, &parts, s.vin_max, 1.0);
        for (i, p) in caps.c1.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.sepic_caps_build().c1.parts, i, p), format!("{:.0} V rated, {} RMS, ESR {}", caps.c1.v_rated, eng(hi.c1.rms, "A"), eng(p.esr, "Ω")), p.count, "coupling capacitor C1");
        }
        if let Some(d) = parts.damper {
            let p = d.loss(hi.v_c1_ripple, s.fsw);
            add(refs.next("R"), "C1 damper resistor", eng(d.rd, "Ω"), format!("≥ {} dissipation (2× margin)", eng(2.0 * p, "W")), 1, "in series with the damper capacitor, across C1");
            add(
                refs.next("C"),
                "C1 damper capacitor",
                eng(d.cd, "F"),
                format!("{:.0} V rated, {} RMS", caps.c1.v_rated, eng(d.i_rms(hi.v_c1_ripple, s.fsw), "A")),
                1,
                "film or ceramic (low ESR), across C1 with the damper resistor",
            );
        }
        // Switch and diode.
        let b = &self.sepic_sw.build;
        add(refs.next("Q"), &b.fet.name, format!("{}, {}", eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω")), format!("off-state {:.1} V", hi.v_switch), 1, if s.variant == sepic::Variant::Zeta { "main FET (high side, in series with the source: floating or bootstrap gate driver)" } else { "main FET (low side)" });
        add(refs.next("R"), "Gate resistor (total)", eng(b.rg, "Ω"), String::new(), 1, "driver + external + FET internal");
        let d = &b.rectifier.diode;
        add(refs.next("D"), &d.name, format!("V_F {}", eng(d.vf, "V")), format!("V_RRM {}, reverse {:.1} V", eng(d.v_rrm, "V"), hi.v_diode), 1, "output diode");
        for (i, p) in caps.output.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.sepic_caps_build().output.parts, i, p), format!("{:.0} V rated, ESR {}", caps.output.v_rated, eng(p.esr, "Ω")), p.count, "output bank");
        }
        // Control.
        let c = &self.sepic_ctl.build;
        add(refs.next("U"), &format!("PWM controller ({})", c.mode.name().to_lowercase()), "-".into(), String::new(), 1, &format!("reference {}, {}", eng(c.v_ref, "V"), c.amp.name().to_lowercase()));
        if c.mode == Mode::PeakCurrent && c.rs > 0.0 {
            let lo = sepic::operate(&s, &parts, s.vin_min, 1.0);
            add(refs.next("R"), "Current-sense resistor", eng(c.rs, "Ω"), format!("≥ {}", eng(2.0 * sctl::sense_loss(c.rs, &lo), "W")), 1, "in the switch path");
        }
        add(refs.next("R"), "R_FBT (divider top)", eng(c.r_fbt, "Ω"), "1 %".into(), 1, "from the output");
        add(refs.next("R"), "R_FBB (divider bottom)", eng(c.r_fbb, "Ω"), "1 %".into(), 1, "");
        add(refs.next("R"), "R_C (compensation)", eng(c.r_comp, "Ω"), String::new(), 1, "");
        add(refs.next("C"), "C_C (compensation)", eng(c.c_comp, "F"), String::new(), 1, "");
        add(refs.next("C"), "C_HF (compensation)", eng(c.c_hf, "F"), String::new(), 1, "");
        if c.c_ff > 0.0 {
            if c.r_ff > 0.0 {
                add(refs.next("R"), "R_FF (feed-forward)", eng(c.r_ff, "Ω"), String::new(), 1, "in series with C_FF, across R_FBT");
            }
            add(refs.next("C"), "C_FF (feed-forward)", eng(c.c_ff, "F"), String::new(), 1, "across R_FBT (type III)");
        }
        v
    }

    pub(crate) fn sepic_report_html(&self) -> String {
        let s = self.sepic_spec();
        let parts = self.sepic_run_parts();
        let caps = self.sepic_caps_models();
        let mut h = String::new();
        let title = match self.name.trim() {
            "" => format!("{} design report", self.topology.name()),
            name => format!("{name}: {} design report", self.topology.name()),
        };
        let _ = write!(h, "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>\
            body{{font-family:sans-serif;font-size:13px;margin:24px;max-width:960px;color:#222}}\
            h1{{font-size:22px}}h2{{font-size:17px;margin-top:28px;border-bottom:1px solid #ccc}}\
            table{{border-collapse:collapse;margin:6px 0}}td,th{{border:1px solid #ccc;padding:3px 7px;text-align:left}}\
            th{{background:#f2f2f2}}h3{{font-size:14px;margin:16px 0 4px}}.eq{{font-family:Consolas,monospace;margin:2px 0 2px 18px}}.bad{{color:#b00}}.ok{{color:#070}}.note{{color:#666;font-size:11px}}\
            @media print{{h2{{page-break-after:avoid}}svg,table{{page-break-inside:avoid}}}}</style></head><body>", esc(&title));
        let _ = write!(h, "<h1>{}</h1><p>{} · Open Power Designer · file {}</p>", esc(&title), today(), esc(self.file_path.trim()));
        h.push_str("<p class=\"note\">Values marked GUESS in the tabs are starting values to replace with datasheet data. Every model, equation and \
            assumption is in the appendix and, numbered, in the design notes (design/sepic_*.md in the repository).</p>");

        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.sepic_tab_problems() {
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

        // 1-2 Requirements and stage.
        h.push_str("<h2>1 Requirements</h2>");
        let o = &self.spec.outputs[self.spec.main];
        h.push_str(&kv(&[
            ("Topology", self.topology.name().to_string()),
            ("Input (DC)", format!("{} – {} V", s.vin_min, s.vin_max)),
            ("Output", format!("{} ({} at {})", o.name, eng(s.vout, "V"), eng(s.iout, "A"))),
            ("Switching frequency", eng(s.fsw, "Hz")),
            ("Ripple target (share of each inductor's current)", format!("{:.0} %", s.ripple1 * 100.0)),
            ("Diode drop (tab 1)", eng(s.vf, "V")),
        ]));
        h.push_str(&format!("<h2>2 Power stage{}</h2>", if s.extra.is_some() { " (losses fed back)" } else { "" }));
        h.push_str(&kv(&[
            ("Inductors", if self.sepic.coupled { format!("one coupled inductor, L_w {} per winding, k {}", eng(parts.l1, "H"), self.sepic.k) } else { format!("separate: L1 {}, L2 {}", eng(parts.l1, "H"), eng(parts.l2, "H")) }),
            ("Coupling capacitor C1 (tab 2)", eng(self.sepic.c1, "F")),
            (
                "C1 damper (tab 2)",
                parts.damper.map_or("none (the C1 resonance is damped enough, or voltage mode)".to_string(), |d| format!("{} in series with {}, across C1", eng(d.rd, "Ω"), eng(d.cd, "F"))),
            ),
        ]));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.1] {
                let p = sepic::operate(&s, &parts, vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if p.ccm { "CCM".into() } else { "DCM".into() },
                    format!("{:.1} %", p.duty * 100.0),
                    format!("{} / {}", eng(p.ripple1, "A"), eng(p.ripple2, "A")),
                    format!("{} / {}", eng(p.l1.max, "A"), eng(p.l2.max, "A")),
                    eng(p.switch.max, "A"),
                    eng(p.v_c1_ripple, "V"),
                    p.f_rhpz.map_or("–".into(), |f| eng(f, "Hz")),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Mode", "Duty", "Ripple L1 / L2", "Peak L1 / L2", "Switch peak", "C1 ripple", "RHP zero"], &rows));
        let p = sepic::operate(&s, &parts, s.vin_min, 1.0);
        let [l1, l2, sw, di] = waves(&p, s.fsw);
        h.push_str(&svg_plot(&format!("Currents at Vin {} V, full load", s.vin_min), "t (µs)", "I (A)", false, None, &[
            series("L1", "#1f77b4", l1),
            series("L2", "#9467bd", l2),
            series("Switch", "#ff7f0e", sw),
            series("Diode", "#2ca02c", di),
        ]));

        // 3 Inductors.
        h.push_str("<h2>3 Inductors</h2>");
        let bud = self.sepic_budget_at(s.vin_min, 1.0);
        let lines = self.sepic_inductor_lines();
        if lines.is_empty() {
            h.push_str("<p class=\"bad\">No inductors designed on tab 3.</p>");
        }
        for ((part, value, rating), c) in lines.into_iter().zip(&bud.inductors) {
            h.push_str(&kv(&[
                ("Part", part),
                ("Build / value", value),
                ("Ratings and stress", rating),
                ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(c.core, "W"), eng(c.copper, "W"))),
                ("Temperature (its own model)", c.t.map_or("runs away".into(), |t| format!("{t:.0} °C"))),
            ]));
        }

        // 4 Switching.
        let b = &self.sepic_sw.build;
        let r = ssw::evaluate(&s, b, &p);
        h.push_str("<h2>4 Switch and diode</h2>");
        h.push_str(&kv(&[
            ("Main FET", format!("{} ({}, {}, {})", b.fet.name, eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω"), b.fet.package)),
            ("Gate drive", format!("{} V, {} total", b.vgs, eng(b.rg, "Ω"))),
            ("Diode", format!("{} (V_F {}, V_RRM {})", b.rectifier.diode.name, eng(b.rectifier.diode.vf, "V"), eng(b.rectifier.diode.v_rrm, "V"))),
            ("FET loss at Vin min, full load", format!("{} (conduction {}, on {}, off {}, C_oss {}, recovery {})", eng(r.p_fet, "W"), eng(r.p_cond, "W"), eng(r.p_on, "W"), eng(r.p_off, "W"), eng(r.p_coss, "W"), eng(r.p_recovery, "W"))),
            ("Diode loss at Vin min, full load", eng(r.diode.total(), "W")),
        ]));

        // 5 Capacitors.
        h.push_str("<h2>5 Capacitors</h2>");
        let rc = sc::evaluate(&s, &caps, &p);
        let mut rows = Vec::new();
        for (bank, bk) in [("Input", &caps.input), ("C1", &caps.c1), ("Output", &caps.output)] {
            for q in &bk.parts {
                rows.push(vec![bank.to_string(), q.name.clone(), q.count.to_string(), eng(q.c, "F"), eng(q.esr, "Ω"), eng(q.esl, "H"), format!("{:.0} V", bk.v_rated)]);
            }
        }
        h.push_str(&table(&["Bank", "Part", "×", "C", "ESR", "ESL", "Rated"], &rows));
        let _ = write!(
            h,
            "<p>At Vin {} V, full load: input ripple {} p-p ({} RMS), C1 ripple {} p-p ({} RMS), output ripple {} p-p ({} RMS).</p>",
            s.vin_min, eng(rc.ripple_in, "V"), eng(p.i_cin_rms, "A"), eng(rc.ripple_c1, "V"), eng(p.c1.rms, "A"), eng(rc.ripple_out, "V"), eng(p.i_cout_rms, "A")
        );

        // 6 Losses.
        h.push_str("<h2>6 Losses and efficiency</h2>");
        let groups = [(Group::Inductor, "Inductors"), (Group::Switch, "Main FET"), (Group::Rectifier, "Diode"), (Group::Capacitors, "Capacitors"), (Group::Driver, "Gate drive"), (Group::Sense, "Current sense")];
        let rows: Vec<Vec<String>> = groups.iter().map(|(g, n)| vec![n.to_string(), eng(bud.group(*g), "W"), format!("{:.1} %", 100.0 * bud.group(*g) / bud.p_loss.max(1e-12))]).collect();
        h.push_str(&table(&[&format!("At Vin {} V, full load", s.vin_min), "Loss", "Share"], &rows));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.5, 0.1] {
                let bb = self.sepic_budget_at(vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    eng(bb.p_out, "W"),
                    eng(bb.p_loss, "W"),
                    format!("{:.1} %", bb.efficiency * 100.0),
                    format!("{:.0} °C", bb.tj_fet),
                    format!("{:.0} °C", bb.tj_diode),
                    bb.inductors.iter().filter_map(|c| c.t).map(|t| format!("{t:.0} °C")).collect::<Vec<_>>().join(" / ").to_string(),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "P out", "Losses", "Efficiency", "FET T_j", "Diode T_j", "Inductors"], &rows));
        let eff = |vin: f64| (1..=20).map(|i| i as f64 / 20.0).map(|x| [x * 100.0, self.sepic_budget_at(vin, x).efficiency * 100.0]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Efficiency against load", "Load (%)", "η (%)", false, None, &[series(format!("Vin {} V", s.vin_min), "#1f77b4", eff(s.vin_min)), series(format!("Vin {} V", s.vin_max), "#d62728", eff(s.vin_max))]));

        // 7 Control.
        let c = &self.sepic_ctl.build;
        let out_parts = caps.output.parts.clone();
        let loop_parts = self.sepic_loop_parts();
        let ser = self.sepic_series_design();
        h.push_str("<h2>7 Control loop</h2>");
        let mut items = vec![
            ("Control", format!("{}, {} error amplifier, type {}", c.mode.name(), c.amp.name().to_lowercase(), if c.c_ff > 0.0 { "III" } else { "II" })),
            ("Divider", format!("R_FBT {} / R_FBB {}, reference {} (setpoint {})", eng(c.r_fbt, "Ω"), eng(c.r_fbb, "Ω"), eng(c.v_ref, "V"), eng(c.setpoint(), "V"))),
            ("Network", format!("R_C {}, C_C {}, C_HF {}{}", eng(c.r_comp, "Ω"), eng(c.c_comp, "F"), eng(c.c_hf, "F"), if c.c_ff > 0.0 { format!(", R_FF {}, C_FF {}", eng(c.r_ff, "Ω"), eng(c.c_ff, "F")) } else { String::new() })),
        ];
        match c.mode {
            Mode::PeakCurrent => items.push(("Current sense / slope", format!("{} × {:.2}, {:.3} V/µs at the sense input, limit {}", eng(c.rs, "Ω"), c.a_cs, c.se * 1e-6, eng(c.v_cs_max, "V")))),
            Mode::Voltage => items.push(("PWM ramp", eng(c.v_ramp, "V"))),
        }
        items.push(("Controller limits", format!("max duty {:.0} %, min on-time {}, min off-time {}", c.d_max * 100.0, eng(c.t_on_min, "s"), eng(c.t_off_min, "s"))));
        h.push_str(&kv(&items));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in sctl::CHECK_LOADS {
                let (pl, _, mm) = sctl::analyse(&s, &loop_parts, c, &out_parts, ser, vin, load, sctl::CHECK_POINTS);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if pl.ccm { "CCM".into() } else { "DCM".into() },
                    mm.fc.map_or("none".into(), |f| eng(f, "Hz")),
                    mm.pm.map_or("–".into(), |x| format!("{x:.0}°")),
                    mm.gm.map_or("–".into(), |x| format!("{x:.1} dB")),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Mode", "Crossover", "Phase margin", "Gain margin"], &rows));
        let (_, pts, _) = sctl::analyse(&s, &loop_parts, c, &out_parts, ser, s.vin_min, 1.0, 300);
        let line = |sel: fn(&BodePoint) -> f64| pts.iter().map(|q| [q.f, sel(q)]).collect::<Vec<_>>();
        h.push_str(&svg_plot(&format!("Loop gain at Vin {} V, full load", s.vin_min), "f", "Gain (dB)", true, None, &[
            series("Loop", "#222222", line(|q| q.loop_db)),
            series("Power stage", "#ff7f0e", line(|q| q.plant_db)),
            series("Compensator", "#2ca02c", line(|q| q.comp_db)),
        ]));
        h.push_str(&svg_plot(&format!("Loop phase at Vin {} V, full load", s.vin_min), "f", "Phase (°)", true, None, &[
            series("Loop", "#222222", line(|q| q.loop_deg)),
            Series { name: "−180°".into(), colour: "#d62728", pts: vec![[pts[0].f, -180.0], [pts[pts.len() - 1].f, -180.0]], dashed: true },
        ]));

        // 8 EMI.
        let e = &self.sepic_emi.build;
        h.push_str("<h2>8 Conducted emissions and input filter</h2>");
        let (corners, r_in) = self.sepic_emi_inputs();
        let (ratio, fz) = ne::interaction(&caps.input.parts, e, r_in);
        h.push_str(&kv(&[
            ("Standard", format!("{}, margin aimed for {:.0} dB (LISN 50 Ω ∥ {})", e.standard.name(), e.margin, eng(e.standard.lisn_l(), "H"))),
            (
                "Filter",
                if e.filter {
                    format!("line-side {}, L_DM {}, CM choke {}, Y {} (each)", eng(e.c_line, "F"), eng(e.l_dm, "H"), eng(e.l_cm, "H"), eng(e.cy, "F"))
                } else {
                    "none (the input bank alone)".into()
                },
            ),
            ("Damping", if e.filter && e.rd > 0.0 && e.cd > 0.0 { format!("{} + {} across the input bank", eng(e.rd, "Ω"), eng(e.cd, "F")) } else { "none".into() }),
            ("Switch node to chassis (GUESS unless measured)", eng(e.c_par, "F")),
            ("Filter |Z_out| peak / converter V²/P", format!("{} at {} / {}", eng(ratio * r_in, "Ω"), eng(fz, "Hz"), eng(r_in, "Ω"))),
        ]));
        let mut rows = Vec::new();
        for (vin, src) in &corners {
            if let Some((ln, over)) = ne::worst(&ne::spectrum(src, &caps.input.parts, e), e.standard, |x| x.total) {
                rows.push(vec![format!("{vin} V"), eng(ln.f, "Hz"), format!("{:.1} dBµV", ln.total), format!("{:.1} / {:.1}", ln.dm, ln.cm), format!("{over:+.1} dB")]);
            }
        }
        h.push_str(&table(&["Vin (full load)", "Worst harmonic", "Total", "DM / CM (dBµV)", "To the average limit"], &rows));
        if let Some((_, src)) = corners.last() {
            let lines = ne::spectrum(src, &caps.input.parts, e);
            let f_top = e.standard.f_max();
            let lim: Vec<[f64; 2]> = (0..=300).map(|i| 150e3 * (f_top / 150e3).powf(i as f64 / 300.0)).filter_map(|f| ne::limits(e.standard, f).map(|(_, a)| [f, a])).collect();
            h.push_str(&svg_plot(&format!("Conducted emissions per line at Vin {} V, full load", s.vin_max), "f", "dBµV", true, Some((0.0, 100.0)), &[
                series("Total", "#222222", lines.iter().map(|x| [x.f, x.total]).collect()),
                series("DM", "#ff7f0e", lines.iter().map(|x| [x.f, x.dm]).collect()),
                series("CM", "#2ca02c", lines.iter().map(|x| [x.f, x.cm]).collect()),
                Series { name: "Average limit".into(), colour: "#d62728", pts: lim, dashed: true },
            ]));
        }

        h.push_str("<h2>Bill of materials</h2>");
        let rows: Vec<Vec<String>> = self.sepic_bom().into_iter().map(|x| vec![x.reference, x.part, x.value, x.rating, x.qty.to_string(), x.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress (capacitors and FETs with the tabs' derating, resistors at twice their loss); \
            part names marked \"made-up\" are examples, not real devices. Not in the BOM yet: input fuse, reverse-polarity protection, controller \
            supply and bootstrap parts, snubbers.</p>");
        h.push_str(&crate::appendix::html_sepic());
        h.push_str("</body></html>");
        h
    }

    /// The LTspice export of the stage at the sliders' operating point (with the fed-back losses when on): the buck / boost family's
    /// exporter with the SEPIC's L2, C1 and coupling.
    pub(crate) fn sepic_ltspice_export(&self) -> opd_core::ltspice_ni::Export {
        let s = self.sepic_spec();
        let parts = self.sepic_loop_parts();
        let (vin, load) = (self.vin, self.load);
        let p = sepic::operate(&s, &parts, vin, load);
        let caps = self.sepic_caps_models();
        let b = &self.sepic_sw.build;
        let bud = self.sepic_budget_at(vin, load);
        // Winding resistances: the DC resistance of each winding; core loss as a parallel resistance across each winding from
        // V²_rms (on: V_in, off: V_o'), the coupled inductor's core loss shared by its two windings.
        let (r1, r2) = bud.winding_r();
        let vop = s.vout + s.vf + p.v_x;
        let v2 = (vin * vin * p.t_on + vop * vop * p.t_off) * s.fsw;
        let n_ind = bud.inductors.len();
        let core_r = |k: usize| {
            let share = if n_ind == 1 { 0.5 } else { 1.0 };
            bud.inductors.get(k.min(n_ind.saturating_sub(1))).filter(|c| c.core > 1e-9 && v2 > 0.0).map(|c| v2 / (c.core * share))
        };
        let c1_bank = &caps.c1;
        let c1_c = c1_bank.capacitance();
        let c1_esl = {
            let y: f64 = c1_bank.parts.iter().filter(|q| q.esl > 0.0).map(|q| q.count as f64 / q.esl).sum();
            if y > 0.0 { 1.0 / y } else { 0.0 }
        };
        let ctl = self.sepic_ctl.build.clone();
        let out_parts = caps.output.parts.clone();
        let f_cross = sctl::analyse(&s, &parts, &ctl, &out_parts, self.sepic_series(vin, load), vin, load, sctl::CHECK_POINTS).2.fc;
        let comp0 = match ctl.mode {
            Mode::PeakCurrent => ctl.a_cs * (ctl.rs * p.switch.max + ctl.se * p.t_on),
            Mode::Voltage => p.duty * ctl.v_ramp,
        };
        opd_core::ltspice_ni::Export {
            topology: self.topology,
            fsw: s.fsw,
            vin,
            vout: s.vout,
            iout: s.iout,
            load,
            duty: p.duty,
            i_pk: p.switch.max,
            v_off: p.v_switch,
            i_l: p.l1.avg,
            l: parts.l1,
            l_r: r1,
            r_core: core_r(0),
            filter: self.sepic_emi.build.fitted(),
            input: caps.input.parts.clone(),
            output: out_parts,
            fet: b.fet.clone(),
            rds_hot: b.fet.rds_on * b.rds_hot_factor,
            vgs: b.vgs,
            rg: b.rg,
            kind: opd_core::rectifier::Kind::Diode,
            diode_vf: b.rectifier.diode.vf,
            diode_rd: b.rectifier.diode.rd,
            sync: b.rectifier.sync.fet.clone(),
            sync_rds_hot: b.rectifier.sync.fet.rds_on * b.rectifier.sync.rds_hot_factor,
            sync_vgs: b.rectifier.sync.vgs,
            dead_on: b.rectifier.sync.dead_on,
            dead_off: b.rectifier.sync.dead_off,
            comp0,
            f_cross,
            step: crate::report::LOAD_STEP,
            sepic: Some(opd_core::ltspice_ni::Sepic {
                l2: parts.l2_self(),
                l2_r: if self.sepic.coupled { r2 } else { r2 },
                r_core2: core_r(1),
                i_l2: p.l2.avg,
                c1: if c1_c > 0.0 { c1_c } else { parts.c1 },
                c1_esr: c1_bank.esr_at(s.fsw).unwrap_or(0.0),
                c1_esl,
                k: self.sepic.coupled.then_some(parts.k),
                damper: parts.damper,
            }),
            ctl,
        }
    }

    /// Key results for the tab: efficiency, losses, temperatures at the full-load corners; smallest phase margin and worst emission.
    pub(crate) fn sepic_key_results(&self, ui: &mut egui::Ui) {
        let s = self.sepic_spec();
        egui::Grid::new("sepic-rep-key").num_columns(6).striped(true).show(ui, |ui| {
            for head in ["Vin, full load", "Efficiency", "Losses", "FET T_j", "Diode T_j", "Inductors"] {
                ui.strong(head);
            }
            ui.end_row();
            for vin in [s.vin_min, s.vin_max] {
                let b = self.sepic_budget_at(vin, 1.0);
                ui.label(format!("{vin} V"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(format!("{:.0} °C", b.tj_fet));
                ui.monospace(format!("{:.0} °C", b.tj_diode));
                ui.monospace(b.inductors.iter().filter_map(|c| c.t).map(|t| format!("{t:.0} °C")).collect::<Vec<_>>().join(" / "));
                ui.end_row();
            }
        });
        let parts = self.sepic_loop_parts();
        let out_parts = self.sepic_caps_models().output.parts;
        let ser = self.sepic_series_design();
        let pm_min = [s.vin_min, s.vin_max]
            .iter()
            .flat_map(|&v| sctl::CHECK_LOADS.iter().map(move |&x| (v, x)))
            .filter_map(|(v, x)| sctl::analyse(&s, &parts, &self.sepic_ctl.build, &out_parts, ser, v, x, sctl::CHECK_POINTS).2.pm)
            .fold(f64::MAX, f64::min);
        let (corners, _) = self.sepic_emi_inputs();
        let bank = self.sepic_caps_models().input.parts;
        let emi_worst = corners
            .iter()
            .filter_map(|(_, src)| ne::worst(&ne::spectrum(src, &bank, &self.sepic_emi.build), self.sepic_emi.build.standard, |x| x.total).map(|w| w.1))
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

    fn app(coupled: bool) -> App {
        app_for(Topology::Sepic, coupled)
    }

    fn app_for(t: Topology, coupled: bool) -> App {
        let mut app = App::new(None);
        app.topology = t;
        app.sepic.coupled = coupled;
        app.spec.vin_min = 6.0;
        app.spec.vin_max = 15.0;
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 1.5;
        app.spec.main = 0;
        app.vin = 9.0;
        app.load = 1.0;
        app.sync_sepic();
        app.sync_sepic_control();
        app.sync_sepic_damper();
        app.sync_sepic_emi();
        app
    }

    /// A SEPIC project without a core library (no inductors): the report is complete HTML with the plots and the appendix, names no
    /// the BOM / CSV hold the switch, diode, three banks and the loop parts, and the LTspice files draw connected.
    #[test]
    fn report_for_a_sepic() {
        for coupled in [false, true] {
            let app = app(coupled);
            let html = app.report_html();
            assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"));
            assert_eq!(html.matches("<svg").count(), 5);
            assert!(html.contains("<h3>S1 ") && html.contains("SEPIC design report"));
            let bom = app.bom();
            let inductors = if coupled { "Coupled inductor (not designed yet)" } else { "L2 (not designed yet)" };
            for part in [inductors, "R_FBT (divider top)", "Current-sense resistor"] {
                assert!(bom.iter().any(|b| b.part == part), "{part}");
            }
            assert!(["input bank", "coupling capacitor C1", "output bank"].iter().all(|n| bom.iter().any(|b| b.note == *n)));
            // The suggested C1 damper (peak current mode, weak C1 resonance) is in the BOM, the report and the LTspice drawing.
            assert!(app.sepic.damper.is_some() && bom.iter().any(|b| b.part == "C1 damper resistor") && bom.iter().any(|b| b.part == "C1 damper capacitor"), "{bom:?}");
            assert!(app.report_html().contains("C1 damper (tab 2)"));
            assert!(app.sepic_budget_at(app.vin, app.load).items.iter().any(|i| i.name == "C1 damper resistor" && i.p > 0.0));
            assert_eq!(app.bom_csv().lines().count(), bom.len() + 1);
            let e = app.sepic_ltspice_export();
            assert!(opd_core::ltspice_ni::drawing_problems(&e).is_empty(), "{:?}", opd_core::ltspice_ni::drawing_problems(&e));
            for asc in [opd_core::ltspice_ni::open_loop(&e), opd_core::ltspice_ni::closed_loop(&e)] {
                assert_eq!(asc.contains("K1 L1 L2"), coupled);
                assert!(asc.contains("SYMATTR InstName C1") && asc.contains("SYMATTR InstName L2"));
            }
            // OPD_LTSPICE_OUT=<dir>: keep the files for a look in LTspice.
            if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
                let tag = if coupled { "coupled" } else { "separate" };
                std::fs::write(std::path::Path::new(&dir).join(format!("app_sepic_{tag}_open.asc")), opd_core::ltspice_ni::open_loop(&e)).unwrap();
                std::fs::write(std::path::Path::new(&dir).join(format!("app_sepic_{tag}_closed.asc")), opd_core::ltspice_ni::closed_loop(&e)).unwrap();
            }
        }
    }

    /// With the core library: the inductors appear in the BOM and the report, and the winding / core-loss values reach the LTspice files.
    #[test]
    fn report_with_inductors() {
        let Some(dir) = crate::data_dir() else { return };
        for coupled in [false, true] {
            let mut app = app(coupled);
            app = {
                let mut a = App::new(Some(dir.clone()));
                if a.mag.is_err() {
                    return;
                }
                a.topology = app.topology;
                a.sepic.coupled = coupled;
                a.spec = app.spec.clone();
                a.vin = app.vin;
                a.load = app.load;
                a
            };
            app.sync_sepic();
            app.sync_sepic_ind();
            app.sync_sepic_control();
            app.sync_sepic_damper();
            app.sync_sepic_emi();
            app.feedback = true;
            let key = app.sepic_feed_key().expect("ready");
            app.sepic_refresh_feedback(key);
            let bom = app.bom();
            assert!(bom.iter().any(|b| b.part.contains("ferrite, gapped")), "{bom:?}");
            let e = app.sepic_ltspice_export();
            assert!(e.l_r > 0.0 && e.sepic.as_ref().unwrap().l2_r > 0.0 && e.r_core.is_some());
            // OPD_LTSPICE_OUT=<dir>: the files of the full design (inductors, losses fed back) for a run in LTspice.
            if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
                let tag = if coupled { "coupled" } else { "separate" };
                std::fs::write(std::path::Path::new(&dir).join(format!("full_sepic_{tag}_open.asc")), opd_core::ltspice_ni::open_loop(&e)).unwrap();
                std::fs::write(std::path::Path::new(&dir).join(format!("full_sepic_{tag}_closed.asc")), opd_core::ltspice_ni::closed_loop(&e)).unwrap();
                let b = app.sepic_budget_at(app.vin, app.load);
                eprintln!("MODEL {tag}: Vin {} duty {:.4} eff {:.4} p_loss {:.3} W i_in {:.3} A p_out {:.3}", app.vin, e.duty, b.efficiency, b.p_loss, b.point.i_source, b.p_out);
                if let Some(d) = app.sepic.damper {
                    eprintln!("MODEL {tag}: damper Rd {:.3} Cd {:.3e} C1 ripple {:.3} Vpp I_rms {:.4} A loss {:.4} W", d.rd, d.cd, b.point.v_c1_ripple, d.i_rms(b.point.v_c1_ripple, app.spec.fsw), d.loss(b.point.v_c1_ripple, app.spec.fsw));
                }
            }
            assert!(app.report_html().contains("Losses at Vin min, full load (core / copper)"));
        }
    }

    /// The Ćuk and the Zeta: the report names the topology, the BOM and CSV hold the banks and the loop parts, the LTspice files draw connected with the
    /// stage's own extras (K statement only for the coupled inductor, the negative output of the Ćuk in the .ic line).
    /// OPD_LTSPICE_OUT=<dir>: the files for a run in LTspice.
    #[test]
    fn report_for_a_cuk_and_a_zeta() {
        for t in [Topology::Cuk, Topology::Zeta] {
            for coupled in [false, true] {
                let mut app = app_for(t, coupled);
                if std::env::var("OPD_NO_FILTER").is_ok() {
                    app.sepic_emi.build.filter = false;
                }
                let html = app.report_html();
                assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"));
                assert!(html.contains(&format!("{} design report", t.name())), "{t:?}");
                let bom = app.bom();
                assert!(["input bank", "coupling capacitor C1", "output bank"].iter().all(|n| bom.iter().any(|b| b.note == *n)), "{t:?}");
                assert_eq!(app.bom_csv().lines().count(), bom.len() + 1);
                let e = app.sepic_ltspice_export();
                assert_eq!(e.topology, t);
                assert!(opd_core::ltspice_ni::drawing_problems(&e).is_empty(), "{t:?}: {:?}", opd_core::ltspice_ni::drawing_problems(&e));
                for asc in [opd_core::ltspice_ni::open_loop(&e), opd_core::ltspice_ni::closed_loop(&e)] {
                    assert_eq!(asc.contains("K1 L1 L2"), coupled, "{t:?}");
                    assert!(asc.contains(if t == Topology::Cuk { ".ic V(OUT)=-12" } else { ".ic V(OUT)=12" }), "{t:?}");
                }
                if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
                    let tag = format!("{}_{}{}", if t == Topology::Cuk { "cuk" } else { "zeta" }, if coupled { "coupled" } else { "separate" }, if std::env::var("OPD_NO_FILTER").is_ok() { "_nofilter" } else { "" });
                    std::fs::write(std::path::Path::new(&dir).join(format!("app_{tag}_open.asc")), opd_core::ltspice_ni::open_loop(&e)).unwrap();
                    std::fs::write(std::path::Path::new(&dir).join(format!("app_{tag}_closed.asc")), opd_core::ltspice_ni::closed_loop(&e)).unwrap();
                    let b = app.sepic_budget_at(app.vin, app.load);
                    eprintln!("MODEL {tag}: Vin {} duty {:.4} eff {:.4} p_loss {:.3} W i_in {:.3} A p_out {:.3} damper {:?}", app.vin, e.duty, b.efficiency, b.p_loss, b.point.i_source, b.p_out, app.sepic.damper);
                }
            }
        }
    }
}
