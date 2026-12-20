// SPDX-License-Identifier: GPL-3.0-or-later
//! Example requirements per topology. Picking a topology loads them while the requirements on screen are still the previous topology's example, so a
//! stage never opens on another stage's numbers (the offline flyback's 85-375 V on an 80 V buck). Once any requirement is edited it stays.

use opd_core::flyback::{Mode, Output, Spec};
use opd_core::topology::Topology;

use crate::stage_pfc_tab::PfcReq;

/// The example requirements of `t`: inside what its default parts can carry.
pub(crate) fn spec(t: Topology) -> Spec {
    use Topology as T;
    // The bridge and forward stages bring their own max duty, which `set_topology` also applies.
    let dmax = t.bridge_variant().map(|v| v.default_dmax()).or_else(|| t.forward_variant().map(|v| v.default_dmax()));
    // Vin min, Vin max, Vout, Iout, switching frequency, max duty of the other stages.
    let (vin_min, vin_max, vout, iout, fsw, d) = match t {
        T::Flyback => (85.0, 375.0, 12.0, 4.0, 100e3, 0.45),
        // 200 kHz for the small non-isolated stages: the default banks meet the ripple limits and the inductor's ferrite still has loss data.
        T::Buck | T::SyncBuck => (18.0, 36.0, 12.0, 2.5, 200e3, 0.45),
        T::Boost => (9.0, 18.0, 24.0, 1.0, 200e3, 0.45),
        T::InvertingBuckBoost => (18.0, 36.0, 12.0, 1.5, 200e3, 0.45),
        T::Sepic | T::Cuk | T::Zeta => (36.0, 60.0, 12.0, 4.0, 100e3, 0.6),
        // 36-60 V (a telecom bus): inside the default parts' derated voltage ratings.
        T::ForwardSingle | T::ForwardTwoSwitch => (36.0, 60.0, 12.0, 4.0, 200e3, 0.45),
        T::ForwardActiveClamp | T::PushPull | T::HalfBridge | T::FullBridge => (36.0, 60.0, 12.0, 4.0, 100e3, 0.45),
        // 40 V at the bottom: at 36 V the whole turns put the duty a little above its maximum.
        T::PhaseShiftedFullBridge => (40.0, 60.0, 12.0, 4.0, 100e3, 0.45),
        T::LlcHalfBridge | T::LlcFullBridge => (300.0, 400.0, 12.0, 4.0, 100e3, 0.45),
        // The PFC stage has requirements of its own (tab 1, `pfc::Spec`); these are not used by it.
        T::BoostPfc => (85.0, 375.0, 12.0, 4.0, 100e3, 0.45),
    };
    let dmax = dmax.unwrap_or(d);
    let mut outputs = vec![Output { name: format!("{vout} V"), vout, iout, vf: 0.5 }];
    if t == T::Flyback {
        outputs.push(Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 });
    }
    Spec { vin_min, vin_max, fsw, dmax, ripple: 0.5, mode: Mode::Ccm, outputs, main: 0, extra: None }
}

/// The PFC's example: its built-in case at 100 W instead of 300 W, which the default inductor core, FET (no heatsink) and bus capacitor carry.
pub(crate) fn pfc() -> PfcReq {
    PfcReq { pout: 100.0, ..PfcReq::default() }
}
