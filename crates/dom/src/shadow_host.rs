use markup5ever::{QualName, ns};

// https://dom.spec.whatwg.org/#valid-shadow-host-name
#[must_use]
pub fn is_valid_shadow_host(name: &QualName) -> bool {
    let local = name.local.as_str();
    if name.ns != ns!(html) {
        return false;
    }
    matches!(
        local,
        "article"
            | "aside"
            | "blockquote"
            | "body"
            | "div"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "main"
            | "nav"
            | "p"
            | "section"
            | "span"
    ) || is_valid_custom_element_name(local)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#valid-custom-element-name
#[must_use]
pub fn is_valid_custom_element_name(local: &str) -> bool {
    local.contains('-')
        && local.starts_with(|first: char| first.is_ascii_lowercase())
        && !local.contains(|ch: char| {
            ch.is_ascii_uppercase() || ch.is_ascii_whitespace() || matches!(ch, '\0' | '/' | '>')
        })
        && !matches!(
            local,
            "annotation-xml"
                | "color-profile"
                | "font-face"
                | "font-face-src"
                | "font-face-uri"
                | "font-face-format"
                | "font-face-name"
                | "missing-glyph"
        )
}
