use dom::NodeId;
use encoding_rs::Encoding;
use selectors::context::QuirksMode;
use servo_style::{
    font_face::{FontFaceRule, FontFaceSourceFormat, FontFaceSourceFormatKeyword, Source},
    media_queries::MediaList,
    servo_arc::Arc as ServoArc,
    shared_lock::{Locked, SharedRwLock, SharedRwLockReadGuard},
    stylesheets::{
        AllowImportRules, DocumentStyleSheet, ImportRule, Origin, Stylesheet,
        StylesheetLoader as ServoStylesheetLoader,
        import_rule::{ImportLayer, ImportSheet, ImportSupportsCondition},
    },
    url::UrlModifiers,
    values::{CssUrl, SourceLocation},
};
use std::{
    cell::RefCell,
    collections::HashSet,
    io::Cursor,
    sync::{Arc, Mutex},
};

use dom::request::{AbortSignal, Bytes, Request};

use parley::FontContext;
use parley::fontique::Blob;
use url::Url;

use crate::text::FaceDescriptors;
pub use crate::text::FontFaceOverrides;
use crate::util::ImageType;

// https://html.spec.whatwg.org/multipage/images.html#img-decoding-process
const MAX_DECODED_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

pub struct ResourceRequest {
    pub id: usize,
    pub request: Request,
}

pub(crate) enum PendingResourceKind {
    Stylesheet {
        node_id: NodeId,
        request_url: Url,
        environment_encoding: &'static Encoding,
    },
    NestedStylesheet {
        request_url: Url,
        media: ServoArc<Locked<MediaList>>,
        import_rule: ServoArc<Locked<ImportRule>>,
        import_depth: usize,
        environment_encoding: &'static Encoding,
    },
    FontFace {
        node_id: Option<NodeId>,
        request_url: Url,
        key: FontFaceLoadKey,
        format: FontFaceSourceFormatKeyword,
        overrides: FontFaceOverrides,
    },
    Image {
        request_url: Url,
        kind: ImageType,
        key: crate::document::ImageKey,
    },
    ObjectImage {
        node_id: NodeId,
        request_url: Url,
        generation: u64,
    },
}

pub(crate) struct PendingImport {
    pub(crate) url: Url,
    pub(crate) modifiers: Option<ServoArc<UrlModifiers>>,
    pub(crate) sheet_url: Option<Url>,
    pub(crate) media: ServoArc<Locked<MediaList>>,
    pub(crate) import_rule: ServoArc<Locked<ImportRule>>,
    pub(crate) import_depth: usize,
    pub(crate) environment_encoding: &'static Encoding,
}

pub(crate) fn stamped_request(url: Url, signal: Option<&AbortSignal>) -> Request {
    let mut req = Request::get(url);
    if let Some(sig) = signal {
        req = req.signal(sig.clone());
    }
    req
}

// https://drafts.csswg.org/css-fonts-4/#font-matching-algorithm
#[derive(Clone)]
pub(crate) struct FontFaceRecord {
    pub(crate) key: FontFaceLoadKey,
    pub(crate) node_id: Option<NodeId>,
    // https://drafts.csswg.org/css-fonts-4/#font-family-desc
    pub(crate) family: String,
    pub(crate) unicode_range: Option<Vec<cssparser::UnicodeRange>>,
    pub(crate) descriptors: style::font_face_match::FaceDescriptors,
    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
    pub(crate) started: bool,
    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
    pub(crate) failed: bool,
    // https://drafts.csswg.org/css-conditional-3/#processing — a rule in a group that does not apply is ignored
    pub(crate) effective: bool,
    pub(crate) loaded: Option<LoadedFontFace>,
}

#[derive(Clone)]
pub(crate) struct LoadedFontFace {
    pub(crate) blob: Blob<u8>,
    pub(crate) overrides: FontFaceOverrides,
}

impl FontFaceRecord {
    // https://drafts.csswg.org/css-fonts-4/#unicode-range-desc
    pub(crate) fn covers_any(&self, codepoints: &HashSet<char>) -> bool {
        let Some(ranges) = &self.unicode_range else {
            return true;
        };
        codepoints.iter().any(|codepoint| {
            let codepoint = *codepoint as u32;
            ranges
                .iter()
                .any(|range| codepoint >= range.start && codepoint <= range.end)
        })
    }
}

pub(crate) fn stylesheet_request(mut request: Request) -> Request {
    request
        .headers
        .insert("accept", "text/css,*/*;q=0.1".parse().unwrap());
    request
}

#[derive(Clone, Debug)]
pub enum Resource {
    Image(ImageType, u32, u32, Arc<Vec<u8>>),
    Svg(ImageType, crate::node::SvgImageData),
    Css(DocumentStyleSheet),
    ImportedCss(ServoArc<Locked<ImportRule>>, ServoArc<Stylesheet>),
    Font(Bytes, FontFaceOverrides),
    None,
}

