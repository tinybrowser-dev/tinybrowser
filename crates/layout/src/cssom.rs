use crate::stylo_driver::author_parser_context;
use cssparser::Parser;
use cssparser::ToCss as _;
use selectors::matching::QuirksMode;
use selectors::parser::{ParseRelative, SelectorList};
use servo_style::font_face::FontFaceRule;
use servo_style::invalidation::stylesheets::RuleChangeKind;
use servo_style::parser::ParserContext;
use servo_style::properties::font_face::DescriptorId as FontFaceDescriptorId;
use servo_style::properties::{
    Importance, PropertyDeclarationBlock, PropertyId, SourcePropertyDeclaration,
    parse_one_declaration_into,
};
use servo_style::selector_parser::SelectorParser;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::{Locked, SharedRwLockReadGuard, ToCssWithGuard};
use servo_style::stylesheets::import_rule::ImportSheet;
use servo_style::stylesheets::keyframes_rule::{Keyframe, KeyframeSelectors, KeyframesRule};
use servo_style::stylesheets::{
    AllowImportRules, CssRule, CssRuleRef, CssRuleType, CssRuleTypes, CssRules, DocumentStyleSheet,
    Origin, OriginSet, RulesMutateError, Stylesheet, StylesheetContents, StylesheetInDocument,
    UrlExtraData,
};
use servo_style::values::KeyframesName;
use style_traits::{CssStringWriter, ParsingMode, ToCss};

use dom::NodeId;

use crate::net::StylesheetLoader;
use crate::{BaseDocument, DocMut, DocRef};

// https://drafts.csswg.org/cssom/#remove-a-css-style-sheet
#[expect(
    clippy::struct_excessive_bools,
    reason = "CSS layout/paint state flags"
)]
pub(crate) struct CssomSheetRecord {
    pub sheet: DocumentStyleSheet,
    pub origin_clean: bool,
    pub live: bool,
    pub shadow_roots: Vec<NodeId>,
    // https://drafts.csswg.org/cssom/#dom-stylesheet-ownernode
    pub owner: Option<NodeId>,
    // https://drafts.csswg.org/cssom/#dom-cssstylesheet-cssstylesheet
    pub constructable: bool,
    // https://drafts.csswg.org/cssom/#remove-a-css-style-sheet
    pub held_by_script: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CssomError {
    NotFound,
    Syntax,
    IndexSize,
    HierarchyRequest,
    InvalidState,
    NotSupported,
}

impl CssomError {
    #[must_use]
    pub fn dom_exception_name(self) -> &'static str {
        match self {
            Self::NotFound => "NotFoundError",
            Self::Syntax => "SyntaxError",
            Self::IndexSize => "IndexSizeError",
            Self::HierarchyRequest => "HierarchyRequestError",
            Self::InvalidState => "InvalidStateError",
            Self::NotSupported => "NotSupportedError",
        }
    }
}

