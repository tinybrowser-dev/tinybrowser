use std::collections::{BTreeMap, BTreeSet, HashMap};

use dom::NodeId as DomNodeId;
use taffy::{
    BlockContext, LayoutInput, LayoutOutput, LayoutPartialTree, NodeId, RequestedAxis, RunMode,
    Size, compute_leaf_layout,
};

use servo_style::computed_values::content_visibility::T as ContentVisibility;
use style::StyledNodeExt;
use style::containment::{remembers_size, used_contain_intrinsic_sizes, used_content_visibility};

use super::{LayoutPassState, resolve_calc_value};
use crate::layout::replaced::IntrinsicSizes;
use crate::{LayoutNodeExt, dom_node_id};

// https://drafts.csswg.org/css-contain-2/#relevant-to-the-user
// https://drafts.csswg.org/css-sizing-4/#last-remembered
#[derive(Default)]
pub struct ContentVisibilityTable {
    auto_boxes: BTreeMap<DomNodeId, AutoBox>,
    remembering_boxes: BTreeSet<DomNodeId>,
    remembered: HashMap<DomNodeId, Size<Option<f32>>>,
    awaits_rendering_update: bool,
}

// https://drafts.csswg.org/css-contain-2/#relevant-to-the-user
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AutoBox {
    pub(crate) proximity: Proximity,
    pub(crate) is_focused: bool,
    pub(crate) is_selected: bool,
    pub(crate) scroll_target: ScrollTargetState,
    pub(crate) reported: Option<bool>,
}

// https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport
// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — only the first determination takes effect in the update that makes it; a later one waits for the next update, as in Chromium and Firefox
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proximity {
    #[default]
    NotDetermined,
    Determined {
        is_close: bool,
        next: Option<bool>,
    },
}

impl Proximity {
    pub(crate) fn determine(&mut self, is_close: bool) {
        *self = match *self {
            Self::NotDetermined => Self::Determined {
                is_close,
                next: None,
            },
            Self::Determined {
                is_close: current, ..
            } => Self::Determined {
                is_close: current,
                next: (is_close != current).then_some(is_close),
            },
        };
    }

    fn start_rendering_update(&mut self) {
        if let Self::Determined {
            next: Some(is_close),
            ..
        } = *self
        {
            *self = Self::Determined {
                is_close,
                next: None,
            };
        }
    }

    const fn is_close(self) -> bool {
        matches!(self, Self::Determined { is_close: true, .. })
    }

    const fn next(self) -> Option<bool> {
        match self {
            Self::NotDetermined => None,
            Self::Determined { next, .. } => next,
        }
    }
}

// https://drafts.csswg.org/cssom-view/#scroll-a-target-into-view — as in Chromium, a skipped scroll target stays relevant until the rendering update after the scroll has been painted
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollTargetState {
    #[default]
    Inactive,
    Requested,
    Painted,
}

impl AutoBox {
    pub(crate) fn is_relevant(self) -> bool {
        self.proximity.is_close()
            || self.is_focused
            || self.is_selected
            || self.scroll_target != ScrollTargetState::Inactive
    }

    pub(crate) fn start_rendering_update(&mut self) {
        self.proximity.start_rendering_update();
        self.scroll_target = match self.scroll_target {
            ScrollTargetState::Requested => ScrollTargetState::Painted,
            ScrollTargetState::Painted | ScrollTargetState::Inactive => ScrollTargetState::Inactive,
        };
    }

    fn awaits_rendering_update(self) -> bool {
        self.proximity.next().is_some() || self.scroll_target != ScrollTargetState::Inactive
    }
}

impl ContentVisibilityTable {
    #[must_use]
    pub fn is_relevant(&self, node_id: DomNodeId) -> bool {
        self.auto_boxes
            .get(&node_id)
            .is_some_and(|auto_box| auto_box.is_relevant())
    }

