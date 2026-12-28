use std::collections::HashMap;

use parley::fontique::{Collection, FontInfoOverride, UnicodeRangeSet};
use selectors::context::QuirksMode;
use servo_style::device::Device;
use servo_style::font_face::FontFaceRule;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::{Locked, SharedRwLockReadGuard};
use servo_style::stylesheets::{
    CssRule, CustomMediaMap, DocumentRule, ImportRule, MediaRule, NestedRuleIterationCondition,
    RulesIterator, SupportsRule,
};
pub use style::font_face_events::{
    FontFaceId, FontFaceLoadStatus, FontFaceRuleRecord, FontFaceRuleStatus, PendingFontFaceEvent,
};

// https://drafts.csswg.org/css-cascade-5/#at-import — an imported sheet registers its own rules, with its own base URL
struct OwnRules;

impl NestedRuleIterationCondition for OwnRules {
    fn process_import(
        _: &SharedRwLockReadGuard,
        _: &Device,
        _: QuirksMode,
        _: &CustomMediaMap,
        _: &ImportRule,
    ) -> bool {
        false
    }

    fn process_media(
        _: &SharedRwLockReadGuard,
        _: &Device,
        _: QuirksMode,
        _: &CustomMediaMap,
        _: &MediaRule,
    ) -> bool {
        true
    }

    fn process_document(
        _: &SharedRwLockReadGuard,
        _: &Device,
        _: QuirksMode,
        _: &DocumentRule,
    ) -> bool {
        true
    }

    fn process_supports(
        _: &SharedRwLockReadGuard,
        _: &Device,
        _: QuirksMode,
        _: &SupportsRule,
    ) -> bool {
        true
    }
}

// https://drafts.csswg.org/css-conditional-3/#contents-of — a conditional group or a layer can hold the rule
pub(crate) fn font_face_rules(
    rules: &[CssRule],
    device: &Device,
    guard: &SharedRwLockReadGuard,
) -> Vec<ServoArc<Locked<FontFaceRule>>> {
    RulesIterator::<OwnRules, _>::new(
        device,
        QuirksMode::NoQuirks,
        &CustomMediaMap::default(),
        guard,
        rules.iter(),
    )
    .filter_map(|rule| match rule {
        CssRule::FontFace(rule) => Some(rule.clone()),
        _ => None,
    })
    .collect()
}

// https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing — the collection prefers the face it registered last
pub(crate) fn register_font_face(
    collection: &mut Collection,
    face: &crate::net::LoadedFontFace,
) -> bool {
    let descriptors = &face.overrides.descriptors;
    let unicode_range = descriptors.unicode_range.clone().map(UnicodeRangeSet::new);
    !collection
        .register_fonts(
            face.blob.clone(),
            Some(FontInfoOverride {
                family_name: face.overrides.family_name.as_deref(),
                weight: descriptors.weight.map(|(min, _)| min),
                style: descriptors.style.map(|(min, _)| min),
                width: descriptors.width.map(|(min, _)| min),
                unicode_range: unicode_range.as_ref(),
                ..Default::default()
            }),
        )
        .is_empty()
}

impl crate::document::BaseDocument {
    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
    pub(crate) fn register_font_faces_after(&mut self, position: usize) {
        let family = self.font_faces[position].family.as_str();
        let mut font_ctx = self.font_ctx.lock().unwrap();
        for face in &self.font_faces[position + 1..] {
            if face.effective
                && face.family == family
                && let Some(loaded) = &face.loaded
            {
                register_font_face(&mut font_ctx.collection, loaded);
            }
        }
    }

