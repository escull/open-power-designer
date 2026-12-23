// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9 for the non-isolated topologies (slice 2): status and problems of every tab, key results, the bill of
//! materials and the HTML report with the buck / boost family's appendix (`appendix_ni.rs`).

use std::fmt::Write as _;

use eframe::egui;
use opd_core::control::{BodePoint, PM_MIN};
use opd_core::inductor_part::Swing;
use opd_core::ni_budget::{Choke, Group};
use opd_core::ni_control::{self as nctl, Mode};
use opd_core::ni_emi as ne;
use opd_core::ni_switching as nsw;
use opd_core::nonisolated::{self as ni, Point};
use opd_core::rectifier::Kind;
use opd_core::topology::Topology;

use crate::report::{esc, kv, series, svg_plot, table, today, BomLine, Refs, Series};
use crate::{eng, App, Status, Tab};

/// One period of the inductor, switch and rectifier currents (twice), for the report plot.
pub(crate) fn waves(p: &Point, fsw: f64) -> [Vec<[f64; 2]>; 3] {
    let t = 1.0 / fsw;
    let (lo, hi) = if p.ccm { (p.inductor.min, p.inductor.max) } else { (0.0, p.inductor.max) };
    let (mut il, mut isw, mut ird) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..2 {
        let t0 = k as f64 * t;
        let (a, b, c) = (t0, t0 + p.t_on, t0 + p.t_on + p.t_off);
        il.extend([[a, lo], [b, hi], [c, lo], [t0 + t, lo]]);
        isw.extend([[a, 0.0], [a, lo], [b, hi], [b, 0.0], [t0 + t, 0.0]]);
        ird.extend([[a, 0.0], [b, 0.0], [b, hi], [c, lo], [c, 0.0], [t0 + t, 0.0]]);
    }
    let us = |v: Vec<[f64; 2]>| v.into_iter().map(|q| [q[0] * 1e6, q[1]]).collect();
    [us(il), us(isw), us(ird)]
}