impl From<RulesMutateError> for CssomError {
    fn from(err: RulesMutateError) -> Self {
        match err {
            RulesMutateError::Syntax => Self::Syntax,
            RulesMutateError::IndexSize => Self::IndexSize,
            RulesMutateError::HierarchyRequest => Self::HierarchyRequest,
            RulesMutateError::InvalidState => Self::InvalidState,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CssRuleInfo {
    pub interface: &'static str,
    pub rule_type: u16,
    pub css_text: String,
    pub has_child_rules: bool,
    pub has_style: bool,
    pub attributes: Vec<(&'static str, String)>,
}

#[derive(Clone)]
enum RuleList {
    Css(ServoArc<Locked<CssRules>>),
    Keyframes(ServoArc<Locked<KeyframesRule>>),
}

#[derive(Clone)]
enum RuleHandle {
    Rule(CssRule),
    Keyframe(ServoArc<Locked<Keyframe>>),
}

enum DeclarationTarget {
    Block {
        block: ServoArc<Locked<PropertyDeclarationBlock>>,
        rule_type: CssRuleType,
    },
    FontFace(ServoArc<Locked<FontFaceRule>>),
}

fn child_rule_list(rule: &CssRule, guard: &SharedRwLockReadGuard) -> Option<RuleList> {
    let rules = match rule {
        CssRule::Style(r) => r.read_with(guard).rules.clone()?,
        CssRule::Media(r) => r.rules.clone(),
        CssRule::Supports(r) => r.rules.clone(),
        CssRule::Container(r) => r.rules.clone(),
        CssRule::Page(r) => r.read_with(guard).rules.clone(),
        CssRule::Document(r) => r.rules.clone(),
        CssRule::LayerBlock(r) => r.rules.clone(),
        CssRule::Scope(r) => r.rules.clone(),
        CssRule::StartingStyle(r) => r.rules.clone(),
        CssRule::Keyframes(r) => return Some(RuleList::Keyframes(r.clone())),
        _ => return None,
    };
    Some(RuleList::Css(rules))
}

fn declaration_target(
    handle: &RuleHandle,
    guard: &SharedRwLockReadGuard,
) -> Option<DeclarationTarget> {
    let (block, rule_type) = match handle {
        RuleHandle::Keyframe(k) => (k.read_with(guard).block.clone(), CssRuleType::Keyframe),
        RuleHandle::Rule(rule) => match rule {
            CssRule::Style(r) => (r.read_with(guard).block.clone(), CssRuleType::Style),
            CssRule::Page(r) => (r.read_with(guard).block.clone(), CssRuleType::Page),
            CssRule::Margin(r) => (r.block.clone(), CssRuleType::Margin),
            CssRule::NestedDeclarations(r) => (
                r.read_with(guard).block.clone(),
                CssRuleType::NestedDeclarations,
            ),
            CssRule::PositionTry(r) => (r.read_with(guard).block.clone(), CssRuleType::PositionTry),
            CssRule::FontFace(r) => return Some(DeclarationTarget::FontFace(r.clone())),
            _ => return None,
        },
    };
    Some(DeclarationTarget::Block { block, rule_type })
}

fn css_rule_interface(rule: &CssRule) -> &'static str {
    match rule {
        CssRule::Style(_) => "CSSStyleRule",
        CssRule::Namespace(_) => "CSSNamespaceRule",
        CssRule::Import(_) => "CSSImportRule",
        CssRule::Media(_) => "CSSMediaRule",
        CssRule::CustomMedia(_) => "CSSCustomMediaRule",
        CssRule::Container(_) => "CSSContainerRule",
        CssRule::FontFace(_) => "CSSFontFaceRule",
        CssRule::FontFeatureValues(_) => "CSSFontFeatureValuesRule",
        CssRule::FontPaletteValues(_) => "CSSFontPaletteValuesRule",
        CssRule::CounterStyle(_) => "CSSCounterStyleRule",
        CssRule::Keyframes(_) => "CSSKeyframesRule",
        CssRule::Margin(_) => "CSSMarginRule",
        CssRule::Supports(_) => "CSSSupportsRule",
        CssRule::Page(_) => "CSSPageRule",
        CssRule::Property(_) => "CSSPropertyRule",
        CssRule::Document(_) => "CSSMozDocumentRule",
        CssRule::LayerBlock(_) => "CSSLayerBlockRule",
        CssRule::LayerStatement(_) => "CSSLayerStatementRule",
        CssRule::Scope(_) => "CSSScopeRule",
        CssRule::StartingStyle(_) => "CSSStartingStyleRule",
        CssRule::AppearanceBase(_) => "CSSAppearanceBaseRule",
        CssRule::PositionTry(_) => "CSSPositionTryRule",
        CssRule::NestedDeclarations(_) => "CSSNestedDeclarations",
        CssRule::ViewTransition(_) => "CSSViewTransitionRule",
    }
}

fn comma_separated<'a, T: ToCss + 'a>(items: impl IntoIterator<Item = &'a T>) -> String {
    let mut css = CssStringWriter::new();
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            css.push_str(", ");
        }
        let _ = item.to_css(&mut style_traits::CssWriter::new(&mut css));
    }
    css
}

fn rule_attributes(rule: &CssRule, guard: &SharedRwLockReadGuard) -> Vec<(&'static str, String)> {
    match rule {
        CssRule::Style(r) => {
            vec![("selectorText", r.read_with(guard).selectors.to_css_string())]
        }
        CssRule::Namespace(r) => vec![
            ("namespaceURI", r.url.to_string()),
            (
                "prefix",
                r.prefix.as_ref().map_or_default(|p| p.to_string()),
            ),
        ],
        CssRule::Import(r) => {
            let r = r.read_with(guard);
            vec![
                ("href", r.url.as_str().to_string()),
                (
                    "media",
                    r.stylesheet
                        .media(guard)
                        .map_or_default(style_traits::ToCss::to_css_string),
                ),
                (
                    "supportsText",
                    r.supports
                        .as_ref()
                        .map_or_default(|supports| supports.condition.to_css_string()),
                ),
            ]
        }
        CssRule::Media(r) => {
            let media = r.media_queries.read_with(guard).to_css_string();
            vec![("conditionText", media.clone()), ("media", media)]
        }
        CssRule::Supports(r) => vec![("conditionText", r.condition.to_css_string())],
        CssRule::Container(r) => vec![("conditionText", r.conditions.to_css_string())],
        CssRule::Page(r) => vec![("selectorText", r.read_with(guard).selectors.to_css_string())],
        CssRule::Keyframes(r) => vec![
            // https://drafts.csswg.org/css-animations-1/#dom-csskeyframesrule-name
            ("name", r.read_with(guard).name.as_atom().to_string()),
        ],
        CssRule::LayerBlock(r) => vec![(
            "name",
            r.name
                .as_ref()
                .map_or_default(style_traits::ToCss::to_css_string),
        )],
        CssRule::LayerStatement(r) => vec![("nameList", comma_separated(r.names.iter()))],
        CssRule::Property(r) => {
            let mut attrs = vec![("name", r.name.to_css_string())];
            for (attr, id) in [
                (
                    "syntax",
                    servo_style::properties::property::DescriptorId::Syntax,
                ),
                (
                    "inherits",
                    servo_style::properties::property::DescriptorId::Inherits,
                ),
                (
                    "initialValue",
                    servo_style::properties::property::DescriptorId::InitialValue,
                ),
            ] {
                let mut css = CssStringWriter::new();
                let _ = r.descriptors.get(id, &mut css);
                attrs.push((attr, css));
            }
            attrs
        }
        CssRule::CounterStyle(r) => vec![("name", r.read_with(guard).name().to_css_string())],
        CssRule::FontFeatureValues(r) => {
            vec![("fontFamily", comma_separated(r.family_names.iter()))]
        }
        CssRule::FontPaletteValues(r) => vec![
            ("name", r.name.to_css_string()),
            ("fontFamily", comma_separated(r.family_names.iter())),
            (
                "basePalette",
                r.base_palette
                    .as_ref()
                    .map_or_default(style_traits::ToCss::to_css_string),
            ),
            ("overrideColors", comma_separated(r.override_colors.iter())),
        ],
        CssRule::Margin(r) => vec![("name", format!("{:?}", r.rule_type))],
        CssRule::PositionTry(r) => vec![("name", r.read_with(guard).name.to_css_string())],
        _ => Vec::new(),
    }
}

impl DocRef<'_> {
    // https://drafts.csswg.org/cssom/#concept-document-or-shadow-root-css-style-sheets
    pub fn stylesheet_owner_nodes(self) -> impl Iterator<Item = NodeId> {
        self.stylesheet_owners_in_tree_order().into_iter()
    }

