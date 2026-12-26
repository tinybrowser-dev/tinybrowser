use std::sync::Arc;

use usvg::roxmltree;

#[derive(Debug, Clone, Copy, Default)]
pub struct SvgIntrinsicDimensions {
    pub width: Option<svgtypes::Length>,
    pub height: Option<svgtypes::Length>,
    pub view_box: Option<usvg::NonZeroRect>,
    pub preserve_aspect_ratio: svgtypes::AspectRatio,
    pub degenerate_view_box: bool,
}

impl SvgIntrinsicDimensions {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn from_xmltree(doc: &roxmltree::Document) -> Self {
        let root = doc.root_element();

        let parse_length = |name: &str| -> Option<svgtypes::Length> {
            root.attribute(name)?.parse::<svgtypes::Length>().ok()
        };
        let view_box_dims = root.attribute("viewBox").and_then(|s| {
            let mut numbers = svgtypes::NumberListParser::from(s);
            let x = numbers.next()?.ok()? as f32;
            let y = numbers.next()?.ok()? as f32;
            let w = numbers.next()?.ok()? as f32;
            let h = numbers.next()?.ok()? as f32;
            (numbers.next().is_none() && w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0)
                .then_some((x, y, w, h))
        });
        let view_box =
            view_box_dims.and_then(|(x, y, w, h)| usvg::NonZeroRect::from_xywh(x, y, w, h));
        let degenerate_view_box = view_box_dims.is_some_and(|(_, _, w, h)| w == 0.0 || h == 0.0);
        let preserve_aspect_ratio = root
            .attribute("preserveAspectRatio")
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();

        Self {
            width: parse_length("width"),
            height: parse_length("height"),
            view_box,
            preserve_aspect_ratio,
            degenerate_view_box,
        }
    }

    #[must_use]
    pub fn is_zero_sized(&self) -> bool {
        use svgtypes::LengthUnit;
        let zero = |length: Option<svgtypes::Length>| {
            length.is_some_and(|length| length.unit != LengthUnit::Percent && length.number == 0.0)
        };
        zero(self.width) || zero(self.height)
    }
}

#[derive(Debug, Clone)]
pub struct SvgImageData {
    pub tree: Arc<usvg::Tree>,
    pub intrinsic_dimensions: SvgIntrinsicDimensions,
}

#[derive(Debug)]
pub enum SvgError {
    Usvg(usvg::Error),
    ReferenceCycle { attribute: &'static str },
}

impl From<usvg::Error> for SvgError {
    fn from(error: usvg::Error) -> Self {
        Self::Usvg(error)
    }
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usvg(error) => error.fmt(f),
            Self::ReferenceCycle { attribute } => {
                write!(f, "the {attribute} reference chain returns to itself")
            }
        }
    }
}

