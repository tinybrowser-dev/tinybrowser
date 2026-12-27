use crate::stylo_taffy::CopyStyleGetters;
use dom::NodeId;
use markup5ever::local_name;
use style::StyledNodeExt;

use crate::document::{ImageKey, PendingImage};
use crate::node::NodeFlags;
use crate::stylo_driver::StyleNode;
use crate::{DocMut, StyleTable, node::ImageResourceData, node::Status, util::ImageLayerKind};
use dom::tree::NodeTree;
use servo_style::matching::StyleChange;
use servo_style::properties::ComputedValues;
use servo_style::selector_parser::{PseudoElement, RestyleDamage};
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::StylesheetGuards;
use servo_style::url::ComputedUrl;
use servo_style::values::generics::image::Image as StyloImage;
use servo_style::values::specified::box_::DisplayInside;
use servo_style::values::specified::box_::DisplayOutside;
use thin_vec::ThinVec;
use url::Url;

pub(crate) use style::{
    ALL_DAMAGE, CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC, ONLY_RELAYOUT, REORDER_CHILDREN,
};

impl DocMut<'_> {
    // https://drafts.csswg.org/css-scoping-1/#flat-tree
    pub(crate) fn propagate_damage_flags(&mut self, node_id: NodeId) -> RestyleDamage {
        let own_damage = if let Some(data) = self
            .styles
            .stylo_data_mut(node_id)
            .and_then(style::StyloData::get_mut)
        {
            data.damage
        } else {
            return RestyleDamage::empty();
        };
        let mut damage = own_damage;

        {
            let node = &self.nodes[node_id];
            if damage.is_empty()
                && !self.styles.has_damaged_descendants(node_id)
                && !node.is_anonymous()
            {
                return RestyleDamage::empty();
            }
        }

        // https://drafts.csswg.org/css-scoping-1/#flattening
        let mut damage_from_children = RestyleDamage::empty();
        let children = self.nodes[node_id].flat_children(self.nodes).into_vec();
        for child in children {
            damage_from_children |= self.propagate_damage_flags(child);
        }
        if let Some(before_id) = self.styles.before(node_id) {
            damage_from_children |= self.propagate_damage_flags(before_id);
        }
        if let Some(after_id) = self.styles.after(node_id) {
            damage_from_children |= self.propagate_damage_flags(after_id);
        }

        let reorder = damage_from_children.contains(REORDER_CHILDREN)
            && matches!(
                self.layout.display_constructed_as(node_id).inside(),
                DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
            );
        damage_from_children.remove(REORDER_CHILDREN);
        damage |= damage_from_children;

        if damage.contains(CONSTRUCT_BOX) {
            damage.insert(RestyleDamage::RELAYOUT);
        }

        let mut damage_for_parent = damage; // & RestyleDamage::RELAYOUT;

        if reorder {
            damage.insert(CONSTRUCT_BOX);
            damage_for_parent.insert(CONSTRUCT_DESCENDENT);
        }

        // https://drafts.csswg.org/css-tables-3/#table-wrapper-box
        if !damage.is_empty()
            && self.layout.display_constructed_as(node_id).outside() == DisplayOutside::TableCaption
        {
            damage_for_parent.insert(CONSTRUCT_BOX);
        }

        if !damage.is_empty()
            && self.nodes[node_id]
                .data
                .is_element_with_tag_name(&local_name!("svg"))
        {
            damage.insert(CONSTRUCT_BOX);
        }

        if !own_damage.is_empty() && !damage.intersects(CONSTRUCT_BOX | CONSTRUCT_FC) {
            let anonymous_damage = self.refresh_anonymous_block_styles(node_id);
            damage |= anonymous_damage;
            damage_for_parent |= anonymous_damage;
        }

        let mut invalidate_anonymous_ancestors = false;
        if damage.intersects(ONLY_RELAYOUT | CONSTRUCT_BOX) {
            self.layout.invalidate_layout_cache(node_id);
            invalidate_anonymous_ancestors = true;
            damage.remove(ONLY_RELAYOUT);
        }

        self.styles.set_damage(node_id, damage);

        if invalidate_anonymous_ancestors {
            let mut current = self.layout.layout_parent(node_id);
            while let Some(ancestor_id) = current {
                let Some(ancestor) = self.nodes.get(ancestor_id) else {
                    break;
                };
                if !ancestor.is_anonymous() {
                    break;
                }
                self.layout.invalidate_layout_cache(ancestor_id);
                current = self.layout.layout_parent(ancestor_id);
            }
        }

        damage_for_parent
    }

    fn refresh_anonymous_block_styles(&mut self, node_id: NodeId) -> RestyleDamage {
        if self.layout.anonymous_blocks(node_id).is_empty() {
            return RestyleDamage::empty();
        }

        let style = {
            let Some(parent_style) = self.styles.primary_styles(node_id) else {
                return RestyleDamage::empty();
            };
            let read_guard = self.guard.read();
            let guards = StylesheetGuards::same(&read_guard);
            self.stylist.style_for_anonymous::<StyleNode>(
                &guards,
                &PseudoElement::ServoAnonymousBox,
                &parent_style,
            )
        };

        let anonymous_blocks = self.layout.take_anonymous_blocks(node_id);
        let mut damage_for_parent = RestyleDamage::empty();
        for &anonymous_id in &anonymous_blocks {
            let (mut damage, changed) = {
                if !self.nodes.contains_key(anonymous_id) {
                    continue;
                }
                let Some(mut data) = self
                    .styles
                    .stylo_data_mut(anonymous_id)
                    .and_then(style::StyloData::get_mut)
                else {
                    continue;
                };
                let Some(old_style) = data.styles.primary.as_ref() else {
                    continue;
                };

                let diff = RestyleDamage::compute_style_difference::<StyleNode>(old_style, &style);
                let changed = matches!(diff.change, StyleChange::Changed { .. });
                if changed {
                    data.styles.primary = Some(style.clone());
                    data.set_restyled();
                }
                (data.damage | diff.damage, changed)
            };

            if changed && !damage.intersects(CONSTRUCT_BOX | CONSTRUCT_FC) {
                damage |= self.refresh_anonymous_block_styles(anonymous_id);
            }

            if damage.contains(CONSTRUCT_BOX) {
                damage.insert(RestyleDamage::RELAYOUT);
            }
            damage_for_parent |= damage;

            if damage.intersects(ONLY_RELAYOUT | CONSTRUCT_BOX) {
                self.layout.invalidate_layout_cache(anonymous_id);
                damage.remove(ONLY_RELAYOUT);
            }

            self.styles.set_damage(anonymous_id, damage);
            if !damage.is_empty() {
                self.mark_damaged(anonymous_id);
            }
        }

        self.layout.set_anonymous_blocks(node_id, anonymous_blocks);
        damage_for_parent
    }

    pub(crate) fn mark_all_damaged(&mut self) {
        let ids: Vec<NodeId> = self
            .nodes
            .iter_document(self.doc.doc_id)
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            self.insert_damage(id, ALL_DAMAGE);
        }
    }

    pub(crate) fn clear_damage_and_dirty_flags(&mut self, node_id: NodeId) {
        let Some(node) = self.nodes.get(node_id) else {
            return;
        };
        let is_anonymous = node.is_anonymous();
        let is_shadow_root = matches!(node.data, crate::node::NodeData::ShadowRoot { .. });
        let has_damage = self
            .doc
            .styles
            .damage(node_id)
            .is_some_and(|d| !d.is_empty());
        if !has_damage
            && !self.doc.styles.has_damaged_descendants(node_id)
            && !is_anonymous
            && !is_shadow_root
        {
            return;
        }
        let anonymous_blocks = self.doc.layout.take_anonymous_blocks(node_id);
        let first_child = node.first_child;
        let (before, after) = (
            self.doc.styles.before(node_id),
            self.doc.styles.after(node_id),
        );
        let shadow_root = node.element_data().and_then(dom::ElementData::shadow_root);

        for anon_id in &anonymous_blocks {
            self.clear_damage_and_dirty_flags(*anon_id);
        }
        if !is_anonymous {
            let mut child = first_child;
            while let Some(child_id) = child {
                let next = self.nodes.get(child_id).and_then(|n| n.next_sibling);
                self.clear_damage_and_dirty_flags(child_id);
                child = next;
            }
        }
        if let Some(shadow_root) = shadow_root {
            self.clear_damage_and_dirty_flags(shadow_root);
        }
        if let Some(before_id) = before {
            self.clear_damage_and_dirty_flags(before_id);
        }
        if let Some(after_id) = after {
            self.clear_damage_and_dirty_flags(after_id);
        }

        self.layout.set_anonymous_blocks(node_id, anonymous_blocks);
        self.styles.clear_damage(node_id);
        self.styles.unset_damaged_descendants(node_id);
        self.styles.unset_dirty_descendants(node_id);
    }
}

