// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9 for the forward family (slice 3): status and problems of every tab, key results, the bill of materials and
//! the HTML report with the forward family's appendix (`appendix_fwd.rs`), and the LTspice export
//! (`opd_core::ltspice_fwd`).

use std::fmt::Write as _;

use eframe::egui;
use opd_core::control::{BodePoint, PM_MIN};
use opd_core::forward::{self as fw, Variant};
use opd_core::fwd_budget::{Device, Group};
use opd_core::fwd_capacitors as fc;
use opd_core::fwd_control as fctl;
use opd_core::fwd_switching as fsw;
use opd_core::ni_control::{self as nctl, Mode};
use opd_core::ni_emi as ne;
use opd_core::rectifier::{Kind, Rectifier};

use crate::fwd_losses_tab::device_name;
use crate::report::{esc, kv, series, svg_plot, table, today, BomLine, Refs, Series};
use crate::{eng, App, Status, Tab};

/// A rectifier position in words: (part, value, rating text without the stress).
fn rectifier_words(r: &Rectifier) -> (String, String, f64) {
    match r.kind {
        Kind::Sync => (r.sync.fet.name.clone(), format!("{}, {}", eng(r.sync.fet.vds_max, "V"), eng(r.sync.fet.rds_on, "Ω")), r.sync.fet.vds_max),
        Kind::Diode => (r.diode.name.clone(), format!("V_F {}", eng(r.diode.vf, "V")), r.diode.v_rrm),
    }
}

