// SPDX-License-Identifier: GPL-3.0-or-later
//! Circuit schematics drawn with egui's painter (no extra crate). So far: the flyback power stage with any
//! number of secondaries. Coordinates are in grid units (x right, y down), scaled to the available width.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke};

use crate::winding_colour;

/// The parts a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Source,
    InputCap,
    Fet,
    Transformer,
    Diode(usize),
    OutputCap(usize),
    Output(usize),
}

// Column positions (grid units).
const XS: f32 = 2.6; // input source
const XC: f32 = 3.7; // input capacitor
const XP: f32 = 6.4; // primary winding and FET
const XK: f32 = 7.25; // core (centre of the two bars)
const XW: f32 = 8.1; // secondary windings
const XD: (f32, f32) = (9.0, 10.4); // diodes
const XO: f32 = 11.4; // output capacitors
const XT: f32 = 12.5; // output terminals
const WIDTH: f32 = 16.5;
const RAIL_TOP: f32 = 1.0;
const RAIL_BOTTOM: f32 = 7.0;
const SECTION: f32 = 4.2; // height of one secondary section (3 for the winding, room for the next label)

struct Pen<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    u: f32,
    stroke: Stroke,
    text: Color32,
}

impl Pen<'_> {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.origin + egui::vec2(x * self.u, y * self.u)
    }

    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_two_pos(self.p(x0, y0), self.p(x1, y1))
    }

    fn wire(&self, pts: &[(f32, f32)]) {
        self.wire_in(pts, self.stroke);
    }

    fn wire_in(&self, pts: &[(f32, f32)], stroke: Stroke) {
        let pts: Vec<Pos2> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(egui::Shape::line(pts, stroke));
    }

    fn text(&self, x: f32, y: f32, anchor: Align2, s: &str, size: f32) {
        self.painter.text(self.p(x, y), anchor, s, FontId::proportional(size * self.u), self.text);
    }

    fn dot(&self, x: f32, y: f32) {
        self.painter.circle_filled(self.p(x, y), 0.09 * self.u, self.stroke.color);
    }

    /// A coil from (x, y0) to (x, y1) with four bumps on `side` (+1 right, −1 left).
    fn coil(&self, x: f32, y0: f32, y1: f32, side: f32, colour: Color32) {
        let r = (y1 - y0) / 8.0;
        let mut pts = Vec::new();
        for i in 0..4 {
            let cy = y0 + r * (2 * i + 1) as f32;
            for k in 0..=12 {
                let a = std::f32::consts::PI * (k as f32 / 12.0 - 0.5);
                pts.push((x + side * r * a.cos(), cy + r * a.sin()));
            }
        }
        self.wire_in(&pts, Stroke::new(self.stroke.width * 1.4, colour));
    }

    /// A capacitor across (x, y0)-(x, y1), plates in the middle.
    fn cap(&self, x: f32, y0: f32, y1: f32) {
        let m = (y0 + y1) / 2.0;
        self.wire(&[(x, y0), (x, m - 0.12)]);
        self.wire(&[(x, m + 0.12), (x, y1)]);
        self.wire(&[(x - 0.3, m - 0.12), (x + 0.3, m - 0.12)]);
        self.wire(&[(x - 0.3, m + 0.12), (x + 0.3, m + 0.12)]);
    }

    /// A diode from (x0, y) to (x1, y), conducting to the right.
    fn diode(&self, x0: f32, x1: f32, y: f32) {
        let m = (x0 + x1) / 2.0;
        let h = 0.28;
        self.wire(&[(x0, y), (m - h, y)]);
        self.wire(&[(m + h, y), (x1, y)]);
        self.painter.add(egui::Shape::convex_polygon(
            vec![self.p(m - h, y - h), self.p(m - h, y + h), self.p(m + h, y)],
            self.stroke.color,
            Stroke::NONE,
        ));
        self.wire(&[(m + h, y - h), (m + h, y + h)]);
    }

    fn terminal(&self, x: f32, y: f32) {
        self.painter.circle(self.p(x, y), 0.12 * self.u, Color32::TRANSPARENT, self.stroke);
    }

    /// A coil from (x0, y) to (x1, y) with four bumps on `side` (−1 up, +1 down).
    fn coil_h(&self, x0: f32, x1: f32, y: f32, side: f32) {
        let r = (x1 - x0) / 8.0;
        let mut pts = Vec::new();
        for i in 0..4 {
            let cx = x0 + r * (2 * i + 1) as f32;
            for k in 0..=12 {
                let a = std::f32::consts::PI * (k as f32 / 12.0);
                pts.push((cx - r * a.cos(), y + side * r * a.sin()));
            }
        }
        self.wire_in(&pts, Stroke::new(self.stroke.width * 1.2, self.stroke.color));
    }

    /// A resistor (zigzag) across (x, y0)-(x, y1).
    fn res(&self, x: f32, y0: f32, y1: f32) {
        let (a, b) = (y0 + (y1 - y0) * 0.25, y0 + (y1 - y0) * 0.75);
        self.wire(&[(x, y0), (x, a)]);
        self.wire(&[(x, b), (x, y1)]);
        let mut pts = vec![(x, a)];
        for i in 0..6 {
            let y = a + (b - a) * (i as f32 + 0.5) / 6.0;
            pts.push((x + if i % 2 == 0 { 0.22 } else { -0.22 }, y));
        }
        pts.push((x, b));
        self.wire(&pts);
    }

    /// Earth symbol hanging from (x, y).
    fn earth(&self, x: f32, y: f32) {
        for (k, w) in [0.35f32, 0.22, 0.09].iter().enumerate() {
            let yy = y + 0.12 * k as f32;
            self.wire(&[(x - w, yy), (x + w, yy)]);
        }
    }

    /// A labelled box.
    fn block(&self, x0: f32, y0: f32, x1: f32, y1: f32, label: &str, fs: f32) {
        self.painter.rect_stroke(self.rect(x0, y0, x1, y1), 3.0, self.stroke, egui::StrokeKind::Middle);
        // A long name (e.g. "synchronous buck") goes on one line per word and shrinks to fit the box.
        let lines: Vec<&str> = if label.chars().count() > 8 && label.contains(' ') { label.split(' ').collect() } else { vec![label] };
        let longest = lines.iter().map(|s| s.chars().count()).max().unwrap_or(1).max(1) as f32;
        let fs = fs.min((x1 - x0 - 0.2) / (longest * 0.5));
        let n = lines.len() as f32;
        for (i, line) in lines.iter().enumerate() {
            let y = (y0 + y1) / 2.0 + (i as f32 - (n - 1.0) / 2.0) * fs * 1.2;
            self.text((x0 + x1) / 2.0, y, Align2::CENTER_CENTER, line, fs);
        }
    }
}

/// Start a drawing `width` × `height` grid units wide, scaled to the available width.
fn canvas(ui: &mut egui::Ui, width: f32, height: f32) -> (egui::Response, egui::Painter, f32) {
    let u = (ui.available_width() / width).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(width * u, height * u), egui::Sense::hover());
    (resp, painter, u)
}

/// Outline the hovered area and describe it below the drawing.
fn hover_text(ui: &mut egui::Ui, resp: &egui::Response, painter: &egui::Painter, width: f32, areas: &[(Rect, String)], idle: &str) {
    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(r, _)| r.contains(pos)));
    if let Some((r, _)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or(idle.to_string(), |(_, t)| t.clone());
    ui.add_sized([width, 0.0], egui::Label::new(text).wrap());
}

/// One part of a capacitor bank: the short label drawn next to it and the text shown while hovered.
pub struct CapLabel {
    pub label: String,
    pub info: String,
}

