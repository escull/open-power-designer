// SPDX-License-Identifier: GPL-3.0-or-later
//! The topologies the app designs (slice 2, 2026-10-24: the buck / boost family after the flyback; slice 3,
//! 2026-10-25: the forward family). The non-isolated ones use the main output of the requirements and an inductor
//! instead of a transformer; the forward family the main output, a transformer and an output inductor.

use crate::bridge::Variant as BridgeVariant;
use crate::forward::Variant;
use crate::llc::Variant as LlcVariant;
use crate::sepic::Variant as SepicVariant;

/// Which set of tabs and models a topology uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Flyback,
    /// Buck, synchronous buck, boost, inverting buck-boost (`nonisolated`).
    NonIsolated,
    /// Single-switch, two-switch and active-clamp forward (`forward`).
    Forward,
    /// Single-phase boost PFC (`pfc`; slice 4): AC line in, regulated DC bus out.
    Pfc,
    /// Push-pull, half bridge, full bridge (`bridge`; slice 5).
    Bridge,
    /// SEPIC with separate or coupled inductors (`sepic`; slice 6).
    Sepic,
    /// LLC resonant half bridge and full bridge (`llc`; slice 9).
    Llc,
}

/// One power-stage topology.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Topology {
    #[default]
    Flyback,
    Buck,
    SyncBuck,
    Boost,
    InvertingBuckBoost,
    ForwardSingle,
    ForwardTwoSwitch,
    ForwardActiveClamp,
    BoostPfc,
    PushPull,
    HalfBridge,
    FullBridge,
    PhaseShiftedFullBridge,
    Sepic,
    Cuk,
    Zeta,
    LlcHalfBridge,
    LlcFullBridge,
}

impl Topology {
    pub const ALL: [Topology; 18] = [
        Topology::Flyback,
        Topology::Buck,
        Topology::SyncBuck,
        Topology::Boost,
        Topology::InvertingBuckBoost,
        Topology::ForwardSingle,
        Topology::ForwardTwoSwitch,
        Topology::ForwardActiveClamp,
        Topology::BoostPfc,
        Topology::PushPull,
        Topology::HalfBridge,
        Topology::FullBridge,
        Topology::PhaseShiftedFullBridge,
        Topology::Sepic,
        Topology::Cuk,
        Topology::Zeta,
        Topology::LlcHalfBridge,
        Topology::LlcFullBridge,
    ];

    pub fn family(self) -> Family {
        match self {
            Topology::Flyback => Family::Flyback,
            Topology::ForwardSingle | Topology::ForwardTwoSwitch | Topology::ForwardActiveClamp => Family::Forward,
            Topology::BoostPfc => Family::Pfc,
            Topology::Sepic | Topology::Cuk | Topology::Zeta => Family::Sepic,
            Topology::LlcHalfBridge | Topology::LlcFullBridge => Family::Llc,
            Topology::PushPull | Topology::HalfBridge | Topology::FullBridge | Topology::PhaseShiftedFullBridge => Family::Bridge,
            _ => Family::NonIsolated,
        }
    }

    /// The forward stage of a forward-family topology.
    pub fn forward_variant(self) -> Option<Variant> {
        match self {
            Topology::ForwardSingle => Some(Variant::SingleSwitch),
            Topology::ForwardTwoSwitch => Some(Variant::TwoSwitch),
            Topology::ForwardActiveClamp => Some(Variant::ActiveClamp),
            _ => None,
        }
    }

    /// The converter of the SEPIC family (`sepic`; slices 6 and 7).
    pub fn sepic_variant(self) -> Option<SepicVariant> {
        match self {
            Topology::Sepic => Some(SepicVariant::Sepic),
            Topology::Cuk => Some(SepicVariant::Cuk),
            Topology::Zeta => Some(SepicVariant::Zeta),
            _ => None,
        }
    }

    /// The bridge of an LLC topology (`llc`; slice 9).
    pub fn llc_variant(self) -> Option<LlcVariant> {
        match self {
            Topology::LlcHalfBridge => Some(LlcVariant::Half),
            Topology::LlcFullBridge => Some(LlcVariant::Full),
            _ => None,
        }
    }

    /// The bridge stage of a bridge-family topology.
    pub fn bridge_variant(self) -> Option<BridgeVariant> {
        match self {
            Topology::PushPull => Some(BridgeVariant::PushPull),
            Topology::HalfBridge => Some(BridgeVariant::HalfBridge),
            Topology::FullBridge => Some(BridgeVariant::FullBridge),
            Topology::PhaseShiftedFullBridge => Some(BridgeVariant::PhaseShifted),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Topology::Flyback => "Flyback",
            Topology::Buck => "Buck",
            Topology::SyncBuck => "Synchronous buck",
            Topology::Boost => "Boost",
            Topology::InvertingBuckBoost => "Inverting buck-boost",
            Topology::ForwardSingle => "Single-switch forward",
            Topology::ForwardTwoSwitch => "Two-switch forward",
            Topology::ForwardActiveClamp => "Active-clamp forward",
            Topology::BoostPfc => "Boost PFC",
            Topology::PushPull => "Push-pull",
            Topology::HalfBridge => "Half bridge",
            Topology::FullBridge => "Full bridge",
            Topology::PhaseShiftedFullBridge => "Phase-shifted full bridge",
            Topology::Sepic => "SEPIC",
            Topology::Cuk => "Ćuk",
            Topology::Zeta => "Zeta",
            Topology::LlcHalfBridge => "LLC half bridge",
            Topology::LlcFullBridge => "LLC full bridge",
        }
    }

