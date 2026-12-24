use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonicalJsonError {
    DuplicateKey(String),
    UnsupportedType(&'static str),
}

impl fmt::Display for CanonicalJsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateKey(key) => write!(f, "duplicate object key: {key:?}"),
            Self::UnsupportedType(kind) => {
                write!(f, "unsupported JSON value type: {kind}")
            }
        }
    }
}

impl std::error::Error for CanonicalJsonError {}

/// Typed value accepted by the deterministic trust-envelope writer (D31).
///
/// Strings, integers, booleans, arrays and objects are representable. Floats
/// and null are intentionally absent so a caller cannot accidentally serialize
/// a platform-dependent number representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonValue {
    String(String),
    Integer(i128),
    Bool(bool),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn string(value: impl Into<String>) -> Self {
        Self::String(value.into())
    }

    pub fn integer(value: impl Into<i128>) -> Self {
        Self::Integer(value.into())
    }

    pub fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }

    pub fn array(values: Vec<JsonValue>) -> Self {
        Self::Array(values)
    }

    pub fn object(
        entries: impl IntoIterator<Item = (impl Into<String>, JsonValue)>,
    ) -> Result<Self, CanonicalJsonError> {
        let mut entries: Vec<(String, JsonValue)> = entries
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect();
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for pair in entries.windows(2) {
            if pair[0].0 == pair[1].0 {
                return Err(CanonicalJsonError::DuplicateKey(pair[0].0.clone()));
            }
        }
        Ok(Self::Object(entries))
    }

    /// Convert a `serde_json` value into the typed canonical model.
    ///
    /// Floats (including `1.0`) and null are rejected; booleans are supported.
    pub fn try_from_serde(value: &serde_json::Value) -> Result<Self, CanonicalJsonError> {
        match value {
            serde_json::Value::String(text) => Ok(Self::String(text.clone())),
            serde_json::Value::Number(number) => {
                if let Some(integer) = number.as_i64() {
                    Ok(Self::Integer(i128::from(integer)))
                } else if let Some(integer) = number.as_u64() {
                    Ok(Self::Integer(i128::from(integer)))
                } else {
                    Err(CanonicalJsonError::UnsupportedType("float"))
                }
            }
            serde_json::Value::Bool(value) => Ok(Self::Bool(*value)),
            serde_json::Value::Array(values) => {
                let mut out = Vec::with_capacity(values.len());
                for value in values {
                    out.push(Self::try_from_serde(value)?);
                }
                Ok(Self::Array(out))
            }
            serde_json::Value::Object(map) => {
                let mut out = Vec::with_capacity(map.len());
                for (key, value) in map {
                    out.push((key.clone(), Self::try_from_serde(value)?));
                }
                Ok(Self::Object(out))
            }
            serde_json::Value::Null => Err(CanonicalJsonError::UnsupportedType("null")),
        }
    }
}

