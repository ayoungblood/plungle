//! Reading and writing the primitive values of an `.rdt` file: little-endian integers, short
//! names, and the 7-bit packed text of talkgroup records.
//!
//! [`Reader`] never panics: reading past the end returns [`OutOfData`], which the layout code
//! turns into "the file is cut short or not a layout plungle knows".

/// Reading went past the end of the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OutOfData;

pub(super) type Result<T> = std::result::Result<T, OutOfData>;

/// A cursor over a byte slice.
pub(super) struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8], position: usize) -> Self {
        Reader { data, position }
    }

    pub(super) fn position(&self) -> usize {
        self.position
    }

    /// The next `count` bytes.
    pub(super) fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self.position.checked_add(count).ok_or(OutOfData)?;
        let slice = self.data.get(self.position..end).ok_or(OutOfData)?;
        self.position = end;
        Ok(slice)
    }

    pub(super) fn u8(&mut self) -> Result<u8> {
        let [b] = self.array::<1>()?;
        Ok(b)
    }

    pub(super) fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    /// A 3-byte little-endian number (DMR IDs, section sizes).
    pub(super) fn u24(&mut self) -> Result<u32> {
        let [a, b, c] = self.array()?;
        Ok(u32::from_le_bytes([a, b, c, 0]))
    }

    pub(super) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.bytes(N)?);
        Ok(out)
    }

    /// A name: bytes up to a NUL, at most `max` bytes. A name of exactly `max` bytes has no NUL
    /// after it. Returns the bytes without the NUL.
    pub(super) fn name(&mut self, max: usize) -> Result<&'a [u8]> {
        let rest = self.data.get(self.position..).ok_or(OutOfData)?;
        let window = rest.get(..max).unwrap_or(rest);
        match window.iter().position(|&b| b == 0) {
            Some(len) => {
                let name = self.bytes(len)?;
                self.bytes(1)?; // the NUL
                Ok(name)
            }
            None if window.len() == max => self.bytes(max),
            None => Err(OutOfData),
        }
    }

    /// A name of at most `max` bytes that is always followed by a NUL, even at full length (RX
    /// group list names).
    pub(super) fn name_with_nul(&mut self, max: usize) -> Result<&'a [u8]> {
        let rest = self.data.get(self.position..).ok_or(OutOfData)?;
        let window = rest.get(..=max).unwrap_or(rest);
        let len = window.iter().position(|&b| b == 0).ok_or(OutOfData)?;
        let name = self.bytes(len)?;
        self.bytes(1)?;
        Ok(name)
    }

    /// `count` NUL-terminated strings packed as 7-bit characters, least significant bit first,
    /// in one bit stream padded to a whole byte (talkgroup records). Each string is at most
    /// `max` characters; longer data means this is not such a record.
    pub(super) fn packed_strings(&mut self, count: usize, max: usize) -> Result<Vec<Vec<u8>>> {
        let start = self.position;
        let mut bit = 0usize;
        let mut strings = Vec::with_capacity(count);
        for _ in 0..count {
            let mut text = Vec::new();
            loop {
                let c = self.seven_bits(start, bit)?;
                bit += 7;
                if c == 0 {
                    break;
                }
                if text.len() >= max {
                    return Err(OutOfData);
                }
                text.push(c);
            }
            strings.push(text);
        }
        self.position = start + bit.div_ceil(8);
        if self.position > self.data.len() {
            return Err(OutOfData);
        }
        Ok(strings)
    }

    /// The 7-bit character starting `bit` bits after byte `start`.
    fn seven_bits(&self, start: usize, bit: usize) -> Result<u8> {
        let byte = start + bit / 8;
        let low = u16::from(*self.data.get(byte).ok_or(OutOfData)?);
        // The character may continue into the next byte; past the end counts as zero bits, which
        // is only a problem if they are needed (checked by the caller's final length check).
        let high = u16::from(self.data.get(byte + 1).copied().unwrap_or(0));
        let pair = low | (high << 8);
        Ok(((pair >> (bit % 8)) & 0x7f) as u8)
    }
}

