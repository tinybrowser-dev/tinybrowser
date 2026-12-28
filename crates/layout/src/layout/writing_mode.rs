use super::{BlockContext, LayoutPassState, resolve_calc_value};
use crate::LayoutNodeExt;
use crate::document::DocRef;
use crate::dom_node_id;
use crate::stylo_taffy::WritingMode;
use crate::stylo_taffy::WritingModeExt;
use style::StyledNodeExt;
use taffy::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, CoreStyle, Layout, LayoutInput,
    LayoutOutput, NodeId, Point, ResolveOrZero, RoundTree, RunMode, Size, TraversePartialTree,
};

impl DocRef<'_> {
    pub(crate) fn root_layout_wm(&self, root_id: crate::NodeId) -> WritingMode {
        let root = &self.nodes[root_id];
        let wm = root.writing_mode(&self.styles);
        if root.has_containment(&self.styles) {
            return wm;
        }
        root.children_iter(self.nodes)
            .map(|child| &self.nodes[child])
            .find(|child| {
                child
                    .data
                    .downcast_element()
                    .is_some_and(|el| *el.name.local == *"body")
            })
            .filter(|body| !body.has_containment(&self.styles))
            .map_or(wm, |body| body.writing_mode(&self.styles))
    }
}

impl LayoutPassState<'_> {
    #[inline]
    pub(crate) fn layout_wm_of(&self, node_id: crate::NodeId) -> WritingMode {
        if Some(node_id) == self.root_id {
            self.root_wm
        } else {
            self.nodes[node_id].writing_mode(&self.styles)
        }
    }

    pub(crate) fn compute_child_layout_in_own_wm(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        let node_wm = self.layout_wm_of(dom_node_id(node_id));
        let parent_wm = core::mem::replace(&mut self.layout_wm, node_wm);
        let parent_align_axis_is_inline =
            core::mem::replace(&mut self.current_align_axis_is_inline, false);

        let mut output = if node_wm.is_vertical() == parent_wm.is_vertical() {
            let mut output = self.compute_child_layout_in_current_wm(node_id, inputs, block_ctx);
            if node_wm.is_vertical() && node_wm.is_vertical_lr() != parent_wm.is_vertical_lr() {
                let extent = output.size.height;
                for candidate in output.oof_candidates.as_mut_slice() {
                    candidate.static_position.y =
                        mirror_static_position(candidate.static_position.y, extent);
                }
            }
            output
        } else {
            self.compute_orthogonal_child_layout(node_id, inputs, parent_wm)
        };

        let node_block_reversed = node_wm.block_left_is_end();
        let parent_block_reversed = parent_wm.block_left_is_end();
        let mirror_x = node_block_reversed && !parent_wm.is_vertical();
        let mirror_y = (node_block_reversed && parent_wm.is_vertical()) ^ parent_block_reversed;
        if mirror_x || mirror_y {
            let style = self.nodes[dom_node_id(node_id)].layout_style_in(
                &self.styles,
                &self.layout,
                parent_wm,
            );
            let border = style
                .border()
                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
            let client_size = output.size - border.sum_axes();
            let overflow = style.overflow();
            let is_scroll_container =
                overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
            output.scrollable_overflow_rect = mirror_overflow(
                output.scrollable_overflow_rect,
                client_size,
                Point {
                    x: mirror_x,
                    y: mirror_y,
                },
                is_scroll_container,
            );
        }

        self.layout_wm = parent_wm;
        self.current_align_axis_is_inline = parent_align_axis_is_inline;
        output
    }

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    fn compute_orthogonal_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: LayoutInput,
        parent_wm: WritingMode,
    ) -> LayoutOutput {
        let percent_basis = self.orthogonal_percent_basis.replace((
            dom_node_id(node_id),
            inputs.parent_size.width.unwrap_or(0.0),
        ));

        let mut inputs = inputs.transpose();

        let dom_id = dom_node_id(node_id);
        let node = &self.nodes[dom_id];
        let placed_by_block_container = !self.is_out_of_flow(node_id)
            && self.layout.layout_parent(dom_id).is_none_or(|parent| {
                self.nodes[parent].taffy_display(&self.styles) == taffy::Display::Block
            });
        if placed_by_block_container
            && taffy::CoreStyle::size(&node.layout_style(&self.styles, &self.layout))
                .height
                .is_auto()
        {
            inputs.known_dimensions.height = None;
            inputs.known_dimensions_are_definite.height = false;
        }

        let is_intrinsic_inline_measurement = inputs.axis == taffy::RequestedAxis::Horizontal
            && matches!(
                inputs.available_space.width,
                AvailableSpace::MinContent | AvailableSpace::MaxContent
            );

        if inputs.run_mode != RunMode::PerformHiddenLayout
            && inputs.known_dimensions.width.is_none()
            && !is_intrinsic_inline_measurement
        {
            let inline_size_is_auto = taffy::CoreStyle::size(
                &self.nodes[dom_id].layout_style(&self.styles, &self.layout),
            )
            .width
            .is_auto();
            if inline_size_is_auto {
                let available = match (inputs.available_space.width, inputs.parent_size.width) {
                    (AvailableSpace::Definite(size), _) => size,
                    (_, Some(size)) => size,
                    _ => {
                        let viewport = self.stylist.device().au_viewport_size();
                        if parent_wm.is_vertical() {
                            viewport.width.to_f32_px()
                        } else {
                            viewport.height.to_f32_px()
                        }
                    }
                };
                let measure = |doc: &mut Self, available_space: AvailableSpace| {
                    let measure_inputs = LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        axis: taffy::RequestedAxis::Horizontal,
                        known_dimensions: Size {
                            width: None,
                            height: inputs.known_dimensions.height,
                        },
                        available_space: Size {
                            width: available_space,
                            height: inputs.available_space.height,
                        },
                        ..inputs
                    };
                    doc.compute_child_layout_in_current_wm(node_id, measure_inputs, None)
                        .size
                        .width
                };
                let max_content = measure(self, AvailableSpace::MaxContent);
                let min_content = measure(self, AvailableSpace::MinContent);
                inputs.known_dimensions.width = Some(available.min(max_content).max(min_content));
                inputs.known_dimensions_are_definite.width = true;
            }
        }

        let mut output = self.compute_child_layout_in_current_wm(node_id, inputs, None);
        self.orthogonal_percent_basis = percent_basis;
        transpose_static_positions(&mut output, self.layout_wm, parent_wm);
        output.transpose()
    }

    pub(crate) fn physicalise_and_round_layout(&mut self, root: NodeId) {
        let viewport = self.stylist.device().au_viewport_size();
        let viewport = Size {
            width: viewport.width.to_f32_px(),
            height: viewport.height.to_f32_px(),
        };
        let root_wm = self.layout_wm_of(dom_node_id(root));
        let scale = self.viewport.scale();
        self.doc.doc.layout.sticky_mut().clear();
        self.physicalise_and_round_inner(root, root_wm, viewport, Point::ZERO, Point::ZERO, scale);
    }

    fn physicalise_and_round_inner(
        &mut self,
        node_id: NodeId,
        placer_wm: WritingMode,
        placer_size: Size<f32>,
        parent_pos: Point<f32>,
        rounded_parent_device_pos: Point<f32>,
        scale: f32,
    ) {
        let dom_id = dom_node_id(node_id);
        let node = &self.doc.nodes[dom_id];
        let overflow = node
            .layout_style(&self.doc.styles, &self.doc.layout)
            .overflow();
        let is_scroll_container =
            overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
        let unrounded = physical_layout(
            self.get_unrounded_layout(node_id),
            placer_wm,
            placer_size,
            is_scroll_container,
        );
        let size = unrounded.size;
        let rounded = super::round::round_node_layout(
            unrounded,
            parent_pos,
            rounded_parent_device_pos,
            scale,
        );

        self.set_final_layout(node_id, &rounded.layout);

        let wm = self.layout_wm_of(dom_id);
        self.doc.layout.layout_data_mut(dom_id).writing_mode = wm;
        super::round::set_content_box_subpixel_offset(
            &mut self.doc.nodes[dom_id],
            &mut self.doc.doc.layout,
            rounded.content_box_subpixel_offset,
        );
        self.doc.collect_sticky_boxes(dom_id);
        for index in 0..self.child_count(node_id) {
            let child = self.get_child_id(node_id, index);
            if !self.is_out_of_flow(child) {
                self.physicalise_and_round_inner(
                    child,
                    wm,
                    size,
                    rounded.pos,
                    rounded.rounded_device_pos,
                    scale,
                );
            }
        }
        for index in 0..self.hoisted_child_count(node_id) {
            let child = self.get_hoisted_child_id(node_id, index);
            self.physicalise_and_round_inner(
                child,
                wm,
                size,
                rounded.pos,
                rounded.rounded_device_pos,
                scale,
            );
        }
    }
}

