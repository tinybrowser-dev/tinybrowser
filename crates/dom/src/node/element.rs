use crate::node_id::NodeId;
use markup5ever::{LocalName, QualName, local_name, ns};
use std::str::FromStr;

use stylo_atoms::Atom;
use stylo_dom::ElementState;
use thin_vec::ThinVec;

use super::{Attribute, Attributes};
use crate::shadow_host::is_valid_custom_element_name;
use crate::{ExpandedName, nsname};

macro_rules! local_names {
    ($($name:tt),+) => {
        [$(local_name!($name),)+]
    };
}

pub fn parse_classes(value: &str) -> ThinVec<Atom> {
    value.split_ascii_whitespace().map(Atom::from).collect()
}

// https://drafts.csswg.org/css-pseudo-4/#element-backed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAgentPart {
    // https://drafts.csswg.org/css-pseudo-4/#file-selector-button-pseudo
    FileSelectorButton,
    // https://drafts.csswg.org/css-pseudo-4/#details-content-pseudo
    DetailsContent,
}

#[derive(Clone, Debug, Default)]
pub struct ElementRareData {
    pub user_agent_part: Option<UserAgentPart>,
    pub form_state: FormControlState,
    pub shadow_root: Option<NodeId>,
    pub template_contents: Option<NodeId>,
    // https://dom.spec.whatwg.org/#concept-element-is-value
    pub is_value: Option<Atom>,
    pub custom_element: Option<CustomElementState>,
    pub custom_element_registry: CustomElementRegistry,
}

impl ElementRareData {
    fn is_default(&self) -> bool {
        self.form_state.is_default()
            && self.user_agent_part.is_none()
            && self.shadow_root.is_none()
            && self.template_contents.is_none()
            && self.is_value.is_none()
            && self.custom_element.is_none()
            && self.custom_element_registry == CustomElementRegistry::Global
    }
}

pub struct ElementData {
    pub name: QualName,

    pub id: Option<Atom>,

    pub classes: ThinVec<Atom>,

    pub attrs: Attributes,

    pub is_focussable: bool,

    // https://drafts.csswg.org/selectors-4/#attribute-case
    pub in_html_document: bool,

    pub special_data: SpecialElementData,

    pub rare: Option<Box<ElementRareData>>,

    pub element_state: ElementState,
}

