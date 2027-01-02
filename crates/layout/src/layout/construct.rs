use crate::stylo_taffy::CopyStyleGetters;
use crate::{LayoutNodeExt, SerializeNodeExt};
use core::str;
use dom::NodeId;
use std::rc::Rc;
use style::StyledNodeExt;

use markup5ever::{QualName, local_name, ns};
use parley::StyleProperty;
use servo_style::{
    computed_values::position::T as PositionProperty,
    data::ElementData as StyloElementData,
    shared_lock::StylesheetGuards,
    values::{
        computed::{Content, ContentItem, Display, Float},
        specified::box_::{DisplayInside, DisplayOutside},
    },
};
use thin_vec::ThinVec;

use crate::stylo_driver::StyleNode;

use crate::{
    DocMut, DocRef, ElementData, Node, NodeData,
    layout::damage::{
        CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC, sort_layout_children_by_order,
    },
    node::{LayoutData, NodeFlags, NodeKind, SpecialElementData, TextInputData, TextLayout},
    qual_name,
    text::parley::stylo_to_parley,
};

use super::{
    damage::ALL_DAMAGE,
    inline::{drop_down_select_shown_text, option_shown_text},
    list::collect_list_item_children,
    table::build_table_context,
};

const DUMMY_NAME: QualName = qual_name!("div", html);

#[derive(Clone)]
pub(crate) struct ConstructionTask {
    pub(crate) node_id: NodeId,
    pub(crate) data: ConstructionTaskData,
}

pub(crate) struct ConstructionTaskResult {
    pub(crate) node_id: NodeId,
    pub(crate) data: ConstructionTaskResultData,
}

#[derive(Clone)]
pub(crate) enum ConstructionTaskData {
    InlineLayout(Box<TextLayout>),
}

pub(crate) enum ConstructionTaskResultData {
    InlineLayout(Box<TextLayout>),
}

#[derive(Default)]
pub(crate) struct LayoutChildren {
    pub(crate) children: ThinVec<NodeId>,
    pub(crate) anonymous_block_id: Option<NodeId>,
    pub(crate) anonymous_blocks: ThinVec<NodeId>,
}

impl LayoutChildren {
    fn push(&mut self, child_id: NodeId, doc: &mut DocMut<'_>) {
        self.maybe_push_anon_block(doc);
        self.children.push(child_id);
    }

    fn extend(&mut self, slice: &[NodeId], doc: &mut DocMut<'_>) {
        self.maybe_push_anon_block(doc);
        self.children.extend_from_slice(slice);
    }

    fn maybe_push_anon_block(&mut self, doc: &mut DocMut<'_>) {
        fn block_is_only_whitespace(doc: DocRef<'_>, node_id: NodeId) -> bool {
            for child_id in doc.nodes.children(node_id) {
                let child = &doc.nodes[child_id];
                if !child.is_collapsible_whitespace_node(doc.nodes, &doc.styles) {
                    return false;
                }
            }

            true
        }

        if let Some(anon_id) = self.anonymous_block_id
            && block_is_only_whitespace(doc.as_ref(), anon_id)
        {
            if let Some(pos) = self.children.iter().rposition(|id| *id == anon_id) {
                self.children.remove(pos);
            }
            self.anonymous_blocks.retain(|id| *id != anon_id);
            doc.remove_node_from_tree(anon_id);
        }

        self.anonymous_block_id = None;
    }

    fn push_wrapped(&mut self, container_node_id: NodeId, child_id: NodeId, doc: &mut DocMut<'_>) {
        if self.anonymous_block_id.is_none() {
            self.create_anonymous_block(container_node_id, doc);
        }
        doc.nodes[self.anonymous_block_id.unwrap()]
            .anon_children_mut()
            .push(child_id);
    }

    fn create_anonymous_block(&mut self, container_node_id: NodeId, doc: &mut DocMut<'_>) {
        let node_id = create_anonymous_block_node(doc, container_node_id, container_node_id);
        self.children.push(node_id);
        self.anonymous_block_id = Some(node_id);
        self.anonymous_blocks.push(node_id);
    }
}

