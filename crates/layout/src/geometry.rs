use crate::LayoutNodeExt;
use dom::NodeId;
use kurbo::{Affine, Point, Rect, Vec2};
use smallvec::{SmallVec, smallvec};

use crate::document::snap_to_layout_unit;
use crate::node::BoxEdges;
use crate::{BoundingRect, DocRef, Node};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClientQuad(pub [Point; 4]);

impl ClientQuad {
    #[must_use]
    pub fn bounding_rect(&self) -> BoundingRect {
        let [a, b, c, d] = self.0;
        let bounds = Rect::from_points(a, b).union_pt(c).union_pt(d);
        BoundingRect {
            x: snap_to_layout_unit(bounds.x0),
            y: snap_to_layout_unit(bounds.y0),
            width: snap_to_layout_unit(bounds.width()),
            height: snap_to_layout_unit(bounds.height()),
        }
    }
}

/// <https://drafts.csswg.org/css-box-4/#box-model>
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxArea {
    Margin,
    Border,
    Padding,
    Content,
}

#[derive(Clone, Copy)]
struct ClientMapping {
    origin: Vec2,
    transform: Option<Affine>,
    scroll: Vec2,
}

impl ClientMapping {
    fn quad(&self, rect: Rect) -> ClientQuad {
        let rect = rect + self.origin;
        match self.transform {
            None => ClientQuad(snapped_corners(rect - self.scroll)),
            Some(transform) => {
                ClientQuad(snapped_corners(rect).map(|corner| transform * corner - self.scroll))
            }
        }
    }

    fn matrix(&self) -> Affine {
        Affine::translate(-self.scroll)
            * self.transform.unwrap_or_default()
            * Affine::translate(self.origin)
    }
}

fn snapped_corners(rect: Rect) -> [Point; 4] {
    let (x0, y0) = (snap_to_layout_unit(rect.x0), snap_to_layout_unit(rect.y0));
    let x1 = x0 + snap_to_layout_unit(rect.width());
    let y1 = y0 + snap_to_layout_unit(rect.height());
    [
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ]
}

