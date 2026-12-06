// https://mimesniff.spec.whatwg.org/#mime-type-representation
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MimeType {
    essence: String,
    // https://mimesniff.spec.whatwg.org/#parse-a-mime-type
    parameters: Vec<(String, String)>,
}

impl MimeType {
    #[must_use]
    pub fn essence(&self) -> &str {
        &self.essence
    }

    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<&str> {
        self.parameters
            .iter()
            .find(|(existing, _)| existing == name)
            .map(|(_, value)| value.as_str())
    }

    #[must_use]
    pub fn is_javascript(&self) -> bool {
        is_javascript_essence(&self.essence)
    }

    // https://mimesniff.spec.whatwg.org/#html-mime-type
    #[must_use]
    pub fn html(&self) -> bool {
        self.essence == "text/html"
    }

    // https://mimesniff.spec.whatwg.org/#xml-mime-type
    #[must_use]
    pub fn xml(&self) -> bool {
        let subtype = self
            .essence
            .split_once('/')
            .map_or("", |(_, subtype)| subtype);
        subtype == "xml" || subtype.ends_with("+xml")
    }

    // https://mimesniff.spec.whatwg.org/#image-mime-type
    #[must_use]
    pub fn image(&self) -> bool {
        self.essence.starts_with("image/")
    }

    // https://mimesniff.spec.whatwg.org/#audio-or-video-mime-type
    #[must_use]
    pub fn av(&self) -> bool {
        self.essence.starts_with("audio/")
            || self.essence.starts_with("video/")
            || self.essence == "application/ogg"
    }

