// SPDX-License-Identifier: GPL-3.0-or-later
//! The project-wide derating level (maintainer 2026-11-14: some projects require 80 % or even 60 %).
//!
//! Tab 1 has a selector: "As set on each tab" (the starting values stay), 90 / 80 / 70 / 60 % or a typed level. A
//! level is written into every derating box of the design (FET V_DS, diode V_RRM, capacitor voltage) when it is
//! chosen, and into the boxes of a part that is created later (the capacitor banks are made on the first visit of
//! tab 5). Any single box can still be changed on its own tab; the selector counts the boxes of the topology in use
//! that differ from the level.

use eframe::egui;
use opd_core::derating as dr;
use opd_core::topology::Family;

use crate::App;

/// Bits of `App::derating_seen`: the parts that already carry the project level.
const SLOT_COUNT: u32 = 13;

impl App {
    /// Make every part of the design carry the project level; parts already marked done are left alone (so a box
    /// edited on its tab stays). Called every frame; cheap once every slot is marked.
    pub(crate) fn conform_derating(&mut self) {
        let Some(d) = self.derating else { return };
        if self.derating_seen == (1 << SLOT_COUNT) - 1 && self.derating_rects == self.rects.len() {
            return;
        }
        let mut seen = self.derating_seen;
        macro_rules! slot {
            ($bit:expr, $part:expr) => {
                if seen & (1 << $bit) == 0 {
                    if let Some(x) = $part {
                        x.set_derating(d);
                        seen |= 1 << $bit;
                    }
                }
            };
        }
        slot!(0, self.ni_caps.as_mut());
        slot!(1, self.sepic_caps.as_mut());
        slot!(2, self.fwd_caps.as_mut());
        slot!(3, self.bridge_caps.as_mut());
        slot!(4, self.llc_caps.as_mut());
        slot!(5, self.pfc_caps.as_mut());
        slot!(6, Some(&mut self.ni_sw.build));
        slot!(7, Some(&mut self.sepic_sw.build));
        slot!(8, Some(&mut self.fwd_sw.build));
        slot!(9, Some(&mut self.bridge_sw.build));
        slot!(10, Some(&mut self.llc_sw.build));
        slot!(11, Some(&mut self.pfc_sw.build));
        slot!(12, Some(&mut self.sw.build));
        // The flyback's rectifiers: one per output, and an output added later gets the level too.
        for r in self.rects.iter_mut().skip(self.derating_rects) {
            r.set_derating(d);
        }
        self.derating_rects = self.rects.len();
        self.derating_seen = seen;
    }

    /// Choose the project level (`None`: as set on each tab) and write it into the whole design now.
    pub(crate) fn set_derating_level(&mut self, level: Option<f64>) {
        self.derating = level.map(dr::clamp);
        self.derating_seen = 0;
        self.derating_rects = 0;
        self.conform_derating();
    }

    /// After a project is opened: its parts keep the values they were saved with, only parts made later follow.
    pub(crate) fn mark_derating_loaded(&mut self) {
        let mut seen = 0u32;
        seen |= u32::from(self.ni_caps.is_some());
        seen |= u32::from(self.sepic_caps.is_some()) << 1;
        seen |= u32::from(self.fwd_caps.is_some()) << 2;
        seen |= u32::from(self.bridge_caps.is_some()) << 3;
        seen |= u32::from(self.llc_caps.is_some()) << 4;
        seen |= u32::from(self.pfc_caps.is_some()) << 5;
        for bit in 6..=12 {
            seen |= 1 << bit;
        }
        self.derating_seen = seen;
        self.derating_rects = self.rects.len();
    }

    /// The derating boxes of the topology in use, as they are now.
    fn derating_boxes_in_use(&self) -> Vec<f64> {
        let mut v = Vec::new();
        match self.topology.family() {
            Family::Flyback => {
                v.extend(self.sw.build.deratings());
                v.extend(self.rects.iter().flat_map(|r| r.deratings()));
            }
            Family::NonIsolated => {
                v.extend(self.ni_sw.build.deratings());
                v.extend(self.ni_caps.iter().flat_map(|c| c.deratings()));
            }
            Family::Forward => {
                v.extend(self.fwd_sw.build.deratings());
                v.extend(self.fwd_caps.iter().flat_map(|c| c.deratings()));
            }
            Family::Pfc => {
                v.extend(self.pfc_sw.build.deratings());
                v.extend(self.pfc_caps.iter().flat_map(|c| c.deratings()));
            }
            Family::Bridge => {
                v.extend(self.bridge_sw.build.deratings());
                v.extend(self.bridge_caps.iter().flat_map(|c| c.deratings()));
            }
            Family::Sepic => {
                v.extend(self.sepic_sw.build.deratings());
                v.extend(self.sepic_caps.iter().flat_map(|c| c.deratings()));
            }
            Family::Llc => {
                v.extend(self.llc_sw.build.deratings());
                v.extend(self.llc_caps.iter().flat_map(|c| c.deratings()));
            }
        }
        v
    }

