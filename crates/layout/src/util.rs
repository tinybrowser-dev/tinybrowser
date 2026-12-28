use crate::node::{Node, NodeData};
use color::{AlphaColor, Srgb};
use servo_style::color::AbsoluteColor;
use std::borrow::Cow;

pub type Color = AlphaColor<Srgb>;

pub fn decode_font_bytes(bytes: &[u8]) -> Cow<'_, [u8]> {
    if bytes.len() < 4 {
        return Cow::Borrowed(bytes);
    }
    match &bytes[0..4] {
        b"wOFF" => wuff::decompress_woff1(bytes)
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(bytes)),
        b"wOF2" => wuff::decompress_woff2(bytes)
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(bytes)),
        _ => Cow::Borrowed(bytes),
    }
}

use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug)]
pub enum ImageLayerKind {
    Background,
    Mask,
    Content,
}

impl ImageLayerKind {
    #[must_use]
    pub fn image_type(self, idx: usize) -> ImageType {
        match self {
            Self::Background => ImageType::Background(idx),
            Self::Mask => ImageType::Mask(idx),
            Self::Content => ImageType::Content(idx),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageType {
    Image,
    Background(usize),
    Mask(usize),
    Content(usize),
}

pub use dom::Point;

pub fn walk_tree(tree: &crate::NodeTree, indent: usize, node: &Node) {
    if let NodeData::Text(data) = &node.data
        && data
            .content
            .as_lossy_str()
            .chars()
            .all(|c| c.is_ascii_whitespace())
    {
        return;
    }

    print!("{}", " ".repeat(indent));
    let id = node.id;
    match &node.data {
        NodeData::Document(_) => println!("#Document {id}"),

        NodeData::Text(data) => {
            let content_str = data.content.as_lossy_str();
            if content_str.chars().all(|c| c.is_ascii_whitespace()) {
                println!("{id} #text: <whitespace>");
            } else {
                let content = content_str.trim();
                if content.len() > 10 {
                    println!(
                        "#text {id}: {}...",
                        content
                            .split_at(content.char_indices().take(10).last().unwrap().0)
                            .0
                            .escape_default()
                    );
                } else {
                    println!("#text {id}: {}", content.escape_default());
                }
            }
        }

        NodeData::Comment { .. } => println!("<!-- COMMENT {id} -->"),

        NodeData::Fragment { .. } => println!("#{id} #fragment"),
        NodeData::ShadowRoot { .. } => println!("#{id} #shadow-root"),

        NodeData::AnonymousBlock(_) => println!("{id} AnonymousBlock"),

        NodeData::Element(data) => {
            print!("<{} {id}", data.name.local);
            for attr in data.attrs.iter() {
                print!(" {}=\"{}\"", attr.name.local, attr.value);
            }
            if node.has_children() {
                println!(">");
            } else {
                println!("/>");
            }
        } // NodeData::Doctype {
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => println!("<!DOCTYPE {id} {name} \"{public_id}\" \"{system_id}\">"),
        NodeData::ProcessingInstruction { target, .. } => {
            println!("<?{target} {id}?>");
        }
        NodeData::CDataSection { contents } => println!("<![CDATA[{id}: {contents}]]>"),
    }

    if node.has_children() {
        for child_id in node.children_iter(tree) {
            walk_tree(tree, indent + 2, &tree[child_id]);
        }

        if let NodeData::Element(data) = &node.data {
            println!("{}</{}>", " ".repeat(indent), data.name.local);
        }
    }
}

pub(crate) type ImageCache = std::collections::HashMap<
    url::Url,
    std::collections::HashMap<crate::document::ImageFetchMode, crate::document::CachedImage>,
>;

pub(crate) fn parse_svg(
    source: &[u8],
    font_ctx: &Mutex<parley::FontContext>,
    images: Option<(&dom::DocumentUrl, &ImageCache)>,
) -> Result<crate::node::SvgImageData, crate::node::SvgError> {
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(move |href, _, _| {
                let (base_url, image_cache) = images?;
                let url = base_url.resolve_relative(href, encoding_rs::UTF_8)?;
                let cached = image_cache
                    .get(&url)?
                    .get(&crate::document::ImageFetchMode::default())?;
                svg_image_kind(&cached.image)
            }),
        },
        font: &crate::text::svg_fonts::SvgFontResolver::new(font_ctx),
    };
    crate::node::SvgImageData::from_data(source, &usvg::Options::default(), &resolvers)
}

fn svg_image_kind(image: &crate::node::ImageData) -> Option<usvg::ImageKind> {
    use crate::node::ImageData;
    match image {
        ImageData::Raster(raster) => {
            encode_png(raster).map(|png| usvg::ImageKind::PNG(Arc::new(png)))
        }
        ImageData::Svg(svg) => Some(usvg::ImageKind::SVG((*svg.tree).clone())),
        ImageData::None => None,
    }
}

fn encode_png(image: &crate::node::RasterImageData) -> Option<Vec<u8>> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fastest);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(image.data.data()).ok()?;
    writer.finish().ok()?;
    Some(png)
}

pub trait ToColorColor {
    fn as_color_color(&self) -> Color;
}
impl ToColorColor for AbsoluteColor {
    fn as_color_color(&self) -> Color {
        Color::new(
            *self
                .to_color_space(servo_style::color::ColorSpace::Srgb)
                .raw_components(),
        )
    }
}
