// https://infra.spec.whatwg.org/#algorithm-limits

use serde_json::json;

use crate::fixture::Page;

const PAGE: &[u8] = b"<!doctype html><body><script>\
    const descend = end => { while (end.lastElementChild) end = end.lastElementChild; return end };\
    const nest = depth => { const top = document.createElement('div'); let end = top; \
      for (let left = depth - 1; left > 0; left -= 400) { end.innerHTML = '<div>'.repeat(Math.min(left, 400)); end = descend(end) } \
      end.append('x'); return { top, end } };\
    const styled = (depth, css) => { let end = document.body; \
      for (let i = 0; i < depth; i++) { end = end.appendChild(document.createElement('div')); end.style.cssText = css } \
      const text = end.appendChild(document.createElement('span')); text.append('x'); return text.getClientRects().length };\
    const overgrow = step => { let { end } = nest(4950); \
      try { for (let i = 0; i < 99; i++) end = step(end); return 'nothing thrown' } catch (error) { return error.name } };\
    const hang = depth => { globalThis.tree = nest(depth); tree.top.style.display = 'none'; document.body.replaceChildren(tree.top); return 0 };\
    </script>";

#[test]
fn walks_over_the_deepest_tree_finish() {
    let mut page = Page::open("tinybrowser-deep-walks", PAGE);
    page.evaluate("hang(4990)");
    for (walk, expected) in [
        (
            "tree.top.cloneNode(true).isEqualNode(tree.top)",
            json!(true),
        ),
        (
            "tree.top.outerHTML.length",
            json!(4990 * 11 + 1 + " style=\"display: none;\"".len()),
        ),
        (
            "new XMLSerializer().serializeToString(tree.top).endsWith('x' + '</div>'.repeat(4990))",
            json!(true),
        ),
        (
            "document.implementation.createHTMLDocument().importNode(tree.top, true).textContent",
            json!("x"),
        ),
        (
            "document.evaluate('count(//div)', document, null, 1, null).numberValue",
            json!(4990),
        ),
        (
            "(() => { tree.end.tabIndex = 0; tree.end.focus(); return document.activeElement.tagName })()",
            json!("BODY"),
        ),
        ("hang(1500)", json!(0)),
        (
            "(() => { const range = new Range(); range.setStart(tree.top, 0); range.setEnd(tree.end, 1); return range.cloneContents().textContent })()",
            json!("x"),
        ),
        (
            "(() => { let clicks = 0; document.body.onclick = () => clicks++; tree.end.click(); return clicks })()",
            json!(1),
        ),
    ] {
        assert_eq!(page.evaluate(walk), expected, "{walk}");
    }
    let tree = page.call("Accessibility.getFullAXTree", &json!({}));
    assert!(tree["nodes"].is_array(), "{tree}");
}

// https://github.com/WebKit/WebKit/blob/main/Source/WebCore/page/SettingsBase.h — defaultMaximumRenderTreeDepth
#[test]
fn layout_stops_at_the_deepest_rendered_element() {
    let mut page = Page::open("tinybrowser-deep-layouts", PAGE);
    for css in [
        "",
        "display:flex",
        "display:grid",
        "display:inline-block",
        "display:table-cell",
        "display:contents",
    ] {
        for (depth, rendered) in [(500, true), (1000, false)] {
            let boxes = page.evaluate(&format!(
                "(() => {{ document.body.replaceChildren(); return styled({depth}, '{css}') }})()"
            ));
            assert_eq!(boxes == json!(1), rendered, "{depth} levels of {css:?}");
        }
    }
    let slotted = page.evaluate(
        "(() => { let host = document.body; for (let i = 0; i < 60; i++) { const next = host.appendChild(document.createElement('div')); \
         const { top, end } = nest(100); end.append(document.createElement('slot')); \
         next.attachShadow({ mode: 'open' }).append(top); host = next } \
         host.append('x'); return document.body.offsetHeight >= 0 })()",
    );
    assert_eq!(slotted, json!(true), "slots add up to a deeper flat tree");
}

