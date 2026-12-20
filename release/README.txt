Open Power Designer (Beta) - user guide
=======================================

What it is
----------
A design tool for switched-mode power supplies. You enter the requirements (input range, outputs, switching
frequency); it works through nine numbered tabs, from the power stage to the magnetics, losses, control loop and
conducted emissions, and ends with a report, a bill of materials and LTspice files. Every number comes from a model
whose assumptions are written in the "Help" line at the bottom of each tab.

It is a design aid, not a signoff: it tells you where to look, and it checks the things it knows about. See "How far
to trust it" below.

Eighteen topologies:
  Non-isolated: buck, synchronous buck, boost, inverting buck-boost, boost PFC (CCM), SEPIC, Cuk, Zeta
  Isolated:     flyback (any number of outputs), single-switch forward, two-switch forward, active-clamp forward,
                push-pull, half bridge, full bridge, phase-shifted full bridge, LLC half bridge, LLC full bridge

Start
-----
Unzip this folder anywhere and run OpenPowerDesigner.exe. There is no installer and nothing is written outside this
folder: the data folder holds your component library (components.sqlite), settings, auto-saved work and, by default,
your projects.

Windows 11, 64-bit. No other software is needed. LTspice (free) is needed only to run the
simulation files the program writes. If the window does not open, update the graphics driver (the program needs
OpenGL, which every normal driver has).

The workflow
------------
Tab 1 Requirements   Choose the topology, then the input range, outputs, frequency, ripple targets, ambient.
Tab 2 Power stage    The converter's operating points: duty, currents, voltages, with the schematic and plots. The
                     slider at the top sets the point the tabs show (input voltage, load).
Tab 3 Magnetics      Transformer and inductors: core, turns, gap, wire; losses and temperature rise.
Tab 4 Switching      FETs, diodes or synchronous rectifiers, clamp parts: conduction and switching losses, stress.
Tab 5 Capacitors     Input, output and resonant banks: capacitance, ESR, ripple and RMS current against the rating.
Tab 6 Losses         The loss budget and efficiency over line and load, temperatures, thermal paths.
Tab 7 Control        Compensation, loop gain and margins (Bode plots), checked at the corners.
Tab 8 EMI / filter   Conducted emissions against a standard (CISPR 32 / 25), the input filter and its damping.
Tab 9 Report         Status of every tab, key results, bill of materials, report and LTspice files.

The tab marks tell you where you stand: a tick means the tab has no open problems, a warning triangle means it has
some. The bar above the tabs adds the total. A red line on a tab says what is wrong and what to try. An amber line is
a warning that is not counted ("little margin").

Follow the suggestions
----------------------
Most boxes show "Suggested" beside "Used". While "Follow suggestions" is ticked the used values track the suggestion
as you change anything upstream. Type your own value into a box and the tick goes off for that block; "Use the
suggestions" puts it back. Losses from tab 6 are fed back into the stage by default (tick on tab 6), so tabs 2-5 and
7-8 show the stage as it really runs, with its losses, while the suggestions themselves stay on the ideal stage.

A first design
--------------
 1. Tab 1: pick the topology, type the requirements.
    Picking a topology loads example requirements that its default parts pass. Once you change one,
    your numbers stay when you pick another topology.
 2. Tab 2: look at the operating points; fix any red line first (an unreachable voltage, a duty above the limit).
 3. Tab 3: press "Smallest core that fits" (see below), then read the lines on the right.
 4. Tab 4: replace the example FET and diode with parts from your library (or type the datasheet values).
 5. Tab 5: replace the example capacitors; the bank editor takes parts from the library or typed values.
 6. Tab 6: read the loss table; set the heatsink or PCB thermal paths if a temperature is red.
 7. Tab 7: take the suggested compensation or type yours; read the phase and gain margins at every corner.
 8. Tab 8: take the suggested filter; read the emissions against the limit.
 9. Tab 9: write the report, the bill of materials and the LTspice files.

Smallest core that fits (tab 3)
-------------------------------
Tries the sizes of the family from the smallest up. For the first size whose suggested turns, gap and wire pass every
check it stops, and from that size's passing windings it takes the one with the lowest loss. Options beside the button:
  all families    search every core family, not only the one chosen
  margin          require the size to keep this much headroom (rise, window), for example 5 %
  strands, litz   let the primary use parallel strands, or litz bundles
It never picks a bigger core to save loss, and it only looks at tab 3's checks: after a search read the other tabs
(a different turns ratio moves the clamp voltage, the leakage, the duty).