/// Tab 5: the input side (AC line and bridge, or a DC source; the bulk bank part by part) into the flyback stage,
/// and every output's rectifier, bank and load (maintainer's review K1).
pub fn capacitors(ui: &mut egui::Ui, ac: bool, input: &[CapLabel], outputs: &[(String, Vec<CapLabel>, String)]) {
    let step = 3.2; // room for a label beside each part
    let fs = 0.4;
    let x_bank = if ac { 4.6 } else { 3.0 };
    let bx = x_bank + step * input.len().max(1) as f32 + 0.2; // stage box
    let ox = bx + 2.6 + 2.2; // first output capacitor
    let widest = outputs.iter().map(|o| o.1.len()).max().unwrap_or(1).max(1) as f32;
    let width = ox + step * widest + 3.6;
    let section = 4.0;
    let height = (section * outputs.len().max(1) as f32 + 0.6).max(5.0);
    let (resp, painter, u) = canvas(ui, width, height);
    let pen = Pen { painter: &painter, origin: resp.rect.min, u, stroke: Stroke::new(1.3, ui.visuals().text_color().gamma_multiply(0.8)), text: ui.visuals().text_color() };
    let mut areas = Vec::new();
    let (t, b) = (1.0, 4.0);
    let mid = (t + b) / 2.0;
    // Source and bridge.
    let xs = 1.0;
    painter.circle(pen.p(xs, mid), 0.55 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(xs, mid, Align2::CENTER_CENTER, if ac { "~" } else { "=" }, fs * 1.2);
    if ac {
        // Line into the bridge's left side, the rectified rails out of its right side.
        pen.block(2.1, mid - 0.9, 3.6, mid + 0.9, "bridge", fs * 0.85);
        pen.wire(&[(xs, mid - 0.55), (xs, t), (2.1, t), (2.1, mid - 0.9)]);
        pen.wire(&[(xs, mid + 0.55), (xs, b), (2.1, b), (2.1, mid + 0.9)]);
        pen.wire(&[(3.6, mid - 0.9), (3.6, t), (bx, t)]);
        pen.wire(&[(3.6, mid + 0.9), (3.6, b), (bx, b)]);
    } else {
        pen.wire(&[(xs, mid - 0.55), (xs, t), (bx, t)]);
        pen.wire(&[(xs, mid + 0.55), (xs, b), (bx, b)]);
    }
    for (i, c) in input.iter().enumerate() {
        let x = x_bank + step * i as f32;
        pen.cap(x, t, b);
        pen.dot(x, t);
        pen.dot(x, b);
        pen.text(x + 0.35, mid - 0.45, Align2::LEFT_CENTER, &c.label, fs * 0.85);
        areas.push((pen.rect(x - 0.4, mid - 0.8, x + 1.2, mid + 0.4), c.info.clone()));
    }
    pen.block(bx, 0.4, bx + 2.6, height - 0.4, "flyback\nstage", fs);
    // Outputs.
    for (k, (name, bank, load)) in outputs.iter().enumerate() {
        let s = 1.0 + section * k as f32;
        let r = s + 2.6;
        let x_end = ox + step * bank.len().max(1) as f32;
        pen.diode(bx + 2.6, bx + 4.0, s);
        pen.wire(&[(bx + 4.0, s), (x_end + 1.2, s)]);
        pen.wire(&[(bx + 2.6, r), (x_end + 1.2, r)]);
        for (j, c) in bank.iter().enumerate() {
            let x = ox + step * j as f32;
            pen.cap(x, s, r);
            pen.dot(x, s);
            pen.dot(x, r);
            pen.text(x + 0.35, (s + r) / 2.0 - 0.45, Align2::LEFT_CENTER, &c.label, fs * 0.85);
            areas.push((pen.rect(x - 0.4, (s + r) / 2.0 - 0.8, x + 1.2, (s + r) / 2.0 + 0.4), c.info.clone()));
        }
        pen.res(x_end, s, r);
        pen.dot(x_end, s);
        pen.dot(x_end, r);
        areas.push((pen.rect(x_end - 0.4, s + 0.4, x_end + 0.4, r - 0.4), load.clone()));
        pen.terminal(x_end + 1.3, s);
        pen.terminal(x_end + 1.3, r);
        pen.text(x_end + 1.6, s, Align2::LEFT_CENTER, &format!("+ {name}"), fs);
        pen.text(x_end + 1.6, r, Align2::LEFT_CENTER, "−", fs);
        pen.text(x_end + 0.35, (s + r) / 2.0, Align2::LEFT_CENTER, "load", fs * 0.75);
    }
    hover_text(ui, &resp, &painter, width * u, &areas, "Point at a capacitor or a load for its current and loss at the operating point.");
}

/// What tab 8 shows on its schematic: a label and a hover text for each filter part.
pub struct EmiLabels {
    pub lisn: CapLabel,
    pub cx: CapLabel,
    pub l_cm: CapLabel,
    pub l_dm: CapLabel,
    pub cy: CapLabel,
    pub bulk: CapLabel,
    /// `None` without a damping branch.
    pub damping: Option<CapLabel>,
    pub c_par: CapLabel,
    /// Mains with a bridge (flyback) or a DC input without one (buck / boost family).
    pub bridge: bool,
    /// The two lines' names ("L", "N" or "+", "−") and the converter block's name.
    pub lines: (&'static str, &'static str),
    pub converter: String,
    /// Whether a filter is fitted: without one the lines run straight from the LISN to the input bank.
    pub filter: bool,
    /// A second filter stage next to the converter (X, CM choke, DM inductance, Y).
    pub second: Option<Stage2Labels>,
}

/// Labels of the second filter stage.
pub struct Stage2Labels {
    pub cx: CapLabel,
    pub l_cm: CapLabel,
    pub l_dm: CapLabel,
    pub cy: CapLabel,
}

/// Width of one filter stage in grid units.
const STAGE_W: f32 = 8.8;

/// Tab 8: line through the LISN, X capacitor, CM choke, DM inductance (half per line), Y capacitors to earth,
/// bridge, bulk (and damping) into the converter, whose drain-to-earth capacitance drives the CM noise (maintainer's
/// review E1). DC input (`bridge` off): the same without the bridge, the lines straight on to the input bank.
pub fn emi_filter(ui: &mut egui::Ui, l: &EmiLabels) {
    let fs = 0.4;
    let width = 20.8 + if l.filter && l.second.is_some() { STAGE_W } else { 0.0 }; // room for the C_par label right of the converter
    let height = 7.6;
    let (resp, painter, u) = canvas(ui, width, height);
    let pen = Pen { painter: &painter, origin: resp.rect.min, u, stroke: Stroke::new(1.3, ui.visuals().text_color().gamma_multiply(0.8)), text: ui.visuals().text_color() };
    let mut areas = Vec::new();
    let (yl, yn, ye) = (1.2, 4.2, 6.6); // line, neutral, earth
    let mid = (yl + yn) / 2.0;
    // LISN.
    pen.block(0.3, yl - 0.6, 2.2, yn + 0.6, "LISN", fs);
    areas.push((pen.rect(0.3, yl - 0.6, 2.2, yn + 0.6), l.lisn.info.clone()));
    pen.text(2.45, yl - 0.3, Align2::LEFT_CENTER, l.lines.0, fs);
    pen.text(2.45, yn - 0.3, Align2::LEFT_CENTER, l.lines.1, fs);
    if !l.filter {
        for y in [yl, yn] {
            pen.wire(&[(2.2, y), (11.0, y)]);
        }
        pen.text(6.6, mid, Align2::CENTER_CENTER, "no input filter", fs);
    }
    // One filter stage drawn with its left end (the LISN side) at `2.2 + x0`.
    let stage = |pen: &Pen, areas: &mut Vec<(Rect, String)>, x0: f32, cx: &CapLabel, l_cm: &CapLabel, l_dm: &CapLabel, cy: &CapLabel| {
        let (cm0, cm1, dm0, dm1) = (4.6 + x0, 6.2 + x0, 7.0 + x0, 8.6 + x0);
        for y in [yl, yn] {
            pen.wire(&[(2.2 + x0, y), (cm0, y)]);
            pen.wire(&[(cm1, y), (dm0, y)]);
            pen.wire(&[(dm1, y), (11.0 + x0, y)]);
        }
        let xc = 3.1 + x0;
        pen.cap(xc, yl, yn);
        pen.dot(xc, yl);
        pen.dot(xc, yn);
        // Under the line-side capacitor, so the choke's core between the rails stays clear.
        pen.text(xc - 0.3, yn + 0.75, Align2::LEFT_CENTER, &cx.label, fs * 0.85);
        areas.push((pen.rect(xc - 0.4, mid - 0.8, xc + 0.8, mid + 0.4), cx.info.clone()));
        // Common-mode choke: two windings on ONE core (a double line between them), the bumps towards the core and a
        // dot at the start of each winding.
        pen.coil_h(cm0, cm1, yl, 1.0);
        pen.coil_h(cm0, cm1, yn, -1.0);
        for y in [mid - 0.12, mid + 0.12] {
            pen.wire(&[(cm0, y), (cm1, y)]);
        }
        pen.dot(cm0 + 0.12, yl + 0.4);
        pen.dot(cm0 + 0.12, yn - 0.4);
        pen.text((cm0 + cm1) / 2.0, yl - 0.75, Align2::CENTER_CENTER, &l_cm.label, fs * 0.85);
        areas.push((pen.rect(cm0, yl - 1.0, cm1, yn + 0.5), l_cm.info.clone()));
        pen.coil_h(dm0, dm1, yl, -1.0);
        pen.coil_h(dm0, dm1, yn, 1.0);
        pen.text((dm0 + dm1) / 2.0, yn + 0.75, Align2::CENTER_CENTER, &l_dm.label, fs * 0.85);
        areas.push((pen.rect(dm0, yl - 1.0, dm1, yn + 0.5), l_dm.info.clone()));
        let xy = 9.5 + x0;
        pen.cap(xy, yl, mid);
        pen.cap(xy, mid, yn);
        pen.dot(xy, yl);
        pen.dot(xy, yn);
        pen.wire(&[(xy, mid), (xy + 0.9, mid), (xy + 0.9, ye - 0.3)]);
        pen.earth(xy + 0.9, ye - 0.3);
        pen.text(xy - 0.35, mid, Align2::RIGHT_CENTER, &cy.label, fs * 0.85);
        areas.push((pen.rect(xy - 1.6, yl + 0.3, xy + 0.5, yn - 0.3), cy.info.clone()));
    };
    if l.filter {
        stage(&pen, &mut areas, 0.0, &l.cx, &l.l_cm, &l.l_dm, &l.cy);
    }
    // A second stage pushes the rest of the circuit to the right.
    let o = if l.filter && l.second.is_some() { STAGE_W } else { 0.0 };
    if let Some(s2) = l.second.as_ref().filter(|_| l.filter) {
        stage(&pen, &mut areas, STAGE_W, &s2.cx, &s2.l_cm, &s2.l_dm, &s2.cy);
    }
    let earth_pen = Pen { painter: &painter, origin: resp.rect.min, u, stroke: pen.stroke, text: pen.text };
    let pen = Pen { painter: &painter, origin: resp.rect.min + egui::vec2(o * u, 0.0), u, stroke: pen.stroke, text: pen.text };
    // Bridge (mains), then the bus; a DC input runs straight on.
    let (bus, rtn) = (yl, yn);
    if l.bridge {
        pen.block(11.0, yl - 0.4, 12.4, yn + 0.4, "bridge", fs * 0.85);
    } else {
        pen.wire(&[(11.0, bus), (12.4, bus)]);
        pen.wire(&[(11.0, rtn), (12.4, rtn)]);
    }
    // DC input: the bank moves left into the bridge's space, so its label (under the return line) clears the damping's.
    let x_bulk = if l.bridge { 13.4 } else { 12.4 };
    pen.wire(&[(12.4, bus), (17.2, bus)]);
    pen.wire(&[(12.4, rtn), (17.2, rtn)]);
    pen.cap(x_bulk, bus, rtn);
    pen.dot(x_bulk, bus);
    pen.dot(x_bulk, rtn);
    if l.bridge {
        pen.text(x_bulk + 0.35, mid - 0.45, Align2::LEFT_CENTER, &l.bulk.label, fs * 0.85);
        areas.push((pen.rect(x_bulk - 0.4, mid - 0.8, x_bulk + 1.2, mid + 0.4), l.bulk.info.clone()));
    } else {
        // DC input: the input bank's label under the return line, clear of the damping branch's.
        pen.text(x_bulk, rtn + 0.45, Align2::CENTER_CENTER, &l.bulk.label, fs * 0.85);
        areas.push((pen.rect(x_bulk - 0.4, mid - 0.8, x_bulk + 0.4, rtn + 0.8), l.bulk.info.clone()));
    }
    if let Some(d) = &l.damping {
        let xd = 15.0;
        pen.res(xd, bus, mid);
        pen.cap(xd, mid, rtn);
        pen.dot(xd, bus);
        pen.dot(xd, rtn);
        // Label under the return line, clear of the converter box.
        pen.text(xd, rtn + 0.75, Align2::CENTER_CENTER, &d.label, fs * 0.85);
        areas.push((pen.rect(xd - 0.4, bus + 0.2, xd + 0.4, rtn + 1.3), d.info.clone()));
    }
    // Converter with its drain-to-earth capacitance.
    pen.block(17.2, yl - 0.6, 19.2, yn + 0.6, &l.converter, fs);
    let xp = 18.2;
    pen.cap(xp, yn + 0.6, ye - 0.3);
    pen.earth(xp, ye - 0.3);
    pen.text(xp + 0.35, (yn + ye) / 2.0 + 0.1, Align2::LEFT_CENTER, &l.c_par.label, fs * 0.85);
    areas.push((pen.rect(xp - 0.4, yn + 0.7, xp + 1.3, ye - 0.3), l.c_par.info.clone()));
    // The earth reference the LISN measures against.
    earth_pen.wire(&[(1.25, yn + 0.6), (1.25, ye - 0.3)]);
    earth_pen.earth(1.25, ye - 0.3);
    hover_text(ui, &resp, &painter, width * u, &areas, "Point at a filter part for its role and value.");
}

/// The flyback power stage with `n` secondaries. `label` gives the short text drawn next to a part,
/// `info` the longer text shown while the pointer is over it.
pub fn flyback(ui: &mut egui::Ui, n: usize, label: impl Fn(Part) -> String, info: impl Fn(Part) -> String) {
    let n = n.max(1);
    let last = RAIL_TOP + SECTION * (n - 1) as f32;
    let height = (RAIL_BOTTOM + 0.6).max(last + 3.6);
    let u = (ui.available_width() / WIDTH).clamp(18.0, 34.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(WIDTH * u, height * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let fs = 0.42; // font size in grid units

    // Input: source, rails, input capacitor.
    let (t, b) = (RAIL_TOP, RAIL_BOTTOM);
    let mid = (t + b) / 2.0;
    pen.wire(&[(XP, t), (XS, t), (XS, mid - 0.6)]);
    pen.wire(&[(XS, mid + 0.6), (XS, b), (XP, b)]);
    painter.circle(pen.p(XS, mid), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(XS, mid - 0.28, Align2::CENTER_CENTER, "+", fs);
    pen.text(XS, mid + 0.28, Align2::CENTER_CENTER, "−", fs);
    pen.text(XS - 0.8, mid, Align2::RIGHT_CENTER, &label(Part::Source), fs);
    pen.cap(XC, t, b);
    pen.dot(XC, t);
    pen.dot(XC, b);
    pen.text(XC + 0.4, mid - 0.45, Align2::LEFT_CENTER, &label(Part::InputCap), fs);

    // Primary winding (dot at the top) and the FET.
    let (c0, c1) = (t + 0.5, t + 2.5);
    pen.wire(&[(XP, t), (XP, c0)]);
    pen.coil(XP, c0, c1, 1.0, winding_colour(0));
    pen.dot(XP + 0.45, c0 + 0.05);
    let fy = 5.2; // FET centre
    pen.wire(&[(XP, c1), (XP, fy - 0.4), (XP - 0.4, fy - 0.4)]);
    pen.wire(&[(XP - 0.4, fy + 0.4), (XP, fy + 0.4), (XP, b)]);
    pen.wire(&[(XP - 0.4, fy - 0.6), (XP - 0.4, fy + 0.6)]);
    pen.wire(&[(XP - 0.6, fy - 0.5), (XP - 0.6, fy + 0.5)]);
    pen.wire(&[(XP - 0.6, fy), (XP - 1.3, fy)]);
    painter.add(egui::Shape::convex_polygon(
        vec![pen.p(XP - 0.38, fy + 0.4), pen.p(XP - 0.15, fy + 0.3), pen.p(XP - 0.15, fy + 0.5)],
        pen.stroke.color,
        Stroke::NONE,
    ));
    pen.text(XP - 1.4, fy, Align2::RIGHT_CENTER, "PWM", fs * 0.85);
    pen.text(XP + 0.15, fy, Align2::LEFT_CENTER, &label(Part::Fet), fs);

    // Core and the transformer label.
    let core_end = last + 2.8;
    for dx in [-0.1, 0.1] {
        pen.wire(&[(XK + dx, t + 0.3), (XK + dx, core_end)]);
    }
    pen.text(XK, t - 0.45, Align2::CENTER_CENTER, &label(Part::Transformer), fs);

    // Secondaries: dot at the bottom of each winding, diode in the top lead.
    for k in 0..n {
        let s = RAIL_TOP + SECTION * k as f32;
        let (w0, w1, r) = (s + 0.5, s + 2.5, s + 3.0);
        pen.wire(&[(XW, w0), (XW, s), (XD.0, s)]);
        pen.coil(XW, w0, w1, -1.0, winding_colour(k + 1));
        pen.dot(XW - 0.45, w1 - 0.05);
        pen.diode(XD.0, XD.1, s);
        pen.text((XD.0 + XD.1) / 2.0, s - 0.45, Align2::CENTER_CENTER, &label(Part::Diode(k)), fs);
        pen.wire(&[(XD.1, s), (XT - 0.12, s)]);
        pen.wire(&[(XW, w1), (XW, r), (XT - 0.12, r)]);
        pen.cap(XO, s, r);
        pen.dot(XO, s);
        pen.dot(XO, r);
        pen.text(XO + 0.4, s + 1.05, Align2::LEFT_CENTER, &label(Part::OutputCap(k)), fs);
        pen.terminal(XT, s);
        pen.terminal(XT, r);
        pen.text(XT + 0.35, s, Align2::LEFT_CENTER, "+", fs);
        pen.text(XT + 0.35, r, Align2::LEFT_CENTER, "−", fs);
        pen.text(XT + 0.3, s + 1.5, Align2::LEFT_CENTER, &label(Part::Output(k)), fs);
    }

    // Hover: highlight the part under the pointer and describe it below the drawing.
    let mut areas = vec![
        (Part::Fet, pen.rect(XP - 1.0, fy - 0.7, XP + 0.9, fy + 0.7)),
        (Part::Source, pen.rect(XS - 0.7, mid - 0.7, XS + 0.7, mid + 0.7)),
        (Part::InputCap, pen.rect(XC - 0.4, mid - 0.7, XC + 1.2, mid + 0.4)),
        (Part::Transformer, pen.rect(XP - 0.2, t - 0.8, XW + 0.3, core_end)),
    ];
    for k in 0..n {
        let s = RAIL_TOP + SECTION * k as f32;
        areas.push((Part::Diode(k), pen.rect(XD.0 + 0.2, s - 0.8, XD.1 - 0.2, s + 0.4)));
        areas.push((Part::OutputCap(k), pen.rect(XO - 0.4, s + 1.0, XO + 0.9, s + 2.0)));
        areas.push((Part::Output(k), pen.rect(XT - 0.3, s - 0.3, WIDTH, s + 3.3)));
    }
    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the operating point below.".to_string(), |(p, _)| info(*p));
    ui.add_sized([WIDTH * u, 0.0], egui::Label::new(text).wrap());
}

// ---- Non-isolated stages (buck, synchronous buck, boost, inverting buck-boost) ----

/// Which of the four non-isolated stages to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NiKind {
    Buck,
    SyncBuck,
    Boost,
    Inverting,
}

/// The parts of a non-isolated stage a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NiPart {
    Source,
    InputCap,
    /// The main switch Q1.
    Switch,
    /// The diode, or the low-side FET of the synchronous buck.
    Rectifier,
    Inductor,
    OutputCap,
    Output,
}

impl Pen<'_> {
    /// A diode between two points on a horizontal or vertical line, conducting from `a` to `b`.
    fn diode_dir(&self, a: (f32, f32), b: (f32, f32)) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        let (ux, uy) = (dx / len, dy / len);
        let (px, py) = (-uy, ux);
        let m = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let h = 0.28;
        let at = |s: f32, t: f32| (m.0 + ux * s + px * t, m.1 + uy * s + py * t);
        self.wire(&[a, at(-h, 0.0)]);
        self.wire(&[at(h, 0.0), b]);
        let pt = |s: f32, t: f32| {
            let q = at(s, t);
            self.p(q.0, q.1)
        };
        self.painter.add(egui::Shape::convex_polygon(vec![pt(-h, -h), pt(-h, h), pt(h, 0.0)], self.stroke.color, Stroke::NONE));
        self.wire(&[at(h, -h), at(h, h)]);
    }

    /// An N-channel FET centred on `c`. `dir` points from the drain terminal to the source terminal, `gate` toward the
    /// gate side (both unit vectors). The drain terminal is at c − 0.4·dir, the source terminal at c + 0.4·dir and the
    /// end of the gate lead at c + 1.3·gate; the caller draws the wires to them.
    fn fet(&self, c: (f32, f32), dir: (f32, f32), gate: (f32, f32)) {
        let at = |a: f32, b: f32| (c.0 + dir.0 * a + gate.0 * b, c.1 + dir.1 * a + gate.1 * b);
        self.wire(&[at(-0.4, 0.0), at(-0.4, 0.4), at(0.4, 0.4), at(0.4, 0.0)]);
        self.wire(&[at(-0.6, 0.4), at(0.6, 0.4)]);
        self.wire(&[at(-0.5, 0.6), at(0.5, 0.6)]);
        self.wire(&[at(0.0, 0.6), at(0.0, 1.3)]);
        let pt = |a: f32, b: f32| {
            let q = at(a, b);
            self.p(q.0, q.1)
        };
        self.painter.add(egui::Shape::convex_polygon(vec![pt(0.4, 0.38), pt(0.3, 0.15), pt(0.5, 0.15)], self.stroke.color, Stroke::NONE));
    }
}