impl App {
    pub(crate) fn ni_tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => {
                    let mut v = if self.requirements_ok() { Vec::new() } else { vec!["Requirements incomplete (input range, frequency or outputs)".to_string()] };
                    v.extend(self.requirement_warnings());
                    v
                }
                Tab::PowerStage => self.ni_problems(),
                Tab::Magnetics => self.ind_problems(),
                Tab::Switching => self.ni_switching_problems(),
                Tab::Capacitors => self.ni_caps_problems(),
                Tab::Losses => self.ni_losses_problems(),
                Tab::Control => self.ni_control_problems(),
                Tab::Emi => self.ni_emi_problems(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The inductor of tab 3 in words: (part, value, rating).
    pub(crate) fn ni_inductor_line(&self) -> Option<(String, String, String)> {
        let s = self.ni_spec();
        let i_pk = [s.vin_min, s.vin_max].iter().map(|&v| ni::operate(&s, self.ni_l_eff(), v, 1.0).inductor.max).fold(0.0, f64::max);
        Some(match self.ni_choke() {
            Choke::None => return None,
            Choke::Ferrite(b) => (
                "Power inductor (ferrite, gapped)".into(),
                format!(
                    "{} {}, {} turns of {} × {:.2} mm, gap {:.2} mm",
                    b.core.name(),
                    b.material.name,
                    b.primary.turns,
                    b.primary.strands,
                    b.primary.d * 1e3,
                    b.gap * 1e3
                ),
                format!("L {}, I_pk {}", eng(opd_core::magnetics::inductance(&b.core, b.material.mu_i, b.primary.turns, b.gap), "H"), eng(i_pk, "A")),
            ),
            Choke::Part(p, _) => (
                format!("{} {}", p.maker, p.name).trim().to_string(),
                format!("{} ({})", eng(p.l, "H"), p.size),
                format!("Isat {}, Irms {}; I_pk {}", eng(p.isat, "A"), eng(p.irms, "A"), eng(i_pk, "A")),
            ),
            Choke::Powder(b) => (
                "Power inductor (powder toroid)".into(),
                format!("{} {} {}, {} turns of {} × {:.2} mm", b.core.maker, b.core.name, b.material.name, b.wire.turns, b.wire.strands, b.wire.d * 1e3),
                format!("L {} (no bias), I_pk {}", eng(b.l_at(0.0), "H"), eng(i_pk, "A")),
            ),
        })
    }

    pub(crate) fn ni_bom(&self) -> Vec<BomLine> {
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let s = self.ni_spec();
        let l = self.ni_l_eff();
        let caps = self.ni_caps_models();
        let e = &self.ni_emi.build.fitted();
        // Input filter (none when tab 8 has no filter fitted).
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
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.ni_caps_build().input.parts, i, p), format!("{:.0} V rated, ESR {}", caps.input.v_rated, eng(p.esr, "Ω")), p.count, "input bank");
        }
        // Inductor.
        match self.ni_inductor_line() {
            Some((part, value, rating)) => add(refs.next("L"), &part, value, rating, 1, "tab 3"),
            None => add(refs.next("L"), "Power inductor (not designed yet)", eng(self.ni.l, "H"), String::new(), 1, "tab 3"),
        }
        // Switch and rectifier.
        let b = &self.ni_sw.build;
        let sync_buck = s.topology == Topology::SyncBuck;
        let side = if s.topology == Topology::Boost { "main FET (low side)" } else { "main FET (high side: floating or bootstrap gate driver)" };
        let p_hi = ni::operate(&s, l, s.vin_max, 1.0);
        add(refs.next("Q"), &b.fet.name, format!("{}, {}", eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω")), format!("off-state {:.1} V", p_hi.v_switch), 1, side);
        // One gate resistor per FET: two with a synchronous rectifier (the second FET has its own drive).
        let (gate_qty, gate_note) = if b.kind(s.topology) == Kind::Sync {
            (2, "driver + external + FET internal; one per FET")
        } else {
            (1, "driver + external + FET internal")
        };
        add(refs.take("R", gate_qty), "Gate resistor (total)", eng(b.rg, "Ω"), String::new(), gate_qty, gate_note);
        match b.kind(s.topology) {
            Kind::Sync => {
                let r = &b.rectifier.sync;
                add(refs.next("Q"), &r.fet.name, format!("{}, {}", eng(r.fet.vds_max, "V"), eng(r.fet.rds_on, "Ω")), format!("off-state {:.1} V", p_hi.v_rectifier), 1, if sync_buck { "low-side FET" } else { "synchronous rectifier" });
            }
            Kind::Diode => {
                let d = &b.rectifier.diode;
                add(refs.next("D"), &d.name, format!("V_F {}", eng(d.vf, "V")), format!("V_RRM {}, reverse {:.1} V", eng(d.v_rrm, "V"), p_hi.v_rectifier), 1, "rectifier");
            }
        }
        for (i, p) in caps.output.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.ni_caps_build().output.parts, i, p), format!("{:.0} V rated, ESR {}", caps.output.v_rated, eng(p.esr, "Ω")), p.count, "output bank");
        }
        // Control.
        let c = &self.ni_ctl.build;
        let negative = if s.topology == Topology::InvertingBuckBoost { "; negative output: reference the controller to the negative rail or level-shift the feedback" } else { "" };
        add(refs.next("U"), &format!("PWM controller ({})", c.mode.name().to_lowercase()), "-".into(), String::new(), 1, &format!("reference {}, {}{negative}", eng(c.v_ref, "V"), c.amp.name().to_lowercase()));
        if c.mode == Mode::PeakCurrent && c.rs > 0.0 {
            let p_lo = ni::operate(&s, l, s.vin_min, 1.0);
            add(refs.next("R"), "Current-sense resistor", eng(c.rs, "Ω"), format!("≥ {}", eng(2.0 * nctl::sense_loss(c.rs, &p_lo), "W")), 1, "in the switch path");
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

    pub(crate) fn ni_report_html(&self) -> String {
        let s = self.ni_spec();
        let l = self.ni_l_eff();
        let caps = self.ni_caps_models();
        let topo = self.topology;
        let mut h = String::new();
        let kind = topo.name().to_lowercase();
        let title = match self.name.trim() {
            "" => format!("{} design report", topo.name()),
            name => format!("{name}: {kind} design report"),
        };
        let _ = write!(h, "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>\
            body{{font-family:sans-serif;font-size:13px;margin:24px;max-width:960px;color:#222}}\
            h1{{font-size:22px}}h2{{font-size:17px;margin-top:28px;border-bottom:1px solid #ccc}}\
            table{{border-collapse:collapse;margin:6px 0}}td,th{{border:1px solid #ccc;padding:3px 7px;text-align:left}}\
            th{{background:#f2f2f2}}h3{{font-size:14px;margin:16px 0 4px}}.eq{{font-family:Consolas,monospace;margin:2px 0 2px 18px}}.bad{{color:#b00}}.ok{{color:#070}}.note{{color:#666;font-size:11px}}\
            @media print{{h2{{page-break-after:avoid}}svg,table{{page-break-inside:avoid}}}}</style></head><body>", esc(&title));
        let _ = write!(h, "<h1>{}</h1><p>{} · Open Power Designer · file {}</p>", esc(&title), today(), esc(self.file_path.trim()));
        h.push_str("<p class=\"note\">Values marked GUESS in the tabs are starting values to replace with datasheet data. Every model, equation and \
            assumption is in the appendix and, numbered, in the design notes (design/ni_*.md in the repository).</p>");

        // Status.
        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.ni_tab_problems() {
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
        let sign = if topo == Topology::InvertingBuckBoost { "−" } else { "" };
        h.push_str(&kv(&[
            ("Topology", topo.name().to_string()),
            ("Input (DC)", format!("{} – {} V", s.vin_min, s.vin_max)),
            ("Output", format!("{} ({sign}{} at {})", o.name, eng(s.vout, "V"), eng(s.iout, "A"))),
            ("Switching frequency", eng(s.fsw, "Hz")),
            ("Ripple target (share of the inductor current)", format!("{:.0} %", s.ripple * 100.0)),
            ("Rectifier drop (tab 1)", if topo == Topology::SyncBuck { "– (low-side FET)".into() } else { eng(s.vf, "V") }),
        ]));
        h.push_str(&format!("<h2>2 Power stage{}</h2>", if s.extra.is_some() { " (losses fed back)" } else { "" }));
        h.push_str(&kv(&[("Inductance (tab 2 target)", eng(self.ni.l, "H")), ("Inductance the stage runs at (tab 3 choice)", eng(l, "H"))]));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.1] {
                let p = ni::operate(&s, l, vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if p.ccm { "CCM".into() } else { "DCM".into() },
                    format!("{:.1} %", p.duty * 100.0),
                    eng(p.inductor.max - if p.ccm { p.inductor.min } else { 0.0 }, "A"),
                    eng(p.inductor.max, "A"),
                    eng(p.inductor.rms, "A"),
                    p.f_rhpz.map_or("–".into(), |f| eng(f, "Hz")),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Mode", "Duty", "Ripple", "I_L peak", "I_L rms", "RHP zero"], &rows));
        let p = ni::operate(&s, l, s.vin_min, 1.0);
        let [il, isw, ird] = waves(&p, s.fsw);
        h.push_str(&svg_plot(&format!("Currents at Vin {} V, full load", s.vin_min), "t (µs)", "I (A)", false, None, &[
            series("Inductor", "#1f77b4", il),
            series("Switch", "#ff7f0e", isw),
            series(if topo == Topology::SyncBuck { "Low-side FET" } else { "Rectifier" }, "#2ca02c", ird),
        ]));

        // 3 Inductor.
        h.push_str("<h2>3 Inductor</h2>");
        let bud = self.ni_budget_at(s.vin_min, 1.0);
        match (self.ni_inductor_line(), bud.choke) {
            (Some((part, value, rating)), Some(c)) => h.push_str(&kv(&[
                ("Part", part),
                ("Build / value", value),
                ("Ratings and stress", rating),
                ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(c.core, "W"), eng(c.copper, "W"))),
                ("Temperature (its own model)", c.t.map_or("runs away / no rating".into(), |t| format!("{t:.0} °C"))),
            ])),
            _ => h.push_str("<p class=\"bad\">No inductor chosen on tab 3.</p>"),
        }

        // 4 Switching.
        let b = &self.ni_sw.build;
        let r = nsw::evaluate(&s, l, b, &p);
        h.push_str("<h2>4 Switch and rectifier</h2>");
        let rect = match b.kind(topo) {
            Kind::Sync => format!("synchronous FET {} ({}, {})", b.rectifier.sync.fet.name, eng(b.rectifier.sync.fet.vds_max, "V"), eng(b.rectifier.sync.fet.rds_on, "Ω")),
            Kind::Diode => format!("diode {} (V_F {}, V_RRM {})", b.rectifier.diode.name, eng(b.rectifier.diode.vf, "V"), eng(b.rectifier.diode.v_rrm, "V")),
        };
        h.push_str(&kv(&[
            ("Main FET", format!("{} ({}, {}, {})", b.fet.name, eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω"), b.fet.package)),
            ("Gate drive", format!("{} V, {} total", b.vgs, eng(b.rg, "Ω"))),
            ("Rectifier", rect),
            ("FET loss at Vin min, full load", format!("{} (conduction {}, on {}, off {}, C_oss {}, recovery {})", eng(r.p_fet, "W"), eng(r.p_cond, "W"), eng(r.p_on, "W"), eng(r.p_off, "W"), eng(r.p_coss, "W"), eng(r.p_recovery, "W"))),
            ("Rectifier loss at Vin min, full load", eng(r.rect.total(), "W")),
        ]));

        // 5 Capacitors.
        h.push_str("<h2>5 Capacitors</h2>");
        let rc = opd_core::ni_capacitors::evaluate(&s, &caps, &p);
        let mut rows = Vec::new();
        for (bank, bk) in [("Input", &caps.input), ("Output", &caps.output)] {
            for q in &bk.parts {
                rows.push(vec![bank.to_string(), q.name.clone(), q.count.to_string(), eng(q.c, "F"), eng(q.esr, "Ω"), eng(q.esl, "H"), format!("{:.0} V", bk.v_rated)]);
            }
        }
        h.push_str(&table(&["Bank", "Part", "×", "C", "ESR", "ESL", "Rated"], &rows));
        let _ = write!(h, "<p>At Vin {} V, full load: input ripple {} p-p ({} RMS), output ripple {} p-p ({} RMS).</p>", s.vin_min, eng(rc.ripple_in, "V"), eng(p.i_cin_rms, "A"), eng(rc.ripple_out, "V"), eng(p.i_cout_rms, "A"));

        // 6 Losses.
        h.push_str("<h2>6 Losses and efficiency</h2>");
        let groups = [(Group::Inductor, "Inductor"), (Group::Switch, "Main FET"), (Group::Rectifier, "Rectifier"), (Group::Capacitors, "Capacitors"), (Group::Driver, "Gate drive"), (Group::Sense, "Current sense")];
        let rows: Vec<Vec<String>> = groups.iter().map(|(g, n)| vec![n.to_string(), eng(bud.group(*g), "W"), format!("{:.1} %", 100.0 * bud.group(*g) / bud.p_loss.max(1e-12))]).collect();
        h.push_str(&table(&[&format!("At Vin {} V, full load", s.vin_min), "Loss", "Share"], &rows));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.5, 0.1] {
                let bb = self.ni_budget_at(vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    eng(bb.p_out, "W"),
                    eng(bb.p_loss, "W"),
                    format!("{:.1} %", bb.efficiency * 100.0),
                    format!("{:.0} °C", bb.tj_fet),
                    format!("{:.0} °C", bb.tj_rect),
                    bb.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "P out", "Losses", "Efficiency", "FET T_j", "Rectifier T_j", "Inductor"], &rows));
        let eff = |vin: f64| (1..=20).map(|i| i as f64 / 20.0).map(|x| [x * 100.0, self.ni_budget_at(vin, x).efficiency * 100.0]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Efficiency against load", "Load (%)", "η (%)", false, None, &[series(format!("Vin {} V", s.vin_min), "#1f77b4", eff(s.vin_min)), series(format!("Vin {} V", s.vin_max), "#d62728", eff(s.vin_max))]));

        // 7 Control.
        let c = &self.ni_ctl.build;
        let out_parts = caps.output.parts.clone();
        let r_s = self.ni_r_s_design();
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
            for load in nctl::CHECK_LOADS {
                let (pl, _, mm) = nctl::analyse(&s, l, c, &out_parts, r_s, vin, load, nctl::CHECK_POINTS);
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
        let (_, pts, _) = nctl::analyse(&s, l, c, &out_parts, r_s, s.vin_min, 1.0, 300);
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
        let e = &self.ni_emi.build;
        h.push_str("<h2>8 Conducted emissions and input filter</h2>");
        let (corners, r_in) = self.ni_emi_inputs();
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

        // BOM.
        h.push_str("<h2>Bill of materials</h2>");
        let rows: Vec<Vec<String>> = self.ni_bom().into_iter().map(|x| vec![x.reference, x.part, x.value, x.rating, x.qty.to_string(), x.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress (capacitors and FETs with the tabs' derating, resistors at twice their loss); \
            part names marked \"made-up\" are examples, not real devices. Not in the BOM yet: input fuse, reverse-polarity protection, controller \
            supply and bootstrap parts, snubbers.</p>");
        h.push_str(&crate::appendix::html_ni());
        h.push_str("</body></html>");
        h
    }

    /// The LTspice export of the stage at the sliders' operating point (with the fed-back losses when on).
    pub(crate) fn ni_ltspice_export(&self) -> opd_core::ltspice_ni::Export {
        let s = self.ni_spec();
        let l = self.ni_l_eff();
        let (vin, load) = (self.vin, self.load);
        let p = ni::operate(&s, l, vin, load);
        let caps = self.ni_caps_models();
        let b = &self.ni_sw.build;
        let bud = self.ni_budget_at(vin, load);
        let i2 = p.inductor.rms * p.inductor.rms;
        let (l_r, r_core) = match bud.choke {
            Some(c) => {
                // Inductor voltages from the ripple: a = L·ΔI/t_on, b = L·ΔI/t_off; V²_rms = (a²·t_on + b²·t_off)·fsw.
                let di = p.inductor.max - if p.ccm { p.inductor.min } else { 0.0 };
                let (a, bb) = (if p.t_on > 0.0 { l * di / p.t_on } else { 0.0 }, if p.t_off > 0.0 { l * di / p.t_off } else { 0.0 });
                let v2 = (a * a * p.t_on + bb * bb * p.t_off) * s.fsw;
                (if i2 > 0.0 { c.copper / i2 } else { 0.0 }, (c.core > 1e-9 && v2 > 0.0).then(|| v2 / c.core))
            }
            None => (0.0, None),
        };
        let ctl = self.ni_ctl.build.clone();
        let out_parts = caps.output.parts.clone();
        let f_cross = nctl::analyse(&s, l, &ctl, &out_parts, self.ni_r_s(vin, load), vin, load, nctl::CHECK_POINTS).2.fc;
        opd_core::ltspice_ni::Export {
            topology: self.topology,
            fsw: s.fsw,
            vin,
            vout: s.vout,
            iout: s.iout,
            load,
            duty: p.duty,
            i_pk: p.inductor.max,
            v_off: p.v_switch,
            i_l: p.inductor.avg,
            l,
            l_r,
            r_core,
            filter: self.ni_emi.build.fitted(),
            input: caps.input.parts.clone(),
            output: out_parts,
            fet: b.fet.clone(),
            rds_hot: b.fet.rds_on * b.rds_hot_factor,
            vgs: b.vgs,
            rg: b.rg,
            kind: b.kind(self.topology),
            diode_vf: b.rectifier.diode.vf,
            diode_rd: b.rectifier.diode.rd,
            sync: b.rectifier.sync.fet.clone(),
            sync_rds_hot: b.rectifier.sync.fet.rds_on * b.rectifier.sync.rds_hot_factor,
            sync_vgs: b.rectifier.sync.vgs,
            dead_on: b.rectifier.sync.dead_on,
            dead_off: b.rectifier.sync.dead_off,
            comp0: opd_core::ltspice_ni::comp_at(&ctl, &p),
            f_cross,
            step: crate::report::LOAD_STEP,
            ctl,
            sepic: None,
        }
    }

    /// Key results for the tab: efficiency, losses, temperatures at the full-load corners; smallest phase margin
    /// and worst emission.
    pub(crate) fn ni_key_results(&self, ui: &mut egui::Ui) {
        let s = self.ni_spec();
        egui::Grid::new("ni-rep-key").num_columns(6).striped(true).show(ui, |ui| {
            for head in ["Vin, full load", "Efficiency", "Losses", "FET T_j", "Rectifier T_j", "Inductor"] {
                ui.strong(head);
            }
            ui.end_row();
            for vin in [s.vin_min, s.vin_max] {
                let b = self.ni_budget_at(vin, 1.0);
                ui.label(format!("{vin} V"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(format!("{:.0} °C", b.tj_fet));
                ui.monospace(format!("{:.0} °C", b.tj_rect));
                ui.monospace(b.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")));
                ui.end_row();
            }
        });
        let l = self.ni_l_eff();
        let out_parts = self.ni_caps_models().output.parts;
        let r_s = self.ni_r_s_design();
        let pm_min = [s.vin_min, s.vin_max]
            .iter()
            .flat_map(|&v| nctl::CHECK_LOADS.iter().map(move |&x| (v, x)))
            .filter_map(|(v, x)| nctl::analyse(&s, l, &self.ni_ctl.build, &out_parts, r_s, v, x, nctl::CHECK_POINTS).2.pm)
            .fold(f64::MAX, f64::min);
        let (corners, _) = self.ni_emi_inputs();
        let bank = self.ni_caps_models().input.parts;
        let emi_worst = corners
            .iter()
            .filter_map(|(_, src)| ne::worst(&ne::spectrum(src, &bank, &self.ni_emi.build), self.ni_emi.build.standard, |x| x.total).map(|w| w.1))
            .fold(f64::MIN, f64::max);
        let pm = if pm_min < f64::MAX { format!("{pm_min:.0}°") } else { "–".into() };
        let colour = if pm_min < PM_MIN { egui::Color32::RED } else { ui.visuals().text_color() };
        ui.colored_label(colour, format!("Smallest phase margin {pm}, worst conducted emission {emi_worst:+.1} dB to the average limit."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buck project without a core library (no inductor): the report is complete HTML with the plots and the
    /// appendix, and the BOM / CSV hold the switch, rectifier, banks and loop parts.
    #[test]
    fn report_for_a_buck() {
        use opd_core::ni_emi::Build;
        let mut app = App::new(None);
        app.topology = Topology::Buck;
        app.spec.vin_min = 18.0;
        app.spec.vin_max = 36.0;
        app.spec.outputs.truncate(1);
        app.spec.outputs[0].vout = 12.0;
        app.spec.outputs[0].iout = 4.0;
        app.spec.main = 0;
        app.sync_ni();
        app.sync_ni_control();
        app.sync_ni_emi();
        let html = app.ni_report_html();
        assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"));
        assert_eq!(html.matches("<svg").count(), 5);
        assert!(html.contains("<h3>B7 ") && html.contains("Buck design report"));
        let bom = app.ni_bom();
        for part in ["Power inductor (not designed yet)", "R_FBT (divider top)", "Current-sense resistor"] {
            assert!(bom.iter().any(|b| b.part == part), "{part}");
        }
        assert!(bom.iter().any(|b| b.note == "input bank") && bom.iter().any(|b| b.note == "output bank"));
        assert_eq!(app.bom_csv().lines().count(), bom.len() + 1);
        // LTspice export of the same design: connected drawings, nothing unnamed.
        let e = app.ni_ltspice_export();
        assert!(opd_core::ltspice_ni::drawing_problems(&e).is_empty(), "{:?}", opd_core::ltspice_ni::drawing_problems(&e));
        let asc = opd_core::ltspice_ni::closed_loop(&e);
        // OPD_LTSPICE_OUT=<dir>: keep the files for a look in LTspice.
        if let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") {
            std::fs::write(std::path::Path::new(&dir).join("ni_open_loop.asc"), opd_core::ltspice_ni::open_loop(&e)).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("ni_closed_loop.asc"), &asc).unwrap();
        }
        // Tab 8 "None" (maintainer's buck run E3): no filter parts in the BOM, report or LTspice, the emissions over the
        // limit say so; the parts' values are kept.
        assert!(bom.iter().any(|b| b.part == "Line-side filter capacitor"));
        let kept = app.ni_emi.build.clone();
        app.ni_emi.build.filter = false;
        let bom = app.ni_bom();
        assert!(!bom.iter().any(|b| b.part.contains("filter") || b.part.contains("choke") || b.part.contains("Y capacitor")), "{bom:?}");
        assert!(app.ni_report_html().contains("none (the input bank alone)"));
        let asc = opd_core::ltspice_ni::closed_loop(&app.ni_ltspice_export());
        assert!(!asc.contains("C_LINE") && !asc.contains("L_DM1") && !asc.contains("C_Y1") && asc.contains("C_IN1"));
        assert!(app.ni_emi_problems().iter().any(|p| p.contains("no filter fitted")), "{:?}", app.ni_emi_problems());
        assert_eq!(app.ni_emi.build, Build { filter: false, ..kept });
    }

    /// OPD_PROJECT=<file.opd> and OPD_LTSPICE_OUT=<dir>: open a saved buck-family project (the component library
    /// from its usual place when there is one) and write its LTspice files, as the tab 9 button does.
    #[test]
    fn ltspice_files_of_a_project() {
        let (Ok(file), Ok(dir)) = (std::env::var("OPD_PROJECT"), std::env::var("OPD_LTSPICE_OUT")) else { return };
        let mut app = App::new(crate::data_dir());
        let notes = app.apply_project(crate::project::load(std::path::Path::new(&file)).unwrap());
        eprintln!("notes: {notes:?}");
        for _ in 0..3 {
            app.sync_ni();
            app.sync_ind();
            if let Some(key) = app.ni_feed_key() {
                app.ni_refresh_feedback(key);
            }
            app.sync_ni_control();
            app.sync_ni_emi();
        }
        let e = app.ni_ltspice_export();
        eprintln!("L {} Rser {} Rcore {:?} duty {} comp0 {} fc {:?}", e.l, e.l_r, e.r_core, e.duty, e.comp0, e.f_cross);
        std::fs::write(std::path::Path::new(&dir).join("project_open_loop.asc"), opd_core::ltspice_ni::open_loop(&e)).unwrap();
        std::fs::write(std::path::Path::new(&dir).join("project_closed_loop.asc"), opd_core::ltspice_ni::closed_loop(&e)).unwrap();
    }
}