use blitz_dom::CustomElementRegistry;

use crate::documents::BlitzDocument;

// https://dom.spec.whatwg.org/#is-a-global-custom-element-registry
#[must_use]
pub fn is_global(doc: &BlitzDocument, registry: CustomElementRegistry) -> bool {
    registry == CustomElementRegistry::Global && !doc.is_without_browsing_context()
}

// https://dom.spec.whatwg.org/#element-custom-element-registry
#[must_use]
pub fn is_null(doc: &BlitzDocument, registry: CustomElementRegistry) -> bool {
    match registry {
        CustomElementRegistry::Global => doc.is_without_browsing_context(),
        CustomElementRegistry::Null | CustomElementRegistry::KeptNull => true,
        CustomElementRegistry::Scoped(_) => false,
    }
}

// https://dom.spec.whatwg.org/#element-custom-element-registry — which registry a node takes when it is copied into a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registries {
    // https://dom.spec.whatwg.org/#clone-a-single-node — the nodes stay in their document, or a parser made them for it.
    Copy,
    // https://dom.spec.whatwg.org/#concept-node-adopt
    Adopt {
        source_is_global: bool,
        parent: Option<CustomElementRegistry>,
    },
    // https://dom.spec.whatwg.org/#dom-document-importnode
    Clone {
        source_is_global: bool,
        fallback: CustomElementRegistry,
    },
}

impl Registries {
    // https://dom.spec.whatwg.org/#concept-node-adopt
    #[must_use]
    pub fn adopt_from(source: &BlitzDocument) -> Self {
        Self::Adopt {
            source_is_global: is_global(source, CustomElementRegistry::Global),
            parent: None,
        }
    }

    // https://dom.spec.whatwg.org/#dom-document-importnode
    #[must_use]
    pub fn clone_from(source: &BlitzDocument, fallback: CustomElementRegistry) -> Self {
        Self::Clone {
            source_is_global: is_global(source, CustomElementRegistry::Global),
            fallback,
        }
    }

    pub(crate) fn of_element(self, original: CustomElementRegistry) -> CustomElementRegistry {
        use CustomElementRegistry::{Global, KeptNull, Null, Scoped};
        match (self, original) {
            (Self::Copy, _) | (_, KeptNull | Scoped(_)) => original,
            (
                Self::Adopt {
                    source_is_global: true,
                    ..
                }
                | Self::Clone {
                    source_is_global: true,
                    ..
                },
                Global,
            ) => Global,
            (Self::Adopt { parent, .. }, Null | Global) => match parent {
                None | Some(Global) => Global,
                Some(Null | KeptNull | Scoped(_)) => Null,
            },
            (Self::Clone { fallback, .. }, Null | Global) => fallback,
        }
    }

    pub(crate) fn of_shadow_root(self, original: CustomElementRegistry) -> CustomElementRegistry {
        use CustomElementRegistry::{Global, KeptNull, Null, Scoped};
        match (self, original) {
            (Self::Copy, _) | (_, KeptNull | Scoped(_)) => original,
            (Self::Adopt { .. }, Null | Global) => Global,
            (
                Self::Clone {
                    source_is_global, ..
                },
                Null | Global,
            ) => {
                if source_is_global && original == Global {
                    Global
                } else {
                    Null
                }
            }
        }
    }

    pub(crate) fn of_children(self, parent: CustomElementRegistry) -> Self {
        match self {
            Self::Copy => Self::Copy,
            Self::Adopt {
                source_is_global, ..
            } => Self::Adopt {
                source_is_global,
                parent: Some(parent),
            },
            Self::Clone {
                source_is_global,
                fallback,
            } => Self::Clone {
                source_is_global,
                fallback: if parent == CustomElementRegistry::KeptNull {
                    CustomElementRegistry::Null
                } else {
                    fallback
                },
            },
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-clone — the children of a shadow root get no fallback registry.
    pub(crate) fn of_shadow_children(self, shadow_root: CustomElementRegistry) -> Self {
        match self.of_children(shadow_root) {
            Self::Clone {
                source_is_global, ..
            } => Self::Clone {
                source_is_global,
                fallback: CustomElementRegistry::Null,
            },
            other => other,
        }
    }
}