    // https://drafts.csswg.org/css-cascade-5/#layer-ordering
    pub(crate) fn order_font_face_records(&mut self) -> bool {
        if self.font_faces.is_empty() {
            return false;
        }
        let cascade: HashMap<*const Locked<FontFaceRule>, usize> = self
            .stylist
            .iter_extra_data_origins_rev()
            .flat_map(|(data, _)| data.font_faces.iter())
            .enumerate()
            .map(|(position, (rule, _))| (std::ptr::from_ref(&**rule), position))
            .collect();
        let before = self.registered_font_faces();
        let mut faces = std::mem::take(&mut self.font_faces);
        for face in &mut faces {
            // https://drafts.csswg.org/css-scoping-1/#shadow-names — the document's cascade does not hold the rules of a shadow tree
            face.effective = cascade.contains_key(&std::ptr::from_ref(&*face.key.rule))
                || self
                    .cssom_sheets
                    .get(&face.key.cssom_sheet)
                    .is_some_and(|sheet| !sheet.shadow_roots.is_empty());
        }
        faces.sort_by_key(|face| {
            cascade
                .get(&std::ptr::from_ref(&*face.key.rule))
                .map(|position| position + 1)
        });
        self.font_faces = faces;
        let after = self.registered_font_faces();
        if before == after {
            return false;
        }
        let mut font_ctx = self.font_ctx.lock().unwrap();
        for face in &self.font_faces {
            if face.effective
                && let Some(loaded) = &face.loaded
            {
                register_font_face(&mut font_ctx.collection, loaded);
            }
        }
        true
    }

    fn registered_font_faces(&self) -> Vec<FontFaceId> {
        self.font_faces
            .iter()
            .filter(|face| face.effective && face.loaded.is_some())
            .map(|face| face.key.id)
            .collect()
    }

    // https://drafts.csswg.org/css-font-loading/#dom-fontface-status
    pub fn take_pending_font_face_events(&mut self) -> Vec<PendingFontFaceEvent> {
        std::mem::take(&mut self.pending_font_face_events)
    }

    // https://drafts.csswg.org/css-font-loading/#dom-fontface-status
    pub fn font_face_status(&self, id: FontFaceId) -> FontFaceRuleStatus {
        self.font_face_states
            .get(&id)
            .copied()
            .unwrap_or(FontFaceRuleStatus::Unloaded)
    }

    pub(crate) fn font_face_id(
        &mut self,
        rule: &ServoArc<Locked<FontFaceRule>>,
        sheet: u64,
    ) -> FontFaceId {
        if let Some((id, _)) = self
            .font_face_rules
            .iter()
            .find(|(_, existing)| ServoArc::ptr_eq(&existing.rule, rule))
        {
            return *id;
        }
        let id = FontFaceId(self.next_font_face_id);
        self.next_font_face_id = self.next_font_face_id.saturating_add(1);
        self.font_face_rules.insert(
            id,
            FontFaceRuleRecord {
                rule: rule.clone(),
                sheet,
            },
        );
        id
    }

    pub(crate) fn forget_sheet_font_faces(&mut self, sheet: u64) {
        let ids: Vec<FontFaceId> = self
            .font_face_rules
            .iter()
            .filter(|(_, record)| record.sheet == sheet)
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            self.font_face_rules.remove(id);
            self.font_face_states.remove(id);
        }
        self.font_faces.retain(|face| !ids.contains(&face.key.id));
        self.pending_font_face_events
            .retain(|event| !ids.contains(&event.id));
    }

    pub(crate) fn set_font_face_loading(&mut self, id: FontFaceId) {
        self.font_face_states
            .insert(id, FontFaceRuleStatus::Loading);
    }

    pub(crate) fn record_font_face_settled(
        &mut self,
        id: FontFaceId,
        status: FontFaceLoadStatus,
        url: Option<String>,
    ) {
        let rule_status = match status {
            FontFaceLoadStatus::Loaded => FontFaceRuleStatus::Loaded,
            FontFaceLoadStatus::Error => FontFaceRuleStatus::Error,
        };
        // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
        if status == FontFaceLoadStatus::Error
            && let Some(face) = self.font_faces.iter_mut().find(|face| face.key.id == id)
        {
            face.failed = true;
        }
        self.font_face_states.insert(id, rule_status);
        self.pending_font_face_events
            .push(PendingFontFaceEvent { id, status, url });
    }
}
