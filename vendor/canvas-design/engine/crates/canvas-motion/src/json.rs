//! JSON with its fields in the order of the file, so that a save changes only what a person changed.
//! `serde_json` can keep the order too, but only for the whole program at once, and the other crates
//! of a canvas should not change with this one.

use std::fmt;

use indexmap::{IndexMap, map::Entry};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{
        DeserializeOwned, MapAccess, SeqAccess, Visitor,
        value::{MapDeserializer, SeqDeserializer},
    },
    forward_to_deserialize_any,
};
use serde_json::Number;

/// Fields this version does not know, kept in their order.
pub type Extra = IndexMap<String, Json>;

/// Any JSON value. Reading one refuses an object with the same field twice: a parser quietly keeps
/// the last one, and the next save would lose the others.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Json {
    Null,
    Bool(bool),
    Number(Number),
    Text(String),
    List(Vec<Json>),
    Object(Extra),
}

impl Json {
    /// Read a type from this value.
    pub(crate) fn read<T: DeserializeOwned>(self) -> Result<T, serde_json::Error> {
        T::deserialize(self)
    }
}

impl From<f64> for Json {
    fn from(number: f64) -> Self {
        Number::from_f64(number).map_or(Self::Null, Self::Number)
    }
}

impl From<i64> for Json {
    fn from(number: i64) -> Self {
        Self::Number(number.into())
    }
}

impl From<&str> for Json {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl FromIterator<Json> for Json {
    fn from_iter<I: IntoIterator<Item = Json>>(list: I) -> Self {
        Self::List(list.into_iter().collect())
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(Any)
    }
}

struct Any;

impl<'de> Visitor<'de> for Any {
    type Value = Json;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }
    fn visit_bool<E>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Bool(value))
    }
    fn visit_i64<E>(self, value: i64) -> Result<Json, E> {
        Ok(value.into())
    }
    fn visit_u64<E>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Number(value.into()))
    }
    fn visit_f64<E>(self, value: f64) -> Result<Json, E> {
        Ok(value.into())
    }
    fn visit_str<E>(self, value: &str) -> Result<Json, E> {
        Ok(value.into())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Json, A::Error> {
        let mut list = Vec::new();
        while let Some(value) = from.next_element()? {
            list.push(value);
        }
        Ok(Json::List(list))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Json, A::Error> {
        let mut fields = Extra::new();
        while let Some((name, value)) = from.next_entry::<String, Json>()? {
            match fields.entry(name) {
                Entry::Occupied(twice) => {
                    return Err(serde::de::Error::custom(format!(
                        "\"{}\" is there twice, and only one can count",
                        twice.key()
                    )));
                }
                Entry::Vacant(new) => drop(new.insert(value)),
            }
        }
        Ok(Json::Object(fields))
    }
}

impl<'de> Deserializer<'de> for Json {
    type Error = serde_json::Error;
    fn deserialize_any<V: Visitor<'de>>(self, to: V) -> Result<V::Value, Self::Error> {
        match self {
            Self::Null => to.visit_unit(),
            Self::Bool(value) => to.visit_bool(value),
            Self::Number(value) => value.deserialize_any(to),
            Self::Text(value) => to.visit_string(value),
            Self::List(list) => {
                let mut list = SeqDeserializer::new(list.into_iter());
                let value = to.visit_seq(&mut list)?;
                // Refuse a longer list than was asked for, instead of losing its end.
                list.end().map(|()| value)
            }
            Self::Object(fields) => to.visit_map(MapDeserializer::new(fields.into_iter())),
        }
    }
    fn deserialize_option<V: Visitor<'de>>(self, to: V) -> Result<V::Value, Self::Error> {
        match self {
            Self::Null => to.visit_none(),
            value => to.visit_some(value),
        }
    }
    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit
        unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

impl<'de> serde::de::IntoDeserializer<'de, serde_json::Error> for Json {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}