// https://dom.spec.whatwg.org/#concept-element-defined
fn initially_defined(name: &QualName, is: bool) -> ElementState {
    if name.ns == ns!(html) && (is || is_valid_custom_element_name(&name.local)) {
        ElementState::empty()
    } else {
        ElementState::DEFINED
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dirtiness {
    Keep,
    Set,
    Clear,
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness
/// <https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-dirtiness>,
/// <https://html.spec.whatwg.org/multipage/input.html#concept-input-checked>,
/// <https://html.spec.whatwg.org/multipage/input.html#concept-fe-dirty>).
#[derive(Clone, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the WHATWG HTML form-control dirty and checkedness flags"
)]
pub struct FormControlState {
    value: String,
    dirty_value: bool,
    checkedness: bool,
    dirty_checkedness: bool,
    selectedness: bool,
    dirty_selectedness: bool,
    indeterminate: bool,
}

impl FormControlState {
    fn is_default(&self) -> bool {
        self.value.is_empty()
            && !self.dirty_value
            && !self.checkedness
            && !self.dirty_checkedness
            && !self.selectedness
            && !self.dirty_selectedness
            && !self.indeterminate
    }
}

// https://dom.spec.whatwg.org/#element-custom-element-registry
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CustomElementRegistry {
    #[default]
    Global,
    Null,
    // https://dom.spec.whatwg.org/#element-keep-custom-element-registry-null
    KeptNull,
    Scoped(u32),
}

impl CustomElementRegistry {
    // https://html.spec.whatwg.org/multipage/custom-elements.html#attr-customelementregistry
    #[must_use]
    pub fn inherited(self) -> Self {
        match self {
            Self::KeptNull => Self::Null,
            other => other,
        }
    }
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#the-elementinternals-interface
#[derive(Clone, Debug, Default)]
pub struct CustomElementState {
    // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
    pub form_associated: bool,
    // https://html.spec.whatwg.org/multipage/custom-elements.html#states-set
    pub states: ThinVec<Atom>,
    // https://html.spec.whatwg.org/multipage/dom.html#internal-content-attribute-map
    pub semantics: Vec<(String, String)>,
}

impl Dirtiness {
    fn apply(self, flag: &mut bool) {
        match self {
            Self::Keep => {}
            Self::Set => *flag = true,
            Self::Clear => *flag = false,
        }
    }
}

impl FormControlState {
    // https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-fe-dirty
    #[must_use]
    pub fn dirty_value(&self) -> bool {
        self.dirty_value
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked
    #[must_use]
    pub fn checkedness(&self) -> bool {
        self.checkedness
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty
    #[must_use]
    pub fn dirty_checkedness(&self) -> bool {
        self.dirty_checkedness
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness
    #[must_use]
    pub fn selectedness(&self) -> bool {
        self.selectedness
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-dirtiness
    #[must_use]
    pub fn dirty_selectedness(&self) -> bool {
        self.dirty_selectedness
    }

    // https://html.spec.whatwg.org/multipage/input.html#dom-input-indeterminate
    #[must_use]
    pub fn indeterminate(&self) -> bool {
        self.indeterminate
    }
}

pub struct DocumentData {
    pub element_state: ElementState,
    // https://drafts.csswg.org/selectors-4/#attribute-case
    pub is_html_document: bool,
}

impl std::fmt::Debug for DocumentData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentData")
            .field("element_state", &self.element_state)
            .finish_non_exhaustive()
    }
}

impl DocumentData {
    #[must_use]
    pub fn new() -> Self {
        Self {
            element_state: ElementState::empty(),
            is_html_document: true,
        }
    }
}

impl Default for DocumentData {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for DocumentData {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ElementData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElementData")
            .field("name", &self.name)
            .field("id", &self.id)
            .field("attrs", &self.attrs)
            .field("is_focussable", &self.is_focussable)
            .field("special_data", &self.special_data)
            .field("template_contents", &self.template_contents())
            .field("element_state", &self.element_state)
            .finish_non_exhaustive()
    }
}

impl Clone for ElementData {
    fn clone(&self) -> Self {
        let rare = self.rare.as_deref().and_then(|rare| {
            let cloned = ElementRareData {
                // https://html.spec.whatwg.org/multipage/input.html#input-element-cloning-steps
                form_state: rare.form_state.clone(),
                user_agent_part: rare.user_agent_part,
                // https://dom.spec.whatwg.org/#concept-node-clone
                shadow_root: None,
                template_contents: rare.template_contents,
                is_value: rare.is_value.clone(),
                // https://dom.spec.whatwg.org/#concept-node-clone
                custom_element: None,
                // https://dom.spec.whatwg.org/#clone-a-single-node
                custom_element_registry: rare.custom_element_registry,
            };
            (!cloned.is_default()).then(|| Box::new(cloned))
        });
        Self {
            name: self.name.clone(),
            id: self.id.clone(),
            classes: self.classes.clone(),
            attrs: self.attrs.clone(),
            is_focussable: self.is_focussable,
            in_html_document: self.in_html_document,
            special_data: self.special_data.clone(),
            rare,
            element_state: (self.element_state - ElementState::DEFINED)
                | initially_defined(&self.name, self.is_value().is_some()),
        }
    }
}

#[derive(Copy, Clone, Default)]
#[non_exhaustive]
pub enum SpecialElementType {
    Stylesheet,
    Image,
    Canvas,
    TextInput,
    CheckboxInput,
    #[default]
    None,
}

#[derive(Default)]
pub enum SpecialElementData {
    ObjectImage,
    Canvas(CanvasData),
    CheckboxInput,
    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    Slot(Vec<NodeId>),
    #[default]
    None,
}

impl Clone for SpecialElementData {
    fn clone(&self) -> Self {
        match self {
            Self::Canvas(data) => Self::Canvas(data.clone()),
            Self::CheckboxInput => Self::CheckboxInput,
            Self::ObjectImage | Self::Slot(_) | Self::None => Self::None,
        }
    }
}

impl SpecialElementData {
    #[must_use]
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

impl ElementData {
    #[must_use]
    pub fn new(name: QualName, attrs: Vec<Attribute>) -> Self {
        let id_attr_atom = attrs
            .iter()
            .find(|attr| attr.name.expanded() == nsname!("id"))
            .map(|attr| attr.value.as_ref())
            .map(|value: &str| Atom::from(value));
        let classes = attrs
            .iter()
            .find(|attr| attr.name.expanded() == nsname!("class"))
            .map_or_default(|attr| parse_classes(attr.value.as_lossy_str()));

        // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
        let is_value = attrs
            .iter()
            .find(|attr| attr.name.ns == ns!() && attr.name.local.as_str() == "is")
            .map(|attr| Atom::from(attr.value.as_lossy_str()));
        let defined = initially_defined(&name, is_value.is_some());
        let mut data = ElementData {
            name,
            id: id_attr_atom,
            classes,
            attrs: Attributes::new(attrs),
            is_focussable: false,
            in_html_document: true,
            special_data: SpecialElementData::None,
            rare: None,
            element_state: defined,
        };
        if is_value.is_some() {
            data.set_is_value(is_value);
        }
        // https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
        // <https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness>).
        data.seed_from_attributes();

        if data.can_be_disabled() {
            data.element_state
                .insert(if data.has_attr(local_name!("disabled")) {
                    ElementState::DISABLED
                } else {
                    ElementState::ENABLED
                });
        }

        data.flush_is_focussable();
        data.flush_link_state();
        data.flush_required_state();

        // https://html.spec.whatwg.org/multipage/semantics-other.html#selector-required
        data.sync_form_selector_state();

        data.sync_placeholder_shown(true);
        data.flush_open_state();

        data
    }

    fn ensure_rare(&mut self) -> &mut ElementRareData {
        self.rare
            .get_or_insert_with(|| Box::new(ElementRareData::default()))
    }

    #[inline]
    #[must_use]
    pub fn shadow_root(&self) -> Option<NodeId> {
        self.rare.as_deref().and_then(|rare| rare.shadow_root)
    }

    #[inline]
    #[must_use]
    pub fn user_agent_part(&self) -> Option<UserAgentPart> {
        self.rare.as_deref().and_then(|rare| rare.user_agent_part)
    }

    pub fn set_user_agent_part(&mut self, part: UserAgentPart) {
        self.ensure_rare().user_agent_part = Some(part);
    }

    pub fn set_shadow_root(&mut self, shadow_root: Option<NodeId>) {
        if shadow_root.is_some() || self.rare.is_some() {
            self.ensure_rare().shadow_root = shadow_root;
        }
    }

    #[inline]
    #[must_use]
    pub fn template_contents(&self) -> Option<NodeId> {
        self.rare.as_deref().and_then(|rare| rare.template_contents)
    }

    // https://dom.spec.whatwg.org/#concept-element-is-value
    #[inline]
    #[must_use]
    pub fn is_value(&self) -> Option<&Atom> {
        self.rare.as_deref().and_then(|rare| rare.is_value.as_ref())
    }

    // https://dom.spec.whatwg.org/#create-an-element-internal
    pub fn set_is_value(&mut self, is_value: Option<Atom>) {
        self.element_state.remove(ElementState::DEFINED);
        self.element_state
            .insert(initially_defined(&self.name, is_value.is_some()));
        if is_value.is_some() || self.rare.is_some() {
            self.ensure_rare().is_value = is_value;
        }
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-definition
    #[must_use]
    pub fn may_have_custom_element_definition(&self) -> bool {
        self.name.ns == ns!(html)
            && (is_valid_custom_element_name(&self.name.local) || self.is_value().is_some())
    }

    pub fn set_template_contents(&mut self, contents: Option<NodeId>) {
        if contents.is_some() || self.rare.is_some() {
            self.ensure_rare().template_contents = contents;
        }
    }

    #[inline]
    #[must_use]
    pub fn custom_element(&self) -> Option<&CustomElementState> {
        self.rare
            .as_deref()
            .and_then(|rare| rare.custom_element.as_ref())
    }

    pub fn custom_element_mut(&mut self) -> Option<&mut CustomElementState> {
        self.rare
            .as_deref_mut()
            .and_then(|rare| rare.custom_element.as_mut())
    }

    pub fn ensure_custom_element(&mut self) -> &mut CustomElementState {
        self.ensure_rare()
            .custom_element
            .get_or_insert_with(CustomElementState::default)
    }

    pub fn set_custom_element(&mut self, custom: Option<CustomElementState>) {
        if custom.is_some() || self.rare.is_some() {
            self.ensure_rare().custom_element = custom;
        }
    }

    #[inline]
    #[must_use]
    pub fn custom_element_registry(&self) -> CustomElementRegistry {
        self.rare
            .as_deref()
            .map_or(CustomElementRegistry::Global, |rare| {
                rare.custom_element_registry
            })
    }

    pub fn set_custom_element_registry(&mut self, registry: CustomElementRegistry) {
        if registry != CustomElementRegistry::Global || self.rare.is_some() {
            self.ensure_rare().custom_element_registry = registry;
        }
    }

    #[inline]
    #[must_use]
    pub fn form_state(&self) -> Option<&FormControlState> {
        self.rare.as_deref().map(|rare| &rare.form_state)
    }

    pub fn form_state_mut(&mut self) -> &mut FormControlState {
        &mut self.ensure_rare().form_state
    }

    #[must_use]
    pub fn attrs(&self) -> &[Attribute] {
        &self.attrs
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers pass local_name!(...) atoms by value"
    )]
    pub fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        // https://dom.spec.whatwg.org/#concept-attribute-list
        let attr = self
            .attrs
            .iter()
            .find(|attr| attr.name.ns == markup5ever::ns!() && name == attr.name.local)?;
        Some(attr.value.as_lossy_str())
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
    pub fn cors_setting(&self) -> Option<crate::request::CorsSetting> {
        self.attr(local_name!("crossorigin"))
            .map(crate::request::CorsSetting::parse)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
    pub fn referrer_policy(&self) -> Option<crate::request::ReferrerPolicy> {
        self.attr(local_name!("referrerpolicy"))
            .and_then(crate::request::ReferrerPolicy::parse)
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers pass local_name!(...) atoms by value"
    )]
    pub fn attr_parsed<T: FromStr>(&self, name: impl PartialEq<LocalName>) -> Option<T> {
        let attr = self.attrs.iter().find(|attr| name == attr.name.local)?;
        attr.value.as_lossy_str().parse::<T>().ok()
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers pass local_name!(...) atoms by value"
    )]
    pub fn has_attr(&self, name: impl PartialEq<LocalName>) -> bool {
        self.attrs
            .iter()
            .any(|attr| attr.name.ns == markup5ever::ns!() && name == attr.name.local)
    }

    #[must_use]
    pub fn svg_href(&self) -> Option<&str> {
        let href = |name: ExpandedName<'_>| {
            self.attrs
                .iter()
                .find(|attr| attr.name.expanded() == name)
                .map(|attr| attr.value.as_lossy_str())
        };
        href(nsname!("href")).or_else(|| href(nsname!(xlink:"href")))
    }

    pub fn flush_required_state(&mut self) {
        if self.name.ns != ns!(html)
            || !crate::matches_tag!(&self.name.local, "input" | "select" | "textarea")
        {
            return;
        }

        let mut required = self.attrs.get(&crate::qual_name!("required")).is_some();
        if required
            && self.name.local == local_name!("input")
            && let Some(ty) = self.attrs.get(&crate::qual_name!("type"))
        {
            required = ![
                "hidden", "range", "color", "submit", "image", "reset", "button",
            ]
            .iter()
            .any(|name| ty.value.as_lossy_str().eq_ignore_ascii_case(name));
        }

        self.element_state.set(ElementState::REQUIRED, required);
        self.element_state.set(ElementState::OPTIONAL_, !required);
    }

    #[must_use]
    pub fn can_be_disabled(&self) -> bool {
        // https://html.spec.whatwg.org/multipage/semantics-other.html#selector-disabled
        self.name.ns == ns!(html)
            && (self.is_form_associated_custom()
                || local_names!(
                    "button", "input", "select", "textarea", "optgroup", "option", "fieldset"
                )
                .contains(&self.name.local))
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
    #[must_use]
    pub fn is_form_associated_custom(&self) -> bool {
        self.custom_element()
            .is_some_and(|custom| custom.form_associated)
    }

    #[must_use]
    pub fn is_link(&self) -> bool {
        (self.name.local == local_name!("a") || self.name.local == local_name!("area"))
            && self.has_attr(local_name!("href"))
    }

    // https://html.spec.whatwg.org/multipage/input.html#attr-input-required
    fn supports_required(&self) -> bool {
        match self.name.local.as_ref() {
            "select" | "textarea" => true,
            "input" => !matches!(
                self.input_type_keyword().as_str(),
                "hidden" | "range" | "color" | "button" | "submit" | "reset" | "image"
            ),
            _ => false,
        }
    }

    // https://html.spec.whatwg.org/multipage/semantics-other.html#selector-read-write
    fn supports_readonly(&self) -> bool {
        match self.name.local.as_ref() {
            "textarea" => true,
            "input" => matches!(
                self.input_type_keyword().as_str(),
                "text"
                    | "search"
                    | "url"
                    | "tel"
                    | "email"
                    | "password"
                    | "date"
                    | "month"
                    | "week"
                    | "time"
                    | "datetime-local"
                    | "number"
            ),
            _ => false,
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#attr-input-type
    #[must_use]
    pub fn input_type_keyword(&self) -> String {
        self.attr(local_name!("type"))
            .unwrap_or("text")
            .trim()
            .to_ascii_lowercase()
    }

    // https://html.spec.whatwg.org/multipage/input.html#attr-input-type
    #[must_use]
    pub fn is_input_of_type(&self, keywords: &[&str]) -> bool {
        self.name.local == local_name!("input")
            && keywords.contains(&self.input_type_keyword().as_str())
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#editing-host
    fn is_editing_host(&self) -> bool {
        self.attr(local_name!("contenteditable"))
            .is_some_and(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "" | "true" | "plaintext-only"
                )
            })
    }

    /// <https://html.spec.whatwg.org/multipage/semantics-other.html#selector-required>
    /// <https://html.spec.whatwg.org/multipage/semantics-other.html#selector-read-write>
    pub fn sync_form_selector_state(&mut self) {
        let required_applies = self.supports_required();
        let required = required_applies && self.has_attr(local_name!("required"));
        self.element_state.set(ElementState::REQUIRED, required);
        self.element_state
            .set(ElementState::OPTIONAL_, required_applies && !required);
        // https://html.spec.whatwg.org/multipage/semantics-other.html#selector-read-write
        let mutable = !self.element_state.contains(ElementState::DISABLED)
            && !self.has_attr(local_name!("readonly"));
        let read_write = (self.supports_readonly() && mutable) || self.is_editing_host();
        self.element_state.set(ElementState::READWRITE, read_write);
        self.element_state.set(ElementState::READONLY, !read_write);
    }

    /// <https://drafts.csswg.org/selectors/#placeholder-shown-pseudo>
    /// <https://html.spec.whatwg.org/multipage/input.html#the-placeholder-attribute>
    /// <https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-value>
    pub fn sync_placeholder_shown(&mut self, fallback_value_empty: bool) {
        let shown = self.placeholder_is_shown(fallback_value_empty);
        self.element_state
            .set(ElementState::PLACEHOLDER_SHOWN, shown);
    }

    fn placeholder_is_shown(&self, fallback_value_empty: bool) -> bool {
        let placeholder = self.attr(local_name!("placeholder")).unwrap_or("");
        if placeholder.is_empty() {
            return false;
        }
        let state = self.form_state();
        let empty = match self.name.local.as_ref() {
            "textarea" if state.is_some_and(FormControlState::dirty_value) => {
                state.is_none_or(|s| s.value().is_empty())
            }
            "textarea" => fallback_value_empty,
            "input" => state.is_none_or(|s| s.value().is_empty()),
            _ => return false,
        };
        match self.name.local.as_ref() {
            "textarea" => empty,
            "input" => self.is_text_field() && empty,
            _ => false,
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked
    pub fn checkedness(&self) -> bool {
        self.form_state().is_some_and(FormControlState::checkedness)
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness
    pub fn selectedness(&self) -> bool {
        self.form_state()
            .is_some_and(FormControlState::selectedness)
    }

    // https://html.spec.whatwg.org/multipage/input.html#attr-input-type
    fn checkedness_applies(&self) -> bool {
        self.name.local == local_name!("input")
            && self.attr(local_name!("type")).is_some_and(|kind| {
                kind.eq_ignore_ascii_case("checkbox") || kind.eq_ignore_ascii_case("radio")
            })
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
    pub fn store_value(&mut self, value: String, dirtiness: Dirtiness) {
        let empty = value.is_empty();
        let state = self.form_state_mut();
        state.value = value;
        dirtiness.apply(&mut state.dirty_value);
        self.sync_placeholder_shown(empty);
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty
    pub fn store_checkedness(&mut self, checked: bool, dirtiness: Dirtiness) {
        let state = self.form_state_mut();
        state.checkedness = checked;
        dirtiness.apply(&mut state.dirty_checkedness);
        self.sync_checked_state();
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-dirtiness
    pub fn store_selectedness(&mut self, selected: bool, dirtiness: Dirtiness) {
        let state = self.form_state_mut();
        state.selectedness = selected;
        dirtiness.apply(&mut state.dirty_selectedness);
        self.sync_checked_state();
    }

    // https://html.spec.whatwg.org/multipage/input.html#dom-input-indeterminate
    pub fn store_indeterminate(&mut self, indeterminate: bool) {
        if indeterminate || self.rare.is_some() {
            self.form_state_mut().indeterminate = indeterminate;
        }
        self.element_state
            .set(ElementState::INDETERMINATE, indeterminate);
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
    /// <https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-form-reset-control>).
    fn seed_from_attributes(&mut self) {
        if let Some(rare) = self.rare.as_deref_mut() {
            rare.form_state = FormControlState::default();
        }
        if self.name.local == local_name!("input") {
            let value = self.attr(local_name!("value")).map(str::to_owned);
            let checked = self.has_attr(local_name!("checked"));
            if value.is_some() || checked {
                let state = self.form_state_mut();
                if let Some(value) = value {
                    state.value = value;
                }
                state.checkedness = checked;
            }
        } else if self.name.local == local_name!("option") && self.has_attr(local_name!("selected"))
        {
            self.form_state_mut().selectedness = true;
        }
        self.sync_checked_state();
    }

    // https://drafts.csswg.org/selectors/#checked-pseudo
    /// <https://html.spec.whatwg.org/multipage/input.html#attr-input-type>).
    pub fn sync_checked_state(&mut self) {
        let checked = match self.name.local.as_ref() {
            "input" => self.checkedness_applies() && self.checkedness(),
            "option" => self.selectedness(),
            _ => false,
        };
        self.element_state.set(ElementState::CHECKED, checked);
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner
    pub fn reset_control_state(&mut self, textarea_text_empty: bool) {
        self.seed_from_attributes();
        self.element_state.set(ElementState::INDETERMINATE, false);
        self.sync_placeholder_shown(textarea_text_empty);
    }

    // https://html.spec.whatwg.org/multipage/input.html#input-element-cloning-steps
    pub fn adopt_cloned_state(&mut self, state: FormControlState) {
        let indeterminate = state.indeterminate();
        if !state.is_default() || self.rare.is_some() {
            *self.form_state_mut() = state;
        }
        self.sync_checked_state();
        self.element_state
            .set(ElementState::INDETERMINATE, indeterminate);
    }

    /// <https://html.spec.whatwg.org/multipage/input.html#attr-input-type>
    #[must_use]
    pub fn is_text_field(&self) -> bool {
        self.name.local == local_name!("input")
            && !matches!(
                self.input_type_keyword().as_str(),
                "hidden"
                    | "checkbox"
                    | "radio"
                    | "file"
                    | "submit"
                    | "image"
                    | "reset"
                    | "button"
                    | "color"
                    | "range"
                    | "date"
                    | "month"
                    | "week"
                    | "time"
                    | "datetime-local"
            )
    }

    pub fn flush_link_state(&mut self) {
        self.element_state
            .remove(ElementState::VISITED_OR_UNVISITED);
        if self.is_link() {
            self.element_state.insert(ElementState::UNVISITED);
        }
    }

    pub fn flush_open_state(&mut self) {
        let is_open = matches!(
            self.name.local,
            local_name!("details") | local_name!("dialog")
        ) && self.has_attr(local_name!("open"));
        self.element_state.set(ElementState::OPEN, is_open);
    }

    #[must_use]
    pub fn is_html_img(&self) -> bool {
        self.name.expanded() == nsname!(html:"img")
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#embedded-content-rendering-rules
    #[must_use]
    pub fn represents_object_image(&self) -> bool {
        self.name.expanded() == nsname!(html:"object")
            && matches!(self.special_data, SpecialElementData::ObjectImage)
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#replaced-elements
    #[must_use]
    pub fn is_replaced(&self) -> bool {
        self.represents_object_image()
            || matches!(
                self.name.local,
                local_name!("img")
                    | local_name!("svg")
                    | local_name!("canvas")
                    | local_name!("video")
                    | local_name!("embed")
                    | local_name!("iframe")
            )
    }

    // https://drafts.csswg.org/css-display-4/#atomic-inline
    // https://html.spec.whatwg.org/multipage/rendering.html#form-controls
    #[must_use]
    pub fn is_atomic(&self) -> bool {
        self.is_replaced()
            || matches!(
                self.name.local,
                local_name!("input")
                    | local_name!("textarea")
                    | local_name!("button")
                    | local_name!("select")
            )
    }

    #[must_use]
    pub fn canvas_data(&self) -> Option<&CanvasData> {
        match &self.special_data {
            SpecialElementData::Canvas(data) => Some(data),
            _ => None,
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked
    #[must_use]
    pub fn checkbox_input_checked(&self) -> Option<bool> {
        matches!(self.special_data, SpecialElementData::CheckboxInput).then(|| self.checkedness())
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
    #[must_use]
    pub fn is_drop_down_box(&self) -> bool {
        // https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-size
        let display_size = self
            .attr(local_name!("size"))
            .and_then(|size| size.trim().parse::<u32>().ok())
            .unwrap_or(1);
        self.name.local == local_name!("select")
            && !self.has_attr(local_name!("multiple"))
            && display_size <= 1
    }

    // https://html.spec.whatwg.org/multipage/input.html#range-state-(type=range
    #[must_use]
    pub fn range_input_position(&self) -> Option<f64> {
        if self.name.local != local_name!("input") || self.input_type_keyword() != "range" {
            return None;
        }
        let number = |text: &str| {
            text.trim()
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
        };
        let minimum = self
            .attr(local_name!("min"))
            .and_then(number)
            .unwrap_or(0.0);
        let maximum = self
            .attr(local_name!("max"))
            .and_then(number)
            .unwrap_or(100.0);
        if maximum <= minimum {
            return Some(0.0);
        }
        let value = self
            .form_state()
            .and_then(|state| number(state.value()))
            .unwrap_or(minimum + (maximum - minimum) / 2.0);
        Some(((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0))
    }

    pub fn flush_is_focussable(&mut self) {
        // https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
        let disabled = self.element_state.contains(ElementState::DISABLED);
        let tabindex: Option<i32> = self.attr_parsed(local_name!("tabindex"));

        self.is_focussable = !disabled
            && match tabindex {
                Some(index) => index >= 0,
                None => {
                    if [local_name!("a"), local_name!("area")].contains(&self.name.local) {
                        self.attr(local_name!("href")).is_some()
                    } else {
                        const DEFAULT_FOCUSSABLE_ELEMENTS: [LocalName; 7] = [
                            local_name!("button"),
                            local_name!("input"),
                            local_name!("select"),
                            local_name!("textarea"),
                            local_name!("frame"),
                            local_name!("iframe"),
                            local_name!("summary"),
                        ];
                        DEFAULT_FOCUSSABLE_ELEMENTS.contains(&self.name.local)
                    }
                }
            };
    }

    #[must_use]
    pub fn is_button(&self) -> bool {
        self.name.local == local_name!("button") || self.is_button_input()
    }

    #[must_use]
    pub fn is_button_input(&self) -> bool {
        self.name.local == local_name!("input")
            && (matches!(self.attr(local_name!("type")), Some("button" | "submit"))
                || self.is_reset_button())
    }

    #[must_use]
    pub fn is_submit_button(&self) -> bool {
        match self.name.local {
            local_name!("button") => match self.attr(local_name!("type")) {
                Some(ty) => ty == "submit",
                None => {
                    !self.has_attr(LocalName::from("command"))
                        && !self.has_attr(LocalName::from("commandfor"))
                }
            },
            local_name!("input") => self.attr(local_name!("type")).is_some_and(|ty| {
                ty.eq_ignore_ascii_case("submit") || ty.eq_ignore_ascii_case("image")
            }),
            _ => false,
        }
    }

    #[must_use]
    pub fn is_reset_button(&self) -> bool {
        matches!(
            self.name.local,
            local_name!("button") | local_name!("input")
        ) && self
            .attr(local_name!("type"))
            .is_some_and(|ty| ty.eq_ignore_ascii_case("reset"))
    }
}

#[derive(Debug, Clone)]
pub struct CanvasData {
    pub custom_paint_source_id: u64,
}

impl std::fmt::Debug for SpecialElementData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpecialElementData::ObjectImage => f.write_str("NodeSpecificData::ObjectImage"),
            SpecialElementData::Canvas(_) => f.write_str("NodeSpecificData::Canvas"),
            SpecialElementData::CheckboxInput => f.write_str("NodeSpecificData::CheckboxInput"),
            SpecialElementData::Slot(_) => f.write_str("NodeSpecificData::Slot"),
            SpecialElementData::None => f.write_str("NodeSpecificData::None"),
        }
    }
}