impl SvgImageData {
    pub fn from_data(
        data: &[u8],
        options: &usvg::Options,
        resolvers: &usvg::Resolvers,
    ) -> Result<Self, SvgError> {
        let decompressed;
        let data = if data.starts_with(&[0x1f, 0x8b]) {
            decompressed = usvg::decompress_svgz(data)?;
            decompressed.as_slice()
        } else {
            data
        };

        let text = std::str::from_utf8(data).map_err(|_| usvg::Error::NotAnUtf8Str)?;
        let xml_options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(text, xml_options)
            .map_err(usvg::Error::ParsingFailed)?;
        // https://drafts.csswg.org/css-masking-1/#ClipPathElement
        if let Some(attribute) = reference_cycle(&doc) {
            return Err(SvgError::ReferenceCycle { attribute });
        }
        let intrinsic_dimensions = SvgIntrinsicDimensions::from_xmltree(&doc);
        let tree = match usvg::Tree::from_xmltree(&doc, options, resolvers) {
            Ok(tree) => tree,
            Err(_) if intrinsic_dimensions.is_zero_sized() => usvg::Tree::from_str(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>",
                options,
                resolvers,
            )?,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            tree: Arc::new(tree),
            intrinsic_dimensions,
        })
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn intrinsic_width(&self) -> Option<f32> {
        use svgtypes::LengthUnit;
        self.intrinsic_dimensions
            .width
            .filter(|len| len.unit != LengthUnit::Percent)
            .map(|len| match len.unit {
                LengthUnit::None | LengthUnit::Px => len.number as f32,
                _ => self.tree.size().width(),
            })
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn intrinsic_height(&self) -> Option<f32> {
        use svgtypes::LengthUnit;
        self.intrinsic_dimensions
            .height
            .filter(|len| len.unit != LengthUnit::Percent)
            .map(|len| match len.unit {
                LengthUnit::None | LengthUnit::Px => len.number as f32,
                _ => self.tree.size().height(),
            })
    }

    #[must_use]
    pub fn viewbox_aspect_ratio(&self) -> Option<f32> {
        self.intrinsic_dimensions
            .view_box
            .map(|view_box| view_box.width() / view_box.height())
    }

    #[must_use]
    pub fn viewport_transform(&self, width: f32, height: f32) -> usvg::Transform {
        let size = self.tree.size();
        let stretch = usvg::Transform::from_scale(width / size.width(), height / size.height());
        let Some(view_box) = self.intrinsic_dimensions.view_box else {
            return stretch;
        };
        let aspect = self.intrinsic_dimensions.preserve_aspect_ratio;
        let view_box_to_tree = view_box_transform(view_box, aspect, size.width(), size.height());
        match view_box_to_tree.invert() {
            Some(tree_to_view_box) => {
                view_box_transform(view_box, aspect, width, height).pre_concat(tree_to_view_box)
            }
            None => stretch,
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn resolved_width(&self, container_width: Option<f32>) -> Option<f32> {
        use svgtypes::LengthUnit;
        match self.intrinsic_dimensions.width {
            Some(len) if len.unit != LengthUnit::Percent => Some(self.tree.size().width()),
            Some(len) => container_width.map(|cw| cw * (len.number as f32) / 100.0),
            None => None,
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn resolved_height(&self, container_height: Option<f32>) -> Option<f32> {
        use svgtypes::LengthUnit;
        match self.intrinsic_dimensions.height {
            Some(len) if len.unit != LengthUnit::Percent => Some(self.tree.size().height()),
            Some(len) => container_height.map(|ch| ch * (len.number as f32) / 100.0),
            None => None,
        }
    }

    #[must_use]
    pub fn aspect_ratio(&self) -> f32 {
        match (self.intrinsic_width(), self.intrinsic_height()) {
            (Some(w), Some(h)) => w / h,
            _ => self.viewbox_aspect_ratio().unwrap_or_else(|| {
                let size = self.tree.size();
                size.width() / size.height()
            }),
        }
    }

    #[must_use]
    pub fn intrinsic_size(&self) -> (f32, f32) {
        let aspect_ratio = self.aspect_ratio();
        match (self.intrinsic_width(), self.intrinsic_height()) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w / aspect_ratio),
            (None, Some(h)) => (h * aspect_ratio, h),
            (None, None) => {
                if self.viewbox_aspect_ratio().is_some() {
                    let scale = (300.0 / aspect_ratio).min(150.0);
                    (scale * aspect_ratio, scale)
                } else {
                    let size = self.tree.size();
                    (size.width(), size.height())
                }
            }
        }
    }
}

fn view_box_transform(
    view_box: usvg::NonZeroRect,
    aspect: svgtypes::AspectRatio,
    width: f32,
    height: f32,
) -> usvg::Transform {
    use svgtypes::Align;

    let sx = width / view_box.width();
    let sy = height / view_box.height();
    let (sx, sy) = if aspect.align == Align::None {
        (sx, sy)
    } else if aspect.slice {
        (sx.max(sy), sx.max(sy))
    } else {
        (sx.min(sy), sx.min(sy))
    };
    let (align_x, align_y) = match aspect.align {
        Align::None | Align::XMinYMin => (0.0, 0.0),
        Align::XMidYMin => (0.5, 0.0),
        Align::XMaxYMin => (1.0, 0.0),
        Align::XMinYMid => (0.0, 0.5),
        Align::XMidYMid => (0.5, 0.5),
        Align::XMaxYMid => (1.0, 0.5),
        Align::XMinYMax => (0.0, 1.0),
        Align::XMidYMax => (0.5, 1.0),
        Align::XMaxYMax => (1.0, 1.0),
    };
    let tx = (width - view_box.width() * sx) * align_x - view_box.x() * sx;
    let ty = (height - view_box.height() * sy) * align_y - view_box.y() * sy;
    usvg::Transform::from_row(sx, 0.0, 0.0, sy, tx, ty)
}

// https://drafts.csswg.org/css-masking-1/#ClipPathElement
fn reference_cycle(doc: &roxmltree::Document<'_>) -> Option<&'static str> {
    [("clipPath", "clip-path"), ("mask", "mask")]
        .into_iter()
        .find(|(element, attribute)| has_reference_cycle(doc, element, attribute))
        .map(|(_, attribute)| attribute)
}

fn has_reference_cycle(doc: &roxmltree::Document<'_>, element: &str, attribute: &str) -> bool {
    use std::collections::HashMap;

    let containers: HashMap<&str, roxmltree::NodeId> = doc
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == element)
        .filter_map(|node| node.attribute("id").map(|id| (id, node.id())))
        .collect();
    if containers.is_empty() {
        return false;
    }
    let mut edges: HashMap<roxmltree::NodeId, Vec<roxmltree::NodeId>> = HashMap::new();
    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        let target = node
            .attribute(attribute)
            .and_then(reference_id)
            .and_then(|id| containers.get(id));
        let Some(&target) = target else {
            continue;
        };
        let owner = node
            .ancestors()
            .find(|ancestor| {
                ancestor.is_element()
                    && ancestor.tag_name().name() == element
                    && ancestor.attribute("id").is_some()
            })
            .map(|ancestor| ancestor.id());
        if let Some(owner) = owner {
            edges.entry(owner).or_default().push(target);
        }
    }

    let mut state: HashMap<roxmltree::NodeId, u8> = HashMap::new();
    for &start in containers.values() {
        if state.get(&start) == Some(&2) {
            continue;
        }
        state.insert(start, 1);
        let mut stack = vec![(start, 0_usize)];
        while let Some((node, edge)) = stack.last_mut() {
            let targets = edges.get(node).map_or(&[][..], Vec::as_slice);
            let Some(&target) = targets.get(*edge) else {
                state.insert(*node, 2);
                stack.pop();
                continue;
            };
            *edge += 1;
            match state.get(&target) {
                Some(1) => return true,
                Some(2) => {}
                _ => {
                    state.insert(target, 1);
                    stack.push((target, 0));
                }
            }
        }
    }
    false
}

fn reference_id(value: &str) -> Option<&str> {
    let url = value.trim_start().strip_prefix("url(")?;
    let inner = &url[..url.find(')')?];
    let target = inner.trim().trim_matches(['"', '\'']).trim();
    target.strip_prefix('#').map(str::trim)
}
