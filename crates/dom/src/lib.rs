pub mod dom_string;
pub mod grapheme;
pub mod microsyntaxes;
pub mod names;
pub mod node;
pub mod node_id;
pub mod node_map;
pub mod number;
pub mod parse;
pub mod point;
pub mod prescan;
pub mod pseudo_attributes;
pub mod request;
pub mod shadow_host;
pub mod shell;
pub mod srcset;
pub mod time;
pub mod tree;
pub mod url;
pub mod xpath;

pub use dom_string::DomString;
pub use markup5ever::interface::QuirksMode;
pub use markup5ever::{
    ExpandedName, LocalName, Namespace, NamespaceStaticSet, Prefix, PrefixStaticSet, QualName,
    local_name, namespace_prefix, namespace_url, ns,
};
pub use node::{
    AnonymousBlockData, Attribute, Attributes, CanvasData, CustomElementRegistry,
    CustomElementState, Dirtiness, DisplayOuter, DocumentData, ElementData, ElementRareData,
    FormControlState, Node, NodeData, NodeFlags, NodeKind, ShadowRootInit, SpecialElementData,
    SpecialElementType, TextNodeData, UserAgentPart, VerticalLines,
};
pub use node_id::NodeId;
pub use node_map::NodeMap;
pub use point::{HitCollector, HitResult, Point};
pub use shadow_host::{is_valid_custom_element_name, is_valid_shadow_host};
pub use stylo_atoms::Atom;
pub use stylo_dom::ElementState;
pub use tree::{ChildIter, FlatChildren, NodeStore, NodeTree, OpaqueNodeId};
pub use url::{DocumentUrl, encoding_parse_url};

pub const INVALID_BASE_URL: &str = "http://invalid/";

// https://html.spec.whatwg.org/multipage/dom.html#current-document-readiness
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ReadyState {
    Loading,
    Interactive,
    Complete,
}

// https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
// https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleState {
    Open,
    Closed,
}

impl ToggleState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }

    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Open)
    }
}

// https://dom.spec.whatwg.org/#dom-domerror
#[derive(Clone, Copy, Debug)]
pub enum TreeError {
    Stale,
    Hierarchy,
    TooDeep,
    NotFound,
}

impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str("stale node handle"),
            Self::Hierarchy => f.write_str("hierarchy or content model forbids this operation"),
            Self::TooDeep => f.write_str("the tree would be nested too deeply"),
            Self::NotFound => f.write_str("target has no parent to insert beside"),
        }
    }
}

#[macro_export]
macro_rules! qual_name {
    ($local:tt $(, $ns:ident)?) => {
        $crate::QualName {
            prefix: None,
            ns: $crate::ns!($($ns)?),
            local: $crate::local_name!($local),
        }
    };
}

#[macro_export]
macro_rules! nsname {
    ($ns:ident : $local:tt) => {
        $crate::ExpandedName {
            ns: &$crate::ns!($ns),
            local: &$crate::local_name!($local),
        }
    };
    ($local:tt) => {
        $crate::ExpandedName {
            ns: &$crate::ns!(),
            local: &$crate::local_name!($local),
        }
    };
}

#[macro_export]
macro_rules! matches_tag {
    ($tag:expr, $($name:tt)|+) => {
        ::core::matches!(*$tag, $($crate::local_name!($name))|+)
    };
}