fn transpose_static_positions(
    output: &mut LayoutOutput,
    child_wm: WritingMode,
    parent_wm: WritingMode,
) {
    if output.oof_candidates.is_empty() {
        return;
    }
    let vertical_wm = if child_wm.is_vertical() {
        child_wm
    } else {
        parent_wm
    };
    let mirror_block = !vertical_wm.is_vertical_lr();
    let size = output.size;
    for candidate in output.oof_candidates.as_mut_slice() {
        let Point { mut x, mut y } = candidate.static_position;
        if mirror_block {
            if child_wm.is_vertical() {
                y = mirror_static_position(y, size.height);
            } else {
                x = mirror_static_position(x, size.width);
            }
        }
        candidate.static_position = Point { x: y, y: x };
    }
}

fn mirror_static_position(position: AxisStaticPosition, extent: f32) -> AxisStaticPosition {
    let flip = |edge: AxisStaticEdge| match edge {
        AxisStaticEdge::Start => AxisStaticEdge::End,
        AxisStaticEdge::End => AxisStaticEdge::Start,
        AxisStaticEdge::Center => AxisStaticEdge::Center,
    };
    AxisStaticPosition {
        area: taffy::Line {
            start: extent - position.area.end,
            end: extent - position.area.start,
        },
        align: taffy::AxisStaticAlign {
            keyword: flip(position.align.keyword),
            fallback: flip(position.align.fallback),
            ..position.align
        },
    }
}

