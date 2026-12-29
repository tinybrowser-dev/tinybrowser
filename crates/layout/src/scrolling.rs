use crate::LayoutNodeExt;
use crate::{NodeTree, StyleTable};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use style::StyledNodeExt;

use crate::stylo_taffy::CopyStyleGetters;
use dom::NodeId;
use dom::time::Timestamp;
use markup5ever::local_name;
use servo_style::logical_geometry::{PhysicalSide, WritingMode};
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::values::computed::{CSSPixelLength, NonNegativeLengthPercentageOrAuto, Overflow};

use crate::util::Point;
use crate::{BaseDocument, DocMut, DocRef, Node};

#[expect(
    clippy::similar_names,
    reason = "paired axis/edge CSS coordinate names"
)]
fn node_scroll_range(
    styles: &crate::StyleTable,
    layout: &crate::LayoutTable,
    node: &Node,
    include_hidden: bool,
) -> (Point<f64>, Point<f64>) {
    let scrollable = |overflow| match overflow {
        Overflow::Scroll | Overflow::Auto => true,
        Overflow::Hidden => include_hidden,
        _ => false,
    };
    let (can_x_scroll, can_y_scroll) =
        styles
            .primary_styles(node.id)
            .map_or((false, false), |styles| {
                (
                    scrollable(styles.clone_overflow_x()),
                    scrollable(styles.clone_overflow_y()),
                )
            });
    let (min, max) = node.scroll_range(layout);
    (
        Point {
            x: if can_x_scroll { min.x } else { 0.0 },
            y: if can_y_scroll { min.y } else { 0.0 },
        },
        Point {
            x: if can_x_scroll { max.x } else { 0.0 },
            y: if can_y_scroll { max.y } else { 0.0 },
        },
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollBehavior {
    #[default]
    Auto,
    Instant,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollLogicalPosition {
    Start,
    Center,
    End,
    Nearest,
}

// https://drafts.csswg.org/cssom-view/#dom-scrollintoviewoptions-container
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollIntoViewContainer {
    All,
    Nearest,
}

// https://drafts.csswg.org/cssom-view/#scrolling
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmoothScrollState {
    Ongoing,
    Finished,
    Interrupted,
}

// https://drafts.csswg.org/cssom-view/#scrolling
#[derive(Clone, Debug)]
pub struct SmoothScroll(Rc<Cell<SmoothScrollState>>);

impl SmoothScroll {
    fn start() -> Self {
        Self(Rc::new(Cell::new(SmoothScrollState::Ongoing)))
    }

    #[must_use]
    pub fn state(&self) -> SmoothScrollState {
        self.0.get()
    }

    fn end(&self, state: SmoothScrollState) {
        self.0.set(state);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScrollTarget {
    Node(NodeId),
    Viewport,
}

// https://drafts.csswg.org/cssom-view/#scrolling-events
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollEventTarget {
    Viewport,
    Element(NodeId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollEventKind {
    Scroll,
    ScrollEnd,
}

// https://drafts.csswg.org/cssom-view/#document-pending-scroll-events
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingScrollEvent {
    pub target: ScrollEventTarget,
    pub kind: ScrollEventKind,
}

fn scroll_event_target(target: ScrollTarget) -> ScrollEventTarget {
    match target {
        ScrollTarget::Viewport => ScrollEventTarget::Viewport,
        ScrollTarget::Node(node) => ScrollEventTarget::Element(node),
    }
}

// https://drafts.csswg.org/cssom-view/#scrolling-box
fn scrollable_overflow(overflow: Overflow) -> bool {
    !matches!(overflow, Overflow::Visible | Overflow::Clip)
}

pub(crate) fn establishes_scrolling_box(
    tree: &crate::NodeTree,
    styles: &crate::StyleTable,
    node: &crate::Node,
) -> bool {
    if !node.has_boxes(tree, styles) || node.is_non_atomic_inline(styles) {
        return false;
    }
    let Some(styles) = styles.primary_styles(node.id) else {
        return false;
    };
    scrollable_overflow(styles.clone_overflow_x()) || scrollable_overflow(styles.clone_overflow_y())
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrollintoview
fn fixed_to_viewport(
    styles: &crate::StyleTable,
    layout: &crate::LayoutTable,
    node: &crate::Node,
    root: Option<NodeId>,
) -> bool {
    let Some(root) = root else {
        return false;
    };
    styles
        .primary_styles(node.id)
        .is_some_and(|styles| styles.clone_position() == Position::Fixed)
        && layout
            .containing_block(node.id)
            .is_none_or(|containing_block| containing_block == root)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollTargetArea {
    BorderBox,
    Within(kurbo::Rect),
}

struct ScrollIntoViewGeometry {
    current: (f64, f64),
    viewport: (f64, f64),
    // https://drafts.csswg.org/css-scroll-snap-1/#optimal-viewing-region
    padding: kurbo::Insets,
    target: (f64, f64),
    target_size: (f64, f64),
    writing_mode: WritingMode,
}

#[derive(Clone, Copy)]
pub(crate) struct LogicalAxis {
    pub(crate) horizontal: bool,
    pub(crate) reversed: bool,
}

impl LogicalAxis {
    pub(crate) fn block(writing_mode: WritingMode) -> Self {
        Self {
            horizontal: writing_mode.is_vertical(),
            reversed: matches!(
                writing_mode.block_start_physical_side(),
                PhysicalSide::Right | PhysicalSide::Bottom
            ),
        }
    }

    pub(crate) fn inline(writing_mode: WritingMode) -> Self {
        Self {
            horizontal: !writing_mode.is_vertical(),
            reversed: matches!(
                writing_mode.inline_start_physical_side(),
                PhysicalSide::Right | PhysicalSide::Bottom
            ),
        }
    }

    // https://drafts.csswg.org/cssom-view/#determine-the-scroll-into-view-position
    fn position(self, position: ScrollLogicalPosition) -> ScrollLogicalPosition {
        if !self.reversed {
            return position;
        }
        match position {
            ScrollLogicalPosition::Start => ScrollLogicalPosition::End,
            ScrollLogicalPosition::End => ScrollLogicalPosition::Start,
            ScrollLogicalPosition::Center | ScrollLogicalPosition::Nearest => position,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollAmount {
    To(Point<f64>),
    By(Point<f64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollOverflow {
    Clamp,
    Chain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollSource {
    User,
    Programmatic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollRequest {
    pub(crate) target: ScrollTarget,
    pub(crate) amount: ScrollAmount,
    pub(crate) overflow: ScrollOverflow,
    pub(crate) source: ScrollSource,
    pub(crate) behavior: ScrollBehavior,
    pub(crate) interrupt_animation: bool,
    pub(crate) timestamp: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlingState {
    pub(crate) target: NodeId,
    pub(crate) last_seen_time: Timestamp,
    pub(crate) x_velocity: f64,
    pub(crate) y_velocity: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct ScrollToState {
    pub(crate) start: Point<f64>,
    pub(crate) end: Point<f64>,
    pub(crate) start_time: Option<Timestamp>,
    pub(crate) duration: Duration,
    pub(crate) scroll: SmoothScroll,
}

impl ScrollToState {
    fn progress(&self, now: Timestamp) -> f64 {
        let Some(start_time) = self.start_time else {
            return 0.0;
        };
        if self.duration.is_zero() {
            1.0
        } else {
            ((now - start_time).as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
        }
    }
}

// https://drafts.csswg.org/cssom-view/#scroll-an-element
#[derive(Debug, Clone, Default)]
pub(crate) struct ScrollAnimations {
    smooth: HashMap<ScrollTarget, ScrollToState>,
    pub(crate) fling: Option<FlingState>,
}

impl ScrollAnimations {
    pub(crate) fn is_animating(&self) -> bool {
        self.fling.is_some() || !self.smooth.is_empty()
    }

    fn start_smooth(&mut self, target: ScrollTarget, state: ScrollToState) {
        self.abort_smooth(target);
        self.smooth.insert(target, state);
    }

    // https://drafts.csswg.org/cssom-view/#concept-smooth-scroll-aborted
    pub(crate) fn abort_smooth(&mut self, target: ScrollTarget) {
        self.end_smooth(target, SmoothScrollState::Interrupted);
    }

    fn finish_smooth(&mut self, target: ScrollTarget) {
        self.end_smooth(target, SmoothScrollState::Finished);
    }

    fn end_smooth(&mut self, target: ScrollTarget, state: SmoothScrollState) {
        if let Some(ended) = self.smooth.remove(&target) {
            ended.scroll.end(state);
        }
    }

    pub(crate) fn clear(&mut self) {
        for (_, aborted) in self.smooth.drain() {
            aborted.scroll.end(SmoothScrollState::Interrupted);
        }
        self.fling = None;
    }
}

fn ease_in_out_cubic(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let f = 2.0 * t - 2.0;
        1.0 + (f * f * f) / 2.0
    }
}

// https://drafts.csswg.org/css-overflow-3/#overflow-propagation
pub(crate) fn overflow_propagates_to_viewport(
    nodes: &NodeTree,
    styles: &StyleTable,
    root: Option<NodeId>,
    id: NodeId,
) -> bool {
    if root == Some(id) {
        return true;
    }
    let (Some(root), Some(node)) = (root, nodes.get(id)) else {
        return false;
    };
    let is_body = |id: &NodeId| {
        nodes[*id]
            .data
            .is_element_with_tag_name(&local_name!("body"))
    };
    // https://drafts.csswg.org/css-contain-2/#contain-property — containment on html or body disables the propagation
    let is_contained = |id: NodeId| !nodes[id].containment(styles).is_empty();
    node.parent == Some(root)
        && nodes.children(root).find(is_body) == Some(id)
        && !is_contained(root)
        && !is_contained(id)
        && styles.primary_styles(root).is_some_and(|styles| {
            styles.clone_overflow_x() == Overflow::Visible
                && styles.clone_overflow_y() == Overflow::Visible
        })
}

impl DocRef<'_> {
    #[must_use]
    pub fn overflow_propagates_to_viewport(self, id: NodeId) -> bool {
        let root = self.try_root_element().map(|root| root.id);
        overflow_propagates_to_viewport(self.nodes, &self.styles, root, id)
    }

    #[must_use]
    pub fn overflow_clip(self, id: NodeId) -> crate::OverflowClip {
        let root = self.try_root_element().map(|root| root.id);
        crate::OverflowClip::of(self.nodes, &self.styles, &self.layout, root, id)
    }
}

impl DocRef<'_> {
    // https://drafts.csswg.org/css-scroll-snap-1/#scroll-padding
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn scroll_padding(self, id: NodeId, scrollport: (f64, f64)) -> kurbo::Insets {
        let Some(style) = self.styles.primary_styles(id) else {
            return kurbo::Insets::ZERO;
        };
        let padding = style.get_padding();
        let side = |value: &NonNegativeLengthPercentageOrAuto, basis: f64| match value {
            NonNegativeLengthPercentageOrAuto::LengthPercentage(value) => {
                f64::from(value.0.resolve(CSSPixelLength::new(basis as f32)).px())
            }
            NonNegativeLengthPercentageOrAuto::Auto => 0.0,
        };
        kurbo::Insets::new(
            side(&padding.scroll_padding_left, scrollport.0),
            side(&padding.scroll_padding_top, scrollport.1),
            side(&padding.scroll_padding_right, scrollport.0),
            side(&padding.scroll_padding_bottom, scrollport.1),
        )
    }

    // https://drafts.csswg.org/cssom-view/#determine-the-scroll-into-view-position
    // https://drafts.csswg.org/css-scroll-snap-1/#scroll-margin — the outsets belong to the element's own area, so a caret inside it has none.
    fn scroll_into_view_rect(
        self,
        target: &Node,
        area: ScrollTargetArea,
        stop: Option<NodeId>,
    ) -> kurbo::Rect {
        let rect = self.scroll_target_rect(target, area, stop);
        match (area, self.styles.primary_styles(target.id)) {
            (ScrollTargetArea::BorderBox, Some(style)) => {
                let margin = style.get_margin();
                rect + kurbo::Insets::new(
                    margin.scroll_margin_left.px().into(),
                    margin.scroll_margin_top.px().into(),
                    margin.scroll_margin_right.px().into(),
                    margin.scroll_margin_bottom.px().into(),
                )
            }
            (ScrollTargetArea::BorderBox, None) | (ScrollTargetArea::Within(_), _) => rect,
        }
    }

    // https://drafts.csswg.org/cssom-view/#determine-the-scroll-into-view-position
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn scroll_target_rect(
        self,
        target: &Node,
        area: ScrollTargetArea,
        stop: Option<NodeId>,
    ) -> kurbo::Rect {
        let fragments = target
            .inline_fragments(self.nodes, &self.styles, &self.layout)
            .into_iter()
            .flatten()
            .map(|fragment| fragment.border_box)
            .reduce(|bounds, rect| taffy::Rect {
                left: bounds.left.min(rect.left),
                top: bounds.top.min(rect.top),
                right: bounds.right.max(rect.right),
                bottom: bounds.bottom.max(rect.bottom),
            });
        let (positioned, rect) = if let ScrollTargetArea::Within(area) = area {
            let rect = taffy::Rect {
                left: area.x0 as f32,
                top: area.y0 as f32,
                right: area.x1 as f32,
                bottom: area.y1 as f32,
            };
            (target, rect)
        } else if let Some((rect, root)) =
            fragments.zip(target.inline_root_ancestor(self.nodes, &self.layout))
        {
            (root, rect)
        } else {
            let size = self.layout.final_layout(target.id).size;
            let rect = taffy::Rect {
                left: 0.0,
                top: 0.0,
                right: size.width,
                bottom: size.height,
            };
            (target, rect)
        };
        let scroll = if positioned.id == target.id {
            self.layout.scroll_offset(target.id)
        } else {
            Point::ZERO
        };
        let position = positioned.unshifted_position(
            self.nodes,
            &self.layout,
            scroll.x as f32,
            scroll.y as f32,
        );
        self.transformed_below(
            positioned.id,
            stop,
            kurbo::Rect::new(
                f64::from(position.x + rect.left),
                f64::from(position.y + rect.top),
                f64::from(position.x + rect.right),
                f64::from(position.y + rect.bottom),
            ),
        )
    }
}

impl DocMut<'_> {
    pub(crate) fn note_scroll_position_changed(&mut self) {
        self.update_sticky_offsets();
        self.doc.bump_geometry_generation();
        self.doc.note_fragment_tree_scrolled();
    }

    pub(crate) fn clamp_node_scroll_offset(&mut self, node_id: NodeId) {
        let node = &self.nodes[node_id];
        let current = self.layout.scroll_offset(node_id);
        if !node.is_element()
            || current == Point::ZERO
            || self
                .try_root_element()
                .is_some_and(|root| root.id == node_id)
        {
            return;
        }
        let (min, max) = node_scroll_range(&self.styles, &self.layout, node, true);
        let clamped = Point {
            x: current.x.clamp(min.x, max.x),
            y: current.y.clamp(min.y, max.y),
        };
        if clamped != current {
            self.doc.layout.set_scroll_offset(node_id, clamped);
            self.note_scroll_position_changed();
        }
    }

    pub(crate) fn reset_node_scroll_state(&mut self, node_id: NodeId) {
        if self.doc.layout.scroll_offset(node_id) != Point::ZERO {
            self.doc.layout.set_scroll_offset(node_id, Point::ZERO);
            self.note_scroll_position_changed();
        }
        self.scroll_animations
            .abort_smooth(ScrollTarget::Node(node_id));
    }

    pub(crate) fn clamp_viewport_scroll(&mut self) {
        let (current, min, max) = self.scroll_state(ScrollTarget::Viewport, false);
        let clamped = Point {
            x: current.x.clamp(min.x, max.x),
            y: current.y.clamp(min.y, max.y),
        };
        if clamped != current {
            self.set_viewport_scroll(clamped);
        }
    }

    pub(crate) fn clamp_scroll_animation(&mut self) {
        let targets: Vec<ScrollTarget> = self.scroll_animations.smooth.keys().copied().collect();
        for target in targets {
            let Some(state) = self.scroll_animations.smooth.get(&target).cloned() else {
                continue;
            };
            let (current, min, max) = self.scroll_state(target, true);
            let end = Point {
                x: state.end.x.clamp(min.x, max.x),
                y: state.end.y.clamp(min.y, max.y),
            };
            if current == end || state.start == end {
                self.scroll_animations.finish_smooth(target);
            } else if end != state.end {
                let eased = ease_in_out_cubic(state.progress(self.frame_time()));
                if eased >= 1.0 {
                    self.scroll_animations.finish_smooth(target);
                } else if let Some(state) = self.scroll_animations.smooth.get_mut(&target) {
                    state.start = Point {
                        x: (current.x - end.x * eased) / (1.0 - eased),
                        y: (current.y - end.y * eased) / (1.0 - eased),
                    };
                    state.end = end;
                }
            }
        }
    }

    pub(crate) fn scroll(&mut self, request: ScrollRequest) -> bool {
        let target = self.canonical_scroll_target(request.target);

        // https://drafts.csswg.org/cssom-view/#scrolling-box
        if request.interrupt_animation {
            self.scroll_animations.abort_smooth(target);
        }

        if let (ScrollTarget::Node(node_id), ScrollAmount::By(delta), ScrollOverflow::Chain) =
            (target, request.amount, request.overflow)
            && let Some(has_changed) = self.scroll_inner_content_by(node_id, delta, request)
        {
            return has_changed;
        }

        let include_hidden = request.source == ScrollSource::Programmatic;
        let (current, min, max) = self.scroll_state(target, include_hidden);
        let unclamped = match request.amount {
            ScrollAmount::To(to) => to,
            ScrollAmount::By(by) => Point {
                x: current.x + by.x,
                y: current.y + by.y,
            },
        };
        let end = Point {
            x: unclamped.x.clamp(min.x, max.x),
            y: unclamped.y.clamp(min.y, max.y),
        };

        if self.should_scroll_smoothly(target, request.behavior) {
            // https://drafts.csswg.org/cssom-view/#scroll-an-element
            if end != current || self.scroll_animations.smooth.contains_key(&target) {
                self.start_scroll_animation(target, end);
            }
            return end != current;
        }

        let has_changed = self.write_scroll_offset(target, end);
        if has_changed {
            self.track_scroll(target);
        }

        if request.overflow == ScrollOverflow::Chain {
            let contains = self.contains_scroll(target);
            let remainder = Point {
                x: if contains.x { 0.0 } else { unclamped.x - end.x },
                y: if contains.y { 0.0 } else { unclamped.y - end.y },
            };
            if remainder != Point::ZERO
                && let Some(next) = self.next_scroller_in_chain(target)
            {
                let request = ScrollRequest {
                    target: next,
                    amount: ScrollAmount::By(remainder),
                    ..request
                };
                return has_changed | self.scroll(request);
            }
        }

        has_changed
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn scroll_inner_content_by(
        &mut self,
        node_id: NodeId,
        delta: Point<f64>,
        request: ScrollRequest,
    ) -> Option<bool> {
        self.layout.text_input_data(node_id)?;
        let final_layout = self.layout.final_layout(node_id);
        let content_box_width = final_layout.content_box_width();
        let content_box_height = final_layout.content_box_height();
        let input = self.layout.text_input_data_mut(node_id).unwrap();

        let mut remainder = delta;
        if input.is_multiline {
            remainder.y =
                -f64::from(input.scroll_by(-delta.y as f32, content_box_width, content_box_height));
        } else {
            remainder.x =
                -f64::from(input.scroll_by(-delta.x as f32, content_box_width, content_box_height));
        }

        let has_changed = remainder != delta;

        let contains = self.nodes[node_id].contains_overscroll(&self.styles);
        if contains.x {
            remainder.x = 0.0;
        }
        if contains.y {
            remainder.y = 0.0;
        }

        if remainder != Point::ZERO
            && let Some(next) = self.next_scroller_in_chain(ScrollTarget::Node(node_id))
        {
            let request = ScrollRequest {
                target: next,
                amount: ScrollAmount::By(remainder),
                ..request
            };
            return Some(has_changed | self.scroll(request));
        }

        Some(has_changed)
    }

    fn contains_scroll(&self, target: ScrollTarget) -> Point<bool> {
        let ScrollTarget::Node(node_id) = target else {
            return Point { x: false, y: false };
        };
        self.nodes
            .get(node_id)
            .filter(|node| node.is_scroll_container(&self.styles))
            .map_or(Point { x: false, y: false }, |node| {
                node.contains_overscroll(&self.styles)
            })
    }

    fn next_scroller_in_chain(&self, target: ScrollTarget) -> Option<ScrollTarget> {
        match target {
            ScrollTarget::Viewport => None,
            ScrollTarget::Node(node_id) => Some(
                self.nodes
                    .get(node_id)
                    .and_then(|node| node.parent)
                    .map_or(ScrollTarget::Viewport, ScrollTarget::Node),
            ),
        }
    }

    fn canonical_scroll_target(&self, target: ScrollTarget) -> ScrollTarget {
        match target {
            ScrollTarget::Node(node_id)
                if self.try_root_element().is_some_and(|el| el.id == node_id) =>
            {
                ScrollTarget::Viewport
            }
            target => target,
        }
    }

    // https://drafts.csswg.org/cssom-view/#scrolling-events
    fn note_scrolled(&mut self, target: ScrollEventTarget) {
        if !self.pending_scrolls.contains(&target) {
            self.pending_scrolls.push(target);
        }
    }

    fn note_scroll_ended(&mut self, target: ScrollEventTarget) {
        if !self.pending_scrollends.contains(&target) {
            self.pending_scrollends.push(target);
        }
    }
}

impl BaseDocument {
    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    pub fn has_pending_scroll_events(&self) -> bool {
        !self.pending_scrolls.is_empty() || !self.pending_scrollends.is_empty()
    }

    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    pub fn take_pending_scroll_events(&mut self) -> Vec<PendingScrollEvent> {
        let mut events =
            Vec::with_capacity(self.pending_scrolls.len() + self.pending_scrollends.len());
        for target in std::mem::take(&mut self.pending_scrolls) {
            events.push(PendingScrollEvent {
                target,
                kind: ScrollEventKind::Scroll,
            });
        }
        for target in std::mem::take(&mut self.pending_scrollends) {
            events.push(PendingScrollEvent {
                target,
                kind: ScrollEventKind::ScrollEnd,
            });
        }
        events
    }

    // https://drafts.csswg.org/cssom-view/#scroll-an-element
    pub fn has_scroll_animation(&self) -> bool {
        self.scroll_animations.is_animating()
    }
}

impl DocMut<'_> {
    fn write_scroll_offset(&mut self, target: ScrollTarget, offset: Point<f64>) -> bool {
        match self.canonical_scroll_target(target) {
            ScrollTarget::Viewport => {
                let initial = self.viewport_scroll();
                self.set_viewport_scroll(offset);
                if offset == initial {
                    return false;
                }

                self.note_scrolled(ScrollEventTarget::Viewport);
                self.request_redraw();
                true
            }
            ScrollTarget::Node(node_id) => {
                if self.nodes.get(node_id).is_none() {
                    return false;
                }

                let initial = self.layout.scroll_offset(node_id);
                if offset == initial {
                    return false;
                }
                self.doc.layout.set_scroll_offset(node_id, offset);
                self.note_scroll_position_changed();

                self.note_scrolled(ScrollEventTarget::Element(node_id));
                self.request_redraw();
                true
            }
        }
    }

    fn track_scroll(&mut self, target: ScrollTarget) {
        let target = self.canonical_scroll_target(target);
        if !self.active_scroll_nodes.contains(&target) {
            self.active_scroll_nodes.push(target);
        }
    }

    pub(crate) fn queue_scrollend_events(&mut self) {
        if self.active_scroll_nodes.is_empty() {
            return;
        }
        if self.scroll_animations.fling.is_some() {
            return;
        }
        let animating: Vec<ScrollTarget> = self.scroll_animations.smooth.keys().copied().collect();
        let mut active = std::mem::take(&mut self.active_scroll_nodes);
        active.retain(|&target| {
            if animating.contains(&target) {
                return true;
            }
            self.queue_scrollend_event(target);
            false
        });
        self.active_scroll_nodes = active;
    }

    fn queue_scrollend_event(&mut self, target: ScrollTarget) {
        match target {
            ScrollTarget::Viewport => {}
            ScrollTarget::Node(node_id) => match self.nodes.get(node_id) {
                Some(node) if node.is_element() && node.flags.is_in_document() => {}
                _ => return,
            },
        }
        self.note_scroll_ended(scroll_event_target(target));
    }

    pub fn scroll_node_by(&mut self, node_id: NodeId, x: f64, y: f64) {
        self.scroll_node_by_has_changed(node_id, x, y);
    }

    pub fn scroll_node_by_has_changed(&mut self, node_id: NodeId, x: f64, y: f64) -> bool {
        self.scroll(ScrollRequest {
            target: ScrollTarget::Node(node_id),
            amount: ScrollAmount::By(Point { x: -x, y: -y }),
            overflow: ScrollOverflow::Chain,
            source: ScrollSource::User,
            behavior: ScrollBehavior::Instant,
            interrupt_animation: false,
            timestamp: self.frame_time(),
        })
    }

    pub fn scroll_viewport_by(&mut self, x: f64, y: f64) {
        self.scroll_viewport_by_has_changed(x, y);
    }

    pub fn scroll_viewport_by_has_changed(&mut self, x: f64, y: f64) -> bool {
        self.scroll(ScrollRequest {
            target: ScrollTarget::Viewport,
            amount: ScrollAmount::By(Point { x: -x, y: -y }),
            overflow: ScrollOverflow::Clamp,
            source: ScrollSource::User,
            behavior: ScrollBehavior::Instant,
            interrupt_animation: false,
            timestamp: self.frame_time(),
        })
    }

    pub(crate) fn scroll_chain_by(
        &mut self,
        anchor_node_id: Option<NodeId>,
        scroll_x: f64,
        scroll_y: f64,
        timestamp: Timestamp,
    ) -> bool {
        self.scroll(ScrollRequest {
            target: anchor_node_id.map_or(ScrollTarget::Viewport, ScrollTarget::Node),
            amount: ScrollAmount::By(Point {
                x: -scroll_x,
                y: -scroll_y,
            }),
            overflow: ScrollOverflow::Chain,
            source: ScrollSource::User,
            behavior: ScrollBehavior::Instant,
            interrupt_animation: true,
            timestamp,
        })
    }

    const SMOOTH_SCROLL_DURATION: Duration = Duration::from_millis(300);

    pub(crate) fn scroll_state(
        &self,
        target: ScrollTarget,
        include_hidden: bool,
    ) -> (Point<f64>, Point<f64>, Point<f64>) {
        match self.canonical_scroll_target(target) {
            ScrollTarget::Viewport => {
                // https://drafts.csswg.org/css-overflow-3/#scrollable
                let (content_width, content_height) = match self.try_root_element() {
                    Some(root) => {
                        let layout = self.layout.final_layout(root.id);
                        let mut width = layout
                            .size
                            .width
                            .max(root.scroll_width(&self.styles, &self.layout));
                        let mut height = layout
                            .size
                            .height
                            .max(root.scroll_height(&self.styles, &self.layout));
                        for &child_id in self.layout.hoisted_children(root.id) {
                            if self.nodes.get(child_id).is_none() {
                                continue;
                            }
                            if self
                                .styles
                                .primary_styles(child_id)
                                .is_some_and(|styles| styles.get_box().position == Position::Fixed)
                            {
                                continue;
                            }
                            let child_layout = self.layout.final_layout(child_id);
                            width = width.max(child_layout.location.x + child_layout.size.width);
                            height = height.max(child_layout.location.y + child_layout.size.height);
                        }
                        (f64::from(width), f64::from(height))
                    }
                    None => (0.0, 0.0),
                };
                let (logical_width, logical_height) = self.viewport.logical_size();
                let window_width = f64::from(logical_width);
                let window_height = f64::from(logical_height);
                let max = Point {
                    x: (content_width - window_width).max(0.0),
                    y: (content_height - window_height).max(0.0),
                };
                (self.viewport_scroll(), Point::ZERO, max)
            }
            ScrollTarget::Node(node_id) => {
                let Some(node) = self.nodes.get(node_id) else {
                    return (Point::ZERO, Point::ZERO, Point::ZERO);
                };

                let (min, max) =
                    node_scroll_range(&self.styles, &self.layout, node, include_hidden);
                (self.layout.scroll_offset(node_id), min, max)
            }
        }
    }

    fn start_scroll_animation(&mut self, target: ScrollTarget, end: Point<f64>) {
        let start = self.scroll_state(target, true).0;

        self.scroll_animations.fling = None;
        self.scroll_animations.start_smooth(
            target,
            ScrollToState {
                start,
                end,
                start_time: None,
                duration: Self::SMOOTH_SCROLL_DURATION,
                scroll: SmoothScroll::start(),
            },
        );

        self.request_redraw();
    }

    fn should_scroll_smoothly(&self, target: ScrollTarget, behavior: ScrollBehavior) -> bool {
        match behavior {
            ScrollBehavior::Auto => {
                let styled_node = match target {
                    ScrollTarget::Node(node_id) => self.nodes.get(node_id),
                    ScrollTarget::Viewport => self.try_root_element(),
                };
                styled_node.is_some_and(|node| {
                    self.styles.primary_styles(node.id).is_some_and(|style| {
                        style.clone_scroll_behavior()
                            == servo_style::computed_values::scroll_behavior::T::Smooth
                    })
                })
            }
            ScrollBehavior::Instant => false,
            ScrollBehavior::Smooth => true,
        }
    }

    pub fn scroll_to(
        &mut self,
        node_id: NodeId,
        x: f64,
        y: f64,
        behavior: ScrollBehavior,
    ) -> Option<SmoothScroll> {
        self.scroll_programmatically(node_id, ScrollAmount::To(Point { x, y }), behavior)
    }

    pub fn scroll_by(
        &mut self,
        node_id: NodeId,
        x: f64,
        y: f64,
        behavior: ScrollBehavior,
    ) -> Option<SmoothScroll> {
        self.scroll_programmatically(node_id, ScrollAmount::By(Point { x, y }), behavior)
    }

    fn scroll_programmatically(
        &mut self,
        node_id: NodeId,
        amount: ScrollAmount,
        behavior: ScrollBehavior,
    ) -> Option<SmoothScroll> {
        self.nodes.get(node_id)?;
        let target = ScrollTarget::Node(node_id);
        self.scroll(ScrollRequest {
            target,
            amount,
            overflow: ScrollOverflow::Clamp,
            source: ScrollSource::Programmatic,
            behavior,
            interrupt_animation: true,
            timestamp: self.frame_time(),
        });
        self.scroll_animations
            .smooth
            .get(&self.canonical_scroll_target(target))
            .map(|started| started.scroll.clone())
    }

    // https://drafts.csswg.org/cssom-view/#determine-the-scroll-into-view-position
    fn aligned_scroll_offset(
        current: f64,
        scrollport_size: f64,
        (padding_start, padding_end): (f64, f64),
        target_start: f64,
        target_size: f64,
        position: ScrollLogicalPosition,
    ) -> f64 {
        let viewport_size = (scrollport_size - padding_start - padding_end).max(0.0);
        let target_start = target_start - padding_start;
        let target_end = target_start + target_size;
        match position {
            ScrollLogicalPosition::Start => target_start,
            ScrollLogicalPosition::Center => target_start - (viewport_size - target_size) / 2.0,
            ScrollLogicalPosition::End => target_end - viewport_size,
            ScrollLogicalPosition::Nearest => {
                let viewport_end = current + viewport_size;
                if (target_start >= current && target_end <= viewport_end)
                    || (target_start <= current && target_end >= viewport_end)
                {
                    current
                } else {
                    let start_offset = target_start;
                    let end_offset = target_end - viewport_size;
                    if (start_offset - current).abs() < (end_offset - current).abs() {
                        start_offset
                    } else {
                        end_offset
                    }
                }
            }
        }
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollintoview
    // https://drafts.csswg.org/css-position-3/#stickypos-scroll
    /// <https://drafts.csswg.org/cssom-view/#scroll-a-target-into-view>).
    pub fn scroll_into_view(
        &mut self,
        node_id: NodeId,
        behavior: ScrollBehavior,
        block: ScrollLogicalPosition,
        inline: ScrollLogicalPosition,
        container: ScrollIntoViewContainer,
    ) -> Vec<SmoothScroll> {
        self.scroll_area_into_view(
            node_id,
            ScrollTargetArea::BorderBox,
            behavior,
            block,
            inline,
            container,
        )
    }

    // https://drafts.csswg.org/cssom-view/#scroll-a-target-into-view
    pub(crate) fn scroll_area_into_view(
        &mut self,
        node_id: NodeId,
        area: ScrollTargetArea,
        behavior: ScrollBehavior,
        block: ScrollLogicalPosition,
        inline: ScrollLogicalPosition,
        container: ScrollIntoViewContainer,
    ) -> Vec<SmoothScroll> {
        // https://drafts.csswg.org/css-contain-2/#available-to-user-agent-features
        if self.as_ref().is_in_hidden_contents(node_id) {
            return Vec::new();
        }
        self.lay_out_skipped_scroll_target(node_id);
        let Some(target) = self.nodes.get(node_id) else {
            return Vec::new();
        };
        if !target.has_boxes(self.nodes, &self.styles) {
            return Vec::new();
        }
        let root = self.try_root_element().map(|root| root.id);
        let mut containers = Vec::new();
        let mut chain_fixed_to_viewport = self
            .nodes
            .get(node_id)
            .is_some_and(|node| fixed_to_viewport(&self.styles, &self.layout, node, root));
        if matches!(area, ScrollTargetArea::Within(_))
            && establishes_scrolling_box(self.nodes, &self.styles, target)
            && !self.as_ref().overflow_propagates_to_viewport(node_id)
        {
            containers.push(node_id);
        }
        let mut current = node_id;
        while let Some(id) = self.layout.containing_block(current) {
            let Some(node) = self.nodes.get(id) else {
                break;
            };
            if establishes_scrolling_box(self.nodes, &self.styles, node)
                && !self.as_ref().overflow_propagates_to_viewport(id)
            {
                containers.push(id);
            }
            if fixed_to_viewport(&self.styles, &self.layout, node, root) {
                chain_fixed_to_viewport = true;
                break;
            }
            current = id;
        }
        let nearest = container == ScrollIntoViewContainer::Nearest;
        let scrolled_containers = !containers.is_empty();
        if nearest {
            containers.truncate(1);
        }
        // https://drafts.csswg.org/cssom-view/#scroll-a-target-into-view
        let mut pending = Point::ZERO;
        let mut started = Vec::new();
        for container in containers {
            let target = ScrollTarget::Node(container);
            let before = self.scroll_state(target, true).0;
            if let Some(scroll) = self.scroll_target_in_container(
                (node_id, area),
                container,
                behavior,
                block,
                inline,
                pending,
            ) {
                started.push(scroll);
                let after = self.eventual_scroll(target);
                pending.x += after.x - before.x;
                pending.y += after.y - before.y;
            }
        }
        if (!nearest || !scrolled_containers) && !chain_fixed_to_viewport {
            started.extend(self.scroll_target_in_viewport(
                (node_id, area),
                behavior,
                block,
                inline,
                root,
                pending,
            ));
        }
        started
    }

    fn eventual_scroll(&self, target: ScrollTarget) -> Point<f64> {
        match self
            .scroll_animations
            .smooth
            .get(&self.canonical_scroll_target(target))
        {
            Some(scroll_to) => scroll_to.end,
            None => self.scroll_state(target, true).0,
        }
    }

    fn scroll_target_in_container(
        &mut self,
        (target_id, area): (NodeId, ScrollTargetArea),
        container_id: NodeId,
        behavior: ScrollBehavior,
        block: ScrollLogicalPosition,
        inline: ScrollLogicalPosition,
        pending: Point<f64>,
    ) -> Option<SmoothScroll> {
        let target = self.nodes.get(target_id)?;
        let target_rect = self
            .as_ref()
            .scroll_into_view_rect(target, area, Some(container_id));
        let container = self.nodes.get(container_id)?;
        let container_position = container.unshifted_position(self.nodes, &self.layout, 0.0, 0.0);
        let border = self.layout.final_layout(container_id).border;
        let scroll = self.layout.scroll_offset(container_id);
        let client_width = f64::from(container.client_width(&self.layout));
        let client_height = f64::from(container.client_height(&self.layout));
        let writing_mode = container.writing_mode(&self.styles);
        let (x, y) = Self::aligned_offsets(
            &ScrollIntoViewGeometry {
                current: (scroll.x, scroll.y),
                viewport: (client_width, client_height),
                padding: self
                    .as_ref()
                    .scroll_padding(container_id, (client_width, client_height)),
                target: (
                    target_rect.x0 - f64::from(container_position.x + border.left) - pending.x,
                    target_rect.y0 - f64::from(container_position.y + border.top) - pending.y,
                ),
                target_size: (target_rect.width(), target_rect.height()),
                writing_mode,
            },
            block,
            inline,
        );
        self.scroll_to(container_id, x, y, behavior)
    }

    fn scroll_target_in_viewport(
        &mut self,
        (target_id, area): (NodeId, ScrollTargetArea),
        behavior: ScrollBehavior,
        block: ScrollLogicalPosition,
        inline: ScrollLogicalPosition,
        root: Option<NodeId>,
        pending: Point<f64>,
    ) -> Option<SmoothScroll> {
        let root = root?;
        let target = self.nodes.get(target_id)?;
        let target_rect = self.as_ref().scroll_into_view_rect(target, area, None);
        let writing_mode = self
            .nodes
            .get(root)
            .map_or_else(WritingMode::empty, |node| node.writing_mode(&self.styles));
        let (logical_width, logical_height) = self.viewport.logical_size();
        let viewport_width = f64::from(logical_width);
        let viewport_height = f64::from(logical_height);
        let scroll = self.viewport_scroll();
        let (x, y) = Self::aligned_offsets(
            &ScrollIntoViewGeometry {
                current: (scroll.x, scroll.y),
                viewport: (viewport_width, viewport_height),
                padding: self
                    .as_ref()
                    .scroll_padding(root, (viewport_width, viewport_height)),
                target: (target_rect.x0 - pending.x, target_rect.y0 - pending.y),
                target_size: (target_rect.width(), target_rect.height()),
                writing_mode,
            },
            block,
            inline,
        );
        self.scroll_to(root, x, y, behavior)
    }

    fn aligned_offsets(
        geometry: &ScrollIntoViewGeometry,
        block: ScrollLogicalPosition,
        inline: ScrollLogicalPosition,
    ) -> (f64, f64) {
        let ScrollIntoViewGeometry {
            current,
            viewport,
            padding,
            target,
            target_size,
            writing_mode,
        } = *geometry;
        let block_axis = LogicalAxis::block(writing_mode);
        let inline_axis = LogicalAxis::inline(writing_mode);
        let block = block_axis.position(block);
        let inline = inline_axis.position(inline);
        let (horizontal, vertical) = if block_axis.horizontal {
            (block, inline)
        } else {
            (inline, block)
        };
        (
            Self::aligned_scroll_offset(
                current.0,
                viewport.0,
                (padding.x0, padding.x1),
                target.0,
                target_size.0,
                horizontal,
            ),
            Self::aligned_scroll_offset(
                current.1,
                viewport.1,
                (padding.y0, padding.y1),
                target.1,
                target_size.1,
                vertical,
            ),
        )
    }

    #[expect(
        clippy::option_option,
        reason = "distinguishes uncached from cached-absent fragment target"
    )]
    fn resolve_fragment_scroll_target(&self, fragment: &str) -> Option<Option<NodeId>> {
        if fragment.is_empty() {
            return Some(None);
        }

        if let Some(node_id) = self.get_fragment_target(fragment) {
            return Some(Some(node_id));
        }

        let decoded = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        if decoded != fragment
            && let Some(node_id) = self.get_fragment_target(&decoded)
        {
            return Some(Some(node_id));
        }

        decoded.eq_ignore_ascii_case("top").then_some(None)
    }

    fn scroll_to_fragment_with_behavior(
        &mut self,
        fragment: &str,
        behavior: ScrollBehavior,
    ) -> bool {
        match self.resolve_fragment_scroll_target(fragment) {
            Some(Some(node_id)) => {
                self.scroll_into_view(
                    node_id,
                    behavior,
                    ScrollLogicalPosition::Start,
                    ScrollLogicalPosition::Nearest,
                    ScrollIntoViewContainer::All,
                );
                true
            }
            Some(None) => {
                let root_id = self.root_element().id;
                self.scroll_to(root_id, 0.0, 0.0, behavior);
                true
            }
            None => false,
        }
    }

    pub fn scroll_to_fragment(&mut self, fragment: &str) -> bool {
        self.scroll_to_fragment_with_behavior(fragment, ScrollBehavior::Auto)
    }

    pub fn scroll_to_fragment_smooth(&mut self, fragment: &str) -> bool {
        self.scroll_to_fragment_with_behavior(fragment, ScrollBehavior::Smooth)
    }

    pub fn resolve_scroll_animation(&mut self) {
        let now = self.frame_time();
        if let Some(fling_state) = &mut self.scroll_animations.fling {
            let time_diff_ms = (now - fling_state.last_seen_time).as_secs_f64() * 1000.0;
            if time_diff_ms != 0.0 {
                let deceleration = 0.95f64.powf(time_diff_ms / 16.66666);

                fling_state.x_velocity *= deceleration;
                fling_state.y_velocity *= deceleration;
                fling_state.last_seen_time = now;
                let fling_state = fling_state.clone();

                let dx = fling_state.x_velocity * time_diff_ms;
                let dy = fling_state.y_velocity * time_diff_ms;

                self.scroll_chain_by(Some(fling_state.target), dx, dy, now);
                if fling_state.x_velocity.abs() < 0.1 && fling_state.y_velocity.abs() < 0.1 {
                    self.scroll_animations.fling = None;
                }
            }
        }

        let targets: Vec<ScrollTarget> = self.scroll_animations.smooth.keys().copied().collect();
        for target in targets {
            let Some(scroll_to) = self.scroll_animations.smooth.get_mut(&target) else {
                continue;
            };
            scroll_to.start_time.get_or_insert(now);
            let scroll_to = scroll_to.clone();

            let progress = scroll_to.progress(now);
            let eased = ease_in_out_cubic(progress);

            let position = Point {
                x: scroll_to.start.x + (scroll_to.end.x - scroll_to.start.x) * eased,
                y: scroll_to.start.y + (scroll_to.end.y - scroll_to.start.y) * eased,
            };
            if self.write_scroll_offset(target, position) {
                self.track_scroll(target);
            }

            if progress >= 1.0 {
                self.scroll_animations.finish_smooth(target);
            }
        }
    }
}