    pub(crate) fn auto_box_mut(&mut self, node_id: DomNodeId) -> &mut AutoBox {
        self.auto_boxes.entry(node_id).or_insert_with(|| {
            self.awaits_rendering_update = true;
            AutoBox::default()
        })
    }

    // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport — the first determination needs a rendering update of its own
    #[must_use]
    pub const fn awaits_rendering_update(&self) -> bool {
        self.awaits_rendering_update
    }

    pub(crate) const fn request_rendering_update(&mut self) {
        self.awaits_rendering_update = true;
    }

    pub(crate) fn finish_determination(&mut self) {
        self.awaits_rendering_update = self
            .auto_boxes
            .values()
            .any(|auto_box| auto_box.awaits_rendering_update());
    }

    // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport
    #[must_use]
    pub fn shows_more_contents_next_update(&self) -> bool {
        self.auto_boxes
            .values()
            .any(|auto_box| auto_box.proximity.next() == Some(true))
    }

    pub(crate) fn auto_boxes(&self) -> impl Iterator<Item = DomNodeId> + '_ {
        self.auto_boxes.keys().copied()
    }

    pub(crate) fn remembering_boxes(&self) -> impl Iterator<Item = DomNodeId> + '_ {
        self.remembering_boxes.iter().copied()
    }

    pub(crate) fn remembered_boxes(&self) -> impl Iterator<Item = DomNodeId> + '_ {
        self.remembered.keys().copied()
    }

    pub(crate) fn remember_size(&mut self, node_id: DomNodeId, size: Size<Option<f32>>) {
        self.remembered.insert(node_id, size);
    }

    pub(crate) fn forget_remembered_size(&mut self, node_id: DomNodeId) {
        self.remembering_boxes.remove(&node_id);
        self.remembered.remove(&node_id);
    }

    pub(crate) fn retain_remembered_axes(&mut self, node_id: DomNodeId, axes: Size<bool>) {
        if let Some(size) = self.remembered.get_mut(&node_id) {
            *size = size.zip_map(axes, |length, is_kept| length.filter(|_| is_kept));
        }
    }

    // https://drafts.csswg.org/css-sizing-4/#last-remembered — kept as inline and block sizes
    pub(crate) fn remembered_size(&self, node_id: DomNodeId) -> Size<Option<f32>> {
        self.remembered.get(&node_id).copied().unwrap_or(Size::NONE)
    }

    pub(crate) fn remove(&mut self, node_id: DomNodeId) {
        self.forget_relevance(node_id);
        self.forget_remembered_size(node_id);
    }

    pub(crate) fn forget_relevance(&mut self, node_id: DomNodeId) {
        self.auto_boxes.remove(&node_id);
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Copy)]
struct SizeContainment {
    axes: Size<bool>,
    // https://drafts.csswg.org/css-sizing-4/#explicit-intrinsic-inner-size
    explicit: Size<Option<f32>>,
}

