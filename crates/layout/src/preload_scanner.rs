use std::cell::{Cell, RefCell};

use html5ever::buffer_queue::BufferQueue;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::{LocalName, local_name, ns};

use crate::NodeId;

// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing — what the unread input asks for, in input order
#[derive(Clone, Debug)]
pub enum SpeculativeToken {
    // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
    BaseHref(String),
    // https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-content-security-policy
    ContentSecurityPolicy(String),
    // https://html.spec.whatwg.org/multipage/semantics.html#meta-referrer
    ReferrerPolicy(String),
    Stylesheet(SpeculativeStylesheet),
    Script(SpeculativeScript),
    Image(SpeculativeImage),
}

// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
#[derive(Clone, Debug)]
pub struct SpeculativeStylesheet {
    pub href: String,
    pub media: Option<String>,
    pub crossorigin: Option<String>,
    pub referrer_policy: Option<String>,
    pub integrity: Option<String>,
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
#[derive(Clone, Debug)]
pub struct SpeculativeScript {
    pub src: String,
    pub type_: Option<String>,
    pub language: Option<String>,
    // https://html.spec.whatwg.org/multipage/scripting.html#attr-script-nomodule
    pub nomodule: bool,
    pub nonce: String,
    pub crossorigin: Option<String>,
    pub referrer_policy: Option<String>,
    pub integrity: Option<String>,
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
#[derive(Clone, Debug)]
pub struct SpeculativeImage {
    pub src: Option<String>,
    pub srcset: Option<String>,
    pub in_picture: bool,
    pub crossorigin: Option<String>,
    pub referrer_policy: Option<String>,
}

pub struct PreloadScan {
    // https://html.spec.whatwg.org/multipage/parsing.html#start-the-speculative-html-parser — the tokens start again from the first unread character
    pub restarted: bool,
    pub tokens: Vec<SpeculativeToken>,
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-stack-of-open-elements — only the elements that change what a later tag means
#[derive(Clone, Debug, PartialEq, Eq)]
enum OpenElement {
    Svg,
    MathMl,
    // https://html.spec.whatwg.org/multipage/parsing.html#html-integration-point
    // https://html.spec.whatwg.org/multipage/parsing.html#mathml-text-integration-point
    IntegrationPoint(LocalName),
    Template,
    // https://html.spec.whatwg.org/multipage/scripting.html#attr-template-shadowrootmode
    ShadowRootTemplate,
    Picture,
}

impl OpenElement {
    fn local_name(&self) -> LocalName {
        match self {
            Self::Svg => local_name!("svg"),
            Self::MathMl => local_name!("math"),
            Self::IntegrationPoint(name) => name.clone(),
            Self::Template | Self::ShadowRootTemplate => local_name!("template"),
            Self::Picture => local_name!("picture"),
        }
    }

