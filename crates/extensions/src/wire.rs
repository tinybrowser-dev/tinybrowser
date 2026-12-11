// https://protobuf.dev/programming-guides/encoding/

use crate::error::WireError;

const TAG_WIRE_BITS: u64 = 3;
const WIRE_VARINT: u8 = 0;
const WIRE_FIXED64: u8 = 1;
const WIRE_LENGTH_DELIMITED: u8 = 2;
const WIRE_FIXED32: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field<'a> {
    Varint(u64),
    Fixed64([u8; 8]),
    LengthDelimited(&'a [u8]),
    Fixed32([u8; 4]),
}

#[derive(Clone, Debug)]
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    pub(crate) fn next_field(&mut self) -> Result<Option<(u64, Field<'a>)>, WireError> {
        if self.offset == self.bytes.len() {
            return Ok(None);
        }
        let tag = self.varint()?;
        let field = tag >> TAG_WIRE_BITS;
        if field == 0 {
            return Err(WireError::ZeroFieldNumber);
        }
        let wire_type = u8::try_from(tag & 0b111).map_err(|_| WireError::VarintOverflow)?;
        let value = match wire_type {
            WIRE_VARINT => Field::Varint(self.varint()?),
            WIRE_FIXED64 => Field::Fixed64(self.array()?),
            WIRE_LENGTH_DELIMITED => {
                let length = usize::try_from(self.varint()?).map_err(|_| WireError::Truncated)?;
                Field::LengthDelimited(self.take(length)?)
            }
            WIRE_FIXED32 => Field::Fixed32(self.array()?),
            unsupported => return Err(WireError::UnsupportedWireType(unsupported)),
        };
        Ok(Some((field, value)))
    }

    fn varint(&mut self) -> Result<u64, WireError> {
        let mut value = 0;
        for index in 0..10 {
            let byte = *self.bytes.get(self.offset).ok_or(WireError::Truncated)?;
            self.offset += 1;
            if index == 9 && byte > 1 {
                return Err(WireError::VarintOverflow);
            }
            value |= u64::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(WireError::VarintOverflow)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], WireError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or(WireError::Truncated)?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or(WireError::Truncated)?;
        self.offset = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let slice = self.take(N)?;
        let mut array = [0; N];
        array.copy_from_slice(slice);
        Ok(array)
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, Reader};
    use crate::error::WireError;

    #[test]
    fn reads_a_length_delimited_field() {
        let bytes = [0x12, 0x03, b'a', b'b', b'c'];
        let mut reader = Reader::new(&bytes);
        let (field, value) = reader.next_field().expect("field").expect("some");
        assert_eq!(field, 2);
        assert_eq!(value, Field::LengthDelimited(b"abc"));
        assert!(reader.next_field().expect("end").is_none());
    }

    #[test]
    fn reads_a_multi_byte_tag() {
        let mut bytes = vec![0x80, 0xf1, 0x04];
        bytes.extend_from_slice(&[0x01]);
        let mut reader = Reader::new(&bytes);
        let (field, value) = reader.next_field().expect("field").expect("some");
        assert_eq!(field, 10000);
        assert_eq!(value, Field::Varint(1));
    }

    #[test]
    fn rejects_a_truncated_length_delimited_field() {
        let bytes = [0x12, 0x05, b'a'];
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.next_field(), Err(WireError::Truncated));
    }

    #[test]
    fn rejects_an_unsupported_wire_type() {
        let bytes = [0x0b];
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.next_field(), Err(WireError::UnsupportedWireType(3)));
    }

    #[test]
    fn rejects_a_varint_that_overflows_ten_bytes() {
        let bytes = [
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01,
        ];
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.next_field(), Err(WireError::VarintOverflow));
    }
}