    /// One line for the topology choice.
    pub fn description(self) -> &'static str {
        match self {
            Topology::Flyback => "isolated, any number of outputs",
            Topology::Buck => "step-down, FET and freewheeling diode",
            Topology::SyncBuck => "step-down, two FETs (always continuous)",
            Topology::Boost => "step-up, FET and diode",
            Topology::InvertingBuckBoost => "negative output, either larger or smaller than the input",
            Topology::ForwardSingle => "isolated, one output; reset winding, duty up to about 50 %",
            Topology::ForwardTwoSwitch => "isolated, one output; two switches at the input voltage, duty below 50 %",
            Topology::ForwardActiveClamp => "isolated, one output; clamp switch and capacitor, duty above 50 %",
            Topology::BoostPfc => "AC line in, regulated DC bus out; continuous conduction, sinusoidal line current",
            Topology::PushPull => "isolated, one output; low input voltages, switches block twice the input, flux balance needed",
            Topology::HalfBridge => "isolated, one output; two switches and a split capacitor leg, the primary sees half the input",
            Topology::FullBridge => "isolated, one output; four switches, the primary sees the full input, highest power",
            Topology::PhaseShiftedFullBridge => "isolated, one output; four switches with zero-voltage turn-on, leakage inductance in series, highest power at high efficiency",
            Topology::Sepic => "output above or below the input, same polarity; coupling capacitor, two inductors (separate or coupled)",
            Topology::Cuk => "negative output, above or below the input; continuous input and output current, coupling capacitor, two inductors",
            Topology::Zeta => "output above or below the input, same polarity; series (high-side) switch, continuous output current, coupling capacitor",
            Topology::LlcHalfBridge => "isolated, one output; resonant tank, soft switching at a fixed 50 % duty and variable frequency, the primary sees half the input, high efficiency at a nearly constant input",
            Topology::LlcFullBridge => "isolated, one output; resonant tank, soft switching at a fixed 50 % duty and variable frequency, the primary sees the full input, higher power",
        }
    }

    pub fn isolated(self) -> bool {
        matches!(self.family(), Family::Flyback | Family::Forward | Family::Bridge | Family::Llc)
    }

    /// Why the input range and output voltage do not suit this topology (`None` when they do). The inverting
    /// buck-boost takes the output as a magnitude.
    pub fn voltage_problem(self, vin_min: f64, vin_max: f64, vout: f64) -> Option<String> {
        match self {
            Topology::Buck | Topology::SyncBuck if vout >= vin_min => {
                Some(format!("a buck steps down: the output ({vout} V) must stay below the lowest input ({vin_min} V)"))
            }
            Topology::LlcHalfBridge | Topology::LlcFullBridge if vin_max > 2.0 * vin_min => Some(format!(
                "an LLC regulates a narrow input range (a bus after a PFC stage): {vin_min}-{vin_max} V needs a very wide frequency swing and a large peak gain"
            )),
            Topology::Boost if vout <= vin_max => {
                Some(format!("a boost steps up: the output ({vout} V) must stay above the highest input ({vin_max} V)"))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voltage_rules() {
        assert!(Topology::Buck.voltage_problem(7.0, 30.0, 3.3).is_none());
        assert!(Topology::Buck.voltage_problem(7.0, 30.0, 9.0).is_some());
        assert!(Topology::SyncBuck.voltage_problem(5.0, 12.0, 5.0).is_some());
        assert!(Topology::Boost.voltage_problem(3.0, 9.0, 12.0).is_none());
        assert!(Topology::Boost.voltage_problem(3.0, 9.0, 6.0).is_some());
        assert!(Topology::InvertingBuckBoost.voltage_problem(10.0, 14.0, 15.0).is_none());
        assert!(Topology::Flyback.voltage_problem(85.0, 375.0, 12.0).is_none());
        assert!(Topology::ALL.iter().filter(|t| t.isolated()).count() == 10);
        assert!(Topology::ALL.iter().filter(|t| t.family() == Family::Bridge).all(|t| t.bridge_variant().is_some()));
        assert!(Topology::ALL.iter().filter(|t| t.family() == Family::Forward).all(|t| t.forward_variant().is_some()));
        assert!(Topology::ForwardSingle.voltage_problem(36.0, 75.0, 120.0).is_none());
        assert!(Topology::ALL.iter().filter(|t| t.family() == Family::Llc).all(|t| t.llc_variant().is_some()));
    }
}