The component library
---------------------
File > Component library opens it: cores, materials (with their loss fits), wires, FETs, diodes, capacitors and
inductors. Pick a table, select a row, edit it, "Save" (the row becomes yours); "New" starts an empty row.
  Import   FET, inductor, powder and toroid tables from CSV; cores + materials from a folder (cores.csv,
           materials.csv, fits.csv, optional resistivity.csv). In the cores and materials folder every row needs a
           source (own, public datasheet, licensed, ...) and a reference; rows without them are refused. The hover
           text on each Import button lists the columns.
  Export   writes the same formats, so you can keep your parts lists under version control or share them.
A clean install holds Ferroxcube ETD cores and ferrites and Magnetics powder toroids and materials, typed from
their public documents (check them against the current ones). Every other part is a generic row marked "example
(made-up values)": a placeholder. Do not trust a made-up row for a real design.

Projects
--------
File > New / Open / Save / Save as (Ctrl+N, Ctrl+O, Ctrl+S). A project is one .opd file. The program also
auto-saves your work in the data folder, so a crash or a closed window does not lose it (open it again with File >
Open). The three files the report writes next to the project are named after it.

What tab 9 writes
-----------------
  <name>.report.html            status of the tabs, results, all checks (print to PDF from the browser)
  <name>.bom.csv                the bill of materials (parts, values, ratings, quantities)
  <name>.open_loop.asc          LTspice: the power stage with the controller held at the design point
  <name>.closed_loop.asc        LTspice: the controller closed; the load steps from a lighter load to the slider
                                load and back; edit the .param lines on the sheet to change the point
  <name>.ltspice_help.html      what each file contains and how to run it
Open an .asc in LTspice and run. The files use generic parts fitted to the values on the tabs; replace them with your
vendor models (the sheet says where). The closed-loop files of the slow families (LLC, PFC, the active clamp in
current mode) simulate tens of milliseconds to half a second of switching: several minutes, and large result files
unless you add a ".save V(out) V(comp)" directive.

How far to trust it
-------------------
Checked: every topology's open-loop duty, voltages, currents and efficiency against LTspice runs of the files the
program writes; typical agreement 1-4 % in output voltage and a few percent in current (up to 8 % on some open-loop duties, see
below). Closed-loop behaviour (load steps) was simulated for most families.

Things the numbers do not include:
  - Your real parts: the starting FETs, diodes and capacitors are made-up example values.
  - Start-up, soft start, inrush, fault and burst-mode behaviour; the controller's own poles; an optocoupler on an
    isolated feedback (modelled on the flyback only); floating gate drives.
  - Radiated emissions, the transformer's primary-to-secondary capacitance (often the biggest common-mode path of an
    isolated converter), switch-node ringing and snubbers.
  - Leakage inductance is estimated; the estimate is shown beside the value the stage assumed but not enforced.
  - Ceramic capacitors: the DC-bias derating is a generic curve until you type the datasheet value.
  - PFC: continuous conduction only (no DCM near the line zero crossings, no CrCM).
  - LLC: direct frequency control only, no burst mode; the loop is deliberately slow.
  - Switching losses use a simple edge model; in LTspice the fitted FET switches faster than the program predicts,
    so the program is on the pessimistic side: by 10-30 % of the switching loss on the cases compared (a buck's open
    loop reads 7.7 % high in LTspice, a 300 W PFC loses 6.5 W less there). Which side is right needs a bench.
"No open problems" on all nine tabs means the checks the program has pass. It does not mean the design is validated:
build a prototype and measure it.

Keys and help
-------------
Ctrl+N / Ctrl+O / Ctrl+S    new / open / save
Help line                   the bottom line of every tab explains the tab; hover a box or a button and it explains
                            that item (assumptions, limits, how a number is computed)
View > Theme                light, dark or follow the system

Licence
-------
GPL-3.0-or-later; the full text is in LICENSE, and the source is in the project repository.

Updating
--------
Unzip the new version next to the old one and copy your data folder across (or keep the data folder and replace
only OpenPowerDesigner.exe).

Settings
--------
data\settings.txt, one key=value per line:
  theme=light | dark | system     View > Theme sets this too
  library=<path>                  put the library elsewhere (for example a network share)
  projects=<path>                 put projects elsewhere (for example your own folder)

Problems or questions
---------------------
Open an issue and attach the .opd project file with a note of the tab and the line that looks wrong, plus the program version (the
zip's name). The report (tab 9) lists every open problem with its text.
