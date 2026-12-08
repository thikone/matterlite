// SPDX-License-Identifier: AGPL-3.0-only

//! PDF text with `pdf-extract`. Scanned PDFs have no text (an empty result, not an error);
//! PDFs locked with a password fail.

use crate::Sink;

pub(crate) fn extract(bytes: &[u8], sink: &mut Sink) -> Result<(), String> {
    let text = pdf_extract::extract_text_from_mem(bytes).map_err(|error| error.to_string())?;
    sink.push(text.trim());
    Ok(())
}
