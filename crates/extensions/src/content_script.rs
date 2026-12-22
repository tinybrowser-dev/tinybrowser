use serde::{Deserialize, Serialize};
use url::Url;

use crate::manifest::{ContentScript, RunAt, World};

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the browser decides which declared scripts a document runs, and the renderer only receives the typed result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentScriptRequest {
    pub url: Url,
    pub top_frame: bool,
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — one matched declaration with its file bodies already resolved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentScriptInjection {
    pub extension: crate::id::ExtensionId,
    pub name: String,
    pub run_at: RunAt,
    pub world: World,
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — a registered user script names its world, and an absent id is the default USER_SCRIPT world.
    pub world_id: Option<String>,
    pub js: Vec<String>,
    pub css: Vec<String>,
}

impl ContentScriptRequest {
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#inject-into-related-frames — `initiator` is the nearest ancestor document URL the browser resolved for this document.
    #[must_use]
    pub fn injection_url(&self, script: &ContentScript, initiator: Option<&Url>) -> Url {
        let Some(initiator) = initiator else {
            return self.url.clone();
        };
        if script.match_origin_as_fallback {
            if matches!(self.url.scheme(), "about" | "blob" | "data" | "filesystem") {
                return origin_url(initiator);
            }
            return self.url.clone();
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#inject-into-related-frames — match_origin_as_fallback wins when both are set.
        if script.match_about_blank
            && self.url.scheme() == "about"
            && matches!(self.url.path(), "blank" | "srcdoc")
        {
            return initiator.clone();
        }
        self.url.clone()
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#exclude-matches-and-globs
    #[must_use]
    pub fn matches(&self, script: &ContentScript, initiator: Option<&Url>) -> bool {
        if !self.top_frame && !script.all_frames {
            return false;
        }
        let url = self.injection_url(script, initiator);
        if !script.matches.iter().any(|pattern| pattern.matches(&url)) {
            return false;
        }
        if script
            .exclude_matches
            .iter()
            .any(|pattern| pattern.matches(&url))
        {
            return false;
        }
        let spec = url.as_str();
        if !script.include_globs.is_empty()
            && !script
                .include_globs
                .iter()
                .any(|glob| match_glob(spec, glob))
        {
            return false;
        }
        !script
            .exclude_globs
            .iter()
            .any(|glob| match_glob(spec, glob))
    }
}

fn origin_url(url: &Url) -> Url {
    let mut origin = url.origin().ascii_serialization();
    if !origin.ends_with('/') {
        origin.push('/');
    }
    Url::parse(&origin).unwrap_or_else(|_| url.clone())
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc — `\` escapes a wildcard, `?` matches at most one character, and `*` matches any run.
fn match_glob(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let mut ti = 0;
    let mut pi = 0;
    loop {
        let (maximum, next) = eat_wildcards(&pattern, pi);
        pi = next;
        if !search_for_chars(&pattern, &mut pi, &text, &mut ti, maximum) {
            return false;
        }
        if pi == pattern.len() {
            return ti == text.len();
        }
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc — EatWildcards
fn eat_wildcards(pattern: &[char], mut pi: usize) -> (isize, usize) {
    let mut question_marks = 0;
    let mut asterisk = false;
    while let Some(&character) = pattern.get(pi) {
        match character {
            '?' => question_marks += 1,
            '*' => asterisk = true,
            _ => break,
        }
        pi += 1;
    }
    if asterisk {
        (-1, pi)
    } else {
        (question_marks, pi)
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc — SearchForChars
fn search_for_chars(
    pattern: &[char],
    pi: &mut usize,
    text: &[char],
    ti: &mut usize,
    mut maximum_distance: isize,
) -> bool {
    let pattern_start = *pi;
    let mut text_start = *ti;
    let mut escape = false;
    loop {
        if *pi == pattern.len() {
            if *ti == text.len() {
                return true;
            }
        } else if !escape && matches!(pattern[*pi], '*' | '?') {
            return true;
        } else if !escape && pattern[*pi] == '\\' {
            escape = true;
            *pi += 1;
            continue;
        } else {
            escape = false;
            if *ti == text.len() {
                return false;
            }
            if pattern[*pi] == text[*ti] {
                *pi += 1;
                *ti += 1;
                continue;
            }
        }
        if maximum_distance == 0 {
            return false;
        }
        maximum_distance -= 1;
        *pi = pattern_start;
        text_start += 1;
        *ti = text_start;
    }
}
