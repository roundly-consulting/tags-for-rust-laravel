//! The API's request validation (the PHP twin's form requests): Laravel's rules and messages over
//! the JSON input, the attribute names from `tags::validation.attributes`.

use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::NAMESPACE;

/// The fields the PHP twin names through `validation.attributes`.
const NAMED: [&str; 12] = [
    "name",
    "description",
    "slug",
    "color",
    "icon",
    "parent",
    "position",
    "order",
    "children",
    "q",
    "limit",
    "on",
];

fn attribute(field: &str) -> String {
    if NAMED.contains(&field) {
        package_toolkit_for_rust_laravel::translation::trans(&format!("{NAMESPACE}::validation.attributes.{field}"))
    } else {
        field.replace('_', " ")
    }
}

/// Laravel's message for `rule` (the application's `validation.<rule>` line when it has one).
fn message(rule: &str, field: &str, replace: &[(&str, &str)]) -> String {
    let attribute = attribute(field);
    let mut all: Vec<(&str, &str)> = vec![("attribute", attribute.as_str())];
    all.extend_from_slice(replace);
    let key = format!("validation.{rule}");
    if package_toolkit_for_rust_laravel::translation::has(&key) {
        return package_toolkit_for_rust_laravel::translation::trans_with(&key, &all);
    }
    let template = match rule {
        "required" => "The :attribute field is required.",
        "present" => "The :attribute field must be present.",
        "string" => "The :attribute field must be a string.",
        "array" => "The :attribute field must be an array.",
        "integer" => "The :attribute field must be an integer.",
        "boolean" => "The :attribute field must be true or false.",
        "max.string" => "The :attribute field must not be greater than :max characters.",
        "min.string" => "The :attribute field must be at least :min characters.",
        "max.numeric" => "The :attribute field must not be greater than :max.",
        "min.numeric" => "The :attribute field must be at least :min.",
        "max.array" => "The :attribute field must not have more than :max items.",
        _ => "The selected :attribute is invalid.",
    };
    let mut text = template.to_owned();
    for (name, value) in all {
        text = text.replace(&format!(":{name}"), value);
    }
    text
}

/// The validated input of one request.
#[derive(Debug, Default)]
pub(crate) struct Input {
    values: Map<String, Value>,
    errors: InvalidInput,
}

/// The largest float PHP prints without an exponent (`1.0E+15` and up don't read as integers).
const PLAIN_FLOAT_LIMIT: f64 = 1e15;

/// A value as Laravel's `integer` rule (`FILTER_VALIDATE_INT`) reads it: a JSON float with no
/// fraction (`1.0`, `1e0`) counts, as PHP prints it as `1`; a string may carry a sign and
/// surrounding whitespace, but no leading zero.
pub(crate) fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| {
            let float = number.as_f64()?;
            // Exact: the fraction is zero and the value is under 2^50, so the cast is lossless.
            #[allow(clippy::cast_possible_truncation)]
            (float.fract() == 0.0 && float.abs() < PLAIN_FLOAT_LIMIT).then_some(float as i64)
        }),
        Value::String(text) => {
            let trimmed = text.trim();
            let digits = trimmed.strip_prefix(['-', '+']).unwrap_or(trimmed);
            if digits.is_empty()
                || !digits.bytes().all(|byte| byte.is_ascii_digit())
                || (digits.len() > 1 && digits.starts_with('0'))
            {
                return None;
            }
            trimmed.parse().ok()
        }
        _ => None,
    }
}