pub(crate) fn create_anonymous_block_node(
    doc: &mut DocMut<'_>,
    container_node_id: NodeId,
    style_parent_id: NodeId,
) -> NodeId {
    use servo_style::selector_parser::PseudoElement;

    const NAME: QualName = QualName {
        prefix: None,
        ns: ns!(html),
        local: local_name!("div"),
    };
    let node_id = doc.create_node(NodeData::AnonymousBlock(Box::new(
        crate::node::AnonymousBlockData::new(ElementData::new(NAME, Vec::new())),
    )));

    let base = &mut *doc.doc;
    let parent_style = base
        .styles
        .primary_styles(style_parent_id)
        .or_else(|| base.styles.primary_styles(container_node_id))
        .unwrap();
    let read_guard = base.guard.read();
    let guards = StylesheetGuards::same(&read_guard);
    let style = base.stylist.style_for_anonymous::<StyleNode>(
        &guards,
        &PseudoElement::ServoAnonymousBox,
        &parent_style,
    );
    let mut stylo_element_data = StyloElementData {
        damage: ALL_DAMAGE,
        ..Default::default()
    };
    drop(parent_style);
    drop(read_guard);

    stylo_element_data.styles.primary = Some(style);
    stylo_element_data.set_restyled();

    *base
        .styles
        .ensure(node_id)
        .stylo_element_data
        .ensure_init_mut() = stylo_element_data;

    if doc.nodes[container_node_id]
        .flags
        .contains(NodeFlags::IS_IN_DOCUMENT)
    {
        doc.nodes[node_id].flags.insert(NodeFlags::IS_IN_DOCUMENT);
    }
    doc.nodes[node_id].parent = Some(container_node_id);
    doc.layout
        .set_layout_parent(node_id, Some(container_node_id));

    node_id
}

fn push_children_and_pseudos(
    layout_children: &mut ThinVec<NodeId>,
    tree: &crate::NodeTree,
    styles: &crate::StyleTable,
    node: &Node,
) {
    if let Some(before) = styles.before(node.id) {
        layout_children.push(before);
    }
    layout_children.extend(node.flat_children(tree).filter(|child_id| {
        let child_node = &tree[*child_id];
        child_node.data.kind() != NodeKind::Comment && !child_node.is_unstyled_element(styles)
    }));
    if let Some(after) = styles.after(node.id) {
        layout_children.push(after);
    }
}

#[derive(Copy, Clone)]
struct WrapContext {
    container_node_id: NodeId,
    needs_wrap: fn(&Node, DisplayOutside, bool) -> bool,
}

fn block_item_needs_wrap(child: &Node, display_outside: DisplayOutside, _open: bool) -> bool {
    child.data.kind() == NodeKind::Text || display_outside == DisplayOutside::Inline
}

fn text_item_needs_wrap(child: &Node, _display_outside: DisplayOutside, open: bool) -> bool {
    child.data.kind() == NodeKind::Text
        || (open && child.data.is_element_with_tag_name(&local_name!("br")))
}

fn clear_stale_layout_box(doc: &mut DocMut<'_>, node_id: NodeId) {
    doc.layout.take_layout_children(node_id);
    let old_anon = doc.layout.take_anonymous_blocks(node_id);
    for anon_id in old_anon {
        doc.deallocate_anonymous_block(anon_id);
    }
}

fn discard_layout_box(doc: &mut DocMut<'_>, node_id: NodeId) {
    clear_stale_layout_box(doc, node_id);
    doc.nodes[node_id].flags.reset_construction_flags();
    doc.layout.set_layout_parent(node_id, None);
    doc.layout.set_oof_containing_block(node_id, None);
    if let Some(slot) = doc.layout.get_mut(node_id) {
        if let Some(layout) = slot.layout_data.as_deref_mut() {
            *layout = LayoutData::new();
        }
        slot.inline_layout_data = None;
        slot.table_root = None;
    }
}

fn push_hoisted_child(
    doc: &mut DocMut<'_>,
    child_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    let child = &doc.nodes[child_id];
    let child_display = child
        .display_style(&doc.styles)
        .unwrap_or(Display::inline());
    if matches!(child_display.inside(), DisplayInside::Contents) {
        clear_stale_layout_box(doc, child_id);
        collect_layout_children_with_wrap(doc, child_id, out, wrap);
        return;
    }
    if let Some(wrap_ctx) = wrap {
        let display_outside = if child.is_or_contains_block(doc.nodes, &doc.styles) {
            DisplayOutside::Block
        } else {
            child_display.outside()
        };
        if (wrap_ctx.needs_wrap)(child, display_outside, out.anonymous_block_id.is_some()) {
            out.push_wrapped(wrap_ctx.container_node_id, child_id, doc);
            return;
        }
    }
    out.push(child_id, doc);
}

fn push_hoisted_children_and_pseudos(
    doc: &mut DocMut<'_>,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    if let Some(before) = doc.styles.before(container_node_id) {
        push_hoisted_child(doc, before, out, wrap);
    }
    let children = doc.nodes[container_node_id]
        .flat_children(doc.nodes)
        .into_vec();
    for child_id in children {
        let child = &doc.nodes[child_id];
        if child.data.kind() == NodeKind::Comment
            || child.is_unstyled_element(&doc.styles)
            || child.is_collapsible_whitespace_node(doc.nodes, &doc.styles)
        {
            continue;
        }
        push_hoisted_child(doc, child_id, out, wrap);
    }
    if let Some(after) = doc.styles.after(container_node_id) {
        push_hoisted_child(doc, after, out, wrap);
    }
}

