use servo_style::data::{ElementData, ElementDataMut, ElementDataRef, ElementDataWrapper};
use servo_style::servo_arc::Arc;
use std::fmt;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::damage::ALL_DAMAGE;

pub struct StyloData {
    initialized: AtomicBool,
    data: ElementDataWrapper,
}

#[expect(
    unsafe_code,
    reason = "Stylo guarantees exclusive per-element ElementDataWrapper access during parallel traversal"
)]
// SAFETY: ElementDataWrapper guards its UnsafeCell<ElementData> and Stylo guarantees exclusive per-element access during traversal.
unsafe impl Sync for StyloData {}

impl Default for StyloData {
    fn default() -> Self {
        Self {
            initialized: AtomicBool::new(false),
            data: ElementDataWrapper::default(),
        }
    }
}

impl fmt::Debug for StyloData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StyloData").finish_non_exhaustive()
    }
}

impl StyloData {
    pub fn has_data(&self) -> bool {
        self.initialized.load(Ordering::Acquire)
    }

    pub fn get(&self) -> Option<ElementDataRef<'_>> {
        self.has_data().then(|| self.data.borrow())
    }

    pub fn get_mut(&mut self) -> Option<ElementDataMut<'_>> {
        self.has_data().then(|| self.data.borrow_mut())
    }

    pub fn borrow_mut(&self) -> Option<ElementDataMut<'_>> {
        self.has_data().then(|| self.data.borrow_mut())
    }

    pub fn ensure_init(&self) -> ElementDataMut<'_> {
        let mut data = self.data.borrow_mut();
        if !self.initialized.swap(true, Ordering::AcqRel) {
            *data = ElementData::default();
            data.damage = ALL_DAMAGE;
        }
        data
    }

    pub fn ensure_init_mut(&mut self) -> ElementDataMut<'_> {
        self.ensure_init()
    }

    pub fn clear(&self) {
        if self.initialized.swap(false, Ordering::AcqRel) {
            *self.data.borrow_mut() = ElementData::default();
        }
    }

    pub fn primary_styles(&self) -> Option<StyleDataRef<'_>> {
        let stylo_element_data = self.get();
        if stylo_element_data
            .as_ref()
            .and_then(|d| d.styles.get_primary())
            .is_some()
        {
            Some(StyleDataRef(self.get().unwrap()))
        } else {
            None
        }
    }

    pub fn computed_styles(&self) -> Option<ComputedStyleRef<'_>> {
        self.primary_styles().map(ComputedStyleRef)
    }
}

pub struct StyleDataRef<'a>(ElementDataRef<'a>);

impl Deref for StyleDataRef<'_> {
    type Target = Arc<servo_style::properties::ComputedValues>;

    fn deref(&self) -> &Self::Target {
        self.0.styles.get_primary().unwrap()
    }
}

pub struct ComputedStyleRef<'a>(StyleDataRef<'a>);

impl Deref for ComputedStyleRef<'_> {
    type Target = servo_style::properties::ComputedValues;

    fn deref(&self) -> &Self::Target {
        self.0.0.styles.get_primary().unwrap()
    }
}
