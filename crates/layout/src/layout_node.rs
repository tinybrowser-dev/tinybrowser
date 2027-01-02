use servo_style::computed_values::content_visibility::T as ContentVisibility;
use std::ops::Range;
use style::containment::used_content_visibility;

use dom::{Node, NodeId, NodeTree, VerticalLines, local_name};
use kurbo::Affine;
use parley::{BreakReason, Cluster, ClusterSide};
use servo_style::computed_values::flex_direction::T as FlexDirection;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::values::computed::Display as StyloDisplay;
use servo_style::values::specified::box_::{DisplayInside, DisplayOutside};
use style::item_layout::{is_flex_container, line_wrapping, main_axis};
use style::{ComputedStyleRef, StyleTable, StyledNodeExt};

use crate::layout::inline::{InlineFragment, InlineFragments};
use crate::stylo_taffy::{CopyStyleGetters, WritingModeExt};
use crate::text::parley::TextLayout;

pub trait LayoutNodeExt {
    fn is_non_atomic_inline(&self, styles: &StyleTable) -> bool;
    fn skips_contents(&self, styles: &StyleTable, layout: &crate::LayoutTable) -> bool;
    fn compute_transform(
        &self,
        styles: &StyleTable,
        layout: &crate::LayoutTable,
        scale: f32,
    ) -> Option<Affine>;
    fn is_unstyled_element(&self, styles: &StyleTable) -> bool;
    fn display_style(&self, styles: &StyleTable) -> Option<StyloDisplay>;
    fn is_or_contains_block(&self, tree: &NodeTree, styles: &StyleTable) -> bool;
    fn any_child_is_or_contains_block(&self, tree: &NodeTree, styles: &StyleTable) -> bool;
    fn text_input_v_centering_offset(&self, layout: &crate::LayoutTable) -> f64;
    fn is_viewport_anchored(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &crate::LayoutTable,
    ) -> bool;
    fn layout_style<'a>(
        &self,
        styles: &'a StyleTable,
        layout: &crate::LayoutTable,
    ) -> crate::stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>>;
    fn layout_style_in<'a>(
        &self,
        styles: &'a StyleTable,
        layout: &crate::LayoutTable,
        layout_wm: crate::stylo_taffy::WritingMode,
    ) -> crate::stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>>;
    fn writing_mode(&self, styles: &StyleTable) -> crate::stylo_taffy::WritingMode;
    fn taffy_display(&self, styles: &StyleTable) -> taffy::Display;
    fn inline_box_at(
        &self,
        tree: &NodeTree,
        layout_table: &crate::LayoutTable,
        text_layout: &TextLayout,
        point: taffy::Point<f32>,
    ) -> Option<(NodeId, taffy::Point<f32>)>;
    fn inline_box_edge_at(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &crate::LayoutTable,
        text: &TextLayout,
        point: taffy::Point<f32>,
    ) -> Option<NodeId>;
    fn inline_root_ancestor<'a>(
        &'a self,
        tree: &'a NodeTree,
        layout: &crate::LayoutTable,
    ) -> Option<&'a Node>;
    fn text_offset_at_point(
        &self,
        tree: &NodeTree,
        layout_table: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> Option<usize>;
    fn absolute_position(
        &self,
        tree: &NodeTree,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> crate::util::Point<f32>;
    fn unshifted_position(
        &self,
        tree: &NodeTree,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> crate::util::Point<f32>;
    fn is_offset_parent(
        &self,
        styles: &StyleTable,
        static_element: bool,
        in_fixed_containing_block: bool,
    ) -> bool;
    fn containing_block_claims(&self, styles: &StyleTable) -> taffy::ContainingBlockClaims;
    fn offset_parent<'a>(&self, tree: &'a NodeTree, styles: &StyleTable) -> Option<&'a Node>;
    fn inline_fragments(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> Option<Vec<InlineFragment>>;
    fn content_box_inset_of(
        &self,
        layout_table: &crate::LayoutTable,
        inline_root: &Node,
    ) -> taffy::Point<f32>;
    fn line_rect_to_inline_root<'a>(
        &'a self,
        tree: &'a NodeTree,
        layout_table: &'a crate::LayoutTable,
        inline_root: &'a Node,
        inline_layout: &'a TextLayout,
    ) -> impl Fn(taffy::Rect<f32>) -> taffy::Rect<f32> + Copy + 'a;
    fn text_inline_root<'a>(
        &self,
        tree: &'a NodeTree,
        layout: &crate::LayoutTable,
    ) -> Option<&'a Node>;
    fn text_fragment_boxes(
        &self,
        tree: &NodeTree,
        layout_table: &crate::LayoutTable,
        source: Range<usize>,
    ) -> Vec<taffy::Rect<f32>>;
    fn vertical_lines(&self, layout: &crate::LayoutTable) -> Option<VerticalLines>;
    fn line_rect_to_content_box(
        &self,
        layout: &crate::LayoutTable,
        rect: taffy::Rect<f32>,
        content_box_width: f32,
    ) -> taffy::Rect<f32>;
    fn line_sides_to_physical<T>(
        &self,
        layout: &crate::LayoutTable,
        sides: taffy::Rect<T>,
    ) -> taffy::Rect<T>;
    fn content_box_point_to_line(
        &self,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> taffy::Point<f32>;
    fn physical_unrounded_layout(&self, layout: &crate::LayoutTable, node: &Node) -> taffy::Layout;
    fn offset_top_left(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> crate::util::Point<f32>;
    fn client_width(&self, layout_table: &crate::LayoutTable) -> f32;
    fn client_height(&self, layout_table: &crate::LayoutTable) -> f32;
    fn scroll_width(&self, styles: &StyleTable, layout_table: &crate::LayoutTable) -> f32;
    fn scroll_height(&self, styles: &StyleTable, layout_table: &crate::LayoutTable) -> f32;
    fn cssom_scroll_size(
        &self,
        styles: &StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> taffy::Size<f32>;
    fn scroll_range(
        &self,
        layout_table: &crate::LayoutTable,
    ) -> (crate::Point<f64>, crate::Point<f64>);
    fn has_boxes(&self, tree: &NodeTree, styles: &StyleTable) -> bool;
}

fn offset_rect(rect: taffy::Rect<f32>, by: taffy::Point<f32>) -> taffy::Rect<f32> {
    taffy::Rect {
        left: rect.left + by.x,
        top: rect.top + by.y,
        right: rect.right + by.x,
        bottom: rect.bottom + by.y,
    }
}

impl LayoutNodeExt for Node {
    // https://drafts.csswg.org/css-contain-2/#skips-its-contents
    fn skips_contents(&self, styles: &StyleTable, layout: &crate::LayoutTable) -> bool {
        styles.primary_styles(self.id).is_some_and(|style| {
            match used_content_visibility(&style, self.box_kind()) {
                ContentVisibility::Visible => false,
                ContentVisibility::Hidden => true,
                ContentVisibility::Auto => !layout.content_visibility().is_relevant(self.id),
            }
        })
    }

    fn is_non_atomic_inline(&self, styles: &StyleTable) -> bool {
        let Some(element) = self.element_data() else {
            return false;
        };
        if self.flags.is_inline_root() || element.is_atomic() {
            return false;
        }
        styles.primary_styles(self.id).is_some_and(|styles| {
            let display = styles.clone_display();
            display.outside() == DisplayOutside::Inline && display.inside() == DisplayInside::Flow
        })
    }

    fn compute_transform(
        &self,
        styles: &StyleTable,
        layout: &crate::LayoutTable,
        scale: f32,
    ) -> Option<Affine> {
        styles.primary_styles(self.id).and_then(|s| {
            let box_styles = s.get_box();
            let reference_box = crate::stylo_to_kurbo::css_transform_reference_box(
                layout.final_layout(self.id),
                box_styles.transform_box,
            );
            crate::resolve_2d_transform(box_styles, reference_box).map(|t| {
                let scale = f64::from(scale);
                let [m11, m12, m21, m22, m41, m42] = t.as_coeffs();
                Affine::new([m11, m12, m21, m22, m41 * scale, m42 * scale])
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#button-layout
    // https://drafts.csswg.org/css-display/#layout-specific-display
    // https://drafts.csswg.org/css-display-4/#valdef-display-none — the style traversal skips an element that cannot be rendered.
    fn is_unstyled_element(&self, styles: &StyleTable) -> bool {
        self.element_data().is_some() && styles.primary_styles(self.id).is_none()
    }

    fn display_style(&self, styles: &StyleTable) -> Option<StyloDisplay> {
        let style = styles.primary_styles(self.id);
        let Some(element) = self.element_data() else {
            return style.as_ref().map(|style| style.clone_display());
        };
        let Some(display) = style.as_ref().map(|style| style.clone_display()) else {
            return Some(StyloDisplay::None);
        };
        Some(if element.is_button_input() {
            crate::stylo_taffy::convert::button_input_display(display)
        } else if !element.is_button() && element.is_atomic() {
            crate::layout::replaced::replaced_used_display(display)
        } else if element.name.local == local_name!("fieldset") {
            crate::stylo_taffy::convert::fieldset_display(display)
        } else {
            display
        })
    }

    fn is_or_contains_block(&self, tree: &NodeTree, styles: &StyleTable) -> bool {
        let display = self.display_style(styles).unwrap_or(StyloDisplay::inline());

        if display.inside() == DisplayInside::Contents {
            return self.any_child_is_or_contains_block(tree, styles);
        }

        let style = styles.primary_styles(self.id);
        let style = style.as_ref();

        let position = style.map_or(Position::Relative, |s| s.clone_position());
        let is_in_flow = matches!(
            position,
            Position::Static | Position::Relative | Position::Sticky
        );
        if !is_in_flow {
            return false;
        }
        let is_floating = style.is_some_and(|s| s.clone_float().is_floating());
        if is_floating {
            return false;
        }
        match display.outside() {
            DisplayOutside::None => false,
            DisplayOutside::Block => true,
            _ => {
                display.inside() == DisplayInside::Flow
                    && self.any_child_is_or_contains_block(tree, styles)
            }
        }
    }

    fn any_child_is_or_contains_block(&self, tree: &NodeTree, styles: &StyleTable) -> bool {
        self.flat_children(tree)
            .any(|child_id| tree[child_id].is_or_contains_block(tree, styles))
    }

    fn text_input_v_centering_offset(&self, layout: &crate::LayoutTable) -> f64 {
        layout.text_input_data(self.id).map_or(0.0, |input| {
            f64::from(
                input.vertical_centering_offset(layout.final_layout(self.id).content_box_height()),
            )
        })
    }

    fn is_viewport_anchored(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &crate::LayoutTable,
    ) -> bool {
        let Some(containing_block) = layout.containing_block(self.id).map(|id| &tree[id]) else {
            return false;
        };
        (self.position(styles) == Position::Fixed && containing_block.is_root_element(tree))
            || containing_block.is_viewport_anchored(tree, styles, layout)
    }

    fn layout_style<'a>(
        &self,
        styles: &'a StyleTable,
        layout: &crate::LayoutTable,
    ) -> crate::stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        let computed = styles
            .computed_styles(self.id)
            .expect("layout_style() called on a node without computed styles");

        let mut flags = crate::stylo_taffy::StyleFlags::empty();
        if let Some(el) = self.data.downcast_element() {
            if el.is_replaced() {
                flags |= crate::stylo_taffy::StyleFlags::IS_REPLACED;
            }
            if el.name.local == local_name!("button") {
                flags |= crate::stylo_taffy::StyleFlags::IS_BUTTON;
            }
            if el.is_button_input() {
                flags |= crate::stylo_taffy::StyleFlags::IS_BUTTON_INPUT;
            }
            if el.name.local == local_name!("fieldset") {
                flags |= crate::stylo_taffy::StyleFlags::IS_FIELDSET;
            }
            if let Some(inline_layout) = layout.inline_layout_data(self.id) {
                flags |= inline_layout.span_cb_flags;
            }
        }

        if self.skips_contents(styles, layout) {
            flags |= crate::stylo_taffy::StyleFlags::SKIPS_CONTENTS;
        }

        let layout_wm = computed.writing_mode;
        crate::stylo_taffy::TaffyStyloStyle::new_in(computed, self.box_kind(), flags, layout_wm)
    }

    fn layout_style_in<'a>(
        &self,
        styles: &'a StyleTable,
        layout: &crate::LayoutTable,
        layout_wm: crate::stylo_taffy::WritingMode,
    ) -> crate::stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        let mut style = self.layout_style(styles, layout);
        style.layout_wm = layout_wm;
        style
    }

    fn writing_mode(&self, styles: &StyleTable) -> crate::stylo_taffy::WritingMode {
        styles
            .primary_styles(self.id)
            .map_or(crate::stylo_taffy::WritingMode::empty(), |s| s.writing_mode)
    }

    fn taffy_display(&self, styles: &StyleTable) -> taffy::Display {
        styles
            .primary_styles(self.id)
            .map_or(taffy::Display::Block, |style| {
                let display = style.clone_display();
                if self
                    .element_data()
                    .is_some_and(dom::ElementData::is_button_input)
                    && !matches!(
                        display.inside(),
                        DisplayInside::None | DisplayInside::Contents
                    )
                {
                    taffy::Display::FlowRoot
                } else {
                    crate::stylo_taffy::convert::display(
                        self.display_style(styles).unwrap_or(display),
                    )
                }
            })
    }

    fn inline_box_at(
        &self,
        tree: &NodeTree,
        layout_table: &crate::LayoutTable,
        text_layout: &TextLayout,
        point: taffy::Point<f32>,
    ) -> Option<(NodeId, taffy::Point<f32>)> {
        let layout = &text_layout.layout;
        let scale = layout.scale();
        text_layout
            .relative_inlines
            .iter()
            .rev()
            .map(|inline| inline.offset_with_sticky(tree, layout_table))
            .chain([taffy::Point::ZERO])
            .find_map(|offset| {
                let x = (point.x - offset.x) * scale;
                let y = (point.y - offset.y - text_layout.block_offset) * scale;
                if !(0.0..=layout.height()).contains(&y) {
                    return None;
                }
                let (cluster, _side) = Cluster::from_point_exact(layout, x, y)?;
                let node_id = cluster.style().brush.id;
                let node = tree.get(node_id)?;
                (text_layout.relative_offset(tree, layout_table, node) == offset)
                    .then_some((node_id, offset))
            })
    }

    // https://drafts.csswg.org/css-inline-3/#inline-boxes
    fn inline_box_edge_at(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &crate::LayoutTable,
        text: &TextLayout,
        point: taffy::Point<f32>,
    ) -> Option<NodeId> {
        InlineFragments {
            tree,
            styles,
            layout,
            root: self,
            text,
        }
        .line_boxes(|node| text.relative_offset(tree, layout, node))
        .into_iter()
        .rev()
        .find(|(_, rect)| {
            (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
        })
        .map(|(node_id, _)| node_id)
    }

    fn inline_root_ancestor<'a>(
        &'a self,
        tree: &'a NodeTree,
        layout: &crate::LayoutTable,
    ) -> Option<&'a Node> {
        let mut node = self;
        loop {
            if node.flags.is_inline_root() {
                return Some(node);
            }
            let id = layout.layout_parent(node.id)?;
            node = tree.get(id)?;
        }
    }

    fn text_offset_at_point(
        &self,
        tree: &NodeTree,
        layout_table: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> Option<usize> {
        if !self.flags.is_inline_root() {
            return None;
        }

        let inline_layout = layout_table.inline_layout_data(self.id)?;
        let layout = &inline_layout.layout;
        let scale = layout.scale();
        let point = self.content_box_point_to_line(layout_table, x, y);
        let moved = self
            .inline_box_at(tree, layout_table, inline_layout, point)
            .map_or(taffy::Point::ZERO, |(_, offset)| offset);
        let (x, y) = (
            point.x - moved.x,
            point.y - moved.y - inline_layout.block_offset,
        );

        let (cluster, side) = Cluster::from_point(layout, x * scale, y * scale)?;

        let is_leading = side == ClusterSide::Left;
        let offset = if cluster.is_rtl() {
            if is_leading {
                cluster.text_range().end
            } else {
                cluster.text_range().start
            }
        } else {
            if is_leading || cluster.is_line_break() == Some(BreakReason::Explicit) {
                cluster.text_range().start
            } else {
                cluster.text_range().end
            }
        };

        Some(offset)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn absolute_position(
        &self,
        tree: &NodeTree,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> crate::util::Point<f32> {
        let loc = layout.final_layout(self.id).location + layout.sticky().offset(self.id);
        let scroll = layout.scroll_offset(self.id);
        let x = x + loc.x - scroll.x as f32;
        let y = y + loc.y - scroll.y as f32;

        layout
            .containing_block(self.id)
            .map_or(crate::util::Point { x, y }, |i| {
                tree[i].absolute_position(tree, layout, x, y)
            })
    }

    // https://drafts.csswg.org/css-position-3/#stickypos-scroll
    fn unshifted_position(
        &self,
        tree: &NodeTree,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> crate::util::Point<f32> {
        let position = self.absolute_position(tree, layout, x, y);
        std::iter::successors(Some(self.id), |&id| layout.containing_block(id)).fold(
            position,
            |position, id| {
                let sticky = layout.sticky().offset(id);
                crate::util::Point {
                    x: position.x - sticky.x,
                    y: position.y - sticky.y,
                }
            },
        )
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent
    fn is_offset_parent(
        &self,
        styles: &StyleTable,
        static_element: bool,
        in_fixed_containing_block: bool,
    ) -> bool {
        let claims = self.containing_block_claims(styles);
        if in_fixed_containing_block {
            return claims.fixed;
        }
        claims.absolute
            || self.is_html_body()
            || (static_element
                && (self.data.is_element_with_tag_name(&local_name!("td"))
                    || self.data.is_element_with_tag_name(&local_name!("th"))
                    || self.data.is_element_with_tag_name(&local_name!("table"))))
    }

    // https://drafts.csswg.org/css-transforms-1/#transformable-element
    fn containing_block_claims(&self, styles: &StyleTable) -> taffy::ContainingBlockClaims {
        let Some(computed) = styles.primary_styles(self.id) else {
            return taffy::ContainingBlockClaims {
                absolute: false,
                fixed: false,
            };
        };
        if self.is_non_atomic_inline(styles) {
            crate::stylo_taffy::convert::inline_containing_block_claims(&computed)
        } else {
            crate::stylo_taffy::convert::containing_block_claims(&computed, self.box_kind())
        }
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent
    fn offset_parent<'a>(&self, tree: &'a NodeTree, styles: &StyleTable) -> Option<&'a Node> {
        if !self.has_boxes(tree, styles) || self.is_root_element(tree) || self.is_html_body() {
            return None;
        }
        let position = styles.primary_styles(self.id)?.get_box().position;
        let in_fixed_containing_block = position == Position::Fixed
            && self
                .flat_ancestors(tree)
                .any(|ancestor| ancestor.containing_block_claims(styles).fixed);
        if position == Position::Fixed && !in_fixed_containing_block {
            return None;
        }
        let static_element = position == Position::Static;
        self.flat_ancestors(tree).find(|ancestor| {
            ancestor.is_offset_parent(styles, static_element, in_fixed_containing_block)
        })
    }

    fn inline_fragments(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> Option<Vec<InlineFragment>> {
        if !self.is_non_atomic_inline(styles) {
            return None;
        }
        let root = self.inline_root_ancestor(tree, layout_table)?;
        let text = layout_table.inline_layout_data(root.id)?;
        let mut fragments = InlineFragments {
            tree,
            styles,
            layout: layout_table,
            root,
            text,
        }
        .of(|inline| inline.node_id == self.id);
        let inset = self.content_box_inset_of(layout_table, root);
        for fragment in &mut fragments {
            fragment.border_box = offset_rect(fragment.border_box, inset);
        }
        Some(fragments)
    }

    fn content_box_inset_of(
        &self,
        layout_table: &crate::LayoutTable,
        inline_root: &Node,
    ) -> taffy::Point<f32> {
        let layout = self.physical_unrounded_layout(layout_table, inline_root);
        taffy::Point {
            x: layout.padding.left + layout.border.left,
            y: layout.padding.top + layout.border.top,
        }
    }

    fn line_rect_to_inline_root<'a>(
        &'a self,
        tree: &'a NodeTree,
        layout_table: &'a crate::LayoutTable,
        inline_root: &'a Node,
        inline_layout: &'a TextLayout,
    ) -> impl Fn(taffy::Rect<f32>) -> taffy::Rect<f32> + Copy + 'a {
        let content_box_width = self
            .physical_unrounded_layout(layout_table, inline_root)
            .content_box_width();
        let scale = inline_layout.layout.scale();
        let block_offset = inline_layout.block_offset;
        let relative = inline_layout.relative_offset(tree, layout_table, self);
        move |line_relative: taffy::Rect<f32>| {
            inline_root.line_rect_to_content_box(
                layout_table,
                taffy::Rect {
                    left: relative.x + line_relative.left / scale,
                    top: relative.y + block_offset + line_relative.top / scale,
                    right: relative.x + line_relative.right / scale,
                    bottom: relative.y + block_offset + line_relative.bottom / scale,
                },
                content_box_width,
            )
        }
    }

    fn text_inline_root<'a>(
        &self,
        tree: &'a NodeTree,
        layout: &crate::LayoutTable,
    ) -> Option<&'a Node> {
        tree[layout.layout_parent(self.id)?].inline_root_ancestor(tree, layout)
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-range-getclientrects>
    fn text_fragment_boxes(
        &self,
        tree: &NodeTree,
        layout_table: &crate::LayoutTable,
        source: Range<usize>,
    ) -> Vec<taffy::Rect<f32>> {
        let Some(inline_root) = self.text_inline_root(tree, layout_table) else {
            return Vec::new();
        };
        let Some(inline_layout) = layout_table.inline_layout_data(inline_root.id) else {
            return Vec::new();
        };
        let map = &inline_layout.offset_map;
        let node = self.id.as_u64();
        let (Some(whole), Some(start), Some(end)) = (
            map.layout_range(node),
            map.layout_offset(node, source.start),
            map.layout_offset(node, source.end),
        ) else {
            return Vec::new();
        };
        let collapsed = source.is_empty();
        if whole.start == whole.end || (!collapsed && start >= end) {
            return Vec::new();
        }
        let to_content_box =
            self.line_rect_to_inline_root(tree, layout_table, inline_root, inline_layout);
        let inset = self.content_box_inset_of(layout_table, inline_root);
        let mut boxes = Vec::new();
        for line in inline_layout.visible_lines() {
            let baseline = line.metrics().baseline;
            let line_text = line.text_range();
            let visible_end = inline_layout.end_without_hanging_spaces(line_text.clone());
            let (caret, caret_after) = if start >= whole.end {
                (whole.end, true)
            } else if line_text.contains(&start) && start >= visible_end {
                (visible_end, true)
            } else {
                (start, false)
            };
            let holds_selection = |cluster: Range<usize>| {
                if !collapsed {
                    cluster.start < end.min(visible_end) && cluster.end > start
                } else if caret_after {
                    cluster.start < caret && cluster.end >= caret
                } else {
                    cluster.contains(&caret)
                }
            };
            let mut current: Option<(taffy::Rect<f32>, bool)> = None;
            let mut previous_run = None;
            for item in line.items() {
                let parley::PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let run = glyph_run.run();
                if previous_run.replace(run.index()) == Some(run.index()) {
                    continue;
                }
                let metrics = run.font_metrics();
                let is_rtl = run.is_rtl();
                let mut x = glyph_run.offset();
                for cluster in run.visual_clusters() {
                    let left = x;
                    x += cluster.advance();
                    if !holds_selection(cluster.text_range()) {
                        continue;
                    }
                    let (left, right) = match (collapsed, caret_after != is_rtl) {
                        (false, _) => (left, x),
                        (true, false) => (left, left),
                        (true, true) => (x, x),
                    };
                    let rect = taffy::Rect {
                        left,
                        right,
                        top: baseline - metrics.ascent,
                        bottom: baseline + metrics.descent,
                    };
                    match &mut current {
                        Some((open, open_rtl))
                            if *open_rtl == is_rtl && (open.right - rect.left).abs() < 0.5 =>
                        {
                            open.right = rect.right;
                            open.top = open.top.min(rect.top);
                            open.bottom = open.bottom.max(rect.bottom);
                        }
                        _ => {
                            boxes.extend(current.replace((rect, is_rtl)).map(|(open, _)| open));
                        }
                    }
                }
            }
            boxes.extend(current.map(|(open, _)| open));
        }
        boxes
            .into_iter()
            .map(|rect| offset_rect(to_content_box(rect), inset))
            .collect()
    }

    // https://drafts.csswg.org/css-writing-modes-4/#block-flow
    fn vertical_lines(&self, layout: &crate::LayoutTable) -> Option<VerticalLines> {
        {
            let wm = layout.layout_data(self.id).writing_mode;
            wm.swaps_axes().then(|| {
                if wm.block_left_is_end() {
                    VerticalLines::FromRight
                } else {
                    VerticalLines::FromLeft
                }
            })
        }
    }

    fn line_rect_to_content_box(
        &self,
        layout: &crate::LayoutTable,
        rect: taffy::Rect<f32>,
        content_box_width: f32,
    ) -> taffy::Rect<f32> {
        let (left, right) = match self.vertical_lines(layout) {
            None => return rect,
            Some(VerticalLines::FromLeft) => (rect.top, rect.bottom),
            Some(VerticalLines::FromRight) => (
                content_box_width - rect.bottom,
                content_box_width - rect.top,
            ),
        };
        taffy::Rect {
            left,
            right,
            top: rect.left,
            bottom: rect.right,
        }
    }

    // https://drafts.csswg.org/css-writing-modes-4/#logical-to-physical
    fn line_sides_to_physical<T>(
        &self,
        layout: &crate::LayoutTable,
        sides: taffy::Rect<T>,
    ) -> taffy::Rect<T> {
        let (left, right) = match self.vertical_lines(layout) {
            None => return sides,
            Some(VerticalLines::FromLeft) => (sides.top, sides.bottom),
            Some(VerticalLines::FromRight) => (sides.bottom, sides.top),
        };
        taffy::Rect {
            left,
            right,
            top: sides.left,
            bottom: sides.right,
        }
    }

    fn content_box_point_to_line(
        &self,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> taffy::Point<f32> {
        match self.vertical_lines(layout) {
            None => taffy::Point { x, y },
            Some(VerticalLines::FromLeft) => taffy::Point { x: y, y: x },
            Some(VerticalLines::FromRight) => taffy::Point {
                x: y,
                y: layout.final_layout(self.id).content_box_width() - x,
            },
        }
    }

    fn physical_unrounded_layout(&self, layout: &crate::LayoutTable, node: &Node) -> taffy::Layout {
        let vertical_placer = layout
            .containing_block(node.id)
            .is_some_and(|parent| layout.layout_data(parent).writing_mode.is_vertical());
        if vertical_placer {
            *layout.final_layout(node.id)
        } else {
            *layout.unrounded_layout(node.id)
        }
    }

    fn offset_top_left(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> crate::util::Point<f32> {
        let mut x = 0.0;
        let mut y = 0.0;
        let mut current = self;
        let static_element = self.is_statically_positioned(styles);

        if let Some(fragments) = self.inline_fragments(tree, styles, layout_table) {
            if let Some(first) = fragments.first() {
                x += first.border_box.left;
                y += first.border_box.top;
            }
            let Some(inline_root) = self.inline_root_ancestor(tree, layout_table) else {
                return crate::util::Point { x, y };
            };
            if inline_root.is_offset_parent(styles, static_element, false)
                && !inline_root.is_static_body(styles)
            {
                let border = self
                    .physical_unrounded_layout(layout_table, inline_root)
                    .border;
                return crate::util::Point {
                    x: x - border.left,
                    y: y - border.top,
                };
            }
            current = inline_root;
        }

        loop {
            let layout = self.physical_unrounded_layout(layout_table, current);
            let sticky = layout_table.sticky().offset(current.id);
            x += layout.location.x + sticky.x;
            y += layout.location.y + sticky.y;

            let Some(parent_id) = layout_table.containing_block(current.id) else {
                break;
            };
            let parent = &tree[parent_id];
            if parent.is_offset_parent(styles, static_element, false)
                && !parent.is_static_body(styles)
            {
                let border = self.physical_unrounded_layout(layout_table, parent).border;
                let (mut border_x, mut border_y) = (border.left, border.top);
                if let Some((grid_offset, _)) = layout_table.table_wrapper(parent.id) {
                    x += grid_offset.x;
                    y += grid_offset.y;
                    border_x = 0.0;
                    border_y = 0.0;
                }
                x -= border_x;
                y -= border_y;
                break;
            }
            current = parent;
        }
        crate::util::Point { x, y }
    }

    fn client_width(&self, layout_table: &crate::LayoutTable) -> f32 {
        let layout = layout_table.final_layout(self.id);
        layout.size.width - layout.border.left - layout.border.right - layout.scrollbar_size.width
    }

    fn client_height(&self, layout_table: &crate::LayoutTable) -> f32 {
        let layout = layout_table.final_layout(self.id);
        layout.size.height - layout.border.top - layout.border.bottom - layout.scrollbar_size.height
    }

    fn scroll_width(&self, styles: &StyleTable, layout_table: &crate::LayoutTable) -> f32 {
        self.cssom_scroll_size(styles, layout_table).width
    }

    fn scroll_height(&self, styles: &StyleTable, layout_table: &crate::LayoutTable) -> f32 {
        self.cssom_scroll_size(styles, layout_table).height
    }

    fn cssom_scroll_size(
        &self,
        styles: &StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> taffy::Size<f32> {
        let layout = layout_table.final_layout(self.id);
        if !styles.has_primary_styles(self.id) {
            return taffy::Size {
                width: self.client_width(layout_table) + layout.scroll_width(),
                height: self.client_height(layout_table) + layout.scroll_height(),
            };
        }
        let overflow = taffy::CoreStyle::overflow(&self.layout_style(styles, layout_table));
        if overflow.x.is_scroll_container() || overflow.y.is_scroll_container() {
            return taffy::Size {
                width: self.client_width(layout_table) + layout.scroll_width(),
                height: self.client_height(layout_table) + layout.scroll_height(),
            };
        }

        let mut inline = false;
        let mut block = false;
        let mut vertical = false;
        if let Some(style) = styles.primary_styles(self.id) {
            let wm = style.writing_mode;
            inline = wm.direction().is_rtl();
            block = wm.block_left_is_end();
            vertical = wm.swaps_axes();
            if self.display_style(styles).is_some_and(is_flex_container) {
                let main_axis = main_axis(&style);
                let row = matches!(main_axis, FlexDirection::Row | FlexDirection::RowReverse);
                let reverse = matches!(
                    main_axis,
                    FlexDirection::RowReverse | FlexDirection::ColumnReverse
                );
                let wrap_reverse = line_wrapping(&style)
                    .contains(servo_style::values::computed::FlexWrap::WRAP_REVERSE);
                inline ^= if row { reverse } else { wrap_reverse };
                block ^= if row { wrap_reverse } else { reverse };
            }
        }
        let (reverse_x, reverse_y) = if vertical {
            (block, inline)
        } else {
            (inline, block)
        };
        let overflow = layout.scrollable_overflow_rect;
        taffy::Size {
            width: if reverse_x {
                self.client_width(layout_table) - overflow.left()
            } else {
                self.client_width(layout_table).max(overflow.right())
            },
            height: if reverse_y {
                self.client_height(layout_table) - overflow.top()
            } else {
                self.client_height(layout_table).max(overflow.bottom())
            },
        }
    }

    fn scroll_range(
        &self,
        layout_table: &crate::LayoutTable,
    ) -> (crate::Point<f64>, crate::Point<f64>) {
        let layout = layout_table.final_layout(self.id);
        let reversed = layout.scrollable_overflow_rect.is_reversed();
        let width = f64::from(layout.scroll_width());
        let height = f64::from(layout.scroll_height());
        (
            crate::Point {
                x: if reversed.x { -width } else { 0.0 },
                y: if reversed.y { -height } else { 0.0 },
            },
            crate::Point {
                x: if reversed.x { 0.0 } else { width },
                y: if reversed.y { 0.0 } else { height },
            },
        )
    }

    fn has_boxes(&self, tree: &NodeTree, styles: &StyleTable) -> bool {
        if !self.flags.is_in_document() {
            return false;
        }
        // https://drafts.csswg.org/css-scoping-1/#flat-tree — light-DOM nodes not assigned to a slot of a shadow host are not in the flat tree and generate no boxes.
        // https://html.spec.whatwg.org/multipage/rendering.html#replaced-elements — fallback descendants of <canvas> generate no CSS boxes.
        let mut ancestor = self;
        while let Some(dom_parent_id) = ancestor.parent {
            let dom_parent = &tree[dom_parent_id];
            if let Some(elem) = dom_parent.element_data() {
                if elem.shadow_root().is_some() && ancestor.assigned_slot_id(tree).is_none() {
                    return false;
                }
                if elem.name.local == local_name!("canvas") {
                    return false;
                }
            }
            let Some(flat_parent_id) = ancestor.flat_parent(tree) else {
                return false;
            };
            ancestor = &tree[flat_parent_id];
            // https://drafts.csswg.org/css-display-4/#valdef-display-none
            if ancestor
                .display_style(styles)
                .is_some_and(|display| display.is_none())
            {
                return false;
            }
        }
        let mut node = self;
        loop {
            if let Some(display) = node.display_style(styles) {
                return !matches!(
                    display.inside(),
                    servo_style::values::specified::box_::DisplayInside::None
                        | servo_style::values::specified::box_::DisplayInside::Contents
                );
            }
            let Some(parent) = node.flat_parent(tree) else {
                return false;
            };
            node = &tree[parent];
        }
    }
}
