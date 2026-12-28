use crate::LayoutNodeExt;
use crate::stylo_taffy::CopyStyleGetters;
use dom::NodeId;
use markup5ever::local_name;
use parley::{FloatedBox, FontContext, InlineBox, LayoutContext, WhiteSpaceCollapse};
use servo_style::{
    computed_values::position::T as PositionProperty,
    values::computed::Contain,
    values::{
        computed::{Display, Float},
        specified::box_::{DisplayInside, DisplayOutside},
    },
};

use crate::parley_web::{CaseTransform, InlineBuilder, InlineBuilderScratch};
use crate::{
    NodeData,
    layout::list::BULLET_FONT_FAMILY,
    layout::replaced::is_replaced_box,
    node::{
        EmptyInline, InlineLayoutBox, InlineLayoutBoxKind, ListItemLayout, ListItemLayoutPosition,
        Marker, RelativeInline, TextBrush, TextLayout,
    },
    text::parley::stylo_to_parley,
};

type Builder<'a> = InlineBuilder<'a, TextBrush>;

pub(crate) struct InlineBuildInputs<'a> {
    pub(crate) nodes: &'a crate::NodeTree,
    pub(crate) styles: &'a crate::StyleTable,
    pub(crate) layout: &'a crate::LayoutTable,
    pub(crate) scale: f32,
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
pub(crate) fn build_inline_layout_into(
    inputs: InlineBuildInputs<'_>,
    layout_ctx: &mut LayoutContext<TextBrush>,
    font_ctx: &mut FontContext,
    inline_scratch: &mut InlineBuilderScratch,
    text_layout: &mut TextLayout,
    inline_context_root_node_id: NodeId,
) {
    let InlineBuildInputs {
        nodes,
        styles,
        layout,
        scale,
    } = inputs;
    let root_node = &nodes[inline_context_root_node_id];
    let root_node_style = styles
        .primary_styles(inline_context_root_node_id)
        .or_else(|| {
            root_node
                .parent
                .and_then(|parent_id| styles.primary_styles(parent_id))
        });

    let parley_style = root_node_style.as_ref().map_or_else(
        || parley::TextStyle {
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            ..Default::default()
        },
        |s| stylo_to_parley::style(inline_context_root_node_id, s),
    );

    let text_transform = root_node_style
        .as_deref()
        .map_or(CaseTransform::NONE, |s| stylo_to_parley::case_transform(s));

    // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
    let drop_down = root_node
        .element_data()
        .is_some_and(crate::node::ElementData::is_drop_down_box);
    // https://drafts.csswg.org/css-contain-2/#containment-size
    let contains_size = root_node_style.as_deref().is_some_and(|style| {
        style
            .clone_contain()
            .intersects(Contain::SIZE | Contain::INLINE_SIZE)
    });
    text_layout.labels_width = drop_down.then(|| {
        let mut style = parley_style.clone();
        style.white_space_collapse = WhiteSpaceCollapse::Preserve;
        style.text_wrap_mode = parley::TextWrapMode::NoWrap;
        let mut builder = InlineBuilder::new(
            layout_ctx.style_run_builder(font_ctx, scale, true),
            inline_scratch,
            style,
            text_transform.clone(),
            String::new(),
        );
        builder.push_text(
            inline_context_root_node_id.as_u64(),
            &if contains_size {
                String::new()
            } else {
                select_labels(nodes, root_node).join("\n")
            },
        );
        let mut layout = parley::Layout::new();
        builder.build_into(&mut layout);
        layout.calculate_content_widths().max
    });
    let mut parley_style = parley_style;
    if drop_down {
        parley_style.text_wrap_mode = parley::TextWrapMode::NoWrap;
    }

    let runs = layout_ctx.style_run_builder(font_ctx, scale, true);
    let mut builder = InlineBuilder::new(
        runs,
        inline_scratch,
        parley_style,
        text_transform,
        std::mem::take(&mut text_layout.text),
    );
    if let Some(style) = root_node_style.as_deref() {
        builder.set_base_direction(stylo_to_parley::base_direction(
            style.clone_direction(),
            style.clone_unicode_bidi(),
        ));
    }

    if let Some(ListItemLayout {
        marker,
        position: ListItemLayoutPosition::Inside,
        ..
    }) = layout.list_item_data(inline_context_root_node_id)
    {
        let marker_id = inline_context_root_node_id.as_u64();
        match marker {
            Marker::Char(char) => {
                builder.push_modified_span(
                    [parley::StyleProperty::FontFamily(BULLET_FONT_FAMILY.into())],
                    CaseTransform::NONE,
                );
                builder.push_generated_text(marker_id, &format!("{char} "));
                builder.pop_span();
            }
            Marker::String(str) => builder.push_generated_text(marker_id, str),
        }
    }
    builder.push_word_boundary();
    text_layout.boxes.clear();
    text_layout.empty_inlines.clear();
    text_layout.relative_inlines.clear();

    // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
    if let Some(text) = drop_down_select_shown_text(nodes, inline_context_root_node_id)
        .or_else(|| option_shown_text(nodes, inline_context_root_node_id))
    {
        if !text.is_empty() {
            builder.push_text(inline_context_root_node_id.as_u64(), &text);
        } else if drop_down {
            builder.push_text(inline_context_root_node_id.as_u64(), "\u{200B}");
        }
        let (text, offset_map) = builder.build_into(&mut text_layout.layout);
        text_layout.text = text;
        text_layout.offset_map = offset_map;
        return;
    }

    build_inline_children(&mut builder, text_layout, nodes, styles, root_node);

    let (text, offset_map) = builder.build_into(&mut text_layout.layout);
    text_layout.text = text;
    text_layout.offset_map = offset_map;
    return;

    #[expect(
        clippy::items_after_statements,
        reason = "local helper item scoped near its CSS calculation"
    )]
    fn build_inline_children(
        builder: &mut Builder,
        text_layout: &mut TextLayout,
        nodes: &crate::NodeTree,
        styles: &crate::StyleTable,
        node: &crate::Node,
    ) {
        if let Some(before_id) = styles.before(node.id) {
            build_inline_layout_recursive(builder, text_layout, nodes, styles, before_id);
        }
        for child_id in node.flat_children(nodes) {
            build_inline_layout_recursive(builder, text_layout, nodes, styles, child_id);
        }
        if let Some(after_id) = styles.after(node.id) {
            build_inline_layout_recursive(builder, text_layout, nodes, styles, after_id);
        }
    }

    #[expect(
        clippy::items_after_statements,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn build_inline_layout_recursive(
        builder: &mut Builder,
        text_layout: &mut TextLayout,
        nodes: &crate::NodeTree,
        styles: &crate::StyleTable,
        node_id: NodeId,
    ) {
        let node = &nodes[node_id];

        let style = styles.primary_styles(node_id);
        let style = style.as_ref();

        let text_transform =
            style.map_or(CaseTransform::NONE, |s| stylo_to_parley::case_transform(s));

        match &node.data {
            NodeData::Element(_) | NodeData::AnonymousBlock(_) => {
                let element_data = node.element_data().unwrap();
                if *element_data.name.local == *"input"
                    && let Some("hidden") = element_data.attr(local_name!("type"))
                {
                    return;
                }

                let display = node.display_style(styles).unwrap_or(Display::inline());
                let tag_name = &element_data.name.local;
                match (display.outside(), display.inside()) {
                    (DisplayOutside::None, DisplayInside::None) => {}
                    (DisplayOutside::None, DisplayInside::Contents) => {
                        let properties = style.map(|s| {
                            [
                                parley::StyleProperty::WhiteSpaceCollapse(
                                    stylo_to_parley::white_space_collapse(
                                        s.clone_white_space_collapse(),
                                    ),
                                ),
                                parley::StyleProperty::TextWrapMode(
                                    stylo_to_parley::text_wrap_mode(s.clone_text_wrap_mode()),
                                ),
                                parley::StyleProperty::CollapsedSpace(
                                    stylo_to_parley::collapsed_space(s.clone_text_transform()),
                                ),
                            ]
                        });
                        builder
                            .push_modified_span(properties.into_iter().flatten(), text_transform);
                        build_inline_children(builder, text_layout, nodes, styles, node);
                        builder.pop_span();
                    }
                    (DisplayOutside::Inline, DisplayInside::Flow)
                        if !is_replaced_box(element_data) =>
                    {
                        let text_index = builder.text().len();
                        if *tag_name == local_name!("br") {
                            builder.push_line_break(node_id.as_u64());
                            text_layout.empty_inlines.push(EmptyInline {
                                node_id,
                                text_index,
                                follows_pending_space: false,
                                holds_collapsed_space: false,
                            });
                            return;
                        }
                        if style.is_some_and(|s| {
                            matches!(
                                s.clone_position(),
                                PositionProperty::Relative | PositionProperty::Sticky
                            )
                        }) {
                            text_layout.relative_inlines.push(RelativeInline {
                                node_id,
                                offset: taffy::Point::ZERO,
                            });
                        }
                        let follows_pending_space = builder.has_pending_whitespace();
                        if styles.before(node_id).is_some()
                            || !node.flat_children(nodes).is_empty()
                            || styles.after(node_id).is_some()
                        {
                            let style = style.map_or_else(
                                || parley::TextStyle {
                                    white_space_collapse: WhiteSpaceCollapse::Collapse,
                                    ..Default::default()
                                },
                                |s| stylo_to_parley::style(node.id, s),
                            );
                            builder.push_span(style, text_transform);
                            build_inline_children(builder, text_layout, nodes, styles, node);
                            builder.pop_span();
                        }
                        if builder.text().len() == text_index {
                            text_layout.empty_inlines.push(EmptyInline {
                                node_id,
                                text_index,
                                follows_pending_space,
                                holds_collapsed_space: has_text(nodes, styles, node),
                            });
                        }
                    }
                    (_, _) => {
                        let id = node_id.as_u64();
                        let position =
                            style.map_or(PositionProperty::Static, |s| s.clone_position());
                        let float = style.map_or(Float::None, |s| s.clone_float());
                        let (kind, text_index) = if position.is_absolutely_positioned() {
                            (
                                InlineLayoutBoxKind::Absolute,
                                builder.push_out_of_flow_box(id),
                            )
                        } else if float.is_floating() {
                            let floated_box = FloatedBox { id, index: 0 };
                            (
                                InlineLayoutBoxKind::Floated,
                                builder.push_floated_box(id, floated_box),
                            )
                        } else {
                            let inline_box = InlineBox {
                                id,
                                index: 0,
                                width: 0.0,
                                height: 0.0,
                                baseline: None,
                                vertical_align: style
                                    .map_or_default(|s| stylo_to_parley::vertical_align(s)),
                            };
                            (
                                InlineLayoutBoxKind::Inline,
                                builder.push_inline_box(id, inline_box),
                            )
                        };
                        text_layout.boxes.push(InlineLayoutBox {
                            node_id,
                            text_index,
                            kind,
                        });
                    }
                }
            }
            NodeData::Text(data) => {
                push_text_node(builder, styles, node, data.content.as_lossy_str());
            }
            NodeData::CDataSection { contents } => {
                push_text_node(builder, styles, node, contents.as_lossy_str());
            }
            NodeData::Comment { .. }
            | NodeData::Doctype { .. }
            | NodeData::ProcessingInstruction { .. }
            | NodeData::Fragment { .. }
            | NodeData::ShadowRoot { .. } => {}
            NodeData::Document(_) => unreachable!(),
        }
    }
}

