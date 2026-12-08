// SPDX-License-Identifier: AGPL-3.0-only

//! Jupyter notebooks: each cell's source, then its text outputs, read from the JSON as is
//! (the viewer's `ipynb_parser` makes formatted text for showing, which search doesn't need).

use serde_json::Value;

use crate::Sink;

/// A notebook string: one string, or a list of lines.
fn lines(value: &Value, sink: &mut Sink) {
    match value {
        Value::String(text) => sink.push(text),
        Value::Array(parts) => {
            for part in parts {
                if let Value::String(text) = part {
                    sink.push(text);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn extract(bytes: &[u8], sink: &mut Sink) -> Result<(), String> {
    let notebook: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let cells = notebook
        .get("cells")
        .and_then(Value::as_array)
        .ok_or("Not a notebook: no cells")?;
    for cell in cells {
        if let Some(source) = cell.get("source") {
            sink.newline();
            lines(source, sink);
        }
        for output in cell
            .get("outputs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let text = output
                .get("text")
                .or_else(|| output.get("data").and_then(|data| data.get("text/plain")));
            if let Some(text) = text {
                sink.newline();
                lines(text, sink);
            }
        }
        if sink.full() {
            break;
        }
    }
    Ok(())
}