/// Tab 2 for the buck / boost family: the power stage with the rating of every part on its label; point at a part
/// for the full text below the drawing.
pub fn nonisolated(ui: &mut egui::Ui, kind: NiKind, label: impl Fn(NiPart) -> String, info: impl Fn(NiPart) -> String) {
    const W: f32 = 16.6;
    const H: f32 = 8.1;
    const T: f32 = 2.0; // top rail
    const B: f32 = 7.4; // bottom rail
    const XS: f32 = 2.4;
    const XC: f32 = 4.0;
    const XO: f32 = 12.6;
    const XT: f32 = 14.4;
    let u = (ui.available_width() / W).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(W * u, H * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let fs = 0.4;
    let mid = (T + B) / 2.0;
    let mut areas: Vec<(NiPart, Rect)> = Vec::new();
    let inverting = kind == NiKind::Inverting;

    // Input: source and capacitor.
    pen.wire(&[(XC, T), (XS, T), (XS, mid - 0.6)]);
    pen.wire(&[(XS, mid + 0.6), (XS, B), (XC, B)]);
    painter.circle(pen.p(XS, mid), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(XS, mid - 0.28, Align2::CENTER_CENTER, "+", fs);
    pen.text(XS, mid + 0.28, Align2::CENTER_CENTER, "−", fs);
    pen.text(XS - 0.8, mid, Align2::RIGHT_CENTER, &label(NiPart::Source), fs);
    areas.push((NiPart::Source, pen.rect(0.0, mid - 0.9, XS + 0.7, mid + 0.9)));
    pen.cap(XC, T, B);
    pen.dot(XC, T);
    pen.dot(XC, B);
    pen.text(XC + 0.45, mid + 1.1, Align2::LEFT_CENTER, &label(NiPart::InputCap), fs);
    areas.push((NiPart::InputCap, pen.rect(XC - 0.4, mid + 0.4, XC + 2.2, mid + 1.8)));

    // Bottom rail, output capacitor and terminals.
    pen.wire(&[(XC, B), (XT - 0.12, B)]);
    pen.cap(XO, T, B);
    pen.dot(XO, T);
    pen.dot(XO, B);
    pen.text(XO + 0.45, mid + 0.55, Align2::LEFT_CENTER, &label(NiPart::OutputCap), fs);
    areas.push((NiPart::OutputCap, pen.rect(XO - 0.4, mid - 0.2, XO + 2.4, mid + 1.2)));
    pen.wire(&[(XO, T), (XT - 0.12, T)]);
    pen.terminal(XT, T);
    pen.terminal(XT, B);
    let (top_sign, bottom_sign) = if inverting { ("−", "+") } else { ("+", "−") };
    pen.text(XT + 0.35, T, Align2::LEFT_CENTER, top_sign, fs);
    pen.text(XT + 0.35, B, Align2::LEFT_CENTER, bottom_sign, fs);
    pen.text(XT + 0.4, mid - 0.8, Align2::LEFT_CENTER, &label(NiPart::Output), fs);
    areas.push((NiPart::Output, pen.rect(XT - 0.3, T - 0.4, W, B + 0.4)));

    // The switch Q1 in the top rail (buck family, inverting) with its gate lead below.
    let q1 = |x: f32| {
        pen.fet((x, T), (1.0, 0.0), (0.0, 1.0));
        pen.text(x + 0.2, T + 1.3, Align2::LEFT_CENTER, "PWM", fs * 0.85);
        pen.text(x, T - 0.5, Align2::CENTER_BOTTOM, &label(NiPart::Switch), fs);
    };

    match kind {
        NiKind::Buck | NiKind::SyncBuck => {
            let (xq, xsw) = (6.2, 8.0);
            pen.wire(&[(XC, T), (xq - 0.4, T)]);
            q1(xq);
            areas.push((NiPart::Switch, pen.rect(xq - 0.7, T - 1.3, xq + 0.7, T + 2.2)));
            pen.wire(&[(xq + 0.4, T), (xsw + 0.8, T)]);
            pen.dot(xsw, T);
            pen.coil_h(xsw + 0.8, xsw + 2.8, T, -1.0);
            pen.text(xsw + 1.8, T - 0.5, Align2::CENTER_BOTTOM, &label(NiPart::Inductor), fs);
            areas.push((NiPart::Inductor, pen.rect(xsw + 0.6, T - 1.3, xsw + 3.0, T + 0.4)));
            pen.wire(&[(xsw + 2.8, T), (XO, T)]);
            if kind == NiKind::Buck {
                pen.diode_dir((xsw, B), (xsw, T));
                pen.dot(xsw, B);
                pen.text(xsw + 0.5, mid, Align2::LEFT_CENTER, &label(NiPart::Rectifier), fs);
                areas.push((NiPart::Rectifier, pen.rect(xsw - 0.4, mid - 0.9, xsw + 3.0, mid + 0.9)));
            } else {
                pen.wire(&[(xsw, T), (xsw, mid - 0.4)]);
                pen.fet((xsw, mid), (0.0, 1.0), (-1.0, 0.0));
                pen.wire(&[(xsw, mid + 0.4), (xsw, B)]);
                pen.dot(xsw, B);
                pen.text(xsw - 1.5, mid, Align2::RIGHT_CENTER, "PWM inv", fs * 0.85);
                pen.text(xsw + 0.6, mid, Align2::LEFT_CENTER, &label(NiPart::Rectifier), fs);
                areas.push((NiPart::Rectifier, pen.rect(xsw - 1.4, mid - 0.9, xsw + 3.0, mid + 0.9)));
            }
        }
        NiKind::Boost => {
            let xsw = 8.4;
            pen.wire(&[(XC, T), (5.6, T)]);
            pen.coil_h(5.6, 7.6, T, -1.0);
            pen.text(6.6, T - 0.5, Align2::CENTER_BOTTOM, &label(NiPart::Inductor), fs);
            areas.push((NiPart::Inductor, pen.rect(5.4, T - 1.3, 7.8, T + 0.4)));
            pen.wire(&[(7.6, T), (xsw, T)]);
            pen.dot(xsw, T);
            pen.wire(&[(xsw, T), (xsw, mid - 0.4)]);
            pen.fet((xsw, mid), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xsw, mid + 0.4), (xsw, B)]);
            pen.dot(xsw, B);
            pen.text(xsw - 1.5, mid, Align2::RIGHT_CENTER, "PWM", fs * 0.85);
            pen.text(xsw + 0.6, mid, Align2::LEFT_CENTER, &label(NiPart::Switch), fs);
            areas.push((NiPart::Switch, pen.rect(xsw - 1.4, mid - 0.9, xsw + 3.0, mid + 0.9)));
            pen.wire(&[(xsw, T), (9.2, T)]);
            pen.diode(9.2, 11.0, T);
            pen.wire(&[(11.0, T), (XO, T)]);
            pen.text(10.1, T - 0.5, Align2::CENTER_BOTTOM, &label(NiPart::Rectifier), fs);
            areas.push((NiPart::Rectifier, pen.rect(9.0, T - 1.3, 11.2, T + 0.4)));
        }
        NiKind::Inverting => {
            let (xq, xsw) = (6.2, 8.0);
            pen.wire(&[(XC, T), (xq - 0.4, T)]);
            q1(xq);
            areas.push((NiPart::Switch, pen.rect(xq - 0.7, T - 1.3, xq + 0.7, T + 2.2)));
            pen.wire(&[(xq + 0.4, T), (xsw, T)]);
            pen.dot(xsw, T);
            // The inductor hangs from the switch node to the common rail.
            pen.wire(&[(xsw, T), (xsw, mid - 1.5)]);
            pen.coil(xsw, mid - 1.5, mid + 1.5, 1.0, winding_colour(0));
            pen.wire(&[(xsw, mid + 1.5), (xsw, B)]);
            pen.dot(xsw, B);
            pen.text(xsw + 0.7, mid, Align2::LEFT_CENTER, &label(NiPart::Inductor), fs);
            areas.push((NiPart::Inductor, pen.rect(xsw - 0.4, mid - 1.6, xsw + 3.2, mid + 1.6)));
            // The diode carries the current from the output node back into the switch node.
            pen.wire(&[(xsw, T), (9.0, T)]);
            pen.diode_dir((10.8, T), (9.0, T));
            pen.wire(&[(10.8, T), (XO, T)]);
            pen.text(9.9, T - 0.5, Align2::CENTER_BOTTOM, &label(NiPart::Rectifier), fs);
            areas.push((NiPart::Rectifier, pen.rect(8.8, T - 1.3, 11.0, T + 0.4)));
        }
    }

    // Hover: highlight the part under the pointer and describe it below the drawing.
    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the operating point (the sliders below).".to_string(), |(p, _)| info(*p));
    ui.add_sized([W * u, 0.0], egui::Label::new(text).wrap());
}

