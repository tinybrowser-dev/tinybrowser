// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/
// https://drafts.csswg.org/cssom-view/#extension-to-the-element-interface

use std::collections::HashMap;

use browser::{FrameId, NodeFlag, TabError, TabHandle};
use renderer::{
    AxNode as EngineAxNode, AxPropertyValue, AxTreeOptions as EngineAxTreeOptions, DomRect,
    DomReply, DomRequest,
};

use crate::bindings::exports::tinybrowser::browser::engine::{
    AxNode, AxProperty, AxPropertyValue as WitAxPropertyValue, AxTree, AxTreeOptions, DomError,
    NodeHandle, NodeState, Rect,
};
use crate::runtime;

// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree — UA-defined node budget when the caller names none.
const DEFAULT_AX_NODE_BUDGET: u32 = 16_384;

pub(crate) fn ax_tree(tab: &TabHandle, options: Option<AxTreeOptions>) -> Result<AxTree, String> {
    runtime::drive_sync(ax_tree_inner(tab, options))?
}

async fn ax_tree_inner(tab: &TabHandle, options: Option<AxTreeOptions>) -> Result<AxTree, String> {
    if tab.is_closed() {
        return Err("tab is closed".to_owned());
    }
    let options = options.unwrap_or(AxTreeOptions {
        root: None,
        include_ignored: true,
        include_text: true,
        max_nodes: 0,
        include_frames: false,
    });
    let frame = options
        .root
        .as_ref()
        .map_or(FrameId::MAIN, |handle| FrameId::new(handle.frame));
    let budget = if options.max_nodes == 0 {
        DEFAULT_AX_NODE_BUDGET
    } else {
        options.max_nodes
    };
    if let Some(handle) = &options.root {
        check_handle(tab, handle).await.map_err(handle_error)?;
    }
    let mut collected = collect_frame(
        tab,
        frame,
        options.root.as_ref().map(|handle| handle.node),
        &options,
        budget,
    )
    .await?;
    let mut remaining = budget.saturating_sub(node_count(&collected.nodes));
    let mut truncated = collected.truncated;
    let mut nodes = std::mem::take(&mut collected.nodes);
    let root = collected
        .root
        .or_else(|| nodes.first().map(|node| node.handle));
    if options.include_frames && options.root.is_none() {
        let targets = iframe_slots(&nodes);
        let children = tab.frames().await.map_err(|error| error.to_string())?;
        for (index, child) in children
            .iter()
            .filter(|frame| frame.parent == Some(FrameId::MAIN))
            .map(|frame| frame.id)
            .enumerate()
        {
            if remaining == 0 {
                truncated = true;
                break;
            }
            let Ok(mut child_tree) = collect_frame(tab, child, None, &options, remaining).await
            else {
                continue;
            };
            remaining = remaining.saturating_sub(node_count(&child_tree.nodes));
            truncated |= child_tree.truncated;
            let Some(child_root) = child_tree.root.take() else {
                continue;
            };
            let attached = match targets.get(index) {
                Some(slot) if *slot < nodes.len() => {
                    nodes[*slot].children.push(child_root);
                    true
                }
                _ => false,
            };
            if !attached
                && let Some(parent) = root.as_ref()
                && let Some(owner) = nodes
                    .iter_mut()
                    .find(|node| same_handle(&node.handle, parent))
            {
                owner.children.push(child_root);
            }
            nodes.extend(child_tree.nodes);
        }
    }
    Ok(AxTree {
        root,
        nodes,
        truncated,
        mutation_epoch: collected.mutation_epoch,
    })
}

struct CollectedFrame {
    root: Option<NodeHandle>,
    nodes: Vec<AxNode>,
    truncated: bool,
    mutation_epoch: u64,
}