    // https://mimesniff.spec.whatwg.org/#serialize-a-mime-type
    #[must_use]
    pub fn serialize(&self) -> String {
        let mut serialization = self.essence.clone();
        for (name, value) in &self.parameters {
            serialization.push(';');
            serialization.push_str(name);
            serialization.push('=');
            if value.is_empty() || !is_http_token(value) {
                serialization.push('"');
                for character in value.chars() {
                    if character == '"' || character == '\\' {
                        serialization.push('\\');
                    }
                    serialization.push(character);
                }
                serialization.push('"');
            } else {
                serialization.push_str(value);
            }
        }
        serialization
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#javascript-mime-type-essence-match
#[must_use]
pub fn is_javascript_essence(essence: &str) -> bool {
    // https://mimesniff.spec.whatwg.org/#javascript-mime-type
    [
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ]
    .iter()
    .any(|known| essence.eq_ignore_ascii_case(known))
}

// https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
// https://mimesniff.spec.whatwg.org/#supplied-mime-type-detection-algorithm
#[must_use]
pub fn extract_mime_type(value: &str) -> Option<MimeType> {
    let mut mime_type: Option<MimeType> = None;
    let mut essence: Option<String> = None;
    let mut charset: Option<String> = None;
    for item in crate::split_header_value(value) {
        let Some(mut parsed) = parse_mime_type(&item) else {
            continue;
        };
        if parsed.essence == "*/*" {
            continue;
        }
        if essence.as_deref() == Some(parsed.essence.as_str()) {
            if parsed.parameter("charset").is_none()
                && let Some(propagated) = charset.clone()
            {
                parsed.parameters.push(("charset".to_owned(), propagated));
            }
        } else {
            charset = parsed.parameter("charset").map(str::to_owned);
            essence = Some(parsed.essence.clone());
        }
        mime_type = Some(parsed);
    }
    mime_type
}

// https://mimesniff.spec.whatwg.org/#parse-a-mime-type
#[must_use]
pub fn parse_mime_type(input: &str) -> Option<MimeType> {
    let characters: Vec<char> = trim_http_ws(input).chars().collect();
    let mut position = 0;

    let mut kind = String::new();
    while position < characters.len() && characters[position] != '/' {
        kind.push(characters[position]);
        position += 1;
    }
    if kind.is_empty() || !is_http_token(&kind) || position == characters.len() {
        return None;
    }
    position += 1;

    let mut subtype = String::new();
    while position < characters.len() && characters[position] != ';' {
        subtype.push(characters[position]);
        position += 1;
    }
    while subtype.chars().last().is_some_and(is_http_whitespace) {
        subtype.pop();
    }
    if subtype.is_empty() || !is_http_token(&subtype) {
        return None;
    }

    let mut parameters: Vec<(String, String)> = Vec::new();
    while position < characters.len() {
        position += 1;
        while position < characters.len() && is_http_whitespace(characters[position]) {
            position += 1;
        }
        let mut name = String::new();
        while position < characters.len()
            && characters[position] != ';'
            && characters[position] != '='
        {
            name.push(characters[position]);
            position += 1;
        }
        let name = name.to_ascii_lowercase();
        if position < characters.len() {
            if characters[position] == ';' {
                continue;
            }
            position += 1;
        }
        if position == characters.len() {
            break;
        }
        let value = if characters[position] == '"' {
            let value = collect_http_quoted_string(&characters, &mut position);
            while position < characters.len() && characters[position] != ';' {
                position += 1;
            }
            value
        } else {
            let mut value = String::new();
            while position < characters.len() && characters[position] != ';' {
                value.push(characters[position]);
                position += 1;
            }
            while value.chars().last().is_some_and(is_http_whitespace) {
                value.pop();
            }
            if value.is_empty() {
                continue;
            }
            value
        };
        if !name.is_empty()
            && is_http_token(&name)
            && value.chars().all(is_http_quoted_string_token)
            && !parameters.iter().any(|(existing, _)| *existing == name)
        {
            // https://mimesniff.spec.whatwg.org/#parse-a-mime-type
            let value = if name == "charset" {
                value.to_ascii_lowercase()
            } else {
                value
            };
            parameters.push((name, value));
        }
    }

    Some(MimeType {
        essence: format!(
            "{}/{}",
            kind.to_ascii_lowercase(),
            subtype.to_ascii_lowercase()
        ),
        parameters,
    })
}

// https://fetch.spec.whatwg.org/#collect-an-http-quoted-string
fn collect_http_quoted_string(characters: &[char], position: &mut usize) -> String {
    *position += 1;
    let mut value = String::new();
    loop {
        while *position < characters.len()
            && characters[*position] != '"'
            && characters[*position] != '\\'
        {
            value.push(characters[*position]);
            *position += 1;
        }
        if *position == characters.len() {
            return value;
        }
        let quote_or_backslash = characters[*position];
        *position += 1;
        if quote_or_backslash == '\\' {
            if *position == characters.len() {
                value.push('\\');
                return value;
            }
            value.push(characters[*position]);
            *position += 1;
        } else {
            return value;
        }
    }
}

// https://fetch.spec.whatwg.org/#http-whitespace
fn is_http_whitespace(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\r' | ' ')
}

fn trim_http_ws(value: &str) -> &str {
    value.trim_matches(is_http_whitespace)
}

// https://mimesniff.spec.whatwg.org/#http-token-code-point
fn is_http_token_char(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            '!' | '#'
                | '$'
                | '%'
                | '&'
                | '\''
                | '*'
                | '+'
                | '-'
                | '.'
                | '^'
                | '_'
                | '`'
                | '|'
                | '~'
        )
}

fn is_http_token(value: &str) -> bool {
    !value.is_empty() && value.chars().all(is_http_token_char)
}

// https://mimesniff.spec.whatwg.org/#http-quoted-string-token-code-point
fn is_http_quoted_string_token(character: char) -> bool {
    character == '\t'
        || ('\u{20}'..='\u{7e}').contains(&character)
        || ('\u{80}'..='\u{ff}').contains(&character)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn javascript_essence_matches_the_spec_list() {
        assert!(is_javascript_essence("text/javascript"));
        assert!(is_javascript_essence("TEXT/JAVASCRIPT1.5"));
        assert!(!is_javascript_essence("text/plain"));
        assert!(
            parse_mime_type("Application/JavaScript; charset=utf-8")
                .is_some_and(|mime| mime.is_javascript())
        );
    }
}