impl DocRef<'_> {
    pub(crate) fn physical_unrounded_geometry(
        &self,
        node_id: NodeId,
    ) -> (crate::util::Point<f32>, taffy::Layout) {
        let (position, layout, _) = self.chain_geometry(node_id);
        (position, layout)
    }

    #[expect(
        clippy::many_single_char_names,
        reason = "standard 2D geometry / affine matrix coefficients"
    )]
    /// <https://drafts.csswg.org/css-transforms-1/#transform-rendering>
    pub(crate) fn ancestor_transform(
        &self,
        node_id: NodeId,
        stop: Option<NodeId>,
    ) -> Option<Affine> {
        let scale = self.viewport.scale_f64();
        let mut matrix: Option<Affine> = None;
        let mut current = Some(node_id);
        while let Some(id) = current.filter(|&id| Some(id) != stop) {
            if !self.nodes.contains_key(id) {
                break;
            }
            if let Some(transform) = self.layout.transform(id) {
                let [a, b, c, d, e, f] = transform.as_coeffs();
                let transform = Affine::new([a, b, c, d, e / scale, f / scale]);
                let (position, _) = self.physical_unrounded_geometry(id);
                let origin = Vec2::new(position.x.into(), position.y.into());
                let about_box = Affine::translate(origin) * transform * Affine::translate(-origin);
                matrix = Some(about_box * matrix.unwrap_or_default());
            }
            current = self.layout.containing_block(id);
        }
        matrix
    }

    fn client_mapping(&self, node: &Node, transformed: bool) -> ClientMapping {
        let (position, _, has_transform) = self.chain_geometry(node.id);
        let scroll = self.client_scroll_offset(node);
        ClientMapping {
            origin: Vec2::new(position.x.into(), position.y.into()),
            transform: (transformed && has_transform)
                .then(|| self.ancestor_transform(node.id, None))
                .flatten(),
            scroll: Vec2::new(scroll.x, scroll.y),
        }
    }

    pub(crate) fn box_rects(
        &self,
        node_id: NodeId,
        area: BoxArea,
    ) -> Option<(&Node, SmallVec<[Rect; 1]>)> {
        let node = self.get_node(node_id)?;

        if let Some(text) = node.text_data() {
            let inline_root = node.text_inline_root(self.nodes, &self.layout)?;
            let fragments =
                node.text_fragment_boxes(self.nodes, &self.layout, 0..text.content.len());
            return Some((inline_root, fragments.into_iter().map(local_rect).collect()));
        }

        if let Some(fragments) = node.inline_fragments(self.nodes, &self.styles, &self.layout) {
            let inline_root = node.inline_root_ancestor(self.nodes, &self.layout)?;
            let rects = fragments
                .into_iter()
                .map(|fragment| inset(local_rect(fragment.border_box), area, &fragment.edges));
            return Some((inline_root, rects.collect()));
        }

        let (_, layout) = self.physical_unrounded_geometry(node_id);
        // https://drafts.csswg.org/css-tables-3/#table-wrapper-box
        let rect = match self.layout.table_wrapper(node_id) {
            Some((grid_offset, size)) => Rect::from_origin_size(
                (-f64::from(grid_offset.x), -f64::from(grid_offset.y)),
                (size.width.into(), size.height.into()),
            ),
            None => Rect::from_origin_size(
                Point::ZERO,
                (layout.size.width.into(), layout.size.height.into()),
            ),
        };
        let rect = inset(
            rect,
            area,
            &BoxEdges {
                margin: layout.margin,
                border: layout.border,
                padding: layout.padding,
            },
        );
        Some((node, smallvec![rect]))
    }

    fn boxes(
        &self,
        node_id: NodeId,
        area: BoxArea,
        transformed: bool,
    ) -> SmallVec<[ClientQuad; 1]> {
        let Some((node, rects)) = self.box_rects(node_id, area) else {
            return SmallVec::new();
        };
        let mut mapping = self.client_mapping(node, transformed);
        if node.id != node_id {
            let scroll = self.layout.scroll_offset(node.id);
            mapping.origin -= Vec2::new(scroll.x, scroll.y);
        }
        rects.into_iter().map(|rect| mapping.quad(rect)).collect()
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-element-getclientrects>
    #[must_use]
    pub fn node_client_quads(&self, node_id: NodeId, area: BoxArea) -> Vec<ClientQuad> {
        self.boxes(node_id, area, true).into_vec()
    }

    pub fn node_client_rects(&self, node_id: NodeId) -> Vec<BoundingRect> {
        self.boxes(node_id, BoxArea::Border, true)
            .iter()
            .map(ClientQuad::bounding_rect)
            .collect()
    }

    pub fn get_client_bounding_rect(&self, node_id: NodeId) -> Option<BoundingRect> {
        self.node_client_rects(node_id)
            .into_iter()
            .reduce(BoundingRect::union)
    }

    pub fn get_layout_bounding_rect(&self, node_id: NodeId) -> Option<BoundingRect> {
        self.boxes(node_id, BoxArea::Border, false)
            .iter()
            .map(ClientQuad::bounding_rect)
            .reduce(BoundingRect::union)
    }

    #[must_use]
    pub fn node_client_matrix(&self, node_id: NodeId) -> Option<Affine> {
        let (node, rects) = self.box_rects(node_id, BoxArea::Border)?;
        let mapping = self.client_mapping(node, true);
        if node.id == node_id {
            return Some(mapping.matrix());
        }
        let scroll = self.layout.scroll_offset(node.id);
        let first = rects.first()?;
        Some(mapping.matrix() * Affine::translate((first.x0 - scroll.x, first.y0 - scroll.y)))
    }

    #[must_use]
    pub fn client_to_local(&self, node_id: NodeId, point: Point) -> Option<Point> {
        let local = self.node_client_matrix(node_id)?.inverse() * point;
        local.is_finite().then_some(local)
    }

    #[must_use]
    pub fn text_client_rects(
        &self,
        node_id: NodeId,
        source: std::ops::Range<usize>,
    ) -> Vec<BoundingRect> {
        let Some(node) = self.get_node(node_id) else {
            return Vec::new();
        };
        let Some(inline_root) = node.text_inline_root(self.nodes, &self.layout) else {
            return Vec::new();
        };
        self.inline_boxes_to_client(
            inline_root,
            node.text_fragment_boxes(self.nodes, &self.layout, source)
                .into_iter(),
        )
        .collect()
    }

    fn inline_boxes_to_client<'a>(
        &self,
        inline_root: &Node,
        boxes: impl Iterator<Item = taffy::Rect<f32>> + 'a,
    ) -> impl Iterator<Item = BoundingRect> + 'a {
        let mut mapping = self.client_mapping(inline_root, true);
        let scroll = self.layout.scroll_offset(inline_root.id);
        mapping.origin -= Vec2::new(scroll.x, scroll.y);
        boxes.map(move |rect| mapping.quad(local_rect(rect)).bounding_rect())
    }

    pub(crate) fn transformed_below(
        &self,
        node_id: NodeId,
        stop: Option<NodeId>,
        rect: Rect,
    ) -> Rect {
        self.ancestor_transform(node_id, stop)
            .map_or(rect, |transform| transform.transform_rect_bbox(rect))
    }
}

fn local_rect(rect: taffy::Rect<f32>) -> Rect {
    Rect::new(
        rect.left.into(),
        rect.top.into(),
        rect.right.into(),
        rect.bottom.into(),
    )
}

fn inset(rect: Rect, area: BoxArea, edges: &BoxEdges) -> Rect {
    let sides = match area {
        BoxArea::Margin => edges.margin.map(|side| -side),
        BoxArea::Border => return rect,
        BoxArea::Padding => edges.border,
        BoxArea::Content => edges.border + edges.padding,
    }
    .map(f64::from);
    Rect::new(
        rect.x0 + sides.left,
        rect.y0 + sides.top,
        (rect.x1 - sides.right).max(rect.x0 + sides.left),
        (rect.y1 - sides.bottom).max(rect.y0 + sides.top),
    )
}
