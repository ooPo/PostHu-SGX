//! The save state encoding: a serde format with every field at a fixed
//! width, in declaration order, without names.
//!
//! | Value                         | Encoding                                 |
//! |-------------------------------|------------------------------------------|
//! | integers, `f32`, `f64`        | little-endian, their own width           |
//! | `bool`                        | one byte, 0 or 1                         |
//! | `char`                        | UTF-8                                    |
//! | `Option`                      | one byte (0 none, 1 some), then the value |
//! | `Vec`, strings, maps          | `u64` length, then the items             |
//! | arrays, tuples, structs       | the items, no length                     |
//! | enums                         | `u32` variant index, then its fields     |
//!
//! This is the layout bincode 1 writes by default, so states saved before
//! the emulator had its own encoding still load. Fixed widths matter for
//! rewind as well: a field that changes keeps its position, so the XOR of
//! two states is zero everywhere else (see [`crate::rewind`]).
//!
//! Large buffers are copied whole rather than an item at a time: mark a
//! `Vec<u8>` field `#[serde(with = "state_codec::bytes")]` and a `Vec<u16>`
//! field `#[serde(with = "state_codec::words")]`. Neither changes the
//! encoding, only its speed.

use serde::de::{self, DeserializeSeed, IntoDeserializer, Visitor};
use serde::ser::{self, Serialize};
use std::fmt::Display;

#[derive(Debug)]
pub struct Error(String);

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
}

impl de::Error for Error {
    fn custom<T: Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
}

type Result<T> = std::result::Result<T, Error>;

/// Appends `value`'s encoding to `out`.
pub fn encode_into<T: Serialize + ?Sized>(out: &mut Vec<u8>, value: &T) -> Result<()> {
    value.serialize(&mut Encoder { out, words: false })
}

/// `#[serde(with = "state_codec::bytes")]`: a `Vec<u8>` copied whole.
pub mod bytes {
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct Bytes;
        impl de::Visitor<'_> for Bytes {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("bytes")
            }
            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
                Ok(v.to_vec())
            }
        }
        d.deserialize_byte_buf(Bytes)
    }
}

/// The newtype name that tells the encoder a byte string is really 16-bit
/// words, so its length is written as a count of words (see [`words`]).
const WORDS: &str = "\0state_codec::words";

/// `#[serde(with = "state_codec::words")]`: a `Vec<u16>` copied whole, as
/// little-endian bytes. Only this module's encoder understands it.
pub mod words {
    use super::WORDS;
    use serde::{Deserializer, Serializer, de};

    struct AsBytes<'a>(&'a [u16]);

    impl serde::Serialize for AsBytes<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            let bytes: Vec<u8> = self.0.iter().flat_map(|w| w.to_le_bytes()).collect();
            s.serialize_bytes(&bytes)
        }
    }

    pub fn serialize<S: Serializer>(v: &[u16], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct(WORDS, &AsBytes(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u16>, D::Error> {
        struct Words;
        impl de::Visitor<'_> for Words {
            type Value = Vec<u16>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("16-bit words")
            }
            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Vec<u16>, E> {
                Ok(v.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&w| u16::from_le_bytes(w))
                    .collect())
            }
        }
        d.deserialize_newtype_struct(WORDS, Words)
    }
}

/// Decodes a value that fills `data` exactly.
pub fn decode<'de, T: serde::Deserialize<'de>>(data: &'de [u8]) -> Result<T> {
    let mut decoder = Decoder { data };
    let value = T::deserialize(&mut decoder)?;
    if decoder.data.is_empty() {
        Ok(value)
    } else {
        Err(Error(format!("{} bytes left over", decoder.data.len())))
    }
}

// --- encoding ---------------------------------------------------------------

struct Encoder<'a> {
    out: &'a mut Vec<u8>,
    /// The next byte string is 16-bit words (see [`words`]).
    words: bool,
}

