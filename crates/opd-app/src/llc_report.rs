// SPDX-License-Identifier: GPL-3.0-or-later
//! Tab 9 for the LLC family (slice 9): status and problems of every tab, key results, the bill of materials and the HTML report with the LLC appendix (`appendix_llc.rs`), and the values for the LTspice export
//! (`opd_core::ltspice_llc`).

use std::fmt::Write as _;

use eframe::egui;
use opd_core::bridge_budget::{Device, Group};
use opd_core::control::{BodePoint, PM_MIN};
use opd_core::llc::{self, Secondary};
use opd_core::llc_capacitors as lc;
use opd_core::llc_control as lctl;
use opd_core::llc_switching as lsw;
use opd_core::llc_transformer as lx;
use opd_core::ni_emi as ne;
use opd_core::rectifier::Kind;

use crate::report::{esc, kv, series, svg_plot, table, today, BomLine, Refs, Series};
use crate::{eng, App, Status, Tab};

impl App {
    pub(crate) fn llc_tab_problems(&self) -> Vec<(Tab, Status, Vec<String>)> {
        let mut out = Vec::new();
        for tab in Tab::ALL {
            let texts: Vec<String> = match tab {
                Tab::Requirements => {
                    let mut v = if self.requirements_ok() { Vec::new() } else { vec!["Requirements incomplete (input range, frequency or outputs)".to_string()] };
                    v.extend(self.requirement_warnings());
                    v
                }
                Tab::PowerStage => self.llc_problems(),
                Tab::Magnetics => self.llc_magnetics_problems(),
                Tab::Switching => self.llc_switching_problems(),
                Tab::Capacitors => self.llc_caps_problems(),
                Tab::Losses => self.llc_losses_problems(),
                Tab::Control => self.llc_control_problems(),
                Tab::Emi => self.llc_emi_problems(),
                Tab::Report => continue,
            };
            out.push((tab, self.status(tab), texts));
        }
        out
    }

    /// The LTspice export of the stage at the sliders' operating point (with the fed-back losses when on).
    pub(crate) fn llc_ltspice_export(&self) -> opd_core::ltspice_llc::Export {
        let s = self.llc_fed();
        let (vin, load) = (self.vin, self.load);
        let p = llc::operate(&s, vin, load);
        let caps = self.llc_caps_models();
        let b = &self.llc_sw.build;
        let (mut r_pri, mut r_sec, mut r_lr, mut p_core) = (0.0, 0.0, 0.0, 0.0);
        if let Some(x) = self.llc_transformer() {
            let r = lx::evaluate(&x.build, &s, &p);
            r_pri = r.windings.first().map_or(0.0, |w| w.rac);
            // The result's secondary is both halves of a centre tap, wound as a pair.
            let halves = if s.secondary == Secondary::CenterTap { 2.0 } else { 1.0 };
            r_sec = r.windings.get(1).map_or(0.0, |w| w.rac / halves);
            p_core += r.p_core;
            if x.res_on && x.res.primary.turns > 0 {
                let q = lx::res_evaluate(&x.res, &p);
                r_lr = q.winding.rac;
                p_core += q.p_core;
            }
        }
        // The core losses as one resistor across the primary: the clamp's square wave while the rectifier conducts sets its RMS voltage.
        let r_core_x = (p_core > 1e-9).then(|| p.vcl * p.vcl / p_core);
        let q = &b.rectifier;
        let (rect_vf, rect_r) = match q.kind {
            Kind::Diode => (q.diode.vf, q.diode.rd),
            Kind::Sync => (0.0, q.sync.fet.rds_on * q.sync.rds_hot_factor),
        };
        let out_parts = caps.output.parts.clone();
        let r_s = self.llc_r_s(vin, load);
        let f_cross = lctl::analyse(&self.llc_built(), &self.llc_ctl.build, &out_parts, r_s, vin, load, lctl::CHECK_POINTS).2.fc;
        opd_core::ltspice_llc::Export {
            variant: s.variant,
            secondary: s.secondary,
            fs: p.fs,
            f_min: 0.5 * s.f_crit().min(p.fs),
            f_max: s.f_max.max(1.05 * p.fs),
            vin,
            vout: s.vout,
            iout: s.iout,
            load,
            n: s.n,
            lr: s.lr,
            lm: s.lm,
            r_lr,
            r_pri,
            r_sec,
            r_core_x,
            i_pk: p.ir.max.abs().max(p.ir.min.abs()),
            v_off: vin,
            dead_time: s.dead_time,
            c_eq: s.c_eq,
            filter: self.llc_emi.build.fitted(),
            input: caps.input.parts.clone(),
            output: out_parts,
            cr: caps.cr.parts.clone(),
            fet: b.fet.clone(),
            rds_hot: b.fet.rds_on * b.rds_hot_factor,
            vgs: b.vgs,
            rg: b.rg,
            rect_kind: q.kind,
            rect_vf,
            rect_r,
            ctl: self.llc_ctl.build.comp.clone(),
            k_vco: self.llc_ctl.build.k_vco,
            f_cross,
            step: crate::report::LOAD_STEP,
        }
    }