/// Appends little-endian values and names to a buffer (the inverse of [`Reader`]).
#[derive(Default)]
pub(super) struct Writer {
    pub(super) out: Vec<u8>,
}

impl Writer {
    pub(super) fn bytes(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    pub(super) fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    pub(super) fn u16(&mut self, value: u16) {
        self.bytes(&value.to_le_bytes());
    }

    /// The low 3 bytes of `value`.
    pub(super) fn u24(&mut self, value: u32) {
        let [a, b, c, _] = value.to_le_bytes();
        self.bytes(&[a, b, c]);
    }

    /// A name of at most `max` bytes: NUL-terminated unless it is exactly `max` long. The caller
    /// has already fitted it; anything longer is cut.
    pub(super) fn name(&mut self, name: &[u8], max: usize) {
        let name = name.get(..max).unwrap_or(name);
        self.bytes(name);
        if name.len() < max {
            self.u8(0);
        }
    }

    /// A name followed by a NUL, at most `max` bytes before it.
    pub(super) fn name_with_nul(&mut self, name: &[u8], max: usize) {
        self.bytes(name.get(..max).unwrap_or(name));
        self.u8(0);
    }

    /// Packs NUL-terminated 7-bit strings (see [`Reader::packed_strings`]). Characters are
    /// masked to 7 bits; the caller has already fitted them to ASCII.
    pub(super) fn packed_strings(&mut self, strings: &[Vec<u8>]) {
        let mut packed: Vec<u8> = Vec::new();
        let mut bit = 0usize;
        let chars = strings
            .iter()
            .flat_map(|s| s.iter().copied().chain(std::iter::once(0u8)));
        for c in chars {
            let value = u16::from(c & 0x7f) << (bit % 8);
            let byte = bit / 8;
            packed.resize(byte + 2, 0);
            let [low, high] = value.to_le_bytes();
            if let Some(b) = packed.get_mut(byte) {
                *b |= low;
            }
            if let Some(b) = packed.get_mut(byte + 1) {
                *b |= high;
            }
            bit += 7;
        }
        packed.truncate(bit.div_ceil(8));
        self.bytes(&packed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_and_without_terminator() {
        let data = b"VHF\0ABCDEFGHIJKLMNOPx";
        let mut r = Reader::new(data, 0);
        assert_eq!(r.name(16), Ok(&b"VHF"[..]));
        assert_eq!(r.name(16), Ok(&b"ABCDEFGHIJKLMNOP"[..]));
        assert_eq!(r.position(), 20);
        assert_eq!(Reader::new(b"ABC", 0).name(16), Err(OutOfData));
    }

    #[test]
    fn packed_strings_round_trip() {
        // "BM Alabama" as stored in fixtures/anytone_d878uv/basic.rdt, then 5 empty strings.
        let stored = [
            0xc2, 0x26, 0x28, 0xc8, 0x0e, 0x8b, 0xc3, 0xed, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        let mut r = Reader::new(&stored, 0);
        let strings = r.packed_strings(6, 64).unwrap();
        assert_eq!(strings[0], b"BM Alabama");
        assert!(strings[1..].iter().all(Vec::is_empty));
        assert_eq!(r.position(), stored.len());
        let mut w = Writer::default();
        w.packed_strings(&strings);
        assert_eq!(w.out, stored);
    }

    #[test]
    fn reading_past_the_end_fails_cleanly() {
        let mut r = Reader::new(&[1, 2], 0);
        assert_eq!(r.u24(), Err(OutOfData));
        assert_eq!(r.u16(), Ok(0x0201));
        assert_eq!(r.u8(), Err(OutOfData));
        assert_eq!(Reader::new(&[0xff], 0).packed_strings(1, 4), Err(OutOfData));
    }
}