fn push_non_whitespace_children_and_pseudos(
    layout_children: &mut ThinVec<NodeId>,
    tree: &crate::NodeTree,
    styles: &crate::StyleTable,
    node: &Node,
) {
    if let Some(before) = styles.before(node.id) {
        layout_children.push(before);
    }
    layout_children.extend(node.flat_children(tree).filter(|child_id| {
        let child_node = &tree[*child_id];
        !child_node.is_whitespace_node()
            && child_node.data.kind() != NodeKind::Comment
            && !child_node.is_unstyled_element(styles)
    }));
    if let Some(after) = styles.after(node.id) {
        layout_children.push(after);
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "CSS layout/paint state flags"
)]
struct FlowClassification {
    all_block: bool,
    all_inline: bool,
    all_out_of_flow: bool,
    has_contents: bool,
    has_inline_level: bool,
}

impl Default for FlowClassification {
    fn default() -> Self {
        Self {
            all_block: true,
            all_inline: true,
            all_out_of_flow: true,
            has_contents: false,
            has_inline_level: false,
        }
    }
}

#[expect(
    clippy::needless_continue,
    reason = "explicit loop branch control flow"
)]
fn classify_flow_children(
    doc: DocRef<'_>,
    container_node_id: NodeId,
    classification: &mut FlowClassification,
) {
    let node = &doc.nodes[container_node_id];
    let pseudo_ids = doc
        .styles
        .before(container_node_id)
        .into_iter()
        .chain(doc.styles.after(container_node_id));
    let flat_children = node.flat_children(doc.nodes);
    let child_ids = flat_children.chain(pseudo_ids);
    for child_id in child_ids {
        let child = &doc.nodes[child_id];

        if child.data.kind() == NodeKind::Comment {
            continue;
        }

        let style = doc.styles.primary_styles(child_id);
        let style = style.as_ref();
        let display = child
            .display_style(&doc.styles)
            .unwrap_or(Display::inline());
        if matches!(display.inside(), DisplayInside::Contents) {
            classification.has_contents = true;
            classify_flow_children(doc, child_id, classification);
        } else if matches!(display.inside(), DisplayInside::None) {
            continue;
        } else {
            let position = style.map_or(PositionProperty::Static, |s| s.clone_position());
            let float = style.map_or(Float::None, |s| s.clone_float());

            if child.is_collapsible_whitespace_node(doc.nodes, &doc.styles) {
                continue;
            }

            if matches!(display.outside(), DisplayOutside::None) {
                continue;
            }

            let is_in_flow = matches!(
                position,
                PositionProperty::Static | PositionProperty::Relative | PositionProperty::Sticky
            ) && matches!(float, Float::None);

            if !is_in_flow {
                continue;
            }

            classification.all_out_of_flow = false;
            match display.outside() {
                DisplayOutside::None => {}
                DisplayOutside::Block
                | DisplayOutside::TableCaption
                | DisplayOutside::InternalTable => classification.all_inline = false,
                DisplayOutside::Inline | DisplayOutside::InternalRuby => {
                    classification.all_block = false;

                    if child.is_or_contains_block(doc.nodes, &doc.styles) {
                        classification.all_inline = false;
                    } else {
                        classification.has_inline_level = true;
                    }
                }
            }
        }
    }
}

pub(crate) fn collect_layout_children(
    doc: &mut DocMut<'_>,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
) {
    collect_layout_children_with_wrap(doc, container_node_id, out, None);
}

