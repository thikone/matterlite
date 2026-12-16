// SPDX-License-Identifier: AGPL-3.0-only

//! An interactive dialog's values (M7 step 6): checking them as the webapp's classic dialog
//! does before sending (`interactive_dialog.tsx`, `dialog_conversion.ts`), and the
//! submission the server passes to the integration.

use std::collections::HashMap;

use mm_model::DialogElement;
use serde_json::{Map, Value};

/// What a field holds.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    /// `text` and `textarea`.
    Text(String),
    /// `bool`.
    Bool(bool),
    /// `select` and `radio`: the chosen option's value.
    Choice(Option<String>),
}

impl FieldValue {
    /// A field's value when the dialog opens: its `default`.
    pub fn initial(element: &DialogElement) -> Self {
        match element.element_type.as_str() {
            "bool" => Self::Bool(matches!(element.default.as_str(), "true" | "1")),
            "select" | "radio" => {
                Self::Choice(Some(element.default.clone()).filter(|value| !value.is_empty()))
            }
            _ => Self::Text(element.default.clone()),
        }
    }
}

/// The submission, or the message for each field that isn't right (by name).
pub fn submission(
    elements: &[DialogElement],
    values: &HashMap<String, FieldValue>,
) -> Result<Map<String, Value>, HashMap<String, String>> {
    let mut submission = Map::new();
    let mut errors = HashMap::new();
    for element in elements {
        let value = values
            .get(&element.name)
            .cloned()
            .unwrap_or_else(|| FieldValue::initial(element));
        match check(element, &value) {
            Err(message) => {
                errors.insert(element.name.clone(), message);
            }
            Ok(Some(value)) => {
                submission.insert(element.name.clone(), value);
            }
            Ok(None) => {}
        }
    }
    if errors.is_empty() {
        Ok(submission)
    } else {
        Err(errors)
    }
}

/// One field: its submitted value (none for an empty optional choice), or why it's wrong.
fn check(element: &DialogElement, value: &FieldValue) -> Result<Option<Value>, String> {
    match value {
        FieldValue::Bool(on) => {
            // A required checkbox must be ticked (the webapp's classic dialog).
            if !element.optional && !on {
                return Err("This field is required.".to_owned());
            }
            Ok(Some(Value::Bool(*on)))
        }
        FieldValue::Choice(choice) => match choice {
            Some(choice) => Ok(Some(Value::String(choice.clone()))),
            None if element.optional => Ok(None),
            None => Err("This field is required.".to_owned()),
        },
        FieldValue::Text(text) => {
            let text = text.trim();
            if text.is_empty() {
                return if element.optional {
                    Ok(Some(Value::String(String::new())))
                } else {
                    Err("This field is required.".to_owned())
                };
            }
            let length = text.chars().count();
            if element.min_length > 0 && length < element.min_length {
                return Err(format!(
                    "Must be at least {} characters.",
                    element.min_length
                ));
            }
            if element.max_length > 0 && length > element.max_length {
                return Err(format!(
                    "Must be no more than {} characters.",
                    element.max_length
                ));
            }
            match element.subtype.as_str() {
                "number" => text
                    .parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(|number| {
                        // Whole numbers go as integers, as `Number(value)` would print them.
                        Some(match text.parse::<i64>() {
                            Ok(whole) => Value::from(whole),
                            Err(_) => Value::Number(number),
                        })
                    })
                    .ok_or_else(|| "Must be a number.".to_owned()),
                "email" if !text.contains('@') => Err("Must be a valid email address.".to_owned()),
                "url" if !(text.starts_with("http://") || text.starts_with("https://")) => {
                    Err("Must be a valid URL.".to_owned())
                }
                _ => Ok(Some(Value::String(text.to_owned()))),
            }
        }
    }
}

#[cfg(test)]
#[path = "dialog_form_tests.rs"]
mod tests;
