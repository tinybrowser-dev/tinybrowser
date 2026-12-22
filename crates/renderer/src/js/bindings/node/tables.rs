use markup5ever::{LocalName, QualName};
use rquickjs::{Ctx, Exception, Result, Value};

use crate::dom::tree::{NodeId, child_ids, html_namespace, is_element, is_html_element};
use crate::js::world::NodeReference;

use super::super::{
    CollectionKind, child_value, collection_ids, host, host_node_id, live_collection, throw_dom,
    world_for_node, wrap_node,
};
use super::JsNode;
use super::core::{adopt_node, insert_tree_node, insertion_tree_nodes, remove_tree_node};
use super::document::create_node_id;
use super::element::{content_attr, reflect_clamped_ulong};

include!(concat!(env!("OUT_DIR"), "/HTMLTableCaptionElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTableCellElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTableColElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTableElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTableRowElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTableSectionElement.rs"));

impl<'js> html_table_cell_element_generated::HTMLTableCellElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/tables.html#dom-tdth-colspan
    fn get_col_span(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_clamped_ulong(
            content_attr(ctx, self.handle.get().0, "colspan").as_deref(),
            1,
            1,
            1000,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tdth-colspan
    fn set_col_span(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "colspan", value, 1)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tdth-rowspan
    fn get_row_span(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_clamped_ulong(
            content_attr(ctx, self.handle.get().0, "rowspan").as_deref(),
            1,
            0,
            65534,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tdth-rowspan
    fn set_row_span(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "rowspan", value, 1)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tdth-cellindex
    fn get_cell_index(&self, ctx: &Ctx<'js>) -> Result<i32> {
        let cell = self.handle.get().0;
        let Some(row) = parent_named(ctx, cell, &["tr"])? else {
            return Ok(-1);
        };
        position_in(ctx, row, &CollectionKind::TableRowCells, cell)
    }
}

impl<'js> html_table_col_element_generated::HTMLTableColElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/tables.html#dom-col-span
    fn get_span(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_clamped_ulong(
            content_attr(ctx, self.handle.get().0, "span").as_deref(),
            1,
            1,
            1000,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-col-span
    fn set_span(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "span", value, 1)
    }
}

impl<'js> html_table_element_generated::HTMLTableElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-caption
    fn get_caption(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        child_value(ctx, first_child_named(ctx, self.handle.get().0, "caption")?)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-caption
    fn set_caption(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        let table = self.handle.get().0;
        let caption = nullable_element(ctx, &value, "HTMLTableCaptionElement")?;
        remove_first_child_named(ctx, table, "caption")?;
        match caption {
            Some(caption) => insert(ctx, table, caption, first_child(ctx, table)?),
            None => Ok(()),
        }
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-createcaption
    fn create_caption(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let table = self.handle.get().0;
        if let Some(caption) = first_child_named(&ctx, table, "caption")? {
            return wrap_node(&ctx, caption);
        }
        let caption = create_table_element(&ctx, table, "caption")?;
        insert(&ctx, table, caption, first_child(&ctx, table)?)?;
        wrap_node(&ctx, caption)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-deletecaption
    fn delete_caption(&self, ctx: Ctx<'js>) -> Result<()> {
        remove_first_child_named(&ctx, self.handle.get().0, "caption")
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-thead
    fn get_t_head(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        child_value(ctx, first_child_named(ctx, self.handle.get().0, "thead")?)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-thead
    fn set_t_head(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        let table = self.handle.get().0;
        let head = nullable_section(ctx, &value, "thead")?;
        remove_first_child_named(ctx, table, "thead")?;
        match head {
            Some(head) => insert(ctx, table, head, first_child_after_columns(ctx, table)?),
            None => Ok(()),
        }
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-createthead
    fn create_t_head(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let table = self.handle.get().0;
        if let Some(head) = first_child_named(&ctx, table, "thead")? {
            return wrap_node(&ctx, head);
        }
        let head = create_table_element(&ctx, table, "thead")?;
        insert(&ctx, table, head, first_child_after_columns(&ctx, table)?)?;
        wrap_node(&ctx, head)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-deletethead
    fn delete_t_head(&self, ctx: Ctx<'js>) -> Result<()> {
        remove_first_child_named(&ctx, self.handle.get().0, "thead")
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-tfoot
    fn get_t_foot(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        child_value(ctx, first_child_named(ctx, self.handle.get().0, "tfoot")?)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-tfoot
    fn set_t_foot(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        let table = self.handle.get().0;
        let foot = nullable_section(ctx, &value, "tfoot")?;
        remove_first_child_named(ctx, table, "tfoot")?;
        match foot {
            Some(foot) => insert(ctx, table, foot, None),
            None => Ok(()),
        }
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-createtfoot
    fn create_t_foot(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let table = self.handle.get().0;
        if let Some(foot) = first_child_named(&ctx, table, "tfoot")? {
            return wrap_node(&ctx, foot);
        }
        let foot = create_table_element(&ctx, table, "tfoot")?;
        insert(&ctx, table, foot, None)?;
        wrap_node(&ctx, foot)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-deletetfoot
    fn delete_t_foot(&self, ctx: Ctx<'js>) -> Result<()> {
        remove_first_child_named(&ctx, self.handle.get().0, "tfoot")
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-tbodies
    fn get_t_bodies(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        live_collection(
            ctx,
            self.handle.get().0,
            CollectionKind::TableBodies,
            Some("HTMLCollection"),
        )
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-createtbody
    fn create_t_body(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let table = self.handle.get().0;
        let body = create_table_element(&ctx, table, "tbody")?;
        let last = collection_ids(&ctx, table, &CollectionKind::TableBodies)?
            .last()
            .copied();
        let reference = match last {
            Some(last) => next_sibling(&ctx, table, last)?,
            None => None,
        };
        insert(&ctx, table, body, reference)?;
        wrap_node(&ctx, body)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-rows
    fn get_rows(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        live_collection(
            ctx,
            self.handle.get().0,
            CollectionKind::TableRows,
            Some("HTMLCollection"),
        )
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-insertrow
    fn insert_row(&self, ctx: Ctx<'js>, index: i32) -> Result<Value<'js>> {
        let table = self.handle.get().0;
        let rows = collection_ids(&ctx, table, &CollectionKind::TableRows)?;
        let position = insertion_position(&ctx, &rows, index)?;
        let row = create_table_element(&ctx, table, "tr")?;
        match (position, rows.last()) {
            (_, None) => {
                let bodies = collection_ids(&ctx, table, &CollectionKind::TableBodies)?;
                if let Some(body) = bodies.last() {
                    insert(&ctx, *body, row, None)?;
                } else {
                    let body = create_table_element(&ctx, table, "tbody")?;
                    insert(&ctx, body, row, None)?;
                    insert(&ctx, table, body, None)?;
                }
            }
            (InsertionPosition::Append, Some(last)) => {
                insert(&ctx, parent(&ctx, *last)?, row, None)?;
            }
            (InsertionPosition::Before(reference), Some(_)) => {
                insert(&ctx, parent(&ctx, reference)?, row, Some(reference))?;
            }
        }
        wrap_node(&ctx, row)
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-deleterow
    fn delete_row(&self, ctx: Ctx<'js>, index: i32) -> Result<()> {
        delete_at(&ctx, self.handle.get().0, &CollectionKind::TableRows, index)
    }
}

impl<'js> html_table_section_element_generated::HTMLTableSectionElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/tables.html#dom-tbody-rows
    fn get_rows(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        live_collection(
            ctx,
            self.handle.get().0,
            CollectionKind::TableSectionRows,
            Some("HTMLCollection"),
        )
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tbody-insertrow
    fn insert_row(&self, ctx: Ctx<'js>, index: i32) -> Result<Value<'js>> {
        insert_at(
            &ctx,
            self.handle.get().0,
            &CollectionKind::TableSectionRows,
            "tr",
            index,
        )
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tbody-deleterow
    fn delete_row(&self, ctx: Ctx<'js>, index: i32) -> Result<()> {
        delete_at(
            &ctx,
            self.handle.get().0,
            &CollectionKind::TableSectionRows,
            index,
        )
    }
}

impl<'js> html_table_row_element_generated::HTMLTableRowElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/tables.html#dom-tr-rowindex
    fn get_row_index(&self, ctx: &Ctx<'js>) -> Result<i32> {
        let row = self.handle.get().0;
        let table = match parent_named(ctx, row, &["table"])? {
            Some(table) => Some(table),
            None => match parent_named(ctx, row, &["tbody", "thead", "tfoot"])? {
                Some(section) => parent_named(ctx, section, &["table"])?,
                None => None,
            },
        };
        match table {
            Some(table) => position_in(ctx, table, &CollectionKind::TableRows, row),
            None => Ok(-1),
        }
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tr-sectionrowindex
    fn get_section_row_index(&self, ctx: &Ctx<'js>) -> Result<i32> {
        let row = self.handle.get().0;
        if let Some(table) = parent_named(ctx, row, &["table"])? {
            return position_in(ctx, table, &CollectionKind::TableRows, row);
        }
        match parent_named(ctx, row, &["tbody", "thead", "tfoot"])? {
            Some(section) => position_in(ctx, section, &CollectionKind::TableSectionRows, row),
            None => Ok(-1),
        }
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tr-cells
    fn get_cells(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        live_collection(
            ctx,
            self.handle.get().0,
            CollectionKind::TableRowCells,
            Some("HTMLCollection"),
        )
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tr-insertcell
    fn insert_cell(&self, ctx: Ctx<'js>, index: i32) -> Result<Value<'js>> {
        insert_at(
            &ctx,
            self.handle.get().0,
            &CollectionKind::TableRowCells,
            "td",
            index,
        )
    }

    // https://html.spec.whatwg.org/multipage/tables.html#dom-tr-deletecell
    fn delete_cell(&self, ctx: Ctx<'js>, index: i32) -> Result<()> {
        delete_at(
            &ctx,
            self.handle.get().0,
            &CollectionKind::TableRowCells,
            index,
        )
    }
}

enum InsertionPosition {
    Append,
    Before(NodeId),
}

fn insertion_position(ctx: &Ctx<'_>, items: &[NodeId], index: i32) -> Result<InsertionPosition> {
    if index == -1 {
        return Ok(InsertionPosition::Append);
    }
    match usize::try_from(index) {
        Ok(index) if index == items.len() => Ok(InsertionPosition::Append),
        Ok(index) if index < items.len() => Ok(InsertionPosition::Before(items[index])),
        _ => Err(index_size_error(ctx)),
    }
}

fn index_size_error(ctx: &Ctx<'_>) -> rquickjs::Error {
    throw_dom(ctx, "IndexSizeError", "index is out of range")
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-tbody-insertrow
// https://html.spec.whatwg.org/multipage/tables.html#dom-tr-insertcell
fn insert_at<'js>(
    ctx: &Ctx<'js>,
    parent: NodeId,
    kind: &CollectionKind,
    local: &str,
    index: i32,
) -> Result<Value<'js>> {
    let items = collection_ids(ctx, parent, kind)?;
    let position = insertion_position(ctx, &items, index)?;
    let created = create_table_element(ctx, parent, local)?;
    let reference = match position {
        InsertionPosition::Append => None,
        InsertionPosition::Before(reference) => Some(reference),
    };
    insert(ctx, parent, created, reference)?;
    wrap_node(ctx, created)
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-table-deleterow
// https://html.spec.whatwg.org/multipage/tables.html#dom-tbody-deleterow
// https://html.spec.whatwg.org/multipage/tables.html#dom-tr-deletecell
fn delete_at(ctx: &Ctx<'_>, scope: NodeId, kind: &CollectionKind, index: i32) -> Result<()> {
    let items = collection_ids(ctx, scope, kind)?;
    if index == -1 {
        return match items.last() {
            Some(last) => remove_tree_node(ctx, *last),
            None => Ok(()),
        };
    }
    let item = usize::try_from(index)
        .ok()
        .and_then(|index| items.get(index))
        .ok_or_else(|| index_size_error(ctx))?;
    remove_tree_node(ctx, *item)
}

// https://html.spec.whatwg.org/multipage/tables.html#create-a-table-element
fn create_table_element(ctx: &Ctx<'_>, owner: NodeId, local: &str) -> Result<NodeId> {
    let name = QualName::new(None, html_namespace(), LocalName::from(local));
    create_node_id(ctx, owner, |parsed| {
        parsed
            .document
            .base
            .mutate()
            .create_element(name, Vec::new())
    })
}

// https://dom.spec.whatwg.org/#concept-node-pre-insert
fn insert(ctx: &Ctx<'_>, parent: NodeId, node: NodeId, reference: Option<NodeId>) -> Result<()> {
    let (node, reference) = insertion_tree_nodes(
        ctx,
        parent,
        NodeReference::Tree(node),
        reference.map(NodeReference::Tree),
    )?;
    let node = adopt_node(ctx, parent, node)?;
    insert_tree_node(ctx, parent, node, reference)
}

// https://webidl.spec.whatwg.org/#js-nullable-type
// https://webidl.spec.whatwg.org/#js-interface
fn nullable_element<'js>(
    ctx: &Ctx<'js>,
    value: &Value<'js>,
    interface: &str,
) -> Result<Option<NodeId>> {
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    match host_node_id(ctx, value) {
        Some(id) if host::is_interface(ctx, value, interface) => Ok(Some(id)),
        _ => Err(Exception::throw_type(
            ctx,
            &format!("value is not a {interface}"),
        )),
    }
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-table-thead
// https://html.spec.whatwg.org/multipage/tables.html#dom-table-tfoot
fn nullable_section<'js>(
    ctx: &Ctx<'js>,
    value: &Value<'js>,
    local: &str,
) -> Result<Option<NodeId>> {
    let Some(section) = nullable_element(ctx, value, "HTMLTableSectionElement")? else {
        return Ok(None);
    };
    if named(ctx, section, &[local])? {
        Ok(Some(section))
    } else {
        Err(throw_dom(
            ctx,
            "HierarchyRequestError",
            &format!("value is not a {local} element"),
        ))
    }
}

fn read<T>(
    ctx: &Ctx<'_>,
    id: NodeId,
    read: impl FnOnce(&blitz_dom::BaseDocument) -> T,
) -> Result<T> {
    let owner = world_for_node(ctx, id)?;
    let owner = owner.borrow();
    let parsed = owner
        .document(id)
        .ok_or_else(|| Exception::throw_type(ctx, "stale node"))?;
    Ok(read(&parsed.document.base))
}

fn named(ctx: &Ctx<'_>, id: NodeId, locals: &[&str]) -> Result<bool> {
    read(ctx, id, |base| {
        locals
            .iter()
            .any(|local| is_html_element(base, id.node, local))
    })
}

fn parent_named(ctx: &Ctx<'_>, id: NodeId, locals: &[&str]) -> Result<Option<NodeId>> {
    let found = read(ctx, id, |base| {
        base.get_node(id.node).and_then(|node| node.parent)
    })?
    .map(|node| NodeId {
        document: id.document,
        node,
    });
    match found {
        Some(found) if named(ctx, found, locals)? => Ok(Some(found)),
        _ => Ok(None),
    }
}

fn parent(ctx: &Ctx<'_>, id: NodeId) -> Result<NodeId> {
    read(ctx, id, |base| {
        base.get_node(id.node).and_then(|node| node.parent)
    })?
    .map(|node| NodeId {
        document: id.document,
        node,
    })
    .ok_or_else(|| Exception::throw_type(ctx, "row has no parent"))
}

fn position_in(ctx: &Ctx<'_>, scope: NodeId, kind: &CollectionKind, item: NodeId) -> Result<i32> {
    Ok(collection_ids(ctx, scope, kind)?
        .iter()
        .position(|candidate| *candidate == item)
        .and_then(|position| i32::try_from(position).ok())
        .unwrap_or(-1))
}

fn children(ctx: &Ctx<'_>, id: NodeId) -> Result<Vec<NodeId>> {
    read(ctx, id, |base| child_ids(base, id.document, id.node))
}

fn first_child(ctx: &Ctx<'_>, id: NodeId) -> Result<Option<NodeId>> {
    Ok(children(ctx, id)?.first().copied())
}

fn next_sibling(ctx: &Ctx<'_>, parent: NodeId, child: NodeId) -> Result<Option<NodeId>> {
    Ok(children(ctx, parent)?
        .into_iter()
        .skip_while(|candidate| *candidate != child)
        .nth(1))
}

fn first_child_named(ctx: &Ctx<'_>, table: NodeId, local: &str) -> Result<Option<NodeId>> {
    let children = children(ctx, table)?;
    read(ctx, table, |base| {
        children
            .into_iter()
            .find(|child| is_html_element(base, child.node, local))
    })
}

fn remove_first_child_named(ctx: &Ctx<'_>, table: NodeId, local: &str) -> Result<()> {
    match first_child_named(ctx, table, local)? {
        Some(child) => remove_tree_node(ctx, child),
        None => Ok(()),
    }
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-table-createthead
fn first_child_after_columns(ctx: &Ctx<'_>, table: NodeId) -> Result<Option<NodeId>> {
    let children = children(ctx, table)?;
    read(ctx, table, |base| {
        children.into_iter().find(|child| {
            is_element(base, child.node)
                && !is_html_element(base, child.node, "caption")
                && !is_html_element(base, child.node, "colgroup")
        })
    })
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    html_table_caption_element_generated::install(ctx)?;
    html_table_cell_element_generated::install(ctx)?;
    html_table_col_element_generated::install(ctx)?;
    html_table_element_generated::install(ctx)?;
    html_table_row_element_generated::install(ctx)?;
    html_table_section_element_generated::install(ctx)
}
