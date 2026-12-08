// SPDX-License-Identifier: AGPL-3.0-only

//! Spreadsheets (XLSX, XLSB, XLS, ODS) with `calamine`: each sheet's name, then its rows,
//! cells separated by tabs.

use std::io::Cursor;

use calamine::{Data, Reader, open_workbook_auto_from_rs};

use crate::Sink;

pub(crate) fn extract(bytes: &[u8], sink: &mut Sink) -> Result<(), String> {
    let mut workbook =
        open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    for name in workbook.sheet_names() {
        let Ok(range) = workbook.worksheet_range(&name) else {
            continue;
        };
        sink.newline();
        sink.push(&name);
        for row in range.rows() {
            sink.newline();
            let mut first = true;
            for cell in row {
                if !first {
                    sink.push("\t");
                }
                first = false;
                if !matches!(cell, Data::Empty) {
                    sink.push(&cell.to_string());
                }
            }
            if sink.full() {
                return Ok(());
            }
        }
    }
    Ok(())
}