pub(crate) fn sort_layout_children_by_order(
    nodes: &NodeTree,
    styles: &StyleTable,
    layout_children: &mut ThinVec<NodeId>,
) {
    if layout_children
        .iter()
        .all(|id| nodes[*id].order(styles) == 0)
    {
        return;
    }
    layout_children.sort_by_cached_key(|id| nodes[*id].order(styles));
}

impl DocMut<'_> {
    pub(crate) fn invalidate_inline_contexts(&mut self) {
        self.doc.has_changes = true;
        let scale = self.doc.viewport.scale();

        let doc = &mut *self.doc;
        let font_ctx = &doc.font_ctx;
        let layout_ctx = &mut doc.layout_ctx;

        let mut anon_nodes = Vec::new();

        let mut damaged = Vec::new();
        let doc_id = doc.doc_id;
        for (id, node) in self.nodes.iter_document(doc_id) {
            if !(node.flags.contains(NodeFlags::IS_IN_DOCUMENT)) {
                continue;
            }

            if node.data.downcast_element().is_none() {
                continue;
            }

            if doc.layout.inline_layout_data(id).is_some() {
                if node.is_anonymous() {
                    anon_nodes.push(id);
                } else {
                    damaged.push((id, ALL_DAMAGE));
                }
            } else if let Some(input) = doc.layout.text_input_data_mut(id) {
                input.set_scale(scale);
                if !input.is_multiline {
                    let mut font_ctx = font_ctx.lock().unwrap();
                    input.editor.refresh_layout(&mut font_ctx, layout_ctx);
                }
                damaged.push((id, ONLY_RELAYOUT));
            }
        }

        for (id, damage) in damaged {
            self.insert_damage(id, damage);
        }

        for node_id in anon_nodes {
            if let Some(parent_id) = self.layout.layout_parent(node_id) {
                self.insert_damage(parent_id, ALL_DAMAGE);
            }
        }
    }

    pub(crate) fn flush_pending_style_images(&mut self) {
        let mut pending = std::mem::take(&mut self.pending_style_image_nodes);
        pending.sort_unstable();
        pending.dedup();
        for node_id in pending {
            if !self.nodes.contains_key(node_id) {
                continue;
            }
            self.flush_image_layers_from_style(node_id, ImageLayerKind::Background);
            self.flush_image_layers_from_style(node_id, ImageLayerKind::Mask);
            self.flush_image_layers_from_style(node_id, ImageLayerKind::Content);
        }
    }

    fn flush_image_layers_from_style(&mut self, node_id: NodeId, kind: ImageLayerKind) {
        let style = {
            let Some(style) = self.styles.primary_styles(node_id) else {
                return;
            };
            style.clone()
        };
        // https://drafts.csswg.org/css-display-4/#valdef-display-none
        if style.clone_display().inside() == DisplayInside::None {
            return;
        }
        if self.nodes[node_id].data.downcast_element().is_none() {
            return;
        }

        let urls = match kind {
            ImageLayerKind::Background => layer_urls(&style.get_background().background_image.0),
            ImageLayerKind::Mask => layer_urls(&style.get_svg().mask_image.0),
            ImageLayerKind::Content => content_urls(&style),
        };
        let doc = &mut *self.doc;
        let elem_images = match kind {
            ImageLayerKind::Background => doc.layout.background_images_mut(node_id),
            ImageLayerKind::Mask => doc.layout.mask_images_mut(node_id),
            ImageLayerKind::Content => doc.layout.content_images_mut(node_id),
        };

        let len = urls.len();
        elem_images.resize(len, None);

        for (idx, url) in urls.iter().enumerate() {
            let new_image = match url {
                Some(new_url) => {
                    let old_image = elem_images[idx].as_ref();
                    let old_image_url = old_image.map(|data| &data.url);
                    if old_image_url.is_some_and(|old_url| **new_url == **old_url) {
                        continue;
                    }

                    if let Some(cached_image) = doc
                        .image_cache
                        .get(&**new_url)
                        .and_then(|by_crossorigin| by_crossorigin.get(&None))
                    {
                        Some(ImageResourceData {
                            url: new_url.clone(),
                            status: Status::Ok,
                            image: cached_image.image.clone(),
                        })
                    } else if let Some(pending) = doc
                        .pending_images
                        .get_mut(&**new_url)
                        .and_then(|by_crossorigin| by_crossorigin.get_mut(&None))
                    {
                        let waiting = (node_id, kind.image_type(idx));
                        if !pending.waiters.contains(&waiting) {
                            pending.waiters.push(waiting);
                        }
                        Some(ImageResourceData::new(new_url.clone()))
                    } else {
                        let key = ImageKey {
                            url: (**new_url).clone(),
                            crossorigin: None,
                        };
                        let style_sheet = doc.image_referrers.get(new_url.as_str()).cloned();
                        let request = crate::net::stamped_request(
                            (**new_url).clone(),
                            doc.abort_signal.as_ref(),
                        )
                        .kind(dom::request::RequestKind::Image)
                        .style_sheet(style_sheet);
                        let request_id = doc.next_resource_request_id;
                        doc.next_resource_request_id =
                            doc.next_resource_request_id.wrapping_add(1).max(1);
                        doc.in_flight_resources.insert(
                            request_id,
                            crate::net::PendingResourceKind::Image {
                                request_url: (**new_url).clone(),
                                kind: kind.image_type(idx),
                                key,
                            },
                        );
                        doc.pending_resource_requests
                            .push(crate::net::ResourceRequest {
                                id: request_id,
                                request,
                            });
                        doc.pending_images
                            .entry((**new_url).clone())
                            .or_default()
                            .insert(
                                None,
                                PendingImage {
                                    request_id,
                                    waiters: vec![(node_id, kind.image_type(idx))],
                                },
                            );

                        Some(ImageResourceData::new(new_url.clone()))
                    }
                }
                None => None,
            };

            elem_images[idx] = new_image;
        }
    }
}

pub(crate) fn layer_urls(
    images: &[servo_style::values::computed::image::Image],
) -> Vec<Option<ServoArc<Url>>> {
    images
        .iter()
        .map(|image| match image {
            StyloImage::Url(ComputedUrl::Valid(url)) => Some(url.clone()),
            _ => None,
        })
        .collect()
}

// https://drafts.csswg.org/css-content/#content-property
pub(crate) fn content_urls(style: &ComputedValues) -> Vec<Option<ServoArc<Url>>> {
    use servo_style::values::computed::counters::{Content, ContentItem};
    let Content::Items(items) = &style.get_counters().content else {
        return Vec::new();
    };
    items.items[..items.alt_start]
        .iter()
        .map(|item| match item {
            ContentItem::Image(StyloImage::Url(ComputedUrl::Valid(url))) => Some(url.clone()),
            _ => None,
        })
        .collect()
}
