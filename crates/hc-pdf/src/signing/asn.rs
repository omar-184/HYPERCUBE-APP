//! The way certificates and signatures are written down (ASN.1): reading it
//! as loosely as other programs write it, and writing it strictly.

/// One value: its kind, the value as it stands in the file, and what it holds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Node<'a> {
    pub tag: u8,
    pub whole: &'a [u8],
    pub body: &'a [u8],
}

/// How deep values may lie in each other.
const DEEP: usize = 40;

pub(super) const INTEGER: u8 = 0x02;
pub(super) const BITS: u8 = 0x03;
pub(super) const OCTETS: u8 = 0x04;
pub(super) const OID: u8 = 0x06;
pub(super) const SEQ: u8 = 0x30;
pub(super) const SET: u8 = 0x31;

/// Reads the first value, and gives what follows it.
pub(super) fn read(bytes: &[u8]) -> Option<(Node<'_>, &[u8])> {
    read_at(bytes, 0)
}

fn read_at(bytes: &[u8], depth: usize) -> Option<(Node<'_>, &[u8])> {
    if depth > DEEP {
        return None;
    }
    let (&tag, &first) = (bytes.first()?, bytes.get(1)?);
    if tag & 0x1F == 0x1F {
        return None;
    }
    if first == 0x80 {
        // No length: it goes on until two zero bytes.
        if tag & 0x20 == 0 {
            return None;
        }
        let inside = &bytes[2..];
        let mut rest = inside;
        while !rest.starts_with(&[0, 0]) {
            rest = read_at(rest, depth + 1)?.1;
        }
        let long = inside.len() - rest.len();
        let node = Node {
            tag,
            whole: &bytes[..long + 4],
            body: &inside[..long],
        };
        return Some((node, &rest[2..]));
    }
    let (head, long) = if first < 0x80 {
        (2, usize::from(first))
    } else {
        let count = usize::from(first & 0x7F);
        if count > 4 {
            return None;
        }
        let long = bytes.get(2..2 + count)?;
        let long = long.iter().fold(0usize, |n, b| n << 8 | usize::from(*b));
        (2 + count, long)
    };
    let end = head.checked_add(long)?;
    let node = Node {
        tag,
        whole: bytes.get(..end)?,
        body: &bytes[head..end],
    };
    Some((node, &bytes[end..]))
}

impl<'a> Node<'a> {
    /// The values in it, as far as they can be read.
    pub fn kids(&self) -> Vec<Node<'a>> {
        let mut out = Vec::new();
        let mut rest = self.body;
        while let Some((node, after)) = read(rest) {
            out.push(node);
            rest = after;
        }
        out
    }

    /// Its bytes, also when they are written in pieces.
    pub fn octets(&self) -> Vec<u8> {
        if self.tag & 0x20 == 0 {
            return self.body.to_vec();
        }
        self.kids().iter().flat_map(|k| k.body.to_vec()).collect()
    }

    /// A text, whichever way its letters are written.
    pub fn text(&self) -> String {
        let wide = |size: usize| self.body.chunks_exact(size);
        match self.tag & 0x1F {
            // Two bytes a letter, four bytes a letter, one byte a letter.
            0x1E => String::from_utf16_lossy(
                &(wide(2).map(|c| u16::from_be_bytes([c[0], c[1]]))).collect::<Vec<_>>(),
            ),
            0x1C => (wide(4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
                .filter_map(char::from_u32)
                .collect(),
            0x14 => self.body.iter().map(|b| char::from(*b)).collect(),
            _ => String::from_utf8_lossy(self.body).into_owned(),
        }
    }

    /// A time, in seconds since 1970.
    pub fn time(&self) -> Option<i64> {
        let text = std::str::from_utf8(self.body).ok()?;
        let text = match self.tag {
            0x17 => {
                let year: u32 = text.get(..2)?.parse().ok()?;
                format!("{}{text}", if year < 50 { "20" } else { "19" })
            }
            0x18 => text.to_owned(),
            _ => return None,
        };
        // Parts of a second are left out.
        let text = match text.split_once('.') {
            Some((whole, _)) => format!("{whole}Z"),
            None => text,
        };
        crate::comments::time::read(&text)
    }
}

/// Writes a value.
pub(super) fn put(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let long = body.len();
    if long < 0x80 {
        out.push(long as u8);
    } else {
        let bytes = long.to_be_bytes();
        let bytes = &bytes[bytes.iter().take_while(|b| **b == 0).count()..];
        out.push(0x80 | bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(body);
    out
}

/// Writes a value made of others.
pub(super) fn list(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    put(tag, &parts.concat())
}

/// Writes a time.
pub(super) fn time(when: i64) -> Vec<u8> {
    // "D:20261230101112Z"
    let text = crate::comments::time::write(when);
    let text = &text[2..];
    if ("1950".."2050").contains(&&text[..4]) {
        put(0x17, &text.as_bytes()[2..])
    } else {
        put(0x18, text.as_bytes())
    }
}

/// The names of the things used here, as they stand in files.
pub(super) mod oid {
    pub const RSA: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x01";
    pub const RSA_PSS: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0A";
    pub const RSA_SHA1: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x05";
    pub const RSA_SHA256: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0B";
    pub const RSA_SHA384: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0C";
    pub const RSA_SHA512: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x0D";
    pub const EC: &[u8] = b"\x2A\x86\x48\xCE\x3D\x02\x01";
    pub const P256: &[u8] = b"\x2A\x86\x48\xCE\x3D\x03\x01\x07";
    pub const P384: &[u8] = b"\x2B\x81\x04\x00\x22";
    pub const EC_SHA1: &[u8] = b"\x2A\x86\x48\xCE\x3D\x04\x01";
    pub const EC_SHA256: &[u8] = b"\x2A\x86\x48\xCE\x3D\x04\x03\x02";
    pub const EC_SHA384: &[u8] = b"\x2A\x86\x48\xCE\x3D\x04\x03\x03";
    pub const EC_SHA512: &[u8] = b"\x2A\x86\x48\xCE\x3D\x04\x03\x04";
    pub const SHA1: &[u8] = b"\x2B\x0E\x03\x02\x1A";
    pub const SHA256: &[u8] = b"\x60\x86\x48\x01\x65\x03\x04\x02\x01";
    pub const SHA384: &[u8] = b"\x60\x86\x48\x01\x65\x03\x04\x02\x02";
    pub const SHA512: &[u8] = b"\x60\x86\x48\x01\x65\x03\x04\x02\x03";
    pub const DATA: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x07\x01";
    pub const SIGNED_DATA: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x07\x02";
    pub const CONTENT_TYPE: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x03";
    pub const MESSAGE_DIGEST: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x04";
    pub const SIGNING_TIME: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x05";
    pub const SIGNING_CERTIFICATE: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x10\x02\x2F";
    pub const SIGNING_CERTIFICATE_1: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x10\x02\x0C";
    pub const TIME_STAMP: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x10\x01\x04";
    pub const EMAIL: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x01";
    pub const NAME: &[u8] = b"\x55\x04\x03";
    pub const ORGANISATION: &[u8] = b"\x55\x04\x0A";
    pub const KEY_ID: &[u8] = b"\x55\x1D\x0E";
    pub const KEY_USE: &[u8] = b"\x55\x1D\x0F";
    pub const CONSTRAINTS: &[u8] = b"\x55\x1D\x13";
}