// ---- Forward converters (single-switch, two-switch, active clamp) ----

/// Which forward variant to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FwdKind {
    Single,
    Two,
    Clamp,
}

/// The parts of a forward stage a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FwdPart {
    Source,
    InputCap,
    /// The main switch (two-switch: the high-side Q1).
    Switch,
    /// Two-switch: the low-side Q2. Active clamp: the clamp switch.
    Switch2,
    Transformer,
    /// Single-switch: the reset diode (with winding N3). Two-switch: the diode from the 0 V rail to Q1's source.
    Reset,
    /// Two-switch: the diode from Q2's drain to the input rail.
    Reset2,
    /// Active clamp: the clamp capacitor.
    ClampCap,
    /// The rectifier diode in series with the secondary.
    Rectifier,
    /// The freewheeling diode.
    Freewheel,
    Inductor,
    OutputCap,
    Output,
}

/// Tab 2 for the forward family: the power stage with each part's rating on its label; point at a part for the
/// full text below the drawing.
pub fn forward(ui: &mut egui::Ui, kind: FwdKind, label: impl Fn(FwdPart) -> String, info: impl Fn(FwdPart) -> String) {
    use FwdPart as P;
    const T: f32 = 2.0; // top rail
    let two = kind == FwdKind::Two;
    // Position of the core, the secondary winding's height, the secondary return rail and the bottom rail.
    let (xk, sy0, sy1, y2, b) = match kind {
        FwdKind::Single => (9.85, 2.5, 4.5, 6.4, 8.2),
        FwdKind::Clamp => (10.85, 2.5, 4.5, 6.4, 8.2),
        FwdKind::Two => (11.25, 4.3, 6.3, 6.9, 8.6),
    };
    let w = xk + 12.0;
    let h = b + 0.7;
    let u = (ui.available_width() / w).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(w * u, h * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let fs = 0.4;
    let mid = (T + b) / 2.0;
    let mut areas: Vec<(P, Rect)> = Vec::new();
    let (xs, xc) = (2.2, 3.6);

    // Input: source and capacitor.
    pen.wire(&[(xc, T), (xs, T), (xs, mid - 0.6)]);
    pen.wire(&[(xs, mid + 0.6), (xs, b), (xc, b)]);
    painter.circle(pen.p(xs, mid), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(xs, mid - 0.28, Align2::CENTER_CENTER, "+", fs);
    pen.text(xs, mid + 0.28, Align2::CENTER_CENTER, "−", fs);
    pen.text(xs - 0.8, mid, Align2::RIGHT_CENTER, &label(P::Source), fs);
    areas.push((P::Source, pen.rect(0.0, mid - 0.9, xs + 0.7, mid + 0.9)));
    pen.cap(xc, T, b);
    pen.dot(xc, T);
    pen.dot(xc, b);
    let cap_y = match kind {
        FwdKind::Single => 3.4,
        FwdKind::Clamp => 7.0,
        FwdKind::Two => 3.0,
    };
    pen.text(xc + 0.45, cap_y, Align2::LEFT_CENTER, &label(P::InputCap), fs);
    areas.push((P::InputCap, pen.rect(xc - 0.4, cap_y - 0.8, xc + 2.0, cap_y + 0.8)));

    // The core, and the primary-side circuit per variant.
    let (core0, core1, xt_label) = if two { (4.1, 6.5, 0.0) } else { (2.3, 4.9, T - 0.5) };
    for dx in [-0.1, 0.1] {
        pen.wire(&[(xk + dx, core0), (xk + dx, core1)]);
    }
    let sec_left;
    match kind {
        FwdKind::Single => {
            let (xf, xr, xp, fy) = (6.0, 8.0, 9.0, 6.2);
            sec_left = xr - 0.3;
            pen.wire(&[(xc, T), (xp, T)]);
            pen.dot(xr, T);
            pen.dot(xp, T);
            pen.wire(&[(xc, b), (xp, b)]);
            // Primary N1 (dot at the top) into the switch.
            pen.wire(&[(xr, T), (xr, 2.5)]);
            pen.coil(xr, 2.5, 4.5, 1.0, winding_colour(0));
            pen.dot(xr + 0.45, 2.55);
            pen.wire(&[(xr, 4.5), (xr, 5.2), (xf, 5.2), (xf, fy - 0.4)]);
            pen.fet((xf, fy), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xf, fy + 0.4), (xf, b)]);
            pen.dot(xf, b);
            pen.text(xf - 1.4, fy, Align2::RIGHT_CENTER, "PWM", fs * 0.85);
            pen.text(xf + 0.45, fy, Align2::LEFT_CENTER, &label(P::Switch), fs);
            areas.push((P::Switch, pen.rect(xf - 2.2, fy - 0.8, xf + 2.2, fy + 0.9)));
            // Reset winding N3 (dot at the bottom) and its diode back to the 0 V rail.
            pen.wire(&[(xp, T), (xp, 2.5)]);
            pen.coil(xp, 2.5, 4.5, 1.0, winding_colour(2));
            pen.dot(xp + 0.45, 4.45);
            pen.diode_dir((xp, b), (xp, 4.5));
            pen.text(xp + 0.5, 7.4, Align2::LEFT_CENTER, &label(P::Reset), fs);
            areas.push((P::Reset, pen.rect(xp - 0.4, 5.0, xp + 2.0, 8.1)));
        }
        FwdKind::Clamp => {
            let (xq, xf, xr, fy) = (6.6, 8.2, 10.0, 6.2);
            sec_left = xr - 0.3;
            pen.wire(&[(xc, T), (xr, T)]);
            pen.dot(xq, T);
            pen.wire(&[(xc, b), (xf, b)]);
            pen.dot(xf, b);
            // Primary and main switch.
            pen.wire(&[(xr, T), (xr, 2.5)]);
            pen.coil(xr, 2.5, 4.5, 1.0, winding_colour(0));
            pen.dot(xr + 0.45, 2.55);
            pen.wire(&[(xr, 4.5), (xr, 5.2), (xq, 5.2)]);
            pen.dot(xf, 5.2);
            pen.wire(&[(xf, 5.2), (xf, fy - 0.4)]);
            pen.fet((xf, fy), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xf, fy + 0.4), (xf, b)]);
            pen.text(xf - 1.4, fy, Align2::RIGHT_CENTER, "PWM", fs * 0.85);
            pen.text(xf + 0.45, fy, Align2::LEFT_CENTER, &label(P::Switch), fs);
            areas.push((P::Switch, pen.rect(xf - 2.2, fy - 0.8, xf + 2.2, fy + 0.9)));
            // Clamp branch across the primary: capacitor to the input rail, then the clamp switch down to the drain.
            pen.cap(xq, T, 2.9);
            pen.text(xq, T - 0.5, Align2::CENTER_BOTTOM, &label(P::ClampCap), fs);
            areas.push((P::ClampCap, pen.rect(xq - 1.2, T - 1.5, xq + 1.2, 3.0)));
            pen.wire(&[(xq, 2.9), (xq, 3.5)]);
            pen.fet((xq, 3.9), (0.0, -1.0), (1.0, 0.0));
            pen.wire(&[(xq, 4.3), (xq, 5.2)]);
            pen.text(xq + 1.4, 3.9, Align2::LEFT_CENTER, "PWM inv", fs * 0.85);
            pen.text(xq - 0.45, 3.9, Align2::RIGHT_CENTER, &label(P::Switch2), fs);
            areas.push((P::Switch2, pen.rect(xq - 2.1, 3.0, xq + 2.4, 4.8)));
        }
        FwdKind::Two => {
            let (xl, xl2, xp) = (5.0, 6.4, 10.4);
            sec_left = xp - 0.3;
            pen.wire(&[(xc, T), (xp, T)]);
            pen.dot(xl2, T);
            pen.dot(xp, T);
            pen.wire(&[(xc, b), (xp, b)]);
            pen.dot(xl, b);
            pen.dot(xp, b);
            // High-side switch Q1, node A, primary, node B, low-side switch Q2.
            let (ya, yb) = (4.0, 6.6);
            pen.wire(&[(xp, T), (xp, 2.7)]);
            pen.fet((xp, 3.1), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xp, 3.5), (xp, ya)]);
            pen.dot(xp, ya);
            pen.wire(&[(xp, ya), (xp, 4.3)]);
            pen.coil(xp, 4.3, 6.3, 1.0, winding_colour(0));
            pen.dot(xp + 0.45, 4.35);
            pen.wire(&[(xp, 6.3), (xp, 6.9)]);
            pen.dot(xp, yb);
            pen.fet((xp, 7.6), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xp, 8.0), (xp, b)]);
            pen.text(xp - 1.4, 3.1, Align2::RIGHT_CENTER, &label(P::Switch), fs);
            pen.text(xp + 0.5, 7.7, Align2::LEFT_CENTER, &label(P::Switch2), fs);
            areas.push((P::Switch, pen.rect(xp - 3.2, 2.3, xp + 0.8, 3.9)));
            areas.push((P::Switch2, pen.rect(xp - 1.4, 6.8, xp + 2.2, 8.5)));
            // D_a from the 0 V rail up to A (left); D_b from B up to the input rail. The wire to A crosses D_b's column.
            pen.diode_dir((xl, b), (xl, ya));
            pen.wire(&[(xl, ya), (xp, ya)]);
            pen.diode_dir((xl2, yb), (xl2, 4.4));
            pen.wire(&[(xl2, 4.4), (xl2, T)]);
            pen.wire(&[(xl2, yb), (xp, yb)]);
            pen.text(xl + 0.45, 7.7, Align2::LEFT_CENTER, &label(P::Reset), fs);
            areas.push((P::Reset, pen.rect(xl - 0.4, 6.9, xl + 1.8, 8.5)));
            pen.text(xl2 + 0.45, 5.5, Align2::LEFT_CENTER, &label(P::Reset2), fs);
            areas.push((P::Reset2, pen.rect(xl2 - 0.4, 4.6, xl2 + 1.8, 6.4)));
        }
    }

    // Secondary: dot at the top, rectifier D1 into the node, freewheeling diode D2 to the return rail, L, C, terminals.
    let xw = xk + 0.85;
    let (xd0, xd1, xn) = (xw + 0.9, xw + 2.3, xw + 3.0);
    let (xl0, xl1) = (xn + 0.8, xn + 2.8);
    let xo = xn + 4.0;
    let xt = xo + 1.7;
    pen.wire(&[(xw, sy0), (xw, T), (xd0, T)]);
    pen.coil(xw, sy0, sy1, -1.0, winding_colour(1));
    pen.dot(xw - 0.45, sy0 + 0.05);
    pen.diode(xd0, xd1, T);
    pen.text((xd0 + xd1) / 2.0, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Rectifier), fs);
    areas.push((P::Rectifier, pen.rect(xd0, T - 1.6, xd1, T + 0.4)));
    pen.wire(&[(xd1, T), (xn, T)]);
    pen.dot(xn, T);
    pen.wire(&[(xn, T), (xl0, T)]);
    pen.coil_h(xl0, xl1, T, -1.0);
    pen.text((xl0 + xl1) / 2.0, T - 0.5, Align2::CENTER_BOTTOM, &label(P::Inductor), fs);
    areas.push((P::Inductor, pen.rect(xl0 - 0.2, T - 1.6, xl1 + 0.2, T + 0.4)));
    pen.wire(&[(xl1, T), (xt - 0.12, T)]);
    pen.dot(xo, T);
    let ymid = (T + y2) / 2.0;
    pen.diode_dir((xn, y2), (xn, T));
    pen.dot(xn, y2);
    pen.text(xn + 0.5, ymid, Align2::LEFT_CENTER, &label(P::Freewheel), fs);
    areas.push((P::Freewheel, pen.rect(xn - 0.4, T + 0.5, xn + 2.2, y2)));
    pen.wire(&[(xw, sy1), (xw, y2), (xt - 0.12, y2)]);
    pen.dot(xo, y2);
    pen.cap(xo, T, y2);
    pen.text(xo + 0.45, ymid + 0.5, Align2::LEFT_CENTER, &label(P::OutputCap), fs);
    areas.push((P::OutputCap, pen.rect(xo - 0.4, ymid - 0.3, xo + 1.9, ymid + 1.3)));
    pen.terminal(xt, T);
    pen.terminal(xt, y2);
    pen.text(xt + 0.35, T, Align2::LEFT_CENTER, "+", fs);
    pen.text(xt + 0.35, y2, Align2::LEFT_CENTER, "−", fs);
    pen.text(xt + 0.4, ymid - 0.8, Align2::LEFT_CENTER, &label(P::Output), fs);
    areas.push((P::Output, pen.rect(xt - 0.3, T - 0.4, w, y2 + 0.4)));

    // The transformer's label sits above the core (single-switch, active clamp) or above it too (two-switch, beside the Q1 column).
    if two {
        pen.text(xk + 0.2, core0 - 0.1, Align2::CENTER_BOTTOM, &label(P::Transformer), fs);
    } else {
        pen.text(xk, xt_label, Align2::CENTER_BOTTOM, &label(P::Transformer), fs);
    }
    areas.push((P::Transformer, pen.rect(sec_left, core0 - if two { 0.2 } else { 1.7 }, xw + 0.3, core1)));

    // Hover: highlight the part under the pointer and describe it below the drawing.
    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the operating point (the sliders below).".to_string(), |(p, _)| info(*p));
    ui.add_sized([w * u, 0.0], egui::Label::new(text).wrap());
}

