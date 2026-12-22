use std::future::Future;
use std::sync::Arc;

use browser::{DomNode, DomReply, DomRequest, FrameId, RemoteValue, TabHandle};
use cdp_protocol::dom as cdp;
use cdp_protocol::page::FrameId as ProtocolFrameId;
use cdp_protocol::runtime::{
    ExecutionContextId, RemoteObject, RemoteObjectId, RemoteObjectSubtype, RemoteObjectType,
};

use crate::core::dispatch::{
    DispatchError, DispatchResult, Target, cdp_frame_id, dom_request, engine_id, json_string,
    protocol_integer, reply,
};
use crate::core::session::Session;
use crate::core::{FileReadError, FileReader};

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-focus
const FOCUS: &str =
    "if (!el || typeof el.focus !== 'function') return false; el.focus(); return true;";

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeNode
const REMOVE_NODE: &str =
    "if (!el || !el.parentNode) return false; el.parentNode.removeChild(el); return true;";

impl Session {
    pub(super) async fn dom(
        &mut self,
        command: cdp::Command,
        target: &Target,
    ) -> Result<DispatchResult, DispatchError> {
        let tab = target.page()?;
        match command {
            // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-enable — the domain sends no events, so no child nodes are ever pushed
            cdp::Command::Enable(_) => reply::<cdp::EnableParams>(cdp::EnableResult {}),
            cdp::Command::Disable(_) => reply::<cdp::DisableParams>(cdp::DisableResult {}),
            cdp::Command::RequestChildNodes(_) => {
                reply::<cdp::RequestChildNodesParams>(cdp::RequestChildNodesResult {})
            }
            cdp::Command::GetDocument(_) => reply::<cdp::GetDocumentParams>(document(tab).await?),
            cdp::Command::QuerySelector(params) => {
                reply::<cdp::QuerySelectorParams>(query_selector(tab, params).await?)
            }
            cdp::Command::QuerySelectorAll(params) => {
                reply::<cdp::QuerySelectorAllParams>(query_selector_all(tab, params).await?)
            }
            cdp::Command::DescribeNode(params) => {
                let node =
                    NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?;
                reply::<cdp::DescribeNodeParams>(describe_node(tab, &node).await?)
            }
            cdp::Command::GetOuterHtml(params) => {
                let node =
                    NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?;
                reply::<cdp::GetOuterHtmlParams>(outer_html(tab, &node).await?)
            }
            cdp::Command::GetAttributes(params) => {
                let node = NodeTarget::new(Some(params.node_id), None, None)?;
                reply::<cdp::GetAttributesParams>(attributes(tab, &node).await?)
            }
            cdp::Command::ResolveNode(params) => {
                let world = self.isolated_world(tab, params.execution_context_id);
                let node = NodeTarget::new(params.node_id, params.backend_node_id, None)?;
                reply::<cdp::ResolveNodeParams>(resolve_node(tab, &node, world).await?)
            }
            cdp::Command::GetNodeForLocation(params) => {
                reply::<cdp::GetNodeForLocationParams>(node_for_location(tab, &params).await?)
            }
            cdp::Command::GetBoxModel(params) => {
                let node =
                    NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?;
                reply::<cdp::GetBoxModelParams>(box_model(tab, &node).await?)
            }
            cdp::Command::GetContentQuads(params) => {
                let node =
                    NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?;
                reply::<cdp::GetContentQuadsParams>(content_quads(tab, &node).await?)
            }
            cdp::Command::ScrollIntoViewIfNeeded(params) => {
                let node =
                    NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?;
                scroll_into_view_if_needed(tab, &node).await?;
                reply::<cdp::ScrollIntoViewIfNeededParams>(cdp::ScrollIntoViewIfNeededResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-focus
            cdp::Command::Focus(params) => {
                let node =
                    NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?
                        .required()?;
                run_mutation(tab, &node, FOCUS).await?;
                reply::<cdp::FocusParams>(cdp::FocusResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setAttributeValue
            cdp::Command::SetAttributeValue(params) => {
                let node = NodeTarget::new(Some(params.node_id), None, None)?;
                let action = format!(
                    "if (!el || typeof el.setAttribute !== 'function') return false; el.setAttribute({}, {}); return true;",
                    json_string(&params.name),
                    json_string(&params.value),
                );
                run_mutation(tab, &node, &action).await?;
                reply::<cdp::SetAttributeValueParams>(cdp::SetAttributeValueResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeAttribute
            cdp::Command::RemoveAttribute(params) => {
                let node = NodeTarget::new(Some(params.node_id), None, None)?;
                let action = format!(
                    "if (!el || typeof el.removeAttribute !== 'function') return false; el.removeAttribute({}); return true;",
                    json_string(&params.name),
                );
                run_mutation(tab, &node, &action).await?;
                reply::<cdp::RemoveAttributeParams>(cdp::RemoveAttributeResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeNode
            cdp::Command::RemoveNode(params) => {
                let node = NodeTarget::new(Some(params.node_id), None, None)?;
                run_mutation(tab, &node, REMOVE_NODE).await?;
                reply::<cdp::RemoveNodeParams>(cdp::RemoveNodeResult {})
            }
            cdp::Command::SetFileInputFiles(params) => {
                set_file_input_files(tab, params, Arc::clone(&self.files)).await?;
                reply::<cdp::SetFileInputFilesParams>(cdp::SetFileInputFilesResult {})
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
    fn isolated_world(
        &self,
        tab: &TabHandle,
        context: Option<ExecutionContextId>,
    ) -> Option<String> {
        self.isolated_contexts
            .get(&context?)
            .filter(|(owner, _, _)| *owner == tab.id())
            .map(|(_, _, name)| name.clone())
    }
}

struct NodeTarget {
    node: Option<u64>,
    backend: Option<u64>,
    object: Option<String>,
}

#[derive(Clone, Copy)]
enum TargetNode {
    Default,
    Node(u64),
    Missing,
}

impl NodeTarget {
    fn new(
        node: Option<cdp::NodeId>,
        backend: Option<cdp::BackendNodeId>,
        object: Option<RemoteObjectId>,
    ) -> Result<Self, DispatchError> {
        Ok(Self {
            node: node.map(|id| engine_id(id.0, "nodeId")).transpose()?,
            backend: backend
                .map(|id| engine_id(id.0, "backendNodeId"))
                .transpose()?,
            object: object.map(|id| id.0),
        })
    }

    fn required(self) -> Result<Self, DispatchError> {
        if self.object.is_none() && self.backend.is_none() && self.node.is_none() {
            return Err(DispatchError::InvalidParams(
                "nodeId, backendNodeId, or objectId".to_owned(),
            ));
        }
        Ok(self)
    }

    async fn resolve(&self, tab: &TabHandle) -> Result<TargetNode, DispatchError> {
        if let Some(object_id) = &self.object {
            let reply = dom_request(
                tab,
                DomRequest::ResolveObject {
                    object_id: object_id.clone(),
                },
            )
            .await?;
            let DomReply::NodeId { node_id } = reply else {
                return Err(DispatchError::BadHelperReply("DOM"));
            };
            return Ok(if node_id == 0 {
                TargetNode::Missing
            } else {
                TargetNode::Node(node_id)
            });
        }
        match self.backend.or(self.node) {
            Some(id) => Ok(TargetNode::Node(id)),
            None => Ok(TargetNode::Default),
        }
    }

    async fn with<T, F, Fut>(
        &self,
        tab: &TabHandle,
        on_missing: impl FnOnce() -> Result<T, DispatchError>,
        run: F,
    ) -> Result<T, DispatchError>
    where
        F: FnOnce(u64) -> Fut,
        Fut: Future<Output = Result<T, DispatchError>>,
    {
        let node = match self.resolve(tab).await? {
            TargetNode::Default => 0,
            TargetNode::Node(id) => id,
            TargetNode::Missing => return on_missing(),
        };
        run(node).await
    }

    async fn with_inspector_node<T, F, Fut>(
        &self,
        tab: &TabHandle,
        run: F,
    ) -> Result<T, DispatchError>
    where
        F: FnOnce(u64) -> Fut,
        Fut: Future<Output = Result<T, DispatchError>>,
    {
        let node = inspector_node(self.resolve(tab).await?)?;
        run(node).await
    }
}

fn missing_node() -> DispatchError {
    DispatchError::Failed("Could not find node with given id".to_owned())
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_dom_agent.cc — an absent identifier is invalid params, a zero or unknown id is a missing node
fn inspector_node(target: TargetNode) -> Result<u64, DispatchError> {
    match target {
        TargetNode::Node(id) if id != 0 => Ok(id),
        TargetNode::Node(_) | TargetNode::Missing => Err(missing_node()),
        TargetNode::Default => Err(DispatchError::InvalidParams(
            "Either nodeId, backendNodeId or objectId must be specified".to_owned(),
        )),
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getDocument
async fn document(tab: &TabHandle) -> Result<cdp::GetDocumentResult, DispatchError> {
    let reply = dom_request(tab, DomRequest::GetDocument).await?;
    let DomReply::Document { root } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.getDocument"));
    };
    Ok(cdp::GetDocumentResult {
        root: document_node(&root)?,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-Node
fn node_base(node: &DomNode) -> Result<cdp::Node, DispatchError> {
    Ok(cdp::Node {
        node_id: cdp::NodeId(protocol_integer(node.node_id)?),
        parent_id: None,
        backend_node_id: cdp::BackendNodeId(protocol_integer(node.backend_node_id)?),
        node_type: i64::from(node.node_type),
        node_name: node.node_name.clone(),
        local_name: node.local_name.clone().unwrap_or_default(),
        node_value: node.node_value.clone(),
        child_node_count: Some(i64::from(node.child_node_count)),
        children: None,
        attributes: None,
        document_url: None,
        base_url: None,
        public_id: None,
        system_id: None,
        internal_subset: None,
        xml_version: None,
        name: None,
        value: None,
        pseudo_type: None,
        pseudo_identifier: None,
        shadow_root_type: None,
        frame_id: None,
        content_document: None,
        shadow_roots: None,
        template_content: None,
        pseudo_elements: None,
        imported_document: None,
        distributed_nodes: None,
        is_svg: None,
        compatibility_mode: None,
        assigned_slot: None,
        is_scrollable: None,
        affected_by_starting_styles: None,
        adopted_style_sheets: None,
        ad_provenance: None,
    })
}

// https://dom.spec.whatwg.org/#dom-node-nodetype
const ELEMENT_NODE: u16 = 1;
const DOCUMENT_NODE: u16 = 9;

fn document_node(node: &DomNode) -> Result<cdp::Node, DispatchError> {
    let mut entry = node_base(node)?;
    match node.node_type {
        ELEMENT_NODE => {
            entry.node_value = String::new();
            entry.attributes = Some(node.attributes.clone());
        }
        DOCUMENT_NODE => {
            entry.node_value = String::new();
            entry.document_url.clone_from(&node.document_url);
            entry.base_url.clone_from(&node.base_url);
            entry.compatibility_mode = node
                .compatibility_mode
                .as_deref()
                .map(compatibility_mode)
                .transpose()?;
        }
        _ => {}
    }
    if !node.children.is_empty() {
        entry.children = Some(
            node.children
                .iter()
                .map(document_node)
                .collect::<Result<Vec<_>, DispatchError>>()?,
        );
    }
    Ok(entry)
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-CompatibilityMode
fn compatibility_mode(mode: &str) -> Result<cdp::CompatibilityMode, DispatchError> {
    match mode {
        "NoQuirks" => Ok(cdp::CompatibilityMode::NoQuirksMode),
        "LimitedQuirks" => Ok(cdp::CompatibilityMode::LimitedQuirksMode),
        "Quirks" => Ok(cdp::CompatibilityMode::QuirksMode),
        _ => Err(DispatchError::BadHelperReply("DOM.getDocument")),
    }
}

fn described_node(node: &DomNode) -> Result<cdp::Node, DispatchError> {
    let mut entry = node_base(node)?;
    if node.node_type == ELEMENT_NODE {
        entry.attributes = Some(node.attributes.clone());
    }
    Ok(entry)
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelector
async fn query_selector(
    tab: &TabHandle,
    params: cdp::QuerySelectorParams,
) -> Result<cdp::QuerySelectorResult, DispatchError> {
    let reply = dom_request(
        tab,
        DomRequest::QuerySelector {
            node: engine_id(params.node_id.0, "nodeId")?,
            selector: params.selector,
        },
    )
    .await?;
    let DomReply::NodeId { node_id } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.querySelector"));
    };
    Ok(cdp::QuerySelectorResult {
        node_id: cdp::NodeId(protocol_integer(node_id)?),
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelectorAll
async fn query_selector_all(
    tab: &TabHandle,
    params: cdp::QuerySelectorAllParams,
) -> Result<cdp::QuerySelectorAllResult, DispatchError> {
    let reply = dom_request(
        tab,
        DomRequest::QuerySelectorAll {
            node: engine_id(params.node_id.0, "nodeId")?,
            selector: params.selector,
        },
    )
    .await?;
    let DomReply::NodeIds { node_ids } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.querySelectorAll"));
    };
    Ok(cdp::QuerySelectorAllResult {
        node_ids: node_ids
            .into_iter()
            .map(|id| protocol_integer(id).map(cdp::NodeId))
            .collect::<Result<Vec<_>, DispatchError>>()?,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-describeNode
async fn describe_node(
    tab: &TabHandle,
    target: &NodeTarget,
) -> Result<cdp::DescribeNodeResult, DispatchError> {
    let reply = target
        .with_inspector_node(tab, |node| {
            dom_request(tab, DomRequest::DescribeNode { node })
        })
        .await?;
    let DomReply::Described { node } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.describeNode"));
    };
    let Some(node) = node.as_ref() else {
        return Err(missing_node());
    };
    Ok(cdp::DescribeNodeResult {
        node: described_node(node)?,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getOuterHTML
async fn outer_html(
    tab: &TabHandle,
    target: &NodeTarget,
) -> Result<cdp::GetOuterHtmlResult, DispatchError> {
    let reply = target
        .with_inspector_node(tab, |node| {
            dom_request(tab, DomRequest::GetOuterHtml { node })
        })
        .await?;
    let DomReply::OuterHtml { outer_html } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.getOuterHTML"));
    };
    Ok(cdp::GetOuterHtmlResult { outer_html })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getAttributes
async fn attributes(
    tab: &TabHandle,
    target: &NodeTarget,
) -> Result<cdp::GetAttributesResult, DispatchError> {
    let reply = target
        .with(
            tab,
            || Err(missing_node()),
            |node| dom_request(tab, DomRequest::GetAttributes { node }),
        )
        .await?;
    let DomReply::Attributes { attributes } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.getAttributes"));
    };
    Ok(cdp::GetAttributesResult { attributes })
}

fn undefined_object() -> RemoteObject {
    RemoteObject {
        r#type: RemoteObjectType::Undefined,
        subtype: None,
        class_name: None,
        value: None,
        unserializable_value: None,
        description: None,
        deep_serialized_value: None,
        object_id: None,
        preview: None,
        custom_preview: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
async fn resolve_node(
    tab: &TabHandle,
    target: &NodeTarget,
    world: Option<String>,
) -> Result<cdp::ResolveNodeResult, DispatchError> {
    target
        .with(
            tab,
            || {
                Ok(cdp::ResolveNodeResult {
                    object: undefined_object(),
                })
            },
            |node| async move {
                let reply = dom_request(tab, DomRequest::ResolveNode { node, world }).await?;
                let DomReply::Resolved { object } = reply else {
                    return Err(DispatchError::BadHelperReply("DOM.resolveNode"));
                };
                let object = object.map_or_else(undefined_object, |object| RemoteObject {
                    r#type: RemoteObjectType::Object,
                    subtype: Some(RemoteObjectSubtype::Node),
                    class_name: Some(object.class_name),
                    description: Some(object.description),
                    object_id: Some(RemoteObjectId(object.object_id)),
                    ..undefined_object()
                });
                Ok(cdp::ResolveNodeResult { object })
            },
        )
        .await
}

fn location_coordinate(value: i64, name: &str) -> Result<f64, DispatchError> {
    i32::try_from(value)
        .map(f64::from)
        .map_err(|_| DispatchError::InvalidParams(name.to_owned()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getNodeForLocation
async fn node_for_location(
    tab: &TabHandle,
    params: &cdp::GetNodeForLocationParams,
) -> Result<cdp::GetNodeForLocationResult, DispatchError> {
    let reply = dom_request(
        tab,
        DomRequest::GetNodeForLocation {
            x: location_coordinate(params.x, "x")?,
            y: location_coordinate(params.y, "y")?,
        },
    )
    .await?;
    let DomReply::NodeForLocation { node_id } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.getNodeForLocation"));
    };
    if node_id == 0 {
        return Err(DispatchError::Failed(
            "No node found at given location".to_owned(),
        ));
    }
    let id = protocol_integer(node_id)?;
    Ok(cdp::GetNodeForLocationResult {
        backend_node_id: cdp::BackendNodeId(id),
        frame_id: ProtocolFrameId(cdp_frame_id(tab.id(), FrameId::MAIN)),
        node_id: Some(cdp::NodeId(id)),
    })
}

fn box_model_unavailable() -> DispatchError {
    DispatchError::Failed("Could not compute box model.".into())
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getBoxModel
async fn box_model(
    tab: &TabHandle,
    target: &NodeTarget,
) -> Result<cdp::GetBoxModelResult, DispatchError> {
    let reply = target
        .with_inspector_node(tab, |node| {
            dom_request(tab, DomRequest::GetBoxModel { node })
        })
        .await?;
    let DomReply::BoxModel { model } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.getBoxModel"));
    };
    let model = model.ok_or_else(box_model_unavailable)?;
    Ok(cdp::GetBoxModelResult {
        model: cdp::BoxModel {
            content: model.content.to_vec(),
            padding: model.padding.to_vec(),
            border: model.border.to_vec(),
            margin: model.margin.to_vec(),
            width: model.width,
            height: model.height,
            shape_outside: None,
        },
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getContentQuads
async fn content_quads(
    tab: &TabHandle,
    target: &NodeTarget,
) -> Result<cdp::GetContentQuadsResult, DispatchError> {
    target
        .with_inspector_node(tab, |node| async move {
            let reply = dom_request(tab, DomRequest::GetContentQuads { node }).await?;
            let DomReply::ContentQuads { quads } = reply else {
                return Err(DispatchError::BadHelperReply("DOM.getContentQuads"));
            };
            Ok(cdp::GetContentQuadsResult {
                quads: quads.iter().map(|quad| quad.to_vec()).collect(),
            })
        })
        .await
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-scrollIntoViewIfNeeded
async fn scroll_into_view_if_needed(
    tab: &TabHandle,
    target: &NodeTarget,
) -> Result<(), DispatchError> {
    target
        .with(
            tab,
            || Ok(()),
            |node| async move {
                let reply = dom_request(tab, DomRequest::ScrollIntoViewIfNeeded { node }).await?;
                let DomReply::Unit = reply else {
                    return Err(DispatchError::BadHelperReply("DOM.scrollIntoViewIfNeeded"));
                };
                Ok(())
            },
        )
        .await
}

async fn object_id(tab: &TabHandle, target: &NodeTarget) -> Result<String, DispatchError> {
    if let Some(object_id) = &target.object {
        return Ok(object_id.clone());
    }
    let reply = target
        .with(
            tab,
            || Err(missing_node()),
            |node| dom_request(tab, DomRequest::ResolveNode { node, world: None }),
        )
        .await?;
    let DomReply::Resolved { object } = reply else {
        return Err(DispatchError::BadHelperReply("DOM.resolveNode"));
    };
    object
        .map(|object| object.object_id)
        .ok_or_else(missing_node)
}

async fn run_mutation(
    tab: &TabHandle,
    target: &NodeTarget,
    action: &str,
) -> Result<(), DispatchError> {
    let owned = target.object.is_none();
    let object_id = object_id(tab, target).await?;
    let cleanup = if owned {
        format!("delete host.__tb_handles[{}];", json_string(&object_id))
    } else {
        String::new()
    };
    let script = format!(
        "(() => {{ const el = host.__tb_handles[{}]; try {{ {action} }} finally {{ {cleanup} }} }})()",
        json_string(&object_id),
    );
    let reply = tab
        .execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::MAIN,
            source: browser::ScriptSource::BrowserStrict(&script),
            timeout: None,
        })
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    if !matches!(reply, RemoteValue::Bool(true)) {
        return Err(missing_node());
    }
    Ok(())
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles
async fn set_file_input_files(
    tab: &TabHandle,
    params: cdp::SetFileInputFilesParams,
    files: Arc<dyn FileReader>,
) -> Result<(), DispatchError> {
    let target =
        NodeTarget::new(params.node_id, params.backend_node_id, params.object_id)?.required()?;
    let files = files
        .read_files(params.files)
        .await
        .map_err(|error| match error {
            FileReadError::Failed(message) => DispatchError::Failed(message),
            FileReadError::Invalid(message) => DispatchError::InvalidParams(message),
        })?;
    let files_json = serde_json::Value::Array(files).to_string();
    let action = format!(
        "if (!el || el.nodeType !== 1 || el.tagName !== 'INPUT' || el.type !== 'file') return false; \
         return host.__tbWebDriverUpload(el, {files_json}, false, false) === 'ok';"
    );
    run_mutation(tab, &target, &action).await
}

#[cfg(test)]
mod tests {
    use super::{TargetNode, inspector_node};

    #[test]
    fn inspector_node_rejects_a_zero_or_absent_identifier() {
        assert_eq!(inspector_node(TargetNode::Node(7)).expect("bound node"), 7);

        let zero = inspector_node(TargetNode::Node(0)).expect_err("zero node id");
        assert_eq!(zero.code(), -32000);
        assert_eq!(
            zero.message("DOM.describeNode"),
            "Could not find node with given id"
        );

        let missing = inspector_node(TargetNode::Missing).expect_err("missing node");
        assert_eq!(missing.code(), -32000);
        assert_eq!(
            missing.message("DOM.describeNode"),
            "Could not find node with given id"
        );

        let absent = inspector_node(TargetNode::Default).expect_err("absent identifier");
        assert_eq!(absent.code(), -32602);
        assert_eq!(
            absent.message("DOM.describeNode"),
            "Invalid params: Either nodeId, backendNodeId or objectId must be specified"
        );
    }
}
