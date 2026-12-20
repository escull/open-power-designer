# Contributing

Issues and pull requests are welcome. Good places to start are listed in [ROADMAP.md](ROADMAP.md).

## Before you send a change

- `cargo test` passes.
- A new or changed model has a note in `design/` with its assumptions, each marked CONFIRMED, CONSISTENT or GUESS.
- Where you can, check it against a hand calculation or an LTspice run and say which.

## Where code and data may come from

Only send what you have the right to license under GPL-3.0-or-later.

- Do not copy code, data tables, part databases or documentation from other design programs, and do not extract
  them by reverse engineering.
- A library row may ship only if its `source` is `own` (derived by you, for example a loss fit made from a published
  curve), `public datasheet` (a plain fact such as a dimension) or `example` (made up and marked as such). Record the
  document and page in `reference`.
- Published equations are welcome; say where they come from.

## Sign-off

Sign your commits (`git commit -s`). This states that you follow the [Developer Certificate of
Origin](https://developercertificate.org/). No copyright assignment is asked for.
