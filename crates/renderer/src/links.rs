use blitz_dom::BaseDocument;
use url::Url;

use crate::dom::tree::{attr, is_html_element};

// https://infra.spec.whatwg.org/#ascii-tab-or-newline
fn contains_ascii_tab_or_newline(value: &str) -> bool {
    value.chars().any(|c| matches!(c, '\t' | '\n' | '\r'))
}

// https://html.spec.whatwg.org/multipage/semantics.html#get-an-element's-target
pub(crate) fn resolve_target(element_target: Option<&str>, base_target: Option<&str>) -> String {
    let target = element_target.or(base_target).unwrap_or_default();
    // https://html.spec.whatwg.org/multipage/semantics.html#get-an-element's-target — a target with a tab, newline and "<" can smuggle dangling markup, so it is reset
    if target.contains('<') && contains_ascii_tab_or_newline(target) {
        return "_blank".to_owned();
    }
    if target.is_empty() {
        "_self".to_owned()
    } else {
        target.to_owned()
    }
}

// https://html.spec.whatwg.org/multipage/semantics.html#get-an-element's-target
pub(crate) fn document_base_target(document: &BaseDocument) -> Option<String> {
    let mut pending = vec![document.root_node().id];
    while let Some(id) = pending.pop() {
        let node = document.get_node(id)?;
        if is_html_element(document, id, "base")
            && let Some(target) = attr(document, id, "target")
        {
            return Some(target.to_owned());
        }
        pending.extend(node.children.iter().rev().copied());
    }
    None
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
pub(crate) fn form_target(
    document: &BaseDocument,
    form: blitz_dom::NodeId,
    submitter: Option<blitz_dom::NodeId>,
) -> String {
    let form_target = attr(document, form, "target");
    let submitter_target = submitter.and_then(|submitter| {
        let element = document.get_node(submitter)?.element_data()?;
        let is_submitter = match element.name.local.as_str() {
            "button" => element.is_submit_button(),
            "input" => element
                .attr(markup5ever::local_name!("type"))
                .is_some_and(|kind| {
                    kind.eq_ignore_ascii_case("submit") || kind.eq_ignore_ascii_case("image")
                }),
            _ => false,
        };
        is_submitter
            .then(|| attr(document, submitter, "formtarget"))
            .flatten()
    });
    resolve_target(
        submitter_target.or(form_target),
        document_base_target(document).as_deref(),
    )
}

// https://html.spec.whatwg.org/multipage/links.html#get-an-element's-noopener
pub(crate) fn blob_severs(world: &crate::js::World, url: &Url) -> bool {
    url.scheme() == "blob"
        && world
            .object_url_origin(url.as_str())
            .is_some_and(|origin| !net::origins_same_site(&origin, &world.top_level_origin()))
}

// https://html.spec.whatwg.org/multipage/links.html#get-an-element's-noopener
pub(crate) fn element_noopener(rel: &str, target: &str, blob_severs: bool) -> bool {
    let mut has_noopener = false;
    let mut has_noreferrer = false;
    let mut has_opener = false;
    for token in rel.split_ascii_whitespace() {
        if token.eq_ignore_ascii_case("noopener") {
            has_noopener = true;
        } else if token.eq_ignore_ascii_case("noreferrer") {
            has_noreferrer = true;
        } else if token.eq_ignore_ascii_case("opener") {
            has_opener = true;
        }
    }
    if has_noopener || has_noreferrer {
        return true;
    }
    if !has_opener && target.eq_ignore_ascii_case("_blank") {
        return true;
    }
    blob_severs
}

#[cfg(test)]
mod tests {
    use super::{document_base_target, element_noopener, resolve_target};
    use crate::protocol::TargetName;

    fn target(target: &str) -> TargetName {
        TargetName::parse(target)
    }

    // https://html.spec.whatwg.org/multipage/links.html#get-an-element's-noopener
    #[test]
    fn link_types_and_a_blank_target_decide_noopener() {
        assert!(element_noopener("noopener", "_self", false));
        assert!(element_noopener("noreferrer", "_self", false));
        assert!(element_noopener("NoOpener NoReferrer", "", false));
        assert!(!element_noopener("opener", "_self", false));
        assert!(element_noopener("", "_blank", false));
        assert!(element_noopener("", "_BLANK", false));
        assert!(!element_noopener("opener", "_blank", false));
        assert!(element_noopener("opener noopener", "_blank", false));
        assert!(element_noopener("opener noreferrer", "_blank", false));
        assert!(!element_noopener("", "_self", false));
        assert!(!element_noopener("", "named", false));
        assert!(element_noopener("", "named", true));
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#get-an-element's-target
    #[test]
    fn an_element_target_wins_over_the_base_target() {
        assert_eq!(resolve_target(Some("named"), Some("_blank")), "named");
        assert_eq!(resolve_target(None, Some("_blank")), "_blank");
        assert_eq!(resolve_target(Some(""), Some("_blank")), "_self");
        assert_eq!(resolve_target(None, Some("")), "_self");
        assert_eq!(resolve_target(None, None), "_self");
        assert_eq!(target(&resolve_target(None, None)), TargetName::Current);
        assert_eq!(
            target(&resolve_target(None, Some("_blank"))),
            TargetName::Blank
        );
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#get-an-element's-target — a target with a tab, newline and "<" can smuggle dangling markup, so it is reset
    #[test]
    fn a_target_that_can_smuggle_dangling_markup_is_reset() {
        for value in ["\n<x", "\r<x", "\t<x"] {
            assert_eq!(resolve_target(Some(value), None), "_blank");
            assert_eq!(resolve_target(None, Some(value)), "_blank");
        }
        assert_eq!(resolve_target(Some("<x"), None), "<x");
        assert_eq!(resolve_target(Some("\u{000C}<x"), None), "\u{000C}<x");
        assert_eq!(resolve_target(Some("\n x"), None), "\n x");
        assert_eq!(resolve_target(Some("\n<x"), Some("named")), "_blank");
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#get-an-element's-target
    #[test]
    fn the_first_base_element_with_a_target_supplies_the_default() {
        let parsed = crate::parse_html(
            "<!doctype html><base href=/x><base target=_blank><base target=_top>",
            blitz_dom::DocumentConfig::default(),
        );
        assert_eq!(
            document_base_target(&parsed.document.base).as_deref(),
            Some("_blank")
        );

        let parsed = crate::parse_html(
            "<!doctype html><base target=\"\"><base target=_blank>",
            blitz_dom::DocumentConfig::default(),
        );
        assert_eq!(
            document_base_target(&parsed.document.base).as_deref(),
            Some(""),
            "an empty target attribute still supplies the default"
        );

        let parsed = crate::parse_html(
            "<!doctype html><base href=/x>",
            blitz_dom::DocumentConfig::default(),
        );
        assert_eq!(document_base_target(&parsed.document.base), None);
    }
}
