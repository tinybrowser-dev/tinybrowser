use encoding_rs::Encoding;

// https://html.spec.whatwg.org/multipage/parsing.html#prescan-a-byte-stream-to-determine-its-encoding
struct OutOfBytes;

struct Attribute {
    name: Vec<u8>,
    value: Vec<u8>,
}

struct Prescan<'a> {
    bytes: &'a [u8],
    position: usize,
}

const fn is_space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

// https://html.spec.whatwg.org/multipage/parsing.html#prescan-a-byte-stream-to-determine-its-encoding — `None` means the scan ran out of bytes, where the caller either waits for more or falls back to `xml_encoding`.
pub(crate) fn prescan(bytes: &[u8]) -> Option<&'static Encoding> {
    // https://html.spec.whatwg.org/multipage/parsing.html#prescan-a-byte-stream-to-determine-its-encoding
    if bytes.starts_with(&[0x3C, 0x00, 0x3F, 0x00, 0x78, 0x00]) {
        return Some(encoding_rs::UTF_16LE);
    }
    if bytes.starts_with(&[0x00, 0x3C, 0x00, 0x3F, 0x00, 0x78]) {
        return Some(encoding_rs::UTF_16BE);
    }
    Prescan { bytes, position: 0 }.run().ok()
}

// https://html.spec.whatwg.org/multipage/parsing.html#xml-encoding
pub(crate) fn xml_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    const TOKEN: &[u8] = b"encoding";
    if !bytes.starts_with(b"<?xml") {
        return None;
    }
    let end = bytes.iter().position(|byte| *byte == b'>')?;
    let start = bytes[..end]
        .windows(TOKEN.len())
        .position(|window| window == TOKEN)?;
    let rest = skip_controls(&bytes[start + TOKEN.len()..]);
    let rest = skip_controls(rest.strip_prefix(b"=")?);
    let (&quote, rest) = rest.split_first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let label = &rest[..rest.iter().position(|byte| *byte == quote)?];
    if label.iter().any(|byte| *byte <= b' ') {
        return None;
    }
    Encoding::for_label(label).map(utf_16_as_utf_8)
}

fn skip_controls(bytes: &[u8]) -> &[u8] {
    let skipped = bytes.iter().take_while(|byte| **byte <= b' ').count();
    &bytes[skipped..]
}

fn utf_16_as_utf_8(encoding: &'static Encoding) -> &'static Encoding {
    if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
        encoding_rs::UTF_8
    } else {
        encoding
    }
}

