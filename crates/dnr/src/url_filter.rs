// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=46

use std::ops::Range;

use crate::rule::MatchInput;

pub(crate) const NGRAM_SIZE: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    None,
    Boundary,
    Subdomain,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UrlFilter {
    pattern: Vec<u8>,
    case_sensitive: bool,
    anchor_left: Anchor,
    anchor_right: Anchor,
    required_ngrams: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UrlFilterError {
    SubdomainAnchorFollowedByWildcard,
}

impl UrlFilter {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=79
    pub(crate) fn parse(filter: &str, case_sensitive: bool) -> Result<Self, UrlFilterError> {
        let bytes = filter.as_bytes();
        let (anchor_left, mut index) = if bytes.first() == Some(&b'|') {
            if bytes.get(1) == Some(&b'|') {
                (Anchor::Subdomain, 2)
            } else {
                (Anchor::Boundary, 1)
            }
        } else {
            (Anchor::None, 0)
        };
        let pattern_start = index;
        while index < bytes.len() && !is_at_right_anchor(bytes, index) {
            index += 1;
        }
        let pattern_end = index;
        let anchor_right = if bytes.get(index) == Some(&b'|') {
            Anchor::Boundary
        } else {
            Anchor::None
        };
        if anchor_left == Anchor::Subdomain && bytes.get(index) == Some(&b'*') {
            return Err(UrlFilterError::SubdomainAnchorFollowedByWildcard);
        }
        let pattern: Vec<u8> = if case_sensitive {
            bytes[pattern_start..pattern_end].to_vec()
        } else {
            bytes[pattern_start..pattern_end]
                .iter()
                .map(u8::to_ascii_lowercase)
                .collect()
        };
        if anchor_left == Anchor::Subdomain && pattern.first() == Some(&b'*') {
            return Err(UrlFilterError::SubdomainAnchorFollowedByWildcard);
        }
        let required_ngrams = required_ngrams(&pattern);
        Ok(Self {
            pattern,
            case_sensitive,
            anchor_left,
            anchor_right,
            required_ngrams,
        })
    }

    pub(crate) fn required_ngrams(&self) -> &[u64] {
        &self.required_ngrams
    }

    pub(crate) fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=351
    pub(crate) fn matches(&self, input: &MatchInput<'_>) -> bool {
        let spec = if self.case_sensitive {
            input.spec
        } else {
            input.lower_spec
        };
        if spec.is_empty() {
            return false;
        }
        let mut anchor_left = self.anchor_left;
        let mut anchor_right = self.anchor_right;
        if self.pattern.first() == Some(&b'*') {
            anchor_left = Anchor::None;
        }
        if self.pattern.last() == Some(&b'*') {
            anchor_right = Anchor::None;
        }
        is_case_sensitive_match(
            spec.as_bytes(),
            input.host_start..input.host_end,
            &self.pattern,
            anchor_left,
            anchor_right,
        )
    }
}

fn is_at_right_anchor(bytes: &[u8], index: usize) -> bool {
    bytes.get(index) == Some(&b'|') && index > 0 && index + 1 == bytes.len()
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=227
fn is_case_sensitive_match(
    spec: &[u8],
    host: Range<usize>,
    pattern: &[u8],
    anchor_left: Anchor,
    anchor_right: Anchor,
) -> bool {
    let subpatterns: Vec<&[u8]> = pattern
        .split(|byte| *byte == b'*')
        .filter(|subpattern| !subpattern.is_empty())
        .collect();
    if subpatterns.is_empty() {
        return anchor_left == Anchor::None || anchor_right == Anchor::None;
    }
    if subpatterns.len() == 1 {
        return does_text_match_last_subpattern(
            anchor_left,
            anchor_right,
            spec,
            host,
            subpatterns[0],
        );
    }
    let first = subpatterns[0];
    let mut from = 0;
    let mut first_remaining = 1;
    match anchor_left {
        Anchor::Boundary => {
            if !starts_with_fuzzy(spec, first) {
                return false;
            }
            from = first.len();
        }
        Anchor::Subdomain => {
            if host.is_empty() {
                return false;
            }
            let Some(match_begin) = find_subdomain_anchored_subpattern(spec, host, first) else {
                return false;
            };
            from = match_begin + first.len();
        }
        Anchor::None => first_remaining = 0,
    }
    let last = subpatterns[subpatterns.len() - 1];
    for subpattern in &subpatterns[first_remaining..subpatterns.len() - 1] {
        let Some(position) = find_subpattern(&spec[from..], subpattern) else {
            return false;
        };
        from += position + subpattern.len();
    }
    does_text_match_last_subpattern(
        Anchor::None,
        anchor_right,
        &spec[from..],
        Range::default(),
        last,
    )
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=154
fn does_text_match_last_subpattern(
    anchor_left: Anchor,
    anchor_right: Anchor,
    text: &[u8],
    host: Range<usize>,
    subpattern: &[u8],
) -> bool {
    if subpattern.is_empty() {
        return text.is_empty() || anchor_right == Anchor::None;
    }
    if does_text_match_last_subpattern_inner(anchor_left, anchor_right, text, &host, subpattern) {
        return true;
    }
    if subpattern.last() == Some(&b'^') {
        return does_text_match_last_subpattern_inner(
            anchor_left,
            Anchor::Boundary,
            text,
            &host,
            &subpattern[..subpattern.len() - 1],
        );
    }
    false
}

fn does_text_match_last_subpattern_inner(
    anchor_left: Anchor,
    anchor_right: Anchor,
    text: &[u8],
    host: &Range<usize>,
    subpattern: &[u8],
) -> bool {
    match (anchor_left, anchor_right) {
        (Anchor::None, Anchor::None) => find_subpattern(text, subpattern).is_some(),
        (Anchor::None, Anchor::Boundary) => ends_with_fuzzy(text, subpattern),
        (Anchor::Boundary, Anchor::None) => starts_with_fuzzy(text, subpattern),
        (Anchor::Boundary, Anchor::Boundary) => {
            text.len() == subpattern.len() && starts_with_fuzzy(text, subpattern)
        }
        (Anchor::Subdomain, Anchor::None) => {
            !host.is_empty()
                && find_subdomain_anchored_subpattern(text, host.clone(), subpattern).is_some()
        }
        (Anchor::Subdomain, Anchor::Boundary) => {
            !host.is_empty()
                && text.len() >= subpattern.len()
                && is_subdomain_anchored(text, host, text.len() - subpattern.len())
                && ends_with_fuzzy(text, subpattern)
        }
        (Anchor::Boundary | Anchor::None | Anchor::Subdomain, _) => false,
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=82
fn is_subdomain_anchored(spec: &[u8], host: &Range<usize>, position: usize) -> bool {
    if position > spec.len() {
        return false;
    }
    position == host.start
        || (position > host.start && position <= host.end && spec[position - 1] == b'.')
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=109
fn find_subdomain_anchored_subpattern(
    spec: &[u8],
    host: Range<usize>,
    subpattern: &[u8],
) -> Option<usize> {
    let max_match_end = host.end.saturating_add(subpattern.len()).min(spec.len());
    let candidate = spec.get(..max_match_end)?;
    let url_host = spec.get(..host.end)?;
    let mut position = host.start;
    while position <= host.end {
        let found = position + find_subpattern(candidate.get(position..)?, subpattern)?;
        if is_subdomain_anchored(spec, &host, found) {
            return Some(found);
        }
        let dot = url_host
            .get(found..)?
            .iter()
            .position(|byte| *byte == b'.')?;
        position = found + dot + 1;
    }
    None
}

fn find_subpattern(text: &[u8], subpattern: &[u8]) -> Option<usize> {
    if subpattern.contains(&b'^') {
        find_fuzzy(text, subpattern)
    } else {
        find_subslice(text, subpattern)
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/fuzzy_pattern_matching.cc;l=47
fn find_fuzzy(text: &[u8], subpattern: &[u8]) -> Option<usize> {
    if subpattern.is_empty() {
        return Some(0);
    }
    if subpattern.len() > text.len() {
        return None;
    }
    (0..=text.len() - subpattern.len()).find(|from| starts_with_fuzzy(&text[*from..], subpattern))
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/fuzzy_pattern_matching.cc;l=27
fn starts_with_fuzzy(text: &[u8], subpattern: &[u8]) -> bool {
    subpattern.len() <= text.len()
        && subpattern
            .iter()
            .zip(text)
            .all(|(pattern, byte)| fuzzy_byte_matches(*pattern, *byte))
}

fn ends_with_fuzzy(text: &[u8], subpattern: &[u8]) -> bool {
    subpattern.len() <= text.len()
        && starts_with_fuzzy(&text[text.len() - subpattern.len()..], subpattern)
}

fn fuzzy_byte_matches(pattern: u8, byte: u8) -> bool {
    pattern == byte || (pattern == b'^' && is_separator(byte))
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=11
pub(crate) fn is_separator(byte: u8) -> bool {
    !byte.is_ascii_alphanumeric() && !matches!(byte, b'_' | b'-' | b'.' | b'%')
}

fn find_subslice(text: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    text.windows(needle.len())
        .position(|window| window == needle)
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=535
fn required_ngrams(pattern: &[u8]) -> Vec<u64> {
    let lower: Vec<u8> = pattern.iter().map(u8::to_ascii_lowercase).collect();
    let mut ngrams = Vec::new();
    let mut run_start = 0;
    for (index, byte) in lower.iter().enumerate() {
        if matches!(*byte, b'*' | b'^') {
            ngrams.extend(windows_of(&lower[run_start..index]));
            run_start = index + 1;
        }
    }
    ngrams.extend(windows_of(&lower[run_start..]));
    ngrams.sort_unstable();
    ngrams.dedup();
    ngrams
}

fn windows_of(run: &[u8]) -> Vec<u64> {
    if run.len() < NGRAM_SIZE {
        return Vec::new();
    }
    run.windows(NGRAM_SIZE).map(ngram_key).collect()
}

pub(crate) fn ngram_key(bytes: &[u8]) -> u64 {
    let mut buffer = [0_u8; 8];
    buffer[..NGRAM_SIZE].copy_from_slice(&bytes[..NGRAM_SIZE]);
    u64::from_le_bytes(buffer)
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=452 — the n-gram set of a URL is unique and sorted
pub(crate) fn ngrams_of(text: &[u8], out: &mut Vec<u64>) {
    if text.len() < NGRAM_SIZE {
        return;
    }
    out.extend(text.windows(NGRAM_SIZE).map(ngram_key));
    out.sort_unstable();
    out.dedup();
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::UrlFilter;
    use crate::rule::{MatchInput, Method, MethodBits, ResourceType, TypeBits};

    fn input<'a>(url: &'a Url, lower_spec: &'a str) -> MatchInput<'a> {
        let (host_start, host_end) = {
            let start = url.as_str().find("://").map_or(0, |index| index + 3);
            let authority_end = url.as_str()[start..]
                .find(['/', '?', '#'])
                .map_or(url.as_str().len(), |offset| start + offset);
            (start, authority_end)
        };
        MatchInput {
            url,
            spec: url.as_str(),
            lower_spec,
            host_start,
            host_end,
            initiator_host: None,
            top_host: None,
            method: Method::Get.bit(),
            resource_type: ResourceType::Image.bit(),
            resource: ResourceType::Image,
            is_third_party: false,
            tab_id: None,
            response_headers: None,
        }
    }

    fn matches(filter: &str, case_sensitive: bool, text: &str) -> bool {
        let url = Url::parse(text).expect("url");
        let lower = url.as_str().to_ascii_lowercase();
        let filter = UrlFilter::parse(filter, case_sensitive).expect("filter");
        filter.matches(&input(&url, &lower))
    }

    #[test]
    fn catches_anchoring_a_plain_pattern() {
        assert!(matches("example", false, "https://a.test/example"));
        assert!(!matches("example", false, "https://a.test/nope"));
    }

    #[test]
    fn catches_ignoring_the_left_anchor() {
        assert!(!matches("|example", false, "https://example.test/"));
        assert!(matches("|https://example", false, "https://example.test/"));
    }

    #[test]
    fn catches_ignoring_the_subdomain_anchor() {
        assert!(matches("||example.com", false, "https://example.com/a"));
        assert!(matches("||example.com", false, "https://a.example.com/a"));
        assert!(!matches("||example.com", false, "https://notexample.com/a"));
        assert!(!matches(
            "||example.com",
            false,
            "https://a.test/?u=example.com"
        ));
    }

    #[test]
    fn catches_ignoring_the_right_anchor() {
        assert!(matches("/end|", false, "https://a.test/end"));
        assert!(!matches("/end|", false, "https://a.test/end?x=1"));
    }

    #[test]
    fn catches_requiring_a_separator_byte_at_the_end() {
        assert!(matches("||a.test^", false, "https://a.test/x"));
        assert!(!matches("||a.test^", false, "https://a.testx/x"));
        assert!(matches("a.test^", false, "https://a.test"));
    }

    #[test]
    fn catches_treating_a_wildcard_as_a_literal() {
        assert!(matches("a*com", false, "https://a.example.com/"));
        assert!(!matches("a*z", false, "https://a.example.com/"));
    }

    #[test]
    fn catches_dropping_the_case_fold() {
        assert!(matches("EXAMPLE.com", false, "https://example.COM/"));
        assert!(!matches("EXAMPLE", true, "https://example.com/example"));
        assert!(matches("EXAMPLE", true, "https://example.com/EXAMPLE"));
    }

    #[test]
    fn catches_indexing_on_a_ngram_the_url_lacks() {
        let filter = UrlFilter::parse("||example.com/a*b^", false).expect("filter");
        let url = Url::parse("https://example.com/axxb").expect("url");
        let lower = url.as_str().to_ascii_lowercase();
        let mut ngrams = Vec::new();
        super::ngrams_of(lower.as_bytes(), &mut ngrams);
        assert_ne!(filter.required_ngrams().len(), 0);
        assert!(
            filter
                .required_ngrams()
                .iter()
                .all(|ngram| ngrams.binary_search(ngram).is_ok())
        );
    }
}