/// A value as Laravel's `boolean` rule reads it.
pub(crate) fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(text) => match text.as_str() {
            "0" | "false" => Some(false),
            "1" | "true" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

impl Input {
    pub(crate) fn new(values: Map<String, Value>) -> Self {
        Self {
            values,
            errors: InvalidInput::new(),
        }
    }

    fn fail(&mut self, field: &str, rule: &str, replace: &[(&str, &str)]) {
        self.errors.add(field, message(rule, field, replace));
    }

    /// The raw value (`None`: missing).
    pub(crate) fn get(&self, field: &str) -> Option<&Value> {
        self.values.get(field)
    }

    /// Whether the field was sent at all (`null` included).
    pub(crate) fn has(&self, field: &str) -> bool {
        self.values.contains_key(field)
    }

    /// Turns an integer into its text, as the PHP requests' `prepareForValidation` do.
    pub(crate) fn stringify(&mut self, field: &str) {
        if let Some(Value::Number(number)) = self.values.get(field)
            && number.is_i64()
        {
            let text = number.to_string();
            self.values.insert(field.to_owned(), Value::String(text));
        }
    }

    /// Turns integer list entries into text.
    pub(crate) fn stringify_list(&mut self, field: &str) {
        if let Some(Value::Array(items)) = self.values.get_mut(field) {
            for item in items {
                if let Value::Number(number) = item
                    && number.is_i64()
                {
                    *item = Value::String(number.to_string());
                }
            }
        }
    }

    fn missing(value: Option<&Value>) -> bool {
        match value {
            None | Some(Value::Null) => true,
            Some(Value::String(text)) => text.trim().is_empty(),
            Some(Value::Array(items)) => items.is_empty(),
            Some(_) => false,
        }
    }

    fn string_rules(&mut self, field: &str, value: &Value, min: Option<usize>, max: Option<usize>) {
        let Value::String(text) = value else {
            self.fail(field, "string", &[]);
            return;
        };
        let length = text.chars().count();
        if let Some(min) = min
            && length < min
        {
            self.fail(field, "min.string", &[("min", &min.to_string())]);
        }
        if let Some(max) = max
            && length > max
        {
            self.fail(field, "max.string", &[("max", &max.to_string())]);
        }
    }

    /// `nullable|string|max:N`.
    pub(crate) fn nullable_string(&mut self, field: &str, max: usize) {
        if let Some(value) = self.get(field).cloned()
            && !value.is_null()
        {
            self.string_rules(field, &value, None, Some(max));
        }
    }

    /// `required|string|min:N|max:M`.
    pub(crate) fn required_string(&mut self, field: &str, min: usize, max: usize) {
        if Self::missing(self.get(field)) {
            self.fail(field, "required", &[]);
            return;
        }
        if let Some(value) = self.get(field).cloned() {
            self.string_rules(field, &value, Some(min), Some(max));
        }
    }

    /// `present` (null allowed).
    pub(crate) fn present(&mut self, field: &str) -> bool {
        if self.has(field) {
            true
        } else {
            self.fail(field, "present", &[]);
            false
        }
    }

    /// `nullable|integer|min:A|max:B`.
    pub(crate) fn nullable_integer(&mut self, field: &str, min: i64, max: i64) {
        let Some(value) = self.get(field).cloned() else {
            return;
        };
        if value.is_null() {
            return;
        }
        let Some(number) = integer(&value) else {
            self.fail(field, "integer", &[]);
            return;
        };
        if number < min {
            self.fail(field, "min.numeric", &[("min", &min.to_string())]);
        }
        if number > max {
            self.fail(field, "max.numeric", &[("max", &max.to_string())]);
        }
    }

    /// `nullable|boolean`.
    pub(crate) fn nullable_boolean(&mut self, field: &str) {
        if let Some(value) = self.get(field)
            && !value.is_null()
            && boolean(value).is_none()
        {
            self.fail(field, "boolean", &[]);
        }
    }

    /// `nullable|in:...` over strings.
    pub(crate) fn nullable_in(&mut self, field: &str, allowed: &[&str]) {
        if let Some(value) = self.get(field)
            && !value.is_null()
            && !value.as_str().is_some_and(|text| allowed.contains(&text))
        {
            self.fail(field, "in", &[]);
        }
    }

    /// `nullable|array`.
    pub(crate) fn nullable_array(&mut self, field: &str) {
        if let Some(value) = self.get(field)
            && !value.is_null()
            && !value.is_object()
            && !value.is_array()
        {
            self.fail(field, "array", &[]);
        }
    }

    /// `present|array|max:N` with `field.*` `required|string|max:M`.
    pub(crate) fn string_list(&mut self, field: &str, max_items: usize, max_length: usize) {
        if !self.present(field) {
            return;
        }
        let Some(Value::Array(items)) = self.get(field).cloned() else {
            self.fail(field, "array", &[]);
            return;
        };
        if items.len() > max_items {
            self.fail(field, "max.array", &[("max", &max_items.to_string())]);
        }
        for (index, item) in items.iter().enumerate() {
            let path = format!("{field}.{index}");
            if Self::missing(Some(item)) {
                self.fail(&path, "required", &[]);
            } else {
                self.string_rules(&path, item, None, Some(max_length));
            }
        }
    }

    /// The translatable twin's `rules(field, required, ['max:N'])`: an array (`required` with
    /// one filled locale, else `sometimes`), and a nullable string of at most `max` characters per
    /// supported locale. `nullable` lets an update clear the field with `null`.
    pub(crate) fn translations(&mut self, field: &str, required: bool, nullable: bool, max: usize) {
        let value = self.get(field).cloned();
        match value {
            None if required => {
                self.fail(field, "required", &[]);
                return;
            }
            None => return,
            Some(Value::Null) if nullable => return,
            Some(Value::Null) if required => {
                self.fail(field, "required", &[]);
                return;
            }
            Some(Value::Object(_) | Value::Array(_)) => {}
            Some(_) => {
                self.fail(field, "array", &[]);
                return;
            }
        }
        let map = match self.get(field) {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        if required
            && !map
                .values()
                .any(|value| value.as_str().is_some_and(|text| !text.is_empty()))
        {
            let text = package_toolkit_for_rust_laravel::translation::trans("translatable::validation.filled");
            self.errors.add(field, text);
        }
        for locale in crate::names::locales() {
            if let Some(value) = map.get(&locale)
                && !value.is_null()
            {
                let path = format!("{field}.{locale}");
                self.string_rules(&path, value, None, Some(max));
            }
        }
    }

    /// The errors, when there are any.
    pub(crate) fn finish(self) -> Result<Validated, InvalidInput> {
        if self.errors.is_empty() {
            Ok(Validated { values: self.values })
        } else {
            Err(self.errors)
        }
    }
}

/// Input that passed its rules.
#[derive(Debug, Clone, Default)]
pub(crate) struct Validated {
    values: Map<String, Value>,
}

impl Validated {
    pub(crate) fn get(&self, field: &str) -> Option<&Value> {
        self.values.get(field)
    }

    pub(crate) fn has(&self, field: &str) -> bool {
        self.values.contains_key(field)
    }

    pub(crate) fn text(&self, field: &str) -> Option<&str> {
        self.get(field).and_then(Value::as_str)
    }

    pub(crate) fn int(&self, field: &str) -> Option<i64> {
        self.get(field).and_then(integer)
    }

    pub(crate) fn flag(&self, field: &str) -> bool {
        self.get(field).and_then(boolean).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn integers_read_as_filter_validate_int_does() {
        for (value, expected) in [
            (json!(1), Some(1)),
            (json!(1.0), Some(1)),
            (json!(-3.0), Some(-3)),
            (json!(1.5), None),
            (json!(1e15), None),
            (json!("+1"), Some(1)),
            (json!(" -2 "), Some(-2)),
            (json!("0"), Some(0)),
            (json!("05"), None),
            (json!("1.0"), None),
            (json!(""), None),
            (json!(true), None),
        ] {
            assert_eq!(integer(&value), expected, "{value}");
        }
    }
}