pub fn to_canonical_bytes(value: &JsonValue) -> Result<Vec<u8>, CanonicalJsonError> {
    let mut out = Vec::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

pub fn write_canonical(value: &JsonValue, out: &mut Vec<u8>) -> Result<(), CanonicalJsonError> {
    match value {
        JsonValue::String(text) => write_string(text, out),
        JsonValue::Integer(number) => out.extend_from_slice(number.to_string().as_bytes()),
        JsonValue::Bool(true) => out.extend_from_slice(b"true"),
        JsonValue::Bool(false) => out.extend_from_slice(b"false"),
        JsonValue::Array(values) => {
            out.push(b'[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical(value, out)?;
            }
            out.push(b']');
        }
        JsonValue::Object(entries) => {
            let mut sorted: Vec<&(String, JsonValue)> = entries.iter().collect();
            sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            for pair in sorted.windows(2) {
                if pair[0].0 == pair[1].0 {
                    return Err(CanonicalJsonError::DuplicateKey(pair[0].0.clone()));
                }
            }
            out.push(b'{');
            for (index, (key, value)) in sorted.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_string(key, out);
                out.push(b':');
                write_canonical(value, out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn write_string(value: &str, out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(b'"');
    for ch in value.chars() {
        match ch {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{08}' => out.extend_from_slice(b"\\b"),
            '\u{0c}' => out.extend_from_slice(b"\\f"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            control if (control as u32) < 0x20 => {
                let code = control as u32;
                out.extend_from_slice(b"\\u00");
                out.push(HEX[((code >> 4) & 0x0f) as usize]);
                out.push(HEX[(code & 0x0f) as usize]);
            }
            other => {
                let mut buffer = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_object_keys_by_utf8_bytes_and_is_compact() {
        let value = JsonValue::object([
            ("b", JsonValue::integer(2)),
            ("é", JsonValue::string("unicode")),
            ("a", JsonValue::integer(1)),
            ("Z", JsonValue::string("upper")),
        ])
        .unwrap();
        let bytes = to_canonical_bytes(&value).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"Z":"upper","a":1,"b":2,"é":"unicode"}"#
        );
    }

    #[test]
    fn escapes_strings_minimally_and_controls_deterministically() {
        let text = "quote \" slash \\ nl \n tab \t back \u{08} form \u{0c} cr \r ctrl \u{01}\u{1f} utf8 é😀 del \u{7f}";
        let value = JsonValue::String(text.to_string());
        let bytes = to_canonical_bytes(&value).unwrap();
        let expected = "\"quote \\\" slash \\\\ nl \\n tab \\t back \\b form \\f cr \\r ctrl \\u0001\\u001f utf8 é😀 del \u{7f}\"";
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
    }

    #[test]
    fn nested_objects_and_arrays_keep_array_order() {
        let inner = JsonValue::object([
            ("z", JsonValue::integer(-7)),
            (
                "a",
                JsonValue::array(vec![
                    JsonValue::string("second"),
                    JsonValue::string("first"),
                    JsonValue::object([("k", JsonValue::integer(0))]).unwrap(),
                ]),
            ),
        ])
        .unwrap();
        let value =
            JsonValue::object([("payload", inner), ("schema", JsonValue::integer(1))]).unwrap();
        let bytes = to_canonical_bytes(&value).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"payload":{"a":["second","first",{"k":0}],"z":-7},"schema":1}"#
        );
    }

    #[test]
    fn golden_envelope_bytes_are_frozen() {
        let value = JsonValue::object([
            ("schema", JsonValue::integer(1)),
            ("item_id", JsonValue::string("demo")),
            ("content_root", JsonValue::string(format!("sha256:{}", "a".repeat(64)))),
            (
                "publisher",
                JsonValue::object([("key_id", JsonValue::string("rsa4096:abc"))]).unwrap(),
            ),
            (
                "payload",
                JsonValue::object([
                    ("id", JsonValue::string("demo")),
                    ("total_bytes", JsonValue::integer(3)),
                    ("files", JsonValue::array(vec![JsonValue::object([
                        ("path", JsonValue::string("a.txt")),
                        ("size", JsonValue::integer(3)),
                        ("sha256", JsonValue::string("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")),
                    ]).unwrap()])),
                ])
                .unwrap(),
            ),
        ])
        .unwrap();
        let bytes = to_canonical_bytes(&value).unwrap();
        let expected = format!(
            r#"{{"content_root":"sha256:{hex}","item_id":"demo","payload":{{"files":[{{"path":"a.txt","sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","size":3}}],"id":"demo","total_bytes":3}},"publisher":{{"key_id":"rsa4096:abc"}},"schema":1}}"#,
            hex = "a".repeat(64)
        );
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let value = JsonValue::Object(vec![
            ("a".to_string(), JsonValue::integer(1)),
            ("a".to_string(), JsonValue::integer(2)),
        ]);
        assert_eq!(
            to_canonical_bytes(&value),
            Err(CanonicalJsonError::DuplicateKey("a".to_string()))
        );
        assert_eq!(
            JsonValue::object([("a", JsonValue::integer(1)), ("a", JsonValue::integer(2))]),
            Err(CanonicalJsonError::DuplicateKey("a".to_string()))
        );

        let nested = JsonValue::Object(vec![(
            "outer".to_string(),
            JsonValue::Object(vec![
                ("b".to_string(), JsonValue::integer(1)),
                ("b".to_string(), JsonValue::integer(2)),
            ]),
        )]);
        assert_eq!(
            to_canonical_bytes(&nested),
            Err(CanonicalJsonError::DuplicateKey("b".to_string()))
        );
    }

    #[test]
    fn floats_are_not_representable_and_serde_conversion_rejects_them() {
        assert_eq!(
            JsonValue::try_from_serde(&serde_json::json!(1.5)),
            Err(CanonicalJsonError::UnsupportedType("float"))
        );
        assert_eq!(
            JsonValue::try_from_serde(&serde_json::json!(1.0)),
            Err(CanonicalJsonError::UnsupportedType("float"))
        );
        assert_eq!(
            JsonValue::try_from_serde(&serde_json::json!(null)),
            Err(CanonicalJsonError::UnsupportedType("null"))
        );
        assert_eq!(
            JsonValue::try_from_serde(&serde_json::json!({"n": 9007199254740993u64})).unwrap(),
            JsonValue::object([("n", JsonValue::integer(9_007_199_254_740_993i128))]).unwrap()
        );
    }

    #[test]
    fn booleans_are_canonical_and_supported() {
        assert_eq!(
            JsonValue::try_from_serde(&serde_json::json!({"gated": false, "ok": true})).unwrap(),
            JsonValue::object([
                ("gated", JsonValue::boolean(false)),
                ("ok", JsonValue::boolean(true)),
            ])
            .unwrap()
        );
        let value = JsonValue::object([
            ("gated", JsonValue::boolean(false)),
            ("redistributable", JsonValue::string("unknown")),
            ("ok", JsonValue::boolean(true)),
        ])
        .unwrap();
        assert_eq!(
            String::from_utf8(to_canonical_bytes(&value).unwrap()).unwrap(),
            r#"{"gated":false,"ok":true,"redistributable":"unknown"}"#
        );
    }
}