    pub(crate) fn stylesheet_owners_in_tree_order(self) -> Vec<NodeId> {
        let mut owners: Vec<NodeId> = self.doc.nodes_to_stylesheet.keys().copied().collect();
        owners.sort_by(|left, right| {
            if self.precedes_in_tree_order(*left, *right) {
                std::cmp::Ordering::Less
            } else if self.precedes_in_tree_order(*right, *left) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        owners
    }

    #[must_use]
    pub fn shadow_stylesheet_owner_nodes(self, shadow_root: NodeId) -> Vec<NodeId> {
        let mut owners: Vec<NodeId> = self
            .doc
            .shadow_nodes_to_stylesheet
            .iter()
            .filter_map(|(owner, (sr, _))| (*sr == shadow_root).then_some(*owner))
            .collect();
        owners.sort_by(|left, right| {
            if self.precedes_in_tree_order(*left, *right) {
                std::cmp::Ordering::Less
            } else if self.precedes_in_tree_order(*right, *left) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        owners
    }
}

impl BaseDocument {
    pub fn node_has_stylesheet(&self, node_id: NodeId) -> bool {
        self.nodes_to_stylesheet.contains_key(&node_id)
            || self.shadow_nodes_to_stylesheet.contains_key(&node_id)
    }

    pub fn stylesheet_generation(&self) -> u64 {
        self.stylesheet_generation
    }

    pub fn node_cssom_sheet_id(&self, node_id: NodeId) -> Option<u64> {
        self.node_cssom_sheet.get(&node_id).copied()
    }

    // https://drafts.csswg.org/cssom/#associated-css-style-sheet
    pub fn hold_node_cssom_sheet_for_script(&mut self, node_id: NodeId) -> Option<u64> {
        let id = self.node_cssom_sheet.get(&node_id).copied()?;
        if let Some(record) = self.cssom_sheets.get_mut(&id) {
            record.held_by_script = true;
        }
        Some(id)
    }

    pub fn cssom_sheet_origin_clean(&self, sheet_id: u64) -> Option<bool> {
        self.cssom_sheets
            .get(&sheet_id)
            .map(|record| record.origin_clean)
    }

    fn cssom_sheet(&self, sheet_id: u64) -> Option<&DocumentStyleSheet> {
        self.cssom_sheets.get(&sheet_id).map(|record| &record.sheet)
    }

    pub fn stylesheet_disabled(&self, node_id: NodeId) -> bool {
        self.nodes_to_stylesheet
            .get(&node_id)
            .or_else(|| {
                self.shadow_nodes_to_stylesheet
                    .get(&node_id)
                    .map(|(_, s)| s)
            })
            .is_some_and(|sheet| sheet.0.disabled())
    }

    pub fn cssom_rule_count(&self, sheet_id: u64, path: &[usize]) -> Option<usize> {
        let sheet = self.cssom_sheet(sheet_id)?;
        let guard = self.guard.read();
        let list = Self::resolve_rule_list(sheet, &guard, path, |_| {})?;
        Some(match list {
            RuleList::Css(rules) => rules.read_with(&guard).0.len(),
            RuleList::Keyframes(keyframes) => keyframes.read_with(&guard).keyframes.len(),
        })
    }

    pub fn cssom_sheet_media_text(&self, sheet_id: u64) -> Option<String> {
        let record = self.cssom_sheets.get(&sheet_id)?;
        let guard = self.guard.read();
        Some(record.sheet.media(&guard)?.to_css_string())
    }

    pub fn cssom_sheet_disabled(&self, sheet_id: u64) -> Option<bool> {
        self.cssom_sheets
            .get(&sheet_id)
            .map(|record| record.sheet.0.disabled())
    }

    pub fn cssom_rule_info(&self, sheet_id: u64, path: &[usize]) -> Option<CssRuleInfo> {
        let sheet = self.cssom_sheet(sheet_id)?;
        let guard = self.guard.read();
        let handle = Self::resolve_rule(sheet, &guard, path, |_| {})?;
        let mut css_text = CssStringWriter::new();
        let has_style = declaration_target(&handle, &guard).is_some();
        Some(match handle {
            RuleHandle::Rule(rule) => {
                let _ = rule.to_css(&guard, &mut css_text);
                CssRuleInfo {
                    interface: css_rule_interface(&rule),
                    rule_type: rule.rule_type() as u16,
                    css_text,
                    has_child_rules: child_rule_list(&rule, &guard).is_some(),
                    has_style,
                    attributes: rule_attributes(&rule, &guard),
                }
            }
            RuleHandle::Keyframe(keyframe) => {
                let keyframe = keyframe.read_with(&guard);
                let _ = keyframe.to_css(&guard, &mut css_text);
                CssRuleInfo {
                    interface: "CSSKeyframeRule",
                    rule_type: CssRuleType::Keyframe as u16,
                    css_text,
                    has_child_rules: false,
                    has_style,
                    attributes: vec![("keyText", keyframe.selector.to_css_string())],
                }
            }
        })
    }

    pub fn cssom_rule_style_css_text(&self, sheet_id: u64, path: &[usize]) -> Option<String> {
        let guard = self.guard.read();
        let target = self.rule_declaration_target(sheet_id, path, &guard)?;
        let mut css = CssStringWriter::new();
        match target {
            DeclarationTarget::Block { block, .. } => {
                let _ = block.read_with(&guard).to_css(&mut css);
            }
            DeclarationTarget::FontFace(rule) => {
                let _ = rule
                    .read_with(&guard)
                    .descriptors
                    .to_css(&mut style_traits::CssWriter::new(&mut css));
                let trimmed = css.trim_end().len();
                css.truncate(trimmed);
            }
        }
        Some(css)
    }

    pub fn cssom_rule_style_property_names(
        &self,
        sheet_id: u64,
        path: &[usize],
    ) -> Option<Vec<String>> {
        let guard = self.guard.read();
        let target = self.rule_declaration_target(sheet_id, path, &guard)?;
        Some(match target {
            DeclarationTarget::Block { block, .. } => block
                .read_with(&guard)
                .declarations()
                .iter()
                .map(|decl| decl.id().name().into_owned())
                .collect(),
            DeclarationTarget::FontFace(rule) => {
                let descriptors = &rule.read_with(&guard).descriptors;
                (0..descriptors.len())
                    .filter_map(|i| descriptors.at(i))
                    .map(|id| id.name().to_string())
                    .collect()
            }
        })
    }

    pub fn cssom_rule_style_get_property(
        &self,
        sheet_id: u64,
        path: &[usize],
        property: &str,
    ) -> Option<(String, bool)> {
        let guard = self.guard.read();
        let target = self.rule_declaration_target(sheet_id, path, &guard)?;
        let mut css = CssStringWriter::new();
        let important = match target {
            DeclarationTarget::Block { block, .. } => {
                let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
                    return Some((String::new(), false));
                };
                let block = block.read_with(&guard);
                let _ = block.property_value_to_css(&property_id, &mut css);
                block.property_priority(&property_id).important()
            }
            DeclarationTarget::FontFace(rule) => {
                let Ok(id) = FontFaceDescriptorId::from_ident(property) else {
                    return Some((String::new(), false));
                };
                let _ = rule.read_with(&guard).descriptors.get(id, &mut css);
                false
            }
        };
        Some((css, important))
    }

    // https://drafts.csswg.org/css-animations-1/#dom-csskeyframesrule-findrule
    pub fn cssom_find_keyframe(
        &self,
        sheet_id: u64,
        path: &[usize],
        select: &str,
    ) -> Option<usize> {
        let sheet = self.cssom_sheet(sheet_id)?;
        let guard = self.guard.read();
        let handle = Self::resolve_rule(sheet, &guard, path, |_| {})?;
        let RuleHandle::Rule(CssRule::Keyframes(keyframes)) = handle else {
            return None;
        };
        keyframes.read_with(&guard).find_rule(&guard, select)
    }

    fn resolve_rule_list(
        sheet: &DocumentStyleSheet,
        guard: &SharedRwLockReadGuard,
        path: &[usize],
        mut on_ancestor: impl FnMut(&CssRule),
    ) -> Option<RuleList> {
        let mut list = RuleList::Css(sheet.contents(guard).rules.clone());
        for &index in path {
            let RuleList::Css(rules) = &list else {
                return None;
            };
            let rules = rules.read_with(guard);
            let rule = rules.0.get(index)?;
            let child_list = child_rule_list(rule, guard)?;
            on_ancestor(rule);
            list = child_list;
        }
        Some(list)
    }

    fn resolve_rule(
        sheet: &DocumentStyleSheet,
        guard: &SharedRwLockReadGuard,
        path: &[usize],
        on_ancestor: impl FnMut(&CssRule),
    ) -> Option<RuleHandle> {
        let (index, parent_path) = path.split_last()?;
        let list = Self::resolve_rule_list(sheet, guard, parent_path, on_ancestor)?;
        Some(match list {
            RuleList::Css(rules) => RuleHandle::Rule(rules.read_with(guard).0.get(*index)?.clone()),
            RuleList::Keyframes(keyframes) => {
                RuleHandle::Keyframe(keyframes.read_with(guard).keyframes.get(*index)?.clone())
            }
        })
    }

    fn rule_declaration_target(
        &self,
        sheet_id: u64,
        path: &[usize],
        guard: &SharedRwLockReadGuard,
    ) -> Option<DeclarationTarget> {
        let sheet = self.cssom_sheet(sheet_id)?;
        let handle = Self::resolve_rule(sheet, guard, path, |_| {})?;
        declaration_target(&handle, guard)
    }
}

impl DocMut<'_> {
    pub fn set_stylesheet_disabled(&mut self, node_id: NodeId, disabled: bool) -> bool {
        if let Some((shadow_id, sheet)) = self.shadow_nodes_to_stylesheet.get(&node_id) {
            let shadow_id = *shadow_id;
            if sheet.0.set_disabled(disabled) {
                if let Some(slot) = self.styles.shadow_styles_mut(shadow_id) {
                    slot.author_styles.0.stylesheets.force_dirty();
                }
                self.mark_shadow_tree_dirty(shadow_id);
            }
            return true;
        }
        let Some(sheet) = self.nodes_to_stylesheet.get(&node_id) else {
            return false;
        };
        if sheet.0.set_disabled(disabled) {
            self.stylist
                .force_stylesheet_origins_dirty(OriginSet::all());
            self.has_changes = true;
        }
        true
    }

    fn dirty_sheet_shadows(&mut self, sheet_id: u64) {
        let Some(shadow_roots) = self
            .cssom_sheets
            .get(&sheet_id)
            .map(|record| record.shadow_roots.clone())
        else {
            return;
        };
        for shadow_id in shadow_roots {
            if let Some(slot) = self.styles.shadow_styles_mut(shadow_id) {
                slot.author_styles.0.stylesheets.force_dirty();
            }
            self.mark_shadow_tree_dirty(shadow_id);
        }
    }

    #[expect(
        clippy::unused_self,
        reason = "method belongs to document/painter API surface"
    )]
    fn stylesheet_loader(&self) -> StylesheetLoader {
        StylesheetLoader::new(0, None)
    }

