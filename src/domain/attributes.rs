//! Extended attributes as a snapshot records them: small values in the manifest, large ones as objects.

use std::collections::BTreeMap;

use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};

use super::types::ContentHash;

/// Longer values are stored once, as objects, instead of in every manifest.
pub const INLINE_LIMIT: usize = 4096;

/// Names that macOS keeps for itself: they are neither recorded nor restored, also when a manifest has one.
const MANAGED: [&str; 3] = ["com.apple.provenance", "com.apple.macl", "com.apple.lastuseddate#PS"];

pub fn is_recorded(name: &str) -> bool {
    !name.is_empty() && !name.contains('\0') && !MANAGED.contains(&name)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Bytes(Vec<u8>);

impl Bytes {
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl TryFrom<String> for Bytes {
    type Error = base64::DecodeError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        BASE64_STANDARD.decode(text).map(Self)
    }
}

impl From<Bytes> for String {
    fn from(bytes: Bytes) -> Self {
        BASE64_STANDARD.encode(bytes.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Inline(Bytes),
    Object { hash: ContentHash, size: u64 },
}

impl Value {
    pub fn of(bytes: Vec<u8>) -> Self {
        if bytes.len() <= INLINE_LIMIT {
            Self::Inline(Bytes(bytes))
        } else {
            Self::Object { hash: blake3::hash(&bytes).into(), size: bytes.len() as u64 }
        }
    }
}

/// The extended attributes of one file or folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "BTreeMap<String, Value>")]
pub struct Attributes(BTreeMap<String, Value>);

impl Attributes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(name, value)| (name.as_str(), value))
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    /// Gives `name` this value, or takes it out.
    pub fn set(&mut self, name: &str, value: Option<Value>) {
        match value.filter(|_| is_recorded(name)) {
            Some(value) => self.0.insert(name.into(), value),
            None => self.0.remove(name),
        };
    }

    /// The values that are stored as objects.
    pub fn objects(&self) -> impl Iterator<Item = (ContentHash, u64)> {
        self.0.values().filter_map(|value| match value {
            Value::Inline(_) => None,
            Value::Object { hash, size } => Some((*hash, *size)),
        })
    }
}

impl From<BTreeMap<String, Value>> for Attributes {
    fn from(mut values: BTreeMap<String, Value>) -> Self {
        values.retain(|name, _| is_recorded(name));
        Self(values)
    }
}

impl FromIterator<(String, Value)> for Attributes {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(values: I) -> Self {
        values.into_iter().collect::<BTreeMap<_, _>>().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_large_values_become_objects() {
        let small = Value::of(vec![0; INLINE_LIMIT]);
        let large = Value::of(vec![0; INLINE_LIMIT + 1]);
        let attributes: Attributes = [("small".into(), small), ("large".into(), large)].into_iter().collect();
        assert_eq!(attributes.objects().map(|(_, size)| size).collect::<Vec<_>>(), [INLINE_LIMIT as u64 + 1]);
        let read: Attributes = serde_json::from_str(&serde_json::to_string(&attributes).unwrap()).unwrap();
        assert_eq!(read, attributes);
    }

    #[test]
    fn what_macos_keeps_for_itself_is_dropped_also_from_a_manifest() {
        let text = r#"{"com.apple.macl":"eA==","com.apple.provenance":"eA==","":"eA==","user.note":"eA=="}"#;
        let attributes: Attributes = serde_json::from_str(text).unwrap();
        assert_eq!(attributes.iter().map(|(name, _)| name).collect::<Vec<_>>(), ["user.note"]);
    }
}