impl Encoder<'_> {
    fn length(&mut self, len: Option<usize>) -> Result<()> {
        let len = len.ok_or_else(|| Error("a sequence of unknown length".into()))?;
        self.out.extend((len as u64).to_le_bytes());
        Ok(())
    }
}

impl ser::Serializer for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, v: bool) -> Result<()> {
        self.out.push(u8::from(v));
        Ok(())
    }
    fn serialize_i8(self, v: i8) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_i16(self, v: i16) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_i32(self, v: i32) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_i64(self, v: i64) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_i128(self, v: i128) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_u8(self, v: u8) -> Result<()> {
        self.out.push(v);
        Ok(())
    }
    fn serialize_u16(self, v: u16) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_u32(self, v: u32) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_u64(self, v: u64) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_u128(self, v: u128) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_f64(self, v: f64) -> Result<()> {
        self.out.extend(v.to_le_bytes());
        Ok(())
    }
    fn serialize_char(self, v: char) -> Result<()> {
        self.out.extend(v.encode_utf8(&mut [0; 4]).as_bytes());
        Ok(())
    }
    fn serialize_str(self, v: &str) -> Result<()> {
        self.serialize_bytes(v.as_bytes())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<()> {
        let items = if std::mem::take(&mut self.words) {
            v.len() / 2
        } else {
            v.len()
        };
        self.length(Some(items))?;
        self.out.extend(v);
        Ok(())
    }
    fn serialize_none(self) -> Result<()> {
        self.out.push(0);
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
        self.out.push(1);
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<()> {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<()> {
        Ok(())
    }
    fn serialize_unit_variant(self, _: &'static str, index: u32, _: &'static str) -> Result<()> {
        self.serialize_u32(index)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<()> {
        self.words = name == WORDS;
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        value: &T,
    ) -> Result<()> {
        self.out.extend(index.to_le_bytes());
        value.serialize(self)
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self> {
        self.length(len)?;
        Ok(self)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self> {
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self> {
        self.out.extend(index.to_le_bytes());
        Ok(self)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self> {
        self.length(len)?;
        Ok(self)
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self> {
        self.out.extend(index.to_le_bytes());
        Ok(self)
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

/// Implements the compound serializers, which all just write their items
/// one after another.
macro_rules! compound {
    ($($trait:ident :: $method:ident),*) => {$(
        impl ser::$trait for &mut Encoder<'_> {
            type Ok = ();
            type Error = Error;
            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
                value.serialize(&mut **self)
            }
            fn end(self) -> Result<()> {
                Ok(())
            }
        }
    )*};
}

compound!(
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field
);

impl ser::SerializeMap for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        key.serialize(&mut **self)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl ser::SerializeStruct for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, value: &T) -> Result<()> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, value: &T) -> Result<()> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<()> {
        Ok(())
    }
}

// --- decoding ---------------------------------------------------------------

struct Decoder<'de> {
    data: &'de [u8],
}

impl<'de> Decoder<'de> {
    fn take(&mut self, n: usize) -> Result<&'de [u8]> {
        if n > self.data.len() {
            return Err(Error("unexpected end of data".into()));
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("took N bytes"))
    }

    fn length(&mut self) -> Result<usize> {
        let len = u64::from_le_bytes(self.array()?);
        usize::try_from(len).map_err(|_| Error(format!("length {len} too large")))
    }

    fn variant(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
}

macro_rules! decode_number {
    ($($method:ident $visit:ident $ty:ty),*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.$visit(<$ty>::from_le_bytes(self.array()?))
        }
    )*};
}

impl<'de> de::Deserializer<'de> for &mut Decoder<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value> {
        Err(Error("the state encoding is not self-describing".into()))
    }

    decode_number!(
        deserialize_i8 visit_i8 i8,
        deserialize_i16 visit_i16 i16,
        deserialize_i32 visit_i32 i32,
        deserialize_i64 visit_i64 i64,
        deserialize_i128 visit_i128 i128,
        deserialize_u8 visit_u8 u8,
        deserialize_u16 visit_u16 u16,
        deserialize_u32 visit_u32 u32,
        deserialize_u64 visit_u64 u64,
        deserialize_u128 visit_u128 u128,
        deserialize_f32 visit_f32 f32,
        deserialize_f64 visit_f64 f64
    );

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.array::<1>()?[0] {
            0 => visitor.visit_bool(false),
            1 => visitor.visit_bool(true),
            b => Err(Error(format!("{b} is not a bool"))),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let first = self.array::<1>()?[0];
        let width = match first {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => return Err(Error("not a UTF-8 character".into())),
        };
        let mut bytes = [first, 0, 0, 0];
        bytes[1..width].copy_from_slice(self.take(width - 1)?);
        let c = std::str::from_utf8(&bytes[..width])
            .map_err(|_| Error("not a UTF-8 character".into()))?;
        visitor.visit_char(c.chars().next().expect("one character"))
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let len = self.length()?;
        let s = std::str::from_utf8(self.take(len)?).map_err(|e| Error(e.to_string()))?;
        visitor.visit_borrowed_str(s)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let len = self.length()?;
        visitor.visit_borrowed_bytes(self.take(len)?)
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.array::<1>()?[0] {
            0 => visitor.visit_none(),
            1 => visitor.visit_some(self),
            b => Err(Error(format!("{b} is not an Option tag"))),
        }
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_unit()
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_unit()
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        if name == WORDS {
            let count = self.length()?;
            let len = count
                .checked_mul(2)
                .ok_or_else(|| Error(format!("{count} words too many")))?;
            return visitor.visit_borrowed_bytes(self.take(len)?);
        }
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let len = self.length()?;
        visitor.visit_seq(Items {
            decoder: self,
            left: len,
        })
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
        visitor.visit_seq(Items {
            decoder: self,
            left: len,
        })
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let len = self.length()?;
        visitor.visit_map(Items {
            decoder: self,
            left: len,
        })
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_tuple(fields.len(), visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_enum(self)
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, _: V) -> Result<V::Value> {
        Err(Error("the state encoding has no names".into()))
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value> {
        Err(Error("the state encoding cannot skip values".into()))
    }

    fn is_human_readable(&self) -> bool {
        false
    }
}

/// The items of a sequence, tuple, struct or map, `left` of them still to come.
struct Items<'a, 'de> {
    decoder: &'a mut Decoder<'de>,
    left: usize,
}

impl<'de> de::SeqAccess<'de> for Items<'_, 'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.decoder).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        // A damaged length must not reserve gigabytes: at most one item per
        // remaining byte.
        Some(self.left.min(self.decoder.data.len()))
    }
}