// https://www.unicode.org/versions/Unicode17.0.0/core-spec/chapter-23/#G19184
const fn is_private_use(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
}

fn push_text_node(
    builder: &mut Builder,
    styles: &crate::StyleTable,
    node: &crate::Node,
    text: &str,
) {
    let id = node.id.as_u64();
    let style = node.parent.and_then(|parent| styles.primary_styles(parent));
    let named = style
        .as_deref()
        .filter(|_| text.contains(is_private_use))
        .and_then(|style| stylo_to_parley::named_font_families(style));
    let (Some(style), Some(named)) = (style.as_deref(), named) else {
        builder.push_text(id, text);
        return;
    };
    // https://drafts.csswg.org/css-fonts-4/#char-handling-issues — a private-use character only matches the families the list names
    let transform = stylo_to_parley::case_transform(style);
    for run in text.split_inclusive(is_private_use) {
        let split = run
            .char_indices()
            .next_back()
            .filter(|(_, c)| is_private_use(*c))
            .map_or(run.len(), |(at, _)| at);
        let (before, private_use) = run.split_at(split);
        if !before.is_empty() {
            builder.push_text(id, before);
        }
        if !private_use.is_empty() {
            builder.push_modified_span(
                [parley::StyleProperty::FontFamily(named.clone())],
                transform.clone(),
            );
            builder.push_text(id, private_use);
            builder.pop_span();
        }
    }
}

