// https://drafts.csswg.org/css-viewport/#zoom-dom-cssom

use blitz_dom::{Node, NodeTree};

// https://drafts.csswg.org/cssom-view/#dom-element-currentcsszoom
pub(super) fn effective_zoom(tree: &NodeTree, node: &Node) -> f64 {
    if !node.has_boxes(tree) {
        return 1.0;
    }
    rendered_zoom(node)
}

// https://drafts.csswg.org/css-viewport/#effective-zoom — `node` has boxes.
pub(super) fn rendered_zoom(node: &Node) -> f64 {
    node.primary_styles()
        .map_or(1.0, |style| f64::from(style.effective_zoom.value()))
}

// https://drafts.csswg.org/css-viewport/#unscaled
pub(super) fn unscaled(tree: &NodeTree, node: &Node, value: f64) -> f64 {
    value / effective_zoom(tree, node)
}

// https://drafts.csswg.org/css-viewport/#unscaled
pub(super) fn scaled(tree: &NodeTree, node: &Node, value: f64) -> f64 {
    value * effective_zoom(tree, node)
}
