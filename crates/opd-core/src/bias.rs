// SPDX-License-Identifier: GPL-3.0-or-later
//! DC-bias derating of the capacitor banks (maintainer 2026-11-14): `effective` returns a copy of a capacitor `Build` whose
//! parts carry their working capacitance at the DC voltage across each bank (see `capacitors::Bias`). The banks'
//! `evaluate` functions call it first, at their own operating point, so ripple, current sharing and losses use the
//! derated capacitance; parts with `Bias::Off` are unchanged. The DC voltages: the input bank at Vin, an output bank at
//! Vout, a coupling or clamp capacitor at its own DC level, a half bridge's mid-point at Vin / 2.

use crate::capacitors::biased;

impl crate::ni_capacitors::Build {
    pub fn effective(&self, v_in: f64, v_out: f64) -> Self {
        let mut b = self.clone();
        b.input.parts = biased(&b.input.parts, v_in, b.input.v_rated);
        b.output.parts = biased(&b.output.parts, v_out, b.output.v_rated);
        b
    }
}

impl crate::fwd_capacitors::Build {
    pub fn effective(&self, v_in: f64, v_out: f64, v_clamp: f64) -> Self {
        let mut b = self.clone();
        b.input.parts = biased(&b.input.parts, v_in, b.input.v_rated);
        b.output.parts = biased(&b.output.parts, v_out, b.output.v_rated);
        b.clamp.parts = biased(&b.clamp.parts, v_clamp, b.clamp.v_rated);
        b
    }
}

impl crate::bridge_capacitors::Build {
    pub fn effective(&self, v_in: f64, v_out: f64, v_mid: f64) -> Self {
        let mut b = self.clone();
        b.input.parts = biased(&b.input.parts, v_in, b.input.v_rated);
        b.output.parts = biased(&b.output.parts, v_out, b.output.v_rated);
        b.mid.parts = biased(&b.mid.parts, v_mid, b.mid.v_rated);
        b
    }
}

impl crate::llc_capacitors::Build {
    pub fn effective(&self, v_in: f64, v_out: f64, v_cr: f64) -> Self {
        let mut b = self.clone();
        b.input.parts = biased(&b.input.parts, v_in, b.input.v_rated);
        b.output.parts = biased(&b.output.parts, v_out, b.output.v_rated);
        b.cr.parts = biased(&b.cr.parts, v_cr, b.cr.v_rated);
        b
    }
}

impl crate::sepic_capacitors::Build {
    pub fn effective(&self, v_in: f64, v_c1: f64, v_out: f64) -> Self {
        let mut b = self.clone();
        b.input.parts = biased(&b.input.parts, v_in, b.input.v_rated);
        b.c1.parts = biased(&b.c1.parts, v_c1, b.c1.v_rated);
        b.output.parts = biased(&b.output.parts, v_out, b.output.v_rated);
        b
    }
}

impl crate::pfc_capacitors::Build {
    pub fn effective(&self, v_bus: f64) -> Self {
        let mut b = self.clone();
        b.bank.parts = biased(&b.bank.parts, v_bus, b.bank.v_rated);
        b
    }
}

// The banks at their highest DC voltage, for the code that works from the parts rather than from a bank evaluation (the
// control loop's output capacitance and ESR zero, the input filter's bank, the LTspice export): the worst case, so the
// loop and the filter are not judged with capacitance a ceramic does not have at its working voltage.

impl crate::ni_capacitors::Build {
    pub fn effective_worst(&self, spec: &crate::nonisolated::Spec) -> Self {
        self.effective(spec.vin_max, spec.vout)
    }
}

impl crate::fwd_capacitors::Build {
    pub fn effective_worst(&self, spec: &crate::forward::Spec, l: f64) -> Self {
        self.effective(spec.vin_max, spec.vout, crate::fwd_capacitors::clamp_dc(spec, l))
    }
}

impl crate::bridge_capacitors::Build {
    pub fn effective_worst(&self, spec: &crate::bridge::Spec) -> Self {
        let mid = if spec.variant == crate::bridge::Variant::HalfBridge { spec.vin_max / 2.0 } else { 0.0 };
        self.effective(spec.vin_max, spec.vout, mid)
    }
}

impl crate::llc_capacitors::Build {
    pub fn effective_worst(&self, spec: &crate::llc::Spec) -> Self {
        self.effective(spec.vin_max, spec.vout, spec.vin_max / 2.0)
    }
}

impl crate::sepic_capacitors::Build {
    pub fn effective_worst(&self, spec: &crate::sepic::Spec) -> Self {
        self.effective(spec.vin_max, spec.v_c1_nominal(spec.vin_max), spec.vout)
    }
}

impl crate::pfc_capacitors::Build {
    pub fn effective_worst(&self, spec: &crate::pfc::Spec) -> Self {
        self.effective(spec.vout)
    }
}

#[cfg(test)]
mod tests {
    use crate::capacitors::{biased, Bias, CapPart};

    fn part(bias: Bias) -> CapPart {
        CapPart { name: "x".into(), count: 2, c: 4.7e-6, esr: 0.003, esr_lf: 0.0, esl: 1e-9, bias, i_rms_max: 0.0 }
    }

    #[test]
    fn off_changes_nothing_and_curves_fall_with_voltage() {
        let off = biased(&[part(Bias::Off)], 200.0, 250.0);
        assert_eq!(off[0].c, 4.7e-6);
        let (x7r, x5r, c0g) = (biased(&[part(Bias::X7R)], 125.0, 250.0)[0].c, biased(&[part(Bias::X5R)], 125.0, 250.0)[0].c, biased(&[part(Bias::C0G)], 125.0, 250.0)[0].c);
        // Half the rating: about 73 % (X7R) and 57 % (X5R) left, C0G within 1 %.
        assert!((x7r / 4.7e-6 - 0.7273).abs() < 1e-3, "{x7r}");
        assert!((x5r / 4.7e-6 - 0.5714).abs() < 1e-3, "{x5r}");
        assert!(c0g / 4.7e-6 > 0.99);
        // At the rating X7R keeps 40 %; no rating or no DC voltage: no derating.
        assert!((biased(&[part(Bias::X7R)], 250.0, 250.0)[0].c / 4.7e-6 - 0.4).abs() < 1e-9);
        assert_eq!(biased(&[part(Bias::X7R)], 200.0, 0.0)[0].c, 4.7e-6);
        assert_eq!(biased(&[part(Bias::X7R)], 0.0, 250.0)[0].c, 4.7e-6);
        // Never applied twice.
        assert_eq!(biased(&biased(&[part(Bias::X7R)], 125.0, 250.0), 125.0, 250.0)[0].c, x7r);
    }
}
