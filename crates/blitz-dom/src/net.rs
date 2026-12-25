use blitz_traits::node_id::NodeId;
use selectors::context::QuirksMode;
use std::{
    cell::RefCell,
    collections::HashSet,
    io::Cursor,
    sync::{Arc, Mutex},
};
use style::{
    font_face::{FontFaceRule, FontFaceSourceFormat, FontFaceSourceFormatKeyword, Source},
    media_queries::MediaList,
    servo_arc::Arc as ServoArc,
    shared_lock::{Locked, SharedRwLock, SharedRwLockReadGuard},
    stylesheets::{
        DocumentStyleSheet, ImportRule, Origin, Stylesheet,
        StylesheetLoader as ServoStylesheetLoader,
        import_rule::{ImportLayer, ImportSheet, ImportSupportsCondition},
    },
    values::{CssUrl, SourceLocation},
};

use blitz_traits::net::{AbortSignal, Bytes, Request};

use parley::FontContext;
use url::Url;

use crate::text::FaceDescriptors;
pub use crate::text::FontFaceOverrides;
use crate::util::ImageType;

/// Upper bound on one decoded image.
/// Chromium scales an image to its painted size before decoding; Blitz decodes
/// at the intrinsic size and keeps every pixel, so an untrusted response can
/// otherwise reserve hundreds of megabytes. 128 MiB still admits a
/// 24-megapixel photo (96 MiB of RGBA) and refuses only the extremes
/// (<https://html.spec.whatwg.org/multipage/images.html#img-decoding-process>).
const MAX_DECODED_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

/// A resource fetch emitted by [`crate::BaseDocument`] for the embedder to
/// execute and deliver back via [`crate::BaseDocument::deliver_resource`] or
/// [`crate::BaseDocument::fail_resource`].
pub struct ResourceRequest {
    pub id: usize,
    pub request: Request,
}