    fn resolve_rule_list_with_ancestors(
        sheet: &DocumentStyleSheet,
        guard: &SharedRwLockReadGuard,
        path: &[usize],
    ) -> Option<(Vec<CssRule>, RuleList)> {
        let mut ancestors = Vec::with_capacity(path.len());
        let list = BaseDocument::resolve_rule_list(sheet, guard, path, |rule| {
            ancestors.push(rule.clone());
        })?;
        Some((ancestors, list))
    }

    #[must_use]
    pub fn stylesheet_rule_count(&self, node_id: NodeId, path: &[usize]) -> Option<usize> {
        self.cssom_rule_count(self.node_cssom_sheet.get(&node_id).copied()?, path)
    }

    // https://drafts.csswg.org/cssom/#dom-cssimportrule-stylesheet
    pub fn cssom_import_sheet(&mut self, sheet_id: u64, path: &[usize]) -> Option<u64> {
        let record = self.cssom_sheets.get(&sheet_id)?;
        let sheet = record.sheet.clone();
        let origin_clean = record.origin_clean;
        let imported = {
            let guard = self.guard.read();
            let handle = BaseDocument::resolve_rule(&sheet, &guard, path, |_| {})?;
            let RuleHandle::Rule(CssRule::Import(import)) = handle else {
                return None;
            };
            match &import.read_with(&guard).stylesheet {
                ImportSheet::Sheet(imported) => DocumentStyleSheet(imported.clone()),
                // https://drafts.csswg.org/cssom/#dom-cssimportrule-stylesheet
                ImportSheet::Pending | ImportSheet::Refused => return None,
            }
        };
        if let Some(existing) = self
            .imported_cssom_sheets
            .iter()
            .find(|(registered, _)| ServoArc::ptr_eq(registered, &imported.0))
        {
            return Some(existing.1);
        }
        Some(self.register_imported_cssom_sheet(&imported, origin_clean))
    }

    pub fn register_imported_cssom_sheet(
        &mut self,
        sheet: &DocumentStyleSheet,
        origin_clean: bool,
    ) -> u64 {
        if let Some((_, id)) = self
            .imported_cssom_sheets
            .iter()
            .find(|(registered, _)| ServoArc::ptr_eq(registered, &sheet.0))
        {
            return *id;
        }
        let id = self.next_cssom_sheet;
        self.next_cssom_sheet = self.next_cssom_sheet.saturating_add(1);
        self.cssom_sheets.insert(
            id,
            CssomSheetRecord {
                sheet: sheet.clone(),
                origin_clean,
                live: true,
                shadow_roots: Vec::new(),
                owner: None,
                constructable: false,
                held_by_script: false,
            },
        );
        self.imported_cssom_sheets.push((sheet.0.clone(), id));
        id
    }

    // https://drafts.csswg.org/cssom/#dom-medialist-mediatext
    fn parse_media_list(&self, text: &str) -> servo_style::media_queries::MediaList {
        let url_data = self.url_extra_data.clone();
        let mut context = ParserContext::new(
            Origin::Author,
            &url_data,
            None,
            ParsingMode::DEFAULT,
            QuirksMode::NoQuirks,
            std::borrow::Cow::default(),
            None,
            None,
            servo_style::substitution::AttrTaint::default(),
        );
        let mut parser = Parser::new(text);
        servo_style::media_queries::MediaList::parse(&mut context, &mut parser)
    }

    // https://drafts.csswg.org/cssom/#dom-cssstylesheetinit-baseurl
    fn make_constructable_contents(
        &self,
        css: &str,
        base_url: Option<&url::Url>,
    ) -> ServoArc<StylesheetContents> {
        let url_data = match base_url {
            Some(url) => UrlExtraData(ServoArc::new(url.clone())),
            None => self.url_extra_data.clone(),
        };
        StylesheetContents::from_str(
            css,
            url_data,
            Origin::Author,
            &self.guard,
            None,
            None,
            self.quirks_mode(),
            AllowImportRules::No,
            None,
        )
    }

    fn make_constructable_stylesheet(
        &self,
        css: &str,
        media: ServoArc<servo_style::shared_lock::Locked<servo_style::media_queries::MediaList>>,
        base_url: Option<&url::Url>,
    ) -> DocumentStyleSheet {
        let url_data = match base_url {
            Some(url) => UrlExtraData(ServoArc::new(url.clone())),
            None => self.url_extra_data.clone(),
        };
        let data = Stylesheet::from_str(
            css,
            url_data,
            Origin::Author,
            media,
            self.guard.clone(),
            None,
            None,
            self.quirks_mode(),
            AllowImportRules::No,
        );
        DocumentStyleSheet(ServoArc::new(data))
    }

    // https://drafts.csswg.org/cssom/#dom-cssstylesheet-cssstylesheet
    pub fn create_constructable_sheet(
        &mut self,
        css: &str,
        media_text: &str,
        base_url: Option<&url::Url>,
    ) -> u64 {
        let media = ServoArc::new(self.guard.wrap(self.parse_media_list(media_text)));
        let sheet = self.make_constructable_stylesheet(css, media, base_url);
        let id = self.next_cssom_sheet;
        self.next_cssom_sheet = self.next_cssom_sheet.saturating_add(1);
        self.cssom_sheets.insert(
            id,
            CssomSheetRecord {
                sheet,
                // https://drafts.csswg.org/cssom/#concept-css-style-sheet-origin-clean-flag
                origin_clean: true,
                live: false,
                shadow_roots: Vec::new(),
                owner: None,
                constructable: true,
                held_by_script: true,
            },
        );
        id
    }