pub struct ResourceLoadResponse {
    pub request_id: usize,
    pub node_id: Option<NodeId>,
    pub request_url: String,
    pub resolved_url: Option<String>,
    pub image_key: Option<crate::document::ImageKey>,
    pub object_generation: Option<u64>,
    // https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument
    pub origin_clean: bool,
    pub font_face: Option<crate::net::FontFaceLoadKey>,
    pub result: Result<Resource, String>,
}

impl ResourceLoadResponse {
    pub(crate) fn new(
        request_id: usize,
        request_url: &Url,
        resolved_url: String,
        result: Result<Resource, String>,
    ) -> Self {
        Self {
            request_id,
            node_id: None,
            request_url: request_url.to_string(),
            resolved_url: Some(resolved_url),
            image_key: None,
            object_generation: None,
            origin_clean: false,
            font_face: None,
            result,
        }
    }
}

const MAX_IMPORT_DEPTH: usize = 16;

pub(crate) struct StylesheetLoader {
    import_depth: usize,
    sheet_url: Option<Url>,
    encoding: &'static Encoding,
    imports: RefCell<Vec<PendingImport>>,
}

impl StylesheetLoader {
    pub(crate) const fn new(
        import_depth: usize,
        sheet_url: Option<Url>,
        encoding: &'static Encoding,
    ) -> Self {
        Self {
            import_depth,
            sheet_url,
            encoding,
            imports: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn into_imports(self) -> Vec<PendingImport> {
        self.imports.into_inner()
    }
}

impl ServoStylesheetLoader for StylesheetLoader {
    fn request_stylesheet(
        &self,
        url: CssUrl,
        location: SourceLocation,
        lock: &SharedRwLock,
        media: ServoArc<Locked<MediaList>>,
        supports: Option<ImportSupportsCondition>,
        layer: ImportLayer,
    ) -> ServoArc<Locked<ImportRule>> {
        // https://drafts.csswg.org/css-values-4/#url-empty
        let Some(import_url) = url.url().cloned().filter(|_| {
            self.import_depth < MAX_IMPORT_DEPTH && supports.as_ref().is_none_or(|s| s.enabled)
        }) else {
            return ServoArc::new(lock.wrap(ImportRule {
                url,
                stylesheet: ImportSheet::new_refused(),
                supports,
                layer,
                source_location: location,
            }));
        };

        let modifiers = url.modifiers().cloned();
        let import = ServoArc::new(lock.wrap(ImportRule {
            url,
            stylesheet: ImportSheet::new_pending(),
            supports,
            layer,
            source_location: location,
        }));

        self.imports.borrow_mut().push(PendingImport {
            url: import_url.as_ref().clone(),
            modifiers,
            sheet_url: self.sheet_url.clone(),
            media,
            import_rule: import.clone(),
            import_depth: self.import_depth + 1,
            environment_encoding: self.encoding,
        });

        import
    }
}

struct CssEncodings;

impl cssparser::EncodingSupport for CssEncodings {
    type Encoding = &'static Encoding;

    fn from_label(label: &[u8]) -> Option<Self::Encoding> {
        Encoding::for_label(label)
    }

    fn utf8() -> Self::Encoding {
        encoding_rs::UTF_8
    }

    fn is_utf16_be_or_le(encoding: &Self::Encoding) -> bool {
        *encoding == encoding_rs::UTF_16BE || *encoding == encoding_rs::UTF_16LE
    }
}

// https://drafts.csswg.org/css-syntax-3/#input-byte-stream
pub(crate) fn parse_stylesheet_bytes(
    bytes: &Bytes,
    protocol_encoding: Option<&'static Encoding>,
    environment_encoding: &'static Encoding,
    request_url: &Url,
    media: ServoArc<Locked<MediaList>>,
    guard: &SharedRwLock,
    import_depth: usize,
) -> (Stylesheet, Vec<PendingImport>) {
    let fallback = cssparser::stylesheet_encoding::<CssEncodings>(
        bytes,
        protocol_encoding.map(|encoding| encoding.name().as_bytes()),
        Some(environment_encoding),
    );
    let (css, encoding, _) = fallback.decode(bytes);
    // https://drafts.csswg.org/css-cascade-5/#at-import — the importing sheet's encoding is the environment encoding of the sheets it imports
    let loader = StylesheetLoader::new(import_depth, Some(request_url.clone()), encoding);
    let sheet = Stylesheet::from_str(
        &css,
        request_url.clone().into(),
        Origin::Author,
        media,
        guard.clone(),
        Some(&loader),
        None,
        QuirksMode::NoQuirks,
        AllowImportRules::Yes,
    );
    (sheet, loader.into_imports())
}

// https://drafts.csswg.org/css-fonts-4/#src-desc
#[derive(Clone)]
pub struct FontFaceLoadKey {
    pub id: crate::font_face_events::FontFaceId,
    pub rule: ServoArc<Locked<FontFaceRule>>,
    pub sheet_url: Option<Url>,
    pub source_index: usize,
    pub cssom_sheet: u64,
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
pub(crate) fn parse_font_bytes(
    mut format: FontFaceSourceFormatKeyword,
    overrides: FontFaceOverrides,
    bytes: Bytes,
) -> Result<Resource, String> {
    if format == FontFaceSourceFormatKeyword::None && bytes.len() >= 4 {
        format = match &bytes.as_ref()[0..4] {
            b"wOFF" => FontFaceSourceFormatKeyword::Woff,
            b"wOF2" => FontFaceSourceFormatKeyword::Woff2,
            b"OTTO" => FontFaceSourceFormatKeyword::Opentype,
            &[0x00, 0x01, 0x00, 0x00] => FontFaceSourceFormatKeyword::Truetype,
            b"true" => FontFaceSourceFormatKeyword::Truetype,
            _ => FontFaceSourceFormatKeyword::None,
        }
    }

    let mut bytes = bytes;

    match format {
        FontFaceSourceFormatKeyword::Woff => match wuff::decompress_woff1(&bytes) {
            Ok(decompressed) => bytes = Bytes::from(decompressed),
            Err(error) => {
                return Err(format!("woff1 decompression failed: {error}"));
            }
        },
        FontFaceSourceFormatKeyword::Woff2 => match wuff::decompress_woff2(&bytes) {
            Ok(decompressed) => bytes = Bytes::from(decompressed),
            Err(error) => {
                return Err(format!("woff2 decompression failed: {error}"));
            }
        },
        FontFaceSourceFormatKeyword::None => {
            // https://drafts.csswg.org/css-fonts-4/#src-desc
            return Err("no supported font signature found".to_string());
        }
        _ => {}
    }

    Ok(Resource::Font(bytes, overrides))
}

// https://drafts.csswg.org/css-fonts-4/#src-desc
pub(crate) enum FontFaceSourceEntry {
    Local(String),
    Url {
        url: Url,
        modifiers: Option<ServoArc<UrlModifiers>>,
        format: FontFaceSourceFormatKeyword,
    },
}

// https://drafts.csswg.org/css-fonts-4/#src-desc
#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
pub(crate) fn font_face_source(
    rule: &ServoArc<Locked<FontFaceRule>>,
    guard: &SharedRwLockReadGuard,
    index: usize,
) -> Option<FontFaceSourceEntry> {
    let descriptor = &rule.read_with(guard).descriptors;
    let source = descriptor.src.as_ref()?.0.get(index)?;
    let url_source = match source {
        Source::Local(name) => return Some(FontFaceSourceEntry::Local(name.name.to_string())),
        Source::Url(url_source) => url_source,
    };
    let url = url_source.url.url()?;

    let format = match &url_source.format_hint {
        Some(FontFaceSourceFormat::Keyword(keyword)) => *keyword,
        Some(FontFaceSourceFormat::String(string)) => font_format_from_string(string),
        None => font_format_from_extension(url),
    };

    let supported = match format {
        FontFaceSourceFormatKeyword::None
        | FontFaceSourceFormatKeyword::Collection
        | FontFaceSourceFormatKeyword::Opentype
        | FontFaceSourceFormatKeyword::Truetype => true,
        FontFaceSourceFormatKeyword::Woff | FontFaceSourceFormatKeyword::Woff2 => true,
        FontFaceSourceFormatKeyword::EmbeddedOpentype
        | FontFaceSourceFormatKeyword::Svg
        | FontFaceSourceFormatKeyword::Unknown => false,
    };
    if !supported {
        return None;
    }

    Some(FontFaceSourceEntry::Url {
        url: url.as_ref().clone(),
        modifiers: url_source.url.modifiers().cloned(),
        format,
    })
}

pub(crate) fn font_face_overrides(
    rule: &ServoArc<Locked<FontFaceRule>>,
    guard: &SharedRwLockReadGuard,
) -> Option<FontFaceOverrides> {
    let descriptor = &rule.read_with(guard).descriptors;
    let family = descriptor.font_family.as_ref()?;
    Some(FontFaceOverrides {
        family_name: Some(family.name.to_string()),
        descriptors: FaceDescriptors::from_rule(descriptor),
    })
}

fn font_format_from_string(format: &str) -> FontFaceSourceFormatKeyword {
    const FORMATS: &[(&str, FontFaceSourceFormatKeyword)] = &[
        ("collection", FontFaceSourceFormatKeyword::Collection),
        (
            "embedded-opentype",
            FontFaceSourceFormatKeyword::EmbeddedOpentype,
        ),
        ("opentype", FontFaceSourceFormatKeyword::Opentype),
        ("opentype-variations", FontFaceSourceFormatKeyword::Opentype),
        ("otf", FontFaceSourceFormatKeyword::Opentype),
        ("svg", FontFaceSourceFormatKeyword::Svg),
        ("truetype", FontFaceSourceFormatKeyword::Truetype),
        ("truetype-variations", FontFaceSourceFormatKeyword::Truetype),
        ("ttf", FontFaceSourceFormatKeyword::Truetype),
        ("woff", FontFaceSourceFormatKeyword::Woff),
        ("woff-variations", FontFaceSourceFormatKeyword::Woff),
        ("woff2", FontFaceSourceFormatKeyword::Woff2),
        ("woff2-variations", FontFaceSourceFormatKeyword::Woff2),
    ];
    FORMATS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(format))
        .map_or(FontFaceSourceFormatKeyword::Unknown, |(_, format)| *format)
}

fn font_format_from_extension(url: &Url) -> FontFaceSourceFormatKeyword {
    const EXTENSIONS: &[(&str, FontFaceSourceFormatKeyword)] = &[
        ("eot", FontFaceSourceFormatKeyword::EmbeddedOpentype),
        ("otf", FontFaceSourceFormatKeyword::Opentype),
        ("svg", FontFaceSourceFormatKeyword::Svg),
        ("ttc", FontFaceSourceFormatKeyword::Collection),
        ("ttf", FontFaceSourceFormatKeyword::Truetype),
        ("woff", FontFaceSourceFormatKeyword::Woff),
        ("woff2", FontFaceSourceFormatKeyword::Woff2),
    ];
    if url.cannot_be_a_base() {
        return FontFaceSourceFormatKeyword::None;
    }
    let file_name = url.path().rsplit('/').next().unwrap_or_default();
    let Some((_, extension)) = file_name.rsplit_once('.') else {
        return FontFaceSourceFormatKeyword::None;
    };
    EXTENSIONS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(extension))
        .map_or(FontFaceSourceFormatKeyword::None, |(_, format)| *format)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "preserves layout/paint helper signature across callers"
)]
pub(crate) fn parse_image_bytes(
    kind: ImageType,
    font_ctx: &Arc<Mutex<FontContext>>,
    bytes: Bytes,
) -> Result<Resource, String> {
    // https://html.spec.whatwg.org/multipage/images.html#img-decoding-process
    let mut reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .expect("IO errors impossible with Cursor");
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODED_IMAGE_BYTES);
    reader.limits(limits);
    let image_err = match reader.decode() {
        Ok(image) => {
            let width = image.width();
            let height = image.height();
            let raw_rgba8_data = dynamic_image_to_rgba8_raw(image);
            return Ok(Resource::Image(
                kind,
                width,
                height,
                Arc::new(raw_rgba8_data),
            ));
        }
        Err(e) => e.to_string(),
    };

    let svg_err = {
        use crate::util::parse_svg;
        match parse_svg(&bytes, font_ctx, None) {
            Ok(svg) => return Ok(Resource::Svg(kind, svg)),
            Err(e) => e.to_string(),
        }
    };

    Err(format!(
        "Could not parse image ({} bytes): image-crate error: {image_err}; svg fallback error: {svg_err}",
        bytes.len()
    ))
}

fn dynamic_image_to_rgba8_raw(image: image::DynamicImage) -> Vec<u8> {
    match image {
        image::DynamicImage::ImageRgba8(img) => img.into_raw(),
        image::DynamicImage::ImageRgb8(img) => {
            let (width, height) = img.dimensions();
            let src = img.into_raw();
            let mut dst = vec![0u8; (width as usize) * (height as usize) * 4];
            for (pixel, rgb) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<3>().0)
            {
                *pixel = [rgb[0], rgb[1], rgb[2], 255];
            }
            dst
        }
        image::DynamicImage::ImageLuma8(img) => {
            let (width, height) = img.dimensions();
            let src = img.into_raw();
            let mut dst = vec![0u8; (width as usize) * (height as usize) * 4];
            for (pixel, &y) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&src) {
                *pixel = [y, y, y, 255];
            }
            dst
        }
        image::DynamicImage::ImageLumaA8(img) => {
            let (width, height) = img.dimensions();
            let src = img.into_raw();
            let mut dst = vec![0u8; (width as usize) * (height as usize) * 4];
            for (pixel, la) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<2>().0)
            {
                *pixel = [la[0], la[0], la[0], la[1]];
            }
            dst
        }
        other => other.into_rgba8().into_raw(),
    }
}
