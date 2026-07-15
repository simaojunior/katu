//! Request/response data types. `RequestSpec` is the on-disk shape too:
//! it serializes to hand-editable TOML for collections and to JSON for
//! history, always holding raw `{{var}}` templates — never resolved
//! secrets.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl Method {
    /// Cycle order for the method field — no free typing, no typos.
    pub const ALL: [Method; 7] = [
        Method::Get,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
        Method::Head,
        Method::Options,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
        }
    }

    pub fn next(self) -> Method {
        Self::ALL[(self.position() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Method {
        Self::ALL[(self.position() + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    /// Whether a request body is sent. GET-with-body is deliberately
    /// unsupported; the UI greys the body row out for these.
    pub fn allows_body(self) -> bool {
        match self {
            Method::Post | Method::Put | Method::Patch | Method::Delete => true,
            Method::Get | Method::Head | Method::Options => false,
        }
    }

    fn position(self) -> usize {
        // ALL covers every variant, so the lookup always succeeds.
        Self::ALL
            .iter()
            .position(|method| *method == self)
            .expect("Method::ALL lists every variant")
    }
}

/// One request as the user wrote it. Field order matters for TOML:
/// scalars must serialize before the `headers` table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestSpec {
    /// Set when saved into a collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub method: Method,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Ordered: rendered and sent exactly as listed. Serialized as a
    /// TOML table, so duplicate names collapse (last one wins) — fine
    /// for request headers in practice.
    #[serde(with = "headers_as_table")]
    pub headers: Vec<(String, String)>,
}

/// (De)serializes `Vec<(String, String)>` as a plain `name = "value"`
/// table — hand-editable — while keeping file/UI order: serde map
/// visitors see entries in document order, unlike a `toml::Table`.
mod headers_as_table {
    use serde::de::{MapAccess, Visitor};
    use serde::ser::SerializeMap;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        headers: &[(String, String)],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(headers.len()))?;
        for (name, value) in headers {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<(String, String)>, D::Error> {
        struct TableVisitor;

        impl<'de> Visitor<'de> for TableVisitor {
            type Value = Vec<(String, String)>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a table of `name = \"value\"` header pairs")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut headers = Vec::with_capacity(access.size_hint().unwrap_or(0));
                while let Some(entry) = access.next_entry::<String, String>()? {
                    headers.push(entry);
                }
                Ok(headers)
            }
        }

        deserializer.deserialize_map(TableVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_cycles_through_all_variants_and_wraps() {
        let mut method = Method::Get;
        for _ in 0..Method::ALL.len() {
            method = method.next();
        }
        assert_eq!(method, Method::Get);
        assert_eq!(Method::Get.prev(), Method::Options);
        assert_eq!(Method::Post.prev(), Method::Get);
    }

    #[test]
    fn body_is_only_sent_for_body_methods() {
        assert!(Method::Post.allows_body());
        assert!(Method::Delete.allows_body());
        assert!(!Method::Get.allows_body());
        assert!(!Method::Head.allows_body());
    }

    #[test]
    fn request_round_trips_through_toml_keeping_header_order() -> Result<(), toml::de::Error> {
        let spec = RequestSpec {
            name: Some("create user".into()),
            description: None,
            method: Method::Post,
            url: "{{base_url}}/users".into(),
            body: Some("{\"name\": \"ana\"}\n{\"line\": 2}".into()),
            // Reverse-alphabetical on purpose: catches serializers that
            // silently sort table keys.
            headers: vec![
                ("x-request-id".into(), "abc".into()),
                ("authorization".into(), "Bearer {{token}}".into()),
            ],
        };
        let raw = toml::to_string_pretty(&spec).expect("spec serializes");
        let parsed: RequestSpec = toml::from_str(&raw)?;
        assert_eq!(parsed, spec);
        Ok(())
    }

    #[test]
    fn omitted_optional_fields_deserialize_to_defaults() -> Result<(), toml::de::Error> {
        let parsed: RequestSpec = toml::from_str("url = \"http://x\"\nmethod = \"GET\"\n")?;
        assert_eq!(parsed.name, None);
        assert_eq!(parsed.body, None);
        assert_eq!(parsed.headers, Vec::new());
        Ok(())
    }
}
