// https://chromedevtools.github.io/devtools-protocol/tot/DOM/

use blitz_dom::BoxArea;
use std::collections::HashMap;

use blitz_dom::NodeData;
use markup5ever::interface::QuirksMode;

use super::Document;
use crate::dom::serialization::{
    HtmlOutput, SerializedShadowRoots, serialize_html_children, serialize_html_outer,
    serialize_xml_children, serialize_xml_element, splice_before_close_tag,
};
use crate::dom::tree::{NodeId, qualified_name};
use crate::dom_string::DomString;
use crate::engine::input::FrameInput;
use crate::js::World;
use crate::{
    AxTreeOptions, DomBoxModel, DomNode, DomNodeState, DomRect, DomReply, DomRequest,
    DomStyleSheet, Parsed, TabError,
};

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
pub(crate) fn element_outer_html(world: &World, node: NodeId) -> Option<DomString> {
    let parsed = world.document(node)?;
    let element = parsed
        .document
        .base
        .get_node(node.node)?
        .data
        .downcast_element()?;
    let name = element.name.clone();
    let attributes = element.attrs.iter().cloned().collect::<Vec<_>>();
    let contents = parsed.document.template_owner(node.node);
    let html = parsed.content_type == "text/html";
    let markup = if html {
        serialize_html_outer(&parsed.document, node.node, &name, &attributes)
    } else {
        let mut output = HtmlOutput::default();
        serialize_xml_element(&parsed.document, node.node, &name, &attributes, &mut output);
        output.finish()
    };
    let Some((document, fragment)) = contents else {
        return Some(markup);
    };
    let contents_id = NodeId {
        document,
        node: fragment,
    };
    let children = world
        .with_document(contents_id, |parsed| {
            if html {
                serialize_html_children(
                    &parsed.document,
                    fragment,
                    SerializedShadowRoots::default(),
                )
            } else {
                serialize_xml_children(&parsed.document, fragment)
            }
        })
        .unwrap_or_default();
    Some(splice_before_close_tag(markup, &children))
}

impl Document {
    // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
    pub(crate) fn resolve_action_origin(
        &mut self,
        origin: &crate::ActionOrigin,
        offset: [f64; 2],
        pointer_id: Option<&str>,
    ) -> Result<Result<crate::ResolvedActionOrigin, crate::ActionOriginError>, TabError> {
        let vw = if self.viewport.width > 0 {
            f64::from(self.viewport.width)
        } else {
            800.0
        };
        let vh = if self.viewport.height > 0 {
            f64::from(self.viewport.height)
        } else {
            600.0
        };
        let from = match pointer_id {
            Some(id) => {
                self.ensure_js()?;
                self.js
                    .get()
                    .map(|js| js.pointer_pos(id))
                    .transpose()
                    .map_err(TabError::from)?
                    .unwrap_or([0.0, 0.0])
            }
            None => [0.0, 0.0],
        };
        let [x, y] = match origin {
            crate::ActionOrigin::Viewport => offset,
            crate::ActionOrigin::Pointer { id } => {
                let start = if pointer_id == Some(id.as_str()) {
                    from
                } else {
                    self.ensure_js()?;
                    self.js
                        .get()
                        .map(|js| js.pointer_pos(id))
                        .transpose()
                        .map_err(TabError::from)?
                        .unwrap_or([0.0, 0.0])
                };
                [start[0] + offset[0], start[1] + offset[1]]
            }
            crate::ActionOrigin::Element(element_ref) => {
                let node = match self.resolve_action_element(element_ref) {
                    Ok(node) => node,
                    Err(err) => return Ok(Err(err)),
                };
                let center = self.in_view_center(node, vw, vh);
                [center[0] + offset[0], center[1] + offset[1]]
            }
        };
        if x < 0.0 || y < 0.0 || x > vw || y > vh {
            return Ok(Err(crate::ActionOriginError::MoveTargetOutOfBounds));
        }
        Ok(Ok(crate::ResolvedActionOrigin {
            target: [x, y],
            from,
        }))
    }