    fn is_template(&self) -> bool {
        matches!(self, Self::Template | Self::ShadowRootTemplate)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Html,
    Svg,
    MathMl,
}

// https://html.spec.whatwg.org/multipage/parsing.html#start-the-speculative-html-parser — "whose … stack of open elements … are the same as parser's"
#[derive(Clone, Debug, Default)]
pub struct ParserPosition {
    open_elements: Vec<OpenElement>,
    in_head: bool,
}

impl ParserPosition {
    // https://html.spec.whatwg.org/multipage/parsing.html#the-stack-of-open-elements
    #[must_use]
    pub fn after_script(base: crate::DocRef<'_>, script: NodeId) -> Self {
        let mut position = Self::default();
        for node in crate::web_dom::tree::shadow_including_ancestors(base, Some(script)).skip(1) {
            if matches!(node.data, crate::NodeData::ShadowRoot { .. }) {
                position.open_elements.push(OpenElement::ShadowRootTemplate);
            }
            let Some(element) = node.element_data() else {
                continue;
            };
            let name = &element.name;
            if name.ns == ns!(html) {
                position.in_head |= name.local == local_name!("head");
                if name.local == local_name!("picture") {
                    position.open_elements.push(OpenElement::Picture);
                }
            } else if name.ns == ns!(svg) && name.local == local_name!("svg") {
                position.open_elements.push(OpenElement::Svg);
            } else if name.ns == ns!(mathml) && name.local == local_name!("math") {
                position.open_elements.push(OpenElement::MathMl);
            } else if is_integration_point(name) {
                let lowered = LocalName::from(name.local.to_ascii_lowercase());
                position
                    .open_elements
                    .push(OpenElement::IntegrationPoint(lowered));
            }
        }
        position.open_elements.reverse();
        position
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#html-integration-point
// https://html.spec.whatwg.org/multipage/parsing.html#mathml-text-integration-point
fn is_integration_point(name: &html5ever::QualName) -> bool {
    match name.local.as_ref() {
        "foreignObject" | "desc" | "title" => name.ns == ns!(svg),
        "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml" => name.ns == ns!(mathml),
        _ => false,
    }
}

fn attribute(tag: &Tag, name: &str) -> Option<String> {
    tag.attrs
        .iter()
        .find(|attr| &*attr.name.local == name)
        .map(|attr| attr.value.to_string())
}

fn has_attribute(tag: &Tag, name: &str) -> bool {
    tag.attrs.iter().any(|attr| &*attr.name.local == name)
}

// https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-inforeign
fn leaves_foreign_content(tag: &Tag) -> bool {
    let name = tag.name.as_ref();
    if tag.kind == TagKind::EndTag {
        return matches!(name, "br" | "p");
    }
    if name == "font" {
        return ["color", "face", "size"]
            .iter()
            .any(|attr| has_attribute(tag, attr));
    }
    matches!(
        name,
        "b" | "big"
            | "blockquote"
            | "body"
            | "br"
            | "center"
            | "code"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "embed"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "hr"
            | "i"
            | "img"
            | "li"
            | "listing"
            | "menu"
            | "meta"
            | "nobr"
            | "ol"
            | "p"
            | "pre"
            | "ruby"
            | "s"
            | "small"
            | "span"
            | "strong"
            | "strike"
            | "sub"
            | "sup"
            | "table"
            | "tt"
            | "u"
            | "ul"
            | "var"
    )
}

// https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-inhead
fn stays_in_head(name: &str) -> bool {
    matches!(
        name,
        "html"
            | "head"
            | "base"
            | "basefont"
            | "bgsound"
            | "link"
            | "meta"
            | "noframes"
            | "noscript"
            | "script"
            | "style"
            | "template"
            | "title"
    )
}

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv
fn meta_token(tag: &Tag, in_head: bool) -> Option<SpeculativeToken> {
    if in_head
        && attribute(tag, "http-equiv")
            .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
    {
        return attribute(tag, "content").map(SpeculativeToken::ContentSecurityPolicy);
    }
    if attribute(tag, "name").is_some_and(|name| name.eq_ignore_ascii_case("referrer")) {
        return attribute(tag, "content").map(SpeculativeToken::ReferrerPolicy);
    }
    None
}

// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
fn stylesheet_token(tag: &Tag) -> Option<SpeculativeToken> {
    if has_attribute(tag, "disabled") {
        return None;
    }
    let rel = attribute(tag, "rel")?;
    let has_type = |keyword: &str| {
        rel.split_ascii_whitespace()
            .any(|token| token.eq_ignore_ascii_case(keyword))
    };
    if !has_type("stylesheet") || has_type("alternate") {
        return None;
    }
    // https://html.spec.whatwg.org/multipage/semantics.html#attr-link-type
    let supported = attribute(tag, "type").is_none_or(|value| {
        let essence = value.split(';').next().unwrap_or_default().trim_ascii();
        essence.is_empty() || essence.eq_ignore_ascii_case("text/css")
    });
    if !supported {
        return None;
    }
    Some(SpeculativeToken::Stylesheet(SpeculativeStylesheet {
        href: attribute(tag, "href").filter(|href| !href.is_empty())?,
        media: attribute(tag, "media"),
        crossorigin: attribute(tag, "crossorigin"),
        referrer_policy: attribute(tag, "referrerpolicy"),
        integrity: attribute(tag, "integrity"),
    }))
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
fn script_token(tag: &Tag) -> Option<SpeculativeToken> {
    Some(SpeculativeToken::Script(SpeculativeScript {
        src: attribute(tag, "src").filter(|src| !src.trim().is_empty())?,
        type_: attribute(tag, "type"),
        language: attribute(tag, "language"),
        nomodule: has_attribute(tag, "nomodule"),
        nonce: attribute(tag, "nonce").unwrap_or_default(),
        crossorigin: attribute(tag, "crossorigin"),
        referrer_policy: attribute(tag, "referrerpolicy"),
        integrity: attribute(tag, "integrity"),
    }))
}

// https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
fn image_token(tag: &Tag, in_picture: bool) -> Option<SpeculativeToken> {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-loading-attributes
    if attribute(tag, "loading").is_some_and(|value| value.eq_ignore_ascii_case("lazy")) {
        return None;
    }
    let src = attribute(tag, "src");
    let srcset = attribute(tag, "srcset");
    if src.is_none() && srcset.is_none() {
        return None;
    }
    Some(SpeculativeToken::Image(SpeculativeImage {
        src,
        srcset,
        in_picture,
        crossorigin: attribute(tag, "crossorigin"),
        referrer_policy: attribute(tag, "referrerpolicy"),
    }))
}

// https://svgwg.org/svg2-draft/linking.html#XLinkRefAttrs — "href" wins over "xlink:href"
fn svg_image_token(tag: &Tag) -> Option<SpeculativeToken> {
    let href = attribute(tag, "href").or_else(|| attribute(tag, "xlink:href"))?;
    if href.starts_with('#') {
        return None;
    }
    Some(SpeculativeToken::Image(SpeculativeImage {
        src: Some(href),
        srcset: None,
        in_picture: false,
        crossorigin: attribute(tag, "crossorigin"),
        referrer_policy: attribute(tag, "referrerpolicy"),
    }))
}

struct PreloadSink {
    scripting_enabled: bool,
    open_elements: RefCell<Vec<OpenElement>>,
    in_head: Cell<bool>,
    tokens: RefCell<Vec<SpeculativeToken>>,
}

impl PreloadSink {
    // https://html.spec.whatwg.org/multipage/parsing.html#adjusted-current-node
    fn namespace(&self) -> Namespace {
        for element in self.open_elements.borrow().iter().rev() {
            match element {
                OpenElement::Svg => return Namespace::Svg,
                OpenElement::MathMl => return Namespace::MathMl,
                OpenElement::IntegrationPoint(_)
                | OpenElement::Template
                | OpenElement::ShadowRootTemplate => return Namespace::Html,
                OpenElement::Picture => {}
            }
        }
        Namespace::Html
    }

    fn is_open(&self, element: &OpenElement) -> bool {
        self.open_elements.borrow().contains(element)
    }

    fn open(&self, element: OpenElement) {
        self.open_elements.borrow_mut().push(element);
    }

    fn emit(&self, token: Option<SpeculativeToken>) {
        // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing — "if the element is in a template contents, then return"
        if !self.is_open(&OpenElement::Template) {
            self.tokens.borrow_mut().extend(token);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-inforeign
    fn leave_foreign_content(&self) {
        let mut open = self.open_elements.borrow_mut();
        while matches!(open.last(), Some(OpenElement::Svg | OpenElement::MathMl)) {
            open.pop();
        }
    }

    fn close(&self, name: &LocalName) {
        let mut open = self.open_elements.borrow_mut();
        let closes_template = *name == local_name!("template");
        let found = open
            .iter()
            .rposition(|element| element.is_template() || element.local_name() == *name)
            .filter(|index| open[*index].is_template() == closes_template);
        if let Some(index) = found {
            open.truncate(index);
        }
    }

    fn foreign_start_tag(&self, tag: &Tag, namespace: Namespace) {
        let name = tag.name.as_ref();
        if namespace == Namespace::Svg && name == "image" {
            self.emit(svg_image_token(tag));
        }
        let integration_point = match namespace {
            Namespace::Svg => matches!(name, "foreignobject" | "desc" | "title"),
            Namespace::MathMl => {
                matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext")
                    || name == "annotation-xml"
                        && attribute(tag, "encoding").is_some_and(|encoding| {
                            encoding.eq_ignore_ascii_case("text/html")
                                || encoding.eq_ignore_ascii_case("application/xhtml+xml")
                        })
            }
            Namespace::Html => false,
        };
        if integration_point && !tag.self_closing {
            self.open(OpenElement::IntegrationPoint(tag.name.clone()));
        }
    }

    fn html_start_tag(&self, tag: &Tag) -> TokenSinkResult<()> {
        let name = tag.name.as_ref();
        if !stays_in_head(name) {
            self.in_head.set(false);
        }
        let in_shadow_root = self.is_open(&OpenElement::ShadowRootTemplate);
        match name {
            "svg" if !tag.self_closing => self.open(OpenElement::Svg),
            "math" if !tag.self_closing => self.open(OpenElement::MathMl),
            "picture" => self.open(OpenElement::Picture),
            "template" => {
                let shadow_root = attribute(tag, "shadowrootmode").is_some_and(|mode| {
                    mode.eq_ignore_ascii_case("open") || mode.eq_ignore_ascii_case("closed")
                });
                self.open(if shadow_root {
                    OpenElement::ShadowRootTemplate
                } else {
                    OpenElement::Template
                });
            }
            // https://html.spec.whatwg.org/multipage/semantics.html#frozen-base-url — a base element counts only in the document tree
            "base" if !in_shadow_root => {
                self.emit(attribute(tag, "href").map(SpeculativeToken::BaseHref));
            }
            "meta" if !in_shadow_root => self.emit(meta_token(tag, self.in_head.get())),
            "link" => self.emit(stylesheet_token(tag)),
            // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-inbody — "Change the token's tag name to "img" and reprocess it."
            "img" | "image" => self.emit(image_token(tag, self.is_open(&OpenElement::Picture))),
            "script" => {
                if self.scripting_enabled {
                    self.emit(script_token(tag));
                }
                return TokenSinkResult::RawData(RawKind::ScriptData);
            }
            "style" | "xmp" | "iframe" | "noembed" | "noframes" => {
                return TokenSinkResult::RawData(RawKind::Rawtext);
            }
            "noscript" if self.scripting_enabled => {
                return TokenSinkResult::RawData(RawKind::Rawtext);
            }
            "textarea" | "title" => return TokenSinkResult::RawData(RawKind::Rcdata),
            "plaintext" => return TokenSinkResult::Plaintext,
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

impl TokenSink for PreloadSink {
    type Handle = ();

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    fn process_token(&self, token: Token, _line_number: u64) -> TokenSinkResult<Self::Handle> {
        let Token::TagToken(tag) = token else {
            return TokenSinkResult::Continue;
        };
        let mut namespace = self.namespace();
        if namespace != Namespace::Html && leaves_foreign_content(&tag) {
            self.leave_foreign_content();
            namespace = Namespace::Html;
        }
        if tag.kind == TagKind::EndTag {
            self.close(&tag.name);
            return TokenSinkResult::Continue;
        }
        if namespace == Namespace::Html {
            return self.html_start_tag(&tag);
        }
        self.foreign_start_tag(&tag, namespace);
        TokenSinkResult::Continue
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#markup-declaration-open-state
    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.namespace() != Namespace::Html
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
pub(crate) struct PreloadScanner {
    tokenizer: Tokenizer<PreloadSink>,
    input: BufferQueue,
}

impl PreloadScanner {
    pub(crate) fn new(scripting_enabled: bool, position: ParserPosition) -> Self {
        Self {
            tokenizer: Tokenizer::new(
                PreloadSink {
                    scripting_enabled,
                    open_elements: RefCell::new(position.open_elements),
                    in_head: Cell::new(position.in_head),
                    tokens: RefCell::new(Vec::new()),
                },
                TokenizerOpts::default(),
            ),
            input: BufferQueue::default(),
        }
    }

    pub(crate) fn push(&self, chunk: StrTendril) {
        self.input.push_back(chunk);
    }

    pub(crate) fn drain(&self) -> Vec<SpeculativeToken> {
        while !self.input.is_empty() {
            let _ = self.tokenizer.feed(&self.input);
        }
        std::mem::take(&mut self.tokenizer.sink.tokens.borrow_mut())
    }
}