impl App {
    pub(crate) fn fwd_tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => {
                    let mut v = if self.requirements_ok() { Vec::new() } else { vec!["Requirements incomplete (input range, frequency or outputs)".to_string()] };
                    v.extend(self.requirement_warnings());
                    v
                }
                Tab::PowerStage => self.fwd_problems(),
                Tab::Magnetics => self.fwd_magnetics_problems(),
                Tab::Switching => self.fwd_switching_problems(),
                Tab::Capacitors => self.fwd_caps_problems(),
                Tab::Losses => self.fwd_losses_problems(),
                Tab::Control => self.fwd_control_problems(),
                Tab::Emi => self.fwd_emi_problems(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The transformer of tab 3 in words: (value, rating), when it is designed.
    fn fwd_transformer_line(&self) -> Option<(String, String)> {
        let x = self.fwd_xf.as_ref().filter(|x| self.fwd_xf_ready() && x.fits(self.fwd_variant()))?;
        let b = &x.build;
        let w = |label: &str, k: usize| {
            let wire = if k == 0 { Some(&b.primary) } else { b.secondaries.get(k - 1) };
            wire.map(|w| format!("{label} {} × {} × {:.2} mm", w.turns, w.strands, w.d * 1e3))
        };
        let windings: Vec<String> = [w("N1", 0), w("N2", 1), w("N3", 2)].into_iter().flatten().collect();
        let s = self.fwd_built();
        Some((
            format!("{} {}, {}{}", b.core.name(), b.material.name, windings.join(", "), if b.gap > 0.0 { format!(", gap {:.2} mm", b.gap * 1e3) } else { String::new() }),
            format!("n = N1/N2 = {:.3}, Lm {}", s.n, eng(s.lm, "H")),
        ))
    }

    pub(crate) fn fwd_bom(&self) -> Vec<BomLine> {
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let s = self.fwd_fed();
        let l = self.ni_l_eff();
        let caps = self.fwd_caps_models();
        let e = &self.fwd_emi.build.fitted();
        let worst = |f: fn(&fw::Point) -> f64| [s.vin_min, s.vin_max].iter().map(|&x| f(&fw::operate(&s, l, x, 1.0))).fold(0.0, f64::max);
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
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.fwd_caps_build().input.parts, i, p), format!("{:.0} V rated, ESR {}", caps.input.v_rated, eng(p.esr, "Ω")), p.count, "input bank");
        }
        // Transformer and output inductor.
        match self.fwd_transformer_line() {
            Some((value, rating)) => add(refs.next("T"), "Forward transformer", value, rating, 1, "tab 3"),
            None => add(refs.next("T"), "Forward transformer (not designed yet)", format!("n {:.3}, Lm {}", s.n, eng(s.lm, "H")), String::new(), 1, "tab 3"),
        }
        match self.ni_inductor_line() {
            Some((part, value, rating)) => add(refs.next("L"), &format!("Output inductor: {part}"), value, rating, 1, "tab 3"),
            None => add(refs.next("L"), "Output inductor (not designed yet)", eng(self.fwd.l, "H"), String::new(), 1, "tab 3"),
        }
        // Switches, reset part, rectifiers.
        let b = &self.fwd_sw.build;
        let k = if s.variant == Variant::TwoSwitch { 2 } else { 1 };
        let v_sw = worst(|p| p.v_switch);
        add(refs.take("Q", k), &b.fet.name, format!("{}, {}", eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω")), format!("off-state {v_sw:.1} V"), k, if k == 2 { "main FETs (high and low side)" } else { "main FET" });
        add(refs.take("R", k), "Gate resistor (total)", eng(b.rg, "Ω"), String::new(), k, "driver + external + FET internal");
        let v_reset = worst(|p| p.v_reset);
        match s.variant {
            Variant::ActiveClamp => {
                add(refs.next("Q"), &b.clamp.fet.name, format!("{}, {}", eng(b.clamp.fet.vds_max, "V"), eng(b.clamp.fet.rds_on, "Ω")), format!("off-state {v_reset:.1} V"), 1, "clamp FET");
                for (i, p) in caps.clamp.parts.iter().enumerate() {
                    add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.fwd_caps_build().clamp.parts, i, p), format!("{:.0} V rated, V_c up to {:.1} V", caps.clamp.v_rated, worst(|p| p.v_clamp)), p.count, "clamp capacitor");
                }
            }
            v => {
                let d = &b.reset_diode;
                let q = if v == Variant::TwoSwitch { 2 } else { 1 };
                add(refs.take("D", q), &d.name, format!("V_F {}", eng(d.vf, "V")), format!("V_RRM {}, reverse {v_reset:.1} V", eng(d.v_rrm, "V")), q, if q == 2 { "reset diodes" } else { "reset diode (reset winding N3)" });
            }
        }
        for (r, note, f) in [(&b.rectifier, "rectifier (in series with the secondary)", (|p: &fw::Point| p.v_rectifier) as fn(&fw::Point) -> f64), (&b.freewheel, "freewheeling rectifier", |p: &fw::Point| p.v_freewheel)] {
            let (name, value, rated) = rectifier_words(r);
            let prefix = if r.kind == Kind::Sync { "Q" } else { "D" };
            add(refs.next(prefix), &name, value, format!("rated {}, reverse {:.1} V", eng(rated, "V"), worst(f)), 1, note);
        }
        for (i, p) in caps.output.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.fwd_caps_build().output.parts, i, p), format!("{:.0} V rated, ESR {}", caps.output.v_rated, eng(p.esr, "Ω")), p.count, "output bank");
        }
        // Control.
        let c = &self.fwd_ctl.build;
        add(refs.next("U"), &format!("PWM controller ({})", c.mode.name().to_lowercase()), "-".into(), format!("max duty ≥ {:.0} %", worst(|p| p.duty) * 100.0), 1, &format!("on the primary; reference {}, {}", eng(c.v_ref, "V"), c.amp.name().to_lowercase()));
        if c.mode == Mode::PeakCurrent && c.rs > 0.0 {
            let p_lo = fw::operate(&s, l, s.vin_min, 1.0);
            add(refs.next("R"), "Current-sense resistor", eng(c.rs, "Ω"), format!("≥ {}", eng(2.0 * fctl::sense_loss(c.rs, &p_lo), "W")), 1, "in the main FET's source");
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
        add(refs.next("U"), "Isolated feedback (optocoupler + shunt regulator, or a secondary-side controller)", "-".into(), String::new(), 1, "not designed (G8)");
        v
    }

    pub(crate) fn fwd_report_html(&self) -> String {
        let s = self.fwd_fed();
        let l = self.ni_l_eff();
        let caps = self.fwd_caps_models();
        let v = s.variant;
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
            assumption is in the appendix and, numbered, in the design notes (design/forward_*.md in the repository).</p>");

        // Status.
        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.fwd_tab_problems() {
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

        // 1 Requirements.
        h.push_str("<h2>1 Requirements</h2>");
        let o = &self.spec.outputs[self.spec.main];
        h.push_str(&kv(&[
            ("Topology", topo.name().to_string()),
            ("Input (DC)", format!("{} – {} V", s.vin_min, s.vin_max)),
            ("Output", format!("{} ({} at {})", o.name, eng(s.vout, "V"), eng(s.iout, "A"))),
            ("Switching frequency", eng(s.fsw, "Hz")),
            ("Max duty (turns-ratio target)", format!("{:.0} %", self.spec.dmax * 100.0)),
            ("Output inductor ripple target", format!("{:.0} %", s.ripple * 100.0)),
            ("Rectifier drop (tab 1)", eng(s.vf, "V")),
        ]));

        // 2 Power stage.
        h.push_str(&format!("<h2>2 Power stage{}</h2>", if s.extra.is_some() { " (losses fed back)" } else { "" }));
        let mut items = vec![
            ("Turns ratio n = N1/N2 (as built)", format!("{:.3}", s.n)),
            ("Magnetising inductance Lm (as built)", eng(s.lm, "H")),
            ("Output inductance (tab 2 target / as the stage runs)", format!("{} / {}", eng(self.fwd.l, "H"), eng(l, "H"))),
        ];
        if v == Variant::SingleSwitch {
            items.push(("Reset winding N3/N1", format!("{:.3}", s.n_reset)));
        }
        h.push_str(&kv(&items));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.1] {
                let p = fw::operate(&s, l, vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if p.out.ccm { "CCM".into() } else { "DCM".into() },
                    format!("{:.1} %", p.duty * 100.0),
                    if v == Variant::ActiveClamp { format!("V_c {:.1} V", p.v_clamp) } else { format!("{} ({})", eng(p.t_reset, "s"), if p.reset_ok { "resets" } else { "does not reset" }) },
                    eng(p.i_mag, "A"),
                    eng(p.switch.max, "A"),
                    format!("{:.1} V", p.v_switch),
                    eng(p.out.inductor.max, "A"),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Output inductor", "Duty", "Reset", "I_m", "Switch peak", "Switch off-state", "I_L peak"], &rows));
        let p = fw::operate(&s, l, s.vin_min, 1.0);
        let [il, irect, ifree] = crate::ni_report::waves(&p.out, s.fsw);
        let t = 1.0 / s.fsw;
        let (lo, hi) = if p.out.ccm { (p.out.inductor.min, p.out.inductor.max) } else { (0.0, p.out.inductor.max) };
        let (m0, m1) = if v == Variant::ActiveClamp { (-p.i_mag / 2.0, p.i_mag / 2.0) } else { (0.0, p.i_mag) };
        let mut isw = Vec::new();
        for k in 0..2 {
            let t0 = k as f64 * t;
            isw.extend([[t0, 0.0], [t0, lo / s.n + m0], [t0 + p.t_on, hi / s.n + m1], [t0 + p.t_on, 0.0], [t0 + t, 0.0]]);
        }
        let isw: Vec<[f64; 2]> = isw.into_iter().map(|q| [q[0] * 1e6, q[1]]).collect();
        h.push_str(&svg_plot(&format!("Currents at Vin {} V, full load", s.vin_min), "t (µs)", "I (A)", false, None, &[
            series("Main switch (primary)", "#ff7f0e", isw),
            series("Output inductor", "#1f77b4", il),
            series("Rectifier", "#2ca02c", irect),
            series("Freewheeling rectifier", "#9467bd", ifree),
        ]));
        let drain = opd_core::fwd_emi::switch_node(&s, &p);
        let drain: Vec<[f64; 2]> = (0..2).flat_map(|k| drain.iter().map(move |q| [(q[0] + k as f64 * t) * 1e6, q[1]])).collect();
        h.push_str(&svg_plot(&format!("Main switch drain at Vin {} V, full load", s.vin_min), "t (µs)", "V (V)", false, None, &[series("Drain", "#d62728", drain)]));

        // 3 Transformer and output inductor.
        h.push_str("<h2>3 Transformer and output inductor</h2>");
        let bud = self.fwd_budget_at(s.vin_min, 1.0);
        match (self.fwd_transformer_line(), bud.transformer) {
            (Some((value, ratio)), Some(x)) => h.push_str(&kv(&[
                ("Transformer", value),
                ("Ratio and magnetising inductance", ratio),
                ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(x.core, "W"), eng(x.copper, "W"))),
                ("Temperature (its own model) / limit", format!("{} / {:.0} °C", x.t.map_or("runs away".into(), |t| format!("{t:.0} °C")), x.t_max)),
            ])),
            _ => h.push_str("<p class=\"bad\">No transformer designed on tab 3.</p>"),
        }
        match (self.ni_inductor_line(), bud.choke) {
            (Some((part, value, rating)), Some(c)) => h.push_str(&kv(&[
                ("Output inductor", part),
                ("Build / value", value),
                ("Ratings and stress", rating),
                ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(c.core, "W"), eng(c.copper, "W"))),
                ("Temperature (its own model)", c.t.map_or("runs away / no rating".into(), |t| format!("{t:.0} °C"))),
            ])),
            _ => h.push_str("<p class=\"bad\">No output inductor chosen on tab 3.</p>"),
        }

        // 4 Switches and rectifiers.
        let b = &self.fwd_sw.build;
        let r = fsw::evaluate(&s, b, &p);
        h.push_str("<h2>4 Switches, reset part and rectifiers</h2>");
        let rect = |x: &Rectifier| {
            let (name, value, rated) = rectifier_words(x);
            format!("{} {name} ({value}, rated {})", if x.kind == Kind::Sync { "synchronous FET" } else { "diode" }, eng(rated, "V"))
        };
        let reset = match v {
            Variant::ActiveClamp => format!("clamp FET {} ({}, {})", b.clamp.fet.name, eng(b.clamp.fet.vds_max, "V"), eng(b.clamp.fet.rds_on, "Ω")),
            _ => format!("{} {} (V_F {}, V_RRM {})", if v == Variant::TwoSwitch { "two diodes" } else { "diode" }, b.reset_diode.name, eng(b.reset_diode.vf, "V"), eng(b.reset_diode.v_rrm, "V")),
        };
        h.push_str(&kv(&[
            ("Main FET", format!("{}{} ({}, {}, {})", if r.switches == 2 { "2 × " } else { "" }, b.fet.name, eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω"), b.fet.package)),
            ("Gate drive", format!("{} V, {} total", b.vgs, eng(b.rg, "Ω"))),
            ("Reset part", reset),
            ("Rectifier", rect(&b.rectifier)),
            ("Freewheeling rectifier", rect(&b.freewheel)),
            ("Each main FET at Vin min, full load", format!("{} (conduction {}, on {}, off {}, C_oss {}, recovery {})", eng(r.p_fet, "W"), eng(r.p_cond, "W"), eng(r.p_on, "W"), eng(r.p_off, "W"), eng(r.p_coss, "W"), eng(r.p_recovery, "W"))),
            ("Reset part / rectifier / freewheeling at Vin min, full load", format!("{} / {} / {}", eng(r.reset.total(), "W"), eng(r.rect.fitted.total(), "W"), eng(r.free.fitted.total(), "W"))),
        ]));

        // 5 Capacitors.
        h.push_str("<h2>5 Capacitors</h2>");
        let rc = fc::evaluate(&s, &caps, &p);
        let mut rows = Vec::new();
        let mut banks = vec![("Input", &caps.input), ("Output", &caps.output)];
        if v == Variant::ActiveClamp {
            banks.push(("Clamp", &caps.clamp));
        }
        for (bank, bk) in banks {
            for q in &bk.parts {
                rows.push(vec![bank.to_string(), q.name.clone(), q.count.to_string(), eng(q.c, "F"), eng(q.esr, "Ω"), eng(q.esl, "H"), format!("{:.0} V", bk.v_rated)]);
            }
        }
        h.push_str(&table(&["Bank", "Part", "×", "C", "ESR", "ESL", "Rated"], &rows));
        let _ = write!(
            h,
            "<p>At Vin {} V, full load: input ripple {} p-p ({} RMS), output ripple {} p-p ({} RMS){}.</p>",
            s.vin_min,
            eng(rc.ripple_in, "V"),
            eng(rc.i_in, "A"),
            eng(rc.ripple_out, "V"),
            eng(rc.i_out, "A"),
            if v == Variant::ActiveClamp { format!(", clamp ripple {} p-p on V_c {:.1} V", eng(rc.ripple_clamp, "V"), p.v_clamp) } else { String::new() }
        );

        // 6 Losses.
        h.push_str("<h2>6 Losses and efficiency</h2>");
        let groups = [
            (Group::Transformer, "Transformer"),
            (Group::Inductor, "Output inductor"),
            (Group::Switch, "Main FET(s)"),
            (Group::Reset, "Reset / clamp"),
            (Group::Rectifier, "Rectifiers"),
            (Group::Capacitors, "Capacitors"),
            (Group::Driver, "Gate drive"),
            (Group::Sense, "Current sense"),
        ];
        let rows: Vec<Vec<String>> = groups.iter().map(|(g, n)| vec![n.to_string(), eng(bud.group(*g), "W"), format!("{:.1} %", 100.0 * bud.group(*g) / bud.p_loss.max(1e-12))]).collect();
        h.push_str(&table(&[&format!("At Vin {} V, full load", s.vin_min), "Loss", "Share"], &rows));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.5, 0.1] {
                let bb = self.fwd_budget_at(vin, load);
                let tj = |d: Device| bb.temp(d).map_or("–".into(), |t| format!("{:.0} °C", t.tj));
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    eng(bb.p_out, "W"),
                    eng(bb.p_loss, "W"),
                    format!("{:.1} %", bb.efficiency * 100.0),
                    tj(Device::MainFet),
                    tj(Device::Reset),
                    tj(Device::Rectifier),
                    tj(Device::Freewheel),
                    bb.transformer.and_then(|x| x.t).map_or("–".into(), |t| format!("{t:.0} °C")),
                    bb.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")),
                ]);
            }
        }
        let sw = &self.fwd_sw.build;
        let heads = [
            "Vin".to_string(),
            "Load".into(),
            "P out".into(),
            "Losses".into(),
            "Efficiency".into(),
            device_name(Device::MainFet, v, sw),
            device_name(Device::Reset, v, sw),
            device_name(Device::Rectifier, v, sw),
            device_name(Device::Freewheel, v, sw),
            "Transformer".into(),
            "Output inductor".into(),
        ];
        h.push_str(&table(&heads.iter().map(String::as_str).collect::<Vec<_>>(), &rows));
        let eff = |vin: f64| (1..=20).map(|i| i as f64 / 20.0).map(|x| [x * 100.0, self.fwd_budget_at(vin, x).efficiency * 100.0]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Efficiency against load", "Load (%)", "η (%)", false, None, &[series(format!("Vin {} V", s.vin_min), "#1f77b4", eff(s.vin_min)), series(format!("Vin {} V", s.vin_max), "#d62728", eff(s.vin_max))]));

        // 7 Control.
        let c = &self.fwd_ctl.build;
        let out_parts = caps.output.parts.clone();
        let r_s = self.fwd_r_s_design();
        h.push_str("<h2>7 Control loop</h2>");
        let mut items = vec![
            ("Control", format!("{}, {} error amplifier, type {}", c.mode.name(), c.amp.name().to_lowercase(), if c.c_ff > 0.0 { "III" } else { "II" })),
            ("Divider", format!("R_FBT {} / R_FBB {}, reference {} (setpoint {})", eng(c.r_fbt, "Ω"), eng(c.r_fbb, "Ω"), eng(c.v_ref, "V"), eng(c.setpoint(), "V"))),
            ("Network", format!("R_C {}, C_C {}, C_HF {}{}", eng(c.r_comp, "Ω"), eng(c.c_comp, "F"), eng(c.c_hf, "F"), if c.c_ff > 0.0 { format!(", R_FF {}, C_FF {}", eng(c.r_ff, "Ω"), eng(c.c_ff, "F")) } else { String::new() })),
        ];
        match c.mode {
            Mode::PeakCurrent => items.push(("Current sense / slope", format!("{} × {:.2} in the main FET's source, {:.3} V/µs at the sense input (magnetising ramp {:.3} V/µs at Vin min), limit {}", eng(c.rs, "Ω"), c.a_cs, c.se * 1e-6, c.rs * s.vin_min / s.lm * 1e-6, eng(c.v_cs_max, "V")))),
            Mode::Voltage => items.push(("PWM ramp", eng(c.v_ramp, "V"))),
        }
        items.push(("Controller limits", format!("max duty {:.0} %, min on-time {}, min off-time {}", c.d_max * 100.0, eng(c.t_on_min, "s"), eng(c.t_off_min, "s"))));
        items.push(("Isolated feedback", "not modelled (G8): the loop is shown as if the amplifier sat on the output's ground".into()));
        h.push_str(&kv(&items));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in nctl::CHECK_LOADS {
                let (pl, _, mm) = fctl::analyse(&s, l, c, &out_parts, r_s, &self.fwd_clamp(), vin, load, nctl::CHECK_POINTS);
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
        h.push_str(&table(&["Vin", "Load", "Output inductor", "Crossover", "Phase margin", "Gain margin"], &rows));
        let (_, pts, _) = fctl::analyse(&s, l, c, &out_parts, r_s, &self.fwd_clamp(), s.vin_min, 1.0, 300);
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
        let e = &self.fwd_emi.build;
        h.push_str("<h2>8 Conducted emissions and input filter</h2>");
        let (corners, r_in) = self.fwd_emi_inputs();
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
            ("Drain to chassis (GUESS unless measured)", eng(e.c_par, "F")),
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
        let rows: Vec<Vec<String>> = self.fwd_bom().into_iter().map(|x| vec![x.reference, x.part, x.value, x.rating, x.qty.to_string(), x.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress at the worst full-load corner (capacitors and FETs with the tabs' derating, \
            resistors at twice their loss); the leakage spike is not in the switch voltages (W5). Part names marked \"made-up\" are examples, \
            not real devices. Not in the BOM yet: input fuse, reverse-polarity protection, controller supply, high-side drive (two-switch, \
            active clamp), snubbers, the isolated feedback's parts.</p>");
        h.push_str(&crate::appendix::html_fwd());
        h.push_str("</body></html>");
        h
    }

    /// The LTspice export of the stage at the sliders' operating point (with the fed-back losses when on).
    pub(crate) fn fwd_ltspice_export(&self) -> opd_core::ltspice_fwd::Export {
        use opd_core::ltspice_fwd::{comp_at, Export, Rect};
        let s = self.fwd_fed();
        let l = self.ni_l_eff();
        let (vin, load) = (self.vin, self.load);
        let p = fw::operate(&s, l, vin, load);
        let caps = self.fwd_caps_models();
        let b = &self.fwd_sw.build;
        let bud = self.fwd_budget_at(vin, load);
        // Transformer: each winding's AC resistance; the core loss as a resistor across the primary, V²_rms / P with the
        // primary at Vin over t_on and at the reset voltage Vin·t_on/t_reset over t_reset.
        let (mut r_w, mut r_core_x) = ([0.0; 3], None);
        if let Some((xb, b_rem)) = self.fwd_transformer() {
            let r = opd_core::fwd_transformer::evaluate(xb, &s, &p, b_rem);
            for (k, w) in r.windings.iter().take(3).enumerate() {
                r_w[k] = w.rac;
            }
            let v_r = if p.t_reset > 0.0 { vin * p.t_on / p.t_reset } else { 0.0 };
            let v2 = (vin * vin * p.t_on + v_r * v_r * p.t_reset) * s.fsw;
            r_core_x = (r.p_core > 1e-9 && v2 > 0.0).then(|| v2 / r.p_core);
        }
        // Output inductor as the buck family's export: copper / I_rms², core loss across it.
        let o = &p.out;
        let i2 = o.inductor.rms * o.inductor.rms;
        let (l_r, r_core) = match bud.choke {
            Some(c) => {
                let di = o.inductor.max - if o.ccm { o.inductor.min } else { 0.0 };
                let (a, bb) = (if o.t_on > 0.0 { l * di / o.t_on } else { 0.0 }, if o.t_off > 0.0 { l * di / o.t_off } else { 0.0 });
                let v2 = (a * a * o.t_on + bb * bb * o.t_off) * s.fsw;
                (if i2 > 0.0 { c.copper / i2 } else { 0.0 }, (c.core > 1e-9 && v2 > 0.0).then(|| v2 / c.core))
            }
            None => (0.0, None),
        };
        let rect = |r: &opd_core::rectifier::Rectifier, v_off: f64| Rect {
            kind: r.kind,
            diode_vf: r.diode.vf,
            diode_rd: r.diode.rd,
            fet: r.sync.fet.clone(),
            rds_hot: r.sync.fet.rds_on * r.sync.rds_hot_factor,
            vgs: r.sync.vgs,
            dead: r.sync.dead_on,
            v_off,
        };
        let ctl = self.fwd_ctl.build.clone();
        let out_parts = caps.output.parts.clone();
        let f_cross = fctl::analyse(&s, l, &ctl, &out_parts, self.fwd_r_s(vin, load), &self.fwd_clamp(), vin, load, nctl::CHECK_POINTS).2.fc;
        Export {
            variant: s.variant,
            fsw: s.fsw,
            vin,
            vout: s.vout,
            iout: s.iout,
            load,
            duty: p.duty,
            n: s.n,
            lm: s.lm,
            n_reset: s.n_reset,
            r_pri: r_w[0],
            r_sec: r_w[1],
            r_rst: r_w[2],
            r_core_x,
            i_pk: p.switch.max,
            v_off: p.v_switch,
            i_mag: p.i_mag,
            v_c: p.v_clamp,
            l,
            l_r,
            r_core,
            i_l: o.inductor.avg,
            i_l_pk: o.inductor.max,
            filter: self.fwd_emi.build.fitted(),
            input: caps.input.parts.clone(),
            output: out_parts,
            clamp_bank: caps.clamp.parts.clone(),
            fet: b.fet.clone(),
            rds_hot: b.fet.rds_on * b.rds_hot_factor,
            vgs: b.vgs,
            rg: b.rg,
            reset_vf: b.reset_diode.vf,
            reset_rd: b.reset_diode.rd,
            clamp_fet: b.clamp.fet.clone(),
            clamp_rds_hot: b.clamp.fet.rds_on * b.clamp.rds_hot_factor,
            clamp_vgs: b.clamp.vgs,
            clamp_dead: b.clamp.dead_on,
            rect: rect(&b.rectifier, p.v_rectifier),
            free: rect(&b.freewheel, p.v_freewheel),
            comp0: comp_at(&ctl, p.switch.max, p.t_on, p.duty),
            vs_clamp: self.fwd_ctl.vs_clamp && s.variant == Variant::ActiveClamp,
            vin_min: s.vin_min,
            f_cross,
            step: crate::report::LOAD_STEP,
            ctl,
        }
    }

    /// Key results for the tab: efficiency, losses, temperatures at the full-load corners; smallest phase margin
    /// and worst emission.
    pub(crate) fn fwd_key_results(&self, ui: &mut egui::Ui) {
        let s = self.fwd_fed();
        let (v, sw) = (s.variant, &self.fwd_sw.build);
        egui::Grid::new("fwd-rep-key").num_columns(7).striped(true).show(ui, |ui| {
            ui.strong("Vin, full load");
            ui.strong("Efficiency");
            ui.strong("Losses");
            ui.strong(device_name(Device::MainFet, v, sw));
            ui.strong(device_name(Device::Freewheel, v, sw));
            ui.strong("Transformer");
            ui.strong("Output inductor");
            ui.end_row();
            for vin in [s.vin_min, s.vin_max] {
                let b = self.fwd_budget_at(vin, 1.0);
                let tj = |d: Device| b.temp(d).map_or("–".into(), |t| format!("{:.0} °C", t.tj));
                ui.label(format!("{vin} V"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(tj(Device::MainFet));
                ui.monospace(tj(Device::Freewheel));
                ui.monospace(b.transformer.and_then(|x| x.t).map_or("–".into(), |t| format!("{t:.0} °C")));
                ui.monospace(b.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")));
                ui.end_row();
            }
        });
        let l = self.ni_l_eff();
        let out_parts = self.fwd_caps_models().output.parts;
        let r_s = self.fwd_r_s_design();
        let pm_min = [s.vin_min, s.vin_max]
            .iter()
            .flat_map(|&x| nctl::CHECK_LOADS.iter().map(move |&y| (x, y)))
            .filter_map(|(x, y)| fctl::analyse(&s, l, &self.fwd_ctl.build, &out_parts, r_s, &self.fwd_clamp(), x, y, nctl::CHECK_POINTS).2.pm)
            .fold(f64::MAX, f64::min);
        let (corners, _) = self.fwd_emi_inputs();
        let bank = self.fwd_caps_models().input.parts;
        let emi_worst = corners
            .iter()
            .filter_map(|(_, src)| ne::worst(&ne::spectrum(src, &bank, &self.fwd_emi.build), self.fwd_emi.build.standard, |x| x.total).map(|w| w.1))
            .fold(f64::MIN, f64::max);
        let pm = if pm_min < f64::MAX { format!("{pm_min:.0}°") } else { "–".into() };
        let colour = if pm_min < PM_MIN { egui::Color32::RED } else { ui.visuals().text_color() };
        ui.colored_label(colour, format!("Smallest phase margin {pm}, worst conducted emission {emi_worst:+.1} dB to the average limit."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fwd_switching_tab::tests::app;
    use opd_core::topology::Topology;

    /// Each forward stage, losses fed back, without a core library: the report is complete HTML with the plots and
    /// the appendix, every tab is in its status table; the BOM and CSV hold each stage's own
    /// parts (two main FETs and two reset diodes, a reset diode, or a clamp FET and its capacitor).
    #[test]
    fn report_for_each_forward() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let mut app = app(t);
            crate::fwd_losses_tab::tests::solved(&mut app, t);
            let html = app.report_html();
            assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"), "{t:?}");
            assert_eq!(html.matches("<svg").count(), 6, "{t:?}");
            assert!(html.contains("<h3>Fw8 ") && html.contains("design report") && html.contains("No open problems"), "{t:?}");
            let bom = app.bom();
            let has = |part: &str| bom.iter().any(|b| b.part.contains(part) || b.note.contains(part));
            for part in ["Forward transformer", "Output inductor", "R_FBT (divider top)", "input bank", "output bank", "freewheeling rectifier"] {
                assert!(has(part), "{t:?}: {part}");
            }
            // Current mode (the active clamp starts in voltage mode, G9) has the sense resistor.
            assert_eq!(has("Current-sense resistor"), app.fwd_ctl.build.mode == opd_core::ni_control::Mode::PeakCurrent, "{t:?}");
            match t {
                Topology::ForwardTwoSwitch => assert!(bom.iter().any(|b| b.note == "reset diodes" && b.qty == 2) && bom.iter().any(|b| b.qty == 2 && b.note.starts_with("main FETs")), "{bom:?}"),
                Topology::ForwardActiveClamp => assert!(has("clamp FET") && has("clamp capacitor"), "{bom:?}"),
                _ => assert!(has("reset winding N3"), "{bom:?}"),
            }
            assert_eq!(app.bom_csv().lines().count(), bom.len() + 1);
            assert_eq!(app.tab_problems().len(), 8);
            // LTspice export of the same design: connected drawings, no reference-app names.
            let e = app.fwd_ltspice_export();
            assert!(opd_core::ltspice_fwd::drawing_problems(&e).is_empty(), "{t:?}: {:?}", opd_core::ltspice_fwd::drawing_problems(&e));
            for asc in [opd_core::ltspice_fwd::open_loop(&e), opd_core::ltspice_fwd::closed_loop(&e), opd_core::ltspice_fwd::help_html(&e, "x", "a", "b")] {
                assert!(!asc.is_empty());
            }
        }
    }

    /// With the core library: the transformer and the output inductor are in the report and the BOM, every tab is done.
    /// OPD_REPORT_OUT=<dir>: keep the reports for a look.
    #[test]
    fn report_with_magnetics() {
        for t in [Topology::ForwardSingle, Topology::ForwardTwoSwitch, Topology::ForwardActiveClamp] {
            let Some(mut app) = crate::fwd_losses_tab::tests::with_magnetics(t) else { return };
            crate::fwd_losses_tab::tests::solved(&mut app, t);
            let html = app.report_html();
            assert!(html.contains("ETD29") && !html.contains("No transformer designed") && !html.contains("No output inductor chosen"), "{t:?}");
            assert!(html.contains("No open problems"), "{t:?}: {:?}", app.tab_problems());
            assert!(app.bom().iter().any(|b| b.part == "Forward transformer" && b.value.contains("ETD29")), "{t:?}");
            // The transformer's winding resistances and core loss reach the LTspice export.
            let e = app.fwd_ltspice_export();
            assert!(e.r_pri > 0.0 && e.r_sec > 0.0 && e.r_core_x.is_some() && e.r_core.is_some(), "{t:?}: {e:?}");
            assert_eq!(e.r_rst > 0.0, t == Topology::ForwardSingle, "{t:?}");
            assert!(opd_core::ltspice_fwd::drawing_problems(&e).is_empty(), "{t:?}");
            if let Ok(dir) = std::env::var("OPD_REPORT_OUT") {
                let d = std::path::Path::new(&dir);
                std::fs::write(d.join(format!("{t:?}.report.html")), &html).unwrap();
                std::fs::write(d.join(format!("{t:?}.open_loop.asc")), opd_core::ltspice_fwd::open_loop(&e)).unwrap();
                std::fs::write(d.join(format!("{t:?}.closed_loop.asc")), opd_core::ltspice_fwd::closed_loop(&e)).unwrap();
            }
        }
    }

    /// Render tab 9 for a forward stage headless (key results and BOM).
    #[test]
    fn tab_9_draws() {
        let mut app = app(Topology::ForwardActiveClamp);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| app.report_tab(ui));
            });
            out.textures_delta.clear();
        }
    }
}