    /// The transformer of tab 3 in words: (value, rating), when it is designed.
    fn llc_transformer_line(&self) -> Option<(String, String)> {
        let x = self.llc_transformer()?;
        let b = &x.build;
        let s = self.llc_built();
        let sec = b.secondaries.first()?;
        let w = |label: &str, wire: &opd_core::magnetics::Wire, halves: u32| format!("{label} {}{} × {} × {:.2} mm", if halves > 1 { format!("{halves} × ") } else { String::new() }, wire.turns, wire.strands, wire.d * 1e3);
        let hs = if s.secondary == Secondary::CenterTap { 2 } else { 1 };
        Some((
            format!("{} {}, {}, {}, gap {:.2} mm", b.core.name(), b.material.name, w("N1", &b.primary, 1), w("N2", sec, hs), b.gap * 1e3),
            format!("n = N1/N2 = {:.3}, Lm {}", s.n, eng(s.lm, "H")),
        ))
    }

    /// The separate resonant inductor in words, when one is fitted.
    fn llc_inductor_line(&self) -> Option<(String, String)> {
        let x = self.llc_transformer().filter(|x| x.res_on && x.res.primary.turns > 0)?;
        let b = &x.res;
        let w = &b.primary;
        Some((format!("{} {}, {} × {} × {:.2} mm, gap {:.2} mm", b.core.name(), b.material.name, w.turns, w.strands, w.d * 1e3, b.gap * 1e3), eng(lx::res_inductance(b), "H")))
    }

