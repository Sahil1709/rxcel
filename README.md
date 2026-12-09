# rxcel

A fast, memory-efficient spreadsheet written in Rust, with a familiar
spreadsheet layout (ribbon, Name Box, formula bar, grid, sheet tabs, status
bar) — that **never changes your data behind your back**.

Runs natively on Windows, macOS and Linux (egui/eframe).

![rxcel filtering and sorting a table, then scrolling through a 3-million-row CSV](docs/images/demo.gif)

| Formatting, tables and filters | Your data, exactly as written | No row limit |
|---|---|---|
| ![A formatted table with filter buttons, currency and dates](docs/images/formatted-table.png) | ![A CSV shown exactly as written: 007, SEPT1, MARCH1, 00123, true, 3/4/5](docs/images/messy-csv.png) | ![A 3,000,001-row CSV open in rxcel](docs/images/three-million-rows.png) |

## Download

**[⬇ Get the latest release](https://github.com/Sahil1709/rxcel/releases/latest)**,
then pick the file for your system from the *Assets* list:

| System | File | |
|---|---|---|
| **Windows** (recommended) | `rxcel-vX.Y.Z-setup-windows-x64.exe` | Installer: Start menu entry, optional desktop icon, "Open with rxcel" for `.csv`/`.xlsx`/…, uninstall from Settings ▸ Apps. |
| Windows (portable) | `rxcel-vX.Y.Z-windows-x64.zip` | No install: unzip anywhere and run `rxcel.exe`. |
| macOS (Apple Silicon) | `rxcel-vX.Y.Z-macos-arm64.tar.gz` | Single binary. |
| Linux (x86‑64) | `rxcel-vX.Y.Z-linux-x64.tar.gz` | Single binary. |

### Installing

**Windows.** Run the setup `.exe`. It installs for your user only, so no admin
rights are needed. The app isn't code-signed yet, so SmartScreen may say
*"Windows protected your PC"*: click **More info ▸ Run anyway**. To update,
run the newer installer over the old one.

**macOS.** Unpack, clear the download quarantine (the binary isn't signed yet)
and run it:

```sh
tar -xzf rxcel-*-macos-arm64.tar.gz
xattr -d com.apple.quarantine rxcel
./rxcel                     # or: ./rxcel data.csv
```

Optionally move it onto your PATH: `sudo mv rxcel /usr/local/bin/`.
Intel Macs aren't covered by the release builds; [build from source](#build-from-source).

**Linux.** Unpack and run:

```sh
tar -xzf rxcel-*-linux-x64.tar.gz
./rxcel                     # or: ./rxcel data.csv
```

Optionally `sudo mv rxcel /usr/local/bin/`. A normal desktop already has the
libraries it needs (GTK 3, xkbcommon, X11 or Wayland).

## Why — the bugs it fixes

| Problem in Excel | Why it happens | What rxcel does |
|---|---|---|
| `Año` becomes `AÃ±o` | Excel opens a CSV without a BOM in the system ANSI code page (Windows‑1252), not UTF‑8. | Honours the BOM, otherwise reads UTF‑8, otherwise detects legacy encodings (Windows‑1252/Latin‑1…). Saves back in the **same** encoding. If a new character can't be represented there, it saves UTF‑8 and tells you. |
| `true` becomes `TRUE` in your git diff | On load Excel converts the text to a boolean; on save it writes its own spelling. | A cell **is** its text. `true` is treated as a boolean by formulas but is written back as `true`. |
| `3/4/5`, `SEPT1`, `MARCH1` become dates; `0012` loses its zeros; card numbers become `4.11E+15` | Excel guesses types on import and stores the guess. | No guessing on import, ever. Only unambiguous ISO text (`2024-01-31`) is read as a date, and only inside formulas. `007` is the number 7 for `SUM`, and still `007` in the file. |
| 1,048,576 row limit | Fixed grid size in Excel's engine and file format. | No grid limit (rows are addressed with `u32`, ~4.29 billion). 3 million rows open in under 2 s. The `.xlsx` *file format* is still capped at 1,048,576 rows — rxcel tells you and suggests CSV instead of truncating. |

**Lossless round‑trip:** open a CSV and save it without edits → byte-identical
file (encoding, BOM, delimiter, quoting, line endings, ragged rows, trailing
newline). Edit one cell → the diff shows exactly that cell.

## Build from source

Needs [Rust](https://rustup.rs) (stable).

```sh
cargo run --release -p rxcel                 # empty workbook
cargo run --release -p rxcel -- data.csv     # open a file
cargo test --workspace                       # engine tests
```

Linux needs the usual windowing dev packages, e.g. on Debian/Ubuntu:
`sudo apt install libxkbcommon-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libgtk-3-dev`.

Release binary: `target/release/rxcel(.exe)`.

Windows installer: after the release build, run
`iscc installer/rxcel.iss` ([Inno Setup 6](https://jrsoftware.org/isinfo.php)).
It writes `dist/rxcel-setup-<version>-windows-x64.exe`.

## Features

- **Familiar layout:** ribbon (File, Home, Insert, Formulas, Data, View, plus
  contextual *Table Design* and *PivotTable Analyze* tabs), Name Box, formula
  bar, grid, sheet tabs, status bar with Sum/Average/Count, "X of Y records
  found" and a zoom slider.
- **Formatting** (display only — the stored text never changes): installed
  fonts (Calibri, Arial, Times New Roman… loaded on first use), size, bold,
  italic, underline, strikethrough, font and fill colour palettes, borders
  (all/outside/thick/double…), horizontal/vertical alignment, indent, wrap
  text, Merge & Center, number formats (General, Number, Currency, Accounting,
  dates, times, %, scientific, text, custom codes with `[Red]`, sections,
  thousands scaling), Increase/Decrease Decimal, Cell Styles gallery, Format
  Painter, Format Cells dialog (Ctrl+1), row heights and column widths, hide/unhide.
  Whole-column formatting is stored once, so formatting column A of a 3M-row
  sheet is instant.
- **Filters:** AutoFilter (Ctrl+Shift+L) with Excel-style drop-downs — sort,
  search box, value checklist with (Select All)/(Blanks), Text/Number filters
  (equals, contains, begins with, greater than, between…), "Filter by selected
  cell's value", Clear, Reapply. Filtered rows hide; copy skips them; the
  status bar counts records; `SUBTOTAL(109,…)` ignores them. Filtering 3M rows
  takes ~0.4 s.
- **Tables** (Ctrl+T / Format as Table): 21 styles (light/medium/dark × 7
  colours), header row, banded rows/columns, first/last column, filter buttons,
  Total Row with `SUBTOTAL`, auto-expand when you type below, rename, Convert
  to Range, Summarize with PivotTable.
- **PivotTables** (Insert ▸ PivotTable): a *PivotTable Fields* pane — tick
  fields or drag them into Filters/Columns/Rows/Values, Sum/Count/Average/Min/Max,
  report filters with value checklists, grand totals, Refresh. Items group
  case-insensitively like Excel. A 3M-row pivot computes in ~1.5 s. The result
  is written into ordinary cells, so it saves to any format.
- **Files:** CSV/TSV (any delimiter, auto-detected), `.xlsx`/`.xlsm` read & write
  **with formatting** (styles, number formats, borders, fills, merges, column
  widths, row heights, hidden rows/columns, frozen panes, AutoFilter with its
  conditions, tables and their styles), `.xls`/`.xlsb`/`.ods` read. Atomic saves.
  Drag & drop to open. Saving formatting into CSV asks first (CSV can't hold it).
- **Formulas:** `+ - * / ^ & % = <> < > <= >=`, cell/range/whole-column (`A:A`)/
  whole-row refs, cross-sheet refs (`'My Sheet'!A1`), 100+ functions including
  `SUM AVERAGE COUNT(A/BLANK/IF/IFS) SUMIF(S) AVERAGEIF(S) SUBTOTAL IF IFS IFERROR
  AND OR XLOOKUP VLOOKUP HLOOKUP INDEX MATCH TEXT TEXTJOIN CONCAT LEFT MID RIGHT
  FIND SEARCH SUBSTITUTE DATE TODAY EOMONTH ROUND…`. Circular references show
  `#CIRC!` instead of a silent 0.
- **Editing:** type-to-replace, F2, Alt+Enter line breaks, click cells to insert
  references while typing a formula, copy/cut/paste with formatting, Paste
  Special (values / formulas / formatting), fill handle (series or repeat),
  Ctrl+D / Ctrl+R, insert/delete rows & columns (formulas *and* formatting are
  shifted), sort (rows and their formatting stay together), find & replace,
  unlimited undo/redo — including every formatting change.

### Keyboard

Arrows / Shift+Arrows / Ctrl+Arrows, Enter/Tab (+Shift), PageUp/PageDown,
Ctrl+Home/End, F2, Delete, Backspace, Esc, Ctrl+C/X/V, Ctrl+Z/Y, Ctrl+S, F12,
Ctrl+O, Ctrl+N, Ctrl+F, Ctrl+H, Ctrl+G/F5, Ctrl+A, Ctrl+D, Ctrl+R, Ctrl+B/I/U,
Ctrl+5 (strikethrough), Ctrl+1 (Format Cells), Ctrl+Shift+L (filter),
Alt+Down (open filter), Ctrl+T (table), Ctrl+Shift+$ % # ! ~ (number formats),
Ctrl+9/0 (hide rows/columns), Ctrl+Shift+9/0 (unhide), Ctrl++ / Ctrl+-,
Ctrl+; (today), Alt+= (AutoSum), Ctrl+Space / Shift+Space, Ctrl+wheel (zoom), F9.

## Architecture

```
crates/
  rxcel-core/   engine, no GUI dependency — fully unit-tested
    address.rs    A1 refs, no grid limit
    value.rs      values + read-only interpretation of cell text
    sheet.rs      PackedRow storage (one boxed byte slice per row)
    formula/      lexer + Pratt parser, printer, ref rewriting, evaluator
    workbook.rs   edits as reversible ops (undo/redo), recalc, sort, find
    style.rs      cell styles (interned), presets, palettes
    numfmt.rs     number format codes
    format.rs     per-sheet formatting state: styles, sizes, hidden, merges,
                  AutoFilter, tables (copy-on-write, so undo is a snapshot)
    wb_format.rs  formatting / filter / table / pivot commands
    pivot.rs      single-pass pivot computation
    csv.rs        lossless CSV (encoding/dialect detection + exact writer)
    xlsx.rs       import (calamine) and export (rust_xlsxwriter) with formatting
    xlsx_layout.rs widths, heights, hidden rows, panes, filters, tables from sheet XML
    io.rs         open/save by extension, atomic writes
  rxcel-app/    egui front-end
    grid.rs       virtualised, custom-painted grid (scrolls by row index)
    ribbon.rs     ribbon, formula bar, sheet tabs, status bar
    dialogs.rs    Format Cells, Create Table/PivotTable, Custom AutoFilter…
    filter_ui.rs  filter drop-down
    pivot_ui.rs   PivotTable Fields pane
    fonts.rs      system font discovery, lazy loading
    app.rs        state, commands, shortcuts
```

Memory: each row is a single allocation encoding every field as
`varint(len<<1 | was_quoted) + utf8`, so a cell costs its text plus 1–2 bytes.
3,000,000 rows × 7 columns (198 MB CSV) uses ~460 MB in the running app
including the GPU/UI.

The grid is drawn from scratch each frame but only for visible cells, and its
scroll position is a row index rather than a float pixel offset — float-pixel
scroll views lose precision around a million rows.

## Not built yet

- Charts, conditional formatting, data validation, comments, pictures, named
  ranges and structured references (`Table1[Column]`), array/spill formulas.
- PivotTables are saved to `.xlsx` as their values and formatting, not as live
  Excel pivot objects; a pivot loaded from `.xlsx` is static.
- Table column filters are not written into `.xlsx` (the filtered rows are
  saved hidden); sheet AutoFilter conditions are.
- Theme colours in imported `.xlsx` files fall back to defaults when a file
  only references a theme slot.
- Incremental recalculation (every edit recalculates all formulas; instant
  for CSV editing with no formulas, noticeable with very large formula sets).
- Formula autocomplete / argument tooltips, multiple windows, printing.
- CSV files store formulas as their text (`=SUM(A1:A3)`), which keeps the
  round-trip lossless; "export values only" is a future option.

## Releases

Push a tag such as `v0.2.0`: `.github/workflows/release.yml` builds and tests
on Windows, macOS and Linux and attaches `rxcel-<tag>-<platform>` packages to a
GitHub Release. The app icon is generated by `assets/make_icon.py`.
