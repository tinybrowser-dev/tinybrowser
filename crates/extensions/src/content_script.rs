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

#[cfg(test)]
mod tests {
    use super::{ContentScriptRequest, match_glob};
    use crate::manifest::{ContentScript, RunAt, World};
    use crate::match_pattern::MatchPattern;
    use url::Url;

    fn script(matches: &str) -> ContentScript {
        ContentScript {
            matches: vec![MatchPattern::parse(matches).expect("pattern")],
            exclude_matches: Vec::new(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            js: vec!["script.js".to_owned()],
            css: Vec::new(),
            all_frames: false,
            match_about_blank: false,
            match_origin_as_fallback: false,
            run_at: RunAt::DocumentIdle,
            world: World::Isolated,
        }
    }

    fn request(url: &str, top_frame: bool) -> ContentScriptRequest {
        ContentScriptRequest {
            url: Url::parse(url).expect("url"),
            top_frame,
        }
    }

    fn initiator(url: &str) -> Url {
        Url::parse(url).expect("url")
    }

    #[test]
    fn a_declaration_matches_its_pattern_and_host() {
        let declaration = script("https://*.example.test/*");
        assert!(request("https://www.example.test/path", true).matches(&declaration, None));
        assert!(!request("http://www.example.test/path", true).matches(&declaration, None));
    }

    #[test]
    fn exclude_matches_and_globs_win_over_a_match() {
        let mut declaration = script("*://*/*");
        declaration.exclude_matches =
            vec![MatchPattern::parse("https://*.test/private/*").expect("p")];
        declaration.exclude_globs = vec!["*/blocked*".to_owned()];
        assert!(request("https://a.test/ok", true).matches(&declaration, None));
        assert!(!request("https://a.test/private/x", true).matches(&declaration, None));
        assert!(!request("https://a.test/blocked/x", true).matches(&declaration, None));
    }

    #[test]
    fn include_globs_narrow_the_match() {
        let mut declaration = script("https://*.example.test/*");
        declaration.include_globs = vec!["*example.test/???s/*".to_owned()];
        assert!(
            request("https://www.example.test/arts/index.html", true).matches(&declaration, None)
        );
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#exclude-matches-and-globs — each `?` matches at most one character, so a shorter name still matches.
        assert!(
            request("https://www.example.test/jobs/index.html", true).matches(&declaration, None)
        );
        assert!(
            !request("https://www.example.test/photo/index.html", true).matches(&declaration, None)
        );
    }

    #[test]
    fn a_child_frame_requires_all_frames() {
        let declaration = script("https://example.test/*");
        assert!(!request("https://example.test/", false).matches(&declaration, None));
        let mut all = declaration;
        all.all_frames = true;
        assert!(request("https://example.test/", false).matches(&all, None));
    }

    #[test]
    fn match_about_blank_uses_the_initiator_url() {
        let mut declaration = script("https://example.test/maps/*");
        declaration.match_about_blank = true;
        declaration.all_frames = true;
        let request = request("about:blank", false);
        assert!(request.matches(
            &declaration,
            Some(&initiator("https://example.test/maps/start"))
        ));
        assert!(!request.matches(&declaration, Some(&initiator("https://example.test/other"))));
        assert!(!request.matches(&declaration, None));
    }

    #[test]
    fn match_origin_as_fallback_uses_the_initiator_origin() {
        let mut declaration = script("https://example.test/*");
        declaration.match_origin_as_fallback = true;
        let origin = initiator("https://example.test/deep/path");
        for url in [
            "about:blank",
            "data:text/html,hello",
            "blob:https://example.test/0f8a6a58-2c56-4b49-8bd9-1e6b8f0a4d21",
        ] {
            assert!(
                request(url, true).matches(&declaration, Some(&origin)),
                "{url}"
            );
        }
        assert!(
            !request("https://other.test/", true).matches(&declaration, Some(&origin)),
            "a real URL is matched as itself"
        );
        assert!(!request("about:blank", true).matches(&declaration, None));
    }

    #[test]
    fn glob_wildcards_follow_chromium() {
        assert!(match_glob(
            "https://www.example.com/foo/bar",
            "https://???.example.com/foo/*"
        ));
        assert!(match_glob(
            "https://the.example.com/foo/",
            "https://???.example.com/foo/*"
        ));
        assert!(match_glob(
            "https://my.example.com/foo/bar",
            "https://???.example.com/foo/*"
        ));
        assert!(!match_glob(
            "https://example.com/foo/",
            "https://???.example.com/foo/*"
        ));
        assert!(match_glob("a*c", "a\\*c"));
        assert!(!match_glob("abc", "a\\*c"));
    }
}
