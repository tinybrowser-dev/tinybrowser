use browser::{AxNode, AxPropertyValue, AxTreeOptions, DomReply, DomRequest, TabHandle};
use cdp_protocol::FromValue as _;
use cdp_protocol::accessibility as cdp;
use cdp_protocol::dom::BackendNodeId;
use serde_json::{Value, json};

use crate::core::dispatch::{DispatchError, Outcome, dom_request, protocol_integer, reply};

pub(super) async fn execute(command: cdp::Command, tab: &TabHandle) -> Outcome {
    match command {
        // https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-enable — the domain has no events to start
        cdp::Command::Enable(_) => reply::<cdp::EnableParams>(cdp::EnableResult {}),
        cdp::Command::Disable(_) => reply::<cdp::DisableParams>(cdp::DisableResult {}),
        cdp::Command::GetFullAxTree(_) => {
            reply::<cdp::GetFullAxTreeParams>(full_ax_tree(tab).await?)
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree
async fn full_ax_tree(tab: &TabHandle) -> Result<cdp::GetFullAxTreeResult, DispatchError> {
    let reply = dom_request(
        tab,
        DomRequest::GetFullAxTree {
            options: AxTreeOptions::default(),
        },
    )
    .await?;
    let DomReply::AxTree { nodes, .. } = reply else {
        return Err(DispatchError::BadHelperReply("Accessibility.getFullAXTree"));
    };
    let nodes = nodes
        .iter()
        .map(ax_node)
        .collect::<Result<Vec<_>, DispatchError>>()?;
    Ok(cdp::GetFullAxTreeResult { nodes })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXNode
fn ax_node(node: &AxNode) -> Result<cdp::AxNode, DispatchError> {
    let mut properties = Vec::with_capacity(node.properties.len());
    for property in &node.properties {
        let Ok(name) = cdp::AxPropertyName::from_value(&Value::String(property.name.clone()))
        else {
            logging::warn!(
                target: "cdp",
                "accessibility property {} is not an AXPropertyName",
                property.name
            );
            continue;
        };
        properties.push(cdp::AxProperty {
            name,
            value: ax_property_value(&property.value)?,
        });
    }
    Ok(cdp::AxNode {
        node_id: cdp::AxNodeId(node.node_id.clone()),
        ignored: node.ignored,
        ignored_reasons: None,
        role: Some(ax_value(cdp::AxValueType::Role, json!(node.role))),
        chrome_role: None,
        name: node
            .name
            .as_ref()
            .filter(|_| !node.ignored)
            .map(|name| ax_value(cdp::AxValueType::ComputedString, json!(name))),
        description: node
            .description
            .as_ref()
            .map(|description| ax_value(cdp::AxValueType::ComputedString, json!(description))),
        value: node
            .value
            .as_ref()
            .map(|value| ax_value(cdp::AxValueType::String, json!(value))),
        properties: (!properties.is_empty()).then_some(properties),
        parent_id: node.parent_id.clone().map(cdp::AxNodeId),
        child_ids: (!node.child_ids.is_empty())
            .then(|| node.child_ids.iter().cloned().map(cdp::AxNodeId).collect()),
        backend_dom_node_id: node
            .backend_dom_node_id
            .map(|id| protocol_integer(id).map(BackendNodeId))
            .transpose()?,
        frame_id: None,
    })
}

fn ax_value(kind: cdp::AxValueType, value: serde_json::Value) -> cdp::AxValue {
    cdp::AxValue {
        r#type: kind,
        value: Some(value),
        related_nodes: None,
        sources: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXValue
fn ax_property_value(value: &AxPropertyValue) -> Result<cdp::AxValue, DispatchError> {
    Ok(match value {
        AxPropertyValue::Bool(flag) => ax_value(cdp::AxValueType::Boolean, json!(flag)),
        AxPropertyValue::Int(number) => ax_value(cdp::AxValueType::Integer, json!(number)),
        AxPropertyValue::Float(number) => ax_value(cdp::AxValueType::Number, json!(number)),
        AxPropertyValue::String(text) => ax_value(cdp::AxValueType::String, json!(text)),
        AxPropertyValue::NodeIds(ids) => cdp::AxValue {
            r#type: cdp::AxValueType::NodeList,
            value: None,
            related_nodes: Some(
                ids.iter()
                    .map(|id| {
                        Ok(cdp::AxRelatedNode {
                            backend_dom_node_id: BackendNodeId(protocol_integer(*id)?),
                            idref: None,
                            text: None,
                        })
                    })
                    .collect::<Result<Vec<_>, DispatchError>>()?,
            ),
            sources: None,
        },
    })
}
