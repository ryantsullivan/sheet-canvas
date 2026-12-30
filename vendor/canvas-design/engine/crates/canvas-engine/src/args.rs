//! Holds a call of a tool to the tool's schema. An argument of another kind, or one with a name that
//! means nothing, would otherwise be left out without a word, and Claude would think that it was done.
//!
//! It reads `type`, `enum`, `anyOf`, `properties`, `additionalProperties` and `items`. An object that lists its
//! properties takes no others, unless it has `additionalProperties`.

use serde_json::{Map, Value};

/// What is wrong with the arguments, or nothing. A field that is null counts as left out, and one that is
/// missing is for the tool to miss.
pub(crate) fn problem(schema: &Value, args: &Value) -> Option<String> {
    let args = if args.is_null() { &Value::Object(Map::new()) } else { args };
    wrong(schema, args, "").map(|why| format!("Nothing was done. {why}"))
}

fn wrong(schema: &Value, value: &Value, at: &str) -> Option<String> {
    let name = if at.is_empty() { "The call".into() } else { format!("`{at}`") };
    if let Some(all) = schema["enum"].as_array().filter(|all| !all.contains(value)) {
        let all: Vec<_> = all.iter().map(Value::to_string).collect();
        return Some(format!("{name} must be one of {}.", all.join(", ")));
    }
    if let Some(ways) = schema["anyOf"].as_array() {
        let whys: Option<Vec<_>> =
            ways.iter().map(|way| wrong(way, value, at).map(|why| (way, why))).collect();
        if let Some(whys) = whys.filter(|whys| !whys.is_empty()) {
            // What is wrong with the one it was meant to be says more than that it is not the others.
            let meant = whys.iter().find(|(way, _)| kinds(way).iter().any(|kind| is(kind, value)));
            return Some(match meant {
                Some((_, why)) => why.clone(),
                None => {
                    let all: Vec<_> = ways.iter().flat_map(kinds).map(called).collect();
                    format!("{name} must be {}.", all.join(" or "))
                }
            });
        }
    }
    let kinds = kinds(schema);
    if !kinds.is_empty() && !kinds.iter().any(|kind| is(kind, value)) {
        let kinds: Vec<_> = kinds.iter().map(|kind| called(kind)).collect();
        return Some(format!("{name} must be {}.", kinds.join(" or ")));
    }
    match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| wrong(&schema["items"], item, &format!("{at}[{index}]"))),
        Value::Object(fields) => {
            let known = schema["properties"].as_object();
            fields.iter().find_map(|(key, value)| {
                let at = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
                match (known.and_then(|known| known.get(key)), known) {
                    (Some(_), _) if value.is_null() => None,
                    (Some(schema), _) => wrong(schema, value, &at),
                    (None, Some(known))
                        if matches!(
                            schema.get("additionalProperties"),
                            None | Some(Value::Bool(false))
                        ) =>
                    {
                        let known: Vec<_> = known.keys().map(|key| format!("`{key}`")).collect();
                        let known = if known.is_empty() {
                            "Nothing can be given".into()
                        } else {
                            format!("There is {}", known.join(", "))
                        };
                        Some(format!("`{at}` means nothing here. {known}."))
                    }
                    _ => wrong(&schema["additionalProperties"], value, &at),
                }
            })
        }
        _ => None,
    }
}

fn kinds(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(kind) => vec![kind],
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

fn is(kind: &str, value: &Value) -> bool {
    match kind {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn called(kind: &str) -> &str {
    match kind {
        "string" => "text",
        "number" => "a number",
        "integer" => "a whole number",
        "boolean" => "true or false",
        "array" => "a list",
        "object" => "an object",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn says_what_is_wrong_and_where() {
        let card = json!({ "type": "object", "properties": { "id": { "type": "string" }, "seconds": { "type": "number" } } });
        let track = json!({ "type": ["object", "null"] });
        let schema = json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "fps": { "enum": [30, 60] },
                "change": { "type": "array", "items": card },
                "tracks": { "type": "object", "additionalProperties": track },
                "height": { "type": "integer" }
            }
        });
        let says = |args: Value| problem(&schema, &args).unwrap_or_default();
        assert_eq!(says(json!({ "path": "a", "fps": 30, "height": null })), "");
        assert_eq!(says(json!({ "tracks": { "a": null, "b": { "x": [[0, 1]] } } })), "");
        assert_eq!(says(Value::Null), "");
        assert_eq!(
            says(json!({ "height": "720" })),
            "Nothing was done. `height` must be a whole number."
        );
        assert_eq!(says(json!({ "fps": 24 })), "Nothing was done. `fps` must be one of 30, 60.");
        assert_eq!(says(json!({ "change": "a" })), "Nothing was done. `change` must be a list.");
        assert_eq!(
            says(json!({ "change": [{ "id": "a", "length": 2 }] })),
            "Nothing was done. `change[0].length` means nothing here. There is `id`, `seconds`."
        );
        assert_eq!(
            says(json!({ "tracks": { "a": "gone" } })),
            "Nothing was done. `tracks.a` must be an object or null."
        );
    }

    #[test]
    fn takes_one_of_several_and_nothing_else() {
        let point = json!({
            "type": "object",
            "properties": { "item": { "type": "string" }, "side": { "enum": ["top", "left"] } },
            "additionalProperties": false
        });
        let end = json!({ "anyOf": [{ "type": "string" }, point] });
        let schema = json!({ "type": "object", "properties": { "from": end } });
        let says = |from: Value| problem(&schema, &json!({ "from": from })).unwrap_or_default();
        assert_eq!(says(json!("a")), "");
        assert_eq!(says(json!({ "item": "a", "side": "top" })), "");
        assert_eq!(
            says(json!({ "item": "a", "sides": "top" })),
            "Nothing was done. `from.sides` means nothing here. There is `item`, `side`."
        );
        assert_eq!(says(json!(5)), "Nothing was done. `from` must be text or an object.");
    }
}