    /// The selector (tab 1).
    pub(crate) fn derating_selector(&mut self, ui: &mut egui::Ui) {
        ui.strong("Derating");
        let label = match self.derating {
            None => "As set on each tab".to_string(),
            Some(d) => match dr::PRESETS.iter().find(|(_, p)| (p - d).abs() < 1e-9) {
                Some((name, _)) => (*name).to_string(),
                None => format!("Custom, {:.0} %", d * 100.0),
            },
        };
        let mut pick: Option<Option<f64>> = None;
        let mut custom = self.derating.unwrap_or(0.75);
        ui.horizontal(|ui| {
            ui.label("Derating level");
            egui::ComboBox::from_id_salt("derating_level").selected_text(label).show_ui(ui, |ui| {
                if ui.selectable_label(self.derating.is_none(), "As set on each tab").clicked() {
                    pick = Some(None);
                }
                for (name, d) in dr::PRESETS {
                    if ui.selectable_label(self.derating == Some(d), name).clicked() {
                        pick = Some(Some(d));
                    }
                }
                ui.separator();
                ui.label("Custom level:");
                let mut pct = custom * 100.0;
                if ui.add(egui::DragValue::new(&mut pct).range(dr::MIN * 100.0..=dr::MAX * 100.0).suffix(" %").speed(0.5)).changed() {
                    custom = pct / 100.0;
                    pick = Some(Some(custom));
                }
            });
        });
        ui.small(
            "The share of a rating (FET V_DS, diode V_RRM, capacitor voltage) the design may use: 80 % keeps 20 % margin, 60 % \
             keeps 40 %. A level is written into every derating box of the design, including parts made later; \
             'As set on each tab' leaves the starting values (80 % in most places, 90 % for the buck family's FET, 95 % \
             for the PFC's capacitors). Any single box can still be changed on its own tab.",
        );
        if let Some(level) = pick {
            self.set_derating_level(level);
        }
        if let Some(d) = self.derating {
            let own = self.derating_boxes_in_use().iter().filter(|x| (**x - d).abs() > 1e-9).count();
            if own > 0 {
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(200, 140, 0), format!("{own} box(es) of this design hold their own value (changed on a tab)."));
                    if ui.small_button("Set all to the level").clicked() {
                        self.set_derating_level(Some(d));
                    }
                });
            }
        }
    }
}

/// A stress is "close to its limit" above this share of the derated limit (maintainer 2026-11-14: amber, shown but not
/// counted in the open-problems total; red stays for a stress over the limit).
pub(crate) const LITTLE_MARGIN: f64 = 0.9;

pub(crate) const AMBER: egui::Color32 = egui::Color32::from_rgb(200, 140, 0);

/// The text and colour of a stress shown next to its derated limit: red over it, amber within 10 % under it.
/// (The B peak lines pass the flux limit times `magnetics::B_LIMIT_OVER`, the 0.5 % the checks allow, so a flux the check
/// accepts is not drawn red.)
pub(crate) fn limit_line(value: f64, limit: f64) -> (String, Option<egui::Color32>) {
    let text = format!("{} (limit {})", crate::eng(value, "V"), crate::eng(limit, "V"));
    if limit.is_finite() && limit > 0.0 && value > limit {
        (format!("{text}, over"), Some(egui::Color32::RED))
    } else if limit.is_finite() && limit > 0.0 && value > LITTLE_MARGIN * limit {
        (format!("{text}, little margin"), Some(AMBER))
    } else {
        (text, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margin_colours() {
        assert_eq!(limit_line(100.0, 200.0).1, None);
        assert_eq!(limit_line(190.0, 200.0).1, Some(AMBER));
        assert_eq!(limit_line(210.0, 200.0).1, Some(egui::Color32::RED));
        assert!(limit_line(190.0, 200.0).0.ends_with("little margin"));
        assert_eq!(limit_line(190.0, 0.0).1, None);
    }

    /// A flux the check accepts (up to B_LIMIT_OVER over the limit) is not drawn red; one the check rejects is.
    #[test]
    fn flux_colour_follows_the_check_tolerance() {
        let limit = 0.250667;
        let tol = limit * opd_core::magnetics::B_LIMIT_OVER;
        assert_eq!(limit_line(0.251, tol).1, Some(AMBER), "251 mT over 250.67 mT: accepted by the check, amber");
        assert_eq!(limit_line(limit * 1.006, tol).1, Some(egui::Color32::RED));
    }
}

/// Text colour for a stress next to its derated limit: red over it, amber within 10 % under it, else the normal colour.
pub(crate) fn limit_colour(ui: &egui::Ui, value: f64, limit: f64) -> egui::Color32 {
    limit_line(value, limit).1.unwrap_or_else(|| ui.visuals().text_color())
}
