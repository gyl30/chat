use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Value, json};

pub const MAX_REQUEST_SIZE: usize = 65_536;

/// 这些字符经大小写转换后不变，也不会由其他字符的小写映射产生。
pub fn literal_query(text: &str) -> bool {
    text.chars().all(|c| matches!(c, '0'..='9' | ' ' | '\u{3000}'..='\u{303f}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'))
}

pub fn directional(c: char) -> bool {
    matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}

pub fn valid_username(username: &str) -> bool {
    !username.is_empty()
        && username.len() <= 64
        && username.trim() == username
        && !username
            .chars()
            .any(|c| c.is_control() || matches!(c, '@' | '\u{2028}' | '\u{2029}') || directional(c))
}

pub fn valid_password(password: &str) -> bool {
    !password.is_empty() && password.len() <= 72 && !password.contains('\0')
}

pub fn mention_word(c: char) -> bool {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

    matches!(c, '@' | '_')
        || matches!(
            c.general_category_group(),
            GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number
        )
}

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params})
}

pub fn failure(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

pub fn notification(method: &str, params: Value) -> Value {
    let params = if params.is_null() { json!({}) } else { params };
    json!({"jsonrpc":"2.0", "method":method, "params":params})
}

#[derive(Debug)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

#[derive(Default)]
struct Envelope<'a> {
    version: Option<&'a RawValue>,
    method: Option<&'a RawValue>,
    id: Option<&'a RawValue>,
    params: Option<&'a RawValue>,
    reading_params: bool,
}

impl<'a> Visitor<'a> for &mut Envelope<'a> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON-RPC object")
    }
    fn visit_map<M: MapAccess<'a>>(self, mut map: M) -> Result<(), M::Error> {
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "jsonrpc" => self.version = Some(map.next_value()?),
                "id" => self.id = Some(map.next_value()?),
                "method" => self.method = Some(map.next_value()?),
                "params" => {
                    self.reading_params = true;
                    self.params = Some(map.next_value()?);
                    self.reading_params = false;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

impl Request {
    pub fn parse(input: &str) -> Result<Option<Self>, Value> {
        let mut decoder = serde_json::Deserializer::from_str(input);
        let mut envelope = Envelope::default();
        let parsed = decoder
            .deserialize_map(&mut envelope)
            .and_then(|_| decoder.end());
        let id = envelope
            .id
            .map(|v| serde_json::from_str::<Value>(v.get()))
            .transpose()
            .map_err(|_| failure(Value::Null, -32600, "Invalid Request"))?;
        if id
            .as_ref()
            .is_some_and(|v| !(v.is_string() || v.is_number() || v.is_null()))
        {
            return Err(failure(Value::Null, -32600, "Invalid Request"));
        }
        let invalid = || failure(id.clone().unwrap_or_default(), -32600, "Invalid Request");
        let invalid_params = || failure(id.clone().unwrap_or_default(), -32602, "Invalid params");
        if let Err(err) = parsed {
            if err.is_data() {
                return Err(invalid());
            }
            let token = input
                .split('\n')
                .nth(err.line().saturating_sub(1))
                .and_then(|s| s.as_bytes().get(err.column().saturating_sub(1)));
            if envelope.reading_params
                && !err.is_eof()
                && token.is_some_and(u8::is_ascii_alphanumeric)
            {
                return Err(invalid_params());
            }
            return Err(failure(Value::Null, -32700, "Parse error"));
        }
        let string = |v: &RawValue| serde_json::from_str::<String>(v.get()).ok();
        if envelope.version.and_then(string).as_deref() != Some("2.0") {
            return Err(invalid());
        }
        let method = envelope.method.and_then(string).ok_or_else(invalid)?;
        let params = match envelope.params {
            None => json!({}),
            Some(raw) if raw.get().starts_with(['{', '[']) => {
                serde_json::from_str(raw.get()).map_err(|_| invalid_params())?
            }
            _ => return Err(invalid()),
        };
        Ok(id.map(|id| Self { id, method, params }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn literal_search_is_closed_under_unicode_lowercasing() {
        let mut buf = [0; 4];
        for c in char::MIN..=char::MAX {
            let literal = super::literal_query(c.encode_utf8(&mut buf));
            for lower in c.to_lowercase() {
                if literal || super::literal_query(lower.encode_utf8(&mut buf)) {
                    assert_eq!(lower, c);
                }
            }
        }
    }

    use super::*;

    #[test]
    fn account_fields_follow_utf8_byte_limits_and_text_rules() {
        assert!(valid_username("甲 乙"));
        assert!(valid_username(&"🦀".repeat(16)));
        assert!(!valid_username(&format!("{}x", "🦀".repeat(16))));
        for name in [
            "",
            " 甲",
            "甲\u{3000}",
            "甲@乙",
            "a\tb",
            "a\u{2028}b",
            "a\u{2067}b",
        ] {
            assert!(!valid_username(name), "{name:?}");
        }
        assert!(valid_password(&"甲".repeat(24)));
        assert!(!valid_password(&format!("{}x", "甲".repeat(24))));
        assert!(!valid_password(""));
        assert!(!valid_password("a\0b"));
    }

    #[test]
    fn notifications_always_carry_a_params_object() {
        assert_eq!(
            notification("contacts_changed", Value::Null),
            json!({"jsonrpc":"2.0","method":"contacts_changed","params":{}})
        );
    }

    #[test]
    fn distinguishes_notifications_from_null_ids() {
        assert!(
            Request::parse(r#"{"jsonrpc":"2.0","method":"example"}"#)
                .unwrap()
                .is_none()
        );
        for id in [json!(null), json!("tracking"), json!(123)] {
            let mut v = request(5, "get_contacts", json!({}));
            v["id"] = id.clone();
            assert_eq!(Request::parse(&v.to_string()).unwrap().unwrap().id, id);
        }
    }

    #[test]
    fn rejects_excessive_nesting_without_losing_the_id() {
        let nested = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
        let frame = format!(r#"{{"jsonrpc":"2.0","method":"test","params":{nested},"id":42}}"#);
        assert_eq!(
            Request::parse(&frame).unwrap_err(),
            failure(json!(42), -32602, "Invalid params")
        );
    }

    #[test]
    fn invalid_scalar_is_attributed_to_the_request() {
        for number in ["NaN", "Infinity", "01", "0x10", "1e400"] {
            let input = format!(
                r#"{{"jsonrpc":"2.0","id":6,"method":"test","params":{{"value":{number}}}}}"#
            );
            assert_eq!(
                Request::parse(&input).unwrap_err(),
                failure(json!(6), -32602, "Invalid params"),
                "{number}"
            );
        }
        assert_eq!(
            Request::parse(r#"{"id":6,"params":[}"#).unwrap_err(),
            failure(Value::Null, -32700, "Parse error")
        );
    }

    #[test]
    fn rejects_malformed_requests() {
        assert_eq!(Request::parse("{").unwrap_err()["error"]["code"], -32700);
        let error = Request::parse(&request(7, "register", json!(false)).to_string()).unwrap_err();
        assert_eq!(error, failure(json!(7), -32600, "Invalid Request"));
    }
}
