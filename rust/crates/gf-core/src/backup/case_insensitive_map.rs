//! A string-keyed map compared without regard to case, like C#'s
//! `Dictionary<string, T>(StringComparer.OrdinalIgnoreCase)`. Keys keep the
//! spelling they were first inserted with.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Index;

use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Debug)]
pub struct CaseInsensitiveMap<V> {
    entries: BTreeMap<String, (String, V)>,
}

impl<V> CaseInsensitiveMap<V> {
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    fn fold(key: &str) -> String {
        key.to_lowercase()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(&Self::fold(key))
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.entries.get(&Self::fold(key)).map(|(_, value)| value)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.entries
            .get_mut(&Self::fold(key))
            .map(|(_, value)| value)
    }

    /// Replaces the value under an equal key, keeping the spelling the key
    /// was first inserted with (like C#'s dictionary indexer).
    pub fn insert(&mut self, key: impl Into<String>, value: V) -> Option<V> {
        let key = key.into();
        let folded = Self::fold(&key);
        match self.entries.get_mut(&folded) {
            Some((_, slot)) => Some(std::mem::replace(slot, value)),
            None => {
                self.entries.insert(folded, (key, value));
                None
            }
        }
    }

    /// Adds the entry only when no equal key is present (C#'s `TryAdd`).
    pub fn try_add(&mut self, key: impl Into<String>, value: V) -> bool {
        let key = key.into();
        let folded = Self::fold(&key);
        match self.entries.entry(folded) {
            std::collections::btree_map::Entry::Occupied(_) => false,
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert((key, value));
                true
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.entries
            .values()
            .map(|(key, value)| (key.as_str(), value))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.values().map(|(key, _)| key.as_str())
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&str, &mut V) -> bool) {
        self.entries.retain(|_, (key, value)| keep(key, value));
    }
}

impl<V> Default for CaseInsensitiveMap<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: PartialEq> PartialEq for CaseInsensitiveMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self
                .iter()
                .all(|(key, value)| other.get(key) == Some(value))
    }
}

impl<V: Eq> Eq for CaseInsensitiveMap<V> {}

impl<V> Index<&str> for CaseInsensitiveMap<V> {
    type Output = V;

    fn index(&self, key: &str) -> &Self::Output {
        self.get(key)
            .expect("key not found in case-insensitive map")
    }
}

impl<V: Serialize> Serialize for CaseInsensitiveMap<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (key, value) in self.iter() {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for CaseInsensitiveMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor<V>(std::marker::PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapVisitor<V> {
            type Value = CaseInsensitiveMap<V>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map with string keys")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = CaseInsensitiveMap::new();
                while let Some((key, value)) = access.next_entry::<String, V>()? {
                    map.insert(key, value);
                }
                Ok(map)
            }
        }

        deserializer.deserialize_map(MapVisitor(std::marker::PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_and_insert_ignore_case_and_keep_the_first_spelling() {
        let mut map = CaseInsensitiveMap::new();
        assert!(map.try_add("FileChecksums", 1));
        assert!(!map.try_add("filechecksums", 2));
        assert_eq!(map.get("FILECHECKSUMS"), Some(&1));
        assert_eq!(map.insert("filechecksums", 3), Some(1));
        assert_eq!(map.get("FileChecksums"), Some(&3));
        assert_eq!(map.keys().collect::<Vec<_>>(), ["FileChecksums"]);
        assert_eq!(map["filechecksums"], 3);
    }

    #[test]
    fn serializes_and_deserializes_as_a_json_object() {
        let mut map = CaseInsensitiveMap::new();
        map.insert("FolderIcons", "a.png".to_owned());
        map.insert("ItemIcons", "b.png".to_owned());
        let json = serde_json::to_string(&map).unwrap();
        let round_trip: CaseInsensitiveMap<String> = serde_json::from_str(&json).unwrap();
        assert_eq!(round_trip, map);
        assert_eq!(
            round_trip.get("foldericons").map(String::as_str),
            Some("a.png")
        );
    }

    #[test]
    fn deserializing_duplicate_case_keys_keeps_the_first_key() {
        let map: CaseInsensitiveMap<i32> = serde_json::from_str(r#"{"Key":1,"key":2}"#).unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("KEY"), Some(&2));
        assert_eq!(map.keys().collect::<Vec<_>>(), ["Key"]);
    }
}
