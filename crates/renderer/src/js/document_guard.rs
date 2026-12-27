use std::cell::{Ref, RefCell, RefMut};
use std::ops::{Deref, DerefMut};

use dom::{NodeId, NodeStore};
use layout::documents::{
    BlitzDocMut, BlitzDocRef, DocumentStore, DocumentTable, ParsedMut, ParsedRef,
};
use layout::{DocMut, DocRef, DocumentMutator};

use crate::Parsed;

pub(crate) struct DocumentRef<'a> {
    nodes: Ref<'a, NodeStore>,
    parsed: Ref<'a, Parsed>,
}

pub(crate) struct DocumentRefMut<'a> {
    nodes: RefMut<'a, NodeStore>,
    parsed: RefMut<'a, Parsed>,
}

impl<'a> DocumentRef<'a> {
    pub(crate) fn borrow(store: &'a RefCell<DocumentStore>, document: u32) -> Option<Self> {
        let (nodes, documents) = Ref::map_split(store.borrow(), DocumentStore::split);
        let parsed = Ref::filter_map(documents, |documents: &DocumentTable| {
            documents.get(document)
        })
        .ok()?;
        Some(Self { nodes, parsed })
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub(crate) fn borrow_owner(store: &'a RefCell<DocumentStore>, node: NodeId) -> Option<Self> {
        let document = store.borrow().owner_document(node)?;
        Self::borrow(store, document)
    }

    pub(crate) fn view(&self) -> ParsedRef<'_> {
        ParsedRef {
            nodes: &self.nodes,
            parsed: &self.parsed,
        }
    }

    pub(crate) fn base(&self) -> DocRef<'_> {
        self.view().base()
    }

    pub(crate) fn doc(&self) -> BlitzDocRef<'_> {
        self.view().doc()
    }
}

impl<'a> DocumentRefMut<'a> {
    pub(crate) fn borrow_mut(store: &'a RefCell<DocumentStore>, document: u32) -> Option<Self> {
        let (nodes, documents) = RefMut::map_split(store.borrow_mut(), DocumentStore::split_mut);
        let parsed = RefMut::filter_map(documents, |documents: &mut DocumentTable| {
            documents.get_mut(document)
        })
        .ok()?;
        Some(Self { nodes, parsed })
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub(crate) fn borrow_owner_mut(
        store: &'a RefCell<DocumentStore>,
        node: NodeId,
    ) -> Option<Self> {
        let document = store.borrow().owner_document(node)?;
        Self::borrow_mut(store, document)
    }

    pub(crate) fn view(&self) -> ParsedRef<'_> {
        ParsedRef {
            nodes: &self.nodes,
            parsed: &self.parsed,
        }
    }

    pub(crate) fn view_mut(&mut self) -> ParsedMut<'_> {
        ParsedMut {
            nodes: &mut self.nodes,
            parsed: &mut self.parsed,
        }
    }

    pub(crate) fn base(&self) -> DocRef<'_> {
        self.view().base()
    }

    pub(crate) fn base_mut(&mut self) -> DocMut<'_> {
        DocMut::new(&mut self.nodes, &mut self.parsed.document.base)
    }

    pub(crate) fn mutate(&mut self) -> DocumentMutator<'_> {
        DocumentMutator::new(self.base_mut())
    }

    pub(crate) fn doc(&self) -> BlitzDocRef<'_> {
        self.view().doc()
    }

    pub(crate) fn doc_mut(&mut self) -> BlitzDocMut<'_> {
        BlitzDocMut {
            nodes: &mut self.nodes,
            doc: &mut self.parsed.document,
        }
    }
}

impl Deref for DocumentRef<'_> {
    type Target = Parsed;

    fn deref(&self) -> &Parsed {
        &self.parsed
    }
}

impl Deref for DocumentRefMut<'_> {
    type Target = Parsed;

    fn deref(&self) -> &Parsed {
        &self.parsed
    }
}

impl DerefMut for DocumentRefMut<'_> {
    fn deref_mut(&mut self) -> &mut Parsed {
        &mut self.parsed
    }
}