async fn collect_frame(
    tab: &TabHandle,
    frame: FrameId,
    root: Option<u64>,
    options: &AxTreeOptions,
    budget: u32,
) -> Result<CollectedFrame, String> {
    let generation = tab
        .document_generation(frame)
        .await
        .map_err(|error| error.to_string())?;
    let request_options = EngineAxTreeOptions {
        root,
        include_ignored: options.include_ignored,
        include_text: options.include_text,
        max_nodes: Some(budget),
    };
    let reply = tab
        .dom(
            frame,
            DomRequest::GetFullAxTree {
                options: request_options,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    let DomReply::AxTree {
        nodes,
        truncated,
        mutation_epoch,
    } = reply
    else {
        return Err("the engine answered a full-AX-tree request with another reply".to_owned());
    };
    let handles = handles_by_ax_id(&nodes, frame, generation);
    let mut out = Vec::with_capacity(nodes.len());
    let mut root = None;
    for node in &nodes {
        let Some(handle) = handles.get(node.node_id.as_str()).copied() else {
            continue;
        };
        let parent = node
            .parent_id
            .as_deref()
            .and_then(|id| handles.get(id))
            .copied();
        if parent.is_none() {
            root.get_or_insert(handle);
        }
        let children = node
            .child_ids
            .iter()
            .filter_map(|id| handles.get(id.as_str()).copied())
            .collect();
        out.push(AxNode {
            handle,
            ignored: node.ignored,
            role: node.role.clone(),
            name: node.name.clone(),
            description: node.description.clone(),
            value: node.value.clone(),
            properties: node.properties.iter().map(property).collect(),
            parent,
            children,
        });
    }
    Ok(CollectedFrame {
        root,
        nodes: out,
        truncated,
        mutation_epoch,
    })
}

fn handles_by_ax_id(
    nodes: &[EngineAxNode],
    frame: FrameId,
    generation: u64,
) -> HashMap<&str, NodeHandle> {
    nodes
        .iter()
        .filter_map(|node| {
            node.backend_dom_node_id.map(|backend| {
                (
                    node.node_id.as_str(),
                    NodeHandle {
                        frame: frame.get(),
                        node: backend,
                        document_generation: generation,
                    },
                )
            })
        })
        .collect()
}

fn property(property: &renderer::AxProperty) -> AxProperty {
    AxProperty {
        name: property.name.clone(),
        value: match &property.value {
            AxPropertyValue::Bool(flag) => WitAxPropertyValue::Flag(*flag),
            AxPropertyValue::Int(number) => WitAxPropertyValue::Integer(*number),
            AxPropertyValue::Float(number) => WitAxPropertyValue::Number(*number),
            AxPropertyValue::String(text) => WitAxPropertyValue::Text(text.clone()),
            AxPropertyValue::NodeIds(nodes) => WitAxPropertyValue::Nodes(nodes.clone()),
        },
    }
}

fn node_count(nodes: &[AxNode]) -> u32 {
    nodes.len().try_into().unwrap_or(u32::MAX)
}

fn iframe_slots(nodes: &[AxNode]) -> Vec<usize> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.role == "Iframe")
        .map(|(index, _)| index)
        .collect()
}

fn same_handle(left: &NodeHandle, right: &NodeHandle) -> bool {
    left.frame == right.frame
        && left.node == right.node
        && left.document_generation == right.document_generation
}

