use layout::LayoutNodeExt;
// https://drafts.csswg.org/css-viewport/#zoom-dom-cssom

use layout::{Node, NodeTree, StyleTable};

// https://drafts.csswg.org/cssom-view/#dom-element-currentcsszoom
pub(super) fn effective_zoom(tree: &NodeTree, styles: &StyleTable, node: &Node) -> f64 {
    if !node.has_boxes(tree, styles) {
        return 1.0;
    }
    rendered_zoom(styles, node)
}

// https://drafts.csswg.org/css-viewport/#effective-zoom — `node` has boxes.
pub(super) fn rendered_zoom(styles: &StyleTable, node: &Node) -> f64 {
    styles
        .primary_styles(node.id)
        .map_or(1.0, |style| f64::from(style.effective_zoom.value()))
}

// https://drafts.csswg.org/css-viewport/#unscaled
pub(super) fn unscaled(tree: &NodeTree, styles: &StyleTable, node: &Node, value: f64) -> f64 {
    value / effective_zoom(tree, styles, node)
}

// https://drafts.csswg.org/css-viewport/#unscaled
pub(super) fn scaled(tree: &NodeTree, styles: &StyleTable, node: &Node, value: f64) -> f64 {
    value * effective_zoom(tree, styles, node)
}