fn has_text(nodes: &crate::NodeTree, styles: &crate::StyleTable, node: &crate::Node) -> bool {
    node.flat_children(nodes).any(|child_id| {
        let child = &nodes[child_id];
        match &child.data {
            NodeData::Text(data) => !data.content.is_empty(),
            NodeData::Element(_) => {
                child.display_style(styles).is_some_and(|d| !d.is_none())
                    && has_text(nodes, styles, child)
            }
            _ => false,
        }
    })
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
pub(crate) fn drop_down_select_shown_text(
    nodes: &crate::NodeTree,
    select_id: NodeId,
) -> Option<String> {
    let select = &nodes[select_id];
    if !select.element_data()?.is_drop_down_box() {
        return None;
    }
    let mut stack: Vec<NodeId> = select.children_iter(nodes).rev().collect();
    while let Some(current) = stack.pop() {
        let node = &nodes[current];
        if node
            .element_data()
            .is_some_and(|element| element.name.local == local_name!("selectedcontent"))
        {
            return None;
        }
        stack.extend(node.children_iter(nodes).rev());
    }
    stack = select.children_iter(nodes).rev().collect();
    while let Some(current) = stack.pop() {
        let node = &nodes[current];
        if node
            .element_data()
            .is_none_or(|element| element.name.local != local_name!("option"))
        {
            stack.extend(node.children_iter(nodes).rev());
            continue;
        }
        if node
            .element_data()
            .is_some_and(dom::ElementData::selectedness)
        {
            return Some(option_label(nodes, node));
        }
    }
    Some(String::new())
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
fn select_labels(nodes: &crate::NodeTree, select: &crate::Node) -> Vec<String> {
    let mut labels = Vec::new();
    let mut stack: Vec<(NodeId, bool)> = select
        .children_iter(nodes)
        .rev()
        .map(|child| (child, false))
        .collect();
    while let Some((current, grouped)) = stack.pop() {
        let node = &nodes[current];
        let Some(element) = node.element_data() else {
            continue;
        };
        if element.name.local == local_name!("option") {
            let indent = if grouped { "    " } else { "" };
            labels.push(format!("{indent}{}", option_label(nodes, node)));
            continue;
        }
        let is_group = element.name.local == local_name!("optgroup");
        if is_group && let Some(label) = element.attr(local_name!("label")) {
            labels.push(label.to_owned());
        }
        stack.extend(
            node.children_iter(nodes)
                .rev()
                .map(|child| (child, grouped || is_group)),
        );
    }
    for label in &mut labels {
        *label = label.replace(['\r', '\n'], " ");
    }
    labels
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
pub(crate) fn option_shown_text(nodes: &crate::NodeTree, option_id: NodeId) -> Option<String> {
    let option = &nodes[option_id];
    let element = option.element_data()?;
    if element.name.local != local_name!("option") {
        return None;
    }
    Some(option_label(nodes, option))
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-label
// https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-text
// https://infra.spec.whatwg.org/#strip-and-collapse-ascii-whitespace
fn option_label(nodes: &crate::NodeTree, node: &crate::node::Node) -> String {
    if let Some(label) = node
        .element_data()
        .and_then(|element| element.attr(local_name!("label")))
        .filter(|label| !label.is_empty())
    {
        return label.to_owned();
    }
    let mut raw = String::new();
    collect_option_text(nodes, node, &mut raw);
    let mut collapsed = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if matches!(ch, '\t' | '\n' | '\x0C' | '\r' | ' ') {
            if !collapsed.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                collapsed.push(' ');
                pending_space = false;
            }
            collapsed.push(ch);
        }
    }
    collapsed
}

fn collect_option_text(nodes: &crate::NodeTree, node: &crate::node::Node, out: &mut String) {
    for child_id in node.children_iter(nodes) {
        let child = &nodes[child_id];
        match &child.data {
            NodeData::Text(text) => out.push_str(text.content.as_lossy_str()),
            NodeData::Element(el) if el.name.local != local_name!("script") => {
                collect_option_text(nodes, child, out);
            }
            _ => {}
        }
    }
}