#[expect(
    clippy::too_many_lines,
    reason = "multi-branch CSS layout/paint algorithm"
)]
fn collect_layout_children_with_wrap(
    doc: &mut DocMut<'_>,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    if let Some(display) = doc.nodes[container_node_id].display_style(&doc.styles) {
        if display.is_none() {
            doc.iter_subtree_mut(container_node_id, |id, doc| doc.reset_node_scroll_state(id));
        } else if matches!(display.inside(), DisplayInside::Contents) {
            doc.reset_node_scroll_state(container_node_id);
        }
        doc.layout
            .set_display_constructed_as(container_node_id, display);
    }

    doc.nodes[container_node_id]
        .flags
        .reset_construction_flags();
    doc.layout.set_inline_layout_data(container_node_id, None);
    doc.layout.set_table_root(container_node_id, None);

    flush_pseudo_elements(doc, container_node_id);

    if let Some(el) = doc.nodes[container_node_id].data.downcast_element() {
        let tag_name = el.name.local.as_ref();
        if tag_name == "textarea" {
            create_text_editor(doc, container_node_id, true, false);
            return;
        } else if tag_name == "input" {
            let kind = el.input_type_keyword();
            if el.is_text_field() {
                create_text_editor(doc, container_node_id, false, kind == "password");
                return;
            } else if matches!(kind.as_str(), "checkbox" | "radio") {
                create_checkbox_input(doc, container_node_id);
                return;
            }
        }

        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
        if el.represents_object_image() {
            doc.iter_subtree_mut(container_node_id, |id: NodeId, doc: &mut DocMut<'_>| {
                if id != container_node_id {
                    discard_layout_box(doc, id);
                }
                doc.styles
                    .remove_damage(id, CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            });
            return;
        }

        if matches!(tag_name, "svg") {
            let outer_html = doc
                .get_node(container_node_id)
                .unwrap()
                .svg_source(doc.nodes, &doc.styles);

            doc.iter_subtree_mut(container_node_id, |id: NodeId, doc: &mut DocMut<'_>| {
                doc.styles
                    .remove_damage(id, CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            });

            match crate::util::parse_svg(
                outer_html.as_bytes(),
                &doc.font_ctx,
                Some((&doc.url, &doc.image_cache)),
            ) {
                Ok(svg) => {
                    doc.layout
                        .set_image_data(container_node_id, crate::node::ImageData::Svg(svg));
                }
                Err(_err) => {}
            }
            return;
        }

        let (mut index, reversed) = if tag_name == "ol" {
            (
                el.attr_parsed(local_name!("start"))
                    .map_or(0, |start: usize| start - 1),
                el.attr_parsed(local_name!("reversed")).unwrap_or(false),
            )
        } else {
            (0, false)
        };
        collect_list_item_children(doc, &mut index, reversed, container_node_id);
    }

    {
        let node = &doc.nodes[container_node_id];
        if node.flat_children(doc.nodes).is_empty()
            && doc.styles.before(container_node_id).is_none()
            && doc.styles.after(container_node_id).is_none()
            && option_shown_text(doc.nodes, container_node_id)
                .as_deref()
                .is_none_or(str::is_empty)
            && drop_down_select_shown_text(doc.nodes, container_node_id).is_none()
        {
            return;
        }
    }

    let container_display = doc.nodes[container_node_id]
        .display_style(&doc.styles)
        .unwrap_or(match doc.nodes[container_node_id].data.kind() {
            NodeKind::AnonymousBlock => Display::Block,
            _ => Display::Inline,
        });

    match container_display.inside() {
        DisplayInside::None => {
            clear_stale_layout_box(doc, container_node_id);
        }
        DisplayInside::Contents => {
            doc.styles.remove_damage(
                container_node_id,
                CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC,
            );
            clear_stale_layout_box(doc, container_node_id);
            push_hoisted_children_and_pseudos(doc, container_node_id, out, wrap);
        }
        DisplayInside::Flex
        | DisplayInside::WebkitBox
        | DisplayInside::Grid
        | DisplayInside::GridLanes => {
            let container = &doc.nodes[container_node_id];
            let has_text_node_or_contents = container
                .flat_children(doc.nodes)
                .chain(doc.styles.before(container_node_id))
                .chain(doc.styles.after(container_node_id))
                .map(|child_id| &doc.nodes[child_id])
                .any(|child| {
                    let display = child
                        .display_style(&doc.styles)
                        .unwrap_or(Display::inline());
                    let node_kind = child.data.kind();
                    display.inside() == DisplayInside::Contents || node_kind == NodeKind::Text
                });

            if has_text_node_or_contents {
                collect_complex_layout_children(
                    doc,
                    container_node_id,
                    out,
                    ChildFlow::FlexOrGrid,
                    text_item_needs_wrap,
                );
            } else {
                push_non_whitespace_children_and_pseudos(
                    &mut out.children,
                    doc.nodes,
                    &doc.styles,
                    &doc.nodes[container_node_id],
                );
            }

            sort_layout_children_by_order(
                doc.nodes,
                &doc.styles,
                container_display,
                &mut out.children,
            );
        }

        DisplayInside::Table => {
            let (table_context, tlayout_children) =
                build_table_context(doc, container_node_id, &mut out.anonymous_blocks);
            let context = Rc::new(table_context);
            doc.nodes[container_node_id]
                .flags
                .insert(NodeFlags::IS_TABLE_ROOT);
            doc.layout.set_table_root(container_node_id, Some(context));
            if let Some(before) = doc.styles.before(container_node_id) {
                out.push(before, doc);
            }
            out.extend(&tlayout_children, doc);
            if let Some(after) = doc.styles.after(container_node_id) {
                out.push(after, doc);
            }
        }

        _ => {
            let mut classification = FlowClassification::default();
            classify_flow_children(doc.as_ref(), container_node_id, &mut classification);

            // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
            if drop_down_select_shown_text(doc.nodes, container_node_id).is_some()
                || option_shown_text(doc.nodes, container_node_id).is_some()
            {
                classification.all_inline = true;
                classification.all_block = false;
                classification.all_out_of_flow = false;
            }

            if doc.nodes[container_node_id]
                .display_style(&doc.styles)
                .is_some_and(|display| display.is_inline_flow())
                && !classification.all_inline
                && !classification.has_inline_level
            {
                doc.nodes[container_node_id]
                    .flags
                    .insert(NodeFlags::IS_INLINE_WITH_ONLY_BLOCK_CHILDREN);
            }

            if classification.all_out_of_flow {
                let wrap = Some(WrapContext {
                    container_node_id,
                    needs_wrap: text_item_needs_wrap,
                });
                return push_hoisted_children_and_pseudos(doc, container_node_id, out, wrap);
            }

            if classification.all_inline {
                if doc.nodes[container_node_id].element_data().is_some() {
                    let existing_layout = doc.layout.take_inline_layout_data(container_node_id);
                    let layout = existing_layout.unwrap_or_else(|| Box::new(TextLayout::new()));

                    doc.deferred_construction_nodes.push(ConstructionTask {
                        node_id: container_node_id,
                        data: ConstructionTaskData::InlineLayout(layout),
                    });
                    doc.nodes[container_node_id]
                        .flags
                        .insert(NodeFlags::IS_INLINE_ROOT);
                }

                find_inline_layout_embedded_boxes(doc, container_node_id, &mut out.children);
                return;
            }

            if classification.all_block && !classification.has_contents {
                return push_non_whitespace_children_and_pseudos(
                    &mut out.children,
                    doc.nodes,
                    &doc.styles,
                    &doc.nodes[container_node_id],
                );
            } else if classification.all_inline && !classification.has_contents {
                return push_children_and_pseudos(
                    &mut out.children,
                    doc.nodes,
                    &doc.styles,
                    &doc.nodes[container_node_id],
                );
            }

            collect_complex_layout_children(
                doc,
                container_node_id,
                out,
                ChildFlow::Block,
                block_item_needs_wrap,
            );
        }
    }
}