pub(crate) enum PendingResourceKind {
    Stylesheet {
        node_id: NodeId,
        request_url: Url,
    },
    NestedStylesheet {
        request_url: Url,
        media: ServoArc<Locked<MediaList>>,
        import_rule: ServoArc<Locked<ImportRule>>,
        import_depth: usize,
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
    pub(crate) sheet_url: Option<Url>,
    pub(crate) media: ServoArc<Locked<MediaList>>,
    pub(crate) import_rule: ServoArc<Locked<ImportRule>>,
    pub(crate) import_depth: usize,
}

pub(crate) fn stamped_request(url: Url, signal: Option<&AbortSignal>) -> Request {
    let mut req = Request::get(url);
    if let Some(sig) = signal {
        req = req.signal(sig.clone());
    }
    req
}

/// One `@font-face` rule the document owns.
///
/// The rule stays here after its source list starts: font matching needs every
/// face of a family to know which one a computed `(font-style, font-weight,
/// font-width)` selects, so a started or failed rule remains a candidate for
/// later text
/// (<https://drafts.csswg.org/css-fonts-4/#font-matching-algorithm>).
#[derive(Clone)]
pub(crate) struct FontFaceRecord {
    /// The rule, its source index, and the CSSOM address it reports at.
    pub(crate) key: FontFaceLoadKey,
    /// The owner node whose response carries its CORS/referrer state.
    pub(crate) node_id: Option<NodeId>,
    /// The `font-family` descriptor, lowercased for case-insensitive matching
    /// against computed `font-family` values
    /// (<https://drafts.csswg.org/css-fonts-4/#font-family-desc>).
    pub(crate) family: String,
    /// The `unicode-range` descriptor. `None` means the initial range, which
    /// covers every codepoint.
    pub(crate) unicode_range: Option<Vec<cssparser::UnicodeRange>>,
    /// The descriptors font matching compares.
    pub(crate) descriptors: crate::font_face_match::FaceDescriptors,
    /// Whether the rule's source list started loading. A deferred face starts
    /// once, when a rendered run first selects it
    /// (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
    pub(crate) started: bool,
    /// The source list settled as an error. The rule is then not a face of the
    /// family for matching
    /// (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
    pub(crate) failed: bool,
}

impl FontFaceRecord {
    /// Whether `codepoints` contains a character the rule's `unicode-range`
    /// covers (<https://drafts.csswg.org/css-fonts-4/#unicode-range-desc>).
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
    // Fetch's default Accept value for a request with the "style" destination.
    request
        .headers
        .insert("accept", "text/css,*/*;q=0.1".parse().unwrap());
    request
}

#[derive(Clone, Debug)]
pub enum Resource {
    Image(ImageType, u32, u32, Arc<Vec<u8>>),
    #[cfg(feature = "svg")]
    Svg(ImageType, crate::node::SvgImageData),
    Css(DocumentStyleSheet),
    /// Stylesheet loaded for an `@import` rule, to be attached to the rule on the document thread
    ImportedCss(ServoArc<Locked<ImportRule>>, ServoArc<Stylesheet>),
    Font(Bytes, FontFaceOverrides),
    None,
}

pub struct ResourceLoadResponse {
    pub request_id: usize,
    pub node_id: Option<NodeId>,
    pub request_url: String,
    pub resolved_url: Option<String>,
    /// The `(url, crossorigin)` key an image request was filed under.
    pub image_key: Option<crate::document::ImageKey>,
    /// The `<object>` request this response settles, for the node `node_id`.
    pub object_generation: Option<u64>,
    /// Whether the response is origin-clean, so an image request that settles
    /// with it carries the taint into canvas
    /// (<https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument>).
    pub origin_clean: bool,
    /// The `@font-face` rule and source index a font response belongs to.
    pub font_face: Option<crate::net::FontFaceLoadKey>,
    pub result: Result<Resource, String>,
}

/// Maximum depth of nested `@import` rules. Imports nested deeper than this
/// are refused, preventing unbounded recursion (e.g. a stylesheet whose
/// resolved `@import` URL yields another stylesheet importing in turn, with
/// the URL growing geometrically at each level).
const MAX_IMPORT_DEPTH: usize = 16;

pub(crate) struct StylesheetLoader {
    import_depth: usize,
    /// Location of the stylesheet this loader is parsing, if it has one. A
    /// nested sheet's request uses it as its referrer
    /// (<https://w3c.github.io/webappsec-referrer-policy/#integration-with-css>).
    sheet_url: Option<Url>,
    imports: RefCell<Vec<PendingImport>>,
}

impl StylesheetLoader {
    pub(crate) fn new(import_depth: usize, sheet_url: Option<Url>) -> Self {
        Self {
            import_depth,
            sheet_url,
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
        // A refused import installs nothing: one nested too deep, one whose
        // condition is unsupported, and one whose URL does not resolve. An
        // empty `url()` names no sheet, so resolving it against the base URL
        // and fetching that would request the document itself
        // (<https://drafts.csswg.org/css-values-4/#url-empty>).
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

        let import = ServoArc::new(lock.wrap(ImportRule {
            url,
            stylesheet: ImportSheet::new_pending(),
            supports,
            layer,
            source_location: location,
        }));

        self.imports.borrow_mut().push(PendingImport {
            url: import_url.as_ref().clone(),
            sheet_url: self.sheet_url.clone(),
            media,
            import_rule: import.clone(),
            import_depth: self.import_depth + 1,
        });

        import
    }
}

pub(crate) fn parse_stylesheet_bytes(
    bytes: &Bytes,
    request_url: &Url,
    media: ServoArc<Locked<MediaList>>,
    guard: &SharedRwLock,
    import_depth: usize,
) -> (Stylesheet, Vec<PendingImport>) {
    let loader = StylesheetLoader::new(import_depth, Some(request_url.clone()));
    let sheet = Stylesheet::from_bytes(
        bytes,
        request_url.clone().into(),
        None,
        None,
        Origin::Author,
        media,
        guard.clone(),
        Some(&loader),
        None,
        QuirksMode::NoQuirks,
    );
    (sheet, loader.into_imports())
}

/// One in-flight `@font-face` fetch: the rule the source list came from, the
/// index of the source being fetched, and the parse hints that source gave.
/// The document thread uses the rule to advance the source list when this
/// source fails, and the CSSOM address to report the outcome where script can
/// find the rule
/// (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
#[derive(Clone)]
pub struct FontFaceLoadKey {
    pub id: crate::font_face_events::FontFaceId,
    pub rule: ServoArc<Locked<FontFaceRule>>,
    /// The URL the fetch was made from, so the next source's request carries
    /// the same referrer the first one did
    /// (<https://w3c.github.io/webappsec-referrer-policy/#integration-with-css>).
    pub sheet_url: Option<Url>,
    pub source_index: usize,
    pub cssom_sheet: u64,
}

pub(crate) fn parse_font_bytes(
    mut format: FontFaceSourceFormatKeyword,
    overrides: FontFaceOverrides,
    bytes: Bytes,
) -> Result<Resource, String> {
    if format == FontFaceSourceFormatKeyword::None && bytes.len() >= 4 {
        format = match &bytes.as_ref()[0..4] {
            // WOFF (v1) files begin with 0x774F4646 ('wOFF' in ascii)
            // See: <https://w3c.github.io/woff/woff1/spec/Overview.html#WOFFHeader>
            #[cfg(feature = "woff")]
            b"wOFF" => FontFaceSourceFormatKeyword::Woff,
            // WOFF2 files begin with 0x774F4632 ('wOF2' in ascii)
            // See: <https://w3c.github.io/woff/woff2/#woff20Header>
            #[cfg(feature = "woff")]
            b"wOF2" => FontFaceSourceFormatKeyword::Woff2,
            // Opentype fonts with CFF data begin with 0x4F54544F ('OTTO' in ascii)
            // See: <https://learn.microsoft.com/en-us/typography/opentype/spec/otff#organization-of-an-opentype-font>
            b"OTTO" => FontFaceSourceFormatKeyword::Opentype,
            // Opentype fonts truetype outlines begin with 0x00010000
            // See: <https://learn.microsoft.com/en-us/typography/opentype/spec/otff#organization-of-an-opentype-font>
            &[0x00, 0x01, 0x00, 0x00] => FontFaceSourceFormatKeyword::Truetype,
            // Truetype fonts begin with 0x74727565 ('true' in ascii)
            // See: <https://developer.apple.com/fonts/TrueType-Reference-Manual/RM06/Chap6.html#ScalerTypeNote>
            b"true" => FontFaceSourceFormatKeyword::Truetype,
            _ => FontFaceSourceFormatKeyword::None,
        }
    }

    // Satisfy rustc's mutability linting with woff feature both enabled/disabled
    #[cfg(feature = "woff")]
    let mut bytes = bytes;

    match format {
        #[cfg(feature = "woff")]
        FontFaceSourceFormatKeyword::Woff => match wuff::decompress_woff1(&bytes) {
            Ok(decompressed) => bytes = Bytes::from(decompressed),
            Err(error) => {
                return Err(format!("woff1 decompression failed: {error}"));
            }
        },
        #[cfg(feature = "woff")]
        FontFaceSourceFormatKeyword::Woff2 => match wuff::decompress_woff2(&bytes) {
            Ok(decompressed) => bytes = Bytes::from(decompressed),
            Err(error) => {
                return Err(format!("woff2 decompression failed: {error}"));
            }
        },
        FontFaceSourceFormatKeyword::None => {
            // Bytes that carry no known font magic register no face, so
            // the source failed and the list moves on
            // (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
            return Err("no supported font signature found".to_string());
        }
        _ => {}
    }

    Ok(Resource::Font(bytes, overrides))
}

/// One `@font-face` source at an index in the rule's list that can start a
/// fetch. A `local()` family is not here: fontique offers no way to make a
/// family the collection already holds become the source of another family
/// name, so a `local()` entry is a failed source and the walk falls through
/// to the next entry (the gap is recorded in the embedder's
/// `docs/upstream.md`; <https://drafts.csswg.org/css-fonts-4/#src-desc>).
pub(crate) enum FontFaceSourceEntry {
    Url(Url, FontFaceSourceFormatKeyword),
}

/// Reads `rule`'s `src` list at `index`, or `None` when that entry cannot
/// name a font: an unsupported format, an unresolvable url, or no entry at
/// that index. The document thread skips `None` entries and moves the index
/// forward (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
pub(crate) fn font_face_source(
    rule: &ServoArc<Locked<FontFaceRule>>,
    guard: &SharedRwLockReadGuard,
    index: usize,
) -> Option<FontFaceSourceEntry> {
    let descriptor = &rule.read_with(guard).descriptors;
    let source = descriptor.src.as_ref()?.0.get(index)?;
    let url_source = match source {
        Source::Local(_) => return None,
        Source::Url(url_source) => url_source,
    };
    // A relative url with no base url to resolve against
    // yields None; skip the source instead of panicking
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
        FontFaceSourceFormatKeyword::Woff | FontFaceSourceFormatKeyword::Woff2 => {
            cfg!(feature = "woff")
        }
        FontFaceSourceFormatKeyword::EmbeddedOpentype
        | FontFaceSourceFormatKeyword::Svg
        | FontFaceSourceFormatKeyword::Unknown => false,
    };
    if !supported {
        return None;
    }