// ---- Bridge converters (push-pull, half, full and phase-shifted full bridge; three secondaries) ----

/// Which primary to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrVariant {
    PushPull,
    Half,
    Full,
    /// The full bridge with the series inductance Lk.
    Phase,
}

/// Which secondary to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrSec {
    CenterTap,
    FullBridge,
    Doubler,
}

/// The parts of a bridge stage a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrPart {
    Source,
    InputCap,
    /// Main switch k (Q1.. in the drawing's order).
    Switch(usize),
    /// Half bridge: the two split capacitors.
    SplitCap,
    /// Full bridge: the series blocking capacitor.
    BlockCap,
    /// Phase-shifted bridge: the series (leakage) inductance.
    Lk,
    Transformer,
    /// Rectifier diode k (D1..).
    Rect(usize),
    /// Output inductor k (the current doubler has two).
    Inductor(usize),
    OutputCap,
    Output,
}

impl Pen<'_> {
    /// A capacitor in a horizontal wire from (x0, y) to (x1, y), plates in the middle.
    fn cap_h(&self, x0: f32, x1: f32, y: f32) {
        let m = (x0 + x1) / 2.0;
        self.wire(&[(x0, y), (m - 0.12, y)]);
        self.wire(&[(m + 0.12, y), (x1, y)]);
        self.wire(&[(m - 0.12, y - 0.3), (m - 0.12, y + 0.3)]);
        self.wire(&[(m + 0.12, y - 0.3), (m + 0.12, y + 0.3)]);
    }
}