fn pe_content_text(style: &servo_style::properties::ComputedValues) -> Option<String> {
    match &style.get_counters().content {
        Content::Items(item_data) => {
            let items = &item_data.items[0..item_data.alt_start];
            let mut text = String::new();
            let mut has_string = false;
            for item in items {
                if let ContentItem::String(owned_str) = item {
                    text.push_str(owned_str);
                    has_string = true;
                }
            }
            has_string.then_some(text)
        }
        _ => None,
    }
}

#[expect(clippy::mut_mut, reason = "explicit mutable reference reborrow")]
#[expect(
    clippy::too_many_lines,
    reason = "flushes ::before and ::after pseudo-element boxes"
)]
fn flush_pseudo_elements(doc: &mut DocMut<'_>, node_id: NodeId) {
    let (before_style, after_style, before_node_id, after_node_id) = {
        let before_node_id = doc.styles.before(node_id);
        let after_node_id = doc.styles.after(node_id);

        let style_data = doc
            .styles
            .stylo_data(node_id)
            .and_then(style::StyloData::get);
        let before_style = style_data
            .as_ref()
            .and_then(|d| d.styles.pseudos.as_array()[1].clone());
        let after_style = style_data
            .as_ref()
            .and_then(|d| d.styles.pseudos.as_array()[0].clone());

        (before_style, after_style, before_node_id, after_node_id)
    };

    for (idx, pe_style, pe_node_id) in [
        (1, before_style, before_node_id),
        (0, after_style, after_node_id),
    ] {
        if let (Some(pe_node_id), None) = (pe_node_id, &pe_style) {
            doc.remove_and_drop_pe(pe_node_id);
            doc.styles.set_pe_by_index(node_id, idx, None);
            doc.insert_damage(node_id, ALL_DAMAGE);
        }

        if let (None, Some(pe_style)) = (pe_node_id, &pe_style) {
            let new_node_id = doc.create_node(NodeData::AnonymousBlock(Box::new(
                crate::node::AnonymousBlockData::new(ElementData::new(DUMMY_NAME, Vec::new())),
            )));
            doc.nodes[new_node_id].parent = Some(node_id);
            doc.layout.set_layout_parent(new_node_id, Some(node_id));
            if doc.nodes[node_id].flags.contains(NodeFlags::IS_IN_DOCUMENT) {
                doc.nodes[new_node_id]
                    .flags
                    .insert(NodeFlags::IS_IN_DOCUMENT);
            }

            if let Some(text) = pe_content_text(pe_style) {
                let text_node_id = doc.create_text_node(&text);
                doc.nodes[text_node_id].parent = Some(new_node_id);
                doc.nodes[new_node_id]
                    .anon_children_mut()
                    .push(text_node_id);
            }

            let mut element_data = StyloElementData::default();
            element_data.styles.primary = Some(pe_style.clone());
            element_data.set_restyled();
            element_data.damage = ALL_DAMAGE;
            let slot = doc.styles.ensure(new_node_id);
            slot.out_of_flow.store(
                crate::node::style_is_out_of_flow(pe_style),
                std::sync::atomic::Ordering::Relaxed,
            );
            *slot.stylo_element_data.ensure_init_mut() = element_data;

            doc.styles.set_pe_by_index(node_id, idx, Some(new_node_id));
            doc.insert_damage(node_id, ALL_DAMAGE);

            doc.pending_style_image_nodes.push(new_node_id);
        }

        if let (Some(pe_node_id), Some(pe_style)) = (pe_node_id, pe_style) {
            let new_text = pe_content_text(&pe_style);
            let existing_text_node_id = doc.nodes[pe_node_id]
                .first_child_id()
                .filter(|&child_id| doc.nodes[child_id].is_text_node());
            match (existing_text_node_id, new_text) {
                (Some(text_node_id), Some(new_text)) => {
                    let text_data = doc.nodes[text_node_id].text_data_mut().unwrap();
                    if text_data.content != new_text {
                        text_data.content = crate::DomString::from(new_text);
                        doc.insert_damage(node_id, ALL_DAMAGE);
                    }
                }
                (None, Some(new_text)) => {
                    let text_node_id = doc.create_text_node(&new_text);
                    doc.nodes[text_node_id].parent = Some(pe_node_id);
                    doc.nodes[pe_node_id].anon_children_mut().push(text_node_id);
                    doc.insert_damage(node_id, ALL_DAMAGE);
                }
                (Some(text_node_id), None) => {
                    doc.nodes[pe_node_id]
                        .anon_children_mut()
                        .retain(|&child_id| child_id != text_node_id);
                    doc.remove_node_from_tree(text_node_id);
                    doc.insert_damage(node_id, ALL_DAMAGE);
                }
                (None, None) => {}
            }

            let base = &mut *doc.doc;
            base.styles
                .set_out_of_flow(pe_node_id, crate::node::style_is_out_of_flow(&pe_style));
            let mut node_styles = base
                .styles
                .stylo_data_mut(pe_node_id)
                .and_then(style::StyloData::get_mut);
            let node_styles = &mut node_styles.as_mut().unwrap();
            node_styles.damage.insert(ALL_DAMAGE);
            let primary_styles = &mut node_styles.styles.primary;

            if !std::ptr::eq(
                &raw const **primary_styles.as_ref().unwrap(),
                &raw const *pe_style,
            ) {
                *primary_styles = Some(pe_style);
                node_styles.set_restyled();
                base.pending_style_image_nodes.push(pe_node_id);
            }
        }
    }
}

