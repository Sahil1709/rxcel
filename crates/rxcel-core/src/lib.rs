//! rxcel-core: the spreadsheet engine behind rxcel.
//!
//! Design rules:
//! 1. A cell's text is the source of truth and is never rewritten behind the
//!    user's back (no auto-dates, no `true` -> `TRUE`, no lost leading zeros).
//! 2. Files round-trip byte-for-byte when untouched (encoding, BOM, delimiter,
//!    quoting, line endings).
//! 3. No artificial row/column limit; storage is compact (see [`sheet`]).

pub mod address;
pub mod csv;
pub mod date;
pub mod format;
pub mod formula;
pub mod io;
pub mod numfmt;
pub mod pivot;
pub mod sheet;
pub mod style;
pub mod value;
pub mod wb_format;
pub mod workbook;
pub mod xlsx;
pub mod xlsx_layout;

pub use address::{col_name, parse_a1, parse_range, CellPos, CellRange};
pub use sheet::{PackedRow, Sheet};
pub use style::{CellStyle, Rgb, StylePatch};
pub use value::{ErrorKind, Value};
pub use wb_format::FilterTarget;
pub use workbook::{CellDisplay, CellKind, FindOptions, SelectionStats, Workbook};