impl<'de> de::MapAccess<'de> for Items<'_, 'de> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.decoder).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
        seed.deserialize(&mut *self.decoder)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left.min(self.decoder.data.len()))
    }
}

impl<'de> de::EnumAccess<'de> for &mut Decoder<'de> {
    type Error = Error;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self)> {
        let index = self.variant()?;
        let value = seed.deserialize(index.into_deserializer())?;
        Ok((value, self))
    }
}

impl<'de> de::VariantAccess<'de> for &mut Decoder<'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        Ok(())
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
        seed.deserialize(self)
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
        de::Deserializer::deserialize_tuple(self, len, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        de::Deserializer::deserialize_tuple(self, fields.len(), visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    enum Kind {
        Plain,
        Wrapped(u16),
        Pair(u8, i8),
        Named { a: bool, b: char },
    }

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Sample {
        flag: bool,
        small: i16,
        wide: u64,
        size: usize,
        level: f32,
        pos: f64,
        none: Option<u32>,
        some: Option<u8>,
        bytes: Vec<u8>,
        words: [u16; 2],
        pair: (u8, u32),
        kinds: Vec<Kind>,
        text: String,
    }

    fn sample() -> Sample {
        Sample {
            flag: true,
            small: -2,
            wide: 0x0102_0304_0506_0708,
            size: 3,
            level: 1.5,
            pos: -0.25,
            none: None,
            some: Some(9),
            bytes: vec![0xAA, 0xBB],
            words: [0x1234, 0xFFFF],
            pair: (7, 0xDEAD_BEEF),
            kinds: vec![
                Kind::Plain,
                Kind::Wrapped(0x0102),
                Kind::Pair(1, -1),
                Kind::Named { a: false, b: 'é' },
            ],
            text: "hi".into(),
        }
    }

    #[test]
    fn layout_is_fixed_width_little_endian() {
        let mut out = Vec::new();
        encode_into(&mut out, &sample()).unwrap();
        #[rustfmt::skip]
        let expected: Vec<u8> = [
            &[1][..],                                   // flag
            &[0xFE, 0xFF],                              // small
            &[8, 7, 6, 5, 4, 3, 2, 1],                  // wide
            &[3, 0, 0, 0, 0, 0, 0, 0],                  // size, as u64
            &1.5f32.to_le_bytes(),                      // level
            &(-0.25f64).to_le_bytes(),                  // pos
            &[0],                                       // none
            &[1, 9],                                    // some
            &[2, 0, 0, 0, 0, 0, 0, 0, 0xAA, 0xBB],      // bytes
            &[0x34, 0x12, 0xFF, 0xFF],                  // words: no length
            &[7, 0xEF, 0xBE, 0xAD, 0xDE],               // pair
            &[4, 0, 0, 0, 0, 0, 0, 0],                  // kinds: 4 of them
            &[0, 0, 0, 0],                              //   Plain
            &[1, 0, 0, 0, 0x02, 0x01],                  //   Wrapped
            &[2, 0, 0, 0, 1, 0xFF],                     //   Pair
            &[3, 0, 0, 0, 0, 0xC3, 0xA9],               //   Named
            &[2, 0, 0, 0, 0, 0, 0, 0, b'h', b'i'],      // text
        ]
        .concat();
        assert_eq!(out, expected);
        assert_eq!(decode::<Sample>(&out).unwrap(), sample());
    }

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Plain {
        bytes: Vec<u8>,
        words: Vec<u16>,
        tag: u8,
    }

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Whole {
        #[serde(with = "bytes")]
        bytes: Vec<u8>,
        #[serde(with = "words")]
        words: Vec<u16>,
        tag: u8,
    }

    #[test]
    fn whole_buffers_encode_as_items_do() {
        let plain = Plain {
            bytes: (0..=255).collect(),
            words: vec![0x1234, 0xFFFF, 0, 0x8001],
            tag: 7,
        };
        let whole = Whole {
            bytes: plain.bytes.clone(),
            words: plain.words.clone(),
            tag: 7,
        };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        encode_into(&mut a, &plain).unwrap();
        encode_into(&mut b, &whole).unwrap();
        assert_eq!(a, b);
        assert_eq!(decode::<Whole>(&a).unwrap(), whole);
        for len in 0..a.len() {
            assert!(decode::<Whole>(&a[..len]).is_err(), "cut to {len}");
        }
    }

    #[test]
    fn damaged_data_is_an_error_not_a_panic() {
        let mut good = Vec::new();
        encode_into(&mut good, &sample()).unwrap();
        for len in 0..good.len() {
            assert!(decode::<Sample>(&good[..len]).is_err(), "cut to {len}");
        }
        let mut long = good.clone();
        long.push(0);
        assert!(decode::<Sample>(&long).is_err(), "bytes left over");
        let mut bad_bool = good.clone();
        bad_bool[0] = 2;
        assert!(decode::<Sample>(&bad_bool).is_err());
        // A huge length runs out of data rather than allocating it.
        let mut huge = Vec::new();
        encode_into(&mut huge, &vec![0u8; 0]).unwrap();
        huge[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(decode::<Vec<u8>>(&huge).is_err());
    }
}