/// Tab 2 for the bridge family. Only the first part of each group (Q1, D1, L1) carries the full rating on its label;
/// the others show their name, and every part describes itself while pointed at.
pub fn bridge(
    ui: &mut egui::Ui,
    variant: BrVariant,
    sec: BrSec,
    block_cap: bool,
    label: impl Fn(BrPart) -> String,
    info: impl Fn(BrPart) -> String,
) {
    use BrPart as P;
    const T: f32 = 2.0; // top rail (secondary and the bridges' input)
    let (xs, xc) = if variant == BrVariant::PushPull { (2.8, 4.2) } else { (2.2, 3.6) };
    let fs = 0.4;

    // Heights per variant and secondary.
    let b_in: f32 = if variant == BrVariant::PushPull { 9.2 } else { 7.6 };
    let y2 = match sec {
        BrSec::CenterTap => 9.0,
        BrSec::FullBridge | BrSec::Doubler => 8.4,
    };
    // The core's x position per variant.
    let xk = match variant {
        BrVariant::PushPull => 8.45,
        BrVariant::Half => 13.45,
        BrVariant::Full | BrVariant::Phase => 15.45,
    };
    let xw = xk + 0.85;
    let xin = match sec {
        // x where the output's top rail leaves the rectifier, and the width of the secondary to it.
        BrSec::CenterTap => xw + 3.2,
        BrSec::FullBridge => xw + 3.8,
        BrSec::Doubler => xw + 5.7,
    };
    let has_l = sec != BrSec::Doubler;
    let (xl0, xo) = if has_l { (xin + 1.0, xin + 1.0 + 2.0 + 1.2) } else { (xin, xin + 1.6) };
    let xt = xo + 2.5;
    let w = xt + 2.8;
    let h = b_in.max(y2) + 0.7;
    let u = (ui.available_width() / w).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(w * u, h * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let mut areas: Vec<(P, Rect)> = Vec::new();

    // ---- Primary side ----
    let (core0, core1, xp_left);
    match variant {
        BrVariant::PushPull => {
            // Centre tap to the input +; each end through its switch to the 0 V rail on the left.
            let xp = 7.6;
            xp_left = xp - 3.0;
            let (ytap, r0) = (5.2, 0.5);
            let bot = 9.2;
            pen.wire(&[(xs, 6.0), (xs, ytap), (xp, ytap)]);
            pen.dot(xc, ytap);
            pen.dot(xp, ytap);
            painter.circle(pen.p(xs, 6.6), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
            pen.text(xs, 6.32, Align2::CENTER_CENTER, "+", fs);
            pen.text(xs, 6.88, Align2::CENTER_CENTER, "−", fs);
            pen.wire(&[(xs, 7.2), (xs, bot), (xc, bot)]);
            pen.dot(xs, bot);
            pen.text(xs - 0.8, 6.6, Align2::RIGHT_CENTER, &label(P::Source), fs);
            areas.push((P::Source, pen.rect(0.0, 5.8, xs + 0.7, 7.4)));
            pen.cap(xc, ytap, bot);
            pen.dot(xc, bot);
            pen.text(xc + 0.45, 6.6, Align2::LEFT_CENTER, &label(P::InputCap), fs);
            areas.push((P::InputCap, pen.rect(xc - 0.4, 6.0, xc + 1.9, 7.3)));
            // The 0 V rail: down the left of the drawing, through both sources.
            pen.wire(&[(xp, 1.5), (r0, 1.5), (r0, bot), (xs, bot)]);
            pen.wire(&[(xc, bot), (xp, bot)]);
            pen.dot(r0, bot);
            pen.wire(&[(xp, 8.4), (xp, bot)]);
            pen.dot(xp, bot);
            // Q1 above the upper half, Q2 below the lower one.
            pen.fet((xp, 2.4), (0.0, -1.0), (-1.0, 0.0));
            pen.wire(&[(xp, 2.0), (xp, 1.5)]);
            pen.wire(&[(xp, 2.8), (xp, 3.2)]);
            pen.fet((xp, 8.0), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xp, 7.2), (xp, 7.6)]);
            pen.text(xp - 1.4, 2.4, Align2::RIGHT_CENTER, &label(P::Switch(0)), fs);
            pen.text(xp - 1.4, 8.0, Align2::RIGHT_CENTER, &label(P::Switch(1)), fs);
            areas.push((P::Switch(0), pen.rect(xp - 3.2, 1.6, xp + 0.8, 3.2)));
            areas.push((P::Switch(1), pen.rect(xp - 3.2, 7.2, xp + 0.8, 8.8)));
            // The two half-windings.
            pen.coil(xp, 3.2, 5.2, 1.0, winding_colour(0));
            pen.coil(xp, 5.2, 7.2, 1.0, winding_colour(0));
            pen.dot(xp + 0.45, 3.25);
            pen.dot(xp + 0.45, 7.15);
            core0 = 3.0;
            core1 = 7.4;
        }
        BrVariant::Half => {
            let (xa, xb, xp) = (7.4, 10.0, 12.6);
            xp_left = xa;
            let b = b_in;
            let mid = (T + b) / 2.0;
            areas.push((P::Source, input_pair(&pen, xs, xc, T, b, mid, &label, &painter, u)));
            pen.text(xc + 0.45, 4.6, Align2::LEFT_CENTER, &label(P::InputCap), fs);
            areas.push((P::InputCap, pen.rect(xc - 0.4, 4.0, xc + 1.9, 5.2)));
            pen.wire(&[(xc, T), (xb, T)]);
            pen.wire(&[(xc, b), (xb, b)]);
            // Switch leg: Q1, mid-point, Q2.
            let ysw = 4.4;
            pen.wire(&[(xa, T), (xa, 2.8)]);
            pen.dot(xa, T);
            pen.fet((xa, 3.2), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xa, 3.6), (xa, 5.4)]);
            pen.dot(xa, ysw);
            pen.fet((xa, 5.8), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xa, 6.2), (xa, b)]);
            pen.dot(xa, b);
            pen.text(xa - 1.4, 3.2, Align2::RIGHT_CENTER, &label(P::Switch(0)), fs);
            pen.text(xa - 1.4, 5.8, Align2::RIGHT_CENTER, &label(P::Switch(1)), fs);
            areas.push((P::Switch(0), pen.rect(xa - 3.2, 2.4, xa + 0.8, 4.0)));
            areas.push((P::Switch(1), pen.rect(xa - 3.2, 5.0, xa + 0.8, 6.6)));
            // Capacitor leg, with the mid-point CM.
            pen.dot(xb, T);
            pen.dot(xb, b);
            pen.cap(xb, T, 3.8);
            pen.wire(&[(xb, 3.8), (xb, 5.8)]);
            pen.cap(xb, 5.8, b);
            pen.dot(xb, 5.5);
            pen.text(xb + 0.45, 2.9, Align2::LEFT_CENTER, &label(P::SplitCap), fs);
            areas.push((P::SplitCap, pen.rect(xb - 0.5, 2.0, xb + 2.2, 3.8)));
            // Primary between the switch mid-point (crossing the capacitor leg) and CM.
            pen.wire(&[(xa, ysw), (xp, ysw)]);
            pen.coil(xp, ysw, 6.4, 1.0, winding_colour(0));
            pen.dot(xp + 0.45, ysw + 0.05);
            pen.wire(&[(xb, 5.5), (xb + 1.2, 5.5), (xb + 1.2, 6.4), (xp, 6.4)]);
            core0 = 4.2;
            core1 = 6.6;
        }
        BrVariant::Full | BrVariant::Phase => {
            let (xa, xb, xp) = (7.4, 10.6, 14.6);
            xp_left = xa;
            let b = b_in;
            let mid = (T + b) / 2.0;
            areas.push((P::Source, input_pair(&pen, xs, xc, T, b, mid, &label, &painter, u)));
            pen.text(xc + 0.45, 4.6, Align2::LEFT_CENTER, &label(P::InputCap), fs);
            areas.push((P::InputCap, pen.rect(xc - 0.4, 4.0, xc + 1.9, 5.2)));
            pen.wire(&[(xc, T), (xb, T)]);
            pen.wire(&[(xc, b), (xb, b)]);
            // Leg A (Q1 above Q2) and leg B (Q3 above Q4).
            for (x, ysw, k) in [(xa, 4.3, 0usize), (xb, 5.3, 2usize)] {
                pen.wire(&[(x, T), (x, 2.8)]);
                pen.dot(x, T);
                pen.fet((x, 3.2), (0.0, 1.0), (-1.0, 0.0));
                pen.wire(&[(x, 3.6), (x, 5.5)]);
                pen.dot(x, ysw);
                pen.fet((x, 5.9), (0.0, 1.0), (-1.0, 0.0));
                pen.wire(&[(x, 6.3), (x, b)]);
                pen.dot(x, b);
                pen.text(x - 1.4, 3.2, Align2::RIGHT_CENTER, &label(P::Switch(k)), fs);
                pen.text(x - 1.4, 5.9, Align2::RIGHT_CENTER, &label(P::Switch(k + 1)), fs);
                areas.push((P::Switch(k), pen.rect(x - 3.2, 2.4, x + 0.8, 4.0)));
                areas.push((P::Switch(k + 1), pen.rect(x - 3.2, 5.1, x + 0.8, 6.7)));
            }
            // Primary between the two mid-points: A's wire crosses leg B, with Lk or the blocking capacitor in it.
            let ya = 4.3;
            if variant == BrVariant::Phase {
                pen.wire(&[(xa, ya), (xb + 1.0, ya)]);
                pen.coil_h(xb + 1.0, xb + 3.0, ya, -1.0);
                pen.wire(&[(xb + 3.0, ya), (xp, ya)]);
                pen.text(xb + 2.0, ya - 0.45, Align2::CENTER_BOTTOM, &label(P::Lk), fs);
                areas.push((P::Lk, pen.rect(xb + 0.8, ya - 1.5, xb + 3.2, ya + 0.3)));
            } else if block_cap {
                pen.wire(&[(xa, ya), (xp, ya)]);
                // The capacitor sits in the wire between the legs and the winding.
                pen.cap_h(xb + 1.6, xb + 2.4, ya);
                pen.text(xb + 2.0, ya - 0.45, Align2::CENTER_BOTTOM, &label(P::BlockCap), fs);
                areas.push((P::BlockCap, pen.rect(xb + 0.8, ya - 1.5, xb + 3.2, ya + 0.5)));
            } else {
                pen.wire(&[(xa, ya), (xp, ya)]);
            }
            pen.coil(xp, ya, 6.3, 1.0, winding_colour(0));
            pen.dot(xp + 0.45, ya + 0.05);
            pen.wire(&[(xb, 5.3), (xb + 0.9, 5.3), (xb + 0.9, 6.3), (xp, 6.3)]);
            core0 = 4.1;
            core1 = 6.5;
        }
    }
    for dx in [-0.1, 0.1] {
        pen.wire(&[(xk + dx, core0), (xk + dx, core1)]);
    }
    if variant == BrVariant::PushPull {
        pen.text(xk + 0.1, core1 + 0.1, Align2::CENTER_TOP, &label(P::Transformer), fs);
    } else {
        pen.text(xk - 0.1, 2.8, Align2::CENTER_BOTTOM, &label(P::Transformer), fs);
    }
    areas.push((P::Transformer, pen.rect(xk - 1.1, if variant == BrVariant::PushPull { 2.9 } else { 2.0 }, xw + 0.3, core1 + 1.0)));
    let _ = xp_left;

    // ---- Secondary ----
    match sec {
        BrSec::CenterTap => {
            let (xd0, xd1) = (xw + 1.0, xw + 2.4);
            pen.coil(xw, 3.0, 5.0, -1.0, winding_colour(1));
            pen.coil(xw, 5.0, 7.0, -1.0, winding_colour(1));
            pen.dot(xw - 0.45, 3.05);
            pen.dot(xw - 0.45, 6.95);
            pen.wire(&[(xw, 3.0), (xw, T), (xd0, T)]);
            pen.diode(xd0, xd1, T);
            pen.wire(&[(xd1, T), (xin, T)]);
            pen.dot(xin, T);
            pen.wire(&[(xw, 7.0), (xd0, 7.0)]);
            pen.diode(xd0, xd1, 7.0);
            pen.wire(&[(xd1, 7.0), (xin, 7.0), (xin, T)]);
            pen.text((xd0 + xd1) / 2.0, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Rect(0)), fs);
            pen.text((xd0 + xd1) / 2.0, 6.55, Align2::CENTER_BOTTOM, &label(P::Rect(1)), fs);
            areas.push((P::Rect(0), pen.rect(xd0, T - 1.6, xd1, T + 0.4)));
            areas.push((P::Rect(1), pen.rect(xd0, 6.0, xd1, 7.4)));
            // Tap to the output's return rail, crossing the lower diode's wire.
            pen.wire(&[(xw, 5.0), (xw + 0.5, 5.0), (xw + 0.5, y2)]);
        }
        BrSec::FullBridge => {
            let (xa, xb) = (xw + 1.4, xin);
            pen.coil(xw, 4.0, 7.4, -1.0, winding_colour(1));
            pen.dot(xw - 0.55, 4.05);
            pen.wire(&[(xw, 4.0), (xa, 4.0)]);
            pen.dot(xa, 4.0);
            pen.wire(&[(xw, 7.4), (xb, 7.4)]);
            pen.dot(xb, 7.4);
            pen.diode_dir((xa, 4.0), (xa, T));
            pen.diode_dir((xa, y2), (xa, 4.0));
            pen.diode_dir((xb, 7.4), (xb, T));
            pen.diode_dir((xb, y2), (xb, 7.4));
            pen.wire(&[(xa, T), (xb, T)]);
            pen.dot(xa, T);
            pen.dot(xb, T);
            pen.dot(xa, y2);
            pen.dot(xb, y2);
            pen.text(xa, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Rect(0)), fs);
            pen.text(xa + 0.4, 6.2, Align2::LEFT_CENTER, &label(P::Rect(1)), fs);
            pen.text(xb + 0.4, 4.7, Align2::LEFT_CENTER, &label(P::Rect(2)), fs);
            pen.text(xb + 0.4, 7.9, Align2::LEFT_CENTER, &label(P::Rect(3)), fs);
            areas.push((P::Rect(0), pen.rect(xa - 0.6, T - 1.6, xa + 0.6, 3.6)));
            areas.push((P::Rect(1), pen.rect(xa - 0.4, 5.4, xa + 1.5, 7.0)));
            areas.push((P::Rect(2), pen.rect(xb - 0.4, 4.2, xb + 1.5, 5.2)));
            areas.push((P::Rect(3), pen.rect(xb - 0.4, 7.5, xb + 1.5, 8.3)));
        }
        BrSec::Doubler => {
            let (xa, xb) = (xw + 0.9, xw + 1.9);
            let xl1 = xb + 0.9;
            pen.coil(xw, 3.0, 6.2, -1.0, winding_colour(1));
            pen.dot(xw - 0.55, 3.05);
            // Top lead along the output's top rail through L1; the lower lead through L2 and up to the join.
            pen.wire(&[(xw, 3.0), (xw, T), (xl1, T)]);
            pen.dot(xa, T);
            pen.coil_h(xl1, xl1 + 2.0, T, -1.0);
            pen.wire(&[(xl1 + 2.0, T), (xin, T)]);
            pen.wire(&[(xw, 6.2), (xl1, 6.2)]);
            pen.dot(xb, 6.2);
            pen.coil_h(xl1, xl1 + 2.0, 6.2, 1.0);
            pen.wire(&[(xl1 + 2.0, 6.2), (xin, 6.2), (xin, T)]);
            pen.dot(xin, T);
            pen.diode_dir((xa, y2), (xa, T));
            pen.diode_dir((xb, y2), (xb, 6.2));
            pen.dot(xa, y2);
            pen.dot(xb, y2);
            pen.text(xa + 0.4, 4.3, Align2::LEFT_CENTER, &label(P::Rect(0)), fs);
            pen.text(xb + 0.4, 7.3, Align2::LEFT_CENTER, &label(P::Rect(1)), fs);
            pen.text(xl1 + 1.0, T - 0.5, Align2::CENTER_BOTTOM, &label(P::Inductor(0)), fs);
            pen.text(xl1 + 1.0, 6.8, Align2::CENTER_TOP, &label(P::Inductor(1)), fs);
            areas.push((P::Rect(0), pen.rect(xa - 0.4, 3.0, xa + 2.3, 5.4)));
            areas.push((P::Rect(1), pen.rect(xb - 0.3, 6.9, xb + 1.6, 7.7)));
            areas.push((P::Inductor(0), pen.rect(xl1 - 0.2, T - 1.6, xl1 + 2.2, T + 0.4)));
            areas.push((P::Inductor(1), pen.rect(xl1 - 0.2, 6.3, xl1 + 2.2, 7.2)));
        }
    }

    // ---- Output stage: inductor (not the doubler), capacitor, terminals, return rail ----
    if has_l {
        pen.wire(&[(xin, T), (xl0, T)]);
        pen.coil_h(xl0, xl0 + 2.0, T, -1.0);
        pen.text(xl0 + 1.0, T - 0.5, Align2::CENTER_BOTTOM, &label(P::Inductor(0)), fs);
        areas.push((P::Inductor(0), pen.rect(xl0 - 0.2, T - 1.6, xl0 + 2.2, T + 0.4)));
        pen.wire(&[(xl0 + 2.0, T), (xt - 0.12, T)]);
    } else {
        pen.wire(&[(xin, T), (xt - 0.12, T)]);
    }
    pen.dot(xo, T);
    pen.dot(xo, y2);
    pen.cap(xo, T, y2);
    let ymid = (T + y2) / 2.0;
    pen.text(xo + 0.45, ymid, Align2::LEFT_CENTER, &label(P::OutputCap), fs);
    areas.push((P::OutputCap, pen.rect(xo - 0.4, ymid - 0.7, xo + 2.0, ymid + 0.7)));
    // The return rail: from the first return connection to the terminal.
    let ret0 = match sec {
        BrSec::CenterTap => xw + 0.5,
        BrSec::FullBridge => xw + 1.4,
        BrSec::Doubler => xw + 0.9,
    };
    pen.wire(&[(ret0, y2), (xt - 0.12, y2)]);
    if sec == BrSec::CenterTap {
        pen.dot(ret0, 5.0);
    }
    pen.terminal(xt, T);
    pen.terminal(xt, y2);
    pen.text(xt + 0.35, T, Align2::LEFT_CENTER, "+", fs);
    pen.text(xt + 0.35, y2, Align2::LEFT_CENTER, "−", fs);
    pen.text(xt + 0.4, ymid - 0.4, Align2::LEFT_CENTER, &label(P::Output), fs);
    areas.push((P::Output, pen.rect(xt - 0.3, T - 0.4, w, y2 + 0.4)));

    // Hover: highlight the part under the pointer and describe it below the drawing.
    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the operating point (the sliders below).".to_string(), |(p, _)| info(*p));
    ui.add_sized([w * u, 0.0], egui::Label::new(text).wrap());
}

/// The input source (circle with its label) between two rails, shared by the half and full bridge; returns its hover area.
#[allow(clippy::too_many_arguments)]
fn input_pair(pen: &Pen, xs: f32, xc: f32, t: f32, b: f32, mid: f32, label: &impl Fn(BrPart) -> String, painter: &egui::Painter, u: f32) -> Rect {
    let fs = 0.4;
    pen.wire(&[(xc, t), (xs, t), (xs, mid - 0.6)]);
    pen.wire(&[(xs, mid + 0.6), (xs, b), (xc, b)]);
    painter.circle(pen.p(xs, mid), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(xs, mid - 0.28, Align2::CENTER_CENTER, "+", fs);
    pen.text(xs, mid + 0.28, Align2::CENTER_CENTER, "−", fs);
    pen.text(xs - 0.8, mid, Align2::RIGHT_CENTER, &label(BrPart::Source), fs);
    pen.cap(xc, t, b);
    pen.dot(xc, t);
    pen.dot(xc, b);
    pen.rect(0.0, mid - 0.9, xs + 0.7, mid + 0.9)
}

// ---- LLC resonant converters (half and full bridge, centre-tap or full-bridge rectifier) ----

/// The parts of an LLC stage a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlcPart {
    Source,
    InputCap,
    Switch(usize),
    /// Resonant capacitor Cr.
    Cr,
    /// Resonant inductor Lr (the leakage, or a separate part).
    Lr,
    /// Magnetising inductance Lm, across the primary.
    Lm,
    Transformer,
    Rect(usize),
    OutputCap,
    Output,
}