impl LayoutPassState<'_> {
    fn size_containment(&self, node_id: DomNodeId) -> SizeContainment {
        let style = self.nodes[node_id].layout_style_in(&self.styles, &self.layout, self.layout_wm);
        SizeContainment {
            axes: style.contained_axes(),
            explicit: style
                .explicit_intrinsic_size(self.layout.content_visibility().remembered_size(node_id)),
        }
    }

    // https://drafts.csswg.org/css-contain-2/#containment-size — a replaced element has the natural size it would have without content
    pub(super) fn contain_intrinsic_sizes(
        &self,
        node_id: DomNodeId,
        natural: IntrinsicSizes,
        hinted_ratio: Option<f32>,
    ) -> IntrinsicSizes {
        let containment = self.size_containment(node_id);
        let contained = |is_contained: bool, natural: Option<f32>, explicit: Option<f32>| {
            if is_contained {
                Some(explicit.unwrap_or(0.0))
            } else {
                natural
            }
        };
        IntrinsicSizes {
            width: contained(
                containment.axes.width,
                natural.width,
                containment.explicit.width,
            ),
            height: contained(
                containment.axes.height,
                natural.height,
                containment.explicit.height,
            ),
            ratio: if containment.axes.width || containment.axes.height {
                hinted_ratio
            } else {
                natural.ratio
            },
        }
    }

    // https://drafts.csswg.org/css-contain-2/#containment-size — sizing uses the empty box, and the contents are then laid out into that fixed size
    pub(super) fn compute_size_contained_layout(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        let dom_id = dom_node_id(node_id);
        if inputs.run_mode == RunMode::PerformLayout {
            self.track_content_visibility(dom_id);
        }
        let sizes_itself = self.nodes[dom_id].element_data().is_some_and(|element| {
            element.is_replaced() || element.is_input_of_type(&["checkbox", "radio", "hidden"])
        });
        let containment = self.size_containment(dom_id);
        let is_open = Size {
            width: containment.axes.width && inputs.known_dimensions.width.is_none(),
            height: containment.axes.height && inputs.known_dimensions.height.is_none(),
        };
        if sizes_itself || !(is_open.width || is_open.height) {
            return self.dispatch_child_layout(node_id, inputs, block_ctx);
        }

        let empty = self.compute_empty_box(node_id, inputs, containment);
        let is_sized = |axis: RequestedAxis| match axis {
            RequestedAxis::Horizontal => is_open.width,
            RequestedAxis::Vertical => is_open.height,
            RequestedAxis::Both => is_open.width && is_open.height,
        };
        if inputs.run_mode == RunMode::ComputeSize && is_sized(inputs.axis) {
            return empty;
        }
        let mut inputs = inputs;
        if is_open.width {
            inputs.known_dimensions.width = Some(empty.size.width);
        }
        if is_open.height {
            inputs.known_dimensions.height = Some(empty.size.height);
        }
        self.dispatch_child_layout(node_id, inputs, block_ctx)
    }

    fn compute_empty_box(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        containment: SizeContainment,
    ) -> LayoutOutput {
        let inputs = LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Both,
            ..inputs
        };
        let mut output = {
            let style = self.get_core_container_style(node_id);
            compute_leaf_layout(inputs, &style, resolve_calc_value, |_, _| {
                containment.explicit.unwrap_or(Size::ZERO)
            })
        };
        // https://drafts.csswg.org/css-contain-2/#containment-size — the tracks, columns or drop-down arrow of an empty container still have a size
        if self.has_size_without_children(node_id) {
            let dom_id = dom_node_id(node_id);
            let outer = self.childless.replace(dom_id);
            let childless = self.dispatch_child_layout(node_id, inputs, None);
            self.childless = outer;
            if containment.explicit.width.is_none() {
                output.size.width = childless.size.width;
            }
            if containment.explicit.height.is_none() {
                output.size.height = childless.size.height;
            }
        }
        output
    }

    fn track_content_visibility(&mut self, node_id: DomNodeId) {
        let node = &self.nodes[node_id];
        let Some(style) = self.styles.primary_styles(node_id) else {
            return;
        };
        let is_auto = used_content_visibility(&style, node.box_kind()) == ContentVisibility::Auto;
        let remembers = used_contain_intrinsic_sizes(&style, node.box_kind())
            .iter()
            .any(remembers_size);
        drop(style);
        if is_auto {
            self.layout.content_visibility_mut().auto_box_mut(node_id);
        }
        if remembers {
            self.layout
                .content_visibility_mut()
                .remembering_boxes
                .insert(node_id);
        }
    }

    fn has_size_without_children(&self, node_id: NodeId) -> bool {
        let node = &self.nodes[dom_node_id(node_id)];
        let is_drop_down = node
            .element_data()
            .is_some_and(dom::ElementData::is_drop_down_box);
        is_drop_down
            || !node.flags.is_inline_root()
                && (matches!(
                    node.taffy_display(&self.styles),
                    taffy::Display::Grid | taffy::Display::GridLanes
                ) || self.is_multicol_container(node_id))
    }
}