impl Prescan<'_> {
    fn run(&mut self) -> Result<&'static Encoding, OutOfBytes> {
        loop {
            let rest = &self.bytes[self.position..];
            if rest.starts_with(b"<!--") {
                self.skip_comment()?;
            } else if starts_meta(rest) {
                self.position += b"<meta".len();
                if let Some(encoding) = self.meta()? {
                    return Ok(encoding);
                }
            } else if starts_tag(rest) {
                self.advance_to(|byte| is_space(byte) || byte == b'>')?;
                while self.attribute()?.is_some() {}
            } else if rest.starts_with(b"<!") || rest.starts_with(b"</") || rest.starts_with(b"<?")
            {
                self.advance_to(|byte| byte == b'>')?;
            }
            self.position += 1;
            self.byte()?;
        }
    }

    fn byte(&self) -> Result<u8, OutOfBytes> {
        self.bytes.get(self.position).copied().ok_or(OutOfBytes)
    }

    fn advance_to(&mut self, matches: impl Fn(u8) -> bool) -> Result<(), OutOfBytes> {
        while !matches(self.byte()?) {
            self.position += 1;
        }
        Ok(())
    }

    fn skip_comment(&mut self) -> Result<(), OutOfBytes> {
        let from = self.position + b"<!".len();
        let end = self.bytes[from..]
            .windows(3)
            .position(|window| window == b"-->")
            .ok_or(OutOfBytes)?;
        self.position = from + end + b"--".len();
        Ok(())
    }

    fn meta(&mut self) -> Result<Option<&'static Encoding>, OutOfBytes> {
        let mut seen: Vec<Vec<u8>> = Vec::new();
        let mut got_pragma = false;
        let mut need_pragma = None;
        let mut charset = None;
        while let Some(Attribute { name, value }) = self.attribute()? {
            if seen.contains(&name) {
                continue;
            }
            match name.as_slice() {
                b"http-equiv" => got_pragma |= value == b"content-type",
                b"content" => {
                    if charset.is_none()
                        && let Some(encoding) = meta_content_encoding(&value)
                    {
                        charset = Some(Some(encoding));
                        need_pragma = Some(true);
                    }
                }
                b"charset" => {
                    charset = Some(Encoding::for_label(&value));
                    need_pragma = Some(false);
                }
                _ => {}
            }
            seen.push(name);
        }
        if need_pragma.is_none() || (need_pragma == Some(true) && !got_pragma) {
            return Ok(None);
        }
        Ok(charset.flatten().map(|encoding| {
            if encoding == encoding_rs::X_USER_DEFINED {
                encoding_rs::WINDOWS_1252
            } else {
                utf_16_as_utf_8(encoding)
            }
        }))
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#concept-get-attributes-when-sniffing
    fn attribute(&mut self) -> Result<Option<Attribute>, OutOfBytes> {
        self.advance_to(|byte| !is_space(byte) && byte != b'/')?;
        if self.byte()? == b'>' {
            return Ok(None);
        }
        let mut name = Vec::new();
        loop {
            match self.byte()? {
                b'=' if !name.is_empty() => break,
                byte if is_space(byte) => {
                    self.advance_to(|byte| !is_space(byte))?;
                    if self.byte()? != b'=' {
                        return Ok(Some(Attribute {
                            name,
                            value: Vec::new(),
                        }));
                    }
                    break;
                }
                b'/' | b'>' => {
                    return Ok(Some(Attribute {
                        name,
                        value: Vec::new(),
                    }));
                }
                byte => name.push(byte.to_ascii_lowercase()),
            }
            self.position += 1;
        }
        self.position += 1;
        let value = self.attribute_value()?;
        Ok(Some(Attribute { name, value }))
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#concept-get-attributes-when-sniffing
    fn attribute_value(&mut self) -> Result<Vec<u8>, OutOfBytes> {
        self.advance_to(|byte| !is_space(byte))?;
        let mut value = Vec::new();
        let first = self.byte()?;
        if first == b'"' || first == b'\'' {
            loop {
                self.position += 1;
                let byte = self.byte()?;
                if byte == first {
                    self.position += 1;
                    return Ok(value);
                }
                value.push(byte.to_ascii_lowercase());
            }
        }
        loop {
            let byte = self.byte()?;
            if is_space(byte) || byte == b'>' {
                return Ok(value);
            }
            value.push(byte.to_ascii_lowercase());
            self.position += 1;
        }
    }
}

fn starts_meta(rest: &[u8]) -> bool {
    const TAG: &[u8] = b"<meta";
    rest.get(..TAG.len())
        .is_some_and(|tag| tag.eq_ignore_ascii_case(TAG))
        && rest
            .get(TAG.len())
            .is_some_and(|byte| is_space(*byte) || *byte == b'/')
}

fn starts_tag(rest: &[u8]) -> bool {
    let Some(rest) = rest.strip_prefix(b"<") else {
        return false;
    };
    rest.strip_prefix(b"/")
        .unwrap_or(rest)
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#algorithm-for-extracting-a-character-encoding-from-a-meta-element — the prescan lowercases every attribute value it reads.
fn meta_content_encoding(value: &[u8]) -> Option<&'static Encoding> {
    const TOKEN: &[u8] = b"charset";
    let mut rest = value;
    loop {
        let start = rest
            .windows(TOKEN.len())
            .position(|window| window == TOKEN)?;
        rest = rest[start + TOKEN.len()..].trim_ascii_start();
        let Some(after) = rest.strip_prefix(b"=") else {
            continue;
        };
        let after = after.trim_ascii_start();
        let (&first, quoted) = after.split_first()?;
        let label = if first == b'"' || first == b'\'' {
            &quoted[..quoted.iter().position(|byte| *byte == first)?]
        } else {
            let end = after
                .iter()
                .position(|byte| is_space(*byte) || *byte == b';')
                .unwrap_or(after.len());
            &after[..end]
        };
        return Encoding::for_label(label);
    }
}
