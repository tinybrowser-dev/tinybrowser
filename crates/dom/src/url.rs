use std::fmt::Write as _;
use std::ops::Deref;
use std::str::FromStr;
use std::sync::Arc;

use url::Url;

#[derive(Clone, Debug)]
pub struct DocumentUrl {
    base_url: Arc<Url>,
}

impl DocumentUrl {
    #[must_use]
    pub fn shared(&self) -> Arc<Url> {
        Arc::clone(&self.base_url)
    }

    #[must_use]
    pub fn resolve_relative(
        &self,
        raw: &str,
        encoding: &'static encoding_rs::Encoding,
    ) -> Option<Url> {
        if cfg!(windows)
            && let Some(path) = windows_absolute_path_as_url_path(raw)
        {
            return self.base_url.join(&path).ok();
        }
        encoding_parse_url(raw, &self.base_url, encoding)
    }
}

// https://url.spec.whatwg.org/#concept-url-parser
// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#encoding-parsing-a-url
#[must_use]
pub fn encoding_parse_url(
    href: &str,
    base: &Url,
    encoding: &'static encoding_rs::Encoding,
) -> Option<Url> {
    let mut url = base.join(href).ok()?;
    // https://url.spec.whatwg.org/#query-state
    if encoding == encoding_rs::UTF_8 || !matches!(url.scheme(), "ftp" | "file" | "http" | "https")
    {
        return Some(url);
    }
    // https://url.spec.whatwg.org/#concept-basic-url-parser — C0 control or space is stripped from both ends, and tab or newline everywhere.
    let input = href
        .trim_matches(|ch: char| ch <= ' ')
        .replace(['\t', '\n', '\r'], "");
    let before_fragment = input.split('#').next().unwrap_or_default();
    let Some((_, raw)) = before_fragment.split_once('?') else {
        return Some(url);
    };
    // https://url.spec.whatwg.org/#string-percent-encode-after-encoding
    let mut encoder = encoding.new_encoder();
    let mut query = String::with_capacity(raw.len());
    let mut remaining = raw;
    let mut buffer = [0u8; 256];
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(remaining, &mut buffer, true);
        // https://url.spec.whatwg.org/#percent-encode
        query.push_str(
            &percent_encoding::percent_encode(
                &buffer[..written],
                &percent_encoding::AsciiSet::EMPTY,
            )
            .to_string(),
        );
        remaining = &remaining[read..];
        match result {
            encoding_rs::EncoderResult::InputEmpty => break,
            encoding_rs::EncoderResult::OutputFull => {}
            encoding_rs::EncoderResult::Unmappable(ch) => {
                let _ = write!(query, "%26%23{}%3B", ch as u32);
            }
        }
    }
    url.set_query(Some(&query));
    Some(url)
}

impl Default for DocumentUrl {
    fn default() -> Self {
        Self::from(
            Url::parse("data:text/css;charset=utf-8;base64,")
                .expect("built-in default document URL is valid"),
        )
    }
}

impl FromStr for DocumentUrl {
    type Err = <Url as FromStr>::Err;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from(Url::parse(s)?))
    }
}

impl From<Url> for DocumentUrl {
    fn from(base_url: Url) -> Self {
        Self {
            base_url: Arc::new(base_url),
        }
    }
}

impl From<Arc<Url>> for DocumentUrl {
    fn from(base_url: Arc<Url>) -> Self {
        Self { base_url }
    }
}

impl Deref for DocumentUrl {
    type Target = Url;
    fn deref(&self) -> &Self::Target {
        &self.base_url
    }
}

fn windows_absolute_path_as_url_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let is_windows_path = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    is_windows_path.then(|| format!("/{}", raw.replace('\\', "/")))
}