fn mirror_overflow(
    overflow: taffy::ScrollableOverflow,
    client_size: Size<f32>,
    axes: Point<bool>,
    is_scroll_container: bool,
) -> taffy::ScrollableOverflow {
    let mut rect = overflow.rect();
    let mut reversed = overflow.is_reversed();
    if axes.x {
        let left = client_size.width - rect.right;
        rect.right = (client_size.width - rect.left).max(0.0);
        rect.left = left.min(0.0);
        reversed.x = is_scroll_container && !reversed.x;
    }
    if axes.y {
        let top = client_size.height - rect.bottom;
        rect.bottom = (client_size.height - rect.top).max(0.0);
        rect.top = top.min(0.0);
        reversed.y = is_scroll_container && !reversed.y;
    }
    taffy::ScrollableOverflow::new(rect, reversed)
}

fn physical_layout(
    logical: Layout,
    placer_wm: WritingMode,
    placer_size: Size<f32>,
    is_scroll_container: bool,
) -> Layout {
    if !placer_wm.is_vertical() {
        return logical;
    }
    let mut overflow = logical.scrollable_overflow_rect.transpose();
    if !placer_wm.is_vertical_lr() {
        let client_width = logical.size.height
            - logical.border.top
            - logical.border.bottom
            - logical.scrollbar_size.height;
        overflow = mirror_overflow(
            overflow,
            Size {
                width: client_width,
                height: 0.0,
            },
            Point { x: true, y: false },
            is_scroll_container,
        );
    }
    Layout {
        location: Point {
            x: if placer_wm.is_vertical_lr() {
                logical.location.y
            } else {
                placer_size.width - logical.location.y - logical.size.height
            },
            y: logical.location.x,
        },
        size: logical.size.transpose(),
        scrollbar_size: logical.scrollbar_size.transpose(),
        scrollable_overflow_rect: overflow,
        border: placer_wm.physical_rect(logical.border),
        padding: placer_wm.physical_rect(logical.padding),
        margin: placer_wm.physical_rect(logical.margin),
        ..logical
    }
}

