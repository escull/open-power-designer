# Where the library figures and the magnetics constants come from

Checked 2026-12-20. The figures were typed from public documents; the documents themselves are not copied here.
Ferroxcube and Magnetics are their owners' trademarks. Neither company has reviewed or endorsed these tables.
Check a figure against the current document before relying on it: several of these are old revisions.

## 1. Shipped tables (`release/seed`)

| Table | Document | Read from |
|---|---|---|
| `materials.csv` (3C90, 3C94, 3F3, 3F4) | Ferroxcube material specifications, 2008-09-01 | [3C90](https://ee6131b.mit.edu/document/3c90.pdf), [3C94](https://cdn.components.ru/media/PDF/3997862.pdf), [3F3](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/3f3.pdf), [3F4](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/3f4.pdf) |
| `fits.csv` | Ferroxcube application note *Design of Planar Power Transformers*, table 1 | [Elna Magnetics copy](https://elnamagnetics.com/wp-content/uploads/library/Ferroxcube-Documents/Design_of_Planar_Power_Transformers.pdf) |
| `cores.csv` (ETD29 to ETD59) | Ferroxcube core and coil former data sheets: 2008-09-01, except ETD34 (2002-02-01) and ETD59 (2000-04-20) | [ETD29](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/etd29.pdf), [ETD34](https://sy-dep-epc-lpc.web.cern.ch/components/datasheets/epc-lpc%20(converters)/ETD34%20(FERROXCUBE).pdf), [ETD39](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/etd39.pdf), [ETD44](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/etd44.pdf), [ETD49](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/etd49.pdf), [ETD54](https://web.eecs.utk.edu/~dcostine/ECE482/components/magnetics/etd54.pdf), [ETD59](https://www.thierry-lequeu.fr/data/ETD59.pdf) |
| `powder_materials.csv`, `powder_cores.csv` | Magnetics *Powder Core Catalog* 2017: bias fit p. 34, loss fit p. 46, core data pages | [mag-inc.com](https://www.mag-inc.com/Media/Magnetics/File-Library/Product%20Literature/Powder%20Core%20Literature/2017-Magnetics-Powder-Core-Catalog.pdf) |

How figures were converted:

- **Loss fit.** The note gives mW/cm³ (= kW/m³); the library uses W/m³, so `cm` is 1000 times the printed value.
- **Coil former.** `lleg` is twice the window depth of one core half. `hw` is winding area divided by minimum width.
- **Powder bias fit.** The catalog uses ampere-turns per cm; the table is in oersted, as the library's format is.
- **Powder loss fit.** Only the higher-frequency set (above 9, 10 or 25 kHz by material) is shipped.

What the test `shipped_seed_matches_the_published_figures` checks, and what it shows:

- The ferrite fits give an ETD29 core loss within the data sheet's limit for 3C90 and 3C94, and about 5 % above it
  for 3F3. They read high against the typical figures on the material sheets (3C90 at 100 kHz, 100 mT: about 114
  against "up to 80" kW/m³), so treat core loss as on the safe side.
- The powder fits reproduce the catalog's own material table (field for 80 % and 50 % of µi, loss at 100 mT).

Left out on purpose: resistivity (the sheets give one DC value; the loss fits already include what the maker
measured), 3C30, Magnetics ferrites, and core shapes other than ETD and powder toroids.

## 2. Model constants in `magnetics.rs`

| Constant or formula | Status |
|---|---|
| Core loss `cm·f^x·B^y·(ct2·T² − ct1·T + ct)` | **Sourced:** the Ferroxcube note above, equation 3 |
| Thermal resistance `30.5e-3·Ve^-0.54` (Ve in m³), which is `53·Ve^-0.54` with Ve in cm³ | **Secondary sources only:** quoted by [Encyclopedia Magnetica](https://www.e-magnetica.pl/doku.php/thermal_resistance) for EE, EI, ETD and EC transformers; [WC Magnetics](https://www.wcmagnetics.com/wp-content/uploads/2015/02/appnote11.28.10.pdf) quotes `53·Ve^-0.53`. Both seen as search summaries, not read; no primary document found |
| Fringing `1 + lg/√Ae·ln(2·Lleg/lg)` | Textbook form (McLyman, *Transformer and Inductor Design Handbook*); not re-read for this note |
| Copper resistivity 1.724e-8 Ω·m, 0.393 %/K | Standard annealed copper (IEC 60028) |
| Insulated diameter of enamelled wire | **Sourced:** grade 2 maximum overall diameters of IEC 60317-0-1, 0.036 to 1.32 mm, as tabulated by [Heermann GmbH](https://mikrocontroller.net/attachment/413593/Kupferlackdraehte-Allgemeine-Anforderungen-nach-DIN-EN-IEC-60317-0-1.pdf) from DIN EN 60317-0-1 (09/2014); the 47 sizes up to 0.5 mm that [Elektrisola](https://www.elektrisola.com/Attachments/TechnicalDataBySize/ELEKTRISOLA_EnCuWire_IECJIS_Datasheet_eng.pdf) also lists agree. **Above 1.32 mm, not sourced:** the build of the 1.32 mm size (0.102 mm) is carried on |
| AC resistance of windings | **Sourced:** Dowell, *Proc. IEE* 113(8):1387-1394, 1966, [doi](https://doi.org/10.1049/piee.1966.0236), in the form given on [Wikipedia](https://en.wikipedia.org/wiki/Proximity_effect_(electromagnetism)). The paper itself was not read. Field position, litz as a square stack of strands and the porosity are our application of it |
| Build bulge 1.07 | **No source found.** Our own allowance |

The layer factors and optimum-diameter formula of earlier versions are gone (2026-12-20).
