use dom::{NodeId, NodeMap};
use kurbo::Rect;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::values::computed::Overflow;
use taffy::{AbsoluteAxis, Point, Size};

use crate::resolved_style::resolve_inset;
use crate::scrolling::LogicalAxis;
use crate::stylo_taffy::CopyStyleGetters;
use crate::text::parley::InlineLayoutBoxKind;
use crate::{BoxArea, DocMut, DocRef, LayoutNodeExt, Node};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickyCarrier {
    Inline(NodeId),
    TableRow(NodeId),
}

impl StickyCarrier {
    fn node_id(self) -> NodeId {
        match self {
            Self::Inline(id) | Self::TableRow(id) => id,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct StickyBox {
    node_id: NodeId,
    carrier: Option<StickyCarrier>,
}

#[derive(Clone, Copy, Debug)]
struct StickyShift {
    offset: Point<f32>,
    painted_offset: Point<f32>,
    range: Rect,
    carrier: Option<StickyCarrier>,
}

impl StickyShift {
    const fn none(carrier: Option<StickyCarrier>) -> Self {
        Self {
            offset: Point { x: 0.0, y: 0.0 },
            painted_offset: Point { x: 0.0, y: 0.0 },
            range: Rect::ZERO,
            carrier,
        }
    }
}

#[derive(Default)]
pub struct StickyTable {
    ancestors_first: Vec<StickyBox>,
    shifts: NodeMap<StickyShift>,
}

impl StickyTable {
    pub(crate) fn clear(&mut self) {
        self.ancestors_first.clear();
        self.shifts.clear();
    }

    pub(crate) fn remove(&mut self, id: NodeId) {
        self.shifts.remove(id);
    }

    #[must_use]
    pub fn offset(&self, id: NodeId) -> Point<f32> {
        self.shifts
            .get(id)
            .map_or(Point { x: 0.0, y: 0.0 }, |shift| shift.offset)
    }

    #[must_use]
    pub fn painted_offset(&self, id: NodeId) -> Point<f32> {
        self.shifts
            .get(id)
            .map_or(Point { x: 0.0, y: 0.0 }, |shift| shift.painted_offset)
    }

    #[must_use]
    pub fn range(&self, id: NodeId) -> Option<Rect> {
        self.shifts.get(id).map(|shift| shift.range)
    }

    #[must_use]
    pub fn is_carried_by_table_row(&self, id: NodeId) -> bool {
        matches!(
            self.shifts.get(id).and_then(|shift| shift.carrier),
            Some(StickyCarrier::TableRow(_))
        )
    }

    fn push(&mut self, node_id: NodeId, carrier: Option<StickyCarrier>) {
        if self.shifts.contains_key(node_id) {
            return;
        }
        self.ancestors_first.push(StickyBox { node_id, carrier });
        self.shifts.insert(node_id, StickyShift::none(carrier));
    }
}

pub(crate) fn sweep(rect: Rect, range: Rect) -> Rect {
    Rect::new(
        rect.x0 + range.x0,
        rect.y0 + range.y0,
        rect.x1 + range.x1,
        rect.y1 + range.y1,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    start: f32,
    end: f32,
}

impl Span {
    fn moved(self, by: f32) -> Self {
        Self {
            start: self.start + by,
            end: self.end + by,
        }
    }

    fn contracted(self, start: f32, end: f32) -> Self {
        Self {
            start: self.start + start,
            end: self.end - end,
        }
    }

    fn length(self) -> f32 {
        self.end - self.start
    }
}

fn on_axis(point: Point<f32>, axis: AbsoluteAxis) -> f32 {
    match axis {
        AbsoluteAxis::Horizontal => point.x,
        AbsoluteAxis::Vertical => point.y,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn scroll_on_axis(scroll: crate::Point<f64>, axis: AbsoluteAxis) -> f32 {
    match axis {
        AbsoluteAxis::Horizontal => scroll.x as f32,
        AbsoluteAxis::Vertical => scroll.y as f32,
    }
}

fn sides(rect: taffy::Rect<f32>, axis: AbsoluteAxis) -> Span {
    match axis {
        AbsoluteAxis::Horizontal => Span {
            start: rect.left,
            end: rect.right,
        },
        AbsoluteAxis::Vertical => Span {
            start: rect.top,
            end: rect.bottom,
        },
    }
}

// https://drafts.csswg.org/css-position-3/#sticky-view-rectangle
struct StickyFrame {
    parent_offset: f32,
    containing_block: Span,
    end_is_low: bool,
    view: Span,
}

struct AxisShift {
    offset: f32,
    towards_start: f32,
    towards_end: f32,
}

// https://drafts.csswg.org/css-position-3/#sticky-pos
fn axis_shift(
    frame: &StickyFrame,
    border_box: Span,
    margin: Span,
    mut start_inset: Option<f32>,
    mut end_inset: Option<f32>,
) -> AxisShift {
    if let (Some(start), Some(end)) = (&mut start_inset, &mut end_inset) {
        let missing = border_box.length() - (frame.view.length() - *start - *end);
        if missing > 0.0 {
            *(if frame.end_is_low { start } else { end }) -= missing;
        }
    }
    let position_area = frame.containing_block.contracted(margin.start, margin.end);
    let room_at_start = (position_area.start - border_box.start).min(0.0);
    let room_at_end = (position_area.end - border_box.end).max(0.0);
    let from_end = end_inset.map_or(0.0, |inset| {
        (frame.view.end - inset - border_box.end)
            .min(0.0)
            .max(room_at_start)
    });
    let from_start = start_inset.map_or(0.0, |inset| {
        (frame.view.start + inset - border_box.start)
            .max(0.0)
            .min(room_at_end)
    });
    AxisShift {
        offset: from_start + from_end,
        towards_start: end_inset.map_or(0.0, |_| room_at_start),
        towards_end: start_inset.map_or(0.0, |_| room_at_end),
    }
}

impl DocRef<'_> {
    fn is_sticky(self, id: NodeId) -> bool {
        self.styles
            .primary_styles(id)
            .is_some_and(|style| style.clone_position() == Position::Sticky)
    }

    fn sticky_inline_ancestor(self, id: NodeId) -> Option<NodeId> {
        std::iter::successors(self.nodes[id].flat_parent(self.nodes), |&id| {
            self.nodes[id].flat_parent(self.nodes)
        })
        .take_while(|&id| !self.nodes[id].flags.is_inline_root())
        .find(|&id| self.is_sticky(id))
    }

    fn sticky_inline_root(self, node: &Node) -> Option<NodeId> {
        if !node.is_non_atomic_inline(&self.styles) {
            return None;
        }
        let root = node.inline_root_ancestor(self.nodes, &self.layout)?.id;
        self.layout
            .inline_layout_data(root)?
            .relative_inlines
            .iter()
            .any(|inline| inline.node_id == node.id)
            .then_some(root)
    }

    fn sticky_layout_parent(self, node: &Node) -> Option<NodeId> {
        self.sticky_inline_root(node)
            .or_else(|| self.layout.containing_block(node.id))
    }

    // https://drafts.csswg.org/css-overflow-3/#single-axis-scroll-container
    fn is_scrollport(self, node: &Node, axis: AbsoluteAxis) -> bool {
        if self.overflow_propagates_to_viewport(node.id) || node.is_non_atomic_inline(&self.styles)
        {
            return false;
        }
        self.styles.primary_styles(node.id).is_some_and(|style| {
            let overflow = match axis {
                AbsoluteAxis::Horizontal => style.clone_overflow_x(),
                AbsoluteAxis::Vertical => style.clone_overflow_y(),
            };
            !matches!(overflow, Overflow::Visible | Overflow::Clip)
        })
    }

    fn sticky_frame(self, layout_parent: Option<NodeId>, axis: AbsoluteAxis) -> StickyFrame {
        let mut parent_offset = 0.0;
        let mut containing: Option<(Span, bool)> = None;
        let mut current = layout_parent;
        while let Some(id) = current {
            let Some(node) = self.nodes.get(id) else {
                break;
            };
            let layout = node.physical_unrounded_layout(&self.layout, node);
            let border = sides(layout.border, axis);
            let padding = sides(layout.padding, axis);
            let content_box = Span {
                start: 0.0,
                end: layout.size.get_abs(axis),
            }
            .contracted(border.start + padding.start, border.end + padding.end);
            let is_scrollport = self.is_scrollport(node, axis);
            if containing.is_none()
                && !node.is_anonymous()
                && !node.is_non_atomic_inline(&self.styles)
            {
                let area = if is_scrollport {
                    // https://drafts.csswg.org/css-overflow-3/#scrollable-overflow — Chromium and Firefox let the box use the whole scrollable area of its own scroll container
                    let scrollport = layout.size.get_abs(axis) - border.start - border.end;
                    let overflow = sides(layout.scrollable_overflow_rect.rect(), axis);
                    Span {
                        start: overflow.start.min(0.0),
                        end: overflow.end.max(scrollport),
                    }
                    .moved(border.start)
                    .contracted(padding.start, padding.end)
                } else {
                    content_box
                };
                let writing_mode = node.writing_mode(&self.styles);
                let block = LogicalAxis::block(writing_mode);
                let inline = LogicalAxis::inline(writing_mode);
                let horizontal = axis == AbsoluteAxis::Horizontal;
                let logical = if block.horizontal == horizontal {
                    block
                } else {
                    inline
                };
                containing = Some((area, logical.reversed));
            }
            if is_scrollport {
                let scroll = self.layout.scroll_offset(id);
                let (containing_block, end_is_low) = containing.unwrap_or((content_box, false));
                return StickyFrame {
                    parent_offset,
                    containing_block,
                    end_is_low,
                    view: content_box.moved(scroll_on_axis(scroll, axis)),
                };
            }
            let offset = on_axis(layout.location + self.layout.sticky().offset(id), axis);
            parent_offset += offset;
            containing = containing.map(|(area, end_is_low)| (area.moved(offset), end_is_low));
            current = self.layout.containing_block(id);
        }

        let (width, height) = self.viewport().logical_size();
        let viewport = Span {
            start: 0.0,
            end: Size { width, height }.get_abs(axis),
        };
        let anchored = layout_parent
            .and_then(|id| self.nodes.get(id))
            .is_some_and(|node| node.is_viewport_anchored(self.nodes, &self.styles, &self.layout));
        let scroll = if anchored {
            0.0
        } else {
            scroll_on_axis(self.viewport_scroll(), axis)
        };
        let (containing_block, end_is_low) = containing.unwrap_or((viewport, false));
        StickyFrame {
            parent_offset,
            containing_block,
            end_is_low,
            view: viewport.moved(scroll),
        }
    }

    /// <https://drafts.csswg.org/css-position-3/#sticky-view-rectangle>
    pub(crate) fn sticky_inset_basis(self, node_id: NodeId, axis: AbsoluteAxis) -> f32 {
        let parent = self
            .get_node(node_id)
            .and_then(|node| self.sticky_layout_parent(node));
        self.sticky_frame(parent, axis).view.length()
    }

    // https://drafts.csswg.org/css-position-3/#position-box — an `auto` margin counts as zero, as in Chromium and Firefox
    fn sticky_margin(self, node: &Node) -> taffy::Rect<f32> {
        let no_margin = taffy::Rect::ZERO;
        if self.sticky_inline_root(node).is_some() {
            return no_margin;
        }
        let Some(style) = self.styles.primary_styles(node.id) else {
            return no_margin;
        };
        let used = node.physical_unrounded_layout(&self.layout, node).margin;
        let margin = style.get_margin();
        let unless_auto = |auto: bool, used: f32| if auto { 0.0 } else { used };
        taffy::Rect {
            left: unless_auto(margin.margin_left.is_auto(), used.left),
            right: unless_auto(margin.margin_right.is_auto(), used.right),
            top: unless_auto(margin.margin_top.is_auto(), used.top),
            bottom: unless_auto(margin.margin_bottom.is_auto(), used.bottom),
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn sticky_border_box(self, node: &Node) -> Option<taffy::Rect<f32>> {
        if self.sticky_inline_root(node).is_some() {
            return node
                .inline_fragments(self.nodes, &self.styles, &self.layout)?
                .iter()
                .map(|fragment| fragment.border_box)
                .reduce(|bounds, rect| taffy::Rect {
                    left: bounds.left.min(rect.left),
                    top: bounds.top.min(rect.top),
                    right: bounds.right.max(rect.right),
                    bottom: bounds.bottom.max(rect.bottom),
                });
        }
        let location = node.physical_unrounded_layout(&self.layout, node).location
            + self.layout.sticky().offset(node.id);
        let (_, boxes) = self.box_rects(node.id, BoxArea::Border)?;
        let border_box = boxes.first()?;
        Some(taffy::Rect {
            left: location.x + border_box.x0 as f32,
            top: location.y + border_box.y0 as f32,
            right: location.x + border_box.x1 as f32,
            bottom: location.y + border_box.y1 as f32,
        })
    }

    fn device_snapped_shift(self, node_id: NodeId, offset: Point<f32>) -> Point<f32> {
        let scale = self.viewport().scale();
        let in_flow = std::iter::successors(Some(node_id), |&id| self.layout.containing_block(id))
            .filter_map(|id| self.nodes.get(id))
            .map(|node| node.physical_unrounded_layout(&self.layout, node).location)
            .fold(Point::ZERO, |sum, location| sum + location);
        let snap = |position: f32| (position * scale).round() / scale;
        Point {
            x: snap(in_flow.x + offset.x) - snap(in_flow.x),
            y: snap(in_flow.y + offset.y) - snap(in_flow.y),
        }
    }

    fn sticky_shift(self, node: &Node, carried: StickyShift) -> StickyShift {
        if !self.is_sticky(node.id) {
            return carried;
        }
        let (Some(border_box), Some(style)) = (
            self.sticky_border_box(node),
            self.styles.primary_styles(node.id),
        ) else {
            return carried;
        };
        let margin = self.sticky_margin(node);
        let parent = self.sticky_layout_parent(node);
        let insets = style.get_position();
        let on_axis = |axis: AbsoluteAxis| {
            let frame = self.sticky_frame(parent, axis);
            let basis = frame.view.length();
            let (start, end) = match axis {
                AbsoluteAxis::Horizontal => (&insets.left, &insets.right),
                AbsoluteAxis::Vertical => (&insets.top, &insets.bottom),
            };
            axis_shift(
                &frame,
                sides(border_box, axis).moved(frame.parent_offset),
                sides(margin, axis),
                resolve_inset(start, basis),
                resolve_inset(end, basis),
            )
        };
        let x = on_axis(AbsoluteAxis::Horizontal);
        let y = on_axis(AbsoluteAxis::Vertical);
        let reach = Rect::new(
            f64::from(carried.offset.x + x.towards_start),
            f64::from(carried.offset.y + y.towards_start),
            f64::from(carried.offset.x + x.towards_end),
            f64::from(carried.offset.y + y.towards_end),
        );
        let offset = Point {
            x: carried.offset.x + x.offset,
            y: carried.offset.y + y.offset,
        };
        StickyShift {
            offset,
            painted_offset: self.device_snapped_shift(node.id, offset),
            range: carried.range.union(reach),
            carrier: carried.carrier,
        }
    }
}

impl DocMut<'_> {
    pub(crate) fn collect_sticky_boxes(&mut self, id: NodeId) {
        if self.as_ref().is_sticky(id) {
            self.doc.layout.sticky_mut().push(id, None);
        }
        if self.nodes[id].flags.is_table_root() {
            self.collect_sticky_table_parts(id);
        }
        if self.nodes[id].flags.is_inline_root() {
            self.collect_sticky_inlines(id);
        }
    }

    fn collect_sticky_table_parts(&mut self, table_id: NodeId) {
        let doc = self.as_ref();
        let Some(table) = doc.layout.table_root(table_id) else {
            return;
        };
        let mut found = Vec::new();
        let carriers: Vec<Option<StickyCarrier>> = table
            .rows
            .iter()
            .map(|row| {
                let group = row.group.filter(|&id| doc.is_sticky(id));
                found.extend(group.map(|id| (id, None)));
                let group = group.map(StickyCarrier::TableRow);
                let sticky_row = row.node_id.filter(|&id| doc.is_sticky(id));
                found.extend(sticky_row.map(|id| (id, group)));
                sticky_row.map(StickyCarrier::TableRow).or(group)
            })
            .collect();
        for cell in &table.cells {
            if let Some(Some(carrier)) = carriers.get(usize::from(cell.row)) {
                found.push((cell.node_id, Some(*carrier)));
            }
        }
        for (id, carrier) in found {
            self.doc.layout.sticky_mut().push(id, carrier);
        }
    }

    fn collect_sticky_inlines(&mut self, root_id: NodeId) {
        let doc = self.as_ref();
        let Some(inline_layout) = doc.layout.inline_layout_data(root_id) else {
            return;
        };
        let inlines: Vec<NodeId> = inline_layout
            .relative_inlines
            .iter()
            .map(|inline| inline.node_id)
            .filter(|&id| doc.is_sticky(id))
            .collect();
        if inlines.is_empty() {
            return;
        }
        let carried_boxes = inline_layout
            .boxes
            .iter()
            .filter(|inline_box| {
                inline_box.kind != InlineLayoutBoxKind::Absolute
                    || doc
                        .styles
                        .primary_styles(inline_box.node_id)
                        .is_some_and(|style| style.clone_position() == Position::Absolute)
            })
            .map(|inline_box| inline_box.node_id)
            .filter(|&id| doc.sticky_inline_ancestor(id).is_some());
        let found: Vec<_> = inlines
            .iter()
            .copied()
            .chain(carried_boxes)
            .map(|id| {
                let carrier = doc.sticky_inline_ancestor(id).map(StickyCarrier::Inline);
                (id, carrier)
            })
            .collect();
        for (id, carrier) in found {
            self.doc.layout.sticky_mut().push(id, carrier);
        }
    }

    // https://drafts.csswg.org/css-position-3/#sticky-pos
    pub(crate) fn update_sticky_offsets(&mut self) {
        let boxes = std::mem::take(&mut self.doc.layout.sticky_mut().ancestors_first);
        for &StickyBox { node_id, carrier } in &boxes {
            if !self.nodes.contains_key(node_id) {
                continue;
            }
            let carried = StickyShift {
                carrier,
                ..carrier
                    .and_then(|carrier| self.doc.layout.sticky().shifts.get(carrier.node_id()))
                    .copied()
                    .unwrap_or(StickyShift::none(carrier))
            };
            self.doc.layout.sticky_mut().shifts.insert(node_id, carried);
            let shift = self.as_ref().sticky_shift(&self.nodes[node_id], carried);
            self.doc.layout.sticky_mut().shifts.insert(node_id, shift);
        }
        self.doc.layout.sticky_mut().ancestors_first = boxes;
    }
}
