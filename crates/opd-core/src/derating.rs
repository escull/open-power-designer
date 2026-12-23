// SPDX-License-Identifier: GPL-3.0-or-later
//! The project-wide derating level (maintainer 2026-11-14: some projects require 80 % or even 60 %).
//!
//! Every Build keeps its own derating boxes (FET V_DS, diode V_RRM, capacitor voltage), so a different level can be
//! typed on any tab. `set_derating` writes one level into all the boxes of a Build; the application calls it for every
//! Build when the project level is chosen (and for a Build created later, on its first visit). "As set on each tab"
//! (no level) leaves the starting values alone: 80 % in most places, 90 % for the buck family's FET, 95 % for the PFC's
//! capacitors.

/// The presets offered in the selector (fraction of the rating that may be used). Custom values are typed.
pub const PRESETS: [(&str, f64); 4] = [("90 % (relaxed)", 0.9), ("80 % (standard)", 0.8), ("70 %", 0.7), ("60 % (strict)", 0.6)];

/// Lowest and highest level that make sense for a derating box.
pub const MIN: f64 = 0.3;
pub const MAX: f64 = 1.0;

/// Clamp a typed level to the usable range.
pub fn clamp(d: f64) -> f64 {
    d.clamp(MIN, MAX)
}

/// `set_derating` (write one level into every derating box of the type) and `deratings` (read them all, to count the
/// boxes that differ from the project level) for a type, listing its derating fields.
macro_rules! derating_boxes {
    ($ty:ty; $($($f:ident).+),+) => {
        impl $ty {
            /// Write one derating level into every derating box of this part of the design.
            pub fn set_derating(&mut self, d: f64) {
                $( self.$($f).+ = d; )+
            }
            /// The derating boxes of this part of the design.
            pub fn deratings(&self) -> Vec<f64> {
                vec![$( self.$($f).+ ),+]
            }
        }
    };
}

derating_boxes!(crate::rectifier::Rectifier; derating);
derating_boxes!(crate::switching::Build; derating);
derating_boxes!(crate::ni_switching::Build; derating, rectifier.derating);
derating_boxes!(crate::bridge_switching::Build; derating, rectifier.derating);
derating_boxes!(crate::llc_switching::Build; derating, rectifier.derating);
derating_boxes!(crate::pfc_switching::Build; derating);
derating_boxes!(crate::fwd_switching::Build; derating, reset_derating, rectifier.derating, freewheel.derating);
derating_boxes!(crate::ni_capacitors::Build; derating);
derating_boxes!(crate::sepic_capacitors::Build; derating);
derating_boxes!(crate::fwd_capacitors::Build; derating);
derating_boxes!(crate::bridge_capacitors::Build; derating);
derating_boxes!(crate::llc_capacitors::Build; derating);
derating_boxes!(crate::pfc_capacitors::Build; derating);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_level_reaches_every_box() {
        use crate::forward::{Spec, Variant};
        let spec = Spec { variant: Variant::SingleSwitch, vin_min: 36.0, vin_max: 75.0, vout: 12.0, iout: 4.0, fsw: 200e3, vf: 0.5, ripple: 0.3, n: 1.0, lm: 200e-6, n_reset: 1.0, extra: None };
        let mut b = crate::fwd_switching::Build::new(&spec);
        assert_eq!(b.deratings().len(), 4);
        b.set_derating(0.6);
        assert!(b.deratings().iter().all(|&d| d == 0.6), "{:?}", b.deratings());
    }

    #[test]
    fn presets_are_in_range() {
        for (_, d) in PRESETS {
            assert!((MIN..=MAX).contains(&d));
        }
        assert_eq!(clamp(0.1), MIN);
        assert_eq!(clamp(2.0), MAX);
    }
}