#[test]
fn a_tree_cannot_grow_past_the_limit() {
    let mut page = Page::open("tinybrowser-deep-growth", PAGE);
    for (growth, expected) in [
        (
            "overgrow(end => end.appendChild(document.createElement('p')))",
            "HierarchyRequestError",
        ),
        (
            "overgrow(end => end.appendChild(document.createElement('p')).attachShadow({ mode: 'open' }))",
            "HierarchyRequestError",
        ),
        (
            "overgrow(end => { end.append(nest(30).top); return end })",
            "nothing thrown",
        ),
        (
            "overgrow(end => { end.append(nest(300).top); return end })",
            "HierarchyRequestError",
        ),
        (
            "overgrow(end => { end.innerHTML = '<p><b><i>'; return descend(end) })",
            "HierarchyRequestError",
        ),
        (
            "overgrow(end => { end.insertAdjacentHTML('beforeend', '<p><b><i>'); return descend(end) })",
            "HierarchyRequestError",
        ),
        (
            "overgrow(end => { const parent = end.parentNode; end.outerHTML = '<p><b><i>'; return descend(parent) })",
            "HierarchyRequestError",
        ),
        (
            "new DOMParser().parseFromString('<a>'.repeat(9000) + '</a>'.repeat(9000), 'text/xml').documentElement.nodeName",
            "parsererror",
        ),
        (
            "new DOMParser().parseFromString('<a>'.repeat(4000) + '</a>'.repeat(4000), 'text/xml').documentElement.nodeName",
            "a",
        ),
    ] {
        assert_eq!(page.evaluate(growth), json!(expected), "{growth}");
    }
}

// https://gitlab.gnome.org/GNOME/libxml2/-/blob/master/xpath.c — XPATH_MAX_RECURSION_DEPTH
#[test]
fn a_deep_xpath_expression_is_a_syntax_error() {
    let mut page = Page::open("tinybrowser-deep-xpath", PAGE);
    for (expression, expected) in [
        ("'('.repeat(400) + '1' + ')'.repeat(400)", "1"),
        ("'1' + '+1'.repeat(4000)", "4001"),
        ("'('.repeat(4000) + '1' + ')'.repeat(4000)", "SyntaxError"),
        (
            "'concat(1,'.repeat(20000) + '1' + ')'.repeat(20000)",
            "SyntaxError",
        ),
        ("'[1'.repeat(20000)", "SyntaxError"),
        ("'-'.repeat(50000) + '1'", "SyntaxError"),
        ("'true()' + ' or true()'.repeat(50000)", "SyntaxError"),
        ("'*' + '|*'.repeat(50000)", "SyntaxError"),
    ] {
        let outcome = page.evaluate(&format!(
            "(() => {{ try {{ return document.evaluate({expression}, document, null, XPathResult.STRING_TYPE, null).stringValue }} \
             catch (error) {{ return error.name }} }})()"
        ));
        assert_eq!(outcome, json!(expected), "{expression}");
    }
}

// https://www.w3.org/TR/SVG2/pservers.html#Patterns
#[test]
fn nested_svg_patterns_paint_until_the_limit() {
    let mut page = Page::open("tinybrowser-deep-patterns", PAGE);
    for (patterns, painted) in [(20, true), (3000, false)] {
        page.evaluate(&format!(
            "(() => {{ const size = 'width=\"100\" height=\"100\"'; \
             const pattern = (id, fill) => `<pattern id=\"p${{id}}\" ${{size}} patternUnits=\"userSpaceOnUse\"><rect ${{size}} fill=\"${{fill}}\"/></pattern>`; \
             let defs = pattern(0, 'lime'); \
             for (let id = 1; id < {patterns}; id++) defs += pattern(id, `url(#p${{id - 1}})`); \
             document.body.style.margin = 0; \
             document.body.innerHTML = `<svg ${{size}} style=\"display:block\"><defs>${{defs}}</defs><rect ${{size}} fill=\"url(#p{})\"/></svg>` }})()",
            patterns - 1
        ));
        let green = page.screenshot().pixel(50, 50) == [0, 255, 0, 255];
        assert_eq!(green, painted, "{patterns} nested patterns");
    }
}
