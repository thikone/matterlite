// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::json;

use super::*;

fn element(value: serde_json::Value) -> DialogElement {
    serde_json::from_value(value).unwrap()
}

fn values(pairs: &[(&str, FieldValue)]) -> HashMap<String, FieldValue> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

#[test]
fn defaults_fill_the_fields() {
    let bool_field = element(json!({"name": "ok", "type": "bool", "default": "true"}));
    assert_eq!(FieldValue::initial(&bool_field), FieldValue::Bool(true));
    let select = element(json!({"name": "s", "type": "select", "default": ""}));
    assert_eq!(FieldValue::initial(&select), FieldValue::Choice(None));
    let text = element(json!({"name": "t", "type": "text", "default": "hi"}));
    assert_eq!(FieldValue::initial(&text), FieldValue::Text("hi".into()));
}

#[test]
fn a_valid_form_becomes_the_submission() {
    let elements = vec![
        element(json!({"name": "name", "type": "text"})),
        element(json!({"name": "count", "type": "text", "subtype": "number"})),
        element(json!({"name": "notify", "type": "bool", "optional": true})),
        element(json!({"name": "size", "type": "radio",
                       "options": [{"text": "S", "value": "s"}]})),
        element(
            json!({"name": "who", "type": "select", "data_source": "users",
                       "optional": true}),
        ),
    ];
    let submission = submission(
        &elements,
        &values(&[
            ("name", FieldValue::Text("  Ada ".into())),
            ("count", FieldValue::Text("3".into())),
            ("notify", FieldValue::Bool(false)),
            ("size", FieldValue::Choice(Some("s".into()))),
        ]),
    )
    .unwrap();
    assert_eq!(
        Value::Object(submission),
        json!({"name": "Ada", "count": 3, "notify": false, "size": "s"}),
        "trimmed text, a number, the empty optional choice left out"
    );
}

#[test]
fn wrong_fields_get_their_messages() {
    let elements = vec![
        element(json!({"name": "name", "type": "text", "min_length": 3, "max_length": 5})),
        element(json!({"name": "count", "type": "text", "subtype": "number"})),
        element(json!({"name": "mail", "type": "text", "subtype": "email"})),
        element(json!({"name": "site", "type": "text", "subtype": "url"})),
        element(json!({"name": "pick", "type": "select"})),
        element(json!({"name": "agree", "type": "bool"})),
        element(json!({"name": "note", "type": "textarea", "optional": true})),
    ];
    let errors = submission(
        &elements,
        &values(&[
            ("name", FieldValue::Text("Al".into())),
            ("count", FieldValue::Text("three".into())),
            ("mail", FieldValue::Text("ada.example.com".into())),
            ("site", FieldValue::Text("example.com".into())),
        ]),
    )
    .unwrap_err();
    assert_eq!(errors["name"], "Must be at least 3 characters.");
    assert_eq!(errors["count"], "Must be a number.");
    assert_eq!(errors["mail"], "Must be a valid email address.");
    assert_eq!(errors["site"], "Must be a valid URL.");
    assert_eq!(errors["pick"], "This field is required.");
    assert_eq!(errors["agree"], "This field is required.");
    assert!(!errors.contains_key("note"), "optional and empty is fine");

    let long = submission(
        &elements[..1],
        &values(&[("name", FieldValue::Text("Adalberta".into()))]),
    )
    .unwrap_err();
    assert_eq!(long["name"], "Must be no more than 5 characters.");
}
