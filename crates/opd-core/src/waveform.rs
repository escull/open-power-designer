// SPDX-License-Identifier: GPL-3.0-or-later
//! Ideal flyback waveforms for the plots (tabs 2 and 3), as piecewise-linear corner points `[t (s), value]`.
//! Same assumptions as `flyback::operate`: ideal coupling, so no leakage spike or DCM ringing (the FET
//! voltage sits at Vin while no winding conducts).

use crate::flyback::OperatingPoint;

pub type Trace = Vec<[f64; 2]>;

#[derive(Debug, Clone, PartialEq)]
pub struct Waveforms {
    /// FET = primary winding current (A).
    pub primary: Trace,
    /// Rectifier = secondary winding currents (A), in output order.
    pub secondaries: Vec<Trace>,
    /// Magnetising current referred to the primary (A); the flux follows it (B = Lp·i / (N1·A)).
    pub magnetising: Trace,
    /// FET drain-source voltage (V).
    pub v_ds: Trace,
}

/// `periods` switching periods of the operating point, starting at turn-on.
pub fn waveforms(op: &OperatingPoint, periods: usize) -> Waveforms {
    let period = op.t_on + op.t_off + op.t_zero;
    let (t1, t2) = (op.t_on, op.t_on + op.t_off);
    let (i_min, i_max) = (op.primary.min, op.primary.max);
    let v_off = op.v_fet_max;
    let mut w = Waveforms {
        primary: Vec::new(),
        secondaries: vec![Vec::new(); op.secondaries.len()],
        magnetising: Vec::new(),
        v_ds: Vec::new(),
    };
    for k in 0..periods {
        let t0 = k as f64 * period;
        let at = |t: f64, v: f64| [t0 + t, v];
        w.primary.extend([at(0.0, 0.0), at(0.0, i_min), at(t1, i_max), at(t1, 0.0), at(period, 0.0)]);
        w.magnetising.extend([at(0.0, i_min), at(t1, i_max), at(t2, i_min), at(period, i_min)]);
        for (tr, s) in w.secondaries.iter_mut().zip(&op.secondaries) {
            let c = &s.current;
            tr.extend([at(0.0, 0.0), at(t1, 0.0), at(t1, c.max), at(t2, c.min), at(t2, 0.0), at(period, 0.0)]);
        }
        w.v_ds.extend([at(0.0, 0.0), at(t1, 0.0), at(t1, v_off), at(t2, v_off), at(t2, op.vin), at(period, op.vin)]);
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyback::{operate, suggest, Mode, Output, Spec};

    fn spec(mode: Mode) -> Spec {
        Spec {
            vin_min: 85.0,
            vin_max: 375.0,
            fsw: 100e3,
            dmax: 0.5,
            ripple: 0.5,
            mode,
            outputs: vec![
                Output { name: "12 V".into(), vout: 12.0, iout: 4.0, vf: 0.5 },
                Output { name: "5 V".into(), vout: 5.0, iout: 2.0, vf: 0.4 },
            ],
            main: 0,
            extra: None,
        }
    }

    /// Mean of a piecewise-linear trace over its time span.
    fn mean(tr: &Trace) -> f64 {
        let area: f64 = tr.windows(2).map(|p| (p[1][0] - p[0][0]) * (p[0][1] + p[1][1]) / 2.0).sum();
        area / (tr.last().unwrap()[0] - tr[0][0])
    }

    #[test]
    fn averages_match_the_operating_point() {
        for mode in [Mode::Ccm, Mode::Dcm] {
            let s = spec(mode);
            let d = suggest(&s);
            for vin in [85.0, 375.0] {
                let op = operate(&s, &d, vin, 1.0);
                let w = waveforms(&op, 2);
                assert!((mean(&w.primary) - op.primary.avg).abs() < 1e-9 * op.primary.max, "{mode:?} {vin}");
                for (tr, sp) in w.secondaries.iter().zip(&op.secondaries) {
                    assert!((mean(tr) - sp.current.avg).abs() < 1e-9 * sp.current.max);
                }
                // Volt-second balance on the primary: the mean FET voltage equals Vin.
                assert!((mean(&w.v_ds) - vin).abs() < 1e-9 * vin);
            }
        }
    }
}