    Some(FontFaceSourceEntry::Url(url.as_ref().clone(), format))
}

/// The `@font-face` descriptors parley registers the rule's bytes under.
/// `None` when the rule declares no family to alias the bytes as.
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

/// Map a `format("...")` string hint to a format. Besides the keywords, this
/// accepts the legacy `-variations` strings and the `ttf`/`otf` extensions.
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

/// Guess a font's format from the file extension of its url's path. Urls
/// with no known extension, such as `data:` urls, get
/// `FontFaceSourceFormatKeyword::None` and are sniffed from their bytes once
/// fetched.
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

pub(crate) fn parse_image_bytes(
    kind: ImageType,
    font_ctx: &Arc<Mutex<FontContext>>,
    bytes: Bytes,
) -> Result<Resource, String> {
    // One decoded image is capped at the canvas bitmap budget, so a
    // response whose declared dimensions would need a larger pixel buffer
    // is refused before the decoder allocates it
    // (<https://html.spec.whatwg.org/multipage/images.html#img-decoding-process>).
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
            let raw_rgba8_data = image.into_rgba8().into_raw();
            return Ok(Resource::Image(
                kind,
                width,
                height,
                Arc::new(raw_rgba8_data),
            ));
        }
        Err(e) => e.to_string(),
    };

    #[cfg(feature = "svg")]
    let svg_err = {
        use crate::util::parse_svg;
        match parse_svg(&bytes, font_ctx, None) {
            Ok(svg) => return Ok(Resource::Svg(kind, svg)),
            Err(e) => e.to_string(),
        }
    };
    #[cfg(not(feature = "svg"))]
    let svg_err = {
        let _ = font_ctx;
        "svg feature disabled"
    };

    Err(format!(
        "Could not parse image ({} bytes): image-crate error: {image_err}; svg fallback error: {svg_err}",
        bytes.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use style::stylesheets::{AllowImportRules, CssRule, StylesheetInDocument, UrlExtraData};

    /// The source the walk resolves at `index` for each `@font-face` rule in
    /// `css`, spelled for assertion: a url as its url and format, a
    /// `local()` family as `local(name)`, and an unusable source as `None`.
    fn sources_at(css: &str, index: usize) -> Vec<Option<(String, FontFaceSourceFormatKeyword)>> {
        let lock = SharedRwLock::new();
        let base_url = Url::parse("https://example.com/css/style.css").unwrap();
        let sheet = Stylesheet::from_str(
            css,
            UrlExtraData(ServoArc::new(base_url)),
            Origin::Author,
            ServoArc::new(lock.wrap(MediaList::empty())),
            lock.clone(),
            None,
            None,
            QuirksMode::NoQuirks,
            AllowImportRules::No,
        );
        let guard = lock.read();
        sheet
            .contents(&guard)
            .rules(&guard)
            .iter()
            .filter_map(|rule| match rule {
                CssRule::FontFace(font_face) => Some(font_face.clone()),
                _ => None,
            })
            .map(|rule| {
                font_face_source(&rule, &guard, index)
                    .map(|FontFaceSourceEntry::Url(url, format)| (url.to_string(), format))
            })
            .collect()
    }

    const GLYPHICONS: &str = "@font-face {
        font-family: 'Glyphicons Halflings';
        src: url('../fonts/glyphicons-halflings-regular.eot');
        src: url('../fonts/glyphicons-halflings-regular.eot?#iefix') format('embedded-opentype'),
            url('../fonts/glyphicons-halflings-regular.woff2') format('woff2'),
            url('../fonts/glyphicons-halflings-regular.woff') format('woff'),
            url('../fonts/glyphicons-halflings-regular.ttf') format('truetype'),
            url('../fonts/glyphicons-halflings-regular.svg#glyphicons_halflingsregular') format('svg');
    }";

    #[test]
    fn linked_and_imported_stylesheets_advertise_css() {
        use crate::{Attribute, BaseDocument, DocumentConfig, qual_name};

        let mut doc = BaseDocument::new(DocumentConfig {
            base_url: Some("https://example.com/".into()),
            resource_loading_enabled: true,
            ..Default::default()
        });
        let root = doc.root_node().id;
        {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html", html), vec![]);
            let link = mutator.create_element(
                qual_name!("link", html),
                vec![
                    Attribute {
                        name: qual_name!("rel"),
                        value: "stylesheet".into(),
                    },
                    Attribute {
                        name: qual_name!("href"),
                        value: "linked.css".into(),
                    },
                ],
            );
            mutator.append_children(root, &[html]);
            mutator.append_children(html, &[link]);
        }
        doc.make_stylesheet(r#"@import "imported.css";"#, Origin::Author);

        let requests = doc.take_resource_requests();
        assert_eq!(requests.len(), 2);
        for (req, path) in requests.iter().zip(["/linked.css", "/imported.css"]) {
            assert_eq!(req.request.url.path(), path);
            assert_eq!(
                req.request
                    .headers
                    .get("accept")
                    .map(|value| value.to_str().unwrap()),
                Some("text/css,*/*;q=0.1"),
            );
        }
    }

    /// Only a changed value is an appropriate time to fetch the sheet again
    /// (<https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet>).
    #[test]
    fn a_link_refetches_only_when_its_attribute_changes() {
        use crate::{BaseDocument, DocumentConfig, QualName, qual_name};

        let mut doc = BaseDocument::new(DocumentConfig {
            base_url: Some("https://example.com/".into()),
            resource_loading_enabled: true,
            ..Default::default()
        });
        let root = doc.root_node().id;
        let link = {
            let mut mutator = doc.mutate();
            let link = mutator.create_element(qual_name!("link", html), vec![]);
            mutator.append_children(root, &[link]);
            mutator.set_attribute(link, qual_name!("rel"), "stylesheet");
            link
        };
        let mut total = 0;
        let mut fetches = |name: QualName, value: &str| {
            doc.mutate().set_attribute(link, name, value);
            total += doc.take_resource_requests().len();
            total
        };
        assert_eq!(fetches(qual_name!("href"), "a.css"), 1);
        assert_eq!(fetches(qual_name!("href"), "a.css"), 1);
        assert_eq!(fetches(qual_name!("rel"), "stylesheet"), 1);
        assert_eq!(fetches(qual_name!("href"), "b.css"), 2);
    }

    #[test]
    fn import_with_unparsable_url_is_refused() {
        // `http://[::1` does not parse, so the rule has no resolved URL.
        let loader = StylesheetLoader::new(0, None);
        let lock = SharedRwLock::new();
        let base_url = Url::parse("https://example.com/style.css").unwrap();
        Stylesheet::from_str(
            r#"@import url("http://[::1"); @import "ok.css";"#,
            UrlExtraData(ServoArc::new(base_url)),
            Origin::Author,
            ServoArc::new(lock.wrap(MediaList::empty())),
            lock.clone(),
            Some(&loader),
            None,
            QuirksMode::NoQuirks,
            AllowImportRules::Yes,
        );
        assert_eq!(
            loader.into_imports().len(),
            1,
            "only the valid import is fetched"
        );
    }

    #[test]
    fn bootstrap_glyphicons_skip_eot_source() {
        // The second `src` declaration wins; its first entry names an
        // embedded-opentype url, which cannot start a fetch. The walk moves
        // to the first source that can
        // (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
        assert_eq!(
            sources_at(GLYPHICONS, 0),
            [None],
            "the eot?#iefix source is unsupported"
        );
        if cfg!(feature = "woff") {
            assert_eq!(
                sources_at(GLYPHICONS, 1),
                [Some((
                    "https://example.com/fonts/glyphicons-halflings-regular.woff2".to_string(),
                    FontFaceSourceFormatKeyword::Woff2,
                ))]
            );
        } else {
            assert_eq!(sources_at(GLYPHICONS, 1), [None], "woff2 needs the feature");
            assert_eq!(sources_at(GLYPHICONS, 2), [None], "woff needs the feature");
            assert_eq!(
                sources_at(GLYPHICONS, 3),
                [Some((
                    "https://example.com/fonts/glyphicons-halflings-regular.ttf".to_string(),
                    FontFaceSourceFormatKeyword::Truetype,
                ))]
            );
        }
    }

    #[test]
    fn format_strings_map_to_formats() {
        use FontFaceSourceFormatKeyword as Kw;
        for (string, format) in [
            ("collection", Kw::Collection),
            ("embedded-opentype", Kw::EmbeddedOpentype),
            ("opentype", Kw::Opentype),
            ("OpenType", Kw::Opentype),
            ("opentype-variations", Kw::Opentype),
            ("otf", Kw::Opentype),
            ("svg", Kw::Svg),
            ("truetype", Kw::Truetype),
            ("truetype-variations", Kw::Truetype),
            ("ttf", Kw::Truetype),
            ("woff", Kw::Woff),
            ("woff-variations", Kw::Woff),
            ("woff2", Kw::Woff2),
            ("woff2-variations", Kw::Woff2),
            ("x-unknown", Kw::Unknown),
        ] {
            assert_eq!(font_format_from_string(string), format, "{string}");
        }
    }

    #[test]
    fn extension_ignores_query_and_fragment() {
        use FontFaceSourceFormatKeyword as Kw;
        for (url, format) in [
            ("https://example.com/a.eot?#iefix", Kw::EmbeddedOpentype),
            ("https://example.com/a.svg#font", Kw::Svg),
            ("https://example.com/a.TTF?v=4.7.0", Kw::Truetype),
            ("https://example.com/a.otf", Kw::Opentype),
            ("https://example.com/a.woff2?v=1#x", Kw::Woff2),
            ("https://example.com/fonts.v2/font", Kw::None),
            ("https://example.com/font?name=a.ttf", Kw::None),
            ("data:font/ttf;base64,AAEAAA.ttf", Kw::None),
        ] {
            let url = Url::parse(url).unwrap();
            assert_eq!(font_format_from_extension(&url), format, "{url}");
        }
    }

    #[test]
    fn unsupported_sources_are_skipped() {
        use FontFaceSourceFormatKeyword as Kw;
        let css = "@font-face { font-family: a; src: url(a.ttf) format('x-unknown'), url(a.otf); }
            @font-face { font-family: b; src: url(b.svg#b), url(b.eot), url(b.ttf?v=1#x); }
            @font-face { font-family: c; src: url(c.eot) format(embedded-opentype); }
            @font-face { font-family: d; src: url(d.eot) format(truetype); }";
        assert_eq!(
            sources_at(css, 0),
            [
                None,
                None,
                None,
                Some(("https://example.com/css/d.eot".to_string(), Kw::Truetype)),
            ],
            "only rule d's first source can start a fetch"
        );
        assert_eq!(
            sources_at(css, 1),
            [
                Some(("https://example.com/css/a.otf".to_string(), Kw::Opentype)),
                None,
                None,
                None,
            ],
        );
        assert_eq!(
            sources_at(css, 2),
            [
                None,
                Some((
                    "https://example.com/css/b.ttf?v=1#x".to_string(),
                    Kw::Truetype
                )),
                None,
                None,
            ],
        );
    }

    #[test]
    fn a_local_source_is_a_failed_source() {
        // fontique cannot make a family the collection already holds become
        // the source of another family name, so a local() entry cannot start
        // a fetch (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
        assert_eq!(
            sources_at(
                "@font-face { font-family: x; src: url(a.ttf), local(My Face), url(b.ttf) }",
                1
            ),
            [None],
        );
    }

    /// A GIF that declares an 8192×8192 logical screen but carries one pixel in
    /// its first frame: a full decode would need a 256 MiB RGBA buffer. The
    /// decode budget refuses it before that buffer exists
    /// (<https://html.spec.whatwg.org/multipage/images.html#img-decoding-process>).
    #[test]
    fn an_image_over_the_decode_budget_is_refused() {
        let mut gif = Vec::new();
        gif.extend_from_slice(b"GIF89a");
        // Logical screen 8192×8192 (256 MiB of RGBA), global colour table of
        // two entries.
        gif.extend_from_slice(&[0x00, 0x20, 0x00, 0x20, 0x80, 0x00, 0x00]);
        gif.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        // One 1×1 image frame, then the trailer.
        gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
        gif.extend_from_slice(&[0x02, 0x02, 0x44, 0x01, 0x00, 0x3B]);

        let result = parse_image_bytes(
            ImageType::Image,
            &Arc::new(Mutex::new(FontContext::new())),
            Bytes::from(gif),
        );
        assert!(
            result.is_err(),
            "a 256 MiB frame must be refused, not decoded"
        );
    }
}
