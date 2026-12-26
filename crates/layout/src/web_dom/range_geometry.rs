use crate::LayoutNodeExt;
// https://drafts.csswg.org/cssom-view/#dom-range-getclientrects

use std::collections::HashSet;
use std::ops::Range;

use crate::{BaseDocument, BoundingRect};

use crate::web_dom::caret::character_data;
use crate::web_dom::range::{BoundaryPoint, nodes_in_range};
use crate::web_dom::tree::BlitzId;

// https://drafts.csswg.org/cssom-view/#dom-range-getclientrects — Chromium and Firefox also take an element whose selected parent has no box, as under `display: contents`
#[must_use]
pub fn range_client_rects(
    base: &BaseDocument,
    start: BoundaryPoint,
    end: BoundaryPoint,
) -> Vec<BoundingRect> {
    let (start_node, end_node) = (start.node.node, end.node.node);
    let partially_selected: HashSet<BlitzId> = [start_node, end_node]
        .into_iter()
        .flat_map(|container| inclusive_ancestors(base, container))
        .collect();
    let mut enclosed = HashSet::new();
    let mut rects = Vec::new();
    for id in nodes_in_range(base, start, end) {
        let Some(node) = base.get_node(id) else {
            continue;
        };
        if node.is_element() {
            // https://dom.spec.whatwg.org/#contained
            if partially_selected.contains(&id) {
                continue;
            }
            let parent_encloses = node.parent.is_some_and(|parent| enclosed.contains(&parent));
            let has_boxes = node.has_boxes(base.tree(), base.styles());
            if has_boxes || parent_encloses {
                enclosed.insert(id);
            }
            if has_boxes && !parent_encloses {
                rects.extend(base.node_client_rects(id));
            }
        } else if let Some(text) = character_data(node)
            && node.has_boxes(base.tree(), base.styles())
        {
            let from = if id == start_node { start.offset } else { 0 };
            let to = if id == end_node { end.offset } else { u32::MAX };
            rects.extend(base.text_client_rects(id, selected_bytes(text, from, to)));
        }
    }
    rects
}

fn inclusive_ancestors(base: &BaseDocument, id: BlitzId) -> impl Iterator<Item = BlitzId> {
    std::iter::successors(Some(id), |&id| base.get_node(id)?.parent)
}

// https://drafts.csswg.org/cssom-view/#dom-range-getclientrects — an offset inside a surrogate pair takes the whole character
fn selected_bytes(text: &str, from: u32, to: u32) -> Range<usize> {
    let [from, to] = [from, to].map(|offset| usize::try_from(offset).unwrap_or(usize::MAX));
    let mut units = 0;
    let mut start = text.len();
    let mut end = text.len();
    for (index, character) in text.char_indices() {
        let next = units + character.len_utf16();
        if start == text.len() && from < next {
            start = index;
            if from == to {
                return start..start;
            }
        }
        if to <= units {
            end = index;
            break;
        }
        units = next;
    }
    start..end.max(start)
}