    // https://drafts.csswg.org/cssom/#dom-cssstylesheet-replacesync
    pub fn cssom_replace_sheet(
        &mut self,
        sheet_id: u64,
        css: &str,
        base_url: Option<&url::Url>,
    ) -> bool {
        let Some(record) = self.cssom_sheets.get(&sheet_id) else {
            return false;
        };
        if !record.constructable {
            return false;
        }
        let sheet = record.sheet.clone();
        let live = record.live;
        let contents = self.make_constructable_contents(css, base_url);
        {
            let mut guard = self.guard.write();
            *sheet.0.contents.write_with(&mut guard) = contents;
        }
        self.forget_sheet_font_faces(sheet_id);
        if let Some(record) = self.cssom_sheets.get_mut(&sheet_id) {
            record.origin_clean = true;
        }
        if live {
            // https://drafts.csswg.org/cssom/#dom-cssstylesheet-replacesync
            self.stylist
                .force_stylesheet_origins_dirty(OriginSet::all());
            self.has_changes = true;
        }
        self.dirty_sheet_shadows(sheet_id);
        true
    }

    // https://drafts.csswg.org/cssom/#dom-document-adoptedstylesheets
    #[must_use]
    pub fn adopted_stylesheets(&self) -> &[DocumentStyleSheet] {
        &self.adopted_stylesheets
    }