/// Tab 2 for the LLC family. The tank is Cr and Lr in series with the primary, and Lm across the primary; the rectifier
/// feeds the output capacitor directly. Only the first switch and diode carry the full rating on their labels.
pub fn llc(ui: &mut egui::Ui, full: bool, center_tap: bool, label: impl Fn(LlcPart) -> String, info: impl Fn(LlcPart) -> String) {
    use LlcPart as P;
    const T: f32 = 2.0;
    let (xs, xc) = (2.2, 3.6);
    let fs = 0.4;
    let b = 7.6;
    let y2: f32 = if center_tap { 9.0 } else { 8.4 };
    let (xa, xb) = (7.4, 10.6);
    // Tank: Cr and Lr in the wire to the primary, Lm across it.
    let xcr = if full { xb + 1.0 } else { xa + 1.2 };
    let xlr = xcr + 2.0;
    let xm = xlr + 2.8;
    let xp = xm + 1.2;
    let xk = xp + 0.85;
    let xw = xk + 0.85;
    let xin = if center_tap { xw + 3.2 } else { xw + 3.8 };
    let xo = xin + 1.6;
    let xt = xo + 2.5;
    let w = xt + 2.8;
    let h = (if full { 8.5_f32 } else { b }).max(y2) + 0.7;
    let u = (ui.available_width() / w).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(w * u, h * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let mut areas: Vec<(P, Rect)> = Vec::new();
    let mid = (T + b) / 2.0;

    // Input source and capacitor.
    pen.wire(&[(xc, T), (xs, T), (xs, mid - 0.6)]);
    pen.wire(&[(xs, mid + 0.6), (xs, b), (xc, b)]);
    painter.circle(pen.p(xs, mid), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(xs, mid - 0.28, Align2::CENTER_CENTER, "+", fs);
    pen.text(xs, mid + 0.28, Align2::CENTER_CENTER, "−", fs);
    pen.text(xs - 0.8, mid, Align2::RIGHT_CENTER, &label(P::Source), fs);
    areas.push((P::Source, pen.rect(0.0, mid - 0.9, xs + 0.7, mid + 0.9)));
    pen.cap(xc, T, b);
    pen.dot(xc, T);
    pen.dot(xc, b);
    pen.text(xc + 0.45, 4.6, Align2::LEFT_CENTER, &label(P::InputCap), fs);
    areas.push((P::InputCap, pen.rect(xc - 0.4, 4.0, xc + 1.9, 5.2)));
    let xlast = if full { xb } else { xa };
    pen.wire(&[(xc, T), (xlast, T)]);
    pen.wire(&[(xc, b), (xlast, b)]);

    // The bridge legs.
    let legs: Vec<(f32, f32, usize)> = if full { vec![(xa, 4.3, 0), (xb, 5.3, 2)] } else { vec![(xa, 4.4, 0)] };
    for &(x, ysw, k) in &legs {
        let (q2c, q2d) = if full { (5.9, 5.5) } else { (5.8, 5.4) };
        pen.wire(&[(x, T), (x, 2.8)]);
        pen.dot(x, T);
        pen.fet((x, 3.2), (0.0, 1.0), (-1.0, 0.0));
        pen.wire(&[(x, 3.6), (x, q2d)]);
        pen.dot(x, ysw);
        pen.fet((x, q2c), (0.0, 1.0), (-1.0, 0.0));
        pen.wire(&[(x, q2c + 0.4), (x, b)]);
        pen.dot(x, b);
        pen.text(x - 1.4, 3.2, Align2::RIGHT_CENTER, &label(P::Switch(k)), fs);
        pen.text(x - 1.4, q2c, Align2::RIGHT_CENTER, &label(P::Switch(k + 1)), fs);
        areas.push((P::Switch(k), pen.rect(x - 3.2, 2.4, x + 0.8, 4.0)));
        areas.push((P::Switch(k + 1), pen.rect(x - 3.2, q2c - 0.8, x + 0.8, q2c + 0.8)));
    }
    let ytank = legs[0].1;
    // From the first mid-point through Cr and Lr to the node where Lm and the primary start.
    pen.wire(&[(xa, ytank), (xcr, ytank)]);
    pen.cap_h(xcr, xcr + 0.8, ytank);
    pen.wire(&[(xcr + 0.8, ytank), (xlr, ytank)]);
    pen.coil_h(xlr, xlr + 2.0, ytank, -1.0);
    pen.wire(&[(xlr + 2.0, ytank), (xp, ytank)]);
    pen.text(xcr + 0.4, ytank - 0.45, Align2::CENTER_BOTTOM, &label(P::Cr), fs);
    pen.text(xlr + 1.0, ytank - 0.5, Align2::CENTER_BOTTOM, &label(P::Lr), fs);
    areas.push((P::Cr, pen.rect(xcr - 0.6, ytank - 1.6, xcr + 1.4, ytank + 0.4)));
    areas.push((P::Lr, pen.rect(xlr - 0.2, ytank - 1.6, xlr + 2.2, ytank + 0.4)));
    // Lm and the primary, side by side, from the tank wire down to the return.
    let yret = if full { 7.9 } else { b };
    pen.dot(xm, ytank);
    pen.wire(&[(xm, ytank), (xm, 5.0)]);
    pen.coil(xm, 5.0, 7.0, 1.0, Color32::from_rgb(150, 150, 150));
    pen.wire(&[(xm, 7.0), (xm, yret)]);
    pen.wire(&[(xp, ytank), (xp, 5.0)]);
    pen.coil(xp, 5.0, 7.0, 1.0, winding_colour(0));
    pen.dot(xp + 0.45, 5.05);
    pen.wire(&[(xp, 7.0), (xp, yret)]);
    pen.dot(xm, yret);
    pen.text(xm - 0.4, 6.0, Align2::RIGHT_CENTER, &label(P::Lm), fs);
    areas.push((P::Lm, pen.rect(xm - 2.6, 5.0, xm + 0.5, 7.0)));
    if full {
        pen.wire(&[(xb, 5.3), (xb + 0.9, 5.3), (xb + 0.9, yret), (xm, yret)]);
        pen.wire(&[(xm, yret), (xp, yret)]);
    } else {
        pen.wire(&[(xa, b), (xp, b)]);
    }
    for dx in [-0.1, 0.1] {
        pen.wire(&[(xk + dx, 4.8), (xk + dx, 7.2)]);
    }
    pen.text(xk - 0.1, 2.8, Align2::CENTER_BOTTOM, &label(P::Transformer), fs);
    areas.push((P::Transformer, pen.rect(xp - 0.3, 2.0, xw + 0.3, 7.2)));

    // Secondary: two diodes on a centre tap, or a four-diode bridge, straight into the output capacitor.
    if center_tap {
        let (xd0, xd1) = (xw + 1.0, xw + 2.4);
        pen.coil(xw, 3.0, 5.0, -1.0, winding_colour(1));
        pen.coil(xw, 5.0, 7.0, -1.0, winding_colour(1));
        pen.dot(xw - 0.45, 3.05);
        pen.dot(xw - 0.45, 6.95);
        pen.wire(&[(xw, 3.0), (xw, T), (xd0, T)]);
        pen.diode(xd0, xd1, T);
        pen.wire(&[(xd1, T), (xin, T)]);
        pen.dot(xin, T);
        pen.wire(&[(xw, 7.0), (xd0, 7.0)]);
        pen.diode(xd0, xd1, 7.0);
        pen.wire(&[(xd1, 7.0), (xin, 7.0), (xin, T)]);
        pen.text((xd0 + xd1) / 2.0, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Rect(0)), fs);
        pen.text((xd0 + xd1) / 2.0, 6.55, Align2::CENTER_BOTTOM, &label(P::Rect(1)), fs);
        areas.push((P::Rect(0), pen.rect(xd0, T - 1.6, xd1, T + 0.4)));
        areas.push((P::Rect(1), pen.rect(xd0, 6.0, xd1, 7.4)));
        pen.wire(&[(xw, 5.0), (xw + 0.5, 5.0), (xw + 0.5, y2)]);
        pen.dot(xw + 0.5, 5.0);
    } else {
        let (xa2, xb2) = (xw + 1.4, xin);
        pen.coil(xw, 4.0, 7.4, -1.0, winding_colour(1));
        pen.dot(xw - 0.55, 4.05);
        pen.wire(&[(xw, 4.0), (xa2, 4.0)]);
        pen.dot(xa2, 4.0);
        pen.wire(&[(xw, 7.4), (xb2, 7.4)]);
        pen.dot(xb2, 7.4);
        pen.diode_dir((xa2, 4.0), (xa2, T));
        pen.diode_dir((xa2, y2), (xa2, 4.0));
        pen.diode_dir((xb2, 7.4), (xb2, T));
        pen.diode_dir((xb2, y2), (xb2, 7.4));
        pen.wire(&[(xa2, T), (xb2, T)]);
        pen.dot(xa2, T);
        pen.dot(xb2, T);
        pen.dot(xa2, y2);
        pen.dot(xb2, y2);
        pen.text(xa2, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Rect(0)), fs);
        pen.text(xa2 + 0.4, 6.2, Align2::LEFT_CENTER, &label(P::Rect(1)), fs);
        pen.text(xb2 + 0.4, 4.7, Align2::LEFT_CENTER, &label(P::Rect(2)), fs);
        pen.text(xb2 + 0.4, 7.9, Align2::LEFT_CENTER, &label(P::Rect(3)), fs);
        areas.push((P::Rect(0), pen.rect(xa2 - 0.6, T - 1.6, xa2 + 0.6, 3.6)));
        areas.push((P::Rect(1), pen.rect(xa2 - 0.4, 5.4, xa2 + 1.5, 7.0)));
        areas.push((P::Rect(2), pen.rect(xb2 - 0.4, 4.2, xb2 + 1.5, 5.2)));
        areas.push((P::Rect(3), pen.rect(xb2 - 0.4, 7.5, xb2 + 1.5, 8.3)));
    }
    // Output capacitor, terminals and the return rail.
    pen.wire(&[(xin, T), (xt - 0.12, T)]);
    pen.dot(xo, T);
    pen.dot(xo, y2);
    pen.cap(xo, T, y2);
    let ymid = (T + y2) / 2.0;
    pen.text(xo + 0.45, ymid, Align2::LEFT_CENTER, &label(P::OutputCap), fs);
    areas.push((P::OutputCap, pen.rect(xo - 0.4, ymid - 0.7, xo + 2.0, ymid + 0.7)));
    let ret0 = if center_tap { xw + 0.5 } else { xw + 1.4 };
    pen.wire(&[(ret0, y2), (xt - 0.12, y2)]);
    pen.terminal(xt, T);
    pen.terminal(xt, y2);
    pen.text(xt + 0.35, T, Align2::LEFT_CENTER, "+", fs);
    pen.text(xt + 0.35, y2, Align2::LEFT_CENTER, "−", fs);
    pen.text(xt + 0.4, ymid - 0.4, Align2::LEFT_CENTER, &label(P::Output), fs);
    areas.push((P::Output, pen.rect(xt - 0.3, T - 0.4, w, y2 + 0.4)));

    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the operating point (the sliders below).".to_string(), |(p, _)| info(*p));
    ui.add_sized([w * u, 0.0], egui::Label::new(text).wrap());
}

// ---- SEPIC, Ćuk and Zeta ----

/// Which converter of the SEPIC family to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SepKind {
    Sepic,
    Cuk,
    Zeta,
}

/// The parts of a SEPIC-family stage a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SepPart {
    Source,
    InputCap,
    L1,
    L2,
    /// The coupling capacitor.
    C1,
    Switch,
    Diode,
    OutputCap,
    Output,
}

