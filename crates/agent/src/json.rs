//! Reading the fields of a JSON message.

use serde_json::Value;

/// The text of a field, or an empty text when the field is absent or holds
/// something else.
pub(crate) fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}
