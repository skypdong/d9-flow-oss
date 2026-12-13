//! Shared closed schema evaluator for artifact review and model-free analysis fixtures.
use serde_json::Value;

/**
 * Validates the supported subset used by the repository-owned role schemas, including required/enums/extra keys.
 */
pub(crate) fn schema_valid(schema: &Value, value: &Value) -> bool {
    let typed = match schema["type"].as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.as_f64().is_some_and(|value| value.fract() == 0.0),
        Some("number") => value.is_number(),
        Some("null") => value.is_null(),
        None => true,
        _ => false,
    };
    if !typed
        || schema["enum"]
            .as_array()
            .is_some_and(|allowed| !allowed.contains(value))
    {
        return false;
    }
    if let Some(number) = value.as_f64()
        && (schema["minimum"]
            .as_f64()
            .is_some_and(|minimum| number < minimum)
            || schema["maximum"]
                .as_f64()
                .is_some_and(|maximum| number > maximum))
    {
        return false;
    }
    if let Some(text) = value.as_str()
        && schema["minLength"]
            .as_u64()
            .is_some_and(|minimum| (text.chars().count() as u64) < minimum)
    {
        return false;
    }
    if let Some(items) = value.as_array() {
        if schema["minItems"]
            .as_u64()
            .is_some_and(|minimum| (items.len() as u64) < minimum)
            || schema["maxItems"]
                .as_u64()
                .is_some_and(|maximum| items.len() as u64 > maximum)
        {
            return false;
        }
        if !schema["items"].is_null()
            && items
                .iter()
                .any(|item| !schema_valid(&schema["items"], item))
        {
            return false;
        }
    }
    if let Some(object) = value.as_object() {
        if schema["required"].as_array().is_some_and(|required| {
            required
                .iter()
                .any(|key| key.as_str().is_none_or(|key| !object.contains_key(key)))
        }) {
            return false;
        }
        let properties = schema["properties"].as_object();
        for (key, child) in object {
            if let Some(child_schema) = properties.and_then(|properties| properties.get(key)) {
                if !schema_valid(child_schema, child) {
                    return false;
                }
            } else if schema["additionalProperties"] == false {
                return false;
            }
        }
    }
    true
}
/**
 * Fails closed if repository schema changes introduce validation constructs this evaluator does not implement.
 */
pub(crate) fn schema_supported(schema: &Value) -> bool {
    let Some(object) = schema.as_object() else {
        return false;
    };
    if object.keys().any(|key| {
        ![
            "$schema",
            "$id",
            "title",
            "description",
            "default",
            "type",
            "enum",
            "required",
            "properties",
            "additionalProperties",
            "items",
            "minLength",
            "minItems",
            "maxItems",
            "minimum",
            "maximum",
        ]
        .contains(&key.as_str())
    }) {
        return false;
    }
    if let Some(kind) = schema.get("type")
        && kind.as_str().is_none_or(|kind| {
            ![
                "object", "array", "string", "boolean", "integer", "number", "null",
            ]
            .contains(&kind)
        })
    {
        return false;
    }
    if let Some(properties) = schema["properties"].as_object()
        && properties.values().any(|child| !schema_supported(child))
    {
        return false;
    }
    if let Some(items) = schema.get("items")
        && !schema_supported(items)
    {
        return false;
    }
    if let Some(additional) = schema.get("additionalProperties")
        && !additional.is_boolean()
    {
        return false;
    }
    true
}