    pub(crate) fn llc_bom(&self) -> Vec<BomLine> {
        let mut refs = Refs::default();
        let mut v = Vec::new();
        let mut add = |reference: String, part: &str, value: String, rating: String, qty: u32, note: &str| {
            v.push(BomLine { reference, part: part.into(), value, rating, qty, note: note.into() });
        };
        let s = self.llc_fed();
        let caps = self.llc_caps_models();
        let e = &self.llc_emi.build.fitted();
        let b = &self.llc_sw.build;
        let hi = llc::operate(&s, s.vin_min, 1.0);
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
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.llc_caps_build().input.parts, i, p), format!("{:.0} V rated, ESR {}", caps.input.v_rated, eng(p.esr, "Ω")), p.count, "input bank");
        }
        for (i, p) in caps.cr.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.llc_caps_build().cr.parts, i, p), format!("{:.0} V rated, peak {:.0} V, {} rms", caps.cr.v_rated, lc::cr_peak(&s), eng(hi.ir.rms, "A")), p.count, "resonant capacitor Cr: check its AC rating at the operating frequency");
        }
        match self.llc_transformer_line() {
            Some((value, rating)) => add(refs.next("T"), &format!("{} transformer", s.variant.name()), value, rating, 1, "tab 3"),
            None => add(refs.next("T"), &format!("{} transformer (not designed yet)", s.variant.name()), format!("n {:.3}, Lm {}", s.n, eng(s.lm, "H")), String::new(), 1, "tab 3"),
        }
        match self.llc_inductor_line() {
            Some((value, l)) => add(refs.next("L"), "Resonant inductor", value, format!("{l}, {} peak, {} rms", eng(hi.ir.max, "A"), eng(hi.ir.rms, "A")), 1, "tab 3: Lr less the transformer's leakage"),
            None if self.llc_transformer().is_none() => add(refs.next("L"), "Resonant inductor (not designed yet)", eng(s.lr, "H"), format!("{} peak, {} rms", eng(hi.ir.max, "A"), eng(hi.ir.rms, "A")), 1, "tab 3: Lr less the transformer's leakage"),
            None => {}
        }
        let k = lsw::switch_count(s.variant) as u32;
        add(refs.take("Q", k), &b.fet.name, format!("{}, {}", eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω")), format!("off-state {:.0} V", s.vin_max + b.fet.vsd), k, "main FETs");
        add(refs.take("R", k), "Gate resistor (total)", eng(b.rg, "Ω"), String::new(), k, "driver + external + FET internal");
        let nr = lsw::rectifier_count(s.secondary) as u32;
        let rr = &b.rectifier;
        let (name, value, rated) = match rr.kind {
            Kind::Sync => (rr.sync.fet.name.clone(), format!("{}, {}", eng(rr.sync.fet.vds_max, "V"), eng(rr.sync.fet.rds_on, "Ω")), rr.sync.fet.vds_max),
            Kind::Diode => (rr.diode.name.clone(), format!("V_F {}", eng(rr.diode.vf, "V")), rr.diode.v_rrm),
        };
        let prefix = if rr.kind == Kind::Sync { "Q" } else { "D" };
        add(refs.take(prefix, nr), &name, value, format!("rated {}, reverse {:.1} V", eng(rated, "V"), s.rectifier_voltage()), nr, "rectifiers");
        for (i, p) in caps.output.parts.iter().enumerate() {
            add(refs.take("C", p.count), &p.name, crate::bom_cap_value(&self.llc_caps_build().output.parts, i, p), format!("{:.0} V rated, ESR {}", caps.output.v_rated, eng(p.esr, "Ω")), p.count, "output bank");
        }
        let c = &self.llc_ctl.build.comp;
        add(refs.next("U"), "Resonant controller (frequency control)", "-".into(), format!("up to {}, {} per volt", eng(s.f_max, "Hz"), eng(self.llc_ctl.build.k_vco, "Hz")), 1, &format!("on the primary, 50 % complementary outputs with dead time {}; reference {}", eng(s.dead_time, "s"), eng(c.v_ref, "V")));
        add(refs.next("R"), "R_FBT (divider top)", eng(c.r_fbt, "Ω"), "1 %".into(), 1, "from the output");
        add(refs.next("R"), "R_FBB (divider bottom)", eng(c.r_fbb, "Ω"), "1 %".into(), 1, "");
        add(refs.next("R"), "R_C (compensation)", eng(c.r_comp, "Ω"), String::new(), 1, "");
        add(refs.next("C"), "C_C (compensation)", eng(c.c_comp, "F"), String::new(), 1, "");
        add(refs.next("C"), "C_HF (compensation)", eng(c.c_hf, "F"), String::new(), 1, "");
        add(refs.next("U"), "Isolated feedback (optocoupler + shunt regulator)", "-".into(), String::new(), 1, "not designed");
        v
    }

    pub(crate) fn llc_report_html(&self) -> String {
        let s = self.llc_fed();
        let caps = self.llc_caps_models();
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
        h.push_str("<p class=\"note\">Values marked GUESS in the tabs are starting values to replace with datasheet data. Every model, equation and assumption is in the appendix and, numbered, in the design notes (design/llc_*.md in the repository).</p>");

        h.push_str("<h2>Status</h2>");
        let mut rows = Vec::new();
        let mut list = String::new();
        for (tab, st, texts) in self.llc_tab_problems() {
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

        h.push_str("<h2>1 Requirements</h2>");
        let o = &self.spec.outputs[self.spec.main];
        h.push_str(&kv(&[
            ("Topology", format!("{}, {}", topo.name(), s.secondary.name().to_lowercase())),
            ("Input (DC)", format!("{} – {} V", s.vin_min, s.vin_max)),
            ("Output", format!("{} ({} at {})", o.name, eng(s.vout, "V"), eng(s.iout, "A"))),
            ("Resonant frequency (target)", eng(self.spec.fsw, "Hz")),
            ("Rectifier drop (tab 1)", eng(s.vf, "V")),
        ]));

        h.push_str(&format!("<h2>2 Power stage{}</h2>", if s.extra.is_some() { " (losses fed back)" } else { "" }));
        h.push_str(&kv(&[
            ("Turns ratio n = N1/N2 (as built)", format!("{:.3}", s.n)),
            ("Lr / Cr / Lm (as built)", format!("{} / {} / {}", eng(s.lr, "H"), eng(s.cr, "F"), eng(s.lm, "H"))),
            ("Resonance / second resonance / Lm/Lr", format!("{} / {} / {:.2}", eng(s.fr(), "Hz"), eng(s.f_crit(), "Hz"), s.ln())),
            ("Q at full load", format!("{:.3}", s.q_at(s.iout))),
            ("Frequency limit / dead time / effective Coss of one switch", format!("{} / {} / {}", eng(s.f_max, "Hz"), eng(s.dead_time, "s"), eng(s.c_eq, "F"))),
        ]));
        let mut rows = Vec::new();
        for c in self.llc_corners() {
            let p = &c.p;
            rows.push(vec![c.label.clone(), eng(p.fs, "Hz"), format!("{:.3}", p.fn_), format!("{:.3}", p.gain), format!("{:.0} %", p.cond * 100.0), eng(p.ir.rms, "A"), eng(p.ir.max.max(-p.ir.min), "A"), eng(p.i_off, "A"), if p.zvs.ok { "yes".into() } else { "no".into() }, eng(p.vcr_pk, "V")]);
        }
        h.push_str(&table(&["Corner", "f", "f / fr", "Gain", "Conduction", "I_r rms", "I_r peak", "Switching current", "ZVS", "Cr peak"], &rows));
        let p = llc::operate(&s, s.vin_min, 1.0);
        let tr = llc::trace(&s, &p, 200);
        let us = |x: &Vec<f64>| -> Vec<[f64; 2]> { tr.t.iter().zip(x).map(|(t, y)| [t * 1e6, *y]).collect() };
        h.push_str(&svg_plot(&format!("Tank currents at Vin {} V, full load", s.vin_min), "t (µs)", "I (A)", false, None, &[
            series("Resonant current", "#ff7f0e", us(&tr.ir)),
            series("Magnetising current", "#1f77b4", us(&tr.im)),
            series("Rectified output current", "#2ca02c", us(&tr.io)),
        ]));
        h.push_str(&svg_plot(&format!("Voltage on Cr at Vin {} V, full load", s.vin_min), "t (µs)", "V (V)", false, None, &[series("Cr", "#d62728", us(&tr.vcr))]));

        h.push_str("<h2>3 Transformer and resonant inductor</h2>");
        let bud = self.llc_budget_at(s.vin_min, 1.0);
        match (self.llc_transformer_line(), bud.transformer) {
            (Some((value, ratio)), Some(x)) => {
                let leak = self.llc_transformer().map_or(0.0, |t| lx::leakage_used(&s, &t.build, t.leak_measured));
                h.push_str(&kv(&[
                    ("Transformer", value),
                    ("Ratio and magnetising inductance", ratio),
                    ("Leakage (part of Lr)", eng(leak, "H")),
                    ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(x.core, "W"), eng(x.copper, "W"))),
                    ("Temperature (its own model) / limit", format!("{} / {:.0} °C", x.t.map_or("runs away".into(), |t| format!("{t:.0} °C")), x.t_max)),
                ]));
            }
            _ => h.push_str("<p class=\"bad\">No transformer designed on tab 3.</p>"),
        }
        match (self.llc_inductor_line(), bud.inductor) {
            (Some((value, l)), Some(x)) => h.push_str(&kv(&[
                ("Resonant inductor", value),
                ("Inductance", l),
                ("Losses at Vin min, full load (core / copper)", format!("{} / {}", eng(x.core, "W"), eng(x.copper, "W"))),
                ("Temperature (its own model) / limit", format!("{} / {:.0} °C", x.t.map_or("runs away".into(), |t| format!("{t:.0} °C")), x.t_max)),
            ])),
            _ => h.push_str("<p>No separate resonant inductor: the transformer's leakage is Lr.</p>"),
        }

        let b = &self.llc_sw.build;
        let r = lsw::evaluate(&s, b, &bud.point);
        h.push_str("<h2>4 Switches and rectifiers</h2>");
        let rect = match b.rectifier.kind {
            Kind::Sync => format!("{} × synchronous FET {} ({}, {})", r.n_rect, b.rectifier.sync.fet.name, eng(b.rectifier.sync.fet.vds_max, "V"), eng(b.rectifier.sync.fet.rds_on, "Ω")),
            Kind::Diode => format!("{} × diode {} (V_F {}, V_RRM {})", r.n_rect, b.rectifier.diode.name, eng(b.rectifier.diode.vf, "V"), eng(b.rectifier.diode.v_rrm, "V")),
        };
        h.push_str(&kv(&[
            ("Main FETs", format!("{} × {} ({}, {}, {})", r.switches, b.fet.name, eng(b.fet.vds_max, "V"), eng(b.fet.rds_on, "Ω"), b.fet.package)),
            ("Gate drive", format!("{} V, {} total", b.vgs, eng(b.rg, "Ω"))),
            ("Rectifiers", rect),
            ("Each main FET at Vin min, full load", format!("{} (conduction {}, off {}, on {}, C_oss {}, body diode {})", eng(r.p_fet, "W"), eng(r.p_cond, "W"), eng(r.p_off, "W"), eng(r.p_on, "W"), eng(r.p_coss, "W"), eng(r.p_body, "W"))),
            ("Each rectifier device at Vin min, full load", eng(r.rect.fitted.total(), "W")),
        ]));

        h.push_str("<h2>5 Capacitors</h2>");
        let rc = lc::evaluate(&s, &caps, &bud.point);
        let mut rows = Vec::new();
        for (bank, bk) in [("Input", &caps.input), ("Output", &caps.output), ("Resonant", &caps.cr)] {
            for q in &bk.parts {
                rows.push(vec![bank.to_string(), q.name.clone(), q.count.to_string(), eng(q.c, "F"), eng(q.esr, "Ω"), eng(q.esl, "H"), format!("{:.0} V", bk.v_rated)]);
            }
        }
        h.push_str(&table(&["Bank", "Part", "×", "C", "ESR", "ESL", "Rated"], &rows));
        let _ = write!(h, "<p>At Vin {} V, full load: input ripple {} p-p ({} RMS), output ripple {} p-p ({} RMS), Cr {} RMS with {} AC RMS and {} peak.</p>", s.vin_min, eng(rc.ripple_in, "V"), eng(rc.i_in, "A"), eng(rc.ripple_out, "V"), eng(rc.i_out, "A"), eng(rc.i_cr, "A"), eng(rc.v_cr_ac, "V"), eng(rc.v_cr_pk, "V"));

        h.push_str("<h2>6 Losses and efficiency</h2>");
        let groups = [(Group::Transformer, "Transformer"), (Group::Inductor, "Resonant inductor"), (Group::Switch, "Main FETs"), (Group::Rectifier, "Rectifiers"), (Group::Capacitors, "Capacitors"), (Group::Driver, "Gate drive")];
        let rows: Vec<Vec<String>> = groups.iter().map(|(g, n)| vec![n.to_string(), eng(bud.group(*g), "W"), format!("{:.1} %", 100.0 * bud.group(*g) / bud.p_loss.max(1e-12))]).collect();
        h.push_str(&table(&[&format!("At Vin {} V, full load", s.vin_min), "Loss", "Share"], &rows));
        let mut rows = Vec::new();
        for vin in [s.vin_min, s.vin_max] {
            for load in [1.0, 0.5, self.llc.min_load] {
                let bb = self.llc_budget_at(vin, load);
                let tj = |d: Device| bb.temp(d).map_or("–".into(), |t| format!("{:.0} °C", t.tj));
                let part = |x: Option<opd_core::bridge_budget::XfmrLoss>| x.and_then(|x| x.t).map_or("–".to_string(), |t| format!("{t:.0} °C"));
                rows.push(vec![format!("{vin} V"), format!("{:.0} %", load * 100.0), eng(bb.point.fs, "Hz"), eng(bb.p_out, "W"), eng(bb.p_loss, "W"), format!("{:.1} %", bb.efficiency * 100.0), tj(Device::MainFet), tj(Device::Rectifier), part(bb.transformer), part(bb.inductor)]);
            }
        }
        h.push_str(&table(&["Vin", "Load", "f", "P out", "Losses", "Efficiency", "Main FET", "Rectifier", "Transformer", "Resonant inductor"], &rows));
        let eff = |vin: f64| (2..=20).map(|i| i as f64 / 20.0).map(|x| [x * 100.0, self.llc_budget_at(vin, x).efficiency * 100.0]).collect::<Vec<_>>();
        h.push_str(&svg_plot("Efficiency against load", "Load (%)", "η (%)", false, None, &[series(format!("Vin {} V", s.vin_min), "#1f77b4", eff(s.vin_min)), series(format!("Vin {} V", s.vin_max), "#d62728", eff(s.vin_max))]));

        let c = &self.llc_ctl.build;
        let built = self.llc_built();
        let out_parts = caps.output.parts.clone();
        h.push_str("<h2>7 Control loop</h2>");
        h.push_str(&kv(&[
            ("Control", format!("frequency control, {} error amplifier, type II", c.comp.amp.name().to_lowercase())),
            ("Oscillator", format!("{} per volt at COMP (GUESS unless your controller's)", eng(c.k_vco, "Hz"))),
            ("Divider", format!("R_FBT {} / R_FBB {}, reference {} (setpoint {})", eng(c.comp.r_fbt, "Ω"), eng(c.comp.r_fbb, "Ω"), eng(c.comp.v_ref, "V"), eng(c.comp.setpoint(), "V"))),
            ("Network", format!("R_C {}, C_C {}, C_HF {}", eng(c.comp.r_comp, "Ω"), eng(c.comp.c_comp, "F"), eng(c.comp.c_hf, "F"))),
            ("Isolated feedback", "not modelled: the loop is shown as if the amplifier sat on the output's ground".into()),
        ]));
        let mut rows = Vec::new();
        let mut first = None;
        for load in [1.0, self.llc.min_load] {
            for vin in [s.vin_min, s.vin_max] {
                let r_s = self.llc_r_s(vin, load);
                let (pl, pts, mm) = lctl::analyse(&built, c, &out_parts, r_s, vin, load, 300);
                rows.push(vec![format!("{vin} V"), format!("{:.0} %", load * 100.0), eng(pl.point.fs, "Hz"), eng(pl.r_s, "Ω"), eng(pl.r_out(), "Ω"), eng(lctl::f_90(&pl), "Hz"), mm.fc.map_or("none".into(), |f| eng(f, "Hz")), mm.pm.map_or("–".into(), |x| format!("{x:.0}°")), mm.gm.map_or("–".into(), |x| format!("{x:.1} dB"))]);
                first.get_or_insert(pts);
            }
        }
        h.push_str(&table(&["Vin", "Load", "f", "Series R", "Output R", "Double pole", "Crossover", "Phase margin", "Gain margin"], &rows));
        if let Some(pts) = first {
            let line = |sel: fn(&BodePoint) -> f64| pts.iter().map(|q| [q.f, sel(q)]).collect::<Vec<_>>();
            h.push_str(&svg_plot(&format!("Loop gain at Vin {} V, full load", s.vin_min), "f", "Gain (dB)", true, None, &[series("Loop", "#222222", line(|q| q.loop_db)), series("Power stage", "#ff7f0e", line(|q| q.plant_db)), series("Compensator", "#2ca02c", line(|q| q.comp_db))]));
            h.push_str(&svg_plot(&format!("Loop phase at Vin {} V, full load", s.vin_min), "f", "Phase (°)", true, None, &[
                series("Loop", "#222222", line(|q| q.loop_deg)),
                Series { name: "−180°".into(), colour: "#d62728", pts: vec![[pts[0].f, -180.0], [pts[pts.len() - 1].f, -180.0]], dashed: true },
            ]));
        }

        let e = &self.llc_emi.build;
        h.push_str("<h2>8 Conducted emissions and input filter</h2>");
        let (corners, r_in) = self.llc_emi_inputs();
        let (ratio, fz) = ne::interaction(&caps.input.parts, e, r_in);
        h.push_str(&kv(&[
            ("Standard", format!("{}, margin aimed for {:.0} dB (LISN 50 Ω ∥ {}), applied at the DC input", e.standard.name(), e.margin, eng(e.standard.lisn_l(), "H"))),
            ("Filter", if e.filter { format!("line-side {}, L_DM {}, CM choke {}, Y {} (each)", eng(e.c_line, "F"), eng(e.l_dm, "H"), eng(e.l_cm, "H"), eng(e.cy, "F")) } else { "none (the input bank alone)".into() }),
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

        h.push_str("<h2>Bill of materials</h2>");
        let rows: Vec<Vec<String>> = self.llc_bom().into_iter().map(|x| vec![x.reference, x.part, x.value, x.rating, x.qty.to_string(), x.note]).collect();
        h.push_str(&table(&["Ref", "Part", "Value", "Rating", "Qty", "Note"], &rows));
        h.push_str("<p class=\"note\">Ratings are the design's stress at the worst full-load corner. Part names marked \"made-up\" are examples, not real devices. Not in the BOM yet: input fuse, controller supply, the high-side drives, the isolated feedback's parts.</p>");
        h.push_str(&crate::appendix::html_llc());
        h.push_str("</body></html>");
        h
    }

    /// Key results for the tab: efficiency, losses, temperatures at the full-load corners; smallest phase margin and worst emission.
    pub(crate) fn llc_key_results(&self, ui: &mut egui::Ui) {
        let s = self.llc_fed();
        egui::Grid::new("llc-rep-key").num_columns(8).striped(true).show(ui, |ui| {
            for h in ["Vin, full load", "f", "Efficiency", "Losses", "Main FET", "Rectifier", "Transformer", "Resonant inductor"] {
                ui.strong(h);
            }
            ui.end_row();
            for vin in [s.vin_min, s.vin_max] {
                let b = self.llc_budget_at(vin, 1.0);
                let tj = |d: Device| b.temp(d).map_or("–".into(), |t| format!("{:.0} °C", t.tj));
                let part = |x: Option<opd_core::bridge_budget::XfmrLoss>| x.and_then(|x| x.t).map_or("–".to_string(), |t| format!("{t:.0} °C"));
                ui.label(format!("{vin} V"));
                ui.monospace(eng(b.point.fs, "Hz"));
                ui.monospace(format!("{:.1} %", b.efficiency * 100.0));
                ui.monospace(eng(b.p_loss, "W"));
                ui.monospace(tj(Device::MainFet));
                ui.monospace(tj(Device::Rectifier));
                ui.monospace(part(b.transformer));
                ui.monospace(part(b.inductor));
                ui.end_row();
            }
        });
        let built = self.llc_built();
        let out_parts = self.llc_caps_models().output.parts;
        let pm_min = [s.vin_min, s.vin_max].iter().flat_map(|&x| [1.0, self.llc.min_load].map(|y| (x, y))).filter_map(|(x, y)| lctl::analyse(&built, &self.llc_ctl.build, &out_parts, self.llc_r_s(x, y), x, y, lctl::CHECK_POINTS).2.pm).fold(f64::MAX, f64::min);
        let (corners, _) = self.llc_emi_inputs();
        let bank = self.llc_caps_models().input.parts;
        let emi_worst = corners.iter().filter_map(|(_, src)| ne::worst(&ne::spectrum(src, &bank, &self.llc_emi.build), self.llc_emi.build.standard, |x| x.total).map(|w| w.1)).fold(f64::MIN, f64::max);
        let pm = if pm_min < f64::MAX { format!("{pm_min:.0}°") } else { "–".into() };
        let colour = if pm_min < PM_MIN { egui::Color32::RED } else { ui.visuals().text_color() };
        ui.colored_label(colour, format!("Smallest phase margin {pm}, worst conducted emission {emi_worst:+.1} dB to the average limit."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opd_core::topology::Topology;

    fn app(t: Topology, sec: Secondary, kind: Kind) -> App {
        let mut a = crate::stage_llc_tab::tests::design(t);
        a.llc.secondary = sec;
        a.llc_sw.build.rectifier.kind = kind;
        a.vin = a.spec.vin_min;
        a.thermal.rectifiers = vec![opd_core::budget::Path::free_air(10.0, 125.0)];
        a.thermal.fet = opd_core::budget::Path::free_air(10.0, 125.0);
        crate::llc_losses_tab::tests::solved(&mut a, t);
        a.sync_llc_control();
        a.sync_llc_emi();
        a
    }

    /// Both bridges and rectifiers, losses fed back, without a core library: the report is complete HTML with the plots and the appendix, every tab is in its status table; the BOM and CSV hold
    /// the stage's own parts; the LTspice files are connected; the tab draws.
    #[test]
    fn report_for_each_llc() {
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let mut a = app(t, sec, Kind::Diode);
                let html = a.report_html();
                assert!(html.starts_with("<!doctype html>") && html.ends_with("</body></html>"), "{t:?}/{sec:?}");
                assert_eq!(html.matches("<svg").count(), 6, "{t:?}/{sec:?}");
                assert!(html.contains("<h3>Ll8 ") && html.contains("design report"), "{t:?}/{sec:?}");
                let bom = a.bom();
                let has = |part: &str| bom.iter().any(|b| b.part.contains(part) || b.note.contains(part));
                for part in ["transformer", "Resonant inductor", "resonant capacitor", "R_FBT (divider top)", "input bank", "output bank", "rectifiers", "main FETs"] {
                    assert!(has(part), "{t:?}/{sec:?}: {part}");
                }
                let k = lsw::switch_count(t.llc_variant().unwrap()) as u32;
                assert!(bom.iter().any(|b| b.note == "main FETs" && b.qty == k), "{t:?}");
                assert!(bom.iter().any(|b| b.note == "rectifiers" && b.qty == lsw::rectifier_count(sec) as u32), "{t:?}/{sec:?}");
                assert_eq!(a.bom_csv().lines().count(), bom.len() + 1);
                assert_eq!(a.tab_problems().len(), 8);
                let e = a.llc_ltspice_export();
                let p = opd_core::ltspice_llc::drawing_problems(&e);
                assert!(p.is_empty(), "{t:?}/{sec:?}: {p:?}");
                assert_eq!((e.variant, e.secondary), (t.llc_variant().unwrap(), sec));
                for text in [opd_core::ltspice_llc::open_loop(&e), opd_core::ltspice_llc::closed_loop(&e), opd_core::ltspice_llc::help_html(&e, "x", "a", "b")] {
                    assert!(!text.is_empty());
                }
                let ctx = egui::Context::default();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| a.report_tab(ui));
                    });
                    out.textures_delta.clear();
                }
            }
        }
    }

    /// OPD_LTSPICE_OUT=<dir>: write the LTspice files with the ETD39 magnetics (both bridges, centre tap and full-bridge rectifier, open and closed) for a run in LTspice. Names: `<top>_<sec>_<mode>.asc`.
    #[test]
    #[ignore]
    fn write_llc_ltspice_files() {
        let Ok(dir) = std::env::var("OPD_LTSPICE_OUT") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for t in [Topology::LlcHalfBridge, Topology::LlcFullBridge] {
            for sec in Secondary::ALL {
                let Some(mut a) = crate::xfmr_llc_tab::tests::app(t, "ETD39") else { return };
                a.llc.secondary = sec;
                a.vin = a.spec.vin_min;
                crate::llc_losses_tab::tests::solved(&mut a, t);
                a.sync_llc_control();
                a.sync_llc_emi();
                if std::env::var("OPD_LLC_NOFILTER").is_ok() {
                    a.llc_emi.follow = false;
                    a.llc_emi.build.filter = false;
                }
                let e = a.llc_ltspice_export();
                let stem = format!("{t:?}_{sec:?}").to_lowercase();
                std::fs::write(std::path::Path::new(&dir).join(format!("{stem}_open.asc")), opd_core::ltspice_llc::open_loop(&e)).unwrap();
                std::fs::write(std::path::Path::new(&dir).join(format!("{stem}_closed.asc")), opd_core::ltspice_llc::closed_loop(&e)).unwrap();
                let (pl, _, m) = lctl::analyse(&a.llc_built(), &a.llc_ctl.build, &a.llc_caps_models().output.parts, a.llc_r_s(a.vin, 1.0), a.vin, 1.0, 300);
                println!("{stem}: f {:.1} (plant {:.1}) ir {:.3} rms {:.3} pk iout {:.2} fc {:?} pm {:?} R {:.3} r_lr {:.3} r_pri {:.3} r_sec {:.4} rcore {:?} n {:.3} lr {:.2} cr {:.2} lm {:.1}", e.fs, pl.point.fs, llc::operate(&a.llc_fed(), a.vin, 1.0).ir.rms, llc::operate(&a.llc_fed(), a.vin, 1.0).ir.max, 12.5, m.fc, m.pm, pl.r_s, e.r_lr, e.r_pri, e.r_sec, e.r_core_x, e.n, e.lr * 1e6, a.llc_built().cr * 1e9, e.lm * 1e6);
            }
        }
    }
}
