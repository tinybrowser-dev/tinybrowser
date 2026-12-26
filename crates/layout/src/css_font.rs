use dom::NodeId;
use servo_style::computed_value_flags::ComputedValueFlags;
use servo_style::properties::ComputedValues;
use servo_style::servo_arc::Arc;
use style::css::font::{default_style, font_declarations, is_system_font};

// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font
#[must_use]
pub fn computed_font(
    base: &crate::BaseDocument,
    source: Option<NodeId>,
    value: &str,
) -> Option<Arc<ComputedValues>> {
    if is_system_font(value) {
        return Some(default_style());
    }
    // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font — relative units use the 10px default when the canvas is disconnected
    let parent = source
        .filter(|&node| crate::web_dom::tree::is_connected(base, node))
        .and_then(|node| {
            base.primary_styles(node)
                .map(|styles| styles.clone())
                .or_else(|| base.resolve_undisplayed_style(node))
        });
    // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font — `math` is `medium` when the canvas is disconnected
    let math_size = if parent.is_some() { "1em" } else { "medium" };
    let declarations = font_declarations(value, math_size)?;
    let parent = parent.unwrap_or_else(default_style);
    let style = base.compute_declarations(&parent, declarations);
    // https://drafts.csswg.org/css-values-5/#tree-counting — an OffscreenCanvas has no element to count from
    let needs_element = style
        .flags
        .intersects(ComputedValueFlags::tree_counting_function_flags());
    (source.is_some() || !needs_element).then_some(style)
}
