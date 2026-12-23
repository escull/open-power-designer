# Design note: flyback with several secondaries (slice S1)

Status: agreed with the maintainer 2026-10-21 (answers in §5).

## 1. Idea: one reflected voltage, one equivalent output
All secondaries see the same core flux, so during the off-time every winding k is clamped to its output
plus diode drop: (Vout_k + Vf_k). With ideal coupling the primary sees one **reflected voltage**

  V_R = Np · (Vout_k + Vf_k) / Ns_k   (the same for every k).

The power stage only needs V_R and the total secondary power, so the single-output flyback equations apply
unchanged with the substitutions

  Vo'·n → V_R  and  Vo'·Iout → P_sec = Σ_k (Vout_k + Vf_k) · I_k.

- Turns ratio per output: n_k = Np / Ns_k = V_R / (Vout_k + Vf_k).
- Design suggestions (CCM / DCM / boundary): the usual ones, with the **user-selected main (regulated) output**
  defining V_R from Dmax
  (V_R = Vin_min·Dmax / (1 − Dmax)), then every n_k from V_R. Turns are rounded per winding later in the
  transformer step, which moves V_R and the other outputs slightly: the app shows the resulting errors.
- Conduction mode, times, primary currents: the textbook equations with the substitutions above.

## 2. Secondary currents (ideal model first)
At turn-off the primary ampere-turns move to the secondaries: Np·I_pk = Σ_k Ns_k·I_k(0). With ideal
coupling the split between windings is set by the circuit (leakage, diode drops), not by the ideal
model, so S1 uses the usual first-order assumption: every secondary current has the same shape as the
single equivalent secondary current (triangle or trapezoid over t2), scaled so its average equals its own
load I_k. Peak, RMS and AC values per winding follow from that shape.

Later (not S1): leakage-inductance based sharing and cross-regulation (agreed: ideal first).

## 2a. Leakage estimate after the magnetics design (built 2026-10-22: `flyback_transformer.md` §7; clamp uses it; current sharing / cross-regulation still later)
Once the transformer is designed, its geometry is known (turns per winding, mean turn length,
build-up height of each winding and of the insulation / interleaving, window breadth). The usual
first-order estimate is then possible, e.g. for two windings
  L_lk ≈ µ0 · Np² · MLT · (h_ins + (h_p + h_s)/3) / b_w   (referred to the primary),
with sandwiching / interleaving dividing the field regions. The estimate feeds back into the power stage:
secondary current sharing and cross-regulation, primary clamp / snubber energy (½·L_lk·I_pk²·f) and the
RCD snubber. This closes the loop power stage → magnetics → power stage (maintainer's request A1).

## 3. Hand-over to the transformer design
Per winding: turns, RMS current, peak current, frequency, voltage; for the primary also Lp and the peak
flux requirement: "primary + N secondaries", all with the same wire and height models.

## 4. Checks
- Energy balance and hand checks in the tests of `opd-core::flyback`.

## 5. Decisions (maintainer, 2026-10-21)
1. Ideal coupling with equal current shapes for S1, leakage-based sharing later: **yes**; leakage to be
   estimated from the magnetics geometry afterwards (§2a).
2. Main (regulated) output: **user-selected**.
3. Number of secondaries: **no fixed limit**, list editor in the GUI.
