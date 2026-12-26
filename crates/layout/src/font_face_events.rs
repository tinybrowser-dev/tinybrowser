use servo_style::font_face::FontFaceRule;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::Locked;
pub use style::font_face_events::{
    FontFaceId, FontFaceLoadStatus, FontFaceRuleRecord, FontFaceRuleStatus, PendingFontFaceEvent,
};

impl crate::document::BaseDocument {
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
