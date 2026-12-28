use layout::LayoutNodeExt;
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#persisted-user-state-restoration

use crate::protocol::{
    ElementScroll, MAX_SCROLL_REGIONS, ScrollOffset, ScrollPositionData, TreeStep,
};

const TOLERANCE: f64 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestoreAttempt {
    WhenReachable,
    Final,
}

pub(crate) fn viewport_offset(parsed: crate::documents::ParsedRef<'_>) -> ScrollOffset {
    let scroll = parsed.document.base.viewport_scroll();
    ScrollOffset {
        x: scroll.x,
        y: scroll.y,
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#restorable-scrollable-regions
pub(crate) fn capture(parsed: crate::documents::ParsedRef<'_>) -> ScrollPositionData {
    let base = parsed.base();
    let root = base.try_root_element().map(|root| root.id);
    let mut elements = Vec::new();
    let mut pending = vec![(base.root_node().id, Vec::new())];
    while let Some((id, path)) = pending.pop() {
        let Some(node) = base.get_node(id) else {
            continue;
        };
        if let Some(element) = node.element_data()
            && Some(id) != root
            && &*element.name.local != "iframe"
            && elements.len() < MAX_SCROLL_REGIONS
        {
            let offset = base.layout().scroll_offset(id);
            if offset.x != 0.0 || offset.y != 0.0 {
                elements.push(ElementScroll {
                    path: path.clone(),
                    local_name: element.name.local.to_string(),
                    offset: ScrollOffset {
                        x: offset.x,
                        y: offset.y,
                    },
                });
            }
        }
        let first = pending.len();
        for (index, child) in node.children_iter(base.tree()).enumerate() {
            let mut child_path = path.clone();
            child_path.push(TreeStep::Child(index));
            pending.push((child, child_path));
        }
        if let Some(root) = node.author_shadow_root(base.tree()) {
            let mut root_path = path;
            root_path.push(TreeStep::ShadowRoot);
            pending.push((root, root_path));
        }
        pending[first..].reverse();
    }
    ScrollPositionData {
        viewport: viewport_offset(parsed),
        elements,
    }
}

fn find(
    parsed: crate::documents::ParsedRef<'_>,
    element: &ElementScroll,
) -> Option<layout::NodeId> {
    let base = parsed.base();
    let id = element
        .path
        .iter()
        .try_fold(base.root_node().id, |id, step| match step {
            TreeStep::Child(index) => base.get_node(id)?.child_at(base.tree(), *index),
            TreeStep::ShadowRoot => base.get_node(id)?.author_shadow_root(base.tree()),
        })?;
    let name = &base.get_node(id)?.element_data()?.name.local;
    (**name == *element.local_name).then_some(id)
}

fn viewport_reaches(parsed: crate::documents::ParsedRef<'_>, target: ScrollOffset) -> bool {
    let base = parsed.base();
    let Some(root) = base.try_root_element() else {
        return false;
    };
    let size = base.layout().final_layout(root.id).size;
    let (width, height) = base.viewport().logical_size();
    let max_x = f64::from(
        size.width
            .max(root.scroll_width(base.styles(), base.layout())),
    ) - f64::from(width);
    let max_y = f64::from(
        size.height
            .max(root.scroll_height(base.styles(), base.layout())),
    ) - f64::from(height);
    target.x <= max_x.max(0.0) + TOLERANCE && target.y <= max_y.max(0.0) + TOLERANCE
}

fn element_reaches(parsed: crate::documents::ParsedRef<'_>, element: &ElementScroll) -> bool {
    let base = parsed.base();
    let Some(node) = find(parsed, element).and_then(|id| base.get_node(id)) else {
        return false;
    };
    let size = base.layout().final_layout(node.id).size;
    element.offset.x
        <= f64::from(node.scroll_width(base.styles(), base.layout()) - size.width).max(0.0)
            + TOLERANCE
        && element.offset.y
            <= f64::from(node.scroll_height(base.styles(), base.layout()) - size.height).max(0.0)
                + TOLERANCE
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data
pub(crate) fn restore(
    parsed: &mut crate::documents::ParsedMut<'_>,
    data: &ScrollPositionData,
    attempt: RestoreAttempt,
) -> bool {
    let reachable = viewport_reaches(parsed.as_ref(), data.viewport)
        && data
            .elements
            .iter()
            .all(|element| element_reaches(parsed.as_ref(), element));
    if !reachable && attempt == RestoreAttempt::WhenReachable {
        return false;
    }
    let regions: Vec<_> = data
        .elements
        .iter()
        .filter_map(|element| find(parsed.as_ref(), element).map(|id| (id, element.offset)))
        .collect();
    let root = parsed.base().try_root_element().map(|root| root.id);
    for (id, offset) in root
        .map(|root| (root, data.viewport))
        .into_iter()
        .chain(regions)
    {
        parsed
            .base_mut()
            .scroll_to(id, offset.x, offset.y, layout::ScrollBehavior::Instant);
    }
    true
}
