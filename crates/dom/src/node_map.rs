use std::ops::{Index, IndexMut};

use crate::NodeId;

const PAGE_SIZE: usize = 32;

struct Entry<V> {
    id: NodeId,
    value: V,
}

struct Page<V> {
    entries: [Option<Entry<V>>; PAGE_SIZE],
    occupied: usize,
}

impl<V> Page<V> {
    fn new() -> Self {
        Self {
            entries: std::array::from_fn(|_| None),
            occupied: 0,
        }
    }
}

pub struct NodeMap<V> {
    first_page: usize,
    pages: Vec<Option<Box<Page<V>>>>,
    len: usize,
}

impl<V> Default for NodeMap<V> {
    fn default() -> Self {
        Self::new()
    }
}

fn position(id: NodeId) -> (usize, usize) {
    let index = id.index() as usize;
    (index / PAGE_SIZE, index % PAGE_SIZE)
}

impl<V> NodeMap<V> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            first_page: 0,
            pages: Vec::new(),
            len: 0,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    #[must_use]
    pub fn contains_key(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    #[inline]
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&V> {
        let (page, slot) = position(id);
        let page = self.pages.get(page.checked_sub(self.first_page)?)?;
        let entry = page.as_ref()?.entries[slot].as_ref()?;
        (entry.id == id).then_some(&entry.value)
    }

    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut V> {
        let (page, slot) = position(id);
        let page = self.pages.get_mut(page.checked_sub(self.first_page)?)?;
        let entry = page.as_mut()?.entries[slot].as_mut()?;
        (entry.id == id).then_some(&mut entry.value)
    }

    fn page_mut(&mut self, page: usize) -> &mut Page<V> {
        if self.pages.is_empty() {
            self.first_page = page;
        }
        if page < self.first_page {
            let missing = self.first_page - page;
            self.pages
                .splice(0..0, std::iter::repeat_with(|| None).take(missing));
            self.first_page = page;
        }
        let index = page - self.first_page;
        if index >= self.pages.len() {
            self.pages.resize_with(index + 1, || None);
        }
        self.pages[index].get_or_insert_with(|| Box::new(Page::new()))
    }

    pub fn insert(&mut self, id: NodeId, value: V) -> Option<V> {
        let (page, slot) = position(id);
        let page = self.page_mut(page);
        let previous = page.entries[slot].replace(Entry { id, value });
        if previous.is_none() {
            page.occupied += 1;
            self.len += 1;
        }
        previous
            .filter(|previous| previous.id == id)
            .map(|previous| previous.value)
    }

    pub fn get_or_insert_with(&mut self, id: NodeId, value: impl FnOnce() -> V) -> &mut V {
        if !self.contains_key(id) {
            self.insert(id, value());
        }
        &mut self[id]
    }

    pub fn remove(&mut self, id: NodeId) -> Option<V> {
        let (page, slot) = position(id);
        let place = self.pages.get_mut(page.checked_sub(self.first_page)?)?;
        let page = place.as_mut()?;
        let removed = page.entries[slot].take_if(|entry| entry.id == id)?;
        page.occupied -= 1;
        self.len -= 1;
        if page.occupied == 0 {
            *place = None;
        }
        Some(removed.value)
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &V)> {
        self.pages
            .iter()
            .flatten()
            .flat_map(|page| page.entries.iter().flatten())
            .map(|entry| (entry.id, &entry.value))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut V)> {
        self.pages
            .iter_mut()
            .flatten()
            .flat_map(|page| page.entries.iter_mut().flatten())
            .map(|entry| (entry.id, &mut entry.value))
    }
}

impl<V> Index<NodeId> for NodeMap<V> {
    type Output = V;

    #[inline]
    fn index(&self, id: NodeId) -> &V {
        self.get(id).expect("the node has an entry")
    }
}

impl<V> IndexMut<NodeId> for NodeMap<V> {
    #[inline]
    fn index_mut(&mut self, id: NodeId) -> &mut V {
        self.get_mut(id).expect("the node has an entry")
    }
}