    // https://drafts.csswg.org/cssom/#dom-document-adoptedstylesheets
    pub fn set_adopted_stylesheets(&mut self, ids: &[u64]) -> bool {
        let mut sheets = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(record) = self.cssom_sheets.get(id) else {
                return false;
            };
            if !record.constructable {
                return false;
            }
            sheets.push(record.sheet.clone());
        }
        let old = std::mem::take(&mut self.doc.adopted_stylesheets);
        {
            let doc = &mut *self.doc;
            let guard = doc.guard.read();
            for sheet in &old {
                doc.stylist.remove_stylesheet(sheet.clone(), &guard);
            }
            // https://drafts.csswg.org/cssom/#extensions-to-the-document-or-shadow-root-interface
            for sheet in &sheets {
                doc.stylist.append_stylesheet(sheet.clone(), &guard);
            }
        }
        self.adopted_stylesheets = sheets;
        let adopted = self.adopted_stylesheets.clone();
        for record in self.cssom_sheets.values_mut() {
            if record.constructable {
                record.live = adopted.contains(&record.sheet);
            }
        }
        self.has_changes = true;
        true
    }

    // https://drafts.csswg.org/cssom/#extensions-to-the-document-or-shadow-root-interface
    pub fn set_shadow_adopted_stylesheets(&mut self, shadow_root: NodeId, ids: &[u64]) -> bool {
        if !matches!(
            self.nodes.get(shadow_root).map(|node| &node.data),
            Some(crate::node::NodeData::ShadowRoot { .. })
        ) {
            return false;
        }
        let mut sheets = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(record) = self.cssom_sheets.get(id) else {
                return false;
            };
            if !record.constructable {
                return false;
            }
            sheets.push(record.sheet.clone());
        }
        {
            let doc = &mut *self.doc;
            let slot = doc.styles.ensure_shadow_styles(shadow_root);
            let old = std::mem::take(&mut slot.adopted_stylesheets);
            let guard = doc.guard.read();
            for sheet in &old {
                slot.author_styles.0.stylesheets.remove_stylesheet(
                    None,
                    slot.author_styles.0.data.custom_media_map(),
                    sheet.clone(),
                    &guard,
                );
            }
            for sheet in &sheets {
                slot.author_styles
                    .0
                    .stylesheets
                    .append_stylesheet(sheet.clone(), &guard);
            }
            slot.author_styles.0.stylesheets.force_dirty();
            slot.adopted_stylesheets.clone_from(&sheets);
        }
        for record in self.cssom_sheets.values_mut() {
            if record.constructable {
                record.shadow_roots.retain(|id| *id != shadow_root);
                if sheets.contains(&record.sheet) {
                    record.shadow_roots.push(shadow_root);
                }
            }
        }
        self.mark_shadow_tree_dirty(shadow_root);
        true
    }

    #[must_use]
    pub fn adopted_stylesheet_ids(&self) -> Vec<u64> {
        self.adopted_stylesheets
            .iter()
            .filter_map(|sheet| {
                self.cssom_sheets
                    .iter()
                    .find(|(_, record)| &record.sheet == sheet)
                    .map(|(id, _)| *id)
            })
            .collect()
    }

    // https://drafts.csswg.org/cssom/#dom-medialist-mediatext
    pub fn set_cssom_sheet_media_text(&mut self, sheet_id: u64, text: &str) -> bool {
        let Some(record) = self.cssom_sheets.get(&sheet_id) else {
            return false;
        };
        let media = record.sheet.0.media.clone();
        let live = record.live;
        let list = self.parse_media_list(text);
        {
            let mut guard = self.guard.write();
            *media.write_with(&mut guard) = list;
        }
        if live {
            self.stylist
                .force_stylesheet_origins_dirty(OriginSet::all());
            self.has_changes = true;
        }
        self.dirty_sheet_shadows(sheet_id);
        true
    }

    // https://drafts.csswg.org/cssom/#dom-stylesheet-disabled
    pub fn set_cssom_sheet_disabled(&mut self, sheet_id: u64, disabled: bool) -> bool {
        let Some(record) = self.cssom_sheets.get(&sheet_id) else {
            return false;
        };
        if record.sheet.0.set_disabled(disabled) {
            self.stylist
                .force_stylesheet_origins_dirty(OriginSet::all());
            self.has_changes = true;
            self.dirty_sheet_shadows(sheet_id);
        }
        true
    }

    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-length
    #[must_use]
    pub fn computed_style_longhand_count() -> usize {
        <servo_style::properties::LonghandId as servo_style::properties::IndexedId>::COUNT
    }

    #[must_use]
    pub fn stylesheet_rule_info(&self, node_id: NodeId, path: &[usize]) -> Option<CssRuleInfo> {
        self.cssom_rule_info(self.node_cssom_sheet.get(&node_id).copied()?, path)
    }

    // https://drafts.csswg.org/css-font-loading/#font-face-css-connection
    pub fn cssom_font_face_id(
        &mut self,
        sheet_id: u64,
        path: &[usize],
    ) -> Option<crate::font_face_events::FontFaceId> {
        let record = self.cssom_sheets.get(&sheet_id)?;
        let rule = {
            let guard = self.guard.read();
            let handle = BaseDocument::resolve_rule(&record.sheet, &guard, path, |_| {})?;
            let RuleHandle::Rule(CssRule::FontFace(rule)) = handle else {
                return None;
            };
            rule
        };
        Some(self.font_face_id(&rule, sheet_id))
    }

    pub fn stylesheet_insert_rule(
        &mut self,
        node_id: NodeId,
        path: &[usize],
        rule: &str,
        index: usize,
    ) -> Result<usize, CssomError> {
        let sheet_id = self
            .node_cssom_sheet
            .get(&node_id)
            .copied()
            .ok_or(CssomError::NotFound)?;
        self.cssom_insert_rule(sheet_id, path, rule, index)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "CSSOM insertRule validation and tree update"
    )]
    pub fn cssom_insert_rule(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        rule: &str,
        index: usize,
    ) -> Result<usize, CssomError> {
        let (sheet, live, owner, constructable) = {
            let record = self
                .cssom_sheets
                .get(&sheet_id)
                .ok_or(CssomError::NotFound)?;
            (
                record.sheet.clone(),
                record.live,
                record.owner,
                record.constructable,
            )
        };
        let loader = self.stylesheet_loader();
        let lock = &self.guard;

        let (ancestors, list) = {
            let guard = lock.read();
            Self::resolve_rule_list_with_ancestors(&sheet, &guard, path)
                .ok_or(CssomError::NotFound)?
        };

        let (new_rule, index) = match &list {
            RuleList::Css(rules) => {
                let new_rule = {
                    let guard = lock.read();
                    let contents = sheet.contents(&guard);
                    let containing_rule_types =
                        ancestors
                            .iter()
                            .fold(CssRuleTypes::default(), |types, rule| {
                                CssRuleTypes::from_bits(types.bits() | rule.rule_type().bit())
                            });
                    let parse_relative_rule_type = ancestors
                        .last()
                        .map(servo_style::stylesheets::CssRule::rule_type);
                    rules.read_with(&guard).parse_rule_for_insert(
                        lock,
                        rule,
                        contents,
                        index,
                        containing_rule_types,
                        parse_relative_rule_type,
                        Some(&loader),
                        if constructable {
                            AllowImportRules::No
                        } else {
                            AllowImportRules::Yes
                        },
                    )?
                };
                {
                    let mut guard = lock.write();
                    rules
                        .write_with(&mut guard)
                        .0
                        .insert(index, new_rule.clone());
                }
                (new_rule, index)
            }
            RuleList::Keyframes(keyframes) => {
                let keyframe = {
                    let guard = lock.read();
                    let contents = sheet.contents(&guard);
                    Keyframe::parse(rule, contents, lock).map_err(|_| CssomError::Syntax)?
                };
                let index = {
                    let mut guard = lock.write();
                    let keyframes = &mut keyframes.write_with(&mut guard).keyframes;
                    keyframes.push(keyframe);
                    keyframes.len() - 1
                };
                (CssRule::Keyframes(keyframes.clone()), index)
            }
        };

        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        let inserted_font_faces = if live {
            crate::font_face_events::font_face_rules(
                std::slice::from_ref(&new_rule),
                doc.stylist.device(),
                &guard,
            )
        } else {
            Vec::new()
        };
        let (change_kind, ancestors) = match &list {
            RuleList::Css(_) => (RuleChangeKind::Insertion, ancestors.as_slice()),
            RuleList::Keyframes(_) => (
                RuleChangeKind::Generic,
                &ancestors[..ancestors.len().saturating_sub(1)],
            ),
        };
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist
                .rule_changed(&sheet, &new_rule, &guard, change_kind, &ancestor_refs);
            doc.has_changes = true;
        }
        drop(guard);
        self.enqueue_import_requests(loader.into_imports());
        self.dirty_sheet_shadows(sheet_id);
        for rule in inserted_font_faces {
            self.load_font_face_rule(&rule, None, owner, sheet_id);
        }
        Ok(index)
    }

    pub fn stylesheet_delete_rule(
        &mut self,
        node_id: NodeId,
        path: &[usize],
        index: usize,
    ) -> Result<(), CssomError> {
        let sheet_id = self
            .node_cssom_sheet
            .get(&node_id)
            .copied()
            .ok_or(CssomError::NotFound)?;
        self.cssom_delete_rule(sheet_id, path, index)
    }

    pub fn cssom_delete_rule(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        index: usize,
    ) -> Result<(), CssomError> {
        let (sheet, live) = {
            let record = self
                .cssom_sheets
                .get(&sheet_id)
                .ok_or(CssomError::NotFound)?;
            (record.sheet.clone(), record.live)
        };
        let lock = &self.guard;

        let (ancestors, list) = {
            let guard = lock.read();
            Self::resolve_rule_list_with_ancestors(&sheet, &guard, path)
                .ok_or(CssomError::NotFound)?
        };

        let (removed_rule, change_kind, ancestors) = match &list {
            RuleList::Css(rules) => {
                let mut guard = lock.write();
                let rules = rules.write_with(&mut guard);
                let removed = rules.0.get(index).cloned().ok_or(CssomError::IndexSize)?;
                rules.remove_rule(index)?;
                (removed, RuleChangeKind::Removal, ancestors.as_slice())
            }
            RuleList::Keyframes(keyframes) => {
                let mut guard = lock.write();
                let list = &mut keyframes.write_with(&mut guard).keyframes;
                if index >= list.len() {
                    return Err(CssomError::IndexSize);
                }
                list.remove(index);
                (
                    CssRule::Keyframes(keyframes.clone()),
                    RuleChangeKind::Generic,
                    &ancestors[..ancestors.len().saturating_sub(1)],
                )
            }
        };

        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist
                .rule_changed(&sheet, &removed_rule, &guard, change_kind, &ancestor_refs);
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(())
    }

    fn rule_declaration_target_mut(
        &self,
        sheet_id: u64,
        path: &[usize],
    ) -> Option<(
        DocumentStyleSheet,
        Vec<CssRule>,
        CssRule,
        DeclarationTarget,
        bool,
    )> {
        let record = self.cssom_sheets.get(&sheet_id)?;
        let live = record.live;
        let sheet = record.sheet.clone();
        let guard = self.guard.read();
        let mut ancestors = Vec::with_capacity(path.len());
        let handle =
            BaseDocument::resolve_rule(&sheet, &guard, path, |rule| ancestors.push(rule.clone()))?;
        let target = declaration_target(&handle, &guard)?;
        let (changed_rule, ancestors) = match handle {
            RuleHandle::Rule(rule) => (rule, ancestors),
            RuleHandle::Keyframe(_) => {
                let mut ancestors = ancestors;
                let rule = ancestors.pop()?;
                (rule, ancestors)
            }
        };
        Some((sheet, ancestors, changed_rule, target, live))
    }

    #[must_use]
    pub fn stylesheet_rule_style_css_text(
        &self,
        node_id: NodeId,
        path: &[usize],
    ) -> Option<String> {
        self.cssom_rule_style_css_text(self.node_cssom_sheet.get(&node_id).copied()?, path)
    }

    #[must_use]
    pub fn stylesheet_rule_style_property_names(
        &self,
        node_id: NodeId,
        path: &[usize],
    ) -> Option<Vec<String>> {
        self.cssom_rule_style_property_names(self.node_cssom_sheet.get(&node_id).copied()?, path)
    }

    #[must_use]
    pub fn stylesheet_rule_style_get_property(
        &self,
        node_id: NodeId,
        path: &[usize],
        property: &str,
    ) -> Option<(String, bool)> {
        self.cssom_rule_style_get_property(
            self.node_cssom_sheet.get(&node_id).copied()?,
            path,
            property,
        )
    }

    pub fn stylesheet_rule_style_set_property(
        &mut self,
        node_id: NodeId,
        path: &[usize],
        property: &str,
        value: &str,
        important: bool,
    ) -> Result<(), CssomError> {
        let sheet_id = self
            .node_cssom_sheet
            .get(&node_id)
            .copied()
            .ok_or(CssomError::NotFound)?;
        self.cssom_rule_style_set_property(sheet_id, path, property, value, important)
    }

    pub fn cssom_rule_style_set_property(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        property: &str,
        value: &str,
        important: bool,
    ) -> Result<(), CssomError> {
        if value.trim().is_empty() {
            self.cssom_rule_style_remove_property(sheet_id, path, property)?;
            return Ok(());
        }
        let (sheet, ancestors, rule, target, live) = self
            .rule_declaration_target_mut(sheet_id, path)
            .ok_or(CssomError::NotFound)?;
        let url_data = self.url_extra_data.clone();
        let lock = &self.guard;

        let change_kind = match target {
            DeclarationTarget::Block { block, rule_type } => {
                let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
                    return Ok(());
                };
                let mut source = SourcePropertyDeclaration::default();
                if parse_one_declaration_into(
                    &mut source,
                    property_id,
                    value,
                    Origin::Author,
                    &url_data,
                    None,
                    ParsingMode::DEFAULT,
                    QuirksMode::NoQuirks,
                    rule_type,
                )
                .is_err()
                {
                    return Ok(());
                }
                let importance = if important {
                    Importance::Important
                } else {
                    Importance::Normal
                };
                let mut guard = lock.write();
                block
                    .write_with(&mut guard)
                    .extend(source.drain(), importance);
                match rule_type {
                    CssRuleType::PositionTry => RuleChangeKind::PositionTryDeclarations,
                    _ => RuleChangeKind::StyleRuleDeclarations,
                }
            }
            DeclarationTarget::FontFace(font_face) => {
                let Ok(id) = FontFaceDescriptorId::from_ident(property) else {
                    return Ok(());
                };
                let context =
                    author_parser_context(&url_data, CssRuleType::FontFace, QuirksMode::NoQuirks);
                let mut parser = Parser::new(value);
                let mut guard = lock.write();
                let descriptors = &mut font_face.write_with(&mut guard).descriptors;
                if descriptors.set(id, &context, &mut parser).is_err() {
                    return Ok(());
                }
                RuleChangeKind::Generic
            }
        };

        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist
                .rule_changed(&sheet, &rule, &guard, change_kind, &ancestor_refs);
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(())
    }

    pub fn stylesheet_rule_style_remove_property(
        &mut self,
        node_id: NodeId,
        path: &[usize],
        property: &str,
    ) -> Result<String, CssomError> {
        let sheet_id = self
            .node_cssom_sheet
            .get(&node_id)
            .copied()
            .ok_or(CssomError::NotFound)?;
        self.cssom_rule_style_remove_property(sheet_id, path, property)
    }

    pub fn cssom_rule_style_remove_property(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        property: &str,
    ) -> Result<String, CssomError> {
        let (sheet, ancestors, rule, target, live) = self
            .rule_declaration_target_mut(sheet_id, path)
            .ok_or(CssomError::NotFound)?;
        let lock = &self.guard;
        let mut removed_value = CssStringWriter::new();

        let change_kind = match target {
            DeclarationTarget::Block { block, rule_type } => {
                let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
                    return Ok(removed_value);
                };
                let mut guard = lock.write();
                let block = block.write_with(&mut guard);
                let _ = block.property_value_to_css(&property_id, &mut removed_value);
                let Some(first_declaration) = block.first_declaration_to_remove(&property_id)
                else {
                    return Ok(removed_value);
                };
                block.remove_property(&property_id, first_declaration);
                match rule_type {
                    CssRuleType::PositionTry => RuleChangeKind::PositionTryDeclarations,
                    _ => RuleChangeKind::StyleRuleDeclarations,
                }
            }
            DeclarationTarget::FontFace(font_face) => {
                let Ok(id) = FontFaceDescriptorId::from_ident(property) else {
                    return Ok(removed_value);
                };
                let mut guard = lock.write();
                let descriptors = &mut font_face.write_with(&mut guard).descriptors;
                let _ = descriptors.get(id, &mut removed_value);
                if !descriptors.remove(id) {
                    return Ok(removed_value);
                }
                RuleChangeKind::Generic
            }
        };

        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist
                .rule_changed(&sheet, &rule, &guard, change_kind, &ancestor_refs);
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(removed_value)
    }

    pub fn stylesheet_rule_set_selector_text(
        &mut self,
        node_id: NodeId,
        path: &[usize],
        selectors: &str,
    ) -> Result<(), CssomError> {
        let id = self
            .node_cssom_sheet
            .get(&node_id)
            .copied()
            .ok_or(CssomError::NotFound)?;
        let (sheet, live) = {
            let record = self.cssom_sheets.get(&id).ok_or(CssomError::NotFound)?;
            (record.sheet.clone(), record.live)
        };
        let lock = &self.guard;

        let (ancestors, style_rule) = {
            let guard = lock.read();
            let mut ancestors = Vec::with_capacity(path.len());
            let handle = BaseDocument::resolve_rule(&sheet, &guard, path, |rule| {
                ancestors.push(rule.clone());
            })
            .ok_or(CssomError::NotFound)?;
            let RuleHandle::Rule(CssRule::Style(style_rule)) = handle else {
                return Err(CssomError::NotSupported);
            };
            (ancestors, style_rule)
        };

        let parse_relative = ancestors
            .iter()
            .rev()
            .find_map(|rule| match rule.rule_type() {
                CssRuleType::Style => Some(ParseRelative::ForNesting),
                CssRuleType::Scope => Some(ParseRelative::ForScope),
                _ => None,
            })
            .unwrap_or(ParseRelative::No);

        let new_selectors = {
            let guard = lock.read();
            let contents = sheet.contents(&guard);
            let selector_parser = SelectorParser {
                stylesheet_origin: contents.origin,
                namespaces: &contents.namespaces,
                url_data: &contents.url_data,
                for_supports_rule: false,
            };
            let mut parser = Parser::new(selectors);
            let Ok(new_selectors) =
                SelectorList::parse(&selector_parser, &mut parser, parse_relative)
            else {
                return Ok(());
            };
            new_selectors
        };

        {
            let mut guard = lock.write();
            style_rule.write_with(&mut guard).selectors = new_selectors;
        }

        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let rule = CssRule::Style(style_rule);
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist.rule_changed(
                &sheet,
                &rule,
                &guard,
                RuleChangeKind::Generic,
                &ancestor_refs,
            );
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(id);
        Ok(())
    }

    /// <https://drafts.csswg.org/css-animations-1/#dom-csskeyframesrule-name>
    pub fn cssom_rule_set_name(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        name: &str,
    ) -> Result<(), CssomError> {
        let record = self
            .cssom_sheets
            .get(&sheet_id)
            .ok_or(CssomError::NotFound)?;
        let live = record.live;
        let sheet = record.sheet.clone();
        let lock = &self.guard;
        let (ancestors, rule) = {
            let guard = lock.read();
            let mut ancestors = Vec::with_capacity(path.len());
            let handle = BaseDocument::resolve_rule(&sheet, &guard, path, |rule| {
                ancestors.push(rule.clone());
            })
            .ok_or(CssomError::NotFound)?;
            let RuleHandle::Rule(rule @ CssRule::Keyframes(_)) = handle else {
                return Err(CssomError::NotSupported);
            };
            (ancestors, rule)
        };
        let CssRule::Keyframes(keyframes) = &rule else {
            return Err(CssomError::NotSupported);
        };
        {
            let mut guard = lock.write();
            keyframes.write_with(&mut guard).name = KeyframesName::from_ident(name);
        }
        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist.rule_changed(
                &sheet,
                &rule,
                &guard,
                RuleChangeKind::Generic,
                &ancestor_refs,
            );
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(())
    }

    /// <https://drafts.csswg.org/css-animations-1/#dom-csskeyframerule-keytext>
    pub fn cssom_rule_set_key_text(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        text: &str,
    ) -> Result<(), CssomError> {
        let record = self
            .cssom_sheets
            .get(&sheet_id)
            .ok_or(CssomError::NotFound)?;
        let live = record.live;
        let sheet = record.sheet.clone();
        let lock = &self.guard;
        let (ancestors, changed_rule, keyframe) = {
            let guard = lock.read();
            let mut ancestors = Vec::with_capacity(path.len());
            let handle = BaseDocument::resolve_rule(&sheet, &guard, path, |rule| {
                ancestors.push(rule.clone());
            })
            .ok_or(CssomError::NotFound)?;
            let RuleHandle::Keyframe(keyframe) = handle else {
                return Err(CssomError::NotSupported);
            };
            let changed_rule = ancestors.pop().ok_or(CssomError::NotFound)?;
            (ancestors, changed_rule, keyframe)
        };
        let selectors = Parser::new(text)
            .parse_entirely(KeyframeSelectors::parse)
            .map_err(|_| CssomError::Syntax)?;
        {
            let mut guard = lock.write();
            keyframe.write_with(&mut guard).selector = selectors;
        }
        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist.rule_changed(
                &sheet,
                &changed_rule,
                &guard,
                RuleChangeKind::Generic,
                &ancestor_refs,
            );
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(())
    }

    #[expect(clippy::default_trait_access, reason = "uses inferred default value")]
    /// <https://drafts.csswg.org/cssom/#dom-medialist-mediatext>
    pub fn cssom_rule_set_media(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        text: &str,
    ) -> Result<(), CssomError> {
        let record = self
            .cssom_sheets
            .get(&sheet_id)
            .ok_or(CssomError::NotFound)?;
        let live = record.live;
        let sheet = record.sheet.clone();
        let lock = &self.guard;
        let (ancestors, rule, media) = {
            let guard = lock.read();
            let mut ancestors = Vec::with_capacity(path.len());
            let handle = BaseDocument::resolve_rule(&sheet, &guard, path, |rule| {
                ancestors.push(rule.clone());
            })
            .ok_or(CssomError::NotFound)?;
            let RuleHandle::Rule(rule) = handle else {
                return Err(CssomError::NotSupported);
            };
            let media = match &rule {
                CssRule::Media(media_rule) => Some(media_rule.media_queries.clone()),
                CssRule::Import(import_rule) => match &import_rule.read_with(&guard).stylesheet {
                    ImportSheet::Sheet(imported) => Some(imported.media.clone()),
                    ImportSheet::Pending | ImportSheet::Refused => None,
                },
                _ => return Err(CssomError::NotSupported),
            };
            (ancestors, rule, media)
        };
        let Some(media) = media else {
            return Err(CssomError::NotSupported);
        };
        let list = {
            let url_data = self.url_extra_data.clone();
            let mut context = ParserContext::new(
                Origin::Author,
                &url_data,
                None,
                ParsingMode::DEFAULT,
                QuirksMode::NoQuirks,
                Default::default(),
                None,
                None,
                Default::default(),
            );
            let mut parser = Parser::new(text);
            servo_style::media_queries::MediaList::parse(&mut context, &mut parser)
        };
        {
            let mut guard = lock.write();
            *media.write_with(&mut guard) = list;
        }
        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            doc.stylist.rule_changed(
                &sheet,
                &rule,
                &guard,
                RuleChangeKind::Generic,
                &ancestor_refs,
            );
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(())
    }

    pub fn stylesheet_rule_style_set_css_text(
        &mut self,
        node_id: NodeId,
        path: &[usize],
        css: &str,
    ) -> Result<(), CssomError> {
        let sheet_id = self
            .node_cssom_sheet
            .get(&node_id)
            .copied()
            .ok_or(CssomError::NotFound)?;
        self.cssom_rule_style_set_css_text(sheet_id, path, css)
    }

    pub fn cssom_rule_style_set_css_text(
        &mut self,
        sheet_id: u64,
        path: &[usize],
        css: &str,
    ) -> Result<(), CssomError> {
        let (sheet, ancestors, rule, target, live) = self
            .rule_declaration_target_mut(sheet_id, path)
            .ok_or(CssomError::NotFound)?;
        let DeclarationTarget::Block { block, rule_type } = target else {
            return Err(CssomError::NotSupported);
        };
        let new_block = servo_style::properties::declaration_block::parse_style_attribute(
            css,
            &self.url_extra_data.clone(),
            None,
            QuirksMode::NoQuirks,
            rule_type,
        );
        let lock = &self.guard;
        {
            let mut guard = lock.write();
            *block.write_with(&mut guard) = new_block;
        }
        let doc = &mut *self.doc;
        let guard = doc.guard.read();
        if live {
            let ancestor_refs: Vec<CssRuleRef> = ancestors.iter().map(CssRuleRef::from).collect();
            let change_kind = match rule_type {
                CssRuleType::PositionTry => RuleChangeKind::PositionTryDeclarations,
                _ => RuleChangeKind::StyleRuleDeclarations,
            };
            doc.stylist
                .rule_changed(&sheet, &rule, &guard, change_kind, &ancestor_refs);
            doc.has_changes = true;
        }
        drop(guard);
        self.dirty_sheet_shadows(sheet_id);
        Ok(())
    }
}