/// Tab 2 for the SEPIC family: both inductors, the coupling capacitor C1, the switch and the diode, each with its rating
/// on the label; `coupled` marks the two windings with polarity dots (they share one core).
pub fn sepic(ui: &mut egui::Ui, kind: SepKind, coupled: bool, label: impl Fn(SepPart) -> String, info: impl Fn(SepPart) -> String) {
    use SepPart as P;
    const T: f32 = 2.0;
    const B: f32 = 7.4;
    let (xs, xc) = (2.2, 3.6);
    let fs = 0.4;
    let (xa, xb) = (8.2, 11.6);
    let xo = if kind == SepKind::Sepic { xb + 4.0 } else { xb + 4.6 };
    let xt = xo + 2.5;
    let w = xt + 2.8;
    let h = B + 0.7;
    let u = (ui.available_width() / w).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(w * u, h * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let mid = (T + B) / 2.0;
    let mut areas: Vec<(P, Rect)> = Vec::new();

    // Input.
    pen.wire(&[(xc, T), (xs, T), (xs, mid - 0.6)]);
    pen.wire(&[(xs, mid + 0.6), (xs, B), (xc, B)]);
    painter.circle(pen.p(xs, mid), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    pen.text(xs, mid - 0.28, Align2::CENTER_CENTER, "+", fs);
    pen.text(xs, mid + 0.28, Align2::CENTER_CENTER, "−", fs);
    pen.text(xs - 0.8, mid, Align2::RIGHT_CENTER, &label(P::Source), fs);
    areas.push((P::Source, pen.rect(0.0, mid - 0.9, xs + 0.7, mid + 0.9)));
    pen.cap(xc, T, B);
    pen.dot(xc, T);
    pen.dot(xc, B);
    pen.text(xc + 0.45, mid + 1.1, Align2::LEFT_CENTER, &label(P::InputCap), fs);
    areas.push((P::InputCap, pen.rect(xc - 0.4, mid + 0.4, xc + 2.2, mid + 1.8)));
    pen.wire(&[(xc, B), (xt - 0.12, B)]);

    // Left part: L1 and the switch.
    match kind {
        SepKind::Sepic | SepKind::Cuk => {
            pen.wire(&[(xc, T), (5.0, T)]);
            pen.coil_h(5.0, 7.0, T, -1.0);
            pen.wire(&[(7.0, T), (xa, T)]);
            pen.text(6.0, T - 0.5, Align2::CENTER_BOTTOM, &label(P::L1), fs);
            areas.push((P::L1, pen.rect(4.8, T - 1.6, 7.2, T + 0.4)));
            if coupled {
                pen.dot(5.1, T + 0.35);
            }
            // Q1 from the switch node to the bottom rail.
            pen.dot(xa, T);
            pen.wire(&[(xa, T), (xa, 4.3)]);
            pen.fet((xa, 4.7), (0.0, 1.0), (-1.0, 0.0));
            pen.wire(&[(xa, 5.1), (xa, B)]);
            pen.dot(xa, B);
            pen.text(xa - 1.4, 4.7, Align2::RIGHT_CENTER, "PWM", fs * 0.85);
            pen.text(xa + 0.45, 4.7, Align2::LEFT_CENTER, &label(P::Switch), fs);
            areas.push((P::Switch, pen.rect(xa - 2.2, 3.7, xa + 2.2, 5.8)));
        }
        SepKind::Zeta => {
            // Q1 in series with the source, L1 from the switch node to the bottom rail.
            let xq = 6.0;
            pen.wire(&[(xc, T), (xq - 0.4, T)]);
            pen.fet((xq, T), (1.0, 0.0), (0.0, 1.0));
            pen.wire(&[(xq + 0.4, T), (xa, T)]);
            pen.text(xq, T - 0.5, Align2::CENTER_BOTTOM, &label(P::Switch), fs);
            pen.text(xq + 0.2, T + 1.5, Align2::LEFT_CENTER, "PWM", fs * 0.85);
            areas.push((P::Switch, pen.rect(xq - 0.7, T - 1.6, xq + 1.0, T + 2.2)));
            pen.dot(xa, T);
            pen.wire(&[(xa, T), (xa, 3.4)]);
            pen.coil(xa, 3.4, 5.6, 1.0, winding_colour(0));
            pen.wire(&[(xa, 5.6), (xa, B)]);
            pen.dot(xa, B);
            pen.text(xa + 0.55, 4.5, Align2::LEFT_CENTER, &label(P::L1), fs);
            areas.push((P::L1, pen.rect(xa - 0.4, 3.2, xa + 2.4, 5.8)));
            if coupled {
                pen.dot(xa + 0.45, 3.45);
            }
        }
    }

    // C1 between the two nodes, on the top rail.
    pen.wire(&[(xa, T), (9.3, T)]);
    pen.cap_h(9.3, 10.1, T);
    pen.wire(&[(10.1, T), (xb, T)]);
    pen.text(9.7, T - 0.45, Align2::CENTER_BOTTOM, &label(P::C1), fs);
    areas.push((P::C1, pen.rect(8.8, T - 1.6, 10.6, T + 0.5)));
    pen.dot(xb, T);

    // Right part: L2, the diode and the output.
    match kind {
        SepKind::Sepic => {
            // L2 from the diode node to the bottom rail; the diode forward into the output.
            pen.wire(&[(xb, T), (xb, 3.0)]);
            pen.coil(xb, 3.0, 5.4, 1.0, winding_colour(1));
            pen.wire(&[(xb, 5.4), (xb, B)]);
            pen.dot(xb, B);
            pen.text(xb + 0.55, 4.2, Align2::LEFT_CENTER, &label(P::L2), fs);
            areas.push((P::L2, pen.rect(xb - 0.4, 2.8, xb + 2.4, 5.6)));
            if coupled {
                pen.dot(xb + 0.45, 3.05);
            }
            pen.wire(&[(xb, T), (xb + 0.8, T)]);
            pen.diode(xb + 0.8, xb + 2.2, T);
            pen.wire(&[(xb + 2.2, T), (xt - 0.12, T)]);
            pen.text(xb + 1.5, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Diode), fs);
            areas.push((P::Diode, pen.rect(xb + 0.7, T - 1.6, xb + 2.3, T + 0.4)));
        }
        SepKind::Cuk | SepKind::Zeta => {
            // The diode from the bottom rail up to the node; L2 along the top rail into the output.
            pen.diode_dir((xb, B), (xb, T));
            pen.dot(xb, B);
            pen.text(xb + 0.45, 4.7, Align2::LEFT_CENTER, &label(P::Diode), fs);
            areas.push((P::Diode, pen.rect(xb - 0.4, 3.6, xb + 2.0, 5.8)));
            pen.wire(&[(xb, T), (xb + 1.0, T)]);
            pen.coil_h(xb + 1.0, xb + 3.0, T, -1.0);
            pen.wire(&[(xb + 3.0, T), (xt - 0.12, T)]);
            pen.text(xb + 2.0, T - 0.5, Align2::CENTER_BOTTOM, &label(P::L2), fs);
            areas.push((P::L2, pen.rect(xb + 0.8, T - 1.6, xb + 3.2, T + 0.4)));
            if coupled {
                pen.dot(xb + 1.1, T + 0.35);
            }
        }
    }

    // Output capacitor and terminals (the Ćuk's output is inverted).
    pen.dot(xo, T);
    pen.dot(xo, B);
    pen.cap(xo, T, B);
    pen.text(xo + 0.45, mid + 0.5, Align2::LEFT_CENTER, &label(P::OutputCap), fs);
    areas.push((P::OutputCap, pen.rect(xo - 0.4, mid - 0.2, xo + 2.4, mid + 1.2)));
    pen.terminal(xt, T);
    pen.terminal(xt, B);
    let (top, bottom) = if kind == SepKind::Cuk { ("−", "+") } else { ("+", "−") };
    pen.text(xt + 0.35, T, Align2::LEFT_CENTER, top, fs);
    pen.text(xt + 0.35, B, Align2::LEFT_CENTER, bottom, fs);
    pen.text(xt + 0.4, mid - 0.8, Align2::LEFT_CENTER, &label(P::Output), fs);
    areas.push((P::Output, pen.rect(xt - 0.3, T - 0.4, w, B + 0.4)));

    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the operating point (the sliders below).".to_string(), |(p, _)| info(*p));
    ui.add_sized([w * u, 0.0], egui::Label::new(text).wrap());
}

// ---- Boost PFC ----

/// The parts of the boost PFC stage a caller can label and describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PfcPart {
    /// The AC line.
    Source,
    /// The four-diode input bridge.
    Bridge,
    Inductor,
    Switch,
    Diode,
    /// The bus capacitor.
    BusCap,
    Output,
}

/// Tab 2 for the boost PFC: line, input bridge, boost inductor, switch, boost diode and the bus capacitor, each rating on
/// its label (at the line voltage of the slider below) and in the hover text.
pub fn pfc(ui: &mut egui::Ui, label: impl Fn(PfcPart) -> String, info: impl Fn(PfcPart) -> String) {
    use PfcPart as P;
    const T: f32 = 2.0;
    const B: f32 = 7.4;
    let xs = 2.6;
    let fs = 0.4;
    let (xd, yd, hd) = (6.8, 4.7, 1.4); // bridge diamond: centre and half-size
    let (xa, xo) = (13.0, 16.6);
    let xt = xo + 2.5;
    let w = xt + 2.8;
    let h = 8.8;
    let u = (ui.available_width() / w).clamp(16.0, 32.0);
    let (resp, painter) = ui.allocate_painter(egui::vec2(w * u, h * u), egui::Sense::hover());
    let pen = Pen {
        painter: &painter,
        origin: resp.rect.min,
        u,
        stroke: Stroke::new(1.4, ui.visuals().text_color().gamma_multiply(0.8)),
        text: ui.visuals().text_color(),
    };
    let mid = (T + B) / 2.0;
    let mut areas: Vec<(P, Rect)> = Vec::new();

    // The AC line: a sine-marked source, one lead to each AC corner of the bridge.
    let (a1, a2) = ((xd - hd, yd), (xd + hd, yd));
    painter.circle(pen.p(xs, yd), 0.6 * u, Color32::TRANSPARENT, pen.stroke);
    let wave: Vec<(f32, f32)> = (0..=16).map(|k| {
        let t = k as f32 / 16.0;
        (xs - 0.35 + 0.7 * t, yd - 0.2 * (t * std::f32::consts::TAU).sin())
    }).collect();
    pen.wire(&wave);
    pen.text(xs - 0.8, yd, Align2::RIGHT_CENTER, &label(P::Source), fs);
    areas.push((P::Source, pen.rect(0.0, yd - 0.9, xs + 0.7, yd + 0.9)));
    pen.wire(&[(xs, yd - 0.6), (xs, 3.4), (4.4, 3.4), (4.4, yd), a1]);
    pen.wire(&[(xs, yd + 0.6), (xs, 8.2), (8.8, 8.2), (8.8, yd), a2]);

    // The bridge: A1 and A2 on the AC side, P (+) at the top, N (−) at the bottom.
    let (p, n) = ((xd, yd - hd), (xd, yd + hd));
    pen.diode_dir(a1, p);
    pen.diode_dir(a2, p);
    pen.diode_dir(n, a1);
    pen.diode_dir(n, a2);
    pen.dot(a1.0, a1.1);
    pen.dot(a2.0, a2.1);
    pen.text(xd - 0.3, 7.2, Align2::RIGHT_CENTER, &label(P::Bridge), fs);
    areas.push((P::Bridge, pen.rect(xd - 2.9, yd - hd - 0.3, xd + 1.9, 7.9)));

    // The rectified rails: + up to the top rail through L, − along the bottom (it crosses the lead to A2).
    pen.wire(&[p, (xd, T)]);
    pen.wire(&[(xd, T), (9.8, T)]);
    pen.coil_h(9.8, 11.8, T, -1.0);
    pen.wire(&[(11.8, T), (xa, T)]);
    pen.text(10.8, T - 0.5, Align2::CENTER_BOTTOM, &label(P::Inductor), fs);
    areas.push((P::Inductor, pen.rect(9.6, T - 1.6, 12.0, T + 0.4)));
    pen.wire(&[n, (xd, B), (xt - 0.12, B)]);

    // The switch from the boost node to the bottom rail.
    pen.dot(xa, T);
    pen.wire(&[(xa, T), (xa, 4.3)]);
    pen.fet((xa, 4.7), (0.0, 1.0), (-1.0, 0.0));
    pen.wire(&[(xa, 5.1), (xa, B)]);
    pen.dot(xa, B);
    pen.text(xa - 1.4, 4.7, Align2::RIGHT_CENTER, "PWM", fs * 0.85);
    pen.text(xa + 0.45, 4.7, Align2::LEFT_CENTER, &label(P::Switch), fs);
    areas.push((P::Switch, pen.rect(xa - 2.2, 3.7, xa + 2.2, 5.8)));

    // The boost diode into the bus.
    pen.wire(&[(xa, T), (xa + 0.8, T)]);
    pen.diode(xa + 0.8, xa + 2.2, T);
    pen.wire(&[(xa + 2.2, T), (xt - 0.12, T)]);
    pen.text(xa + 1.5, T - 0.45, Align2::CENTER_BOTTOM, &label(P::Diode), fs);
    areas.push((P::Diode, pen.rect(xa + 0.7, T - 1.6, xa + 2.3, T + 0.4)));

    // Bus capacitor and terminals.
    pen.dot(xo, T);
    pen.dot(xo, B);
    pen.cap(xo, T, B);
    pen.text(xo + 0.45, mid + 0.5, Align2::LEFT_CENTER, &label(P::BusCap), fs);
    areas.push((P::BusCap, pen.rect(xo - 0.4, mid - 0.2, xo + 2.4, mid + 1.2)));
    pen.terminal(xt, T);
    pen.terminal(xt, B);
    pen.text(xt + 0.35, T, Align2::LEFT_CENTER, "+", fs);
    pen.text(xt + 0.35, B, Align2::LEFT_CENTER, "−", fs);
    pen.text(xt + 0.4, mid - 0.8, Align2::LEFT_CENTER, &label(P::Output), fs);
    areas.push((P::Output, pen.rect(xt - 0.3, T - 0.4, w, B + 0.4)));

    let hovered = resp.hover_pos().and_then(|pos| areas.iter().find(|(_, r)| r.contains(pos)));
    if let Some((_, r)) = hovered {
        painter.rect_stroke(r.expand(2.0), 4.0, Stroke::new(1.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Outside);
    }
    let text = hovered.map_or("Point at a part to see its ratings at the line voltage below.".to_string(), |(p, _)| info(*p));
    ui.add_sized([w * u, 0.0], egui::Label::new(text).wrap());
}
