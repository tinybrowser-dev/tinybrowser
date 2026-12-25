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
        pending.extend(node.children_iter(document.tree()).rev());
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
