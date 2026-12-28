use dom::NodeId;
use servo_style::computed_values::content_visibility::T as ContentVisibility;
use style::StyledNodeExt;
use style::containment::{remembers_size, used_contain_intrinsic_sizes, used_content_visibility};
use style::damage::ALL_DAMAGE;

use crate::documents::WebDocMut;
use crate::layout::containment::{AutoBox, ScrollTargetState};
use crate::web_dom::range::{BoundaryPoint, position};
use crate::{BoundingRect, DocMut, DocRef, LayoutNodeExt};

// https://drafts.csswg.org/css-contain-2/#close-to-the-viewport — UA-defined: Chromium keeps contents within one and a half viewports of each edge ready
const PROXIMITY_MARGIN: f64 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentVisibilityChange {
    pub node_id: NodeId,
    pub skips_contents: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelevanceUpdate {
    Any,
    OnlyGained,
}

#[derive(Clone, Copy)]
struct Edges {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Edges {
    fn of(rect: &BoundingRect) -> Self {
        Self {
            left: rect.x,
            top: rect.y,
            right: rect.x + rect.width,
            bottom: rect.y + rect.height,
        }
    }

    fn with_margin(self) -> Self {
        let x = (self.right - self.left) * PROXIMITY_MARGIN;
        let y = (self.bottom - self.top) * PROXIMITY_MARGIN;
        Self {
            left: self.left - x,
            top: self.top - y,
            right: self.right + x,
            bottom: self.bottom + y,
        }
    }

    fn intersection(self, other: Self) -> Option<Self> {
        let area = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (area.left <= area.right && area.top <= area.bottom).then_some(area)
    }
}

impl DocRef<'_> {
    // https://drafts.csswg.org/css-contain-2/#skips-its-contents
    #[must_use]
    pub fn skips_contents(self, node_id: NodeId) -> bool {
        self.get_node(node_id)
            .is_some_and(|node| node.skips_contents(self.styles(), self.layout()))
    }

    // https://drafts.csswg.org/css-contain-2/#skipped-contents
    #[must_use]
    pub fn skipping_ancestor(self, node_id: NodeId) -> Option<NodeId> {
        self.get_node(node_id)?
            .flat_ancestors(self.tree())
            .find(|ancestor| ancestor.skips_contents(self.styles(), self.layout()))
            .map(|ancestor| ancestor.id)
    }

    fn used_content_visibility(self, node_id: NodeId) -> ContentVisibility {
        self.get_node(node_id)
            .zip(self.primary_styles(node_id))
            .map_or(ContentVisibility::Visible, |(node, style)| {
                used_content_visibility(&style, node.box_kind())
            })
    }

    // https://drafts.csswg.org/css-contain-2/#valdef-content-visibility-hidden
    #[must_use]
    pub fn is_in_hidden_contents(self, node_id: NodeId) -> bool {
        self.get_node(node_id).is_some_and(|node| {
            node.flat_ancestors(self.tree()).any(|ancestor| {
                self.used_content_visibility(ancestor.id) == ContentVisibility::Hidden
            })
        })
    }

    // https://drafts.csswg.org/css-contain-2/#valdef-content-visibility-auto
    #[must_use]
    pub fn is_in_skipped_auto_contents(self, node_id: NodeId) -> bool {
        self.get_node(node_id).is_some_and(|node| {
            node.flat_ancestors(self.tree()).any(|ancestor| {
                self.used_content_visibility(ancestor.id) == ContentVisibility::Auto
                    && self.skips_contents(ancestor.id)
            })
        })
    }

    fn has_auto_content_visibility(self, node_id: NodeId) -> bool {
        self.get_node(node_id).is_some_and(|node| {
            node.has_boxes(self.tree(), self.styles())
                && self.used_content_visibility(node_id) == ContentVisibility::Auto
        })
    }

    // https://drafts.csswg.org/css-overflow-4/#overflow-clip-edge
    fn overflow_clip_rect(self, node_id: NodeId) -> Option<Edges> {
        let border_box = Edges::of(&self.get_client_bounding_rect(node_id)?);
        let outsets = self
            .overflow_clip(node_id)
            .outsets(self.layout().final_layout(node_id))
            .map(|outset| f64::from(outset.max(0.0)));
        Some(Edges {
            left: border_box.left - outsets.left,
            top: border_box.top - outsets.top,
            right: border_box.right + outsets.right,
            bottom: border_box.bottom + outsets.bottom,
        })
    }

    // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport
    fn is_close_to_viewport(self, node_id: NodeId) -> bool {
        let Some(node) = self.get_node(node_id) else {
            return false;
        };
        let Some(rect) = self.overflow_clip_rect(node_id) else {
            return false;
        };
        let (width, height) = self.viewport().logical_size();
        let viewport = Edges {
            left: 0.0,
            top: 0.0,
            right: f64::from(width),
            bottom: f64::from(height),
        };
        node.flat_ancestors(self.tree())
            .filter(|ancestor| {
                ancestor.is_scroll_container(self.styles())
                    && !self.overflow_propagates_to_viewport(ancestor.id)
            })
            .filter_map(|scroller| self.get_client_bounding_rect(scroller.id))
            .map(|scrollport| Edges::of(&scrollport))
            .chain([viewport])
            .try_fold(rect, |area, scrollport| {
                area.intersection(scrollport.with_margin())
            })
            .is_some()
    }

    fn intersects_selection(
        self,
        node_id: NodeId,
        selection: Option<(BoundaryPoint, BoundaryPoint)>,
    ) -> bool {
        let Some((start, end)) = selection else {
            return false;
        };
        let Some(child_count) = self
            .get_node(node_id)
            .map(|node| node.children_iter(self.tree()).count())
        else {
            return false;
        };
        let contents_start = BoundaryPoint {
            node: node_id,
            offset: 0,
        };
        let contents_end = BoundaryPoint {
            node: node_id,
            offset: u32::try_from(child_count).unwrap_or(u32::MAX),
        };
        position(self, start, contents_end).is_lt() && position(self, end, contents_start).is_gt()
    }
}

impl WebDocMut<'_> {
    // https://drafts.csswg.org/css-contain-2/#relevant-to-the-user — as in Chromium and Firefox, focus and selection count at once, not at the next rendering update
    pub fn update_relevance_to_user_actions(&mut self) {
        let candidates = self.auto_candidates();
        if candidates.is_empty() {
            return;
        }
        let selection = self.doc.selected_range();
        let focus = self.doc.base.get_focussed_node_id();
        for node_id in candidates {
            let base = DocRef::new(self.nodes, &self.doc.base);
            let is_focused = focus
                .and_then(|focus| base.get_node(focus))
                .is_some_and(|focus| {
                    focus.id == node_id
                        || focus
                            .flat_ancestors(base.tree())
                            .any(|ancestor| ancestor.id == node_id)
                });
            let is_selected = base.intersects_selection(node_id, selection);
            self.base_mut().change_relevance(node_id, |auto_box| {
                auto_box.is_focused = is_focused;
                auto_box.is_selected = is_selected;
            });
        }
    }

    fn auto_candidates(&self) -> Vec<NodeId> {
        self.doc
            .base
            .layout()
            .content_visibility()
            .auto_boxes()
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport
    pub fn update_content_relevance(
        &mut self,
        update: RelevanceUpdate,
    ) -> Vec<ContentVisibilityChange> {
        self.update_relevance_to_user_actions();
        if update == RelevanceUpdate::Any {
            self.doc
                .base
                .layout_mut()
                .content_visibility_mut()
                .set_awaits_rendering_update(false);
        }
        let mut changes = Vec::new();
        for node_id in self.auto_candidates() {
            let base = DocRef::new(self.nodes, &self.doc.base);
            if !base.has_auto_content_visibility(node_id) {
                self.doc
                    .base
                    .layout_mut()
                    .content_visibility_mut()
                    .forget_relevance(node_id);
                continue;
            }
            if base.skipping_ancestor(node_id).is_some() {
                continue;
            }
            let is_close = base.is_close_to_viewport(node_id);
            self.base_mut().change_relevance(node_id, |auto_box| {
                if is_close || update == RelevanceUpdate::Any {
                    auto_box.is_close_to_viewport = is_close;
                }
                if update == RelevanceUpdate::Any {
                    auto_box.scroll_target = match auto_box.scroll_target {
                        ScrollTargetState::Requested => ScrollTargetState::Painted,
                        ScrollTargetState::Painted | ScrollTargetState::Inactive => {
                            ScrollTargetState::Inactive
                        }
                    };
                }
            });
            let auto_box = self
                .doc
                .base
                .layout_mut()
                .content_visibility_mut()
                .auto_box_mut(node_id);
            let is_relevant = auto_box.is_relevant();
            let was_reported = auto_box.reported.replace(is_relevant);
            let is_held_for_scroll = auto_box.scroll_target == ScrollTargetState::Painted;
            if is_held_for_scroll {
                self.doc
                    .base
                    .layout_mut()
                    .content_visibility_mut()
                    .set_awaits_rendering_update(true);
            }
            if was_reported != Some(is_relevant) {
                changes.push(ContentVisibilityChange {
                    node_id,
                    skips_contents: !is_relevant,
                });
            }
        }
        changes
    }
}

impl DocMut<'_> {
    fn change_relevance(&mut self, node_id: NodeId, change: impl FnOnce(&mut AutoBox)) {
        let auto_box = self.layout.content_visibility_mut().auto_box_mut(node_id);
        let was_relevant = auto_box.is_relevant();
        change(auto_box);
        if auto_box.is_relevant() != was_relevant {
            self.layout
                .content_visibility_mut()
                .set_awaits_rendering_update(true);
            self.insert_damage(node_id, ALL_DAMAGE);
            self.has_changes = true;
        }
    }

    // https://drafts.csswg.org/cssom-view/#scroll-a-target-into-view — as in Chromium, the skipped contents that hold the target are laid out before the scroll position is computed
    pub(crate) fn lay_out_skipped_scroll_target(&mut self, node_id: NodeId) {
        let base = self.as_ref();
        let skipping: Vec<NodeId> = base
            .get_node(node_id)
            .into_iter()
            .flat_map(|node| node.flat_ancestors(base.tree()))
            .filter(|ancestor| {
                base.used_content_visibility(ancestor.id) == ContentVisibility::Auto
                    && base.skips_contents(ancestor.id)
            })
            .map(|ancestor| ancestor.id)
            .collect();
        if skipping.is_empty() {
            return;
        }
        for ancestor in skipping {
            self.change_relevance(ancestor, |auto_box| {
                auto_box.scroll_target = ScrollTargetState::Requested;
            });
        }
        self.resolve_at_frame_time();
    }

    // https://drafts.csswg.org/css-sizing-4/#last-remembered
    pub fn update_last_remembered_sizes(&mut self) {
        let candidates: Vec<NodeId> = self
            .layout
            .content_visibility()
            .remembering_boxes()
            .collect();
        for node_id in candidates {
            let is_connected = self
                .get_node(node_id)
                .is_some_and(|node| node.flags.is_in_document());
            let remembers = self.remembered_axes(node_id);
            if !is_connected || !(remembers.width || remembers.height) {
                self.layout
                    .content_visibility_mut()
                    .forget_remembered_size(node_id);
                continue;
            }
            let base = self.as_ref();
            let node = &base.nodes[node_id];
            let has_live_size = node.has_boxes(base.tree(), base.styles())
                && !base.skips_contents(node_id)
                && base.skipping_ancestor(node_id).is_none();
            if !has_live_size {
                continue;
            }
            let layout = base.layout().final_layout(node_id);
            let mut size = taffy::Size {
                width: layout.content_box_width(),
                height: layout.content_box_height(),
            };
            if node.writing_mode(base.styles()).is_vertical() {
                size = size.transpose();
            }
            let remembered =
                size.zip_map(remembers, |length, remembers| remembers.then_some(length));
            self.layout
                .content_visibility_mut()
                .remember_size(node_id, remembered);
        }
    }

    // https://drafts.csswg.org/css-sizing-4/#last-remembered — an axis without `auto` loses its remembered size
    pub(crate) fn forget_unwanted_remembered_sizes(&mut self) {
        let remembered: Vec<NodeId> = self
            .layout
            .content_visibility()
            .remembered_boxes()
            .collect();
        for node_id in remembered {
            if self.styles.primary_styles(node_id).is_none() {
                continue;
            }
            let axes = self.remembered_axes(node_id);
            self.layout
                .content_visibility_mut()
                .retain_remembered_axes(node_id, axes);
        }
    }

    fn remembered_axes(&self, node_id: NodeId) -> taffy::Size<bool> {
        let Some(style) = self.styles.primary_styles(node_id) else {
            return taffy::Size {
                width: false,
                height: false,
            };
        };
        let [width, height] = used_contain_intrinsic_sizes(&style, self.nodes[node_id].box_kind())
            .map(|size| remembers_size(&size));
        let axes = taffy::Size { width, height };
        if style.writing_mode.is_vertical() {
            axes.transpose()
        } else {
            axes
        }
    }
}