pub(crate) fn ax_node(tab: &TabHandle, handle: NodeHandle) -> Result<AxNode, DomError> {
    runtime::drive_sync(ax_node_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn ax_node_inner(tab: &TabHandle, handle: NodeHandle) -> Result<AxNode, DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    let reply = tab
        .dom(frame, DomRequest::GetAxNode { node: handle.node })
        .await
        .map_err(engine_error)?;
    let DomReply::AxNode { node } = reply else {
        return Err(DomError::Failed(
            "the engine answered an AX node request with another reply".to_owned(),
        ));
    };
    let Some(node) = node else {
        return Err(DomError::Missing);
    };
    Ok(AxNode {
        handle,
        ignored: node.ignored,
        role: node.role,
        name: node.name,
        description: node.description,
        value: node.value,
        properties: node.properties.iter().map(property).collect(),
        parent: None,
        children: Vec::new(),
    })
}

pub(crate) fn node_box(tab: &TabHandle, handle: NodeHandle) -> Result<Option<Rect>, DomError> {
    runtime::drive_sync(node_box_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn node_box_inner(tab: &TabHandle, handle: NodeHandle) -> Result<Option<Rect>, DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    let reply = tab
        .dom(frame, DomRequest::GetViewportBox { node: handle.node })
        .await
        .map_err(engine_error)?;
    let DomReply::ViewportBox { rect } = reply else {
        return Err(DomError::Failed(
            "the engine answered a viewport box request with another reply".to_owned(),
        ));
    };
    if let Some(rect) = rect {
        return Ok(Some(rect_of(rect)));
    }
    ensure_node(tab, frame, &handle).await?;
    Ok(None)
}

pub(crate) fn node_quads(tab: &TabHandle, handle: NodeHandle) -> Result<Vec<Rect>, DomError> {
    runtime::drive_sync(node_quads_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn node_quads_inner(tab: &TabHandle, handle: NodeHandle) -> Result<Vec<Rect>, DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    let reply = tab
        .dom(frame, DomRequest::GetViewportQuads { node: handle.node })
        .await
        .map_err(engine_error)?;
    let DomReply::ViewportQuads { quads } = reply else {
        return Err(DomError::Failed(
            "the engine answered a viewport quads request with another reply".to_owned(),
        ));
    };
    if quads.is_empty() {
        ensure_node(tab, frame, &handle).await?;
    }
    Ok(quads.into_iter().map(rect_of).collect())
}

pub(crate) fn node_state(tab: &TabHandle, handle: NodeHandle) -> Result<NodeState, DomError> {
    runtime::drive_sync(node_state_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn node_state_inner(tab: &TabHandle, handle: NodeHandle) -> Result<NodeState, DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    let reply = tab
        .dom(frame, DomRequest::GetNodeState { node: handle.node })
        .await
        .map_err(engine_error)?;
    let DomReply::NodeState { state } = reply else {
        return Err(DomError::Failed(
            "the engine answered a node state request with another reply".to_owned(),
        ));
    };
    let Some(state) = state else {
        return Err(DomError::Missing);
    };
    Ok(NodeState {
        node_type: state.node_type,
        tag_name: state.tag_name,
        namespace: state.namespace,
        connected: state.flags.contains(NodeFlag::Connected),
        in_shadow_tree: state.flags.contains(NodeFlag::InShadowTree),
        has_shadow_root: state.flags.contains(NodeFlag::HasShadowRoot),
        visible: state.flags.contains(NodeFlag::Visible),
        enabled: state.flags.contains(NodeFlag::Enabled),
        editable: state.flags.contains(NodeFlag::Editable),
        focusable: state.flags.contains(NodeFlag::Focusable),
        focused: state.flags.contains(NodeFlag::Focused),
        value: state.value,
        checked: state.checked,
        indeterminate: state.indeterminate,
        selected: state.selected,
        invalid: state.flags.contains(NodeFlag::Invalid),
    })
}

pub(crate) fn node_attributes(
    tab: &TabHandle,
    handle: NodeHandle,
) -> Result<Vec<(String, String)>, DomError> {
    runtime::drive_sync(node_attributes_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn node_attributes_inner(
    tab: &TabHandle,
    handle: NodeHandle,
) -> Result<Vec<(String, String)>, DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    let reply = match tab
        .dom(frame, DomRequest::GetAttributes { node: handle.node })
        .await
    {
        Ok(reply) => reply,
        Err(error) => {
            let engine = engine_error(error);
            return Err(ensure_node(tab, frame, &handle)
                .await
                .err()
                .unwrap_or(engine));
        }
    };
    let DomReply::Attributes { attributes } = reply else {
        return Err(DomError::Failed(
            "the engine answered an attributes request with another reply".to_owned(),
        ));
    };
    let mut pairs = Vec::with_capacity(attributes.len() / 2);
    let mut fields = attributes.into_iter();
    while let (Some(name), Some(value)) = (fields.next(), fields.next()) {
        pairs.push((name, value));
    }
    if fields.next().is_some() {
        return Err(DomError::Failed(
            "the engine answered an odd attribute list".to_owned(),
        ));
    }
    Ok(pairs)
}

pub(crate) fn scroll_into_view(tab: &TabHandle, handle: NodeHandle) -> Result<(), DomError> {
    runtime::drive_sync(scroll_into_view_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn scroll_into_view_inner(tab: &TabHandle, handle: NodeHandle) -> Result<(), DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    ensure_node(tab, frame, &handle).await?;
    let reply = tab
        .dom(
            frame,
            DomRequest::ScrollIntoViewIfNeeded { node: handle.node },
        )
        .await
        .map_err(engine_error)?;
    expect_unit(&reply)
}

pub(crate) fn focus_node(
    tab: &TabHandle,
    handle: NodeHandle,
) -> Result<Option<NodeHandle>, DomError> {
    runtime::drive_sync(focus_node_inner(tab, handle)).map_err(DomError::Failed)?
}

async fn focus_node_inner(
    tab: &TabHandle,
    handle: NodeHandle,
) -> Result<Option<NodeHandle>, DomError> {
    ensure_dom_open(tab)?;
    let frame = check_handle(tab, &handle).await?;
    let generation = handle.document_generation;
    let reply = tab
        .dom(frame, DomRequest::FocusNode { node: handle.node })
        .await
        .map_err(engine_error)?;
    let DomReply::Focused { node_id } = reply else {
        return Err(DomError::Failed(
            "the engine answered a focus request with another reply".to_owned(),
        ));
    };
    if let Some(node) = node_id {
        return Ok(Some(NodeHandle {
            frame: frame.get(),
            node,
            document_generation: generation,
        }));
    }
    ensure_node(tab, frame, &handle).await?;
    Ok(None)
}

pub(crate) fn hit_test(tab: &TabHandle, x: f64, y: f64) -> Result<Option<NodeHandle>, String> {
    runtime::drive_sync(hit_test_inner(tab, x, y))?
}

async fn hit_test_inner(tab: &TabHandle, x: f64, y: f64) -> Result<Option<NodeHandle>, String> {
    if tab.is_closed() {
        return Err("tab is closed".to_owned());
    }
    let generation = tab
        .document_generation(FrameId::MAIN)
        .await
        .map_err(|error| error.to_string())?;
    let reply = tab
        .dom(FrameId::MAIN, DomRequest::GetNodeForLocation { x, y })
        .await
        .map_err(|error| error.to_string())?;
    let DomReply::NodeForLocation { node_id } = reply else {
        return Err("the engine answered a hit test with another reply".to_owned());
    };
    Ok((node_id != 0).then_some(NodeHandle {
        frame: FrameId::MAIN.get(),
        node: node_id,
        document_generation: generation,
    }))
}

pub(crate) fn query_selector(
    tab: &TabHandle,
    root: Option<NodeHandle>,
    selector: &str,
) -> Result<Option<NodeHandle>, DomError> {
    let found = runtime::drive_sync(query(tab, root, selector, false)).map_err(DomError::Failed)?;
    found.map(|nodes| nodes.into_iter().next())
}

pub(crate) fn query_selector_all(
    tab: &TabHandle,
    root: Option<NodeHandle>,
    selector: &str,
) -> Result<Vec<NodeHandle>, DomError> {
    runtime::drive_sync(query(tab, root, selector, true)).map_err(DomError::Failed)?
}

async fn query(
    tab: &TabHandle,
    root: Option<NodeHandle>,
    selector: &str,
    all: bool,
) -> Result<Vec<NodeHandle>, DomError> {
    ensure_dom_open(tab)?;
    let (frame, node, generation) = if let Some(handle) = &root {
        (
            check_handle(tab, handle).await?,
            handle.node,
            handle.document_generation,
        )
    } else {
        let generation = tab
            .document_generation(FrameId::MAIN)
            .await
            .map_err(engine_error)?;
        let reply = tab
            .dom(FrameId::MAIN, DomRequest::GetDocument)
            .await
            .map_err(engine_error)?;
        let DomReply::Document { root } = reply else {
            return Err(DomError::Failed(
                "the engine answered a document request with another reply".to_owned(),
            ));
        };
        (FrameId::MAIN, root.backend_node_id, generation)
    };
    let request = if all {
        DomRequest::QuerySelectorAll {
            node,
            selector: selector.to_owned(),
        }
    } else {
        DomRequest::QuerySelector {
            node,
            selector: selector.to_owned(),
        }
    };
    let reply = tab.dom(frame, request).await.map_err(engine_error)?;
    let ids = match reply {
        DomReply::NodeId { node_id } => vec![node_id],
        DomReply::NodeIds { node_ids } => node_ids,
        _ => {
            return Err(DomError::Failed(
                "the engine answered a selector request with another reply".to_owned(),
            ));
        }
    };
    Ok(ids
        .into_iter()
        .filter(|node| *node != 0)
        .map(|node| NodeHandle {
            frame: frame.get(),
            node,
            document_generation: generation,
        })
        .collect())
}

async fn check_handle(tab: &TabHandle, handle: &NodeHandle) -> Result<FrameId, DomError> {
    let frame = FrameId::new(handle.frame);
    match tab.document_generation(frame).await {
        Ok(generation) if generation == handle.document_generation => Ok(frame),
        Ok(_) | Err(_) => Err(DomError::Stale),
    }
}

async fn ensure_node(tab: &TabHandle, frame: FrameId, handle: &NodeHandle) -> Result<(), DomError> {
    let reply = tab
        .dom(frame, DomRequest::GetNodeState { node: handle.node })
        .await
        .map_err(engine_error)?;
    let DomReply::NodeState { state } = reply else {
        return Err(DomError::Failed(
            "the engine answered a node state request with another reply".to_owned(),
        ));
    };
    state.map_or(Err(DomError::Missing), |_state| Ok(()))
}

fn ensure_dom_open(tab: &TabHandle) -> Result<(), DomError> {
    if tab.is_closed() {
        Err(DomError::Failed("tab is closed".to_owned()))
    } else {
        Ok(())
    }
}

fn expect_unit(reply: &DomReply) -> Result<(), DomError> {
    match reply {
        DomReply::Unit => Ok(()),
        _ => Err(DomError::Failed(
            "the engine answered a scroll request with another reply".to_owned(),
        )),
    }
}

fn rect_of(rect: DomRect) -> Rect {
    Rect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

fn engine_error(error: TabError) -> DomError {
    match error {
        TabError::UnknownFrame { .. } => DomError::Stale,
        other => DomError::Failed(other.to_string()),
    }
}

fn handle_error(error: DomError) -> String {
    match error {
        DomError::Stale => "stale node handle".to_owned(),
        DomError::Missing => "missing node".to_owned(),
        DomError::Failed(message) => message,
    }
}
