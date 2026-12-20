# Walk-through helpers (Linux, Debian 13)

Used for the on-screen review of each topology (see `design/reviews/OPD_manual_tests_walkthrough.md`).

- Launch the app under XWayland so `xdotool` can drive it:
  `WAYLAND_DISPLAY= WINIT_UNIX_BACKEND=x11 ./target/debug/opd-app --open project.opd --tab N`
  (`--home <dir>` for a separate library and settings folder; `--library` opens the component library window).
- A project for a topology: save one from the app, change `topology` and `spec` in the JSON (see the log for the numbers used).
- `tab.sh N out.png`: click workflow tab N and take a screenshot (`spectacle`). Window-relative click coordinates are image x - 65, y - 81 for a 1500-wide window moved to 20,0. Set `S` to the folder for screenshots.
- LTspice under Wine: `wine "$HOME/.wine/drive_c/Program Files/ADI/LTspice/LTspice.exe" -b file.asc` (about 15-30 s per run); `.fra` loop gain: replace the `.tran` line of the generated `.net` with `.fra`.
- `rawread.py` reads a transient `.raw` (pure Python, no numpy); `analyse_open2.py raw Vin` prints window averages, RMS, ripple, efficiency; `analyse_closed.py raw` prints the load-step dip, overshoot and settling. Note: with `.tran 0 tstop tsave` the saved time axis starts at 0 (offset by tsave, 2.4 ms in the generated closed-loop files; the closed-loop script adds it back).
- `examples_lt.py <folder>`: runs the open-loop files of every topology's example requirements (written by the ignored test `write_example_ltspice`) and compares each output with its target; the flyback needs `--tstop 30m`.
- Do not use `pkill -f` with a pattern that appears in your own command line; kill by `pgrep -x opd-app`.
- Screenshots without stealing focus: `import -window $(xdotool search --name "^Open Power Designer$"|head -1) out.png` (ImageMagick, X11). `spectacle -a` shoots whatever window is active and has once captured the Claude app or a browser instead of the app.