fn contents_holds_only_inlines(doc: DocRef<'_>, node_id: NodeId) -> bool {
    let mut classification = FlowClassification::default();
    classify_flow_children(doc, node_id, &mut classification);
    classification.all_inline && classification.has_inline_level
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildFlow {
    Block,
    FlexOrGrid,
}

fn iter_flat_children_and_pseudos_mut(
    doc: &mut DocMut<'_>,
    node_id: NodeId,
    mut cb: impl FnMut(NodeId, &mut DocMut<'_>),
) {
    if let Some(before_id) = doc.styles.before(node_id) {
        cb(before_id, doc);
    }
    let children = doc.nodes[node_id].flat_children(doc.nodes).into_vec();
    for child_id in children {
        cb(child_id, doc);
    }
    if let Some(after_id) = doc.styles.after(node_id) {
        cb(after_id, doc);
    }
}

fn collect_complex_layout_children(
    doc: &mut DocMut<'_>,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    child_flow: ChildFlow,
    needs_wrap: fn(&Node, DisplayOutside, bool) -> bool,
) {
    iter_flat_children_and_pseudos_mut(doc, container_node_id, |child_id, doc| {
        let child_node_kind = doc.nodes[child_id].data.kind();

        let contains_block = doc.nodes[child_id].is_or_contains_block(doc.nodes, &doc.styles);
        let child_display = &doc.nodes[child_id]
            .display_style(&doc.styles)
            .unwrap_or(Display::inline());
        let display_inside = child_display.inside();
        let display_outside = if contains_block {
            DisplayOutside::Block
        } else {
            child_display.outside()
        };

        let is_whitespace_node = doc.nodes[child_id].is_whitespace_node();

        if child_node_kind == NodeKind::Comment
            || doc.nodes[child_id].is_unstyled_element(&doc.styles)
            || (child_flow == ChildFlow::FlexOrGrid && is_whitespace_node)
        {
        } else if display_inside == DisplayInside::Contents {
            clear_stale_layout_box(doc, child_id);
            if child_flow == ChildFlow::Block && contents_holds_only_inlines(doc.as_ref(), child_id)
            {
                out.push_wrapped(container_node_id, child_id, doc);
            } else {
                let wrap = Some(WrapContext {
                    container_node_id,
                    needs_wrap,
                });
                collect_layout_children_with_wrap(doc, child_id, out, wrap);
            }
        } else if needs_wrap(
            &doc.nodes[child_id],
            display_outside,
            out.anonymous_block_id.is_some(),
        ) {
            out.push_wrapped(container_node_id, child_id, doc);
        } else {
            out.push(child_id, doc);
        }
    });

    out.maybe_push_anon_block(doc);
}

fn create_text_editor(
    doc: &mut DocMut<'_>,
    input_element_id: NodeId,
    is_multiline: bool,
    is_password: bool,
) {
    let parley_style = doc
        .styles
        .primary_styles(input_element_id)
        .as_ref()
        .map_or_default(|s| stylo_to_parley::style(input_element_id, s));
    let alignment = doc
        .styles
        .primary_styles(input_element_id)
        .map_or(parley::layout::Alignment::Start, |s| {
            stylo_to_parley::text_align(s.clone_text_align())
        });
    let base_direction = doc
        .styles
        .primary_styles(input_element_id)
        .map_or(parley::BaseDirection::Auto, |s| {
            stylo_to_parley::base_direction(s.clone_direction(), s.clone_unicode_bidi())
        });

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-value
    let dirty_value = doc.nodes[input_element_id]
        .element_data()
        .and_then(|element| element.form_state())
        .filter(|state| state.dirty_value())
        .map(|state| state.value().to_string());
    let initial_text = match dirty_value {
        Some(value) => value,
        None if is_multiline => doc.nodes[input_element_id].text_content(doc.nodes),
        None => doc.nodes[input_element_id]
            .attr(local_name!("value"))
            .unwrap_or("")
            .to_string(),
    };
    if doc.layout.text_input_data(input_element_id).is_none() {
        let mut text_input_data = TextInputData::new(is_multiline);
        let editor = &mut text_input_data.editor;
        editor.set_text(&initial_text);
        doc.layout
            .set_text_input_data(input_element_id, text_input_data);
    }

    let base = &mut *doc.doc;
    let text_input_data = base.layout.text_input_data_mut(input_element_id).unwrap();

    text_input_data.set_scale(base.viewport.scale());
    text_input_data.set_wrap_width(None);
    let editor = &mut text_input_data.editor;

    let styles = editor.edit_styles();
    styles.retain(|_| false);
    styles.insert(StyleProperty::FontFamily(parley_style.font_family));
    styles.insert(StyleProperty::FontSize(parley_style.font_size));
    styles.insert(StyleProperty::FontWidth(parley_style.font_width));
    styles.insert(StyleProperty::FontStyle(parley_style.font_style));
    styles.insert(StyleProperty::FontWeight(parley_style.font_weight));
    styles.insert(StyleProperty::FontVariations(parley_style.font_variations));
    styles.insert(StyleProperty::FontFeatures(parley_style.font_features));
    styles.insert(StyleProperty::LineHeight(parley_style.line_height));
    styles.insert(StyleProperty::WordSpacing(parley_style.word_spacing));
    styles.insert(StyleProperty::LetterSpacing(parley_style.letter_spacing));
    styles.insert(StyleProperty::WordBreak(parley_style.word_break));
    styles.insert(StyleProperty::OverflowWrap(parley_style.overflow_wrap));
    styles.insert(StyleProperty::TextWrapMode(parley_style.text_wrap_mode));
    styles.insert(StyleProperty::WhiteSpaceCollapse(
        parley_style.white_space_collapse,
    ));
    styles.insert(StyleProperty::Brush(parley_style.brush));
    editor.set_alignment(alignment);
    editor.set_base_direction(base_direction);

    editor
        .driver(&mut base.font_ctx.lock().unwrap(), &mut base.layout_ctx)
        .set_masked(is_password);

    if !is_multiline {
        editor.refresh_layout(&mut base.font_ctx.lock().unwrap(), &mut base.layout_ctx);
    }
}

#[expect(clippy::mut_mut, reason = "explicit mutable reference reborrow")]
fn create_checkbox_input(doc: &mut DocMut<'_>, input_element_id: NodeId) {
    let node = &mut doc.nodes[input_element_id];

    let element = &mut node.data.downcast_element_mut().unwrap();
    if !matches!(element.special_data, SpecialElementData::CheckboxInput) {
        element.special_data = SpecialElementData::CheckboxInput;
        // https://drafts.csswg.org/selectors/#checked-pseudo
        element.sync_checked_state();
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "multi-branch CSS layout/paint algorithm"
)]
pub(crate) fn find_inline_layout_embedded_boxes(
    doc: &mut DocMut<'_>,
    inline_context_root_node_id: NodeId,
    layout_children: &mut ThinVec<NodeId>,
) {
    flush_inline_pseudos_recursive(doc, inline_context_root_node_id);

    iter_flat_children_and_pseudos_mut(doc, inline_context_root_node_id, |child_id, doc| {
        find_inline_layout_embedded_boxes_recursive(
            doc,
            inline_context_root_node_id,
            child_id,
            layout_children,
        );
    });

    #[expect(
        clippy::items_after_statements,
        clippy::match_same_arms,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn flush_inline_pseudos_recursive(doc: &mut DocMut<'_>, node_id: NodeId) {
        let children = doc.nodes[node_id].flat_children(doc.nodes).into_vec();
        for child_id in children {
            flush_pseudo_elements(doc, child_id);
            let display = doc.nodes[child_id]
                .display_style(&doc.styles)
                .unwrap_or(Display::inline());
            let do_recurse = match (display.outside(), display.inside()) {
                (DisplayOutside::None, DisplayInside::Contents) => true,
                (DisplayOutside::Inline, DisplayInside::Flow) => true,
                (_, _) => false,
            };
            if do_recurse {
                flush_inline_pseudos_recursive(doc, child_id);
            }
        }
    }

    #[expect(
        clippy::items_after_statements,
        reason = "local helper item scoped near its CSS calculation"
    )]
    fn find_inline_layout_embedded_boxes_recursive(
        doc: &mut DocMut<'_>,
        parent_id: NodeId,
        node_id: NodeId,
        layout_children: &mut ThinVec<NodeId>,
    ) {
        doc.layout.set_layout_parent(node_id, Some(parent_id));
        let node = &doc.nodes[node_id];

        enum Action {
            Push,
            ClearOnly,
            ClearAndRecurseChildrenAndPseudos(NodeId),
            None,
        }

        let action = match &node.data {
            NodeData::Element(_) | NodeData::AnonymousBlock(_) => {
                let element_data = node.element_data().unwrap();
                if *element_data.name.local == *"input"
                    && let Some("hidden") = element_data.attr(local_name!("type"))
                {
                    Action::ClearOnly
                } else {
                    let display = node.display_style(&doc.styles).unwrap_or(Display::inline());
                    match (display.outside(), display.inside()) {
                        (DisplayOutside::None, DisplayInside::None) => {
                            doc.styles.remove_damage(
                                node_id,
                                CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX,
                            );
                            Action::ClearOnly
                        }
                        (DisplayOutside::None, DisplayInside::Contents) => {
                            doc.styles.remove_damage(
                                node_id,
                                CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX,
                            );
                            Action::ClearAndRecurseChildrenAndPseudos(parent_id)
                        }
                        (DisplayOutside::Inline, DisplayInside::Flow) => {
                            let tag_name = &element_data.name.local;
                            if element_data.is_atomic() {
                                Action::Push
                            } else if *tag_name == local_name!("br") {
                                doc.styles.remove_damage(
                                    node_id,
                                    CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX,
                                );
                                Action::ClearOnly
                            } else {
                                doc.styles.remove_damage(
                                    node_id,
                                    CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX,
                                );
                                Action::ClearAndRecurseChildrenAndPseudos(node_id)
                            }
                        }
                        (_, _) => Action::Push,
                    }
                }
            }
            NodeData::Comment { .. }
            | NodeData::Text(_)
            | NodeData::Fragment { .. }
            | NodeData::ShadowRoot { .. }
            | NodeData::Doctype { .. }
            | NodeData::ProcessingInstruction { .. }
            | NodeData::CDataSection { .. } => {
                doc.styles
                    .remove_damage(node_id, CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                Action::None
            }
            NodeData::Document(_) => unreachable!(),
        };

        match action {
            Action::Push => layout_children.push(node_id),
            Action::ClearOnly => clear_stale_layout_box(doc, node_id),
            Action::ClearAndRecurseChildrenAndPseudos(next_parent) => {
                clear_stale_layout_box(doc, node_id);
                iter_flat_children_and_pseudos_mut(doc, node_id, |child_id, doc| {
                    find_inline_layout_embedded_boxes_recursive(
                        doc,
                        next_parent,
                        child_id,
                        layout_children,
                    );
                });
            }
            Action::None => {}
        }
    }
}
