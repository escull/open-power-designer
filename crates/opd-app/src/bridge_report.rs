// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9 for the bridge family (slice 5): status and problems of every tab, key results, the bill of materials and the HTML report with
//! the bridge family's appendix (`appendix_bridge.rs`), and the values for the LTspice export (`opd_core::ltspice_bridge`).

use std::fmt::Write as _;

use eframe::egui;
use opd_core::bridge::{self as br, Secondary, Variant};
use opd_core::bridge_budget::{Device, Group};
use opd_core::bridge_capacitors as bc;
use opd_core::bridge_control as bctl;
use opd_core::bridge_switching as bsw;
use opd_core::control::{BodePoint, PM_MIN};
use opd_core::ni_control::{self as nctl, Mode};
use opd_core::ni_emi as ne;
use opd_core::rectifier::Kind;

use crate::bridge_losses_tab::device_name;
use crate::report::{esc, kv, series, svg_plot, table, today, BomLine, Refs, Series};
use crate::{eng, App, Status, Tab};

impl App {
    pub(crate) fn bridge_tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => {
                    let mut v = if self.requirements_ok() { Vec::new() } else { vec!["Requirements incomplete (input range, frequency or outputs)".to_string()] };
                    v.extend(self.requirement_warnings());
                    v
                }
                Tab::PowerStage => self.bridge_problems(),
                Tab::Magnetics => self.bridge_magnetics_problems(),
                Tab::Switching => self.bridge_switching_problems(),
                Tab::Capacitors => self.bridge_caps_problems(),
                Tab::Losses => self.bridge_losses_problems(),
                Tab::Control => self.bridge_control_problems(),
                Tab::Emi => self.bridge_emi_problems(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The LTspice export of the stage at the sliders' operating point (with the fed-back losses when on).
    pub(crate) fn bridge_ltspice_export(&self) -> opd_core::ltspice_bridge::Export {
        use opd_core::ltspice_bridge::{comp_at, Export, Rect};
        let s = self.bridge_fed();
        let l = self.ni_l_eff();
        let (vin, load) = (self.vin, self.load);
        let p = br::operate(&s, l, vin, load);
        let caps = self.bridge_caps_models();
        let b = &self.bridge_sw.build;
        let bud = self.bridge_budget_at(vin, load);
        let r = bsw::evaluate(&s, b, &p);
        // Transformer: the AC resistance of ONE half-winding (the result's is for all the halves wound as pairs); the core loss as a
        // resistor across the primary, V²_rms / P with V_p over two pulses of t_on per period.
        let (mut r_pri, mut r_sec, mut r_core_x) = (0.0, 0.0, None);
        if let Some(xb) = self.bridge_transformer() {
            let x = opd_core::bridge_transformer::evaluate(xb, &s, &p);
            let (hp, hs) = opd_core::bridge_transformer::halves(s.variant, s.secondary);
            r_pri = x.windings.first().map_or(0.0, |w| w.rac / hp as f64);
            r_sec = x.windings.get(1).map_or(0.0, |w| w.rac / hs as f64);
            let vp = s.variant.vp_share() * vin;
            let v2 = vp * vp * 2.0 * p.t_on * s.fsw;
            r_core_x = (x.p_core > 1e-9 && v2 > 0.0).then(|| v2 / x.p_core);
        }
        // Output inductor (each of the doubler's two) as the buck family's export: copper / I_rms², core loss across it from the
        // ripple voltages at the unit's frequency.
        let o = &p.out;
        let i2 = o.inductor.rms * o.inductor.rms;
        let f_unit = 1.0 / (o.t_on + o.t_off).max(1e-12);
        let (l_r, r_core) = match bud.choke {
            Some(c) => {
                let di = o.inductor.max - if o.ccm { o.inductor.min } else { 0.0 };
                let (a, bb) = (if o.t_on > 0.0 { l * di / o.t_on } else { 0.0 }, if o.t_off > 0.0 { l * di / o.t_off } else { 0.0 });
                let v2 = (a * a * o.t_on + bb * bb * o.t_off) * f_unit;
                (if i2 > 0.0 { c.copper / i2 } else { 0.0 }, (c.core > 1e-9 && v2 > 0.0).then(|| v2 / c.core))
            }
            None => (0.0, None),
        };
        let rect = {
            let q = &b.rectifier;
            Rect {
                kind: q.kind,
                diode_vf: q.diode.vf,
                diode_rd: q.diode.rd,
                fet: q.sync.fet.clone(),
                rds_hot: q.sync.fet.rds_on * q.sync.rds_hot_factor,
                vgs: q.sync.vgs,
                dead: q.sync.dead_on,
                v_off: p.v_rectifier,
            }
        };
        let ctl = self.bridge_ctl.build.clone();
        let out_parts = caps.output.parts.clone();
        let f_cross = bctl::analyse(&s, l, &ctl, &out_parts, self.bridge_r_s(vin, load), vin, load, nctl::CHECK_POINTS).2.fc;
        Export {
            variant: s.variant,
            secondary: s.secondary,
            fsw: s.fsw,
            vin,
            vout: s.vout,
            iout: s.iout,
            load,
            duty: p.duty,
            n: s.n,
            lm: s.lm,
            r_pri,
            r_sec,
            r_core_x,
            l_leak: if matches!(s.variant, Variant::PushPull | Variant::PhaseShifted) { s.l_leak } else { 0.0 },
            dead_time: s.dead_time,
            i_pk: p.switch.max,
            v_off: p.v_switch,
            i_mag: p.i_mag,
            l,
            l_r,
            r_core,
            i_l: o.inductor.avg,
            i_l_pk: o.inductor.max,
            filter: self.bridge_emi.build.fitted(),
            input: caps.input.parts.clone(),
            output: out_parts,
            mid: if bc::has_mid(&s) { caps.mid.parts.clone() } else { Vec::new() },
            fet: b.fet.clone(),
            rds_hot: b.fet.rds_on * b.rds_hot_factor,
            vgs: b.vgs,
            rg: b.rg,
            clamp: (r.v_clamp > 0.0).then(|| opd_core::ltspice_bridge::Clamp { v_c: r.v_clamp, p: r.p_clamp }),
            rect,
            comp0: comp_at(&ctl, p.switch.max, p.t_on, o.duty),
            f_cross,
            step: crate::report::LOAD_STEP,
            ctl,
        }
    }

    /// The transformer of tab 3 in words: (value, rating), when it is designed.
    fn bridge_transformer_line(&self) -> Option<(String, String)> {
        let b = self.bridge_transformer()?;
        let s = self.bridge_built();
        let (hp, hs) = opd_core::bridge_transformer::halves(s.variant, s.secondary);
        let w = |label: &str, wire: &opd_core::magnetics::Wire, halves: u32| {
            format!("{label} {}{} × {} × {:.2} mm", if halves > 1 { format!("{halves} × ") } else { String::new() }, wire.turns, wire.strands, wire.d * 1e3)
        };
        let sec = b.secondaries.first()?;
        Some((
            format!(
                "{} {}, {}, {}{}",
                b.core.name(),
                b.material.name,
                w("N1", &b.primary, hp),
                w("N2", sec, hs),
                if b.gap > 0.0 { format!(", gap {:.2} mm", b.gap * 1e3) } else { String::new() }
            ),
            format!("n = N1/N2 = {:.3}, Lm {}", s.n, eng(s.lm, "H")),
        ))
    }

    pub(crate) fn bridge_bom(&self) -> Vec<BomLine> {
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let s = self.bridge_fed();
        let l = self.ni_l_eff();
        let caps = self.bridge_caps_models();
        let e = &self.bridge_emi.build.fitted();
        let worst = |f: &dyn Fn(&br::Point) -> f64| [s.vin_min, s.vin_max].iter().map(|&x| f(&br::operate(&s, l, x, 1.0))).fold(0.0, f64::max);
        let b = &self.bridge_sw.build;
        let sw_worst = worst(&|p| bsw::evaluate(&s, b, p).v_stress);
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
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.bridge_caps_build().input.parts, i, p), format!("{:.0} V rated, ESR {}", caps.input.v_rated, eng(p.esr, "Ω")), p.count, "input bank");
        }
        // Mid bank.
        if bc::has_mid(&s) {
            let (n, note) = if s.variant == Variant::HalfBridge { (2, "split capacitors (two identical)") } else { (1, "blocking capacitor (in series with the primary)") };
            for (i, p) in caps.mid.parts.iter().enumerate() {
                add(refs.take("C", p.count * n), &p.name, crate::bom_cap_value(&self.bridge_caps_build().mid.parts, i, p), format!("{:.0} V rated, ESR {}", caps.mid.v_rated, eng(p.esr, "Ω")), p.count * n, note);
            }
        }
        // Transformer and output inductor(s).
        match self.bridge_transformer_line() {
            Some((value, rating)) => add(refs.next("T"), &format!("{} transformer", s.variant.name()), value, rating, 1, "tab 3"),
            None => add(refs.next("T"), &format!("{} transformer (not designed yet)", s.variant.name()), format!("n {:.3}, Lm {}", s.n, eng(s.lm, "H")), String::new(), 1, "tab 3"),
        }
        if s.variant == Variant::PhaseShifted {
            // Lk of tab 2 less the transformer's estimated leakage: wound as an inductor in series with the primary (all of Lk until tab 3 is designed).
            let leak = self.bridge_transformer().and_then(|b| opd_core::bridge_transformer::leakage(&opd_core::bridge_transformer::as_built(&s, b), b)).unwrap_or(0.0);
            let p = br::operate(&s, l, s.vin_min, 1.0);
            if s.l_leak > leak {
                add(refs.next("L"), "Resonant (series) inductor", eng(s.l_leak - leak, "H"), format!("{} peak, {} rms", eng(p.primary.max, "A"), eng(p.primary.rms, "A")), 1, "in series with the primary: Lk of tab 2 less the transformer's estimated leakage");
            }
        }
        let n_ind = if s.secondary == Secondary::CurrentDoubler { 2 } else { 1 };
        let ind_note = if n_ind == 2 { "tab 3 (two identical, current doubler)" } else { "tab 3" };
        match self.ni_inductor_line() {
            Some((part, value, rating)) => add(refs.take("L", n_ind), &format!("Output inductor: {part}"), value, rating, n_ind, ind_note),
            None => add(refs.take("L", n_ind), "Output inductor (not designed yet)", eng(self.bridge.l, "H"), String::new(), n_ind, ind_note),
        }
        // Switches, clamp, rectifiers.
        let k = bsw::switch_count(s.variant) as u32;
        add(refs.take("Q", k), &b.fet.name, format!("{}, {}", eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω")), format!("off-state {sw_worst:.1} V"), k, "main FETs");
        add(refs.take("R", k), "Gate resistor (total)", eng(b.rg, "Ω"), String::new(), k, "driver + external + FET internal");
        if s.variant == Variant::PushPull && b.clamp_on {
            // The clamp part has to take the worst corner: its voltage (2·Vin plus the margin) and its loss each at the
            // corner where they are largest (not only Vin min).
            let (mut v_clamp, mut p_clamp) = (0.0f64, 0.0f64);
            for vin in [s.vin_min, s.vin_max] {
                let r = bsw::evaluate(&s, b, &br::operate(&s, l, vin, 1.0));
                v_clamp = v_clamp.max(r.v_clamp);
                p_clamp = p_clamp.max(r.p_clamp);
            }
            if v_clamp > 0.0 {
                add(refs.take("X", k), "Leakage-spike clamp (RC / RCD)", format!("clamp {:.0} V", v_clamp), format!("≥ {}", eng(2.0 * p_clamp, "W")), k, "one across each switch; sized from the clamp voltage and the leakage energy at Vin max");
            }
        }
        let nr = s.secondary.diodes();
        let rr = &b.rectifier;
        let (name, value, rated) = match rr.kind {
            Kind::Sync => (rr.sync.fet.name.clone(), format!("{}, {}", eng(rr.sync.fet.vds_max, "V"), eng(rr.sync.fet.rds_on, "Ω")), rr.sync.fet.vds_max),
            Kind::Diode => (rr.diode.name.clone(), format!("V_F {}", eng(rr.diode.vf, "V")), rr.diode.v_rrm),
        };
        let prefix = if rr.kind == Kind::Sync { "Q" } else { "D" };
        add(refs.take(prefix, nr), &name, value, format!("rated {}, reverse {:.1} V", eng(rated, "V"), worst(&|p| p.v_rectifier)), nr, "rectifiers");
        for (i, p) in caps.output.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.bridge_caps_build().output.parts, i, p), format!("{:.0} V rated, ESR {}", caps.output.v_rated, eng(p.esr, "Ω")), p.count, "output bank");
        }
        // Control.
        let c = &self.bridge_ctl.build;
        add(refs.next("U"), &format!("PWM controller ({})", c.mode.name().to_lowercase()), "-".into(), format!("max duty ≥ {:.0} % per switch", worst(&|p| p.duty) * 100.0), 1, &format!("on the primary, two alternating outputs; reference {}, {}", eng(c.v_ref, "V"), c.amp.name().to_lowercase()));
        if c.mode == Mode::PeakCurrent && c.rs > 0.0 {
            let p_lo = br::operate(&s, l, s.vin_min, 1.0);
            add(refs.next("R"), "Current-sense resistor", eng(c.rs, "Ω"), format!("≥ {}", eng(2.0 * bctl::sense_loss(c.rs, &p_lo), "W")), 1, "in the bridge's common return");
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
        add(refs.next("U"), "Isolated feedback (optocoupler + shunt regulator, or a secondary-side controller)", "-".into(), String::new(), 1, "not designed (H7)");
        v
    }

    pub(crate) fn bridge_report_html(&self) -> String {
        let s = self.bridge_fed();
        let l = self.ni_l_eff();
        let caps = self.bridge_caps_models();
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
            assumption is in the appendix and, numbered, in the design notes (design/bridge_*.md in the repository).</p>");

        // Status.
        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.bridge_tab_problems() {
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
            ("Topology", format!("{}, {}", topo.name(), s.secondary.name().to_lowercase())),
            ("Input (DC)", format!("{} – {} V", s.vin_min, s.vin_max)),
            ("Output", format!("{} ({} at {})", o.name, eng(s.vout, "V"), eng(s.iout, "A"))),
            ("Switching frequency (one switch)", eng(s.fsw, "Hz")),
            ("Max duty per switch (turns-ratio target)", format!("{:.0} %", self.spec.dmax * 100.0)),
            ("Output inductor ripple target", format!("{:.0} %", s.ripple * 100.0)),
            ("Rectifier drop (tab 1)", eng(s.vf, "V")),
        ]));

        // 2 Power stage.
        h.push_str(&format!("<h2>2 Power stage{}</h2>", if s.extra.is_some() { " (losses fed back)" } else { "" }));
        let ps = s.variant == Variant::PhaseShifted;
        h.push_str(&kv(&[
            ("Turns ratio n = N1/N2 (as built)", format!("{:.3}", s.n)),
            ("Magnetising inductance Lm (as built)", eng(s.lm, "H")),
            ("Output inductance (tab 2 target / as the stage runs)", format!("{} / {}", eng(self.bridge.l, "H"), eng(l, "H"))),
            if ps { ("Dead time / series inductance Lk / effective Coss of one switch", format!("{} / {} / {}", eng(s.dead_time, "s"), eng(s.l_leak, "H"), eng(s.c_node, "F"))) } else { ("Dead time / leakage / switch-node capacitance", format!("{} / {} / {}", eng(s.dead_time, "s"), eng(s.l_leak, "H"), eng(s.c_node, "F"))) },
        ]));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.1] {
                let p = br::operate(&s, l, vin, load);
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    if p.ccm { "CCM".into() } else { "DCM".into() },
                    format!("{:.1} %", p.duty * 100.0),
                    p.ps.as_ref().map_or_else(|| eng(p.dead_margin, "s"), |x| format!("{} ({:.1} % loss)", eng(x.t_shift, "s"), x.delta_d * 100.0)),
                    eng(p.i_mag, "A"),
                    eng(p.switch.max, "A"),
                    format!("{:.1} V", p.v_switch),
                    eng(p.out.inductor.max, "A"),
                ]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "Output inductor", "Duty / switch", if ps { "Phase shift (duty loss)" } else { "Dead margin" }, "I_m", "Switch peak", "Switch off-state (unclamped)", "I_L peak"], &rows));
        if ps {
            let zs = opd_core::psfb::Spec::from_bridge(&s);
            let z = |v: f64| if v >= 1.0 { "none".to_string() } else if v <= 0.0 { "no load".to_string() } else { format!("{:.0} % load", v * 100.0) };
            let mut zr = Vec::new();
            for vin in [s.vin_min, s.vin_max] {
                let (lead, lag) = opd_core::psfb::min_zvs_load(&zs, l, vin);
                zr.push(vec![format!("{vin} V"), z(lead), z(lag)]);
            }
            h.push_str("<p>Zero-voltage switching: the lowest load at which each leg still turns on at zero voltage (leading leg: Lk plus the reflected output inductor; lagging leg: Lk and the magnetising current only).</p>");
            h.push_str(&table(&["Vin", "Leading leg ZVS down to", "Lagging leg ZVS down to"], &zr));
        }
        let tr = br::trace(&s, l, s.vin_min, 1.0);
        let us = |x: &Vec<f64>| -> Vec<[f64; 2]> { tr.t.iter().zip(x).map(|(t, y)| [t * 1e6, *y]).collect() };
        h.push_str(&svg_plot(&format!("Currents at Vin {} V, full load", s.vin_min), "t (µs)", "I (A)", false, None, &[
            series("Primary (signed)", "#ff7f0e", us(&tr.ip)),
            series("Output inductor(s)", "#1f77b4", us(&tr.il_total)),
            series("Rectifier diode", "#2ca02c", us(&tr.diode)),
        ]));
        let p = br::operate(&s, l, s.vin_min, 1.0);
        let t = 1.0 / s.fsw;
        let node = opd_core::bridge_emi::switch_node(&s, &p);
        let node: Vec<[f64; 2]> = (0..2).flat_map(|k| node.iter().map(move |q| [(q[0] + k as f64 * t) * 1e6, q[1]])).collect();
        h.push_str(&svg_plot(&format!("{} at Vin {} V, full load", if v == Variant::PushPull { "Push-pull switch drain" } else { "Bridge leg mid-point" }, s.vin_min), "t (µs)", "V (V)", false, None, &[series("Node", "#d62728", node)]));

        // 3 Transformer and output inductor.
        h.push_str("<h2>3 Transformer and output inductor</h2>");
        let bud = self.bridge_budget_at(s.vin_min, 1.0);
        match (self.bridge_transformer_line(), bud.transformer) {
            (Some((value, ratio)), Some(x)) => h.push_str(&kv(&[
                ("Transformer", value),
                ("Ratio and magnetising inductance", ratio),
                ("Leakage inductance (estimate, primary)", self.bridge_transformer().and_then(|b| opd_core::bridge_transformer::leakage(&opd_core::bridge_transformer::as_built(&s, b), b)).map_or("–".into(), |x| eng(x, "H"))),
                ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(x.core, "W"), eng(x.copper, "W"))),
                ("Temperature (its own model) / limit", format!("{} / {:.0} °C", x.t.map_or("runs away".into(), |t| format!("{t:.0} °C")), x.t_max)),
            ])),
            _ => h.push_str("<p class=\"bad\">No transformer designed on tab 3.</p>"),
        }
        match (self.ni_inductor_line(), bud.choke) {
            (Some((part, value, rating)), Some(c)) => h.push_str(&kv(&[
                ("Output inductor", format!("{part}{}", if s.secondary == Secondary::CurrentDoubler { " (two identical)" } else { "" })),
                ("Build / value", value),
                ("Ratings and stress", rating),
                ("Losses at Vin min, full load, each (core / copper)", format!("{} / {}", eng(c.core, "W"), eng(c.copper, "W"))),
                ("Temperature (its own model)", c.t.map_or("runs away / no rating".into(), |t| format!("{t:.0} °C"))),
            ])),
            _ => h.push_str("<p class=\"bad\">No output inductor chosen on tab 3.</p>"),
        }

        // 4 Switches and rectifiers.
        let b = &self.bridge_sw.build;
        let r = bsw::evaluate(&s, b, &p);
        h.push_str("<h2>4 Switches and rectifiers</h2>");
        let rect = {
            let x = &b.rectifier;
            match x.kind {
                Kind::Sync => format!("{} × synchronous FET {} ({}, {})", r.n_rect, x.sync.fet.name, eng(x.sync.fet.vds_max, "V"), eng(x.sync.fet.rds_on, "Ω")),
                Kind::Diode => format!("{} × diode {} (V_F {}, V_RRM {})", r.n_rect, x.diode.name, eng(x.diode.vf, "V"), eng(x.diode.v_rrm, "V")),
            }
        };
        let mut items = vec![
            ("Main FETs", format!("{} × {} ({}, {}, {})", r.switches, b.fet.name, eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω"), b.fet.package)),
            ("Gate drive", format!("{} V, {} total", b.vgs, eng(b.rg, "Ω"))),
        ];
        if v == Variant::PushPull {
            items.push(("Leakage clamp", if b.clamp_on { format!("margin {:.0} % above 2·Vin: {} at Vin min, loss {} each", b.clamp_margin * 100.0, if r.v_clamp > 0.0 { eng(r.v_clamp, "V") } else { "not acting".into() }, eng(r.p_clamp, "W")) } else { "none (the spike is on the switch)".into() }));
        }
        items.push(("Rectifiers", rect));
        items.push(("Each main FET at Vin min, full load", format!("{} (conduction {}, on {}, off {}, C_oss {}, recovery {})", eng(r.p_fet, "W"), eng(r.p_cond, "W"), eng(r.p_on, "W"), eng(r.p_off, "W"), eng(r.p_coss, "W"), eng(r.p_recovery, "W"))));
        items.push(("Each rectifier device at Vin min, full load", eng(r.rect.fitted.total(), "W")));
        h.push_str(&kv(&items));

        // 5 Capacitors.
        h.push_str("<h2>5 Capacitors</h2>");
        let rc = bc::evaluate(&s, l, &caps, &p);
        let mut rows = Vec::new();
        let mut banks = vec![("Input", &caps.input), ("Output", &caps.output)];
        if bc::has_mid(&s) {
            banks.push((if v == Variant::HalfBridge { "Split (each)" } else { "Blocking" }, &caps.mid));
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
            if bc::has_mid(&s) { format!(", mid-point ripple {} p-p", eng(rc.ripple_mid, "V")) } else { String::new() }
        );

        // 6 Losses.
        h.push_str("<h2>6 Losses and efficiency</h2>");
        let groups = [
            (Group::Transformer, "Transformer"),
            (Group::Inductor, "Output inductor(s)"),
            (Group::Switch, "Main FETs"),
            (Group::Clamp, "Leakage clamp"),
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
                let bb = self.bridge_budget_at(vin, load);
                let tj = |d: Device| bb.temp(d).map_or("–".into(), |t| format!("{:.0} °C", t.tj));
                rows.push(vec![
                    format!("{vin} V"),
                    format!("{:.0} %", load * 100.0),
                    eng(bb.p_out, "W"),
                    eng(bb.p_loss, "W"),
                    format!("{:.1} %", bb.efficiency * 100.0),
                    tj(Device::MainFet),
                    tj(Device::Rectifier),
                    bb.transformer.and_then(|x| x.t).map_or("–".into(), |t| format!("{t:.0} °C")),
                    bb.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")),
                ]);
            }
        }
        let heads = [
            "Vin".to_string(),
            "Load".into(),
            "P out".into(),
            "Losses".into(),
            "Efficiency".into(),
            device_name(Device::MainFet, &s, b),
            device_name(Device::Rectifier, &s, b),
            "Transformer".into(),
            "Output inductor".into(),
        ];
        h.push_str(&table(&heads.iter().map(String::as_str).collect::<Vec<_>>(), &rows));
        let eff = |vin: f64| (1..=20).map(|i| i as f64 / 20.0).map(|x| [x * 100.0, self.bridge_budget_at(vin, x).efficiency * 100.0]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Efficiency against load", "Load (%)", "η (%)", false, None, &[series(format!("Vin {} V", s.vin_min), "#1f77b4", eff(s.vin_min)), series(format!("Vin {} V", s.vin_max), "#d62728", eff(s.vin_max))]));

        // 7 Control.
        let c = &self.bridge_ctl.build;
        let out_parts = caps.output.parts.clone();
        let r_s = self.bridge_r_s_design();
        h.push_str("<h2>7 Control loop</h2>");
        let mut items = vec![
            ("Control", format!("{}, {} error amplifier, type {}", c.mode.name(), c.amp.name().to_lowercase(), if c.c_ff > 0.0 { "III" } else { "II" })),
            ("Divider", format!("R_FBT {} / R_FBB {}, reference {} (setpoint {})", eng(c.r_fbt, "Ω"), eng(c.r_fbb, "Ω"), eng(c.v_ref, "V"), eng(c.setpoint(), "V"))),
            ("Network", format!("R_C {}, C_C {}, C_HF {}{}", eng(c.r_comp, "Ω"), eng(c.c_comp, "F"), eng(c.c_hf, "F"), if c.c_ff > 0.0 { format!(", R_FF {}, C_FF {}", eng(c.r_ff, "Ω"), eng(c.c_ff, "F")) } else { String::new() })),
        ];
        match c.mode {
            Mode::PeakCurrent => items.push(("Current sense / slope", format!("{} × {:.2} in the bridge's common return, {:.3} V/µs at the sense input (magnetising ramp {:.3} V/µs at Vin min), limit {}", eng(c.rs, "Ω"), c.a_cs, c.se * 1e-6, c.rs * v.vp_share() * s.vin_min / s.lm * 1e-6, eng(c.v_cs_max, "V")))),
            Mode::Voltage => items.push(("PWM ramp", eng(c.v_ramp, "V"))),
        }
        items.push(("Controller limits", format!("max duty {:.0} % per switch, min on-time {}, min off-time {}", c.d_max * 100.0, eng(c.t_on_min, "s"), eng(c.t_off_min, "s"))));
        items.push(("Isolated feedback", "not modelled (H7): the loop is shown as if the amplifier sat on the output's ground".into()));
        h.push_str(&kv(&items));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in nctl::CHECK_LOADS {
                let (pl, _, mm) = bctl::analyse(&s, l, c, &out_parts, r_s, vin, load, nctl::CHECK_POINTS);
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
        let (_, pts, _) = bctl::analyse(&s, l, c, &out_parts, r_s, s.vin_min, 1.0, 300);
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
        let e = &self.bridge_emi.build;
        h.push_str("<h2>8 Conducted emissions and input filter</h2>");
        let (corners, r_in) = self.bridge_emi_inputs();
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
            ("Node to chassis (GUESS unless measured)", eng(e.c_par, "F")),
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
        let rows: Vec<Vec<String>> = self.bridge_bom().into_iter().map(|x| vec![x.reference, x.part, x.value, x.rating, x.qty.to_string(), x.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress at the worst full-load corner (capacitors and FETs with the tabs' derating, \
            resistors at twice their loss); a push-pull's switch voltage is the clamped one. Part names marked \"made-up\" are examples, \
            not real devices. Not in the BOM yet: input fuse, reverse-polarity protection, controller supply, the high-side drives of the \
            bridges, dead-time and flux-balance circuits beyond the controller, the isolated feedback's parts.</p>");
        h.push_str(&crate::appendix::html_bridge());
        h.push_str("</body></html>");
        h
    }

    /// Key results for the tab: efficiency, losses, temperatures at the full-load corners; smallest phase margin and worst emission.
    pub(crate) fn bridge_key_results(&self, ui: &mut egui::Ui) {
        let s = self.bridge_fed();
        let sw = &self.bridge_sw.build;
        egui::Grid::new("br-rep-key").num_columns(7).striped(true).show(ui, |ui| {
            ui.strong("Vin, full load");
            ui.strong("Efficiency");
            ui.strong("Losses");
            ui.strong(device_name(Device::MainFet, &s, sw));
            ui.strong(device_name(Device::Rectifier, &s, sw));
            ui.strong("Transformer");
            ui.strong("Output inductor");
            ui.end_row();
            for vin in [s.vin_min, s.vin_max] {
                let b = self.bridge_budget_at(vin, 1.0);
                let tj = |d: Device| b.temp(d).map_or("–".into(), |t| format!("{:.0} °C", t.tj));
                ui.label(format!("{vin} V"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(tj(Device::MainFet));
                ui.monospace(tj(Device::Rectifier));
                ui.monospace(b.transformer.and_then(|x| x.t).map_or("–".into(), |t| format!("{t:.0} °C")));
                ui.monospace(b.choke.and_then(|c| c.t).map_or("–".into(), |t| format!("{t:.0} °C")));
                ui.end_row();
            }
        });
        let l = self.ni_l_eff();
        let out_parts = self.bridge_caps_models().output.parts;
        let r_s = self.bridge_r_s_design();
        let pm_min = [s.vin_min, s.vin_max]
            .iter()
            .flat_map(|&x| nctl::CHECK_LOADS.iter().map(move |&y| (x, y)))
            .filter_map(|(x, y)| bctl::analyse(&s, l, &self.bridge_ctl.build, &out_parts, r_s, x, y, nctl::CHECK_POINTS).2.pm)
            .fold(f64::MAX, f64::min);
        let (corners, _) = self.bridge_emi_inputs();
        let bank = self.bridge_caps_models().input.parts;
        let emi_worst = corners
            .iter()
            .filter_map(|(_, src)| ne::worst(&ne::spectrum(src, &bank, &self.bridge_emi.build), self.bridge_emi.build.standard, |x| x.total).map(|w| w.1))
            .fold(f64::MIN, f64::max);
        let pm = if pm_min < f64::MAX { format!("{pm_min:.0}°") } else { "–".into() };
        let colour = if pm_min < PM_MIN { egui::Color32::RED } else { ui.visuals().text_color() };
        ui.colored_label(colour, format!("Smallest phase margin {pm}, worst conducted emission {emi_worst:+.1} dB to the average limit."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge_switching_tab::tests::app;
    use opd_core::topology::Topology;

    /// Each bridge with each secondary, losses fed back, without a core library: the report is complete HTML with the plots and the
    /// appendix, every tab is in its status table; the BOM and CSV hold each stage's own parts (two or four
    /// main FETs, the clamp, split or blocking capacitors, two or four rectifiers, one or two output inductors).
    #[test]
    fn report_for_each_bridge() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                let mut app = app(t, sec);
                if t == Topology::FullBridge {
                    app.bridge.c_block = Some(4.7e-6);
                }
                app.bridge_sw.build.rectifier.kind = Kind::Sync;
                crate::bridge_losses_tab::tests::solved(&mut app, t);
                let html = app.report_html();
                assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"), "{t:?}/{sec:?}");
                assert_eq!(html.matches("<svg").count(), 6, "{t:?}/{sec:?}");
                assert!(html.contains("<h3>Br8 ") && html.contains("design report"), "{t:?}/{sec:?}");
                let bom = app.bom();
                let has = |part: &str| bom.iter().any(|b| b.part.contains(part) || b.note.contains(part));
                for part in ["transformer", "Output inductor", "R_FBT (divider top)", "input bank", "output bank", "rectifiers", "main FETs"] {
                    assert!(has(part), "{t:?}/{sec:?}: {part}");
                }
                // The phase-shifted bridge: its ZVS table in the report and the resonant inductor (Lk less the transformer's leakage) in the BOM.
                if t == Topology::PhaseShiftedFullBridge {
                    assert!(html.contains("Leading leg ZVS down to") && html.contains("Phase shift (duty loss)"), "{sec:?}");
                    let leak = app.bridge_transformer().and_then(|b| opd_core::bridge_transformer::leakage(&opd_core::bridge_transformer::as_built(&app.bridge_spec_fed(), b), b)).unwrap_or(0.0);
                    assert_eq!(has("Resonant (series) inductor"), app.bridge.l_leak > leak, "{sec:?}");
                }
                let k = bsw::switch_count(t.bridge_variant().unwrap()) as u32;
                assert!(bom.iter().any(|b| b.note == "main FETs" && b.qty == k), "{t:?}");
                assert!(bom.iter().any(|b| b.note == "rectifiers" && b.qty == sec.diodes()), "{t:?}/{sec:?}");
                assert!(bom.iter().any(|b| b.part.starts_with("Output inductor") && b.qty == if sec == Secondary::CurrentDoubler { 2 } else { 1 }), "{t:?}/{sec:?}");
                assert_eq!(has("Leakage-spike clamp"), t == Topology::PushPull, "{t:?}");
                assert_eq!(has("split capacitors"), t == Topology::HalfBridge, "{t:?}");
                assert_eq!(has("blocking capacitor"), t == Topology::FullBridge, "{t:?}");
                assert_eq!(app.bom_csv().lines().count(), bom.len() + 1);
                assert_eq!(app.tab_problems().len(), 8);
                // The LTspice export: connected drawings, with the pairing's own parts.
                let e = app.bridge_ltspice_export();
                let p = opd_core::ltspice_bridge::drawing_problems(&e);
                assert!(p.is_empty(), "{t:?}/{sec:?}: {p:?}");
                assert_eq!((e.variant, e.secondary), (t.bridge_variant().unwrap(), sec));
                for text in [opd_core::ltspice_bridge::open_loop(&e), opd_core::ltspice_bridge::closed_loop(&e), opd_core::ltspice_bridge::help_html(&e, "x", "a", "b")] {
                    assert!(!text.is_empty());
                }
                assert_eq!(e.clamp.is_some(), t == Topology::PushPull && app.bridge_sw.build.clamp_on && e.clamp.is_some(), "{t:?}");
                assert_eq!(!e.mid.is_empty(), !matches!(t, Topology::PushPull | Topology::PhaseShiftedFullBridge), "{t:?}");
            }
        }
    }

    /// OPD_LTSPICE_OUT=<dir>: write all 36 LTspice files (3 primaries x 3 secondaries x diode / synchronous x open / closed loop) for a
    /// run in LTspice. Names: `<top>_<sec>_<kind>_<mode>.asc`.
    #[test]
    #[ignore]
    fn write_all_ltspice_files() {
        let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            for sec in Secondary::ALL {
                for kind in [Kind::Diode, Kind::Sync] {
                    let mut app = app(t, sec);
                    if t == Topology::FullBridge {
                        app.bridge.c_block = Some(4.7e-6);
                    }
                    app.bridge_sw.build.rectifier.kind = kind;
                    crate::bridge_losses_tab::tests::solved(&mut app, t);
                    // The app does this every frame; without it the controller keeps its start divider (5 V).
                    app.sync_bridge_control();
                    let e = app.bridge_ltspice_export();
                    let stem = format!("{t:?}_{sec:?}_{kind:?}").to_lowercase();
                    std::fs::write(std::path::Path::new(&dir).join(format!("{stem}_open.asc")), opd_core::ltspice_bridge::open_loop(&e)).unwrap();
                    std::fs::write(std::path::Path::new(&dir).join(format!("{stem}_closed.asc")), opd_core::ltspice_bridge::closed_loop(&e)).unwrap();
                }
            }
        }
    }

    /// OPD_PROJECT_OUT=<dir>: save a project per bridge for a look on screen (`opd-app --open <file>`).
    #[test]
    #[ignore]
    fn write_scratch_projects() {
        let Ok(dir) = std::env::var("OPD_PROJECT_OUT") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (t, sec) in [(Topology::PushPull, Secondary::CenterTap), (Topology::HalfBridge, Secondary::CurrentDoubler), (Topology::FullBridge, Secondary::FullBridgeRect)] {
            let mut app = app(t, sec);
            if t == Topology::FullBridge {
                app.bridge.c_block = Some(4.7e-6);
            }
            crate::bridge_losses_tab::tests::solved(&mut app, t);
            let path = std::path::Path::new(&dir).join(format!("{t:?}_{sec:?}.opd").to_lowercase());
            crate::project::save(&path, &app.to_project()).unwrap();
        }
    }

    /// Prints the model's numbers for the phase-shifted bridge test design (for comparing with an LTspice run): `cargo test psfb_model_numbers -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn psfb_model_numbers() {
        for sec in [Secondary::CenterTap, Secondary::CurrentDoubler] {
            let mut app = app(Topology::PhaseShiftedFullBridge, sec);
            app.bridge_sw.build.rectifier.kind = Kind::Sync;
            crate::bridge_losses_tab::tests::solved(&mut app, Topology::PhaseShiftedFullBridge);
            let s = app.bridge_spec_fed();
            let p = opd_core::bridge::operate(&s, app.bridge.l, 48.0, 1.0);
            let ps = p.ps.as_ref().unwrap();
            eprintln!(
                "{sec:?}: n {:.3} L {:.3e} Lk {:.3e} | t_c {:.3e} t_eff {:.3e} | L min/max {:.3}/{:.3} | rect rms {:.3} avg {:.3} | sec rms {:.3} | prim rms {:.3} pk {:.3} | zvs lead {} lag {}",
                s.n, app.bridge.l, s.l_leak, ps.t_c, ps.t_eff, p.out.inductor.min, p.out.inductor.max, p.rectifier.rms, p.rectifier.avg, p.secondary.rms, p.primary.rms, p.primary.max, ps.zvs_lead.ok, ps.zvs_lag.ok
            );
        }
    }

    /// The text each phase-shifted-bridge tab puts on screen (no pixels: the shapes' text), for a look when the screen cannot be captured:
    /// `OPD_SCREEN_PROJECT=<file.opd> OPD_SCREEN_OUT=<dir> cargo test psfb_screen_text -- --ignored`; one text file per tab.
    #[test]
    #[ignore]
    fn psfb_screen_text() {
        let (Ok(file), Ok(dir)) = (std::env::var("OPD_SCREEN_PROJECT"), std::env::var("OPD_SCREEN_OUT")) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(crate::data_dir());
        let p = crate::project::load(std::path::Path::new(&file)).unwrap();
        let notes = app.apply_project(p);
        eprintln!("notes: {notes:?}");
        app.vin = 0.5 * (app.spec.vin_min + app.spec.vin_max);
        type Draw = fn(&mut App, &mut egui::Ui);
        let tabs: [(&str, Draw); 8] = [
            ("2_stage", |a, ui| a.bridge_stage_tab(ui)),
            ("3_magnetics", |a, ui| a.bridge_magnetics_tab(ui)),
            ("4_switching", |a, ui| a.bridge_switching_tab(ui)),
            ("5_capacitors", |a, ui| a.bridge_caps_tab(ui)),
            ("6_losses", |a, ui| a.bridge_losses_tab(ui)),
            ("7_control", |a, ui| a.bridge_control_tab(ui)),
            ("8_emi", |a, ui| a.bridge_emi_tab(ui)),
            ("9_report", |a, ui| a.report_tab(ui)),
        ];
        for (name, draw) in tabs {
            let ctx = egui::Context::default();
            let mut texts: Vec<String> = Vec::new();
            for pass in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        app.sync_bridge();
                        app.sync_bridge_xf();
                        app.sync_ind();
                        app.sync_bridge_control();
                        egui::ScrollArea::both().show(ui, |ui| draw(&mut app, ui));
                    });
                });
                out.textures_delta.clear();
                if pass == 1 {
                    for s in &out.shapes {
                        if let egui::epaint::Shape::Text(t) = &s.shape {
                            texts.push(t.galley.text().to_string());
                        }
                    }
                }
            }
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.txt")), texts.join("\n")).unwrap();
        }
    }

    /// OPD_PROJECT_OUT=<dir>: a 1.2 kW phase-shifted bridge (380-420 V to 12 V / 100 A) for a look on screen.
    #[test]
    #[ignore]
    fn write_psfb_project() {
        let Ok(dir) = std::env::var("OPD_PROJECT_OUT") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let t = Topology::PhaseShiftedFullBridge;
        let mut app = app(t, Secondary::CenterTap);
        app.spec.vin_min = 380.0;
        app.spec.vin_max = 420.0;
        app.spec.outputs[0].iout = 100.0;
        app.spec.outputs[0].vf = 0.1;
        app.vin = 400.0;
        let st = opd_core::bridge::Spec::starter(opd_core::bridge::Variant::PhaseShifted, Secondary::CenterTap);
        (app.bridge.dead_time, app.bridge.l_leak, app.bridge.c_node) = (st.dead_time, st.l_leak, st.c_node);
        app.bridge.follow = true;
        for _ in 0..40 {
            app.sync_bridge();
        }
        crate::bridge_losses_tab::tests::solved(&mut app, t);
        app.sync_bridge_control();
        let path = std::path::Path::new(&dir).join("psfb.opd");
        crate::project::save(&path, &app.to_project()).unwrap();
    }

    /// With the core library: the transformer and the output inductor are in the report and the BOM.
    /// OPD_REPORT_OUT=<dir>: keep the reports for a look.
    #[test]
    fn report_with_magnetics() {
        for t in [Topology::PushPull, Topology::HalfBridge, Topology::FullBridge, Topology::PhaseShiftedFullBridge] {
            let Some(dir) = crate::data_dir() else { return };
            let mut app = App::new(Some(dir));
            let Ok(m) = &app.mag else { return };
            let Some(core) = m.lib.cores.iter().find(|c| c.size.starts_with("ETD49") && !m.lib.materials_for(c).is_empty()).cloned() else { return };
            let Some(material) = m.lib.materials_for(&core).iter().find(|x| x.fit_covers(100e3)).copied().cloned() else { return };
            let fresh = app_for(t);
            (app.topology, app.spec, app.vin, app.bridge) = (t, fresh.spec, fresh.vin, fresh.bridge);
            {
                let x = app.bridge_xf.as_mut().unwrap();
                x.family = core.family.clone();
                x.build.core = core;
                x.build.material = material;
            }
            app.bridge_sw.build.rectifier.kind = Kind::Sync;
            crate::bridge_losses_tab::tests::solved(&mut app, t);
            let html = app.report_html();
            assert!(html.contains("ETD49") && !html.contains("No transformer designed") && !html.contains("No output inductor chosen"), "{t:?}");
            assert!(app.bom().iter().any(|b| b.part.ends_with("transformer") && b.value.contains("ETD49")), "{t:?}");
            // The designed transformer's winding resistances and core loss are in the LTspice export.
            let e = app.bridge_ltspice_export();
            assert!(e.r_pri > 0.0 && e.r_sec > 0.0 && e.r_core_x.is_some(), "{t:?}: {:?} {:?} {:?}", e.r_pri, e.r_sec, e.r_core_x);
            assert!(opd_core::ltspice_bridge::drawing_problems(&e).is_empty(), "{t:?}");
            if let Ok(dir) = std::env::var("OPD_REPORT_OUT") {
                std::fs::write(std::path::Path::new(&dir).join(format!("{t:?}.report.html")), &html).unwrap();
            }
        }
    }

    fn app_for(t: Topology) -> App {
        let mut a = app(t, Secondary::CenterTap);
        if t == Topology::FullBridge {
            a.bridge.c_block = Some(4.7e-6);
        }
        a
    }

    /// Render tab 9 for a bridge headless (key results and BOM).
    #[test]
    fn tab_9_draws() {
        let mut app = app(Topology::PushPull, Secondary::CurrentDoubler);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| app.report_tab(ui));
            });
            out.textures_delta.clear();
        }
    }
}