    fn resolve_action_element(
        &self,
        element_ref: &crate::ActionElementRef,
    ) -> Result<NodeId, crate::ActionOriginError> {
        match element_ref {
            crate::ActionElementRef::Classic(remote) => {
                let world = self.world.borrow();
                let Some(node) = world.node_for_remote(*remote) else {
                    return Err(crate::ActionOriginError::Stale);
                };
                let Some(parsed) = world.document(node) else {
                    return Err(crate::ActionOriginError::Stale);
                };
                let base = &parsed.document.base;
                if !crate::dom::tree::is_connected(base, node.node) {
                    return Err(crate::ActionOriginError::Stale);
                }
                let Some(raw) = base.get_node(node.node) else {
                    return Err(crate::ActionOriginError::Stale);
                };
                match raw.data {
                    NodeData::Element(_) => Ok(node),
                    NodeData::ShadowRoot { .. } => Err(crate::ActionOriginError::NoSuchElement),
                    _ => Err(crate::ActionOriginError::Stale),
                }
            }
            crate::ActionElementRef::BidiShared { shared_id, context } => {
                const SEP: &str = "_n_";
                let Some(at) = shared_id.rfind(SEP) else {
                    return Err(crate::ActionOriginError::NoSuchNode);
                };
                if &shared_id[..at] != context {
                    return Err(crate::ActionOriginError::NoSuchNode);
                }
                let suffix = &shared_id[at + SEP.len()..];
                if let Some(js) = self.js.get()
                    && js.has_bidi_attr_shared_id(shared_id)
                {
                    return Err(crate::ActionOriginError::NoSuchElement);
                }
                if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(crate::ActionOriginError::NoSuchNode);
                }
                let Ok(remote) = suffix.parse::<u64>() else {
                    return Err(crate::ActionOriginError::NoSuchNode);
                };
                let world = self.world.borrow();
                let Some(node) = world.node_for_remote(remote) else {
                    return Err(crate::ActionOriginError::NoSuchNode);
                };
                let Some(parsed) = world.document(node) else {
                    return Err(crate::ActionOriginError::NoSuchNode);
                };
                let Some(raw) = parsed.document.base.get_node(node.node) else {
                    return Err(crate::ActionOriginError::NoSuchNode);
                };
                if matches!(raw.data, NodeData::Element(_)) {
                    Ok(node)
                } else {
                    Err(crate::ActionOriginError::NoSuchElement)
                }
            }
        }
    }

    fn in_view_center(&self, node: NodeId, vw: f64, vh: f64) -> [f64; 2] {
        let world = self.world.borrow();
        let rects = crate::js::element_client_rects(&world, node);
        let chosen = rects
            .iter()
            .copied()
            .find(|&(_, _, w, h)| w != 0.0 && h != 0.0)
            .or_else(|| rects.first().copied())
            .or_else(|| crate::js::bounding_rect(&rects))
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        let (rx, ry, rw, rh) = chosen;
        let left = rx.min(rx + rw).max(0.0);
        let right = rx.max(rx + rw).min(vw);
        let top = ry.min(ry + rh).max(0.0);
        let bottom = ry.max(ry + rh).min(vh);
        [
            f64::midpoint(left, right).floor(),
            f64::midpoint(top, bottom).floor(),
        ]
    }

    // https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
    pub(crate) fn dispatch_input(
        &mut self,
        input: &FrameInput,
        timeout: Option<std::time::Duration>,
    ) -> Result<bool, TabError> {
        self.ensure_js()?;
        let deadline = timeout.map(super::remote_script_deadline);
        let result = self
            .js
            .get()
            .ok_or(TabError::Script(crate::ScriptFailure::HostMissing))?
            .dispatch_input(input, deadline)
            .map_err(TabError::from);
        self.adopt_js_work();
        result
    }

    pub(crate) fn dom(&mut self, request: &DomRequest) -> Result<DomReply, TabError> {
        match request {
            DomRequest::GetDocument => self.dom_document(),
            DomRequest::QuerySelector { node, selector } => self.dom_query(*node, selector, false),
            DomRequest::QuerySelectorAll { node, selector } => {
                self.dom_query(*node, selector, true)
            }
            DomRequest::DescribeNode { node } => Ok(DomReply::Described {
                node: self.dom_describe(*node),
            }),
            DomRequest::GetOuterHtml { node } => self.dom_outer_html(*node),
            DomRequest::GetAttributes { node } => self.dom_attributes(*node),
            DomRequest::ResolveNode { node, world } => self.dom_resolve(*node, world.as_deref()),
            DomRequest::ResolveObject { object_id } => self.dom_resolve_object(object_id),
            DomRequest::GetNodeForLocation { x, y } => Ok(self.dom_node_for_location(*x, *y)),
            DomRequest::GetBoxModel { node } => Ok(self.dom_box_model(*node)),
            DomRequest::GetContentQuads { node } => Ok(self.dom_content_quads(*node)),
            DomRequest::ScrollIntoViewIfNeeded { node } => {
                Ok(self.dom_scroll_into_view_if_needed(*node))
            }
            DomRequest::GetComputedStyle { node } => Ok(self.dom_computed_style(*node)),
            DomRequest::GetStyleSheets => Ok(self.dom_style_sheets()),
            DomRequest::GetStorageKey => Ok(self.dom_storage_key()),
            DomRequest::GetFullAxTree { options } => self.dom_full_ax_tree(options),
            DomRequest::GetAxNode { node } => Ok(self.dom_ax_node(*node)),
            DomRequest::GetViewportBox { node } => Ok(self.dom_viewport_box(*node)),
            DomRequest::GetViewportQuads { node } => Ok(self.dom_viewport_quads(*node)),
            DomRequest::GetNodeState { node } => Ok(self.dom_node_state(*node)),
            DomRequest::FocusNode { node } => self.dom_focus_node(*node),
        }
    }

    fn node_by_remote(&self, remote: u64) -> Option<NodeId> {
        self.world.borrow().node_for_remote(remote)
    }

    fn target_node(&self, remote: u64) -> Option<NodeId> {
        if remote == 0 {
            self.world.borrow().main_document_root()
        } else {
            self.node_by_remote(remote)
        }
    }

    fn remote_id(&self, node: NodeId) -> u64 {
        self.world.borrow_mut().remote_id(node)
    }

    fn missing_node() -> TabError {
        TabError::Dom {
            message: "Could not find node with given id".to_owned(),
        }
    }

    fn dom_document(&self) -> Result<DomReply, TabError> {
        let Some(root) = self.world.borrow().main_document_root() else {
            return Err(TabError::Dom {
                message: "no document".to_owned(),
            });
        };
        let mut nodes = Vec::new();
        {
            let world = self.world.borrow();
            world
                .with_document(root, |parsed| collect_nodes(parsed, root, &mut nodes))
                .ok_or_else(|| TabError::Dom {
                    message: "no document".to_owned(),
                })?;
        }
        let mut ids = HashMap::with_capacity(nodes.len());
        {
            let mut world = self.world.borrow_mut();
            for node in nodes {
                ids.insert(node, world.remote_id(node));
            }
        }
        let world = self.world.borrow();
        let root = world
            .with_document(root, |parsed| dom_node(&world, parsed, root, &ids))
            .flatten()
            .ok_or_else(|| TabError::Dom {
                message: "no document".to_owned(),
            })?;
        Ok(DomReply::Document { root })
    }

    fn dom_query(&self, scope: u64, selector: &str, all: bool) -> Result<DomReply, TabError> {
        let Some(scope) = self.node_by_remote(scope) else {
            return Ok(if all {
                DomReply::NodeIds {
                    node_ids: Vec::new(),
                }
            } else {
                DomReply::NodeId { node_id: 0 }
            });
        };
        let selector = crate::js::selector_matching_elements(selector);
        if all {
            let found = {
                let world = self.world.borrow();
                world.with_document(scope, |parsed| {
                    parsed
                        .document
                        .base
                        .query_selector_all_in(scope.node, &selector)
                        .map(|nodes| {
                            nodes
                                .into_iter()
                                .map(|node| NodeId {
                                    document: scope.document,
                                    node,
                                })
                                .collect::<Vec<_>>()
                        })
                        .map_err(|_error| TabError::Dom {
                            message: "Invalid selector".to_owned(),
                        })
                })
            };
            let Some(found) = found else {
                return Ok(DomReply::NodeIds {
                    node_ids: Vec::new(),
                });
            };
            Ok(DomReply::NodeIds {
                node_ids: found?
                    .into_iter()
                    .map(|node| self.remote_id(node))
                    .collect(),
            })
        } else {
            let found = {
                let world = self.world.borrow();
                world.with_document(scope, |parsed| {
                    parsed
                        .document
                        .base
                        .query_selector_in(scope.node, &selector)
                        .map(|node| {
                            node.map(|node| NodeId {
                                document: scope.document,
                                node,
                            })
                        })
                        .map_err(|_error| TabError::Dom {
                            message: "Invalid selector".to_owned(),
                        })
                })
            };
            let Some(found) = found else {
                return Ok(DomReply::NodeId { node_id: 0 });
            };
            Ok(DomReply::NodeId {
                node_id: found?.map_or(0, |node| self.remote_id(node)),
            })
        }
    }

    fn dom_describe(&self, remote: u64) -> Option<DomNode> {
        let node = self.target_node(remote)?;
        let id = self.remote_id(node);
        let world = self.world.borrow();
        world
            .with_document(node, |parsed| describe_node(parsed, node, id))
            .flatten()
    }

    fn dom_outer_html(&self, remote: u64) -> Result<DomReply, TabError> {
        let node = self.node_by_remote(remote).ok_or_else(Self::missing_node)?;
        let element = {
            let world = self.world.borrow();
            world
                .with_document(node, |parsed| {
                    let base = &parsed.document.base;
                    match &base.get_node(node.node)?.data {
                        NodeData::Document(_) => Some(
                            base.get_node(node.node)?
                                .children_iter(base.tree())
                                .find(|child| {
                                    base.get_node(*child)
                                        .is_some_and(|node| node.data.downcast_element().is_some())
                                })
                                .map(|child| NodeId {
                                    document: node.document,
                                    node: child,
                                }),
                        ),
                        NodeData::Element(_) => Some(Some(node)),
                        _ => Some(None),
                    }
                })
                .ok_or_else(Self::missing_node)?
        };
        let Some(Some(element)) = element else {
            let is_document = {
                let world = self.world.borrow();
                world
                    .with_document(node, |parsed| {
                        parsed
                            .document
                            .base
                            .get_node(node.node)
                            .is_some_and(|node| matches!(node.data, NodeData::Document(_)))
                    })
                    .unwrap_or(false)
            };
            if is_document {
                return Ok(DomReply::OuterHtml {
                    outer_html: String::new(),
                });
            }
            return Err(TabError::Dom {
                message: "Node does not support outerHTML".to_owned(),
            });
        };
        let markup = {
            let world = self.world.borrow();
            element_outer_html(&world, element)
        }
        .ok_or_else(|| TabError::Dom {
            message: "Node does not support outerHTML".to_owned(),
        })?;
        Ok(DomReply::OuterHtml {
            outer_html: markup.to_string_lossy().into_owned(),
        })
    }

    fn dom_attributes(&self, remote: u64) -> Result<DomReply, TabError> {
        let node = self.node_by_remote(remote).ok_or_else(Self::missing_node)?;
        let world = self.world.borrow();
        let element = world
            .with_document(node, |parsed| {
                parsed
                    .document
                    .base
                    .get_node(node.node)
                    .map(|node| node.data.downcast_element().map(element_attributes))
            })
            .flatten()
            .ok_or_else(Self::missing_node)?;
        element.map_or_else(
            || {
                Err(TabError::Dom {
                    message: "Node is not an Element".to_owned(),
                })
            },
            |attributes| Ok(DomReply::Attributes { attributes }),
        )
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
    fn dom_resolve(&mut self, remote: u64, world: Option<&str>) -> Result<DomReply, TabError> {
        let Some(node) = self.target_node(remote) else {
            return Ok(DomReply::Resolved { object: None });
        };
        if let Some(name) = world {
            self.ensure_isolated(name)?;
        }
        let realm = match world {
            Some(name) => match self.isolated_realm(name) {
                Some(realm) => realm,
                None => return Ok(DomReply::Resolved { object: None }),
            },
            None => match self.js.get() {
                Some(realm) => realm,
                None => return Ok(DomReply::Resolved { object: None }),
            },
        };
        let object = realm.intern_node(node).map_err(|error| TabError::Dom {
            message: error.to_string(),
        })?;
        Ok(DomReply::Resolved {
            object: Some(object),
        })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
    fn dom_resolve_object(&self, object_id: &str) -> Result<DomReply, TabError> {
        let mut node = None;
        for realm in self
            .js
            .get()
            .into_iter()
            .chain(self.isolated_js.values().map(|(_, realm)| realm))
        {
            node = realm
                .node_for_handle(object_id)
                .map_err(|error| TabError::Dom {
                    message: error.to_string(),
                })?;
            if node.is_some() {
                break;
            }
        }
        Ok(DomReply::NodeId {
            node_id: node.map_or(0, |node| self.remote_id(node)),
        })
    }

    fn dom_node_for_location(&self, x: f64, y: f64) -> DomReply {
        let node = {
            let world = self.world.borrow();
            let Some(root) = world.main_document_root() else {
                return DomReply::NodeForLocation { node_id: 0 };
            };
            crate::js::element_at_point(&world, root, x, y)
        };
        DomReply::NodeForLocation {
            node_id: node.map_or(0, |node| self.remote_id(node)),
        }
    }

    fn dom_box_model(&self, remote: u64) -> DomReply {
        let Some(node) = self.target_node(remote) else {
            return DomReply::BoxModel { model: None };
        };
        let world = self.world.borrow();
        let quad = |area| {
            let quads = crate::js::element_client_quads(&world, node, area);
            enclosing_quad(&quads)
        };
        let size = crate::js::with_boxes(&world, node, |base| {
            base.get_layout_bounding_rect(node.node)
        })
        .flatten();
        let model = size.and_then(|size| {
            Some(DomBoxModel {
                content: quad(BoxArea::Content)?,
                padding: quad(BoxArea::Padding)?,
                border: quad(BoxArea::Border)?,
                margin: quad(BoxArea::Margin)?,
                width: round_extent(size.width),
                height: round_extent(size.height),
            })
        });
        DomReply::BoxModel { model }
    }

    fn dom_content_quads(&self, remote: u64) -> DomReply {
        let Some(node) = self.target_node(remote) else {
            return DomReply::ContentQuads { quads: Vec::new() };
        };
        let world = self.world.borrow();
        let quads = crate::js::element_client_quads(&world, node, BoxArea::Border);
        DomReply::ContentQuads { quads }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-scrollIntoViewIfNeeded
    fn dom_scroll_into_view_if_needed(&self, remote: u64) -> DomReply {
        let Some(node) = self.target_node(remote) else {
            return DomReply::Unit;
        };
        let world = self.world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return DomReply::Unit;
        };
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        let base = &parsed.document.base;
        if base
            .get_node(node.node)
            .is_some_and(|n| n.has_boxes(base.tree(), base.styles()))
        {
            parsed.document.base.scroll_into_view(
                node.node,
                blitz_dom::ScrollBehavior::Instant,
                blitz_dom::ScrollLogicalPosition::Center,
                blitz_dom::ScrollLogicalPosition::Center,
                blitz_dom::ScrollIntoViewContainer::All,
            );
        }
        DomReply::Unit
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-getComputedStyleForNode
    fn dom_computed_style(&self, remote: u64) -> DomReply {
        let Some(node) = self.node_by_remote(remote) else {
            return DomReply::ComputedStyle {
                properties: Vec::new(),
            };
        };
        let world = self.world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return DomReply::ComputedStyle {
                properties: Vec::new(),
            };
        };
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        let names = parsed
            .document
            .base
            .computed_style_property_names(node.node, None);
        let properties = names
            .into_iter()
            .map(|name| {
                let value = parsed.document.base.resolved_style_value(node.node, &name);
                (name, value)
            })
            .collect();
        DomReply::ComputedStyle { properties }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/CSS/#event-styleSheetAdded
    fn dom_style_sheets(&self) -> DomReply {
        let world = self.world.borrow();
        let Some(parsed) = world.main_document() else {
            return DomReply::StyleSheets { sheets: Vec::new() };
        };
        let base = &parsed.document.base;
        let base_url = world.main_base_url();
        let sheets = base
            .stylesheet_owner_nodes()
            .filter_map(|owner| {
                let sheet_id = base.node_cssom_sheet_id(owner)?;
                let href = crate::dom::tree::attr(base, owner, "href").map(|raw| {
                    base_url
                        .join(raw)
                        .map_or_else(|_| raw.to_owned(), |url| url.to_string())
                });
                let title = crate::dom::tree::attr(base, owner, "title")
                    .unwrap_or_default()
                    .to_owned();
                let disabled = base.cssom_sheet_disabled(sheet_id).unwrap_or(false);
                let length = base.cssom_rule_count(sheet_id, &[]).unwrap_or(0);
                Some(DomStyleSheet {
                    style_sheet_id: sheet_id.to_string(),
                    is_inline: href.is_none(),
                    source_url: href.unwrap_or_default(),
                    title,
                    disabled,
                    length,
                })
            })
            .collect();
        DomReply::StyleSheets { sheets }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getStorageKey
    fn dom_storage_key(&self) -> DomReply {
        let key = web_origin::serialize(&self.world.borrow().doc().origin);
        DomReply::StorageKey { key }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree
    fn dom_full_ax_tree(&self, options: &AxTreeOptions) -> Result<DomReply, TabError> {
        let Some(root) = self.world.borrow().main_document_root() else {
            return Err(TabError::Dom {
                message: "no document".to_owned(),
            });
        };
        let tree_root = match options.root {
            Some(remote) => self.node_by_remote(remote).ok_or_else(Self::missing_node)?,
            None => root,
        };
        let focused = self.world.borrow().active_element(tree_root.document);
        let base_url = self.world.borrow().document_base_url(tree_root);
        let (built, mutation_epoch) = {
            let world = self.world.borrow();
            let Some(mut parsed) = world.document_mut(tree_root) else {
                return Err(TabError::Dom {
                    message: "no document".to_owned(),
                });
            };
            parsed
                .document
                .base
                .resolve_if_needed(world.runtime.animation_seconds());
            let built = crate::dom::accessibility::build_ax_tree(
                &mut parsed,
                tree_root,
                focused,
                Some(&base_url),
                options,
            );
            (built, parsed.document.tree_generation())
        };
        let remotes = {
            let mut world = self.world.borrow_mut();
            built
                .nodes
                .iter()
                .map(|(node, _)| world.remote_id(*node))
                .collect::<Vec<_>>()
        };
        let nodes = built
            .nodes
            .into_iter()
            .zip(remotes)
            .map(|((_, mut node), remote)| {
                node.backend_dom_node_id = Some(remote);
                node
            })
            .collect();
        Ok(DomReply::AxTree {
            nodes,
            truncated: built.truncated,
            mutation_epoch,
        })
    }

    fn dom_ax_node(&self, remote: u64) -> DomReply {
        let Some(node) = self.node_by_remote(remote) else {
            return DomReply::AxNode { node: None };
        };
        let focused = self.world.borrow().active_element(node.document);
        let base_url = self.world.borrow().document_base_url(node);
        let options = AxTreeOptions {
            max_nodes: Some(1),
            ..AxTreeOptions::default()
        };
        let world = self.world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return DomReply::AxNode { node: None };
        };
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        let built = crate::dom::accessibility::build_ax_tree(
            &mut parsed,
            node,
            focused,
            Some(&base_url),
            &options,
        );
        DomReply::AxNode {
            node: built.nodes.into_iter().next().map(|(_, mut node)| {
                node.backend_dom_node_id = Some(remote);
                node
            }),
        }
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-getboundingclientrect
    fn dom_viewport_box(&self, remote: u64) -> DomReply {
        let Some(node) = self.target_node(remote) else {
            return DomReply::ViewportBox { rect: None };
        };
        let world = self.world.borrow();
        let rects = crate::js::element_client_rects(&world, node);
        DomReply::ViewportBox {
            rect: crate::js::bounding_rect(&rects).map(|(x, y, width, height)| DomRect {
                x,
                y,
                width,
                height,
            }),
        }
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-getclientrects
    fn dom_viewport_quads(&self, remote: u64) -> DomReply {
        let Some(node) = self.target_node(remote) else {
            return DomReply::ViewportQuads { quads: Vec::new() };
        };
        let world = self.world.borrow();
        let quads = crate::js::element_client_rects(&world, node)
            .into_iter()
            .map(|(x, y, width, height)| DomRect {
                x,
                y,
                width,
                height,
            })
            .collect();
        DomReply::ViewportQuads { quads }
    }

    fn dom_node_state(&self, remote: u64) -> DomReply {
        let Some(node) = self.node_by_remote(remote) else {
            return DomReply::NodeState { state: None };
        };
        let world = self.world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return DomReply::NodeState { state: None };
        };
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        let is_option = parsed
            .document
            .base
            .get_node(node.node)
            .and_then(|tree| tree.data.downcast_element())
            .is_some_and(|element| html_element_named(element, "option"));
        let effective_selected =
            is_option.then(|| crate::dom::forms::option_effective_selected(&mut parsed, node.node));
        let base = &parsed.document.base;
        let Some(tree) = base.get_node(node.node) else {
            return DomReply::NodeState { state: None };
        };
        let Some(node_type) = crate::dom::tree::node_type(Some(&tree.data))
            .and_then(|node_type| u8::try_from(node_type).ok())
        else {
            return DomReply::NodeState { state: None };
        };
        let case = crate::dom::tree::NameCase::for_content_type(parsed.content_type);
        let tag_name = crate::dom::tree::node_name(base, node.node, case).unwrap_or_default();
        let namespace = tree
            .data
            .downcast_element()
            .map_or_else(String::new, |element| element.name.ns.to_string());
        let flags = node_flags(base, parsed.document.active_element(), node.node, tree);
        let (checked, indeterminate, selected) = match tree.data.downcast_element() {
            Some(element) if html_element_named(element, "option") => {
                (None, None, effective_selected)
            }
            Some(element) if html_element_named(element, "input") => {
                let checkable = matches!(
                    crate::dom::input::input_type(base, node.node),
                    Some(
                        crate::dom::input::InputType::Checkbox
                            | crate::dom::input::InputType::Radio
                    )
                );
                if checkable {
                    (
                        Some(element.checkedness()),
                        Some(
                            element
                                .form_state()
                                .is_some_and(blitz_dom::FormControlState::indeterminate),
                        ),
                        None,
                    )
                } else {
                    (None, None, None)
                }
            }
            Some(_) | None => (None, None, None),
        };
        let value = crate::dom::accessibility::live_value(&mut parsed, node.node);
        DomReply::NodeState {
            state: Some(DomNodeState {
                node_type,
                tag_name,
                namespace,
                flags,
                value,
                checked,
                indeterminate,
                selected,
            }),
        }
    }

    fn dom_focus_node(&mut self, remote: u64) -> Result<DomReply, TabError> {
        let Some(node) = self.node_by_remote(remote) else {
            return Ok(DomReply::Focused { node_id: None });
        };
        if let Some(realm) = self.js.get() {
            realm.focus_node(node).map_err(|error| TabError::Dom {
                message: error.to_string(),
            })?;
        } else {
            let focusable = {
                let world = self.world.borrow();
                world.document(node).is_some_and(|parsed| {
                    crate::js::world::is_focusable_in(&parsed.document.base, node.node)
                })
            };
            if focusable {
                self.world
                    .borrow_mut()
                    .set_active_element(node.document, Some(node));
            }
        }
        let active = self.world.borrow().active_element(node.document);
        Ok(DomReply::Focused {
            node_id: active.map(|active| self.remote_id(active)),
        })
    }
}

fn not_rendered(base: &blitz_dom::BaseDocument, node: crate::dom::tree::BlitzId) -> bool {
    let mut cursor = Some(node);
    while let Some(current) = cursor {
        if crate::dom::text::not_rendered(base, current) {
            return true;
        }
        cursor = base.get_node(current).and_then(|tree| tree.parent);
    }
    false
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-Node
fn node_flags(
    base: &blitz_dom::BaseDocument,
    active: Option<crate::dom::tree::BlitzId>,
    node: crate::dom::tree::BlitzId,
    tree: &blitz_dom::Node,
) -> crate::NodeFlags {
    let has_shadow_root = tree
        .data
        .downcast_element()
        .is_some_and(|element| element.shadow_root().is_some());
    let in_shadow_tree = matches!(
        base.get_node(crate::dom::tree::shadow_including_root(base, node))
            .map(|root| &root.data),
        Some(NodeData::ShadowRoot { .. })
    );
    let enabled = !crate::dom::accessibility::node_disabled(base, node);
    let editable = is_editable_control(base, node, tree, enabled)
        || crate::dom::accessibility::is_editing_host(base, node);
    // https://w3c.github.io/aria/#aria-invalid
    let invalid = crate::dom::tree::attr(base, node, "aria-invalid").is_some_and(|value| {
        !value.trim().eq_ignore_ascii_case("false") && !value.trim().is_empty()
    });
    [
        (
            crate::NodeFlag::Connected,
            crate::dom::tree::is_connected(base, node),
        ),
        (crate::NodeFlag::InShadowTree, in_shadow_tree),
        (crate::NodeFlag::HasShadowRoot, has_shadow_root),
        (crate::NodeFlag::Visible, is_node_rendered(base, node, tree)),
        (crate::NodeFlag::Enabled, enabled),
        (crate::NodeFlag::Editable, editable),
        (
            crate::NodeFlag::Focusable,
            crate::js::world::is_focusable_in(base, node),
        ),
        (crate::NodeFlag::Focused, active == Some(node)),
        (crate::NodeFlag::Invalid, invalid),
    ]
    .into_iter()
    .filter_map(|(flag, holds)| holds.then_some(flag))
    .collect()
}

fn is_node_rendered(
    base: &blitz_dom::BaseDocument,
    node: crate::dom::tree::BlitzId,
    tree: &blitz_dom::Node,
) -> bool {
    !not_rendered(base, node)
        && match &tree.data {
            NodeData::Element(_) | NodeData::AnonymousBlock(_) => {
                let size = base.layout().final_layout(node).size;
                tree.has_boxes(base.tree(), base.styles())
                    && (size.width != 0.0 || size.height != 0.0)
            }
            NodeData::Text(text) => {
                tree.has_boxes(base.tree(), base.styles())
                    && !text.content.as_lossy_str().trim().is_empty()
            }
            NodeData::Document(_) => true,
            NodeData::Comment { .. }
            | NodeData::ProcessingInstruction { .. }
            | NodeData::CDataSection { .. }
            | NodeData::Doctype { .. }
            | NodeData::Fragment { .. }
            | NodeData::ShadowRoot { .. } => false,
        }
}

fn html_element_named(element: &blitz_dom::ElementData, name: &str) -> bool {
    element.name.ns == crate::dom::tree::html_namespace() && element.name.local.as_str() == name
}

fn is_editable_control(
    base: &blitz_dom::BaseDocument,
    node: crate::dom::tree::BlitzId,
    tree: &blitz_dom::Node,
    enabled: bool,
) -> bool {
    if !enabled {
        return false;
    }
    let readonly = crate::dom::tree::attr(base, node, "readonly").is_some()
        || crate::dom::tree::attr(base, node, "aria-readonly")
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"));
    if readonly {
        return false;
    }
    tree.data.downcast_element().is_some_and(|element| {
        html_element_named(element, "textarea")
            || (html_element_named(element, "input")
                && matches!(
                    crate::dom::input::input_type(base, node),
                    Some(
                        crate::dom::input::InputType::Text
                            | crate::dom::input::InputType::Search
                            | crate::dom::input::InputType::Tel
                            | crate::dom::input::InputType::Url
                            | crate::dom::input::InputType::Email
                            | crate::dom::input::InputType::Password
                            | crate::dom::input::InputType::Date
                            | crate::dom::input::InputType::Month
                            | crate::dom::input::InputType::Week
                            | crate::dom::input::InputType::Time
                            | crate::dom::input::InputType::DatetimeLocal
                            | crate::dom::input::InputType::Number
                    )
                ))
    })
}

fn collect_nodes(parsed: &Parsed, root: NodeId, out: &mut Vec<NodeId>) {
    let Some(node) = parsed.document.base.get_node(root.node) else {
        return;
    };
    out.push(root);
    for child in node.children_iter(parsed.document.base.tree()) {
        collect_nodes(
            parsed,
            NodeId {
                document: root.document,
                node: child,
            },
            out,
        );
    }
}

fn element_attributes(element: &blitz_dom::ElementData) -> Vec<String> {
    let mut attributes = Vec::with_capacity(element.attrs().len() * 2);
    for attribute in element.attrs() {
        attributes.push(qualified_name(&attribute.name));
        attributes.push(attribute.value.as_lossy_str().to_owned());
    }
    attributes
}

fn round_extent(value: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "extent rounding saturates and maps NaN to zero"
    )]
    let rounded = value.round() as i64;
    rounded
}

fn compatibility_mode(mode: QuirksMode) -> &'static str {
    match mode {
        QuirksMode::NoQuirks => "NoQuirks",
        QuirksMode::LimitedQuirks => "LimitedQuirks",
        QuirksMode::Quirks => "Quirks",
    }
}

fn dom_node(
    world: &World,
    parsed: &Parsed,
    node: NodeId,
    ids: &HashMap<NodeId, u64>,
) -> Option<DomNode> {
    let data = &parsed.document.base.get_node(node.node)?.data;
    let node_type = crate::dom::tree::node_type(Some(data))?;
    let case = crate::dom::tree::NameCase::for_content_type(parsed.content_type);
    let node_name = crate::dom::tree::node_name(&parsed.document.base, node.node, case)?;
    let mut local_name = None;
    let mut node_value = String::new();
    let mut attributes = Vec::new();
    let mut document_url = None;
    let mut base_url = None;
    let mut document_compatibility_mode = None;
    match data {
        NodeData::Element(element) => {
            local_name = Some(element.name.local.to_string());
            attributes = element_attributes(element);
        }
        NodeData::Document(_) => {
            document_url = Some(world.document_url_of(node));
            base_url = Some(world.document_base_url_of(node));
            document_compatibility_mode = Some(compatibility_mode(parsed.quirks_mode).to_owned());
        }
        NodeData::Text(_)
        | NodeData::Comment { .. }
        | NodeData::ProcessingInstruction { .. }
        | NodeData::CDataSection { .. }
        | NodeData::Doctype { .. } => {
            node_value = parsed
                .document
                .character_data(node.node)
                .to_string_lossy()
                .into_owned();
        }
        NodeData::Fragment { .. } | NodeData::ShadowRoot { .. } | NodeData::AnonymousBlock(_) => {}
    }
    let children: Vec<DomNode> = parsed
        .document
        .base
        .get_node(node.node)?
        .children_iter(parsed.document.base.tree())
        .filter_map(|child| {
            dom_node(
                world,
                parsed,
                NodeId {
                    document: node.document,
                    node: child,
                },
                ids,
            )
        })
        .collect();
    Some(DomNode {
        node_id: ids.get(&node).copied().unwrap_or_default(),
        backend_node_id: ids.get(&node).copied().unwrap_or_default(),
        node_type,
        node_name,
        local_name,
        node_value,
        attributes,
        child_node_count: u32::try_from(children.len()).unwrap_or(u32::MAX),
        children,
        document_url,
        base_url,
        compatibility_mode: document_compatibility_mode,
    })
}

fn describe_node(parsed: &Parsed, node: NodeId, id: u64) -> Option<DomNode> {
    let data = &parsed.document.base.get_node(node.node)?.data;
    let node_type = crate::dom::tree::node_type(Some(data))?;
    let case = crate::dom::tree::NameCase::for_content_type(parsed.content_type);
    let node_name = crate::dom::tree::node_name(&parsed.document.base, node.node, case)?;
    let (local_name, attributes) = match data {
        NodeData::Element(element) => (
            Some(element.name.local.to_string()),
            element_attributes(element),
        ),
        _ => (None, Vec::new()),
    };
    let child_node_count = parsed.document.base.get_node(node.node).map_or(0, |node| {
        u32::try_from(node.child_count(parsed.document.base.tree())).unwrap_or(u32::MAX)
    });
    Some(DomNode {
        node_id: id,
        backend_node_id: id,
        node_type,
        node_name,
        local_name,
        node_value: String::new(),
        attributes,
        children: Vec::new(),
        child_node_count,
        document_url: None,
        base_url: None,
        compatibility_mode: None,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-BoxModel — one quad per area, so the boxes of a split inline element share the upright rectangle around them
fn enclosing_quad(quads: &[[f64; 8]]) -> Option<[f64; 8]> {
    if let [quad] = quads {
        return Some(*quad);
    }
    let [left, top, right, bottom] = crate::js::quads_bounds(quads)?;
    Some([left, top, right, top, right, bottom, left, bottom])
}