impl DocRef<'_> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub(crate) fn chain_geometry(
        &self,
        node_id: crate::NodeId,
    ) -> (crate::util::Point<f32>, Layout, bool) {
        let mut pos = crate::util::Point { x: 0.0, y: 0.0 };
        let mut has_vertical = false;
        let mut transformed = false;
        let mut current = Some(node_id);
        while let Some(id) = current {
            if !self.nodes.contains_key(id) {
                break;
            }
            let unrounded = self.layout.unrounded_layout(id);
            let sticky = self.layout.sticky().offset(id);
            pos.x += unrounded.location.x + sticky.x;
            pos.y += unrounded.location.y + sticky.y;
            if id != node_id {
                let scroll = self.layout.scroll_offset(id);
                pos.x -= scroll.x as f32;
                pos.y -= scroll.y as f32;
            }
            has_vertical |= self.layout.layout_data(id).writing_mode.is_vertical();
            transformed |= self.layout.transform(id).is_some();
            current = self.layout.containing_block(id);
        }
        if !has_vertical {
            return (pos, *self.layout.unrounded_layout(node_id), transformed);
        }

        let root_id = self.try_root_element().map(|root| root.id);
        let node = &self.nodes[node_id];
        let (mut pos, placer_wm, placer_size) = self.placer_geometry(node_id, root_id);
        let overflow = node.layout_style(&self.styles, &self.layout).overflow();
        let layout = physical_layout(
            *self.layout.unrounded_layout(node_id),
            placer_wm,
            placer_size,
            overflow.x.is_scroll_container() || overflow.y.is_scroll_container(),
        );
        let sticky = self.layout.sticky().offset(node_id);
        pos.x += layout.location.x + sticky.x;
        pos.y += layout.location.y + sticky.y;
        (pos, layout, transformed)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn placer_geometry(
        &self,
        node_id: crate::NodeId,
        root_id: Option<crate::NodeId>,
    ) -> (crate::util::Point<f32>, WritingMode, Size<f32>) {
        let Some(placer) = self
            .layout
            .containing_block(node_id)
            .filter(|_| Some(node_id) != root_id)
            .and_then(|placer_id| self.nodes.get(placer_id).map(|placer| (placer_id, placer)))
        else {
            let viewport = self.stylist.device().au_viewport_size();
            let viewport = Size {
                width: viewport.width.to_f32_px(),
                height: viewport.height.to_f32_px(),
            };
            let wm = root_id.map_or(WritingMode::empty(), |root| {
                self.layout.layout_data(root).writing_mode
            });
            return (crate::util::Point { x: 0.0, y: 0.0 }, wm, viewport);
        };

        let (placer_id, placer) = placer;
        let (mut pos, grand_wm, grand_size) = self.placer_geometry(placer_id, root_id);
        let logical = self.layout.unrounded_layout(placer_id);
        let (location, size) = if grand_wm.is_vertical() {
            let overflow = placer.layout_style(&self.styles, &self.layout).overflow();
            let physical = physical_layout(
                *logical,
                grand_wm,
                grand_size,
                overflow.x.is_scroll_container() || overflow.y.is_scroll_container(),
            );
            (physical.location, physical.size)
        } else {
            (logical.location, logical.size)
        };
        let scroll = self.layout.scroll_offset(placer_id);
        let sticky = self.layout.sticky().offset(placer_id);
        pos.x += location.x + sticky.x - scroll.x as f32;
        pos.y += location.y + sticky.y - scroll.y as f32;
        (pos, self.layout.layout_data(placer_id).writing_mode, size)
    }
}
