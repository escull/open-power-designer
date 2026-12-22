# Open Power Designer

A desktop design tool for switched-mode power supplies, written in Rust. You enter the requirements; it works
through nine tabs, from the power stage to magnetics, switching, capacitors, losses, control loop and conducted
emissions, and ends with a report, a bill of materials and LTspice files (open and closed loop).

It is a design aid, not a sign-off. Nothing has yet been compared with a measured, built supply. Read
[KNOWN_LIMITS.md](KNOWN_LIMITS.md) before trusting a number.

![Open Power Designer, tab 2 (power stage) of a two-output flyback: the design, the circuit and the operating point at 85 V in](docs/screenshot-power-stage.png)

## Topologies

| Group | Topologies | Checked on screen, tab by tab |
|---|---|---|
| Non-isolated | buck, synchronous buck, boost, inverting buck-boost, boost PFC (continuous conduction) | yes |
| Non-isolated | SEPIC, Ćuk, Zeta | not yet (hand checks and LTspice only) |
| Isolated | flyback, three forwards, push-pull, half bridge, full bridge, phase-shifted full bridge | yes |
| Isolated | LLC half bridge, LLC full bridge | not yet (hand checks and LTspice only) |

## Build and run

You need a current Rust toolchain ([rustup](https://rustup.rs)) and a C compiler (SQLite is compiled in).

```bash
cargo run -p opd-app
```

```bash
cargo test
```

The user guide is [release/README.txt](release/README.txt). Built and tested on Linux. Windows is a target but the
build has not yet been tried on a real Windows 11 machine; macOS has not been built.

## Component data

The library starts with Ferroxcube ETD cores and power ferrites (3C90, 3C94, 3F3, 3F4) and Magnetics powder toroids
and materials, typed from their public documents. [design/data_sources.md](design/data_sources.md) names each
document. Neither company has reviewed or endorsed the tables; check a figure before relying on it.

The starting FETs, diodes, capacitors, wires and inductors are made-up examples, marked as such. Replace them with
parts from your own datasheets. Every core and material row has to name its source (see the library's Import
buttons and [CONTRIBUTING.md](CONTRIBUTING.md)).

## Layout

| Path | What |
|---|---|
| `crates/opd-core` | the calculation models |
| `crates/opd-app` | the desktop program (egui) |
| `crates/opd-db` | the component library (SQLite) |
| `design/` | one note per model, with its numbered assumptions; `design/reviews/` is the log of checks and findings |
| `tools/` | LTspice helpers and the Windows zip script |

## Licence

GPL-3.0-or-later, see [LICENSE](LICENSE). Third-party crates: [THIRD_PARTY.md](THIRD_PARTY.md).
