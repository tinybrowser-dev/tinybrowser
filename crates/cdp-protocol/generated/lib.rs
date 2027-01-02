// https://chromedevtools.github.io/devtools-protocol/tot/

#[rustfmt::skip]
pub mod accessibility {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {}

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree>
    #[derive(Clone)]
    pub struct GetFullAxTreeParams {
        pub depth: Option<i64>,
        pub frame_id: Option<super::page::FrameId>,
    }

    impl crate::FromValue for GetFullAxTreeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                depth: crate::opt_parse(map, "depth")?,
                frame_id: crate::opt_parse(map, "frameId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree>
    #[derive(Clone)]
    pub struct GetFullAxTreeResult {
        pub nodes: Vec<AxNode>,
    }

    impl crate::ToValue for GetFullAxTreeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodes", &self.nodes);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXNode>
    #[derive(Clone)]
    pub struct AxNode {
        pub node_id: AxNodeId,
        pub ignored: bool,
        pub ignored_reasons: Option<Vec<AxProperty>>,
        pub role: Option<AxValue>,
        pub chrome_role: Option<AxValue>,
        pub name: Option<AxValue>,
        pub description: Option<AxValue>,
        pub value: Option<AxValue>,
        pub properties: Option<Vec<AxProperty>>,
        pub parent_id: Option<AxNodeId>,
        pub child_ids: Option<Vec<AxNodeId>>,
        pub backend_dom_node_id: Option<super::dom::BackendNodeId>,
        pub frame_id: Option<super::page::FrameId>,
    }

    impl crate::ToValue for AxNode {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodeId", &self.node_id);
            crate::put_val(&mut map, "ignored", &self.ignored);
            crate::put_opt(&mut map, "ignoredReasons", self.ignored_reasons.as_ref());
            crate::put_opt(&mut map, "role", self.role.as_ref());
            crate::put_opt(&mut map, "chromeRole", self.chrome_role.as_ref());
            crate::put_opt(&mut map, "name", self.name.as_ref());
            crate::put_opt(&mut map, "description", self.description.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "properties", self.properties.as_ref());
            crate::put_opt(&mut map, "parentId", self.parent_id.as_ref());
            crate::put_opt(&mut map, "childIds", self.child_ids.as_ref());
            crate::put_opt(&mut map, "backendDOMNodeId", self.backend_dom_node_id.as_ref());
            crate::put_opt(&mut map, "frameId", self.frame_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXNodeId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct AxNodeId(pub String);

    impl crate::ToValue for AxNodeId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXProperty>
    #[derive(Clone)]
    pub struct AxProperty {
        pub name: AxPropertyName,
        pub value: AxValue,
    }

    impl crate::ToValue for AxProperty {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXPropertyName>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AxPropertyName {
        Actions,
        Busy,
        Disabled,
        Editable,
        Focusable,
        Focused,
        Hidden,
        HiddenRoot,
        Invalid,
        Keyshortcuts,
        Settable,
        Roledescription,
        Live,
        Atomic,
        Relevant,
        Root,
        Autocomplete,
        HasPopup,
        Level,
        Multiselectable,
        Orientation,
        Multiline,
        Readonly,
        Required,
        Valuemin,
        Valuemax,
        Valuetext,
        Checked,
        Expanded,
        Modal,
        Pressed,
        Selected,
        Activedescendant,
        Controls,
        Describedby,
        Details,
        Errormessage,
        Flowto,
        Labelledby,
        Owns,
        Url,
        ActiveFullscreenElement,
        ActiveModalDialog,
        ActiveAriaModalDialog,
        AriaHiddenElement,
        AriaHiddenSubtree,
        EmptyAlt,
        EmptyText,
        InertElement,
        InertSubtree,
        LabelContainer,
        LabelFor,
        NotRendered,
        NotVisible,
        PresentationalRole,
        ProbablyPresentational,
        InactiveCarouselTabContent,
        Uninteresting,
    }

    impl crate::FromValue for AxPropertyName {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "actions" => Ok(Self::Actions),
                "busy" => Ok(Self::Busy),
                "disabled" => Ok(Self::Disabled),
                "editable" => Ok(Self::Editable),
                "focusable" => Ok(Self::Focusable),
                "focused" => Ok(Self::Focused),
                "hidden" => Ok(Self::Hidden),
                "hiddenRoot" => Ok(Self::HiddenRoot),
                "invalid" => Ok(Self::Invalid),
                "keyshortcuts" => Ok(Self::Keyshortcuts),
                "settable" => Ok(Self::Settable),
                "roledescription" => Ok(Self::Roledescription),
                "live" => Ok(Self::Live),
                "atomic" => Ok(Self::Atomic),
                "relevant" => Ok(Self::Relevant),
                "root" => Ok(Self::Root),
                "autocomplete" => Ok(Self::Autocomplete),
                "hasPopup" => Ok(Self::HasPopup),
                "level" => Ok(Self::Level),
                "multiselectable" => Ok(Self::Multiselectable),
                "orientation" => Ok(Self::Orientation),
                "multiline" => Ok(Self::Multiline),
                "readonly" => Ok(Self::Readonly),
                "required" => Ok(Self::Required),
                "valuemin" => Ok(Self::Valuemin),
                "valuemax" => Ok(Self::Valuemax),
                "valuetext" => Ok(Self::Valuetext),
                "checked" => Ok(Self::Checked),
                "expanded" => Ok(Self::Expanded),
                "modal" => Ok(Self::Modal),
                "pressed" => Ok(Self::Pressed),
                "selected" => Ok(Self::Selected),
                "activedescendant" => Ok(Self::Activedescendant),
                "controls" => Ok(Self::Controls),
                "describedby" => Ok(Self::Describedby),
                "details" => Ok(Self::Details),
                "errormessage" => Ok(Self::Errormessage),
                "flowto" => Ok(Self::Flowto),
                "labelledby" => Ok(Self::Labelledby),
                "owns" => Ok(Self::Owns),
                "url" => Ok(Self::Url),
                "activeFullscreenElement" => Ok(Self::ActiveFullscreenElement),
                "activeModalDialog" => Ok(Self::ActiveModalDialog),
                "activeAriaModalDialog" => Ok(Self::ActiveAriaModalDialog),
                "ariaHiddenElement" => Ok(Self::AriaHiddenElement),
                "ariaHiddenSubtree" => Ok(Self::AriaHiddenSubtree),
                "emptyAlt" => Ok(Self::EmptyAlt),
                "emptyText" => Ok(Self::EmptyText),
                "inertElement" => Ok(Self::InertElement),
                "inertSubtree" => Ok(Self::InertSubtree),
                "labelContainer" => Ok(Self::LabelContainer),
                "labelFor" => Ok(Self::LabelFor),
                "notRendered" => Ok(Self::NotRendered),
                "notVisible" => Ok(Self::NotVisible),
                "presentationalRole" => Ok(Self::PresentationalRole),
                "probablyPresentational" => Ok(Self::ProbablyPresentational),
                "inactiveCarouselTabContent" => Ok(Self::InactiveCarouselTabContent),
                "uninteresting" => Ok(Self::Uninteresting),
                _ => Err(crate::err("invalid AxPropertyName")),
            }
        }
    }

    impl crate::ToValue for AxPropertyName {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Actions => "actions",
                Self::Busy => "busy",
                Self::Disabled => "disabled",
                Self::Editable => "editable",
                Self::Focusable => "focusable",
                Self::Focused => "focused",
                Self::Hidden => "hidden",
                Self::HiddenRoot => "hiddenRoot",
                Self::Invalid => "invalid",
                Self::Keyshortcuts => "keyshortcuts",
                Self::Settable => "settable",
                Self::Roledescription => "roledescription",
                Self::Live => "live",
                Self::Atomic => "atomic",
                Self::Relevant => "relevant",
                Self::Root => "root",
                Self::Autocomplete => "autocomplete",
                Self::HasPopup => "hasPopup",
                Self::Level => "level",
                Self::Multiselectable => "multiselectable",
                Self::Orientation => "orientation",
                Self::Multiline => "multiline",
                Self::Readonly => "readonly",
                Self::Required => "required",
                Self::Valuemin => "valuemin",
                Self::Valuemax => "valuemax",
                Self::Valuetext => "valuetext",
                Self::Checked => "checked",
                Self::Expanded => "expanded",
                Self::Modal => "modal",
                Self::Pressed => "pressed",
                Self::Selected => "selected",
                Self::Activedescendant => "activedescendant",
                Self::Controls => "controls",
                Self::Describedby => "describedby",
                Self::Details => "details",
                Self::Errormessage => "errormessage",
                Self::Flowto => "flowto",
                Self::Labelledby => "labelledby",
                Self::Owns => "owns",
                Self::Url => "url",
                Self::ActiveFullscreenElement => "activeFullscreenElement",
                Self::ActiveModalDialog => "activeModalDialog",
                Self::ActiveAriaModalDialog => "activeAriaModalDialog",
                Self::AriaHiddenElement => "ariaHiddenElement",
                Self::AriaHiddenSubtree => "ariaHiddenSubtree",
                Self::EmptyAlt => "emptyAlt",
                Self::EmptyText => "emptyText",
                Self::InertElement => "inertElement",
                Self::InertSubtree => "inertSubtree",
                Self::LabelContainer => "labelContainer",
                Self::LabelFor => "labelFor",
                Self::NotRendered => "notRendered",
                Self::NotVisible => "notVisible",
                Self::PresentationalRole => "presentationalRole",
                Self::ProbablyPresentational => "probablyPresentational",
                Self::InactiveCarouselTabContent => "inactiveCarouselTabContent",
                Self::Uninteresting => "uninteresting",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXValue>
    #[derive(Clone)]
    pub struct AxValue {
        pub r#type: AxValueType,
        pub value: Option<serde_json::Value>,
        pub related_nodes: Option<Vec<AxRelatedNode>>,
        pub sources: Option<Vec<AxValueSource>>,
    }

    impl crate::ToValue for AxValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "relatedNodes", self.related_nodes.as_ref());
            crate::put_opt(&mut map, "sources", self.sources.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXValueType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AxValueType {
        Boolean,
        Tristate,
        BooleanOrUndefined,
        Idref,
        IdrefList,
        Integer,
        Node,
        NodeList,
        Number,
        String,
        ComputedString,
        Token,
        TokenList,
        DomRelation,
        Role,
        InternalRole,
        ValueUndefined,
    }

    impl crate::ToValue for AxValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Boolean => "boolean",
                Self::Tristate => "tristate",
                Self::BooleanOrUndefined => "booleanOrUndefined",
                Self::Idref => "idref",
                Self::IdrefList => "idrefList",
                Self::Integer => "integer",
                Self::Node => "node",
                Self::NodeList => "nodeList",
                Self::Number => "number",
                Self::String => "string",
                Self::ComputedString => "computedString",
                Self::Token => "token",
                Self::TokenList => "tokenList",
                Self::DomRelation => "domRelation",
                Self::Role => "role",
                Self::InternalRole => "internalRole",
                Self::ValueUndefined => "valueUndefined",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXRelatedNode>
    #[derive(Clone)]
    pub struct AxRelatedNode {
        pub backend_dom_node_id: super::dom::BackendNodeId,
        pub idref: Option<String>,
        pub text: Option<String>,
    }

    impl crate::ToValue for AxRelatedNode {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "backendDOMNodeId", &self.backend_dom_node_id);
            crate::put_opt(&mut map, "idref", self.idref.as_ref());
            crate::put_opt(&mut map, "text", self.text.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXValueSource>
    #[derive(Clone)]
    pub struct AxValueSource {
        pub r#type: AxValueSourceType,
        pub value: Option<AxValue>,
        pub attribute: Option<String>,
        pub attribute_value: Option<AxValue>,
        pub superseded: Option<bool>,
        pub native_source: Option<AxValueNativeSourceType>,
        pub native_source_value: Option<AxValue>,
        pub invalid: Option<bool>,
        pub invalid_reason: Option<String>,
    }

    impl crate::ToValue for AxValueSource {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "attribute", self.attribute.as_ref());
            crate::put_opt(&mut map, "attributeValue", self.attribute_value.as_ref());
            crate::put_opt(&mut map, "superseded", self.superseded.as_ref());
            crate::put_opt(&mut map, "nativeSource", self.native_source.as_ref());
            crate::put_opt(&mut map, "nativeSourceValue", self.native_source_value.as_ref());
            crate::put_opt(&mut map, "invalid", self.invalid.as_ref());
            crate::put_opt(&mut map, "invalidReason", self.invalid_reason.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXValueSourceType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AxValueSourceType {
        Attribute,
        Implicit,
        Style,
        Contents,
        Placeholder,
        RelatedElement,
    }

    impl crate::ToValue for AxValueSourceType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Attribute => "attribute",
                Self::Implicit => "implicit",
                Self::Style => "style",
                Self::Contents => "contents",
                Self::Placeholder => "placeholder",
                Self::RelatedElement => "relatedElement",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXValueNativeSourceType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AxValueNativeSourceType {
        Description,
        Figcaption,
        Label,
        Labelfor,
        Labelwrapped,
        Legend,
        Rubyannotation,
        Tablecaption,
        Title,
        Other,
    }

    impl crate::ToValue for AxValueNativeSourceType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Description => "description",
                Self::Figcaption => "figcaption",
                Self::Label => "label",
                Self::Labelfor => "labelfor",
                Self::Labelwrapped => "labelwrapped",
                Self::Legend => "legend",
                Self::Rubyannotation => "rubyannotation",
                Self::Tablecaption => "tablecaption",
                Self::Title => "title",
                Self::Other => "other",
            })
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree>
        GetFullAxTree(GetFullAxTreeParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "getFullAXTree" => params_of(params).map(Self::GetFullAxTree),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod browser {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload>
    #[derive(Clone)]
    pub struct CancelDownloadParams {
        pub guid: String,
        pub browser_context_id: Option<BrowserContextId>,
    }

    impl crate::FromValue for CancelDownloadParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                guid: crate::req_parse(map, "guid")?,
                browser_context_id: crate::opt_parse(map, "browserContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#type-BrowserContextID>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct BrowserContextId(pub String);

    impl crate::FromValue for BrowserContextId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for BrowserContextId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload>
    #[derive(Clone)]
    pub struct CancelDownloadResult {}

    impl crate::ToValue for CancelDownloadResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close>
    #[derive(Clone)]
    pub struct CloseParams {}

    impl crate::FromValue for CloseParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close>
    #[derive(Clone)]
    pub struct CloseResult {}

    impl crate::ToValue for CloseResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-getVersion>
    #[derive(Clone)]
    pub struct GetVersionParams {}

    impl crate::FromValue for GetVersionParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-getVersion>
    #[derive(Clone)]
    pub struct GetVersionResult {
        pub protocol_version: String,
        pub product: String,
        pub revision: String,
        pub user_agent: String,
        pub js_version: String,
    }

    impl crate::ToValue for GetVersionResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "protocolVersion", &self.protocol_version);
            crate::put_val(&mut map, "product", &self.product);
            crate::put_val(&mut map, "revision", &self.revision);
            crate::put_val(&mut map, "userAgent", &self.user_agent);
            crate::put_val(&mut map, "jsVersion", &self.js_version);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior>
    #[derive(Clone)]
    pub struct SetDownloadBehaviorParams {
        pub behavior: SetDownloadBehaviorBehavior,
        pub browser_context_id: Option<BrowserContextId>,
        pub download_path: Option<String>,
        pub events_enabled: Option<bool>,
    }

    impl crate::FromValue for SetDownloadBehaviorParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                behavior: crate::req_parse(map, "behavior")?,
                browser_context_id: crate::opt_parse(map, "browserContextId")?,
                download_path: crate::opt_parse(map, "downloadPath")?,
                events_enabled: crate::opt_parse(map, "eventsEnabled")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetDownloadBehaviorBehavior {
        Deny,
        Allow,
        AllowAndName,
        Default,
    }

    impl crate::FromValue for SetDownloadBehaviorBehavior {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "deny" => Ok(Self::Deny),
                "allow" => Ok(Self::Allow),
                "allowAndName" => Ok(Self::AllowAndName),
                "default" => Ok(Self::Default),
                _ => Err(crate::err("invalid SetDownloadBehaviorBehavior")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior>
    #[derive(Clone)]
    pub struct SetDownloadBehaviorResult {}

    impl crate::ToValue for SetDownloadBehaviorResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadProgress>
    #[derive(Clone)]
    pub struct DownloadProgressEvent {
        pub guid: String,
        pub total_bytes: f64,
        pub received_bytes: f64,
        pub state: DownloadProgressState,
        pub file_path: Option<String>,
    }

    impl crate::ToValue for DownloadProgressEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "guid", &self.guid);
            crate::put_val(&mut map, "totalBytes", &self.total_bytes);
            crate::put_val(&mut map, "receivedBytes", &self.received_bytes);
            crate::put_val(&mut map, "state", &self.state);
            crate::put_opt(&mut map, "filePath", self.file_path.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DownloadProgressState {
        InProgress,
        Completed,
        Canceled,
    }

    impl crate::ToValue for DownloadProgressState {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::InProgress => "inProgress",
                Self::Completed => "completed",
                Self::Canceled => "canceled",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadWillBegin>
    #[derive(Clone)]
    pub struct DownloadWillBeginEvent {
        pub frame_id: super::page::FrameId,
        pub guid: String,
        pub url: String,
        pub suggested_filename: String,
    }

    impl crate::ToValue for DownloadWillBeginEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "guid", &self.guid);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "suggestedFilename", &self.suggested_filename);
            serde_json::Value::Object(map)
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload>
        CancelDownload(CancelDownloadParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close>
        Close(CloseParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-getVersion>
        GetVersion(GetVersionParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior>
        SetDownloadBehavior(SetDownloadBehaviorParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "cancelDownload" => params_of(params).map(Self::CancelDownload),
                "close" => params_of(params).map(Self::Close),
                "getVersion" => params_of(params).map(Self::GetVersion),
                "setDownloadBehavior" => params_of(params).map(Self::SetDownloadBehavior),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod css {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {}

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-getComputedStyleForNode>
    #[derive(Clone)]
    pub struct GetComputedStyleForNodeParams {
        pub node_id: super::dom::NodeId,
    }

    impl crate::FromValue for GetComputedStyleForNodeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-getComputedStyleForNode>
    #[derive(Clone)]
    pub struct GetComputedStyleForNodeResult {
        pub computed_style: Vec<CssComputedStyleProperty>,
        pub extra_fields: ComputedStyleExtraFields,
    }

    impl crate::ToValue for GetComputedStyleForNodeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "computedStyle", &self.computed_style);
            crate::put_val(&mut map, "extraFields", &self.extra_fields);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#type-CSSComputedStyleProperty>
    #[derive(Clone)]
    pub struct CssComputedStyleProperty {
        pub name: String,
        pub value: String,
    }

    impl crate::ToValue for CssComputedStyleProperty {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#type-ComputedStyleExtraFields>
    #[derive(Clone)]
    pub struct ComputedStyleExtraFields {
        pub is_appearance_base: bool,
    }

    impl crate::ToValue for ComputedStyleExtraFields {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "isAppearanceBase", &self.is_appearance_base);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#event-styleSheetAdded>
    #[derive(Clone)]
    pub struct StyleSheetAddedEvent {
        pub header: CssStyleSheetHeader,
    }

    impl crate::ToValue for StyleSheetAddedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "header", &self.header);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#type-CSSStyleSheetHeader>
    #[derive(Clone)]
    pub struct CssStyleSheetHeader {
        pub style_sheet_id: super::dom::StyleSheetId,
        pub frame_id: super::page::FrameId,
        pub source_url: String,
        pub source_map_url: Option<String>,
        pub origin: StyleSheetOrigin,
        pub title: String,
        pub owner_node: Option<super::dom::BackendNodeId>,
        pub disabled: bool,
        pub has_source_url: Option<bool>,
        pub is_inline: bool,
        pub is_mutable: bool,
        pub is_constructed: bool,
        pub start_line: f64,
        pub start_column: f64,
        pub length: f64,
        pub end_line: f64,
        pub end_column: f64,
        pub loading_failed: Option<bool>,
    }

    impl crate::ToValue for CssStyleSheetHeader {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "styleSheetId", &self.style_sheet_id);
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "sourceURL", &self.source_url);
            crate::put_opt(&mut map, "sourceMapURL", self.source_map_url.as_ref());
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "title", &self.title);
            crate::put_opt(&mut map, "ownerNode", self.owner_node.as_ref());
            crate::put_val(&mut map, "disabled", &self.disabled);
            crate::put_opt(&mut map, "hasSourceURL", self.has_source_url.as_ref());
            crate::put_val(&mut map, "isInline", &self.is_inline);
            crate::put_val(&mut map, "isMutable", &self.is_mutable);
            crate::put_val(&mut map, "isConstructed", &self.is_constructed);
            crate::put_val(&mut map, "startLine", &self.start_line);
            crate::put_val(&mut map, "startColumn", &self.start_column);
            crate::put_val(&mut map, "length", &self.length);
            crate::put_val(&mut map, "endLine", &self.end_line);
            crate::put_val(&mut map, "endColumn", &self.end_column);
            crate::put_opt(&mut map, "loadingFailed", self.loading_failed.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#type-StyleSheetOrigin>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StyleSheetOrigin {
        Injected,
        UserAgent,
        Inspector,
        Regular,
    }

    impl crate::ToValue for StyleSheetOrigin {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Injected => "injected",
                Self::UserAgent => "user-agent",
                Self::Inspector => "inspector",
                Self::Regular => "regular",
            })
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-getComputedStyleForNode>
        GetComputedStyleForNode(GetComputedStyleForNodeParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "getComputedStyleForNode" => params_of(params).map(Self::GetComputedStyleForNode),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod dom {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-BackendNodeId>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct BackendNodeId(pub i64);

    impl crate::FromValue for BackendNodeId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for BackendNodeId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-NodeId>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct NodeId(pub i64);

    impl crate::FromValue for NodeId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for NodeId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-describeNode>
    #[derive(Clone)]
    pub struct DescribeNodeParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
        pub depth: Option<i64>,
        pub pierce: Option<bool>,
    }

    impl crate::FromValue for DescribeNodeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
                depth: crate::opt_parse(map, "depth")?,
                pierce: crate::opt_parse(map, "pierce")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-describeNode>
    #[derive(Clone)]
    pub struct DescribeNodeResult {
        pub node: Node,
    }

    impl crate::ToValue for DescribeNodeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "node", &self.node);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-Node>
    #[derive(Clone)]
    pub struct Node {
        pub node_id: NodeId,
        pub parent_id: Option<NodeId>,
        pub backend_node_id: BackendNodeId,
        pub node_type: i64,
        pub node_name: String,
        pub local_name: String,
        pub node_value: String,
        pub child_node_count: Option<i64>,
        pub children: Option<Vec<Node>>,
        pub attributes: Option<Vec<String>>,
        pub document_url: Option<String>,
        pub base_url: Option<String>,
        pub public_id: Option<String>,
        pub system_id: Option<String>,
        pub internal_subset: Option<String>,
        pub xml_version: Option<String>,
        pub name: Option<String>,
        pub value: Option<String>,
        pub pseudo_type: Option<PseudoType>,
        pub pseudo_identifier: Option<String>,
        pub shadow_root_type: Option<ShadowRootType>,
        pub frame_id: Option<super::page::FrameId>,
        pub content_document: Option<Box<Node>>,
        pub shadow_roots: Option<Vec<Node>>,
        pub template_content: Option<Box<Node>>,
        pub pseudo_elements: Option<Vec<Node>>,
        pub imported_document: Option<Box<Node>>,
        pub distributed_nodes: Option<Vec<BackendNode>>,
        pub is_svg: Option<bool>,
        pub compatibility_mode: Option<CompatibilityMode>,
        pub assigned_slot: Option<BackendNode>,
        pub is_scrollable: Option<bool>,
        pub affected_by_starting_styles: Option<bool>,
        pub adopted_style_sheets: Option<Vec<StyleSheetId>>,
        pub ad_provenance: Option<super::network::AdProvenance>,
    }

    impl crate::ToValue for Node {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodeId", &self.node_id);
            crate::put_opt(&mut map, "parentId", self.parent_id.as_ref());
            crate::put_val(&mut map, "backendNodeId", &self.backend_node_id);
            crate::put_val(&mut map, "nodeType", &self.node_type);
            crate::put_val(&mut map, "nodeName", &self.node_name);
            crate::put_val(&mut map, "localName", &self.local_name);
            crate::put_val(&mut map, "nodeValue", &self.node_value);
            crate::put_opt(&mut map, "childNodeCount", self.child_node_count.as_ref());
            crate::put_opt(&mut map, "children", self.children.as_ref());
            crate::put_opt(&mut map, "attributes", self.attributes.as_ref());
            crate::put_opt(&mut map, "documentURL", self.document_url.as_ref());
            crate::put_opt(&mut map, "baseURL", self.base_url.as_ref());
            crate::put_opt(&mut map, "publicId", self.public_id.as_ref());
            crate::put_opt(&mut map, "systemId", self.system_id.as_ref());
            crate::put_opt(&mut map, "internalSubset", self.internal_subset.as_ref());
            crate::put_opt(&mut map, "xmlVersion", self.xml_version.as_ref());
            crate::put_opt(&mut map, "name", self.name.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "pseudoType", self.pseudo_type.as_ref());
            crate::put_opt(&mut map, "pseudoIdentifier", self.pseudo_identifier.as_ref());
            crate::put_opt(&mut map, "shadowRootType", self.shadow_root_type.as_ref());
            crate::put_opt(&mut map, "frameId", self.frame_id.as_ref());
            crate::put_opt(&mut map, "contentDocument", self.content_document.as_ref());
            crate::put_opt(&mut map, "shadowRoots", self.shadow_roots.as_ref());
            crate::put_opt(&mut map, "templateContent", self.template_content.as_ref());
            crate::put_opt(&mut map, "pseudoElements", self.pseudo_elements.as_ref());
            crate::put_opt(&mut map, "importedDocument", self.imported_document.as_ref());
            crate::put_opt(&mut map, "distributedNodes", self.distributed_nodes.as_ref());
            crate::put_opt(&mut map, "isSVG", self.is_svg.as_ref());
            crate::put_opt(&mut map, "compatibilityMode", self.compatibility_mode.as_ref());
            crate::put_opt(&mut map, "assignedSlot", self.assigned_slot.as_ref());
            crate::put_opt(&mut map, "isScrollable", self.is_scrollable.as_ref());
            crate::put_opt(&mut map, "affectedByStartingStyles", self.affected_by_starting_styles.as_ref());
            crate::put_opt(&mut map, "adoptedStyleSheets", self.adopted_style_sheets.as_ref());
            crate::put_opt(&mut map, "adProvenance", self.ad_provenance.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-PseudoType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PseudoType {
        FirstLine,
        FirstLetter,
        Checkmark,
        Before,
        After,
        ExpandIcon,
        PickerIcon,
        InterestButton,
        Marker,
        Backdrop,
        Column,
        Selection,
        SearchText,
        TargetText,
        SpellingError,
        GrammarError,
        Highlight,
        FirstLineInherited,
        ScrollMarker,
        ScrollMarkerGroup,
        ScrollButton,
        Scrollbar,
        ScrollbarThumb,
        ScrollbarButton,
        ScrollbarTrack,
        ScrollbarTrackPiece,
        ScrollbarCorner,
        Resizer,
        InputListButton,
        ViewTransition,
        ViewTransitionGroup,
        ViewTransitionImagePair,
        ViewTransitionGroupChildren,
        ViewTransitionOld,
        ViewTransitionNew,
        Placeholder,
        FileSelectorButton,
        DetailsContent,
        Picker,
        SelectListbox,
        PermissionIcon,
        OverscrollAreaParent,
        Skeleton,
    }

    impl crate::ToValue for PseudoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::FirstLine => "first-line",
                Self::FirstLetter => "first-letter",
                Self::Checkmark => "checkmark",
                Self::Before => "before",
                Self::After => "after",
                Self::ExpandIcon => "expand-icon",
                Self::PickerIcon => "picker-icon",
                Self::InterestButton => "interest-button",
                Self::Marker => "marker",
                Self::Backdrop => "backdrop",
                Self::Column => "column",
                Self::Selection => "selection",
                Self::SearchText => "search-text",
                Self::TargetText => "target-text",
                Self::SpellingError => "spelling-error",
                Self::GrammarError => "grammar-error",
                Self::Highlight => "highlight",
                Self::FirstLineInherited => "first-line-inherited",
                Self::ScrollMarker => "scroll-marker",
                Self::ScrollMarkerGroup => "scroll-marker-group",
                Self::ScrollButton => "scroll-button",
                Self::Scrollbar => "scrollbar",
                Self::ScrollbarThumb => "scrollbar-thumb",
                Self::ScrollbarButton => "scrollbar-button",
                Self::ScrollbarTrack => "scrollbar-track",
                Self::ScrollbarTrackPiece => "scrollbar-track-piece",
                Self::ScrollbarCorner => "scrollbar-corner",
                Self::Resizer => "resizer",
                Self::InputListButton => "input-list-button",
                Self::ViewTransition => "view-transition",
                Self::ViewTransitionGroup => "view-transition-group",
                Self::ViewTransitionImagePair => "view-transition-image-pair",
                Self::ViewTransitionGroupChildren => "view-transition-group-children",
                Self::ViewTransitionOld => "view-transition-old",
                Self::ViewTransitionNew => "view-transition-new",
                Self::Placeholder => "placeholder",
                Self::FileSelectorButton => "file-selector-button",
                Self::DetailsContent => "details-content",
                Self::Picker => "picker",
                Self::SelectListbox => "select-listbox",
                Self::PermissionIcon => "permission-icon",
                Self::OverscrollAreaParent => "overscroll-area-parent",
                Self::Skeleton => "skeleton",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-ShadowRootType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ShadowRootType {
        UserAgent,
        Open,
        Closed,
    }

    impl crate::ToValue for ShadowRootType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::UserAgent => "user-agent",
                Self::Open => "open",
                Self::Closed => "closed",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-BackendNode>
    #[derive(Clone)]
    pub struct BackendNode {
        pub node_type: i64,
        pub node_name: String,
        pub backend_node_id: BackendNodeId,
    }

    impl crate::ToValue for BackendNode {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodeType", &self.node_type);
            crate::put_val(&mut map, "nodeName", &self.node_name);
            crate::put_val(&mut map, "backendNodeId", &self.backend_node_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-CompatibilityMode>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CompatibilityMode {
        QuirksMode,
        LimitedQuirksMode,
        NoQuirksMode,
    }

    impl crate::ToValue for CompatibilityMode {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::QuirksMode => "QuirksMode",
                Self::LimitedQuirksMode => "LimitedQuirksMode",
                Self::NoQuirksMode => "NoQuirksMode",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-StyleSheetId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct StyleSheetId(pub String);

    impl crate::ToValue for StyleSheetId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {
        pub include_whitespace: Option<EnableIncludeWhitespace>,
    }

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                include_whitespace: crate::opt_parse(map, "includeWhitespace")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum EnableIncludeWhitespace {
        None,
        All,
    }

    impl crate::FromValue for EnableIncludeWhitespace {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "all" => Ok(Self::All),
                _ => Err(crate::err("invalid EnableIncludeWhitespace")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-focus>
    #[derive(Clone)]
    pub struct FocusParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
    }

    impl crate::FromValue for FocusParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-focus>
    #[derive(Clone)]
    pub struct FocusResult {}

    impl crate::ToValue for FocusResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getAttributes>
    #[derive(Clone)]
    pub struct GetAttributesParams {
        pub node_id: NodeId,
    }

    impl crate::FromValue for GetAttributesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getAttributes>
    #[derive(Clone)]
    pub struct GetAttributesResult {
        pub attributes: Vec<String>,
    }

    impl crate::ToValue for GetAttributesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "attributes", &self.attributes);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getBoxModel>
    #[derive(Clone)]
    pub struct GetBoxModelParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
    }

    impl crate::FromValue for GetBoxModelParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getBoxModel>
    #[derive(Clone)]
    pub struct GetBoxModelResult {
        pub model: BoxModel,
    }

    impl crate::ToValue for GetBoxModelResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "model", &self.model);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-BoxModel>
    #[derive(Clone)]
    pub struct BoxModel {
        pub content: Quad,
        pub padding: Quad,
        pub border: Quad,
        pub margin: Quad,
        pub width: i64,
        pub height: i64,
        pub shape_outside: Option<ShapeOutsideInfo>,
    }

    impl crate::ToValue for BoxModel {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "content", &self.content);
            crate::put_val(&mut map, "padding", &self.padding);
            crate::put_val(&mut map, "border", &self.border);
            crate::put_val(&mut map, "margin", &self.margin);
            crate::put_val(&mut map, "width", &self.width);
            crate::put_val(&mut map, "height", &self.height);
            crate::put_opt(&mut map, "shapeOutside", self.shape_outside.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-Quad>
    pub type Quad = Vec<f64>;

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-ShapeOutsideInfo>
    #[derive(Clone)]
    pub struct ShapeOutsideInfo {
        pub bounds: Quad,
        pub shape: Vec<serde_json::Value>,
        pub margin_shape: Vec<serde_json::Value>,
    }

    impl crate::ToValue for ShapeOutsideInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "bounds", &self.bounds);
            crate::put_val(&mut map, "shape", &self.shape);
            crate::put_val(&mut map, "marginShape", &self.margin_shape);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getContentQuads>
    #[derive(Clone)]
    pub struct GetContentQuadsParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
    }

    impl crate::FromValue for GetContentQuadsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getContentQuads>
    #[derive(Clone)]
    pub struct GetContentQuadsResult {
        pub quads: Vec<Quad>,
    }

    impl crate::ToValue for GetContentQuadsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "quads", &self.quads);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getDocument>
    #[derive(Clone)]
    pub struct GetDocumentParams {
        pub depth: Option<i64>,
        pub pierce: Option<bool>,
    }

    impl crate::FromValue for GetDocumentParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                depth: crate::opt_parse(map, "depth")?,
                pierce: crate::opt_parse(map, "pierce")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getDocument>
    #[derive(Clone)]
    pub struct GetDocumentResult {
        pub root: Node,
    }

    impl crate::ToValue for GetDocumentResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "root", &self.root);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getNodeForLocation>
    #[derive(Clone)]
    pub struct GetNodeForLocationParams {
        pub x: i64,
        pub y: i64,
        pub include_user_agent_shadow_dom: Option<bool>,
        pub ignore_pointer_events_none: Option<bool>,
    }

    impl crate::FromValue for GetNodeForLocationParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                include_user_agent_shadow_dom: crate::opt_parse(map, "includeUserAgentShadowDOM")?,
                ignore_pointer_events_none: crate::opt_parse(map, "ignorePointerEventsNone")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getNodeForLocation>
    #[derive(Clone)]
    pub struct GetNodeForLocationResult {
        pub backend_node_id: BackendNodeId,
        pub frame_id: super::page::FrameId,
        pub node_id: Option<NodeId>,
    }

    impl crate::ToValue for GetNodeForLocationResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "backendNodeId", &self.backend_node_id);
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_opt(&mut map, "nodeId", self.node_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getOuterHTML>
    #[derive(Clone)]
    pub struct GetOuterHtmlParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
        pub include_shadow_dom: Option<bool>,
    }

    impl crate::FromValue for GetOuterHtmlParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
                include_shadow_dom: crate::opt_parse(map, "includeShadowDOM")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getOuterHTML>
    #[derive(Clone)]
    pub struct GetOuterHtmlResult {
        pub outer_html: String,
    }

    impl crate::ToValue for GetOuterHtmlResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "outerHTML", &self.outer_html);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelector>
    #[derive(Clone)]
    pub struct QuerySelectorParams {
        pub node_id: NodeId,
        pub selector: String,
    }

    impl crate::FromValue for QuerySelectorParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
                selector: crate::req_parse(map, "selector")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelector>
    #[derive(Clone)]
    pub struct QuerySelectorResult {
        pub node_id: NodeId,
    }

    impl crate::ToValue for QuerySelectorResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodeId", &self.node_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelectorAll>
    #[derive(Clone)]
    pub struct QuerySelectorAllParams {
        pub node_id: NodeId,
        pub selector: String,
    }

    impl crate::FromValue for QuerySelectorAllParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
                selector: crate::req_parse(map, "selector")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelectorAll>
    #[derive(Clone)]
    pub struct QuerySelectorAllResult {
        pub node_ids: Vec<NodeId>,
    }

    impl crate::ToValue for QuerySelectorAllResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodeIds", &self.node_ids);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeAttribute>
    #[derive(Clone)]
    pub struct RemoveAttributeParams {
        pub node_id: NodeId,
        pub name: String,
    }

    impl crate::FromValue for RemoveAttributeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
                name: crate::req_parse(map, "name")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeAttribute>
    #[derive(Clone)]
    pub struct RemoveAttributeResult {}

    impl crate::ToValue for RemoveAttributeResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeNode>
    #[derive(Clone)]
    pub struct RemoveNodeParams {
        pub node_id: NodeId,
    }

    impl crate::FromValue for RemoveNodeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeNode>
    #[derive(Clone)]
    pub struct RemoveNodeResult {}

    impl crate::ToValue for RemoveNodeResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-requestChildNodes>
    #[derive(Clone)]
    pub struct RequestChildNodesParams {
        pub node_id: NodeId,
        pub depth: Option<i64>,
        pub pierce: Option<bool>,
    }

    impl crate::FromValue for RequestChildNodesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
                depth: crate::opt_parse(map, "depth")?,
                pierce: crate::opt_parse(map, "pierce")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-requestChildNodes>
    #[derive(Clone)]
    pub struct RequestChildNodesResult {}

    impl crate::ToValue for RequestChildNodesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode>
    #[derive(Clone)]
    pub struct ResolveNodeParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_group: Option<String>,
        pub execution_context_id: Option<super::runtime::ExecutionContextId>,
    }

    impl crate::FromValue for ResolveNodeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_group: crate::opt_parse(map, "objectGroup")?,
                execution_context_id: crate::opt_parse(map, "executionContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode>
    #[derive(Clone)]
    pub struct ResolveNodeResult {
        pub object: super::runtime::RemoteObject,
    }

    impl crate::ToValue for ResolveNodeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "object", &self.object);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-scrollIntoViewIfNeeded>
    #[derive(Clone)]
    pub struct ScrollIntoViewIfNeededParams {
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
        pub rect: Option<Rect>,
    }

    impl crate::FromValue for ScrollIntoViewIfNeededParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
                rect: crate::opt_parse(map, "rect")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-Rect>
    #[derive(Clone)]
    pub struct Rect {
        pub x: f64,
        pub y: f64,
        pub width: f64,
        pub height: f64,
    }

    impl crate::FromValue for Rect {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                width: crate::req_parse(map, "width")?,
                height: crate::req_parse(map, "height")?,
            })
        }
    }

    impl crate::ToValue for Rect {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "x", &self.x);
            crate::put_val(&mut map, "y", &self.y);
            crate::put_val(&mut map, "width", &self.width);
            crate::put_val(&mut map, "height", &self.height);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-scrollIntoViewIfNeeded>
    #[derive(Clone)]
    pub struct ScrollIntoViewIfNeededResult {}

    impl crate::ToValue for ScrollIntoViewIfNeededResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setAttributeValue>
    #[derive(Clone)]
    pub struct SetAttributeValueParams {
        pub node_id: NodeId,
        pub name: String,
        pub value: String,
    }

    impl crate::FromValue for SetAttributeValueParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_id: crate::req_parse(map, "nodeId")?,
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setAttributeValue>
    #[derive(Clone)]
    pub struct SetAttributeValueResult {}

    impl crate::ToValue for SetAttributeValueResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles>
    #[derive(Clone)]
    pub struct SetFileInputFilesParams {
        pub files: Vec<String>,
        pub node_id: Option<NodeId>,
        pub backend_node_id: Option<BackendNodeId>,
        pub object_id: Option<super::runtime::RemoteObjectId>,
    }

    impl crate::FromValue for SetFileInputFilesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                files: crate::req_parse(map, "files")?,
                node_id: crate::opt_parse(map, "nodeId")?,
                backend_node_id: crate::opt_parse(map, "backendNodeId")?,
                object_id: crate::opt_parse(map, "objectId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles>
    #[derive(Clone)]
    pub struct SetFileInputFilesResult {}

    impl crate::ToValue for SetFileInputFilesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-RGBA>
    #[derive(Clone)]
    pub struct Rgba {
        pub r: i64,
        pub g: i64,
        pub b: i64,
        pub a: Option<f64>,
    }

    impl crate::FromValue for Rgba {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r: crate::req_parse(map, "r")?,
                g: crate::req_parse(map, "g")?,
                b: crate::req_parse(map, "b")?,
                a: crate::opt_parse(map, "a")?,
            })
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-describeNode>
        DescribeNode(DescribeNodeParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-focus>
        Focus(FocusParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getAttributes>
        GetAttributes(GetAttributesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getBoxModel>
        GetBoxModel(GetBoxModelParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getContentQuads>
        GetContentQuads(GetContentQuadsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getDocument>
        GetDocument(GetDocumentParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getNodeForLocation>
        GetNodeForLocation(GetNodeForLocationParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-getOuterHTML>
        GetOuterHtml(GetOuterHtmlParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelector>
        QuerySelector(QuerySelectorParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-querySelectorAll>
        QuerySelectorAll(QuerySelectorAllParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeAttribute>
        RemoveAttribute(RemoveAttributeParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-removeNode>
        RemoveNode(RemoveNodeParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-requestChildNodes>
        RequestChildNodes(RequestChildNodesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode>
        ResolveNode(ResolveNodeParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-scrollIntoViewIfNeeded>
        ScrollIntoViewIfNeeded(ScrollIntoViewIfNeededParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setAttributeValue>
        SetAttributeValue(SetAttributeValueParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles>
        SetFileInputFiles(SetFileInputFilesParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "describeNode" => params_of(params).map(Self::DescribeNode),
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "focus" => params_of(params).map(Self::Focus),
                "getAttributes" => params_of(params).map(Self::GetAttributes),
                "getBoxModel" => params_of(params).map(Self::GetBoxModel),
                "getContentQuads" => params_of(params).map(Self::GetContentQuads),
                "getDocument" => params_of(params).map(Self::GetDocument),
                "getNodeForLocation" => params_of(params).map(Self::GetNodeForLocation),
                "getOuterHTML" => params_of(params).map(Self::GetOuterHtml),
                "querySelector" => params_of(params).map(Self::QuerySelector),
                "querySelectorAll" => params_of(params).map(Self::QuerySelectorAll),
                "removeAttribute" => params_of(params).map(Self::RemoveAttribute),
                "removeNode" => params_of(params).map(Self::RemoveNode),
                "requestChildNodes" => params_of(params).map(Self::RequestChildNodes),
                "resolveNode" => params_of(params).map(Self::ResolveNode),
                "scrollIntoViewIfNeeded" => params_of(params).map(Self::ScrollIntoViewIfNeeded),
                "setAttributeValue" => params_of(params).map(Self::SetAttributeValue),
                "setFileInputFiles" => params_of(params).map(Self::SetFileInputFiles),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod emulation {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-clearDeviceMetricsOverride>
    #[derive(Clone)]
    pub struct ClearDeviceMetricsOverrideParams {}

    impl crate::FromValue for ClearDeviceMetricsOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-clearDeviceMetricsOverride>
    #[derive(Clone)]
    pub struct ClearDeviceMetricsOverrideResult {}

    impl crate::ToValue for ClearDeviceMetricsOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-clearGeolocationOverride>
    #[derive(Clone)]
    pub struct ClearGeolocationOverrideParams {}

    impl crate::FromValue for ClearGeolocationOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-clearGeolocationOverride>
    #[derive(Clone)]
    pub struct ClearGeolocationOverrideResult {}

    impl crate::ToValue for ClearGeolocationOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDefaultBackgroundColorOverride>
    #[derive(Clone)]
    pub struct SetDefaultBackgroundColorOverrideParams {
        pub color: Option<super::dom::Rgba>,
    }

    impl crate::FromValue for SetDefaultBackgroundColorOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                color: crate::opt_parse(map, "color")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDefaultBackgroundColorOverride>
    #[derive(Clone)]
    pub struct SetDefaultBackgroundColorOverrideResult {}

    impl crate::ToValue for SetDefaultBackgroundColorOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDeviceMetricsOverride>
    #[derive(Clone)]
    pub struct SetDeviceMetricsOverrideParams {
        pub width: i64,
        pub height: i64,
        pub device_scale_factor: f64,
        pub mobile: bool,
        pub scale: Option<f64>,
        pub screen_width: Option<i64>,
        pub screen_height: Option<i64>,
        pub position_x: Option<i64>,
        pub position_y: Option<i64>,
        pub dont_set_visible_size: Option<bool>,
        pub screen_orientation: Option<ScreenOrientation>,
        pub viewport: Option<super::page::Viewport>,
        pub display_feature: Option<DisplayFeature>,
        pub device_posture: Option<DevicePosture>,
        pub scrollbar_type: Option<SetDeviceMetricsOverrideScrollbarType>,
        pub screen_orientation_lock_emulation: Option<bool>,
        pub viewport_meta: Option<SetDeviceMetricsOverrideViewportMeta>,
        pub text_layout_mode: Option<SetDeviceMetricsOverrideTextLayoutMode>,
    }

    impl crate::FromValue for SetDeviceMetricsOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                width: crate::req_parse(map, "width")?,
                height: crate::req_parse(map, "height")?,
                device_scale_factor: crate::req_parse(map, "deviceScaleFactor")?,
                mobile: crate::req_parse(map, "mobile")?,
                scale: crate::opt_parse(map, "scale")?,
                screen_width: crate::opt_parse(map, "screenWidth")?,
                screen_height: crate::opt_parse(map, "screenHeight")?,
                position_x: crate::opt_parse(map, "positionX")?,
                position_y: crate::opt_parse(map, "positionY")?,
                dont_set_visible_size: crate::opt_parse(map, "dontSetVisibleSize")?,
                screen_orientation: crate::opt_parse(map, "screenOrientation")?,
                viewport: crate::opt_parse(map, "viewport")?,
                display_feature: crate::opt_parse(map, "displayFeature")?,
                device_posture: crate::opt_parse(map, "devicePosture")?,
                scrollbar_type: crate::opt_parse(map, "scrollbarType")?,
                screen_orientation_lock_emulation: crate::opt_parse(map, "screenOrientationLockEmulation")?,
                viewport_meta: crate::opt_parse(map, "viewportMeta")?,
                text_layout_mode: crate::opt_parse(map, "textLayoutMode")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-ScreenOrientation>
    #[derive(Clone)]
    pub struct ScreenOrientation {
        pub r#type: ScreenOrientationType,
        pub angle: i64,
    }

    impl crate::FromValue for ScreenOrientation {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                angle: crate::req_parse(map, "angle")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ScreenOrientationType {
        PortraitPrimary,
        PortraitSecondary,
        LandscapePrimary,
        LandscapeSecondary,
    }

    impl crate::FromValue for ScreenOrientationType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "portraitPrimary" => Ok(Self::PortraitPrimary),
                "portraitSecondary" => Ok(Self::PortraitSecondary),
                "landscapePrimary" => Ok(Self::LandscapePrimary),
                "landscapeSecondary" => Ok(Self::LandscapeSecondary),
                _ => Err(crate::err("invalid ScreenOrientationType")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-DisplayFeature>
    #[derive(Clone)]
    pub struct DisplayFeature {
        pub orientation: DisplayFeatureOrientation,
        pub offset: i64,
        pub mask_length: i64,
    }

    impl crate::FromValue for DisplayFeature {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                orientation: crate::req_parse(map, "orientation")?,
                offset: crate::req_parse(map, "offset")?,
                mask_length: crate::req_parse(map, "maskLength")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DisplayFeatureOrientation {
        Vertical,
        Horizontal,
    }

    impl crate::FromValue for DisplayFeatureOrientation {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "vertical" => Ok(Self::Vertical),
                "horizontal" => Ok(Self::Horizontal),
                _ => Err(crate::err("invalid DisplayFeatureOrientation")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-DevicePosture>
    #[derive(Clone)]
    pub struct DevicePosture {
        pub r#type: DevicePostureType,
    }

    impl crate::FromValue for DevicePosture {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DevicePostureType {
        Continuous,
        Folded,
    }

    impl crate::FromValue for DevicePostureType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "continuous" => Ok(Self::Continuous),
                "folded" => Ok(Self::Folded),
                _ => Err(crate::err("invalid DevicePostureType")),
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetDeviceMetricsOverrideScrollbarType {
        Overlay,
        Classic,
        Default,
    }

    impl crate::FromValue for SetDeviceMetricsOverrideScrollbarType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "overlay" => Ok(Self::Overlay),
                "classic" => Ok(Self::Classic),
                "default" => Ok(Self::Default),
                _ => Err(crate::err("invalid SetDeviceMetricsOverrideScrollbarType")),
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetDeviceMetricsOverrideViewportMeta {
        Enable,
        Default,
    }

    impl crate::FromValue for SetDeviceMetricsOverrideViewportMeta {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "enable" => Ok(Self::Enable),
                "default" => Ok(Self::Default),
                _ => Err(crate::err("invalid SetDeviceMetricsOverrideViewportMeta")),
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetDeviceMetricsOverrideTextLayoutMode {
        Mobile,
        Default,
    }

    impl crate::FromValue for SetDeviceMetricsOverrideTextLayoutMode {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "mobile" => Ok(Self::Mobile),
                "default" => Ok(Self::Default),
                _ => Err(crate::err("invalid SetDeviceMetricsOverrideTextLayoutMode")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDeviceMetricsOverride>
    #[derive(Clone)]
    pub struct SetDeviceMetricsOverrideResult {}

    impl crate::ToValue for SetDeviceMetricsOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setEmulatedMedia>
    #[derive(Clone)]
    pub struct SetEmulatedMediaParams {
        pub media: Option<String>,
        pub features: Option<Vec<MediaFeature>>,
    }

    impl crate::FromValue for SetEmulatedMediaParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                media: crate::opt_parse(map, "media")?,
                features: crate::opt_parse(map, "features")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-MediaFeature>
    #[derive(Clone)]
    pub struct MediaFeature {
        pub name: String,
        pub value: String,
    }

    impl crate::FromValue for MediaFeature {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setEmulatedMedia>
    #[derive(Clone)]
    pub struct SetEmulatedMediaResult {}

    impl crate::ToValue for SetEmulatedMediaResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setFocusEmulationEnabled>
    #[derive(Clone)]
    pub struct SetFocusEmulationEnabledParams {
        pub enabled: bool,
    }

    impl crate::FromValue for SetFocusEmulationEnabledParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                enabled: crate::req_parse(map, "enabled")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setFocusEmulationEnabled>
    #[derive(Clone)]
    pub struct SetFocusEmulationEnabledResult {}

    impl crate::ToValue for SetFocusEmulationEnabledResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setGeolocationOverride>
    #[derive(Clone)]
    pub struct SetGeolocationOverrideParams {
        pub latitude: Option<f64>,
        pub longitude: Option<f64>,
        pub accuracy: Option<f64>,
        pub altitude: Option<f64>,
        pub altitude_accuracy: Option<f64>,
        pub heading: Option<f64>,
        pub speed: Option<f64>,
    }

    impl crate::FromValue for SetGeolocationOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                latitude: crate::opt_parse(map, "latitude")?,
                longitude: crate::opt_parse(map, "longitude")?,
                accuracy: crate::opt_parse(map, "accuracy")?,
                altitude: crate::opt_parse(map, "altitude")?,
                altitude_accuracy: crate::opt_parse(map, "altitudeAccuracy")?,
                heading: crate::opt_parse(map, "heading")?,
                speed: crate::opt_parse(map, "speed")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setGeolocationOverride>
    #[derive(Clone)]
    pub struct SetGeolocationOverrideResult {}

    impl crate::ToValue for SetGeolocationOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setLocaleOverride>
    #[derive(Clone)]
    pub struct SetLocaleOverrideParams {
        pub locale: Option<String>,
    }

    impl crate::FromValue for SetLocaleOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                locale: crate::opt_parse(map, "locale")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setLocaleOverride>
    #[derive(Clone)]
    pub struct SetLocaleOverrideResult {}

    impl crate::ToValue for SetLocaleOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride>
    #[derive(Clone)]
    pub struct SetTimezoneOverrideParams {
        pub timezone_id: String,
    }

    impl crate::FromValue for SetTimezoneOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                timezone_id: crate::req_parse(map, "timezoneId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride>
    #[derive(Clone)]
    pub struct SetTimezoneOverrideResult {}

    impl crate::ToValue for SetTimezoneOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride>
    #[derive(Clone)]
    pub struct SetUserAgentOverrideParams {
        pub user_agent: String,
        pub accept_language: Option<String>,
        pub platform: Option<String>,
        pub user_agent_metadata: Option<UserAgentMetadata>,
    }

    impl crate::FromValue for SetUserAgentOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                user_agent: crate::req_parse(map, "userAgent")?,
                accept_language: crate::opt_parse(map, "acceptLanguage")?,
                platform: crate::opt_parse(map, "platform")?,
                user_agent_metadata: crate::opt_parse(map, "userAgentMetadata")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-UserAgentMetadata>
    #[derive(Clone)]
    pub struct UserAgentMetadata {
        pub brands: Option<Vec<UserAgentBrandVersion>>,
        pub full_version_list: Option<Vec<UserAgentBrandVersion>>,
        pub full_version: Option<String>,
        pub platform: String,
        pub platform_version: String,
        pub architecture: String,
        pub model: String,
        pub mobile: bool,
        pub bitness: Option<String>,
        pub wow_64: Option<bool>,
        pub form_factors: Option<Vec<String>>,
    }

    impl crate::FromValue for UserAgentMetadata {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                brands: crate::opt_parse(map, "brands")?,
                full_version_list: crate::opt_parse(map, "fullVersionList")?,
                full_version: crate::opt_parse(map, "fullVersion")?,
                platform: crate::req_parse(map, "platform")?,
                platform_version: crate::req_parse(map, "platformVersion")?,
                architecture: crate::req_parse(map, "architecture")?,
                model: crate::req_parse(map, "model")?,
                mobile: crate::req_parse(map, "mobile")?,
                bitness: crate::opt_parse(map, "bitness")?,
                wow_64: crate::opt_parse(map, "wow64")?,
                form_factors: crate::opt_parse(map, "formFactors")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-UserAgentBrandVersion>
    #[derive(Clone)]
    pub struct UserAgentBrandVersion {
        pub brand: String,
        pub version: String,
    }

    impl crate::FromValue for UserAgentBrandVersion {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                brand: crate::req_parse(map, "brand")?,
                version: crate::req_parse(map, "version")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride>
    #[derive(Clone)]
    pub struct SetUserAgentOverrideResult {}

    impl crate::ToValue for SetUserAgentOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-clearDeviceMetricsOverride>
        ClearDeviceMetricsOverride(ClearDeviceMetricsOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-clearGeolocationOverride>
        ClearGeolocationOverride(ClearGeolocationOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDefaultBackgroundColorOverride>
        SetDefaultBackgroundColorOverride(SetDefaultBackgroundColorOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDeviceMetricsOverride>
        SetDeviceMetricsOverride(SetDeviceMetricsOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setEmulatedMedia>
        SetEmulatedMedia(SetEmulatedMediaParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setFocusEmulationEnabled>
        SetFocusEmulationEnabled(SetFocusEmulationEnabledParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setGeolocationOverride>
        SetGeolocationOverride(SetGeolocationOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setLocaleOverride>
        SetLocaleOverride(SetLocaleOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride>
        SetTimezoneOverride(SetTimezoneOverrideParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride>
        SetUserAgentOverride(SetUserAgentOverrideParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "clearDeviceMetricsOverride" => {
                    params_of(params).map(Self::ClearDeviceMetricsOverride)
                }
                "clearGeolocationOverride" => params_of(params).map(Self::ClearGeolocationOverride),
                "setDefaultBackgroundColorOverride" => {
                    params_of(params).map(Self::SetDefaultBackgroundColorOverride)
                }
                "setDeviceMetricsOverride" => params_of(params).map(Self::SetDeviceMetricsOverride),
                "setEmulatedMedia" => params_of(params).map(Self::SetEmulatedMedia),
                "setFocusEmulationEnabled" => params_of(params).map(Self::SetFocusEmulationEnabled),
                "setGeolocationOverride" => params_of(params).map(Self::SetGeolocationOverride),
                "setLocaleOverride" => params_of(params).map(Self::SetLocaleOverride),
                "setTimezoneOverride" => params_of(params).map(Self::SetTimezoneOverride),
                "setUserAgentOverride" => params_of(params).map(Self::SetUserAgentOverride),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod extensions {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-clearStorageItems>
    #[derive(Clone)]
    pub struct ClearStorageItemsParams {
        pub id: String,
        pub storage_area: StorageArea,
    }

    impl crate::FromValue for ClearStorageItemsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                storage_area: crate::req_parse(map, "storageArea")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#type-StorageArea>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StorageArea {
        Session,
        Local,
        Sync,
        Managed,
    }

    impl crate::FromValue for StorageArea {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "session" => Ok(Self::Session),
                "local" => Ok(Self::Local),
                "sync" => Ok(Self::Sync),
                "managed" => Ok(Self::Managed),
                _ => Err(crate::err("invalid StorageArea")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-clearStorageItems>
    #[derive(Clone)]
    pub struct ClearStorageItemsResult {}

    impl crate::ToValue for ClearStorageItemsResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getExtensions>
    #[derive(Clone)]
    pub struct GetExtensionsParams {}

    impl crate::FromValue for GetExtensionsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getExtensions>
    #[derive(Clone)]
    pub struct GetExtensionsResult {
        pub extensions: Vec<ExtensionInfo>,
    }

    impl crate::ToValue for GetExtensionsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "extensions", &self.extensions);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#type-ExtensionInfo>
    #[derive(Clone)]
    pub struct ExtensionInfo {
        pub id: String,
        pub name: String,
        pub version: String,
        pub path: String,
        pub enabled: bool,
    }

    impl crate::ToValue for ExtensionInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "version", &self.version);
            crate::put_val(&mut map, "path", &self.path);
            crate::put_val(&mut map, "enabled", &self.enabled);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getStorageItems>
    #[derive(Clone)]
    pub struct GetStorageItemsParams {
        pub id: String,
        pub storage_area: StorageArea,
        pub keys: Option<Vec<String>>,
    }

    impl crate::FromValue for GetStorageItemsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                storage_area: crate::req_parse(map, "storageArea")?,
                keys: crate::opt_parse(map, "keys")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getStorageItems>
    #[derive(Clone)]
    pub struct GetStorageItemsResult {
        pub data: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::ToValue for GetStorageItemsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "data", &self.data);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-loadUnpacked>
    #[derive(Clone)]
    pub struct LoadUnpackedParams {
        pub path: String,
        pub enable_in_incognito: Option<bool>,
    }

    impl crate::FromValue for LoadUnpackedParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                path: crate::req_parse(map, "path")?,
                enable_in_incognito: crate::opt_parse(map, "enableInIncognito")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-loadUnpacked>
    #[derive(Clone)]
    pub struct LoadUnpackedResult {
        pub id: String,
    }

    impl crate::ToValue for LoadUnpackedResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-removeStorageItems>
    #[derive(Clone)]
    pub struct RemoveStorageItemsParams {
        pub id: String,
        pub storage_area: StorageArea,
        pub keys: Vec<String>,
    }

    impl crate::FromValue for RemoveStorageItemsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                storage_area: crate::req_parse(map, "storageArea")?,
                keys: crate::req_parse(map, "keys")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-removeStorageItems>
    #[derive(Clone)]
    pub struct RemoveStorageItemsResult {}

    impl crate::ToValue for RemoveStorageItemsResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-setStorageItems>
    #[derive(Clone)]
    pub struct SetStorageItemsParams {
        pub id: String,
        pub storage_area: StorageArea,
        pub values: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for SetStorageItemsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                storage_area: crate::req_parse(map, "storageArea")?,
                values: crate::req_parse(map, "values")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-setStorageItems>
    #[derive(Clone)]
    pub struct SetStorageItemsResult {}

    impl crate::ToValue for SetStorageItemsResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-triggerAction>
    #[derive(Clone)]
    pub struct TriggerActionParams {
        pub id: String,
        pub target_id: String,
    }

    impl crate::FromValue for TriggerActionParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                target_id: crate::req_parse(map, "targetId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-triggerAction>
    #[derive(Clone)]
    pub struct TriggerActionResult {}

    impl crate::ToValue for TriggerActionResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-uninstall>
    #[derive(Clone)]
    pub struct UninstallParams {
        pub id: String,
    }

    impl crate::FromValue for UninstallParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-uninstall>
    #[derive(Clone)]
    pub struct UninstallResult {}

    impl crate::ToValue for UninstallResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-clearStorageItems>
        ClearStorageItems(ClearStorageItemsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getExtensions>
        GetExtensions(GetExtensionsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getStorageItems>
        GetStorageItems(GetStorageItemsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-loadUnpacked>
        LoadUnpacked(LoadUnpackedParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-removeStorageItems>
        RemoveStorageItems(RemoveStorageItemsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-setStorageItems>
        SetStorageItems(SetStorageItemsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-triggerAction>
        TriggerAction(TriggerActionParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-uninstall>
        Uninstall(UninstallParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "clearStorageItems" => params_of(params).map(Self::ClearStorageItems),
                "getExtensions" => params_of(params).map(Self::GetExtensions),
                "getStorageItems" => params_of(params).map(Self::GetStorageItems),
                "loadUnpacked" => params_of(params).map(Self::LoadUnpacked),
                "removeStorageItems" => params_of(params).map(Self::RemoveStorageItems),
                "setStorageItems" => params_of(params).map(Self::SetStorageItems),
                "triggerAction" => params_of(params).map(Self::TriggerAction),
                "uninstall" => params_of(params).map(Self::Uninstall),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod fetch {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueRequest>
    #[derive(Clone)]
    pub struct ContinueRequestParams {
        pub request_id: RequestId,
        pub url: Option<String>,
        pub method: Option<String>,
        pub post_data: Option<String>,
        pub headers: Option<Vec<HeaderEntry>>,
        pub intercept_response: Option<bool>,
    }

    impl crate::FromValue for ContinueRequestParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
                url: crate::opt_parse(map, "url")?,
                method: crate::opt_parse(map, "method")?,
                post_data: crate::opt_parse(map, "postData")?,
                headers: crate::opt_parse(map, "headers")?,
                intercept_response: crate::opt_parse(map, "interceptResponse")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-RequestId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct RequestId(pub String);

    impl crate::FromValue for RequestId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for RequestId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-HeaderEntry>
    #[derive(Clone)]
    pub struct HeaderEntry {
        pub name: String,
        pub value: String,
    }

    impl crate::FromValue for HeaderEntry {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for HeaderEntry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueRequest>
    #[derive(Clone)]
    pub struct ContinueRequestResult {}

    impl crate::ToValue for ContinueRequestResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueResponse>
    #[derive(Clone)]
    pub struct ContinueResponseParams {
        pub request_id: RequestId,
        pub response_code: Option<i64>,
        pub response_phrase: Option<String>,
        pub response_headers: Option<Vec<HeaderEntry>>,
        pub binary_response_headers: Option<String>,
    }

    impl crate::FromValue for ContinueResponseParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
                response_code: crate::opt_parse(map, "responseCode")?,
                response_phrase: crate::opt_parse(map, "responsePhrase")?,
                response_headers: crate::opt_parse(map, "responseHeaders")?,
                binary_response_headers: crate::opt_parse(map, "binaryResponseHeaders")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueResponse>
    #[derive(Clone)]
    pub struct ContinueResponseResult {}

    impl crate::ToValue for ContinueResponseResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueWithAuth>
    #[derive(Clone)]
    pub struct ContinueWithAuthParams {
        pub request_id: RequestId,
        pub auth_challenge_response: AuthChallengeResponse,
    }

    impl crate::FromValue for ContinueWithAuthParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
                auth_challenge_response: crate::req_parse(map, "authChallengeResponse")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-AuthChallengeResponse>
    #[derive(Clone)]
    pub struct AuthChallengeResponse {
        pub response: AuthChallengeResponseResponse,
        pub username: Option<String>,
        pub password: Option<String>,
    }

    impl crate::FromValue for AuthChallengeResponse {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                response: crate::req_parse(map, "response")?,
                username: crate::opt_parse(map, "username")?,
                password: crate::opt_parse(map, "password")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AuthChallengeResponseResponse {
        Default,
        CancelAuth,
        ProvideCredentials,
    }

    impl crate::FromValue for AuthChallengeResponseResponse {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Default" => Ok(Self::Default),
                "CancelAuth" => Ok(Self::CancelAuth),
                "ProvideCredentials" => Ok(Self::ProvideCredentials),
                _ => Err(crate::err("invalid AuthChallengeResponseResponse")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueWithAuth>
    #[derive(Clone)]
    pub struct ContinueWithAuthResult {}

    impl crate::ToValue for ContinueWithAuthResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {
        pub patterns: Option<Vec<RequestPattern>>,
        pub handle_auth_requests: Option<bool>,
    }

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                patterns: crate::opt_parse(map, "patterns")?,
                handle_auth_requests: crate::opt_parse(map, "handleAuthRequests")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-RequestPattern>
    #[derive(Clone)]
    pub struct RequestPattern {
        pub url_pattern: Option<String>,
        pub resource_type: Option<super::network::ResourceType>,
        pub request_stage: Option<RequestStage>,
    }

    impl crate::FromValue for RequestPattern {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                url_pattern: crate::opt_parse(map, "urlPattern")?,
                resource_type: crate::opt_parse(map, "resourceType")?,
                request_stage: crate::opt_parse(map, "requestStage")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-RequestStage>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RequestStage {
        Request,
        Response,
    }

    impl crate::FromValue for RequestStage {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Request" => Ok(Self::Request),
                "Response" => Ok(Self::Response),
                _ => Err(crate::err("invalid RequestStage")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-failRequest>
    #[derive(Clone)]
    pub struct FailRequestParams {
        pub request_id: RequestId,
        pub error_reason: super::network::ErrorReason,
    }

    impl crate::FromValue for FailRequestParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
                error_reason: crate::req_parse(map, "errorReason")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-failRequest>
    #[derive(Clone)]
    pub struct FailRequestResult {}

    impl crate::ToValue for FailRequestResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-fulfillRequest>
    #[derive(Clone)]
    pub struct FulfillRequestParams {
        pub request_id: RequestId,
        pub response_code: i64,
        pub response_headers: Option<Vec<HeaderEntry>>,
        pub binary_response_headers: Option<String>,
        pub body: Option<String>,
        pub response_phrase: Option<String>,
    }

    impl crate::FromValue for FulfillRequestParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
                response_code: crate::req_parse(map, "responseCode")?,
                response_headers: crate::opt_parse(map, "responseHeaders")?,
                binary_response_headers: crate::opt_parse(map, "binaryResponseHeaders")?,
                body: crate::opt_parse(map, "body")?,
                response_phrase: crate::opt_parse(map, "responsePhrase")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-fulfillRequest>
    #[derive(Clone)]
    pub struct FulfillRequestResult {}

    impl crate::ToValue for FulfillRequestResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-authRequired>
    #[derive(Clone)]
    pub struct AuthRequiredEvent {
        pub request_id: RequestId,
        pub request: super::network::Request,
        pub frame_id: super::page::FrameId,
        pub resource_type: super::network::ResourceType,
        pub auth_challenge: AuthChallenge,
    }

    impl crate::ToValue for AuthRequiredEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestId", &self.request_id);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "resourceType", &self.resource_type);
            crate::put_val(&mut map, "authChallenge", &self.auth_challenge);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-AuthChallenge>
    #[derive(Clone)]
    pub struct AuthChallenge {
        pub source: Option<AuthChallengeSource>,
        pub origin: String,
        pub scheme: String,
        pub realm: String,
    }

    impl crate::ToValue for AuthChallenge {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "source", self.source.as_ref());
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "scheme", &self.scheme);
            crate::put_val(&mut map, "realm", &self.realm);
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AuthChallengeSource {
        Server,
        Proxy,
    }

    impl crate::ToValue for AuthChallengeSource {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Server => "Server",
                Self::Proxy => "Proxy",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-requestPaused>
    #[derive(Clone)]
    pub struct RequestPausedEvent {
        pub request_id: RequestId,
        pub request: super::network::Request,
        pub frame_id: super::page::FrameId,
        pub resource_type: super::network::ResourceType,
        pub response_error_reason: Option<super::network::ErrorReason>,
        pub response_status_code: Option<i64>,
        pub response_status_text: Option<String>,
        pub response_headers: Option<Vec<HeaderEntry>>,
        pub network_id: Option<super::network::RequestId>,
        pub redirected_request_id: Option<RequestId>,
    }

    impl crate::ToValue for RequestPausedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestId", &self.request_id);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "resourceType", &self.resource_type);
            crate::put_opt(&mut map, "responseErrorReason", self.response_error_reason.as_ref());
            crate::put_opt(&mut map, "responseStatusCode", self.response_status_code.as_ref());
            crate::put_opt(&mut map, "responseStatusText", self.response_status_text.as_ref());
            crate::put_opt(&mut map, "responseHeaders", self.response_headers.as_ref());
            crate::put_opt(&mut map, "networkId", self.network_id.as_ref());
            crate::put_opt(&mut map, "redirectedRequestId", self.redirected_request_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueRequest>
        ContinueRequest(ContinueRequestParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueResponse>
        ContinueResponse(ContinueResponseParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueWithAuth>
        ContinueWithAuth(ContinueWithAuthParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-failRequest>
        FailRequest(FailRequestParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-fulfillRequest>
        FulfillRequest(FulfillRequestParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "continueRequest" => params_of(params).map(Self::ContinueRequest),
                "continueResponse" => params_of(params).map(Self::ContinueResponse),
                "continueWithAuth" => params_of(params).map(Self::ContinueWithAuth),
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "failRequest" => params_of(params).map(Self::FailRequest),
                "fulfillRequest" => params_of(params).map(Self::FulfillRequest),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod input {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent>
    #[derive(Clone)]
    pub struct DispatchKeyEventParams {
        pub r#type: DispatchKeyEventType,
        pub modifiers: Option<i64>,
        pub timestamp: Option<TimeSinceEpoch>,
        pub text: Option<String>,
        pub unmodified_text: Option<String>,
        pub key_identifier: Option<String>,
        pub code: Option<String>,
        pub key: Option<String>,
        pub windows_virtual_key_code: Option<i64>,
        pub native_virtual_key_code: Option<i64>,
        pub auto_repeat: Option<bool>,
        pub is_keypad: Option<bool>,
        pub is_system_key: Option<bool>,
        pub location: Option<i64>,
        pub commands: Option<Vec<String>>,
    }

    impl crate::FromValue for DispatchKeyEventParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                modifiers: crate::opt_parse(map, "modifiers")?,
                timestamp: crate::opt_parse(map, "timestamp")?,
                text: crate::opt_parse(map, "text")?,
                unmodified_text: crate::opt_parse(map, "unmodifiedText")?,
                key_identifier: crate::opt_parse(map, "keyIdentifier")?,
                code: crate::opt_parse(map, "code")?,
                key: crate::opt_parse(map, "key")?,
                windows_virtual_key_code: crate::opt_parse(map, "windowsVirtualKeyCode")?,
                native_virtual_key_code: crate::opt_parse(map, "nativeVirtualKeyCode")?,
                auto_repeat: crate::opt_parse(map, "autoRepeat")?,
                is_keypad: crate::opt_parse(map, "isKeypad")?,
                is_system_key: crate::opt_parse(map, "isSystemKey")?,
                location: crate::opt_parse(map, "location")?,
                commands: crate::opt_parse(map, "commands")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DispatchKeyEventType {
        KeyDown,
        KeyUp,
        RawKeyDown,
        Char,
    }

    impl crate::FromValue for DispatchKeyEventType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "keyDown" => Ok(Self::KeyDown),
                "keyUp" => Ok(Self::KeyUp),
                "rawKeyDown" => Ok(Self::RawKeyDown),
                "char" => Ok(Self::Char),
                _ => Err(crate::err("invalid DispatchKeyEventType")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#type-TimeSinceEpoch>
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TimeSinceEpoch(pub f64);

    impl crate::FromValue for TimeSinceEpoch {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent>
    #[derive(Clone)]
    pub struct DispatchKeyEventResult {}

    impl crate::ToValue for DispatchKeyEventResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent>
    #[derive(Clone)]
    pub struct DispatchMouseEventParams {
        pub r#type: DispatchMouseEventType,
        pub x: f64,
        pub y: f64,
        pub modifiers: Option<i64>,
        pub timestamp: Option<TimeSinceEpoch>,
        pub button: Option<MouseButton>,
        pub buttons: Option<i64>,
        pub click_count: Option<i64>,
        pub force: Option<f64>,
        pub tangential_pressure: Option<f64>,
        pub tilt_x: Option<f64>,
        pub tilt_y: Option<f64>,
        pub twist: Option<i64>,
        pub delta_x: Option<f64>,
        pub delta_y: Option<f64>,
        pub pointer_type: Option<DispatchMouseEventPointerType>,
    }

    impl crate::FromValue for DispatchMouseEventParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                modifiers: crate::opt_parse(map, "modifiers")?,
                timestamp: crate::opt_parse(map, "timestamp")?,
                button: crate::opt_parse(map, "button")?,
                buttons: crate::opt_parse(map, "buttons")?,
                click_count: crate::opt_parse(map, "clickCount")?,
                force: crate::opt_parse(map, "force")?,
                tangential_pressure: crate::opt_parse(map, "tangentialPressure")?,
                tilt_x: crate::opt_parse(map, "tiltX")?,
                tilt_y: crate::opt_parse(map, "tiltY")?,
                twist: crate::opt_parse(map, "twist")?,
                delta_x: crate::opt_parse(map, "deltaX")?,
                delta_y: crate::opt_parse(map, "deltaY")?,
                pointer_type: crate::opt_parse(map, "pointerType")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DispatchMouseEventType {
        MousePressed,
        MouseReleased,
        MouseMoved,
        MouseWheel,
    }

    impl crate::FromValue for DispatchMouseEventType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "mousePressed" => Ok(Self::MousePressed),
                "mouseReleased" => Ok(Self::MouseReleased),
                "mouseMoved" => Ok(Self::MouseMoved),
                "mouseWheel" => Ok(Self::MouseWheel),
                _ => Err(crate::err("invalid DispatchMouseEventType")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#type-MouseButton>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MouseButton {
        None,
        Left,
        Middle,
        Right,
        Back,
        Forward,
    }

    impl crate::FromValue for MouseButton {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "left" => Ok(Self::Left),
                "middle" => Ok(Self::Middle),
                "right" => Ok(Self::Right),
                "back" => Ok(Self::Back),
                "forward" => Ok(Self::Forward),
                _ => Err(crate::err("invalid MouseButton")),
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DispatchMouseEventPointerType {
        Mouse,
        Pen,
    }

    impl crate::FromValue for DispatchMouseEventPointerType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "mouse" => Ok(Self::Mouse),
                "pen" => Ok(Self::Pen),
                _ => Err(crate::err("invalid DispatchMouseEventPointerType")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent>
    #[derive(Clone)]
    pub struct DispatchMouseEventResult {}

    impl crate::ToValue for DispatchMouseEventResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchTouchEvent>
    #[derive(Clone)]
    pub struct DispatchTouchEventParams {
        pub r#type: DispatchTouchEventType,
        pub touch_points: Vec<TouchPoint>,
        pub modifiers: Option<i64>,
        pub timestamp: Option<TimeSinceEpoch>,
    }

    impl crate::FromValue for DispatchTouchEventParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                touch_points: crate::req_parse(map, "touchPoints")?,
                modifiers: crate::opt_parse(map, "modifiers")?,
                timestamp: crate::opt_parse(map, "timestamp")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DispatchTouchEventType {
        TouchStart,
        TouchEnd,
        TouchMove,
        TouchCancel,
    }

    impl crate::FromValue for DispatchTouchEventType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "touchStart" => Ok(Self::TouchStart),
                "touchEnd" => Ok(Self::TouchEnd),
                "touchMove" => Ok(Self::TouchMove),
                "touchCancel" => Ok(Self::TouchCancel),
                _ => Err(crate::err("invalid DispatchTouchEventType")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#type-TouchPoint>
    #[derive(Clone)]
    pub struct TouchPoint {
        pub x: f64,
        pub y: f64,
        pub radius_x: Option<f64>,
        pub radius_y: Option<f64>,
        pub rotation_angle: Option<f64>,
        pub force: Option<f64>,
        pub tangential_pressure: Option<f64>,
        pub tilt_x: Option<f64>,
        pub tilt_y: Option<f64>,
        pub twist: Option<i64>,
        pub id: Option<f64>,
    }

    impl crate::FromValue for TouchPoint {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                radius_x: crate::opt_parse(map, "radiusX")?,
                radius_y: crate::opt_parse(map, "radiusY")?,
                rotation_angle: crate::opt_parse(map, "rotationAngle")?,
                force: crate::opt_parse(map, "force")?,
                tangential_pressure: crate::opt_parse(map, "tangentialPressure")?,
                tilt_x: crate::opt_parse(map, "tiltX")?,
                tilt_y: crate::opt_parse(map, "tiltY")?,
                twist: crate::opt_parse(map, "twist")?,
                id: crate::opt_parse(map, "id")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchTouchEvent>
    #[derive(Clone)]
    pub struct DispatchTouchEventResult {}

    impl crate::ToValue for DispatchTouchEventResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-emulateTouchFromMouseEvent>
    #[derive(Clone)]
    pub struct EmulateTouchFromMouseEventParams {
        pub r#type: EmulateTouchFromMouseEventType,
        pub x: i64,
        pub y: i64,
        pub button: MouseButton,
        pub timestamp: Option<TimeSinceEpoch>,
        pub delta_x: Option<f64>,
        pub delta_y: Option<f64>,
        pub modifiers: Option<i64>,
        pub click_count: Option<i64>,
    }

    impl crate::FromValue for EmulateTouchFromMouseEventParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                button: crate::req_parse(map, "button")?,
                timestamp: crate::opt_parse(map, "timestamp")?,
                delta_x: crate::opt_parse(map, "deltaX")?,
                delta_y: crate::opt_parse(map, "deltaY")?,
                modifiers: crate::opt_parse(map, "modifiers")?,
                click_count: crate::opt_parse(map, "clickCount")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum EmulateTouchFromMouseEventType {
        MousePressed,
        MouseReleased,
        MouseMoved,
        MouseWheel,
    }

    impl crate::FromValue for EmulateTouchFromMouseEventType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "mousePressed" => Ok(Self::MousePressed),
                "mouseReleased" => Ok(Self::MouseReleased),
                "mouseMoved" => Ok(Self::MouseMoved),
                "mouseWheel" => Ok(Self::MouseWheel),
                _ => Err(crate::err("invalid EmulateTouchFromMouseEventType")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-emulateTouchFromMouseEvent>
    #[derive(Clone)]
    pub struct EmulateTouchFromMouseEventResult {}

    impl crate::ToValue for EmulateTouchFromMouseEventResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-insertText>
    #[derive(Clone)]
    pub struct InsertTextParams {
        pub text: String,
    }

    impl crate::FromValue for InsertTextParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                text: crate::req_parse(map, "text")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-insertText>
    #[derive(Clone)]
    pub struct InsertTextResult {}

    impl crate::ToValue for InsertTextResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-setInterceptDrags>
    #[derive(Clone)]
    pub struct SetInterceptDragsParams {
        pub enabled: bool,
    }

    impl crate::FromValue for SetInterceptDragsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                enabled: crate::req_parse(map, "enabled")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-setInterceptDrags>
    #[derive(Clone)]
    pub struct SetInterceptDragsResult {}

    impl crate::ToValue for SetInterceptDragsResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent>
        DispatchKeyEvent(DispatchKeyEventParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent>
        DispatchMouseEvent(DispatchMouseEventParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchTouchEvent>
        DispatchTouchEvent(DispatchTouchEventParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-emulateTouchFromMouseEvent>
        EmulateTouchFromMouseEvent(EmulateTouchFromMouseEventParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-insertText>
        InsertText(InsertTextParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-setInterceptDrags>
        SetInterceptDrags(SetInterceptDragsParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "dispatchKeyEvent" => params_of(params).map(Self::DispatchKeyEvent),
                "dispatchMouseEvent" => params_of(params).map(Self::DispatchMouseEvent),
                "dispatchTouchEvent" => params_of(params).map(Self::DispatchTouchEvent),
                "emulateTouchFromMouseEvent" => {
                    params_of(params).map(Self::EmulateTouchFromMouseEvent)
                }
                "insertText" => params_of(params).map(Self::InsertText),
                "setInterceptDrags" => params_of(params).map(Self::SetInterceptDrags),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod inspector {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {}

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed>
    #[derive(Clone)]
    pub struct TargetCrashedEvent {}

    impl crate::ToValue for TargetCrashedEvent {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetReloadedAfterCrash>
    #[derive(Clone)]
    pub struct TargetReloadedAfterCrashEvent {}

    impl crate::ToValue for TargetReloadedAfterCrashEvent {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-enable>
        Enable(EnableParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod io {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/IO/#type-StreamHandle>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct StreamHandle(pub String);

    impl crate::ToValue for StreamHandle {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }
}

#[rustfmt::skip]
pub mod log {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Log/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Log/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Log/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {}

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Log/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Log/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Log/#method-enable>
        Enable(EnableParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod network {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-AdProvenance>
    #[derive(Clone)]
    pub struct AdProvenance {
        pub filterlist_rule: Option<String>,
        pub ad_script_ancestry: Option<AdAncestry>,
    }

    impl crate::ToValue for AdProvenance {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "filterlistRule", self.filterlist_rule.as_ref());
            crate::put_opt(&mut map, "adScriptAncestry", self.ad_script_ancestry.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-AdAncestry>
    #[derive(Clone)]
    pub struct AdAncestry {
        pub ancestry_chain: Vec<AdScriptIdentifier>,
        pub root_script_filterlist_rule: Option<String>,
    }

    impl crate::ToValue for AdAncestry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "ancestryChain", &self.ancestry_chain);
            crate::put_opt(&mut map, "rootScriptFilterlistRule", self.root_script_filterlist_rule.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-AdScriptIdentifier>
    #[derive(Clone)]
    pub struct AdScriptIdentifier {
        pub script_id: super::runtime::ScriptId,
        pub debugger_id: super::runtime::UniqueDebuggerId,
        pub name: String,
    }

    impl crate::ToValue for AdScriptIdentifier {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "scriptId", &self.script_id);
            crate::put_val(&mut map, "debuggerId", &self.debugger_id);
            crate::put_val(&mut map, "name", &self.name);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ResourceType {
        Document,
        Stylesheet,
        Image,
        Media,
        Font,
        Script,
        TextTrack,
        Xhr,
        Fetch,
        Prefetch,
        EventSource,
        WebSocket,
        Manifest,
        SignedExchange,
        Ping,
        CspViolationReport,
        Preflight,
        FedCm,
        EmailVerification,
        Other,
    }

    impl crate::FromValue for ResourceType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Document" => Ok(Self::Document),
                "Stylesheet" => Ok(Self::Stylesheet),
                "Image" => Ok(Self::Image),
                "Media" => Ok(Self::Media),
                "Font" => Ok(Self::Font),
                "Script" => Ok(Self::Script),
                "TextTrack" => Ok(Self::TextTrack),
                "XHR" => Ok(Self::Xhr),
                "Fetch" => Ok(Self::Fetch),
                "Prefetch" => Ok(Self::Prefetch),
                "EventSource" => Ok(Self::EventSource),
                "WebSocket" => Ok(Self::WebSocket),
                "Manifest" => Ok(Self::Manifest),
                "SignedExchange" => Ok(Self::SignedExchange),
                "Ping" => Ok(Self::Ping),
                "CSPViolationReport" => Ok(Self::CspViolationReport),
                "Preflight" => Ok(Self::Preflight),
                "FedCM" => Ok(Self::FedCm),
                "EmailVerification" => Ok(Self::EmailVerification),
                "Other" => Ok(Self::Other),
                _ => Err(crate::err("invalid ResourceType")),
            }
        }
    }

    impl crate::ToValue for ResourceType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Document => "Document",
                Self::Stylesheet => "Stylesheet",
                Self::Image => "Image",
                Self::Media => "Media",
                Self::Font => "Font",
                Self::Script => "Script",
                Self::TextTrack => "TextTrack",
                Self::Xhr => "XHR",
                Self::Fetch => "Fetch",
                Self::Prefetch => "Prefetch",
                Self::EventSource => "EventSource",
                Self::WebSocket => "WebSocket",
                Self::Manifest => "Manifest",
                Self::SignedExchange => "SignedExchange",
                Self::Ping => "Ping",
                Self::CspViolationReport => "CSPViolationReport",
                Self::Preflight => "Preflight",
                Self::FedCm => "FedCM",
                Self::EmailVerification => "EmailVerification",
                Self::Other => "Other",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ErrorReason>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ErrorReason {
        Failed,
        Aborted,
        TimedOut,
        AccessDenied,
        ConnectionClosed,
        ConnectionReset,
        ConnectionRefused,
        ConnectionAborted,
        ConnectionFailed,
        NameNotResolved,
        InternetDisconnected,
        AddressUnreachable,
        BlockedByClient,
        BlockedByResponse,
    }

    impl crate::FromValue for ErrorReason {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Failed" => Ok(Self::Failed),
                "Aborted" => Ok(Self::Aborted),
                "TimedOut" => Ok(Self::TimedOut),
                "AccessDenied" => Ok(Self::AccessDenied),
                "ConnectionClosed" => Ok(Self::ConnectionClosed),
                "ConnectionReset" => Ok(Self::ConnectionReset),
                "ConnectionRefused" => Ok(Self::ConnectionRefused),
                "ConnectionAborted" => Ok(Self::ConnectionAborted),
                "ConnectionFailed" => Ok(Self::ConnectionFailed),
                "NameNotResolved" => Ok(Self::NameNotResolved),
                "InternetDisconnected" => Ok(Self::InternetDisconnected),
                "AddressUnreachable" => Ok(Self::AddressUnreachable),
                "BlockedByClient" => Ok(Self::BlockedByClient),
                "BlockedByResponse" => Ok(Self::BlockedByResponse),
                _ => Err(crate::err("invalid ErrorReason")),
            }
        }
    }

    impl crate::ToValue for ErrorReason {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Failed => "Failed",
                Self::Aborted => "Aborted",
                Self::TimedOut => "TimedOut",
                Self::AccessDenied => "AccessDenied",
                Self::ConnectionClosed => "ConnectionClosed",
                Self::ConnectionReset => "ConnectionReset",
                Self::ConnectionRefused => "ConnectionRefused",
                Self::ConnectionAborted => "ConnectionAborted",
                Self::ConnectionFailed => "ConnectionFailed",
                Self::NameNotResolved => "NameNotResolved",
                Self::InternetDisconnected => "InternetDisconnected",
                Self::AddressUnreachable => "AddressUnreachable",
                Self::BlockedByClient => "BlockedByClient",
                Self::BlockedByResponse => "BlockedByResponse",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCache>
    #[derive(Clone)]
    pub struct ClearBrowserCacheParams {}

    impl crate::FromValue for ClearBrowserCacheParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCache>
    #[derive(Clone)]
    pub struct ClearBrowserCacheResult {}

    impl crate::ToValue for ClearBrowserCacheResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCookies>
    #[derive(Clone)]
    pub struct ClearBrowserCookiesParams {}

    impl crate::FromValue for ClearBrowserCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCookies>
    #[derive(Clone)]
    pub struct ClearBrowserCookiesResult {}

    impl crate::ToValue for ClearBrowserCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-deleteCookies>
    #[derive(Clone)]
    pub struct DeleteCookiesParams {
        pub name: String,
        pub url: Option<String>,
        pub domain: Option<String>,
        pub path: Option<String>,
        pub partition_key: Option<CookiePartitionKey>,
    }

    impl crate::FromValue for DeleteCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                url: crate::opt_parse(map, "url")?,
                domain: crate::opt_parse(map, "domain")?,
                path: crate::opt_parse(map, "path")?,
                partition_key: crate::opt_parse(map, "partitionKey")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CookiePartitionKey>
    #[derive(Clone)]
    pub struct CookiePartitionKey {
        pub top_level_site: String,
        pub has_cross_site_ancestor: bool,
    }

    impl crate::FromValue for CookiePartitionKey {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                top_level_site: crate::req_parse(map, "topLevelSite")?,
                has_cross_site_ancestor: crate::req_parse(map, "hasCrossSiteAncestor")?,
            })
        }
    }

    impl crate::ToValue for CookiePartitionKey {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "topLevelSite", &self.top_level_site);
            crate::put_val(&mut map, "hasCrossSiteAncestor", &self.has_cross_site_ancestor);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-deleteCookies>
    #[derive(Clone)]
    pub struct DeleteCookiesResult {}

    impl crate::ToValue for DeleteCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {
        pub max_total_buffer_size: Option<i64>,
        pub max_resource_buffer_size: Option<i64>,
        pub max_post_data_size: Option<i64>,
        pub report_direct_socket_traffic: Option<bool>,
        pub enable_durable_messages: Option<bool>,
    }

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                max_total_buffer_size: crate::opt_parse(map, "maxTotalBufferSize")?,
                max_resource_buffer_size: crate::opt_parse(map, "maxResourceBufferSize")?,
                max_post_data_size: crate::opt_parse(map, "maxPostDataSize")?,
                report_direct_socket_traffic: crate::opt_parse(map, "reportDirectSocketTraffic")?,
                enable_durable_messages: crate::opt_parse(map, "enableDurableMessages")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getAllCookies>
    #[derive(Clone)]
    pub struct GetAllCookiesParams {}

    impl crate::FromValue for GetAllCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getAllCookies>
    #[derive(Clone)]
    pub struct GetAllCookiesResult {
        pub cookies: Vec<Cookie>,
    }

    impl crate::ToValue for GetAllCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "cookies", &self.cookies);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Cookie>
    #[derive(Clone)]
    pub struct Cookie {
        pub name: String,
        pub value: String,
        pub domain: String,
        pub path: String,
        pub expires: f64,
        pub size: i64,
        pub http_only: bool,
        pub secure: bool,
        pub session: bool,
        pub same_site: Option<CookieSameSite>,
        pub priority: CookiePriority,
        pub source_scheme: CookieSourceScheme,
        pub source_port: i64,
        pub partition_key: Option<CookiePartitionKey>,
        pub partition_key_opaque: Option<bool>,
    }

    impl crate::ToValue for Cookie {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "value", &self.value);
            crate::put_val(&mut map, "domain", &self.domain);
            crate::put_val(&mut map, "path", &self.path);
            crate::put_val(&mut map, "expires", &self.expires);
            crate::put_val(&mut map, "size", &self.size);
            crate::put_val(&mut map, "httpOnly", &self.http_only);
            crate::put_val(&mut map, "secure", &self.secure);
            crate::put_val(&mut map, "session", &self.session);
            crate::put_opt(&mut map, "sameSite", self.same_site.as_ref());
            crate::put_val(&mut map, "priority", &self.priority);
            crate::put_val(&mut map, "sourceScheme", &self.source_scheme);
            crate::put_val(&mut map, "sourcePort", &self.source_port);
            crate::put_opt(&mut map, "partitionKey", self.partition_key.as_ref());
            crate::put_opt(&mut map, "partitionKeyOpaque", self.partition_key_opaque.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CookieSameSite>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CookieSameSite {
        Strict,
        Lax,
        None,
    }

    impl crate::FromValue for CookieSameSite {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Strict" => Ok(Self::Strict),
                "Lax" => Ok(Self::Lax),
                "None" => Ok(Self::None),
                _ => Err(crate::err("invalid CookieSameSite")),
            }
        }
    }

    impl crate::ToValue for CookieSameSite {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Strict => "Strict",
                Self::Lax => "Lax",
                Self::None => "None",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CookiePriority>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CookiePriority {
        Low,
        Medium,
        High,
    }

    impl crate::FromValue for CookiePriority {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Low" => Ok(Self::Low),
                "Medium" => Ok(Self::Medium),
                "High" => Ok(Self::High),
                _ => Err(crate::err("invalid CookiePriority")),
            }
        }
    }

    impl crate::ToValue for CookiePriority {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Low => "Low",
                Self::Medium => "Medium",
                Self::High => "High",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CookieSourceScheme>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CookieSourceScheme {
        Unset,
        NonSecure,
        Secure,
    }

    impl crate::FromValue for CookieSourceScheme {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "Unset" => Ok(Self::Unset),
                "NonSecure" => Ok(Self::NonSecure),
                "Secure" => Ok(Self::Secure),
                _ => Err(crate::err("invalid CookieSourceScheme")),
            }
        }
    }

    impl crate::ToValue for CookieSourceScheme {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Unset => "Unset",
                Self::NonSecure => "NonSecure",
                Self::Secure => "Secure",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getCookies>
    #[derive(Clone)]
    pub struct GetCookiesParams {
        pub urls: Option<Vec<String>>,
    }

    impl crate::FromValue for GetCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                urls: crate::opt_parse(map, "urls")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getCookies>
    #[derive(Clone)]
    pub struct GetCookiesResult {
        pub cookies: Vec<Cookie>,
    }

    impl crate::ToValue for GetCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "cookies", &self.cookies);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getRequestPostData>
    #[derive(Clone)]
    pub struct GetRequestPostDataParams {
        pub request_id: RequestId,
    }

    impl crate::FromValue for GetRequestPostDataParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-RequestId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct RequestId(pub String);

    impl crate::FromValue for RequestId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for RequestId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getRequestPostData>
    #[derive(Clone)]
    pub struct GetRequestPostDataResult {
        pub post_data: String,
        pub base_64_encoded: bool,
    }

    impl crate::ToValue for GetRequestPostDataResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "postData", &self.post_data);
            crate::put_val(&mut map, "base64Encoded", &self.base_64_encoded);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getResponseBody>
    #[derive(Clone)]
    pub struct GetResponseBodyParams {
        pub request_id: RequestId,
    }

    impl crate::FromValue for GetResponseBodyParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request_id: crate::req_parse(map, "requestId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getResponseBody>
    #[derive(Clone)]
    pub struct GetResponseBodyResult {
        pub body: String,
        pub base_64_encoded: bool,
    }

    impl crate::ToValue for GetResponseBodyResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "body", &self.body);
            crate::put_val(&mut map, "base64Encoded", &self.base_64_encoded);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBlockedURLs>
    #[derive(Clone)]
    pub struct SetBlockedUrLsParams {
        pub url_patterns: Option<Vec<BlockPattern>>,
        pub urls: Option<Vec<String>>,
    }

    impl crate::FromValue for SetBlockedUrLsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                url_patterns: crate::opt_parse(map, "urlPatterns")?,
                urls: crate::opt_parse(map, "urls")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-BlockPattern>
    #[derive(Clone)]
    pub struct BlockPattern {
        pub url_pattern: String,
        pub block: bool,
    }

    impl crate::FromValue for BlockPattern {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                url_pattern: crate::req_parse(map, "urlPattern")?,
                block: crate::req_parse(map, "block")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBlockedURLs>
    #[derive(Clone)]
    pub struct SetBlockedUrLsResult {}

    impl crate::ToValue for SetBlockedUrLsResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBypassServiceWorker>
    #[derive(Clone)]
    pub struct SetBypassServiceWorkerParams {
        pub bypass: bool,
    }

    impl crate::FromValue for SetBypassServiceWorkerParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                bypass: crate::req_parse(map, "bypass")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBypassServiceWorker>
    #[derive(Clone)]
    pub struct SetBypassServiceWorkerResult {}

    impl crate::ToValue for SetBypassServiceWorkerResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCacheDisabled>
    #[derive(Clone)]
    pub struct SetCacheDisabledParams {
        pub cache_disabled: bool,
    }

    impl crate::FromValue for SetCacheDisabledParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                cache_disabled: crate::req_parse(map, "cacheDisabled")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCacheDisabled>
    #[derive(Clone)]
    pub struct SetCacheDisabledResult {}

    impl crate::ToValue for SetCacheDisabledResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookie>
    #[derive(Clone)]
    pub struct SetCookieParams {
        pub name: String,
        pub value: String,
        pub url: Option<String>,
        pub domain: Option<String>,
        pub path: Option<String>,
        pub secure: Option<bool>,
        pub http_only: Option<bool>,
        pub same_site: Option<CookieSameSite>,
        pub expires: Option<TimeSinceEpoch>,
        pub priority: Option<CookiePriority>,
        pub source_scheme: Option<CookieSourceScheme>,
        pub source_port: Option<i64>,
        pub partition_key: Option<CookiePartitionKey>,
    }

    impl crate::FromValue for SetCookieParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
                url: crate::opt_parse(map, "url")?,
                domain: crate::opt_parse(map, "domain")?,
                path: crate::opt_parse(map, "path")?,
                secure: crate::opt_parse(map, "secure")?,
                http_only: crate::opt_parse(map, "httpOnly")?,
                same_site: crate::opt_parse(map, "sameSite")?,
                expires: crate::opt_parse(map, "expires")?,
                priority: crate::opt_parse(map, "priority")?,
                source_scheme: crate::opt_parse(map, "sourceScheme")?,
                source_port: crate::opt_parse(map, "sourcePort")?,
                partition_key: crate::opt_parse(map, "partitionKey")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-TimeSinceEpoch>
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TimeSinceEpoch(pub f64);

    impl crate::FromValue for TimeSinceEpoch {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for TimeSinceEpoch {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookie>
    #[derive(Clone)]
    pub struct SetCookieResult {
        pub success: bool,
    }

    impl crate::ToValue for SetCookieResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "success", &self.success);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookies>
    #[derive(Clone)]
    pub struct SetCookiesParams {
        pub cookies: Vec<CookieParam>,
    }

    impl crate::FromValue for SetCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                cookies: crate::req_parse(map, "cookies")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CookieParam>
    #[derive(Clone)]
    pub struct CookieParam {
        pub name: String,
        pub value: String,
        pub url: Option<String>,
        pub domain: Option<String>,
        pub path: Option<String>,
        pub secure: Option<bool>,
        pub http_only: Option<bool>,
        pub same_site: Option<CookieSameSite>,
        pub expires: Option<TimeSinceEpoch>,
        pub priority: Option<CookiePriority>,
        pub source_scheme: Option<CookieSourceScheme>,
        pub source_port: Option<i64>,
        pub partition_key: Option<CookiePartitionKey>,
    }

    impl crate::FromValue for CookieParam {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
                url: crate::opt_parse(map, "url")?,
                domain: crate::opt_parse(map, "domain")?,
                path: crate::opt_parse(map, "path")?,
                secure: crate::opt_parse(map, "secure")?,
                http_only: crate::opt_parse(map, "httpOnly")?,
                same_site: crate::opt_parse(map, "sameSite")?,
                expires: crate::opt_parse(map, "expires")?,
                priority: crate::opt_parse(map, "priority")?,
                source_scheme: crate::opt_parse(map, "sourceScheme")?,
                source_port: crate::opt_parse(map, "sourcePort")?,
                partition_key: crate::opt_parse(map, "partitionKey")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookies>
    #[derive(Clone)]
    pub struct SetCookiesResult {}

    impl crate::ToValue for SetCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders>
    #[derive(Clone)]
    pub struct SetExtraHttpHeadersParams {
        pub headers: Headers,
    }

    impl crate::FromValue for SetExtraHttpHeadersParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                headers: crate::req_parse(map, "headers")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Headers>
    pub type Headers = serde_json::Map<String, serde_json::Value>;

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders>
    #[derive(Clone)]
    pub struct SetExtraHttpHeadersResult {}

    impl crate::ToValue for SetExtraHttpHeadersResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setUserAgentOverride>
    #[derive(Clone)]
    pub struct SetUserAgentOverrideParams {
        pub user_agent: String,
        pub accept_language: Option<String>,
        pub platform: Option<String>,
        pub user_agent_metadata: Option<super::emulation::UserAgentMetadata>,
    }

    impl crate::FromValue for SetUserAgentOverrideParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                user_agent: crate::req_parse(map, "userAgent")?,
                accept_language: crate::opt_parse(map, "acceptLanguage")?,
                platform: crate::opt_parse(map, "platform")?,
                user_agent_metadata: crate::opt_parse(map, "userAgentMetadata")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setUserAgentOverride>
    #[derive(Clone)]
    pub struct SetUserAgentOverrideResult {}

    impl crate::ToValue for SetUserAgentOverrideResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-LoaderId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct LoaderId(pub String);

    impl crate::FromValue for LoaderId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for LoaderId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Request>
    #[derive(Clone)]
    pub struct Request {
        pub url: String,
        pub url_fragment: Option<String>,
        pub method: String,
        pub headers: Headers,
        pub post_data: Option<String>,
        pub has_post_data: Option<bool>,
        pub post_data_entries: Option<Vec<PostDataEntry>>,
        pub mixed_content_type: Option<super::security::MixedContentType>,
        pub initial_priority: ResourcePriority,
        pub referrer_policy: RequestReferrerPolicy,
        pub is_link_preload: Option<bool>,
        pub trust_token_params: Option<TrustTokenParams>,
        pub is_same_site: Option<bool>,
        pub is_ad_related: Option<bool>,
        pub ad_provenance: Option<AdProvenance>,
    }

    impl crate::ToValue for Request {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "urlFragment", self.url_fragment.as_ref());
            crate::put_val(&mut map, "method", &self.method);
            crate::put_val(&mut map, "headers", &self.headers);
            crate::put_opt(&mut map, "postData", self.post_data.as_ref());
            crate::put_opt(&mut map, "hasPostData", self.has_post_data.as_ref());
            crate::put_opt(&mut map, "postDataEntries", self.post_data_entries.as_ref());
            crate::put_opt(&mut map, "mixedContentType", self.mixed_content_type.as_ref());
            crate::put_val(&mut map, "initialPriority", &self.initial_priority);
            crate::put_val(&mut map, "referrerPolicy", &self.referrer_policy);
            crate::put_opt(&mut map, "isLinkPreload", self.is_link_preload.as_ref());
            crate::put_opt(&mut map, "trustTokenParams", self.trust_token_params.as_ref());
            crate::put_opt(&mut map, "isSameSite", self.is_same_site.as_ref());
            crate::put_opt(&mut map, "isAdRelated", self.is_ad_related.as_ref());
            crate::put_opt(&mut map, "adProvenance", self.ad_provenance.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-PostDataEntry>
    #[derive(Clone)]
    pub struct PostDataEntry {
        pub bytes: Option<String>,
    }

    impl crate::ToValue for PostDataEntry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "bytes", self.bytes.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourcePriority>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ResourcePriority {
        VeryLow,
        Low,
        Medium,
        High,
        VeryHigh,
    }

    impl crate::ToValue for ResourcePriority {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::VeryLow => "VeryLow",
                Self::Low => "Low",
                Self::Medium => "Medium",
                Self::High => "High",
                Self::VeryHigh => "VeryHigh",
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RequestReferrerPolicy {
        UnsafeUrl,
        NoReferrerWhenDowngrade,
        NoReferrer,
        Origin,
        OriginWhenCrossOrigin,
        SameOrigin,
        StrictOrigin,
        StrictOriginWhenCrossOrigin,
    }

    impl crate::ToValue for RequestReferrerPolicy {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::UnsafeUrl => "unsafe-url",
                Self::NoReferrerWhenDowngrade => "no-referrer-when-downgrade",
                Self::NoReferrer => "no-referrer",
                Self::Origin => "origin",
                Self::OriginWhenCrossOrigin => "origin-when-cross-origin",
                Self::SameOrigin => "same-origin",
                Self::StrictOrigin => "strict-origin",
                Self::StrictOriginWhenCrossOrigin => "strict-origin-when-cross-origin",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-TrustTokenParams>
    #[derive(Clone)]
    pub struct TrustTokenParams {
        pub operation: TrustTokenOperationType,
        pub refresh_policy: TrustTokenParamsRefreshPolicy,
        pub issuers: Option<Vec<String>>,
    }

    impl crate::ToValue for TrustTokenParams {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "operation", &self.operation);
            crate::put_val(&mut map, "refreshPolicy", &self.refresh_policy);
            crate::put_opt(&mut map, "issuers", self.issuers.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-TrustTokenOperationType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum TrustTokenOperationType {
        Issuance,
        Redemption,
        Signing,
    }

    impl crate::ToValue for TrustTokenOperationType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Issuance => "Issuance",
                Self::Redemption => "Redemption",
                Self::Signing => "Signing",
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum TrustTokenParamsRefreshPolicy {
        UseCached,
        Refresh,
    }

    impl crate::ToValue for TrustTokenParamsRefreshPolicy {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::UseCached => "UseCached",
                Self::Refresh => "Refresh",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-loadingFailed>
    #[derive(Clone)]
    pub struct LoadingFailedEvent {
        pub request_id: RequestId,
        pub timestamp: MonotonicTime,
        pub r#type: ResourceType,
        pub error_text: String,
        pub canceled: Option<bool>,
        pub blocked_reason: Option<BlockedReason>,
        pub cors_error_status: Option<CorsErrorStatus>,
    }

    impl crate::ToValue for LoadingFailedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestId", &self.request_id);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "errorText", &self.error_text);
            crate::put_opt(&mut map, "canceled", self.canceled.as_ref());
            crate::put_opt(&mut map, "blockedReason", self.blocked_reason.as_ref());
            crate::put_opt(&mut map, "corsErrorStatus", self.cors_error_status.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-MonotonicTime>
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct MonotonicTime(pub f64);

    impl crate::ToValue for MonotonicTime {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-BlockedReason>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum BlockedReason {
        Other,
        Csp,
        MixedContent,
        Origin,
        Inspector,
        Integrity,
        SubresourceFilter,
        ContentType,
        CoepFrameResourceNeedsCoepHeader,
        CoopSandboxedIframeCannotNavigateToCoopPage,
        CorpNotSameOrigin,
        CorpNotSameOriginAfterDefaultedToSameOriginByCoep,
        CorpNotSameOriginAfterDefaultedToSameOriginByDip,
        CorpNotSameOriginAfterDefaultedToSameOriginByCoepAndDip,
        CorpNotSameSite,
        SriMessageSignatureMismatch,
    }

    impl crate::ToValue for BlockedReason {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Other => "other",
                Self::Csp => "csp",
                Self::MixedContent => "mixed-content",
                Self::Origin => "origin",
                Self::Inspector => "inspector",
                Self::Integrity => "integrity",
                Self::SubresourceFilter => "subresource-filter",
                Self::ContentType => "content-type",
                Self::CoepFrameResourceNeedsCoepHeader => "coep-frame-resource-needs-coep-header",
                Self::CoopSandboxedIframeCannotNavigateToCoopPage => "coop-sandboxed-iframe-cannot-navigate-to-coop-page",
                Self::CorpNotSameOrigin => "corp-not-same-origin",
                Self::CorpNotSameOriginAfterDefaultedToSameOriginByCoep => "corp-not-same-origin-after-defaulted-to-same-origin-by-coep",
                Self::CorpNotSameOriginAfterDefaultedToSameOriginByDip => "corp-not-same-origin-after-defaulted-to-same-origin-by-dip",
                Self::CorpNotSameOriginAfterDefaultedToSameOriginByCoepAndDip => "corp-not-same-origin-after-defaulted-to-same-origin-by-coep-and-dip",
                Self::CorpNotSameSite => "corp-not-same-site",
                Self::SriMessageSignatureMismatch => "sri-message-signature-mismatch",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CorsErrorStatus>
    #[derive(Clone)]
    pub struct CorsErrorStatus {
        pub cors_error: CorsError,
        pub failed_parameter: String,
    }

    impl crate::ToValue for CorsErrorStatus {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "corsError", &self.cors_error);
            crate::put_val(&mut map, "failedParameter", &self.failed_parameter);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CorsError>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CorsError {
        DisallowedByMode,
        InvalidResponse,
        WildcardOriginNotAllowed,
        MissingAllowOriginHeader,
        MultipleAllowOriginValues,
        InvalidAllowOriginValue,
        AllowOriginMismatch,
        InvalidAllowCredentials,
        CorsDisabledScheme,
        PreflightInvalidStatus,
        PreflightDisallowedRedirect,
        PreflightWildcardOriginNotAllowed,
        PreflightMissingAllowOriginHeader,
        PreflightMultipleAllowOriginValues,
        PreflightInvalidAllowOriginValue,
        PreflightAllowOriginMismatch,
        PreflightInvalidAllowCredentials,
        PreflightMissingAllowExternal,
        PreflightInvalidAllowExternal,
        InvalidAllowMethodsPreflightResponse,
        InvalidAllowHeadersPreflightResponse,
        MethodDisallowedByPreflightResponse,
        HeaderDisallowedByPreflightResponse,
        RedirectContainsCredentials,
        InsecureLocalNetwork,
        InvalidLocalNetworkAccess,
        NoCorsRedirectModeNotFollow,
        LocalNetworkAccessPermissionDenied,
    }

    impl crate::ToValue for CorsError {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::DisallowedByMode => "DisallowedByMode",
                Self::InvalidResponse => "InvalidResponse",
                Self::WildcardOriginNotAllowed => "WildcardOriginNotAllowed",
                Self::MissingAllowOriginHeader => "MissingAllowOriginHeader",
                Self::MultipleAllowOriginValues => "MultipleAllowOriginValues",
                Self::InvalidAllowOriginValue => "InvalidAllowOriginValue",
                Self::AllowOriginMismatch => "AllowOriginMismatch",
                Self::InvalidAllowCredentials => "InvalidAllowCredentials",
                Self::CorsDisabledScheme => "CorsDisabledScheme",
                Self::PreflightInvalidStatus => "PreflightInvalidStatus",
                Self::PreflightDisallowedRedirect => "PreflightDisallowedRedirect",
                Self::PreflightWildcardOriginNotAllowed => "PreflightWildcardOriginNotAllowed",
                Self::PreflightMissingAllowOriginHeader => "PreflightMissingAllowOriginHeader",
                Self::PreflightMultipleAllowOriginValues => "PreflightMultipleAllowOriginValues",
                Self::PreflightInvalidAllowOriginValue => "PreflightInvalidAllowOriginValue",
                Self::PreflightAllowOriginMismatch => "PreflightAllowOriginMismatch",
                Self::PreflightInvalidAllowCredentials => "PreflightInvalidAllowCredentials",
                Self::PreflightMissingAllowExternal => "PreflightMissingAllowExternal",
                Self::PreflightInvalidAllowExternal => "PreflightInvalidAllowExternal",
                Self::InvalidAllowMethodsPreflightResponse => "InvalidAllowMethodsPreflightResponse",
                Self::InvalidAllowHeadersPreflightResponse => "InvalidAllowHeadersPreflightResponse",
                Self::MethodDisallowedByPreflightResponse => "MethodDisallowedByPreflightResponse",
                Self::HeaderDisallowedByPreflightResponse => "HeaderDisallowedByPreflightResponse",
                Self::RedirectContainsCredentials => "RedirectContainsCredentials",
                Self::InsecureLocalNetwork => "InsecureLocalNetwork",
                Self::InvalidLocalNetworkAccess => "InvalidLocalNetworkAccess",
                Self::NoCorsRedirectModeNotFollow => "NoCorsRedirectModeNotFollow",
                Self::LocalNetworkAccessPermissionDenied => "LocalNetworkAccessPermissionDenied",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-loadingFinished>
    #[derive(Clone)]
    pub struct LoadingFinishedEvent {
        pub request_id: RequestId,
        pub timestamp: MonotonicTime,
        pub encoded_data_length: f64,
        pub encoded_body_length: Option<f64>,
    }

    impl crate::ToValue for LoadingFinishedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestId", &self.request_id);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "encodedDataLength", &self.encoded_data_length);
            crate::put_opt(&mut map, "encodedBodyLength", self.encoded_body_length.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-requestWillBeSent>
    #[derive(Clone)]
    pub struct RequestWillBeSentEvent {
        pub request_id: RequestId,
        pub loader_id: LoaderId,
        pub document_url: String,
        pub request: Request,
        pub timestamp: MonotonicTime,
        pub wall_time: TimeSinceEpoch,
        pub initiator: Initiator,
        pub redirect_has_extra_info: bool,
        pub redirect_response: Option<Response>,
        pub r#type: Option<ResourceType>,
        pub frame_id: Option<super::page::FrameId>,
        pub has_user_gesture: Option<bool>,
        pub render_blocking_behavior: Option<RenderBlockingBehavior>,
    }

    impl crate::ToValue for RequestWillBeSentEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestId", &self.request_id);
            crate::put_val(&mut map, "loaderId", &self.loader_id);
            crate::put_val(&mut map, "documentURL", &self.document_url);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "wallTime", &self.wall_time);
            crate::put_val(&mut map, "initiator", &self.initiator);
            crate::put_val(&mut map, "redirectHasExtraInfo", &self.redirect_has_extra_info);
            crate::put_opt(&mut map, "redirectResponse", self.redirect_response.as_ref());
            crate::put_opt(&mut map, "type", self.r#type.as_ref());
            crate::put_opt(&mut map, "frameId", self.frame_id.as_ref());
            crate::put_opt(&mut map, "hasUserGesture", self.has_user_gesture.as_ref());
            crate::put_opt(&mut map, "renderBlockingBehavior", self.render_blocking_behavior.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Initiator>
    #[derive(Clone)]
    pub struct Initiator {
        pub r#type: InitiatorType,
        pub stack: Option<super::runtime::StackTrace>,
        pub url: Option<String>,
        pub line_number: Option<f64>,
        pub column_number: Option<f64>,
        pub request_id: Option<RequestId>,
    }

    impl crate::ToValue for Initiator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "stack", self.stack.as_ref());
            crate::put_opt(&mut map, "url", self.url.as_ref());
            crate::put_opt(&mut map, "lineNumber", self.line_number.as_ref());
            crate::put_opt(&mut map, "columnNumber", self.column_number.as_ref());
            crate::put_opt(&mut map, "requestId", self.request_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum InitiatorType {
        Parser,
        Script,
        Preload,
        SignedExchange,
        Preflight,
        FedCm,
        EmailVerification,
        Other,
    }

    impl crate::ToValue for InitiatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Parser => "parser",
                Self::Script => "script",
                Self::Preload => "preload",
                Self::SignedExchange => "SignedExchange",
                Self::Preflight => "preflight",
                Self::FedCm => "FedCM",
                Self::EmailVerification => "EmailVerification",
                Self::Other => "other",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Response>
    #[derive(Clone)]
    pub struct Response {
        pub url: String,
        pub status: i64,
        pub status_text: String,
        pub headers: Headers,
        pub headers_text: Option<String>,
        pub mime_type: String,
        pub charset: String,
        pub request_headers: Option<Headers>,
        pub request_headers_text: Option<String>,
        pub connection_reused: bool,
        pub connection_id: f64,
        pub remote_ip_address: Option<String>,
        pub remote_port: Option<i64>,
        pub from_disk_cache: Option<bool>,
        pub from_service_worker: Option<bool>,
        pub from_prefetch_cache: Option<bool>,
        pub from_early_hints: Option<bool>,
        pub service_worker_router_info: Option<ServiceWorkerRouterInfo>,
        pub encoded_data_length: f64,
        pub timing: Option<ResourceTiming>,
        pub service_worker_response_source: Option<ServiceWorkerResponseSource>,
        pub response_time: Option<TimeSinceEpoch>,
        pub cache_storage_cache_name: Option<String>,
        pub protocol: Option<String>,
        pub alternate_protocol_usage: Option<AlternateProtocolUsage>,
        pub security_state: super::security::SecurityState,
        pub security_details: Option<SecurityDetails>,
    }

    impl crate::ToValue for Response {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "status", &self.status);
            crate::put_val(&mut map, "statusText", &self.status_text);
            crate::put_val(&mut map, "headers", &self.headers);
            crate::put_opt(&mut map, "headersText", self.headers_text.as_ref());
            crate::put_val(&mut map, "mimeType", &self.mime_type);
            crate::put_val(&mut map, "charset", &self.charset);
            crate::put_opt(&mut map, "requestHeaders", self.request_headers.as_ref());
            crate::put_opt(&mut map, "requestHeadersText", self.request_headers_text.as_ref());
            crate::put_val(&mut map, "connectionReused", &self.connection_reused);
            crate::put_val(&mut map, "connectionId", &self.connection_id);
            crate::put_opt(&mut map, "remoteIPAddress", self.remote_ip_address.as_ref());
            crate::put_opt(&mut map, "remotePort", self.remote_port.as_ref());
            crate::put_opt(&mut map, "fromDiskCache", self.from_disk_cache.as_ref());
            crate::put_opt(&mut map, "fromServiceWorker", self.from_service_worker.as_ref());
            crate::put_opt(&mut map, "fromPrefetchCache", self.from_prefetch_cache.as_ref());
            crate::put_opt(&mut map, "fromEarlyHints", self.from_early_hints.as_ref());
            crate::put_opt(&mut map, "serviceWorkerRouterInfo", self.service_worker_router_info.as_ref());
            crate::put_val(&mut map, "encodedDataLength", &self.encoded_data_length);
            crate::put_opt(&mut map, "timing", self.timing.as_ref());
            crate::put_opt(&mut map, "serviceWorkerResponseSource", self.service_worker_response_source.as_ref());
            crate::put_opt(&mut map, "responseTime", self.response_time.as_ref());
            crate::put_opt(&mut map, "cacheStorageCacheName", self.cache_storage_cache_name.as_ref());
            crate::put_opt(&mut map, "protocol", self.protocol.as_ref());
            crate::put_opt(&mut map, "alternateProtocolUsage", self.alternate_protocol_usage.as_ref());
            crate::put_val(&mut map, "securityState", &self.security_state);
            crate::put_opt(&mut map, "securityDetails", self.security_details.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ServiceWorkerRouterInfo>
    #[derive(Clone)]
    pub struct ServiceWorkerRouterInfo {
        pub rule_id_matched: Option<i64>,
        pub matched_source_type: Option<ServiceWorkerRouterSource>,
        pub actual_source_type: Option<ServiceWorkerRouterSource>,
    }

    impl crate::ToValue for ServiceWorkerRouterInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "ruleIdMatched", self.rule_id_matched.as_ref());
            crate::put_opt(&mut map, "matchedSourceType", self.matched_source_type.as_ref());
            crate::put_opt(&mut map, "actualSourceType", self.actual_source_type.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ServiceWorkerRouterSource>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ServiceWorkerRouterSource {
        Network,
        Cache,
        FetchEvent,
        RaceNetworkAndFetchHandler,
        RaceNetworkAndCache,
    }

    impl crate::ToValue for ServiceWorkerRouterSource {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Network => "network",
                Self::Cache => "cache",
                Self::FetchEvent => "fetch-event",
                Self::RaceNetworkAndFetchHandler => "race-network-and-fetch-handler",
                Self::RaceNetworkAndCache => "race-network-and-cache",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceTiming>
    #[derive(Clone)]
    pub struct ResourceTiming {
        pub request_time: f64,
        pub proxy_start: f64,
        pub proxy_end: f64,
        pub dns_start: f64,
        pub dns_end: f64,
        pub connect_start: f64,
        pub connect_end: f64,
        pub ssl_start: f64,
        pub ssl_end: f64,
        pub worker_start: f64,
        pub worker_ready: f64,
        pub worker_fetch_start: f64,
        pub worker_respond_with_settled: f64,
        pub worker_router_evaluation_start: Option<f64>,
        pub worker_cache_lookup_start: Option<f64>,
        pub send_start: f64,
        pub send_end: f64,
        pub push_start: f64,
        pub push_end: f64,
        pub receive_headers_start: f64,
        pub receive_headers_end: f64,
    }

    impl crate::ToValue for ResourceTiming {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestTime", &self.request_time);
            crate::put_val(&mut map, "proxyStart", &self.proxy_start);
            crate::put_val(&mut map, "proxyEnd", &self.proxy_end);
            crate::put_val(&mut map, "dnsStart", &self.dns_start);
            crate::put_val(&mut map, "dnsEnd", &self.dns_end);
            crate::put_val(&mut map, "connectStart", &self.connect_start);
            crate::put_val(&mut map, "connectEnd", &self.connect_end);
            crate::put_val(&mut map, "sslStart", &self.ssl_start);
            crate::put_val(&mut map, "sslEnd", &self.ssl_end);
            crate::put_val(&mut map, "workerStart", &self.worker_start);
            crate::put_val(&mut map, "workerReady", &self.worker_ready);
            crate::put_val(&mut map, "workerFetchStart", &self.worker_fetch_start);
            crate::put_val(&mut map, "workerRespondWithSettled", &self.worker_respond_with_settled);
            crate::put_opt(&mut map, "workerRouterEvaluationStart", self.worker_router_evaluation_start.as_ref());
            crate::put_opt(&mut map, "workerCacheLookupStart", self.worker_cache_lookup_start.as_ref());
            crate::put_val(&mut map, "sendStart", &self.send_start);
            crate::put_val(&mut map, "sendEnd", &self.send_end);
            crate::put_val(&mut map, "pushStart", &self.push_start);
            crate::put_val(&mut map, "pushEnd", &self.push_end);
            crate::put_val(&mut map, "receiveHeadersStart", &self.receive_headers_start);
            crate::put_val(&mut map, "receiveHeadersEnd", &self.receive_headers_end);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ServiceWorkerResponseSource>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ServiceWorkerResponseSource {
        CacheStorage,
        HttpCache,
        FallbackCode,
        Network,
    }

    impl crate::ToValue for ServiceWorkerResponseSource {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::CacheStorage => "cache-storage",
                Self::HttpCache => "http-cache",
                Self::FallbackCode => "fallback-code",
                Self::Network => "network",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-AlternateProtocolUsage>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AlternateProtocolUsage {
        AlternativeJobWonWithoutRace,
        AlternativeJobWonRace,
        MainJobWonRace,
        MappingMissing,
        Broken,
        DnsAlpnH3JobWonWithoutRace,
        DnsAlpnH3JobWonRace,
        UnspecifiedReason,
    }

    impl crate::ToValue for AlternateProtocolUsage {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::AlternativeJobWonWithoutRace => "alternativeJobWonWithoutRace",
                Self::AlternativeJobWonRace => "alternativeJobWonRace",
                Self::MainJobWonRace => "mainJobWonRace",
                Self::MappingMissing => "mappingMissing",
                Self::Broken => "broken",
                Self::DnsAlpnH3JobWonWithoutRace => "dnsAlpnH3JobWonWithoutRace",
                Self::DnsAlpnH3JobWonRace => "dnsAlpnH3JobWonRace",
                Self::UnspecifiedReason => "unspecifiedReason",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-SecurityDetails>
    #[derive(Clone)]
    pub struct SecurityDetails {
        pub protocol: String,
        pub key_exchange: String,
        pub key_exchange_group: Option<String>,
        pub cipher: String,
        pub mac: Option<String>,
        pub certificate_id: super::security::CertificateId,
        pub subject_name: String,
        pub san_list: Vec<String>,
        pub issuer: String,
        pub valid_from: TimeSinceEpoch,
        pub valid_to: TimeSinceEpoch,
        pub signed_certificate_timestamp_list: Vec<SignedCertificateTimestamp>,
        pub certificate_transparency_compliance: CertificateTransparencyCompliance,
        pub server_signature_algorithm: Option<i64>,
        pub encrypted_client_hello: bool,
    }

    impl crate::ToValue for SecurityDetails {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "protocol", &self.protocol);
            crate::put_val(&mut map, "keyExchange", &self.key_exchange);
            crate::put_opt(&mut map, "keyExchangeGroup", self.key_exchange_group.as_ref());
            crate::put_val(&mut map, "cipher", &self.cipher);
            crate::put_opt(&mut map, "mac", self.mac.as_ref());
            crate::put_val(&mut map, "certificateId", &self.certificate_id);
            crate::put_val(&mut map, "subjectName", &self.subject_name);
            crate::put_val(&mut map, "sanList", &self.san_list);
            crate::put_val(&mut map, "issuer", &self.issuer);
            crate::put_val(&mut map, "validFrom", &self.valid_from);
            crate::put_val(&mut map, "validTo", &self.valid_to);
            crate::put_val(&mut map, "signedCertificateTimestampList", &self.signed_certificate_timestamp_list);
            crate::put_val(&mut map, "certificateTransparencyCompliance", &self.certificate_transparency_compliance);
            crate::put_opt(&mut map, "serverSignatureAlgorithm", self.server_signature_algorithm.as_ref());
            crate::put_val(&mut map, "encryptedClientHello", &self.encrypted_client_hello);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-SignedCertificateTimestamp>
    #[derive(Clone)]
    pub struct SignedCertificateTimestamp {
        pub status: String,
        pub origin: String,
        pub log_description: String,
        pub log_id: String,
        pub timestamp: f64,
        pub hash_algorithm: String,
        pub signature_algorithm: String,
        pub signature_data: String,
    }

    impl crate::ToValue for SignedCertificateTimestamp {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "status", &self.status);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "logDescription", &self.log_description);
            crate::put_val(&mut map, "logId", &self.log_id);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "hashAlgorithm", &self.hash_algorithm);
            crate::put_val(&mut map, "signatureAlgorithm", &self.signature_algorithm);
            crate::put_val(&mut map, "signatureData", &self.signature_data);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CertificateTransparencyCompliance>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CertificateTransparencyCompliance {
        Unknown,
        NotCompliant,
        Compliant,
    }

    impl crate::ToValue for CertificateTransparencyCompliance {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Unknown => "unknown",
                Self::NotCompliant => "not-compliant",
                Self::Compliant => "compliant",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-RenderBlockingBehavior>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RenderBlockingBehavior {
        Blocking,
        InBodyParserBlocking,
        NonBlocking,
        NonBlockingDynamic,
        PotentiallyBlocking,
    }

    impl crate::ToValue for RenderBlockingBehavior {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Blocking => "Blocking",
                Self::InBodyParserBlocking => "InBodyParserBlocking",
                Self::NonBlocking => "NonBlocking",
                Self::NonBlockingDynamic => "NonBlockingDynamic",
                Self::PotentiallyBlocking => "PotentiallyBlocking",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-responseReceived>
    #[derive(Clone)]
    pub struct ResponseReceivedEvent {
        pub request_id: RequestId,
        pub loader_id: LoaderId,
        pub timestamp: MonotonicTime,
        pub r#type: ResourceType,
        pub response: Response,
        pub has_extra_info: bool,
        pub frame_id: Option<super::page::FrameId>,
    }

    impl crate::ToValue for ResponseReceivedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "requestId", &self.request_id);
            crate::put_val(&mut map, "loaderId", &self.loader_id);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "response", &self.response);
            crate::put_val(&mut map, "hasExtraInfo", &self.has_extra_info);
            crate::put_opt(&mut map, "frameId", self.frame_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCache>
        ClearBrowserCache(ClearBrowserCacheParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCookies>
        ClearBrowserCookies(ClearBrowserCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-deleteCookies>
        DeleteCookies(DeleteCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getAllCookies>
        GetAllCookies(GetAllCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getCookies>
        GetCookies(GetCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getRequestPostData>
        GetRequestPostData(GetRequestPostDataParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getResponseBody>
        GetResponseBody(GetResponseBodyParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBlockedURLs>
        SetBlockedUrLs(SetBlockedUrLsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBypassServiceWorker>
        SetBypassServiceWorker(SetBypassServiceWorkerParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCacheDisabled>
        SetCacheDisabled(SetCacheDisabledParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookie>
        SetCookie(SetCookieParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookies>
        SetCookies(SetCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders>
        SetExtraHttpHeaders(SetExtraHttpHeadersParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setUserAgentOverride>
        SetUserAgentOverride(SetUserAgentOverrideParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "clearBrowserCache" => params_of(params).map(Self::ClearBrowserCache),
                "clearBrowserCookies" => params_of(params).map(Self::ClearBrowserCookies),
                "deleteCookies" => params_of(params).map(Self::DeleteCookies),
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "getAllCookies" => params_of(params).map(Self::GetAllCookies),
                "getCookies" => params_of(params).map(Self::GetCookies),
                "getRequestPostData" => params_of(params).map(Self::GetRequestPostData),
                "getResponseBody" => params_of(params).map(Self::GetResponseBody),
                "setBlockedURLs" => params_of(params).map(Self::SetBlockedUrLs),
                "setBypassServiceWorker" => params_of(params).map(Self::SetBypassServiceWorker),
                "setCacheDisabled" => params_of(params).map(Self::SetCacheDisabled),
                "setCookie" => params_of(params).map(Self::SetCookie),
                "setCookies" => params_of(params).map(Self::SetCookies),
                "setExtraHTTPHeaders" => params_of(params).map(Self::SetExtraHttpHeaders),
                "setUserAgentOverride" => params_of(params).map(Self::SetUserAgentOverride),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod overlay {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {}

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-enable>
        Enable(EnableParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod page {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-FrameId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct FrameId(pub String);

    impl crate::FromValue for FrameId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for FrameId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Viewport>
    #[derive(Clone)]
    pub struct Viewport {
        pub x: f64,
        pub y: f64,
        pub width: f64,
        pub height: f64,
        pub scale: f64,
    }

    impl crate::FromValue for Viewport {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                width: crate::req_parse(map, "width")?,
                height: crate::req_parse(map, "height")?,
                scale: crate::req_parse(map, "scale")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument>
    #[derive(Clone)]
    pub struct AddScriptToEvaluateOnNewDocumentParams {
        pub source: String,
        pub world_name: Option<String>,
        pub include_command_line_api: Option<bool>,
        pub run_immediately: Option<bool>,
    }

    impl crate::FromValue for AddScriptToEvaluateOnNewDocumentParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                source: crate::req_parse(map, "source")?,
                world_name: crate::opt_parse(map, "worldName")?,
                include_command_line_api: crate::opt_parse(map, "includeCommandLineAPI")?,
                run_immediately: crate::opt_parse(map, "runImmediately")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument>
    #[derive(Clone)]
    pub struct AddScriptToEvaluateOnNewDocumentResult {
        pub identifier: ScriptIdentifier,
    }

    impl crate::ToValue for AddScriptToEvaluateOnNewDocumentResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "identifier", &self.identifier);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-ScriptIdentifier>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct ScriptIdentifier(pub String);

    impl crate::FromValue for ScriptIdentifier {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for ScriptIdentifier {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-bringToFront>
    #[derive(Clone)]
    pub struct BringToFrontParams {}

    impl crate::FromValue for BringToFrontParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-bringToFront>
    #[derive(Clone)]
    pub struct BringToFrontResult {}

    impl crate::ToValue for BringToFrontResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot>
    #[derive(Clone)]
    pub struct CaptureScreenshotParams {
        pub format: Option<CaptureScreenshotFormat>,
        pub quality: Option<i64>,
        pub clip: Option<Viewport>,
        pub from_surface: Option<bool>,
        pub capture_beyond_viewport: Option<bool>,
        pub optimize_for_speed: Option<bool>,
    }

    impl crate::FromValue for CaptureScreenshotParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                format: crate::opt_parse(map, "format")?,
                quality: crate::opt_parse(map, "quality")?,
                clip: crate::opt_parse(map, "clip")?,
                from_surface: crate::opt_parse(map, "fromSurface")?,
                capture_beyond_viewport: crate::opt_parse(map, "captureBeyondViewport")?,
                optimize_for_speed: crate::opt_parse(map, "optimizeForSpeed")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CaptureScreenshotFormat {
        Jpeg,
        Png,
        Webp,
    }

    impl crate::FromValue for CaptureScreenshotFormat {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "jpeg" => Ok(Self::Jpeg),
                "png" => Ok(Self::Png),
                "webp" => Ok(Self::Webp),
                _ => Err(crate::err("invalid CaptureScreenshotFormat")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot>
    #[derive(Clone)]
    pub struct CaptureScreenshotResult {
        pub data: String,
    }

    impl crate::ToValue for CaptureScreenshotResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "data", &self.data);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-crash>
    #[derive(Clone)]
    pub struct CrashParams {}

    impl crate::FromValue for CrashParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-crash>
    #[derive(Clone)]
    pub struct CrashResult {}

    impl crate::ToValue for CrashResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld>
    #[derive(Clone)]
    pub struct CreateIsolatedWorldParams {
        pub frame_id: FrameId,
        pub world_name: Option<String>,
        pub grant_univeral_access: Option<bool>,
        pub content_security_policy: Option<String>,
    }

    impl crate::FromValue for CreateIsolatedWorldParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                frame_id: crate::req_parse(map, "frameId")?,
                world_name: crate::opt_parse(map, "worldName")?,
                grant_univeral_access: crate::opt_parse(map, "grantUniveralAccess")?,
                content_security_policy: crate::opt_parse(map, "contentSecurityPolicy")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld>
    #[derive(Clone)]
    pub struct CreateIsolatedWorldResult {
        pub execution_context_id: super::runtime::ExecutionContextId,
    }

    impl crate::ToValue for CreateIsolatedWorldResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "executionContextId", &self.execution_context_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {
        pub enable_file_chooser_opened_event: Option<bool>,
    }

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                enable_file_chooser_opened_event: crate::opt_parse(map, "enableFileChooserOpenedEvent")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getFrameTree>
    #[derive(Clone)]
    pub struct GetFrameTreeParams {}

    impl crate::FromValue for GetFrameTreeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getFrameTree>
    #[derive(Clone)]
    pub struct GetFrameTreeResult {
        pub frame_tree: FrameTree,
    }

    impl crate::ToValue for GetFrameTreeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameTree", &self.frame_tree);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-FrameTree>
    #[derive(Clone)]
    pub struct FrameTree {
        pub frame: Frame,
        pub child_frames: Option<Vec<FrameTree>>,
    }

    impl crate::ToValue for FrameTree {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frame", &self.frame);
            crate::put_opt(&mut map, "childFrames", self.child_frames.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame>
    #[derive(Clone)]
    pub struct Frame {
        pub id: FrameId,
        pub parent_id: Option<FrameId>,
        pub loader_id: super::network::LoaderId,
        pub name: Option<String>,
        pub url: String,
        pub url_fragment: Option<String>,
        pub domain_and_registry: String,
        pub security_origin: String,
        pub security_origin_details: Option<SecurityOriginDetails>,
        pub mime_type: String,
        pub unreachable_url: Option<String>,
        pub ad_frame_status: Option<AdFrameStatus>,
        pub secure_context_type: SecureContextType,
        pub cross_origin_isolated_context_type: CrossOriginIsolatedContextType,
        pub gated_api_features: Vec<GatedApiFeatures>,
    }

    impl crate::ToValue for Frame {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_opt(&mut map, "parentId", self.parent_id.as_ref());
            crate::put_val(&mut map, "loaderId", &self.loader_id);
            crate::put_opt(&mut map, "name", self.name.as_ref());
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "urlFragment", self.url_fragment.as_ref());
            crate::put_val(&mut map, "domainAndRegistry", &self.domain_and_registry);
            crate::put_val(&mut map, "securityOrigin", &self.security_origin);
            crate::put_opt(&mut map, "securityOriginDetails", self.security_origin_details.as_ref());
            crate::put_val(&mut map, "mimeType", &self.mime_type);
            crate::put_opt(&mut map, "unreachableUrl", self.unreachable_url.as_ref());
            crate::put_opt(&mut map, "adFrameStatus", self.ad_frame_status.as_ref());
            crate::put_val(&mut map, "secureContextType", &self.secure_context_type);
            crate::put_val(&mut map, "crossOriginIsolatedContextType", &self.cross_origin_isolated_context_type);
            crate::put_val(&mut map, "gatedAPIFeatures", &self.gated_api_features);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-SecurityOriginDetails>
    #[derive(Clone)]
    pub struct SecurityOriginDetails {
        pub is_localhost: bool,
    }

    impl crate::ToValue for SecurityOriginDetails {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "isLocalhost", &self.is_localhost);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-AdFrameStatus>
    #[derive(Clone)]
    pub struct AdFrameStatus {
        pub ad_frame_type: AdFrameType,
        pub explanations: Option<Vec<AdFrameExplanation>>,
    }

    impl crate::ToValue for AdFrameStatus {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "adFrameType", &self.ad_frame_type);
            crate::put_opt(&mut map, "explanations", self.explanations.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-AdFrameType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AdFrameType {
        None,
        Child,
        Root,
    }

    impl crate::ToValue for AdFrameType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::None => "none",
                Self::Child => "child",
                Self::Root => "root",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-AdFrameExplanation>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AdFrameExplanation {
        ParentIsAd,
        CreatedByAdScript,
        MatchedBlockingRule,
    }

    impl crate::ToValue for AdFrameExplanation {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::ParentIsAd => "ParentIsAd",
                Self::CreatedByAdScript => "CreatedByAdScript",
                Self::MatchedBlockingRule => "MatchedBlockingRule",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-SecureContextType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SecureContextType {
        Secure,
        SecureLocalhost,
        InsecureScheme,
        InsecureAncestor,
    }

    impl crate::ToValue for SecureContextType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Secure => "Secure",
                Self::SecureLocalhost => "SecureLocalhost",
                Self::InsecureScheme => "InsecureScheme",
                Self::InsecureAncestor => "InsecureAncestor",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-CrossOriginIsolatedContextType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CrossOriginIsolatedContextType {
        Isolated,
        NotIsolated,
        NotIsolatedFeatureDisabled,
    }

    impl crate::ToValue for CrossOriginIsolatedContextType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Isolated => "Isolated",
                Self::NotIsolated => "NotIsolated",
                Self::NotIsolatedFeatureDisabled => "NotIsolatedFeatureDisabled",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-GatedAPIFeatures>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum GatedApiFeatures {
        SharedArrayBuffers,
        SharedArrayBuffersTransferAllowed,
        PerformanceMeasureMemory,
        PerformanceProfile,
    }

    impl crate::ToValue for GatedApiFeatures {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::SharedArrayBuffers => "SharedArrayBuffers",
                Self::SharedArrayBuffersTransferAllowed => "SharedArrayBuffersTransferAllowed",
                Self::PerformanceMeasureMemory => "PerformanceMeasureMemory",
                Self::PerformanceProfile => "PerformanceProfile",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getLayoutMetrics>
    #[derive(Clone)]
    pub struct GetLayoutMetricsParams {}

    impl crate::FromValue for GetLayoutMetricsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getLayoutMetrics>
    #[derive(Clone)]
    pub struct GetLayoutMetricsResult {
        pub layout_viewport: LayoutViewport,
        pub visual_viewport: VisualViewport,
        pub content_size: super::dom::Rect,
        pub css_layout_viewport: LayoutViewport,
        pub css_visual_viewport: VisualViewport,
        pub css_content_size: super::dom::Rect,
    }

    impl crate::ToValue for GetLayoutMetricsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "layoutViewport", &self.layout_viewport);
            crate::put_val(&mut map, "visualViewport", &self.visual_viewport);
            crate::put_val(&mut map, "contentSize", &self.content_size);
            crate::put_val(&mut map, "cssLayoutViewport", &self.css_layout_viewport);
            crate::put_val(&mut map, "cssVisualViewport", &self.css_visual_viewport);
            crate::put_val(&mut map, "cssContentSize", &self.css_content_size);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-LayoutViewport>
    #[derive(Clone)]
    pub struct LayoutViewport {
        pub page_x: i64,
        pub page_y: i64,
        pub client_width: i64,
        pub client_height: i64,
    }

    impl crate::ToValue for LayoutViewport {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "pageX", &self.page_x);
            crate::put_val(&mut map, "pageY", &self.page_y);
            crate::put_val(&mut map, "clientWidth", &self.client_width);
            crate::put_val(&mut map, "clientHeight", &self.client_height);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-VisualViewport>
    #[derive(Clone)]
    pub struct VisualViewport {
        pub offset_x: f64,
        pub offset_y: f64,
        pub page_x: f64,
        pub page_y: f64,
        pub client_width: f64,
        pub client_height: f64,
        pub scale: f64,
        pub zoom: Option<f64>,
    }

    impl crate::ToValue for VisualViewport {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "offsetX", &self.offset_x);
            crate::put_val(&mut map, "offsetY", &self.offset_y);
            crate::put_val(&mut map, "pageX", &self.page_x);
            crate::put_val(&mut map, "pageY", &self.page_y);
            crate::put_val(&mut map, "clientWidth", &self.client_width);
            crate::put_val(&mut map, "clientHeight", &self.client_height);
            crate::put_val(&mut map, "scale", &self.scale);
            crate::put_opt(&mut map, "zoom", self.zoom.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getNavigationHistory>
    #[derive(Clone)]
    pub struct GetNavigationHistoryParams {}

    impl crate::FromValue for GetNavigationHistoryParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getNavigationHistory>
    #[derive(Clone)]
    pub struct GetNavigationHistoryResult {
        pub current_index: i64,
        pub entries: Vec<NavigationEntry>,
    }

    impl crate::ToValue for GetNavigationHistoryResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "currentIndex", &self.current_index);
            crate::put_val(&mut map, "entries", &self.entries);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-NavigationEntry>
    #[derive(Clone)]
    pub struct NavigationEntry {
        pub id: i64,
        pub url: String,
        pub user_typed_url: String,
        pub title: String,
        pub transition_type: TransitionType,
    }

    impl crate::ToValue for NavigationEntry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "userTypedURL", &self.user_typed_url);
            crate::put_val(&mut map, "title", &self.title);
            crate::put_val(&mut map, "transitionType", &self.transition_type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-TransitionType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum TransitionType {
        Link,
        Typed,
        AddressBar,
        AutoBookmark,
        AutoSubframe,
        ManualSubframe,
        Generated,
        AutoToplevel,
        FormSubmit,
        Reload,
        Keyword,
        KeywordGenerated,
        Other,
    }

    impl crate::FromValue for TransitionType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "link" => Ok(Self::Link),
                "typed" => Ok(Self::Typed),
                "address_bar" => Ok(Self::AddressBar),
                "auto_bookmark" => Ok(Self::AutoBookmark),
                "auto_subframe" => Ok(Self::AutoSubframe),
                "manual_subframe" => Ok(Self::ManualSubframe),
                "generated" => Ok(Self::Generated),
                "auto_toplevel" => Ok(Self::AutoToplevel),
                "form_submit" => Ok(Self::FormSubmit),
                "reload" => Ok(Self::Reload),
                "keyword" => Ok(Self::Keyword),
                "keyword_generated" => Ok(Self::KeywordGenerated),
                "other" => Ok(Self::Other),
                _ => Err(crate::err("invalid TransitionType")),
            }
        }
    }

    impl crate::ToValue for TransitionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Link => "link",
                Self::Typed => "typed",
                Self::AddressBar => "address_bar",
                Self::AutoBookmark => "auto_bookmark",
                Self::AutoSubframe => "auto_subframe",
                Self::ManualSubframe => "manual_subframe",
                Self::Generated => "generated",
                Self::AutoToplevel => "auto_toplevel",
                Self::FormSubmit => "form_submit",
                Self::Reload => "reload",
                Self::Keyword => "keyword",
                Self::KeywordGenerated => "keyword_generated",
                Self::Other => "other",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getResourceTree>
    #[derive(Clone)]
    pub struct GetResourceTreeParams {}

    impl crate::FromValue for GetResourceTreeParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getResourceTree>
    #[derive(Clone)]
    pub struct GetResourceTreeResult {
        pub frame_tree: FrameResourceTree,
    }

    impl crate::ToValue for GetResourceTreeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameTree", &self.frame_tree);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-FrameResourceTree>
    #[derive(Clone)]
    pub struct FrameResourceTree {
        pub frame: Frame,
        pub child_frames: Option<Vec<FrameResourceTree>>,
        pub resources: Vec<FrameResource>,
    }

    impl crate::ToValue for FrameResourceTree {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frame", &self.frame);
            crate::put_opt(&mut map, "childFrames", self.child_frames.as_ref());
            crate::put_val(&mut map, "resources", &self.resources);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-FrameResource>
    #[derive(Clone)]
    pub struct FrameResource {
        pub url: String,
        pub r#type: super::network::ResourceType,
        pub mime_type: String,
        pub last_modified: Option<super::network::TimeSinceEpoch>,
        pub content_size: Option<f64>,
        pub failed: Option<bool>,
        pub canceled: Option<bool>,
    }

    impl crate::ToValue for FrameResource {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "mimeType", &self.mime_type);
            crate::put_opt(&mut map, "lastModified", self.last_modified.as_ref());
            crate::put_opt(&mut map, "contentSize", self.content_size.as_ref());
            crate::put_opt(&mut map, "failed", self.failed.as_ref());
            crate::put_opt(&mut map, "canceled", self.canceled.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-handleJavaScriptDialog>
    #[derive(Clone)]
    pub struct HandleJavaScriptDialogParams {
        pub accept: bool,
        pub prompt_text: Option<String>,
    }

    impl crate::FromValue for HandleJavaScriptDialogParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                accept: crate::req_parse(map, "accept")?,
                prompt_text: crate::opt_parse(map, "promptText")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-handleJavaScriptDialog>
    #[derive(Clone)]
    pub struct HandleJavaScriptDialogResult {}

    impl crate::ToValue for HandleJavaScriptDialogResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate>
    #[derive(Clone)]
    pub struct NavigateParams {
        pub url: String,
        pub referrer: Option<String>,
        pub transition_type: Option<TransitionType>,
        pub frame_id: Option<FrameId>,
        pub referrer_policy: Option<ReferrerPolicy>,
    }

    impl crate::FromValue for NavigateParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                url: crate::req_parse(map, "url")?,
                referrer: crate::opt_parse(map, "referrer")?,
                transition_type: crate::opt_parse(map, "transitionType")?,
                frame_id: crate::opt_parse(map, "frameId")?,
                referrer_policy: crate::opt_parse(map, "referrerPolicy")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-ReferrerPolicy>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ReferrerPolicy {
        NoReferrer,
        NoReferrerWhenDowngrade,
        Origin,
        OriginWhenCrossOrigin,
        SameOrigin,
        StrictOrigin,
        StrictOriginWhenCrossOrigin,
        UnsafeUrl,
    }

    impl crate::FromValue for ReferrerPolicy {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "noReferrer" => Ok(Self::NoReferrer),
                "noReferrerWhenDowngrade" => Ok(Self::NoReferrerWhenDowngrade),
                "origin" => Ok(Self::Origin),
                "originWhenCrossOrigin" => Ok(Self::OriginWhenCrossOrigin),
                "sameOrigin" => Ok(Self::SameOrigin),
                "strictOrigin" => Ok(Self::StrictOrigin),
                "strictOriginWhenCrossOrigin" => Ok(Self::StrictOriginWhenCrossOrigin),
                "unsafeUrl" => Ok(Self::UnsafeUrl),
                _ => Err(crate::err("invalid ReferrerPolicy")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate>
    #[derive(Clone)]
    pub struct NavigateResult {
        pub frame_id: FrameId,
        pub loader_id: Option<super::network::LoaderId>,
        pub error_text: Option<String>,
        pub is_download: Option<bool>,
    }

    impl crate::ToValue for NavigateResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_opt(&mut map, "loaderId", self.loader_id.as_ref());
            crate::put_opt(&mut map, "errorText", self.error_text.as_ref());
            crate::put_opt(&mut map, "isDownload", self.is_download.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigateToHistoryEntry>
    #[derive(Clone)]
    pub struct NavigateToHistoryEntryParams {
        pub entry_id: i64,
    }

    impl crate::FromValue for NavigateToHistoryEntryParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                entry_id: crate::req_parse(map, "entryId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigateToHistoryEntry>
    #[derive(Clone)]
    pub struct NavigateToHistoryEntryResult {}

    impl crate::ToValue for NavigateToHistoryEntryResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-reload>
    #[derive(Clone)]
    pub struct ReloadParams {
        pub ignore_cache: Option<bool>,
        pub script_to_evaluate_on_load: Option<String>,
        pub loader_id: Option<super::network::LoaderId>,
        pub check_for_repost: Option<bool>,
    }

    impl crate::FromValue for ReloadParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                ignore_cache: crate::opt_parse(map, "ignoreCache")?,
                script_to_evaluate_on_load: crate::opt_parse(map, "scriptToEvaluateOnLoad")?,
                loader_id: crate::opt_parse(map, "loaderId")?,
                check_for_repost: crate::opt_parse(map, "checkForRepost")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-reload>
    #[derive(Clone)]
    pub struct ReloadResult {}

    impl crate::ToValue for ReloadResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-removeScriptToEvaluateOnNewDocument>
    #[derive(Clone)]
    pub struct RemoveScriptToEvaluateOnNewDocumentParams {
        pub identifier: ScriptIdentifier,
    }

    impl crate::FromValue for RemoveScriptToEvaluateOnNewDocumentParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                identifier: crate::req_parse(map, "identifier")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-removeScriptToEvaluateOnNewDocument>
    #[derive(Clone)]
    pub struct RemoveScriptToEvaluateOnNewDocumentResult {}

    impl crate::ToValue for RemoveScriptToEvaluateOnNewDocumentResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck>
    #[derive(Clone)]
    pub struct ScreencastFrameAckParams {
        pub session_id: i64,
    }

    impl crate::FromValue for ScreencastFrameAckParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                session_id: crate::req_parse(map, "sessionId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck>
    #[derive(Clone)]
    pub struct ScreencastFrameAckResult {}

    impl crate::ToValue for ScreencastFrameAckResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setDocumentContent>
    #[derive(Clone)]
    pub struct SetDocumentContentParams {
        pub frame_id: FrameId,
        pub html: String,
    }

    impl crate::FromValue for SetDocumentContentParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                frame_id: crate::req_parse(map, "frameId")?,
                html: crate::req_parse(map, "html")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setDocumentContent>
    #[derive(Clone)]
    pub struct SetDocumentContentResult {}

    impl crate::ToValue for SetDocumentContentResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setFontFamilies>
    #[derive(Clone)]
    pub struct SetFontFamiliesParams {
        pub font_families: FontFamilies,
        pub for_scripts: Option<Vec<ScriptFontFamilies>>,
    }

    impl crate::FromValue for SetFontFamiliesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                font_families: crate::req_parse(map, "fontFamilies")?,
                for_scripts: crate::opt_parse(map, "forScripts")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-FontFamilies>
    #[derive(Clone)]
    pub struct FontFamilies {
        pub standard: Option<String>,
        pub fixed: Option<String>,
        pub serif: Option<String>,
        pub sans_serif: Option<String>,
        pub cursive: Option<String>,
        pub fantasy: Option<String>,
        pub math: Option<String>,
    }

    impl crate::FromValue for FontFamilies {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                standard: crate::opt_parse(map, "standard")?,
                fixed: crate::opt_parse(map, "fixed")?,
                serif: crate::opt_parse(map, "serif")?,
                sans_serif: crate::opt_parse(map, "sansSerif")?,
                cursive: crate::opt_parse(map, "cursive")?,
                fantasy: crate::opt_parse(map, "fantasy")?,
                math: crate::opt_parse(map, "math")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-ScriptFontFamilies>
    #[derive(Clone)]
    pub struct ScriptFontFamilies {
        pub script: String,
        pub font_families: FontFamilies,
    }

    impl crate::FromValue for ScriptFontFamilies {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                script: crate::req_parse(map, "script")?,
                font_families: crate::req_parse(map, "fontFamilies")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setFontFamilies>
    #[derive(Clone)]
    pub struct SetFontFamiliesResult {}

    impl crate::ToValue for SetFontFamiliesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled>
    #[derive(Clone)]
    pub struct SetLifecycleEventsEnabledParams {
        pub enabled: bool,
    }

    impl crate::FromValue for SetLifecycleEventsEnabledParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                enabled: crate::req_parse(map, "enabled")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled>
    #[derive(Clone)]
    pub struct SetLifecycleEventsEnabledResult {}

    impl crate::ToValue for SetLifecycleEventsEnabledResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast>
    #[derive(Clone)]
    pub struct StartScreencastParams {
        pub format: Option<StartScreencastFormat>,
        pub quality: Option<i64>,
        pub max_width: Option<i64>,
        pub max_height: Option<i64>,
        pub every_nth_frame: Option<i64>,
        pub max_frames_in_flight: Option<i64>,
        pub send_last_frame: Option<bool>,
    }

    impl crate::FromValue for StartScreencastParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                format: crate::opt_parse(map, "format")?,
                quality: crate::opt_parse(map, "quality")?,
                max_width: crate::opt_parse(map, "maxWidth")?,
                max_height: crate::opt_parse(map, "maxHeight")?,
                every_nth_frame: crate::opt_parse(map, "everyNthFrame")?,
                max_frames_in_flight: crate::opt_parse(map, "maxFramesInFlight")?,
                send_last_frame: crate::opt_parse(map, "sendLastFrame")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StartScreencastFormat {
        Jpeg,
        Png,
    }

    impl crate::FromValue for StartScreencastFormat {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "jpeg" => Ok(Self::Jpeg),
                "png" => Ok(Self::Png),
                _ => Err(crate::err("invalid StartScreencastFormat")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast>
    #[derive(Clone)]
    pub struct StartScreencastResult {}

    impl crate::ToValue for StartScreencastResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopLoading>
    #[derive(Clone)]
    pub struct StopLoadingParams {}

    impl crate::FromValue for StopLoadingParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopLoading>
    #[derive(Clone)]
    pub struct StopLoadingResult {}

    impl crate::ToValue for StopLoadingResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast>
    #[derive(Clone)]
    pub struct StopScreencastParams {}

    impl crate::FromValue for StopScreencastParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast>
    #[derive(Clone)]
    pub struct StopScreencastResult {}

    impl crate::ToValue for StopScreencastResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-documentOpened>
    #[derive(Clone)]
    pub struct DocumentOpenedEvent {
        pub frame: Frame,
    }

    impl crate::ToValue for DocumentOpenedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frame", &self.frame);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-domContentEventFired>
    #[derive(Clone)]
    pub struct DomContentEventFiredEvent {
        pub timestamp: super::network::MonotonicTime,
    }

    impl crate::ToValue for DomContentEventFiredEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameAttached>
    #[derive(Clone)]
    pub struct FrameAttachedEvent {
        pub frame_id: FrameId,
        pub parent_frame_id: FrameId,
        pub stack: Option<super::runtime::StackTrace>,
    }

    impl crate::ToValue for FrameAttachedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "parentFrameId", &self.parent_frame_id);
            crate::put_opt(&mut map, "stack", self.stack.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameDetached>
    #[derive(Clone)]
    pub struct FrameDetachedEvent {
        pub frame_id: FrameId,
        pub reason: FrameDetachedReason,
    }

    impl crate::ToValue for FrameDetachedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "reason", &self.reason);
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum FrameDetachedReason {
        Remove,
        Swap,
    }

    impl crate::ToValue for FrameDetachedReason {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Remove => "remove",
                Self::Swap => "swap",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated>
    #[derive(Clone)]
    pub struct FrameNavigatedEvent {
        pub frame: Frame,
        pub r#type: NavigationType,
    }

    impl crate::ToValue for FrameNavigatedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frame", &self.frame);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-NavigationType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NavigationType {
        Navigation,
        BackForwardCacheRestore,
    }

    impl crate::ToValue for NavigationType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Navigation => "Navigation",
                Self::BackForwardCacheRestore => "BackForwardCacheRestore",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-javascriptDialogClosed>
    #[derive(Clone)]
    pub struct JavascriptDialogClosedEvent {
        pub frame_id: FrameId,
        pub result: bool,
        pub user_input: String,
    }

    impl crate::ToValue for JavascriptDialogClosedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "result", &self.result);
            crate::put_val(&mut map, "userInput", &self.user_input);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-javascriptDialogOpening>
    #[derive(Clone)]
    pub struct JavascriptDialogOpeningEvent {
        pub url: String,
        pub frame_id: FrameId,
        pub message: String,
        pub r#type: DialogType,
        pub has_browser_handler: bool,
        pub default_prompt: Option<String>,
    }

    impl crate::ToValue for JavascriptDialogOpeningEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "message", &self.message);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "hasBrowserHandler", &self.has_browser_handler);
            crate::put_opt(&mut map, "defaultPrompt", self.default_prompt.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-DialogType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DialogType {
        Alert,
        Confirm,
        Prompt,
        Beforeunload,
    }

    impl crate::ToValue for DialogType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Alert => "alert",
                Self::Confirm => "confirm",
                Self::Prompt => "prompt",
                Self::Beforeunload => "beforeunload",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent>
    #[derive(Clone)]
    pub struct LifecycleEventEvent {
        pub frame_id: FrameId,
        pub loader_id: super::network::LoaderId,
        pub name: String,
        pub timestamp: super::network::MonotonicTime,
    }

    impl crate::ToValue for LifecycleEventEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "loaderId", &self.loader_id);
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-loadEventFired>
    #[derive(Clone)]
    pub struct LoadEventFiredEvent {
        pub timestamp: super::network::MonotonicTime,
    }

    impl crate::ToValue for LoadEventFiredEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-navigatedWithinDocument>
    #[derive(Clone)]
    pub struct NavigatedWithinDocumentEvent {
        pub frame_id: FrameId,
        pub url: String,
        pub navigation_type: NavigatedWithinDocumentNavigationType,
    }

    impl crate::ToValue for NavigatedWithinDocumentEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "frameId", &self.frame_id);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "navigationType", &self.navigation_type);
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NavigatedWithinDocumentNavigationType {
        Fragment,
        HistoryApi,
        Other,
    }

    impl crate::ToValue for NavigatedWithinDocumentNavigationType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Fragment => "fragment",
                Self::HistoryApi => "historyApi",
                Self::Other => "other",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame>
    #[derive(Clone)]
    pub struct ScreencastFrameEvent {
        pub data: String,
        pub metadata: ScreencastFrameMetadata,
        pub session_id: i64,
    }

    impl crate::ToValue for ScreencastFrameEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "data", &self.data);
            crate::put_val(&mut map, "metadata", &self.metadata);
            crate::put_val(&mut map, "sessionId", &self.session_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-ScreencastFrameMetadata>
    #[derive(Clone)]
    pub struct ScreencastFrameMetadata {
        pub offset_top: f64,
        pub page_scale_factor: f64,
        pub device_width: f64,
        pub device_height: f64,
        pub scroll_offset_x: f64,
        pub scroll_offset_y: f64,
        pub timestamp: Option<super::network::TimeSinceEpoch>,
        pub monotonic_timestamp: Option<super::network::MonotonicTime>,
    }

    impl crate::ToValue for ScreencastFrameMetadata {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "offsetTop", &self.offset_top);
            crate::put_val(&mut map, "pageScaleFactor", &self.page_scale_factor);
            crate::put_val(&mut map, "deviceWidth", &self.device_width);
            crate::put_val(&mut map, "deviceHeight", &self.device_height);
            crate::put_val(&mut map, "scrollOffsetX", &self.scroll_offset_x);
            crate::put_val(&mut map, "scrollOffsetY", &self.scroll_offset_y);
            crate::put_opt(&mut map, "timestamp", self.timestamp.as_ref());
            crate::put_opt(&mut map, "monotonicTimestamp", self.monotonic_timestamp.as_ref());
            serde_json::Value::Object(map)
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument>
        AddScriptToEvaluateOnNewDocument(AddScriptToEvaluateOnNewDocumentParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-bringToFront>
        BringToFront(BringToFrontParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot>
        CaptureScreenshot(CaptureScreenshotParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-crash>
        Crash(CrashParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld>
        CreateIsolatedWorld(CreateIsolatedWorldParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getFrameTree>
        GetFrameTree(GetFrameTreeParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getLayoutMetrics>
        GetLayoutMetrics(GetLayoutMetricsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getNavigationHistory>
        GetNavigationHistory(GetNavigationHistoryParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getResourceTree>
        GetResourceTree(GetResourceTreeParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-handleJavaScriptDialog>
        HandleJavaScriptDialog(HandleJavaScriptDialogParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate>
        Navigate(NavigateParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigateToHistoryEntry>
        NavigateToHistoryEntry(NavigateToHistoryEntryParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-reload>
        Reload(ReloadParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-removeScriptToEvaluateOnNewDocument>
        RemoveScriptToEvaluateOnNewDocument(RemoveScriptToEvaluateOnNewDocumentParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck>
        ScreencastFrameAck(ScreencastFrameAckParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setDocumentContent>
        SetDocumentContent(SetDocumentContentParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setFontFamilies>
        SetFontFamilies(SetFontFamiliesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled>
        SetLifecycleEventsEnabled(SetLifecycleEventsEnabledParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast>
        StartScreencast(StartScreencastParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopLoading>
        StopLoading(StopLoadingParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast>
        StopScreencast(StopScreencastParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "addScriptToEvaluateOnNewDocument" => {
                    params_of(params).map(Self::AddScriptToEvaluateOnNewDocument)
                }
                "bringToFront" => params_of(params).map(Self::BringToFront),
                "captureScreenshot" => params_of(params).map(Self::CaptureScreenshot),
                "crash" => params_of(params).map(Self::Crash),
                "createIsolatedWorld" => params_of(params).map(Self::CreateIsolatedWorld),
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "getFrameTree" => params_of(params).map(Self::GetFrameTree),
                "getLayoutMetrics" => params_of(params).map(Self::GetLayoutMetrics),
                "getNavigationHistory" => params_of(params).map(Self::GetNavigationHistory),
                "getResourceTree" => params_of(params).map(Self::GetResourceTree),
                "handleJavaScriptDialog" => params_of(params).map(Self::HandleJavaScriptDialog),
                "navigate" => params_of(params).map(Self::Navigate),
                "navigateToHistoryEntry" => params_of(params).map(Self::NavigateToHistoryEntry),
                "reload" => params_of(params).map(Self::Reload),
                "removeScriptToEvaluateOnNewDocument" => {
                    params_of(params).map(Self::RemoveScriptToEvaluateOnNewDocument)
                }
                "screencastFrameAck" => params_of(params).map(Self::ScreencastFrameAck),
                "setDocumentContent" => params_of(params).map(Self::SetDocumentContent),
                "setFontFamilies" => params_of(params).map(Self::SetFontFamilies),
                "setLifecycleEventsEnabled" => {
                    params_of(params).map(Self::SetLifecycleEventsEnabled)
                }
                "startScreencast" => params_of(params).map(Self::StartScreencast),
                "stopLoading" => params_of(params).map(Self::StopLoading),
                "stopScreencast" => params_of(params).map(Self::StopScreencast),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod runtime {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-RemoteObjectId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct RemoteObjectId(pub String);

    impl crate::FromValue for RemoteObjectId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for RemoteObjectId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ScriptId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct ScriptId(pub String);

    impl crate::FromValue for ScriptId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for ScriptId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-UniqueDebuggerId>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct UniqueDebuggerId(pub String);

    impl crate::FromValue for UniqueDebuggerId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for UniqueDebuggerId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextId>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct ExecutionContextId(pub i64);

    impl crate::FromValue for ExecutionContextId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for ExecutionContextId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-RemoteObject>
    #[derive(Clone)]
    pub struct RemoteObject {
        pub r#type: RemoteObjectType,
        pub subtype: Option<RemoteObjectSubtype>,
        pub class_name: Option<String>,
        pub value: Option<serde_json::Value>,
        pub unserializable_value: Option<UnserializableValue>,
        pub description: Option<String>,
        pub deep_serialized_value: Option<DeepSerializedValue>,
        pub object_id: Option<RemoteObjectId>,
        pub preview: Option<ObjectPreview>,
        pub custom_preview: Option<CustomPreview>,
    }

    impl crate::FromValue for RemoteObject {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                subtype: crate::opt_parse(map, "subtype")?,
                class_name: crate::opt_parse(map, "className")?,
                value: crate::opt_present(map, "value").cloned(),
                unserializable_value: crate::opt_parse(map, "unserializableValue")?,
                description: crate::opt_parse(map, "description")?,
                deep_serialized_value: crate::opt_parse(map, "deepSerializedValue")?,
                object_id: crate::opt_parse(map, "objectId")?,
                preview: crate::opt_parse(map, "preview")?,
                custom_preview: crate::opt_parse(map, "customPreview")?,
            })
        }
    }

    impl crate::ToValue for RemoteObject {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "subtype", self.subtype.as_ref());
            crate::put_opt(&mut map, "className", self.class_name.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "unserializableValue", self.unserializable_value.as_ref());
            crate::put_opt(&mut map, "description", self.description.as_ref());
            crate::put_opt(&mut map, "deepSerializedValue", self.deep_serialized_value.as_ref());
            crate::put_opt(&mut map, "objectId", self.object_id.as_ref());
            crate::put_opt(&mut map, "preview", self.preview.as_ref());
            crate::put_opt(&mut map, "customPreview", self.custom_preview.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RemoteObjectType {
        Object,
        Function,
        Undefined,
        String,
        Number,
        Boolean,
        Symbol,
        Bigint,
    }

    impl crate::FromValue for RemoteObjectType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "object" => Ok(Self::Object),
                "function" => Ok(Self::Function),
                "undefined" => Ok(Self::Undefined),
                "string" => Ok(Self::String),
                "number" => Ok(Self::Number),
                "boolean" => Ok(Self::Boolean),
                "symbol" => Ok(Self::Symbol),
                "bigint" => Ok(Self::Bigint),
                _ => Err(crate::err("invalid RemoteObjectType")),
            }
        }
    }

    impl crate::ToValue for RemoteObjectType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Object => "object",
                Self::Function => "function",
                Self::Undefined => "undefined",
                Self::String => "string",
                Self::Number => "number",
                Self::Boolean => "boolean",
                Self::Symbol => "symbol",
                Self::Bigint => "bigint",
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RemoteObjectSubtype {
        Array,
        Null,
        Node,
        Regexp,
        Date,
        Map,
        Set,
        Weakmap,
        Weakset,
        Iterator,
        Generator,
        Error,
        Proxy,
        Promise,
        Typedarray,
        Arraybuffer,
        Dataview,
        Webassemblymemory,
        Wasmvalue,
        Deferredmodule,
        Trustedtype,
    }

    impl crate::FromValue for RemoteObjectSubtype {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "array" => Ok(Self::Array),
                "null" => Ok(Self::Null),
                "node" => Ok(Self::Node),
                "regexp" => Ok(Self::Regexp),
                "date" => Ok(Self::Date),
                "map" => Ok(Self::Map),
                "set" => Ok(Self::Set),
                "weakmap" => Ok(Self::Weakmap),
                "weakset" => Ok(Self::Weakset),
                "iterator" => Ok(Self::Iterator),
                "generator" => Ok(Self::Generator),
                "error" => Ok(Self::Error),
                "proxy" => Ok(Self::Proxy),
                "promise" => Ok(Self::Promise),
                "typedarray" => Ok(Self::Typedarray),
                "arraybuffer" => Ok(Self::Arraybuffer),
                "dataview" => Ok(Self::Dataview),
                "webassemblymemory" => Ok(Self::Webassemblymemory),
                "wasmvalue" => Ok(Self::Wasmvalue),
                "deferredmodule" => Ok(Self::Deferredmodule),
                "trustedtype" => Ok(Self::Trustedtype),
                _ => Err(crate::err("invalid RemoteObjectSubtype")),
            }
        }
    }

    impl crate::ToValue for RemoteObjectSubtype {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Array => "array",
                Self::Null => "null",
                Self::Node => "node",
                Self::Regexp => "regexp",
                Self::Date => "date",
                Self::Map => "map",
                Self::Set => "set",
                Self::Weakmap => "weakmap",
                Self::Weakset => "weakset",
                Self::Iterator => "iterator",
                Self::Generator => "generator",
                Self::Error => "error",
                Self::Proxy => "proxy",
                Self::Promise => "promise",
                Self::Typedarray => "typedarray",
                Self::Arraybuffer => "arraybuffer",
                Self::Dataview => "dataview",
                Self::Webassemblymemory => "webassemblymemory",
                Self::Wasmvalue => "wasmvalue",
                Self::Deferredmodule => "deferredmodule",
                Self::Trustedtype => "trustedtype",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-UnserializableValue>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct UnserializableValue(pub String);

    impl crate::FromValue for UnserializableValue {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for UnserializableValue {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-DeepSerializedValue>
    #[derive(Clone)]
    pub struct DeepSerializedValue {
        pub r#type: DeepSerializedValueType,
        pub value: Option<serde_json::Value>,
        pub object_id: Option<String>,
        pub weak_local_object_reference: Option<i64>,
    }

    impl crate::FromValue for DeepSerializedValue {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::opt_present(map, "value").cloned(),
                object_id: crate::opt_parse(map, "objectId")?,
                weak_local_object_reference: crate::opt_parse(map, "weakLocalObjectReference")?,
            })
        }
    }

    impl crate::ToValue for DeepSerializedValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "objectId", self.object_id.as_ref());
            crate::put_opt(&mut map, "weakLocalObjectReference", self.weak_local_object_reference.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DeepSerializedValueType {
        Undefined,
        Null,
        String,
        Number,
        Boolean,
        Bigint,
        Regexp,
        Date,
        Symbol,
        Array,
        Object,
        Function,
        Map,
        Set,
        Weakmap,
        Weakset,
        Error,
        Proxy,
        Promise,
        Typedarray,
        Arraybuffer,
        Node,
        Window,
        Generator,
    }

    impl crate::FromValue for DeepSerializedValueType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "undefined" => Ok(Self::Undefined),
                "null" => Ok(Self::Null),
                "string" => Ok(Self::String),
                "number" => Ok(Self::Number),
                "boolean" => Ok(Self::Boolean),
                "bigint" => Ok(Self::Bigint),
                "regexp" => Ok(Self::Regexp),
                "date" => Ok(Self::Date),
                "symbol" => Ok(Self::Symbol),
                "array" => Ok(Self::Array),
                "object" => Ok(Self::Object),
                "function" => Ok(Self::Function),
                "map" => Ok(Self::Map),
                "set" => Ok(Self::Set),
                "weakmap" => Ok(Self::Weakmap),
                "weakset" => Ok(Self::Weakset),
                "error" => Ok(Self::Error),
                "proxy" => Ok(Self::Proxy),
                "promise" => Ok(Self::Promise),
                "typedarray" => Ok(Self::Typedarray),
                "arraybuffer" => Ok(Self::Arraybuffer),
                "node" => Ok(Self::Node),
                "window" => Ok(Self::Window),
                "generator" => Ok(Self::Generator),
                _ => Err(crate::err("invalid DeepSerializedValueType")),
            }
        }
    }

    impl crate::ToValue for DeepSerializedValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Undefined => "undefined",
                Self::Null => "null",
                Self::String => "string",
                Self::Number => "number",
                Self::Boolean => "boolean",
                Self::Bigint => "bigint",
                Self::Regexp => "regexp",
                Self::Date => "date",
                Self::Symbol => "symbol",
                Self::Array => "array",
                Self::Object => "object",
                Self::Function => "function",
                Self::Map => "map",
                Self::Set => "set",
                Self::Weakmap => "weakmap",
                Self::Weakset => "weakset",
                Self::Error => "error",
                Self::Proxy => "proxy",
                Self::Promise => "promise",
                Self::Typedarray => "typedarray",
                Self::Arraybuffer => "arraybuffer",
                Self::Node => "node",
                Self::Window => "window",
                Self::Generator => "generator",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ObjectPreview>
    #[derive(Clone)]
    pub struct ObjectPreview {
        pub r#type: ObjectPreviewType,
        pub subtype: Option<ObjectPreviewSubtype>,
        pub description: Option<String>,
        pub overflow: bool,
        pub properties: Vec<PropertyPreview>,
        pub entries: Option<Vec<EntryPreview>>,
    }

    impl crate::FromValue for ObjectPreview {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                subtype: crate::opt_parse(map, "subtype")?,
                description: crate::opt_parse(map, "description")?,
                overflow: crate::req_parse(map, "overflow")?,
                properties: crate::req_parse(map, "properties")?,
                entries: crate::opt_parse(map, "entries")?,
            })
        }
    }

    impl crate::ToValue for ObjectPreview {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "subtype", self.subtype.as_ref());
            crate::put_opt(&mut map, "description", self.description.as_ref());
            crate::put_val(&mut map, "overflow", &self.overflow);
            crate::put_val(&mut map, "properties", &self.properties);
            crate::put_opt(&mut map, "entries", self.entries.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ObjectPreviewType {
        Object,
        Function,
        Undefined,
        String,
        Number,
        Boolean,
        Symbol,
        Bigint,
    }

    impl crate::FromValue for ObjectPreviewType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "object" => Ok(Self::Object),
                "function" => Ok(Self::Function),
                "undefined" => Ok(Self::Undefined),
                "string" => Ok(Self::String),
                "number" => Ok(Self::Number),
                "boolean" => Ok(Self::Boolean),
                "symbol" => Ok(Self::Symbol),
                "bigint" => Ok(Self::Bigint),
                _ => Err(crate::err("invalid ObjectPreviewType")),
            }
        }
    }

    impl crate::ToValue for ObjectPreviewType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Object => "object",
                Self::Function => "function",
                Self::Undefined => "undefined",
                Self::String => "string",
                Self::Number => "number",
                Self::Boolean => "boolean",
                Self::Symbol => "symbol",
                Self::Bigint => "bigint",
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ObjectPreviewSubtype {
        Array,
        Null,
        Node,
        Regexp,
        Date,
        Map,
        Set,
        Weakmap,
        Weakset,
        Iterator,
        Generator,
        Error,
        Proxy,
        Promise,
        Typedarray,
        Arraybuffer,
        Dataview,
        Webassemblymemory,
        Wasmvalue,
        Deferredmodule,
        Trustedtype,
    }

    impl crate::FromValue for ObjectPreviewSubtype {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "array" => Ok(Self::Array),
                "null" => Ok(Self::Null),
                "node" => Ok(Self::Node),
                "regexp" => Ok(Self::Regexp),
                "date" => Ok(Self::Date),
                "map" => Ok(Self::Map),
                "set" => Ok(Self::Set),
                "weakmap" => Ok(Self::Weakmap),
                "weakset" => Ok(Self::Weakset),
                "iterator" => Ok(Self::Iterator),
                "generator" => Ok(Self::Generator),
                "error" => Ok(Self::Error),
                "proxy" => Ok(Self::Proxy),
                "promise" => Ok(Self::Promise),
                "typedarray" => Ok(Self::Typedarray),
                "arraybuffer" => Ok(Self::Arraybuffer),
                "dataview" => Ok(Self::Dataview),
                "webassemblymemory" => Ok(Self::Webassemblymemory),
                "wasmvalue" => Ok(Self::Wasmvalue),
                "deferredmodule" => Ok(Self::Deferredmodule),
                "trustedtype" => Ok(Self::Trustedtype),
                _ => Err(crate::err("invalid ObjectPreviewSubtype")),
            }
        }
    }

    impl crate::ToValue for ObjectPreviewSubtype {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Array => "array",
                Self::Null => "null",
                Self::Node => "node",
                Self::Regexp => "regexp",
                Self::Date => "date",
                Self::Map => "map",
                Self::Set => "set",
                Self::Weakmap => "weakmap",
                Self::Weakset => "weakset",
                Self::Iterator => "iterator",
                Self::Generator => "generator",
                Self::Error => "error",
                Self::Proxy => "proxy",
                Self::Promise => "promise",
                Self::Typedarray => "typedarray",
                Self::Arraybuffer => "arraybuffer",
                Self::Dataview => "dataview",
                Self::Webassemblymemory => "webassemblymemory",
                Self::Wasmvalue => "wasmvalue",
                Self::Deferredmodule => "deferredmodule",
                Self::Trustedtype => "trustedtype",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-PropertyPreview>
    #[derive(Clone)]
    pub struct PropertyPreview {
        pub name: String,
        pub r#type: PropertyPreviewType,
        pub value: Option<String>,
        pub value_preview: Option<ObjectPreview>,
        pub subtype: Option<PropertyPreviewSubtype>,
    }

    impl crate::FromValue for PropertyPreview {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                r#type: crate::req_parse(map, "type")?,
                value: crate::opt_parse(map, "value")?,
                value_preview: crate::opt_parse(map, "valuePreview")?,
                subtype: crate::opt_parse(map, "subtype")?,
            })
        }
    }

    impl crate::ToValue for PropertyPreview {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "valuePreview", self.value_preview.as_ref());
            crate::put_opt(&mut map, "subtype", self.subtype.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PropertyPreviewType {
        Object,
        Function,
        Undefined,
        String,
        Number,
        Boolean,
        Symbol,
        Accessor,
        Bigint,
    }

    impl crate::FromValue for PropertyPreviewType {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "object" => Ok(Self::Object),
                "function" => Ok(Self::Function),
                "undefined" => Ok(Self::Undefined),
                "string" => Ok(Self::String),
                "number" => Ok(Self::Number),
                "boolean" => Ok(Self::Boolean),
                "symbol" => Ok(Self::Symbol),
                "accessor" => Ok(Self::Accessor),
                "bigint" => Ok(Self::Bigint),
                _ => Err(crate::err("invalid PropertyPreviewType")),
            }
        }
    }

    impl crate::ToValue for PropertyPreviewType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Object => "object",
                Self::Function => "function",
                Self::Undefined => "undefined",
                Self::String => "string",
                Self::Number => "number",
                Self::Boolean => "boolean",
                Self::Symbol => "symbol",
                Self::Accessor => "accessor",
                Self::Bigint => "bigint",
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PropertyPreviewSubtype {
        Array,
        Null,
        Node,
        Regexp,
        Date,
        Map,
        Set,
        Weakmap,
        Weakset,
        Iterator,
        Generator,
        Error,
        Proxy,
        Promise,
        Typedarray,
        Arraybuffer,
        Dataview,
        Webassemblymemory,
        Wasmvalue,
        Deferredmodule,
        Trustedtype,
    }

    impl crate::FromValue for PropertyPreviewSubtype {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "array" => Ok(Self::Array),
                "null" => Ok(Self::Null),
                "node" => Ok(Self::Node),
                "regexp" => Ok(Self::Regexp),
                "date" => Ok(Self::Date),
                "map" => Ok(Self::Map),
                "set" => Ok(Self::Set),
                "weakmap" => Ok(Self::Weakmap),
                "weakset" => Ok(Self::Weakset),
                "iterator" => Ok(Self::Iterator),
                "generator" => Ok(Self::Generator),
                "error" => Ok(Self::Error),
                "proxy" => Ok(Self::Proxy),
                "promise" => Ok(Self::Promise),
                "typedarray" => Ok(Self::Typedarray),
                "arraybuffer" => Ok(Self::Arraybuffer),
                "dataview" => Ok(Self::Dataview),
                "webassemblymemory" => Ok(Self::Webassemblymemory),
                "wasmvalue" => Ok(Self::Wasmvalue),
                "deferredmodule" => Ok(Self::Deferredmodule),
                "trustedtype" => Ok(Self::Trustedtype),
                _ => Err(crate::err("invalid PropertyPreviewSubtype")),
            }
        }
    }

    impl crate::ToValue for PropertyPreviewSubtype {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Array => "array",
                Self::Null => "null",
                Self::Node => "node",
                Self::Regexp => "regexp",
                Self::Date => "date",
                Self::Map => "map",
                Self::Set => "set",
                Self::Weakmap => "weakmap",
                Self::Weakset => "weakset",
                Self::Iterator => "iterator",
                Self::Generator => "generator",
                Self::Error => "error",
                Self::Proxy => "proxy",
                Self::Promise => "promise",
                Self::Typedarray => "typedarray",
                Self::Arraybuffer => "arraybuffer",
                Self::Dataview => "dataview",
                Self::Webassemblymemory => "webassemblymemory",
                Self::Wasmvalue => "wasmvalue",
                Self::Deferredmodule => "deferredmodule",
                Self::Trustedtype => "trustedtype",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-EntryPreview>
    #[derive(Clone)]
    pub struct EntryPreview {
        pub key: Option<ObjectPreview>,
        pub value: ObjectPreview,
    }

    impl crate::FromValue for EntryPreview {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                key: crate::opt_parse(map, "key")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for EntryPreview {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "key", self.key.as_ref());
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-CustomPreview>
    #[derive(Clone)]
    pub struct CustomPreview {
        pub header: String,
        pub body_getter_id: Option<RemoteObjectId>,
    }

    impl crate::FromValue for CustomPreview {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                header: crate::req_parse(map, "header")?,
                body_getter_id: crate::opt_parse(map, "bodyGetterId")?,
            })
        }
    }

    impl crate::ToValue for CustomPreview {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "header", &self.header);
            crate::put_opt(&mut map, "bodyGetterId", self.body_getter_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding>
    #[derive(Clone)]
    pub struct AddBindingParams {
        pub name: String,
        pub execution_context_id: Option<ExecutionContextId>,
        pub execution_context_name: Option<String>,
    }

    impl crate::FromValue for AddBindingParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                execution_context_id: crate::opt_parse(map, "executionContextId")?,
                execution_context_name: crate::opt_parse(map, "executionContextName")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding>
    #[derive(Clone)]
    pub struct AddBindingResult {}

    impl crate::ToValue for AddBindingResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn>
    #[derive(Clone)]
    pub struct CallFunctionOnParams {
        pub function_declaration: String,
        pub object_id: Option<RemoteObjectId>,
        pub arguments: Option<Vec<CallArgument>>,
        pub silent: Option<bool>,
        pub return_by_value: Option<bool>,
        pub generate_preview: Option<bool>,
        pub user_gesture: Option<bool>,
        pub await_promise: Option<bool>,
        pub execution_context_id: Option<ExecutionContextId>,
        pub object_group: Option<String>,
        pub throw_on_side_effect: Option<bool>,
        pub unique_context_id: Option<String>,
        pub serialization_options: Option<SerializationOptions>,
    }

    impl crate::FromValue for CallFunctionOnParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                function_declaration: crate::req_parse(map, "functionDeclaration")?,
                object_id: crate::opt_parse(map, "objectId")?,
                arguments: crate::opt_parse(map, "arguments")?,
                silent: crate::opt_parse(map, "silent")?,
                return_by_value: crate::opt_parse(map, "returnByValue")?,
                generate_preview: crate::opt_parse(map, "generatePreview")?,
                user_gesture: crate::opt_parse(map, "userGesture")?,
                await_promise: crate::opt_parse(map, "awaitPromise")?,
                execution_context_id: crate::opt_parse(map, "executionContextId")?,
                object_group: crate::opt_parse(map, "objectGroup")?,
                throw_on_side_effect: crate::opt_parse(map, "throwOnSideEffect")?,
                unique_context_id: crate::opt_parse(map, "uniqueContextId")?,
                serialization_options: crate::opt_parse(map, "serializationOptions")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-CallArgument>
    #[derive(Clone)]
    pub struct CallArgument {
        pub value: Option<serde_json::Value>,
        pub unserializable_value: Option<UnserializableValue>,
        pub object_id: Option<RemoteObjectId>,
    }

    impl crate::FromValue for CallArgument {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                value: crate::opt_present(map, "value").cloned(),
                unserializable_value: crate::opt_parse(map, "unserializableValue")?,
                object_id: crate::opt_parse(map, "objectId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-SerializationOptions>
    #[derive(Clone)]
    pub struct SerializationOptions {
        pub serialization: SerializationOptionsSerialization,
        pub max_depth: Option<i64>,
        pub additional_parameters: Option<serde_json::Map<String, serde_json::Value>>,
    }

    impl crate::FromValue for SerializationOptions {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                serialization: crate::req_parse(map, "serialization")?,
                max_depth: crate::opt_parse(map, "maxDepth")?,
                additional_parameters: crate::opt_parse(map, "additionalParameters")?,
            })
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SerializationOptionsSerialization {
        Deep,
        Json,
        IdOnly,
    }

    impl crate::FromValue for SerializationOptionsSerialization {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "deep" => Ok(Self::Deep),
                "json" => Ok(Self::Json),
                "idOnly" => Ok(Self::IdOnly),
                _ => Err(crate::err("invalid SerializationOptionsSerialization")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn>
    #[derive(Clone)]
    pub struct CallFunctionOnResult {
        pub result: RemoteObject,
        pub exception_details: Option<ExceptionDetails>,
    }

    impl crate::ToValue for CallFunctionOnResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "result", &self.result);
            crate::put_opt(&mut map, "exceptionDetails", self.exception_details.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExceptionDetails>
    #[derive(Clone)]
    pub struct ExceptionDetails {
        pub exception_id: i64,
        pub text: String,
        pub line_number: i64,
        pub column_number: i64,
        pub script_id: Option<ScriptId>,
        pub url: Option<String>,
        pub stack_trace: Option<StackTrace>,
        pub exception: Option<RemoteObject>,
        pub execution_context_id: Option<ExecutionContextId>,
        pub exception_meta_data: Option<serde_json::Map<String, serde_json::Value>>,
    }

    impl crate::FromValue for ExceptionDetails {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                exception_id: crate::req_parse(map, "exceptionId")?,
                text: crate::req_parse(map, "text")?,
                line_number: crate::req_parse(map, "lineNumber")?,
                column_number: crate::req_parse(map, "columnNumber")?,
                script_id: crate::opt_parse(map, "scriptId")?,
                url: crate::opt_parse(map, "url")?,
                stack_trace: crate::opt_parse(map, "stackTrace")?,
                exception: crate::opt_parse(map, "exception")?,
                execution_context_id: crate::opt_parse(map, "executionContextId")?,
                exception_meta_data: crate::opt_parse(map, "exceptionMetaData")?,
            })
        }
    }

    impl crate::ToValue for ExceptionDetails {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "exceptionId", &self.exception_id);
            crate::put_val(&mut map, "text", &self.text);
            crate::put_val(&mut map, "lineNumber", &self.line_number);
            crate::put_val(&mut map, "columnNumber", &self.column_number);
            crate::put_opt(&mut map, "scriptId", self.script_id.as_ref());
            crate::put_opt(&mut map, "url", self.url.as_ref());
            crate::put_opt(&mut map, "stackTrace", self.stack_trace.as_ref());
            crate::put_opt(&mut map, "exception", self.exception.as_ref());
            crate::put_opt(&mut map, "executionContextId", self.execution_context_id.as_ref());
            crate::put_opt(&mut map, "exceptionMetaData", self.exception_meta_data.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-StackTrace>
    #[derive(Clone)]
    pub struct StackTrace {
        pub description: Option<String>,
        pub call_frames: Vec<CallFrame>,
        pub parent: Option<Box<StackTrace>>,
        pub parent_id: Option<StackTraceId>,
    }

    impl crate::FromValue for StackTrace {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                description: crate::opt_parse(map, "description")?,
                call_frames: crate::req_parse(map, "callFrames")?,
                parent: crate::opt_parse(map, "parent")?,
                parent_id: crate::opt_parse(map, "parentId")?,
            })
        }
    }

    impl crate::ToValue for StackTrace {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "description", self.description.as_ref());
            crate::put_val(&mut map, "callFrames", &self.call_frames);
            crate::put_opt(&mut map, "parent", self.parent.as_ref());
            crate::put_opt(&mut map, "parentId", self.parent_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-CallFrame>
    #[derive(Clone)]
    pub struct CallFrame {
        pub function_name: String,
        pub script_id: ScriptId,
        pub url: String,
        pub line_number: i64,
        pub column_number: i64,
    }

    impl crate::FromValue for CallFrame {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                function_name: crate::req_parse(map, "functionName")?,
                script_id: crate::req_parse(map, "scriptId")?,
                url: crate::req_parse(map, "url")?,
                line_number: crate::req_parse(map, "lineNumber")?,
                column_number: crate::req_parse(map, "columnNumber")?,
            })
        }
    }

    impl crate::ToValue for CallFrame {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "functionName", &self.function_name);
            crate::put_val(&mut map, "scriptId", &self.script_id);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "lineNumber", &self.line_number);
            crate::put_val(&mut map, "columnNumber", &self.column_number);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-StackTraceId>
    #[derive(Clone)]
    pub struct StackTraceId {
        pub id: String,
        pub debugger_id: Option<UniqueDebuggerId>,
    }

    impl crate::FromValue for StackTraceId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                debugger_id: crate::opt_parse(map, "debuggerId")?,
            })
        }
    }

    impl crate::ToValue for StackTraceId {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_opt(&mut map, "debuggerId", self.debugger_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-compileScript>
    #[derive(Clone)]
    pub struct CompileScriptParams {
        pub expression: String,
        pub source_url: String,
        pub persist_script: bool,
        pub execution_context_id: Option<ExecutionContextId>,
    }

    impl crate::FromValue for CompileScriptParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                expression: crate::req_parse(map, "expression")?,
                source_url: crate::req_parse(map, "sourceURL")?,
                persist_script: crate::req_parse(map, "persistScript")?,
                execution_context_id: crate::opt_parse(map, "executionContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-compileScript>
    #[derive(Clone)]
    pub struct CompileScriptResult {
        pub script_id: Option<ScriptId>,
        pub exception_details: Option<ExceptionDetails>,
    }

    impl crate::ToValue for CompileScriptResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "scriptId", self.script_id.as_ref());
            crate::put_opt(&mut map, "exceptionDetails", self.exception_details.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-disable>
    #[derive(Clone)]
    pub struct DisableParams {}

    impl crate::FromValue for DisableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-disable>
    #[derive(Clone)]
    pub struct DisableResult {}

    impl crate::ToValue for DisableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-enable>
    #[derive(Clone)]
    pub struct EnableParams {}

    impl crate::FromValue for EnableParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-enable>
    #[derive(Clone)]
    pub struct EnableResult {}

    impl crate::ToValue for EnableResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate>
    #[derive(Clone)]
    pub struct EvaluateParams {
        pub expression: String,
        pub object_group: Option<String>,
        pub include_command_line_api: Option<bool>,
        pub silent: Option<bool>,
        pub context_id: Option<ExecutionContextId>,
        pub return_by_value: Option<bool>,
        pub generate_preview: Option<bool>,
        pub user_gesture: Option<bool>,
        pub await_promise: Option<bool>,
        pub throw_on_side_effect: Option<bool>,
        pub timeout: Option<TimeDelta>,
        pub disable_breaks: Option<bool>,
        pub repl_mode: Option<bool>,
        pub allow_unsafe_eval_blocked_by_csp: Option<bool>,
        pub unique_context_id: Option<String>,
        pub serialization_options: Option<SerializationOptions>,
    }

    impl crate::FromValue for EvaluateParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                expression: crate::req_parse(map, "expression")?,
                object_group: crate::opt_parse(map, "objectGroup")?,
                include_command_line_api: crate::opt_parse(map, "includeCommandLineAPI")?,
                silent: crate::opt_parse(map, "silent")?,
                context_id: crate::opt_parse(map, "contextId")?,
                return_by_value: crate::opt_parse(map, "returnByValue")?,
                generate_preview: crate::opt_parse(map, "generatePreview")?,
                user_gesture: crate::opt_parse(map, "userGesture")?,
                await_promise: crate::opt_parse(map, "awaitPromise")?,
                throw_on_side_effect: crate::opt_parse(map, "throwOnSideEffect")?,
                timeout: crate::opt_parse(map, "timeout")?,
                disable_breaks: crate::opt_parse(map, "disableBreaks")?,
                repl_mode: crate::opt_parse(map, "replMode")?,
                allow_unsafe_eval_blocked_by_csp: crate::opt_parse(map, "allowUnsafeEvalBlockedByCSP")?,
                unique_context_id: crate::opt_parse(map, "uniqueContextId")?,
                serialization_options: crate::opt_parse(map, "serializationOptions")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-TimeDelta>
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TimeDelta(pub f64);

    impl crate::FromValue for TimeDelta {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate>
    #[derive(Clone)]
    pub struct EvaluateResult {
        pub result: RemoteObject,
        pub exception_details: Option<ExceptionDetails>,
    }

    impl crate::ToValue for EvaluateResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "result", &self.result);
            crate::put_opt(&mut map, "exceptionDetails", self.exception_details.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-getProperties>
    #[derive(Clone)]
    pub struct GetPropertiesParams {
        pub object_id: RemoteObjectId,
        pub own_properties: Option<bool>,
        pub accessor_properties_only: Option<bool>,
        pub generate_preview: Option<bool>,
        pub non_indexed_properties_only: Option<bool>,
    }

    impl crate::FromValue for GetPropertiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                object_id: crate::req_parse(map, "objectId")?,
                own_properties: crate::opt_parse(map, "ownProperties")?,
                accessor_properties_only: crate::opt_parse(map, "accessorPropertiesOnly")?,
                generate_preview: crate::opt_parse(map, "generatePreview")?,
                non_indexed_properties_only: crate::opt_parse(map, "nonIndexedPropertiesOnly")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-getProperties>
    #[derive(Clone)]
    pub struct GetPropertiesResult {
        pub result: Vec<PropertyDescriptor>,
        pub internal_properties: Option<Vec<InternalPropertyDescriptor>>,
        pub private_properties: Option<Vec<PrivatePropertyDescriptor>>,
        pub exception_details: Option<ExceptionDetails>,
    }

    impl crate::FromValue for GetPropertiesResult {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                result: crate::req_parse(map, "result")?,
                internal_properties: crate::opt_parse(map, "internalProperties")?,
                private_properties: crate::opt_parse(map, "privateProperties")?,
                exception_details: crate::opt_parse(map, "exceptionDetails")?,
            })
        }
    }

    impl crate::ToValue for GetPropertiesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "result", &self.result);
            crate::put_opt(&mut map, "internalProperties", self.internal_properties.as_ref());
            crate::put_opt(&mut map, "privateProperties", self.private_properties.as_ref());
            crate::put_opt(&mut map, "exceptionDetails", self.exception_details.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-PropertyDescriptor>
    #[derive(Clone)]
    pub struct PropertyDescriptor {
        pub name: String,
        pub value: Option<RemoteObject>,
        pub writable: Option<bool>,
        pub get: Option<RemoteObject>,
        pub set: Option<RemoteObject>,
        pub configurable: bool,
        pub enumerable: bool,
        pub was_thrown: Option<bool>,
        pub is_own: Option<bool>,
        pub symbol: Option<RemoteObject>,
    }

    impl crate::FromValue for PropertyDescriptor {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::opt_parse(map, "value")?,
                writable: crate::opt_parse(map, "writable")?,
                get: crate::opt_parse(map, "get")?,
                set: crate::opt_parse(map, "set")?,
                configurable: crate::req_parse(map, "configurable")?,
                enumerable: crate::req_parse(map, "enumerable")?,
                was_thrown: crate::opt_parse(map, "wasThrown")?,
                is_own: crate::opt_parse(map, "isOwn")?,
                symbol: crate::opt_parse(map, "symbol")?,
            })
        }
    }

    impl crate::ToValue for PropertyDescriptor {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "writable", self.writable.as_ref());
            crate::put_opt(&mut map, "get", self.get.as_ref());
            crate::put_opt(&mut map, "set", self.set.as_ref());
            crate::put_val(&mut map, "configurable", &self.configurable);
            crate::put_val(&mut map, "enumerable", &self.enumerable);
            crate::put_opt(&mut map, "wasThrown", self.was_thrown.as_ref());
            crate::put_opt(&mut map, "isOwn", self.is_own.as_ref());
            crate::put_opt(&mut map, "symbol", self.symbol.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-InternalPropertyDescriptor>
    #[derive(Clone)]
    pub struct InternalPropertyDescriptor {
        pub name: String,
        pub value: Option<RemoteObject>,
    }

    impl crate::FromValue for InternalPropertyDescriptor {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for InternalPropertyDescriptor {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-PrivatePropertyDescriptor>
    #[derive(Clone)]
    pub struct PrivatePropertyDescriptor {
        pub name: String,
        pub value: Option<RemoteObject>,
        pub get: Option<RemoteObject>,
        pub set: Option<RemoteObject>,
    }

    impl crate::FromValue for PrivatePropertyDescriptor {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::opt_parse(map, "value")?,
                get: crate::opt_parse(map, "get")?,
                set: crate::opt_parse(map, "set")?,
            })
        }
    }

    impl crate::ToValue for PrivatePropertyDescriptor {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_opt(&mut map, "value", self.value.as_ref());
            crate::put_opt(&mut map, "get", self.get.as_ref());
            crate::put_opt(&mut map, "set", self.set.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObject>
    #[derive(Clone)]
    pub struct ReleaseObjectParams {
        pub object_id: RemoteObjectId,
    }

    impl crate::FromValue for ReleaseObjectParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                object_id: crate::req_parse(map, "objectId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObject>
    #[derive(Clone)]
    pub struct ReleaseObjectResult {}

    impl crate::ToValue for ReleaseObjectResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObjectGroup>
    #[derive(Clone)]
    pub struct ReleaseObjectGroupParams {
        pub object_group: String,
    }

    impl crate::FromValue for ReleaseObjectGroupParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                object_group: crate::req_parse(map, "objectGroup")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObjectGroup>
    #[derive(Clone)]
    pub struct ReleaseObjectGroupResult {}

    impl crate::ToValue for ReleaseObjectGroupResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runIfWaitingForDebugger>
    #[derive(Clone)]
    pub struct RunIfWaitingForDebuggerParams {}

    impl crate::FromValue for RunIfWaitingForDebuggerParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runIfWaitingForDebugger>
    #[derive(Clone)]
    pub struct RunIfWaitingForDebuggerResult {}

    impl crate::ToValue for RunIfWaitingForDebuggerResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runScript>
    #[derive(Clone)]
    pub struct RunScriptParams {
        pub script_id: ScriptId,
        pub execution_context_id: Option<ExecutionContextId>,
        pub object_group: Option<String>,
        pub silent: Option<bool>,
        pub include_command_line_api: Option<bool>,
        pub return_by_value: Option<bool>,
        pub generate_preview: Option<bool>,
        pub await_promise: Option<bool>,
    }

    impl crate::FromValue for RunScriptParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                script_id: crate::req_parse(map, "scriptId")?,
                execution_context_id: crate::opt_parse(map, "executionContextId")?,
                object_group: crate::opt_parse(map, "objectGroup")?,
                silent: crate::opt_parse(map, "silent")?,
                include_command_line_api: crate::opt_parse(map, "includeCommandLineAPI")?,
                return_by_value: crate::opt_parse(map, "returnByValue")?,
                generate_preview: crate::opt_parse(map, "generatePreview")?,
                await_promise: crate::opt_parse(map, "awaitPromise")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runScript>
    #[derive(Clone)]
    pub struct RunScriptResult {
        pub result: RemoteObject,
        pub exception_details: Option<ExceptionDetails>,
    }

    impl crate::ToValue for RunScriptResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "result", &self.result);
            crate::put_opt(&mut map, "exceptionDetails", self.exception_details.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled>
    #[derive(Clone)]
    pub struct BindingCalledEvent {
        pub name: String,
        pub payload: String,
        pub execution_context_id: ExecutionContextId,
    }

    impl crate::ToValue for BindingCalledEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "payload", &self.payload);
            crate::put_val(&mut map, "executionContextId", &self.execution_context_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled>
    #[derive(Clone)]
    pub struct ConsoleApiCalledEvent {
        pub r#type: ConsoleApiCalledType,
        pub args: Vec<RemoteObject>,
        pub execution_context_id: ExecutionContextId,
        pub timestamp: Timestamp,
        pub stack_trace: Option<StackTrace>,
        pub context: Option<String>,
    }

    impl crate::ToValue for ConsoleApiCalledEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "args", &self.args);
            crate::put_val(&mut map, "executionContextId", &self.execution_context_id);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "stackTrace", self.stack_trace.as_ref());
            crate::put_opt(&mut map, "context", self.context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ConsoleApiCalledType {
        Log,
        Debug,
        Info,
        Error,
        Warning,
        Dir,
        Dirxml,
        Table,
        Trace,
        Clear,
        StartGroup,
        StartGroupCollapsed,
        EndGroup,
        Assert,
        Profile,
        ProfileEnd,
        Count,
        TimeEnd,
    }

    impl crate::ToValue for ConsoleApiCalledType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Log => "log",
                Self::Debug => "debug",
                Self::Info => "info",
                Self::Error => "error",
                Self::Warning => "warning",
                Self::Dir => "dir",
                Self::Dirxml => "dirxml",
                Self::Table => "table",
                Self::Trace => "trace",
                Self::Clear => "clear",
                Self::StartGroup => "startGroup",
                Self::StartGroupCollapsed => "startGroupCollapsed",
                Self::EndGroup => "endGroup",
                Self::Assert => "assert",
                Self::Profile => "profile",
                Self::ProfileEnd => "profileEnd",
                Self::Count => "count",
                Self::TimeEnd => "timeEnd",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-Timestamp>
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Timestamp(pub f64);

    impl crate::ToValue for Timestamp {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown>
    #[derive(Clone)]
    pub struct ExceptionThrownEvent {
        pub timestamp: Timestamp,
        pub exception_details: ExceptionDetails,
    }

    impl crate::ToValue for ExceptionThrownEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "exceptionDetails", &self.exception_details);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated>
    #[derive(Clone)]
    pub struct ExecutionContextCreatedEvent {
        pub context: ExecutionContextDescription,
    }

    impl crate::ToValue for ExecutionContextCreatedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextDescription>
    #[derive(Clone)]
    pub struct ExecutionContextDescription {
        pub id: ExecutionContextId,
        pub origin: String,
        pub name: String,
        pub unique_id: String,
        pub aux_data: Option<serde_json::Map<String, serde_json::Value>>,
    }

    impl crate::ToValue for ExecutionContextDescription {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "uniqueId", &self.unique_id);
            crate::put_opt(&mut map, "auxData", self.aux_data.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextDestroyed>
    #[derive(Clone)]
    pub struct ExecutionContextDestroyedEvent {
        pub execution_context_id: ExecutionContextId,
        pub execution_context_unique_id: String,
    }

    impl crate::ToValue for ExecutionContextDestroyedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "executionContextId", &self.execution_context_id);
            crate::put_val(&mut map, "executionContextUniqueId", &self.execution_context_unique_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextsCleared>
    #[derive(Clone)]
    pub struct ExecutionContextsClearedEvent {}

    impl crate::ToValue for ExecutionContextsClearedEvent {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding>
        AddBinding(AddBindingParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn>
        CallFunctionOn(CallFunctionOnParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-compileScript>
        CompileScript(CompileScriptParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-disable>
        Disable(DisableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-enable>
        Enable(EnableParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate>
        Evaluate(EvaluateParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-getProperties>
        GetProperties(GetPropertiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObject>
        ReleaseObject(ReleaseObjectParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObjectGroup>
        ReleaseObjectGroup(ReleaseObjectGroupParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runIfWaitingForDebugger>
        RunIfWaitingForDebugger(RunIfWaitingForDebuggerParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runScript>
        RunScript(RunScriptParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "addBinding" => params_of(params).map(Self::AddBinding),
                "callFunctionOn" => params_of(params).map(Self::CallFunctionOn),
                "compileScript" => params_of(params).map(Self::CompileScript),
                "disable" => params_of(params).map(Self::Disable),
                "enable" => params_of(params).map(Self::Enable),
                "evaluate" => params_of(params).map(Self::Evaluate),
                "getProperties" => params_of(params).map(Self::GetProperties),
                "releaseObject" => params_of(params).map(Self::ReleaseObject),
                "releaseObjectGroup" => params_of(params).map(Self::ReleaseObjectGroup),
                "runIfWaitingForDebugger" => params_of(params).map(Self::RunIfWaitingForDebugger),
                "runScript" => params_of(params).map(Self::RunScript),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod security {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Security/#type-MixedContentType>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MixedContentType {
        Blockable,
        OptionallyBlockable,
        None,
    }

    impl crate::ToValue for MixedContentType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Blockable => "blockable",
                Self::OptionallyBlockable => "optionally-blockable",
                Self::None => "none",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Security/#type-SecurityState>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SecurityState {
        Unknown,
        Neutral,
        Insecure,
        Secure,
        Info,
        InsecureBroken,
    }

    impl crate::ToValue for SecurityState {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Unknown => "unknown",
                Self::Neutral => "neutral",
                Self::Insecure => "insecure",
                Self::Secure => "secure",
                Self::Info => "info",
                Self::InsecureBroken => "insecure-broken",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Security/#type-CertificateId>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct CertificateId(pub i64);

    impl crate::ToValue for CertificateId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }
}

#[rustfmt::skip]
pub mod storage {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-clearCookies>
    #[derive(Clone)]
    pub struct ClearCookiesParams {
        pub browser_context_id: Option<super::browser::BrowserContextId>,
    }

    impl crate::FromValue for ClearCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                browser_context_id: crate::opt_parse(map, "browserContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-clearCookies>
    #[derive(Clone)]
    pub struct ClearCookiesResult {}

    impl crate::ToValue for ClearCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getCookies>
    #[derive(Clone)]
    pub struct GetCookiesParams {
        pub browser_context_id: Option<super::browser::BrowserContextId>,
    }

    impl crate::FromValue for GetCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                browser_context_id: crate::opt_parse(map, "browserContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getCookies>
    #[derive(Clone)]
    pub struct GetCookiesResult {
        pub cookies: Vec<super::network::Cookie>,
    }

    impl crate::ToValue for GetCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "cookies", &self.cookies);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getStorageKey>
    #[derive(Clone)]
    pub struct GetStorageKeyParams {
        pub frame_id: Option<super::page::FrameId>,
    }

    impl crate::FromValue for GetStorageKeyParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                frame_id: crate::opt_parse(map, "frameId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getStorageKey>
    #[derive(Clone)]
    pub struct GetStorageKeyResult {
        pub storage_key: SerializedStorageKey,
    }

    impl crate::ToValue for GetStorageKeyResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "storageKey", &self.storage_key);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#type-SerializedStorageKey>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct SerializedStorageKey(pub String);

    impl crate::ToValue for SerializedStorageKey {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-setCookies>
    #[derive(Clone)]
    pub struct SetCookiesParams {
        pub cookies: Vec<super::network::CookieParam>,
        pub browser_context_id: Option<super::browser::BrowserContextId>,
    }

    impl crate::FromValue for SetCookiesParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                cookies: crate::req_parse(map, "cookies")?,
                browser_context_id: crate::opt_parse(map, "browserContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-setCookies>
    #[derive(Clone)]
    pub struct SetCookiesResult {}

    impl crate::ToValue for SetCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-clearCookies>
        ClearCookies(ClearCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getCookies>
        GetCookies(GetCookiesParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getStorageKey>
        GetStorageKey(GetStorageKeyParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-setCookies>
        SetCookies(SetCookiesParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "clearCookies" => params_of(params).map(Self::ClearCookies),
                "getCookies" => params_of(params).map(Self::GetCookies),
                "getStorageKey" => params_of(params).map(Self::GetStorageKey),
                "setCookies" => params_of(params).map(Self::SetCookies),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod target {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToBrowserTarget>
    #[derive(Clone)]
    pub struct AttachToBrowserTargetParams {}

    impl crate::FromValue for AttachToBrowserTargetParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToBrowserTarget>
    #[derive(Clone)]
    pub struct AttachToBrowserTargetResult {
        pub session_id: SessionId,
    }

    impl crate::ToValue for AttachToBrowserTargetResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "sessionId", &self.session_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-SessionID>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct SessionId(pub String);

    impl crate::FromValue for SessionId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for SessionId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToTarget>
    #[derive(Clone)]
    pub struct AttachToTargetParams {
        pub target_id: TargetId,
        pub flatten: Option<bool>,
    }

    impl crate::FromValue for AttachToTargetParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                target_id: crate::req_parse(map, "targetId")?,
                flatten: crate::opt_parse(map, "flatten")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetID>
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct TargetId(pub String);

    impl crate::FromValue for TargetId {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for TargetId {
        fn to_value(&self) -> serde_json::Value {
            self.0.to_value()
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToTarget>
    #[derive(Clone)]
    pub struct AttachToTargetResult {
        pub session_id: SessionId,
    }

    impl crate::ToValue for AttachToTargetResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "sessionId", &self.session_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-closeTarget>
    #[derive(Clone)]
    pub struct CloseTargetParams {
        pub target_id: TargetId,
    }

    impl crate::FromValue for CloseTargetParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                target_id: crate::req_parse(map, "targetId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-closeTarget>
    #[derive(Clone)]
    pub struct CloseTargetResult {
        pub success: bool,
    }

    impl crate::ToValue for CloseTargetResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "success", &self.success);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createBrowserContext>
    #[derive(Clone)]
    pub struct CreateBrowserContextParams {
        pub dispose_on_detach: Option<bool>,
        pub proxy_server: Option<String>,
        pub proxy_bypass_list: Option<String>,
        pub origins_with_universal_network_access: Option<Vec<String>>,
    }

    impl crate::FromValue for CreateBrowserContextParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                dispose_on_detach: crate::opt_parse(map, "disposeOnDetach")?,
                proxy_server: crate::opt_parse(map, "proxyServer")?,
                proxy_bypass_list: crate::opt_parse(map, "proxyBypassList")?,
                origins_with_universal_network_access: crate::opt_parse(map, "originsWithUniversalNetworkAccess")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createBrowserContext>
    #[derive(Clone)]
    pub struct CreateBrowserContextResult {
        pub browser_context_id: super::browser::BrowserContextId,
    }

    impl crate::ToValue for CreateBrowserContextResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "browserContextId", &self.browser_context_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createTarget>
    #[derive(Clone)]
    pub struct CreateTargetParams {
        pub url: String,
        pub left: Option<i64>,
        pub top: Option<i64>,
        pub width: Option<i64>,
        pub height: Option<i64>,
        pub window_state: Option<WindowState>,
        pub browser_context_id: Option<super::browser::BrowserContextId>,
        pub enable_begin_frame_control: Option<bool>,
        pub new_window: Option<bool>,
        pub background: Option<bool>,
        pub for_tab: Option<bool>,
        pub hidden: Option<bool>,
        pub focus: Option<bool>,
    }

    impl crate::FromValue for CreateTargetParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                url: crate::req_parse(map, "url")?,
                left: crate::opt_parse(map, "left")?,
                top: crate::opt_parse(map, "top")?,
                width: crate::opt_parse(map, "width")?,
                height: crate::opt_parse(map, "height")?,
                window_state: crate::opt_parse(map, "windowState")?,
                browser_context_id: crate::opt_parse(map, "browserContextId")?,
                enable_begin_frame_control: crate::opt_parse(map, "enableBeginFrameControl")?,
                new_window: crate::opt_parse(map, "newWindow")?,
                background: crate::opt_parse(map, "background")?,
                for_tab: crate::opt_parse(map, "forTab")?,
                hidden: crate::opt_parse(map, "hidden")?,
                focus: crate::opt_parse(map, "focus")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-WindowState>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WindowState {
        Normal,
        Minimized,
        Maximized,
        Fullscreen,
    }

    impl crate::FromValue for WindowState {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "normal" => Ok(Self::Normal),
                "minimized" => Ok(Self::Minimized),
                "maximized" => Ok(Self::Maximized),
                "fullscreen" => Ok(Self::Fullscreen),
                _ => Err(crate::err("invalid WindowState")),
            }
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createTarget>
    #[derive(Clone)]
    pub struct CreateTargetResult {
        pub target_id: TargetId,
    }

    impl crate::ToValue for CreateTargetResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetId", &self.target_id);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget>
    #[derive(Clone)]
    pub struct DetachFromTargetParams {
        pub session_id: Option<SessionId>,
        pub target_id: Option<TargetId>,
    }

    impl crate::FromValue for DetachFromTargetParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                session_id: crate::opt_parse(map, "sessionId")?,
                target_id: crate::opt_parse(map, "targetId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget>
    #[derive(Clone)]
    pub struct DetachFromTargetResult {}

    impl crate::ToValue for DetachFromTargetResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-disposeBrowserContext>
    #[derive(Clone)]
    pub struct DisposeBrowserContextParams {
        pub browser_context_id: super::browser::BrowserContextId,
    }

    impl crate::FromValue for DisposeBrowserContextParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                browser_context_id: crate::req_parse(map, "browserContextId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-disposeBrowserContext>
    #[derive(Clone)]
    pub struct DisposeBrowserContextResult {}

    impl crate::ToValue for DisposeBrowserContextResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getBrowserContexts>
    #[derive(Clone)]
    pub struct GetBrowserContextsParams {}

    impl crate::FromValue for GetBrowserContextsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getBrowserContexts>
    #[derive(Clone)]
    pub struct GetBrowserContextsResult {
        pub browser_context_ids: Vec<super::browser::BrowserContextId>,
        pub default_browser_context_id: Option<super::browser::BrowserContextId>,
    }

    impl crate::ToValue for GetBrowserContextsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "browserContextIds", &self.browser_context_ids);
            crate::put_opt(&mut map, "defaultBrowserContextId", self.default_browser_context_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargetInfo>
    #[derive(Clone)]
    pub struct GetTargetInfoParams {
        pub target_id: Option<TargetId>,
    }

    impl crate::FromValue for GetTargetInfoParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                target_id: crate::opt_parse(map, "targetId")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargetInfo>
    #[derive(Clone)]
    pub struct GetTargetInfoResult {
        pub target_info: TargetInfo,
    }

    impl crate::ToValue for GetTargetInfoResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetInfo", &self.target_info);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetInfo>
    #[derive(Clone)]
    pub struct TargetInfo {
        pub target_id: TargetId,
        pub r#type: String,
        pub title: String,
        pub url: String,
        pub attached: bool,
        pub parent_id: Option<TargetId>,
        pub opener_id: Option<TargetId>,
        pub can_access_opener: bool,
        pub opener_frame_id: Option<super::page::FrameId>,
        pub parent_frame_id: Option<super::page::FrameId>,
        pub browser_context_id: Option<super::browser::BrowserContextId>,
        pub subtype: Option<String>,
        pub embedder_data: Option<serde_json::Map<String, serde_json::Value>>,
    }

    impl crate::ToValue for TargetInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetId", &self.target_id);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "title", &self.title);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "attached", &self.attached);
            crate::put_opt(&mut map, "parentId", self.parent_id.as_ref());
            crate::put_opt(&mut map, "openerId", self.opener_id.as_ref());
            crate::put_val(&mut map, "canAccessOpener", &self.can_access_opener);
            crate::put_opt(&mut map, "openerFrameId", self.opener_frame_id.as_ref());
            crate::put_opt(&mut map, "parentFrameId", self.parent_frame_id.as_ref());
            crate::put_opt(&mut map, "browserContextId", self.browser_context_id.as_ref());
            crate::put_opt(&mut map, "subtype", self.subtype.as_ref());
            crate::put_opt(&mut map, "embedderData", self.embedder_data.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargets>
    #[derive(Clone)]
    pub struct GetTargetsParams {
        pub filter: Option<TargetFilter>,
    }

    impl crate::FromValue for GetTargetsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                filter: crate::opt_parse(map, "filter")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetFilter>
    pub type TargetFilter = Vec<FilterEntry>;

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-FilterEntry>
    #[derive(Clone)]
    pub struct FilterEntry {
        pub exclude: Option<bool>,
        pub r#type: Option<String>,
    }

    impl crate::FromValue for FilterEntry {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                exclude: crate::opt_parse(map, "exclude")?,
                r#type: crate::opt_parse(map, "type")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargets>
    #[derive(Clone)]
    pub struct GetTargetsResult {
        pub target_infos: Vec<TargetInfo>,
    }

    impl crate::ToValue for GetTargetsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetInfos", &self.target_infos);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach>
    #[derive(Clone)]
    pub struct SetAutoAttachParams {
        pub auto_attach: bool,
        pub wait_for_debugger_on_start: bool,
        pub flatten: Option<bool>,
        pub filter: Option<TargetFilter>,
    }

    impl crate::FromValue for SetAutoAttachParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                auto_attach: crate::req_parse(map, "autoAttach")?,
                wait_for_debugger_on_start: crate::req_parse(map, "waitForDebuggerOnStart")?,
                flatten: crate::opt_parse(map, "flatten")?,
                filter: crate::opt_parse(map, "filter")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach>
    #[derive(Clone)]
    pub struct SetAutoAttachResult {}

    impl crate::ToValue for SetAutoAttachResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setDiscoverTargets>
    #[derive(Clone)]
    pub struct SetDiscoverTargetsParams {
        pub discover: bool,
        pub filter: Option<TargetFilter>,
    }

    impl crate::FromValue for SetDiscoverTargetsParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                discover: crate::req_parse(map, "discover")?,
                filter: crate::opt_parse(map, "filter")?,
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setDiscoverTargets>
    #[derive(Clone)]
    pub struct SetDiscoverTargetsResult {}

    impl crate::ToValue for SetDiscoverTargetsResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-attachedToTarget>
    #[derive(Clone)]
    pub struct AttachedToTargetEvent {
        pub session_id: SessionId,
        pub target_info: TargetInfo,
        pub waiting_for_debugger: bool,
    }

    impl crate::ToValue for AttachedToTargetEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "sessionId", &self.session_id);
            crate::put_val(&mut map, "targetInfo", &self.target_info);
            crate::put_val(&mut map, "waitingForDebugger", &self.waiting_for_debugger);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-detachedFromTarget>
    #[derive(Clone)]
    pub struct DetachedFromTargetEvent {
        pub session_id: SessionId,
        pub target_id: Option<TargetId>,
    }

    impl crate::ToValue for DetachedFromTargetEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "sessionId", &self.session_id);
            crate::put_opt(&mut map, "targetId", self.target_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetCrashed>
    #[derive(Clone)]
    pub struct TargetCrashedEvent {
        pub target_id: TargetId,
        pub status: String,
        pub error_code: i64,
    }

    impl crate::ToValue for TargetCrashedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetId", &self.target_id);
            crate::put_val(&mut map, "status", &self.status);
            crate::put_val(&mut map, "errorCode", &self.error_code);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetCreated>
    #[derive(Clone)]
    pub struct TargetCreatedEvent {
        pub target_info: TargetInfo,
    }

    impl crate::ToValue for TargetCreatedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetInfo", &self.target_info);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetDestroyed>
    #[derive(Clone)]
    pub struct TargetDestroyedEvent {
        pub target_id: TargetId,
    }

    impl crate::ToValue for TargetDestroyedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "targetId", &self.target_id);
            serde_json::Value::Object(map)
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToBrowserTarget>
        AttachToBrowserTarget(AttachToBrowserTargetParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToTarget>
        AttachToTarget(AttachToTargetParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-closeTarget>
        CloseTarget(CloseTargetParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createBrowserContext>
        CreateBrowserContext(CreateBrowserContextParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createTarget>
        CreateTarget(CreateTargetParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget>
        DetachFromTarget(DetachFromTargetParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-disposeBrowserContext>
        DisposeBrowserContext(DisposeBrowserContextParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getBrowserContexts>
        GetBrowserContexts(GetBrowserContextsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargetInfo>
        GetTargetInfo(GetTargetInfoParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargets>
        GetTargets(GetTargetsParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach>
        SetAutoAttach(SetAutoAttachParams),
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setDiscoverTargets>
        SetDiscoverTargets(SetDiscoverTargetsParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "attachToBrowserTarget" => params_of(params).map(Self::AttachToBrowserTarget),
                "attachToTarget" => params_of(params).map(Self::AttachToTarget),
                "closeTarget" => params_of(params).map(Self::CloseTarget),
                "createBrowserContext" => params_of(params).map(Self::CreateBrowserContext),
                "createTarget" => params_of(params).map(Self::CreateTarget),
                "detachFromTarget" => params_of(params).map(Self::DetachFromTarget),
                "disposeBrowserContext" => params_of(params).map(Self::DisposeBrowserContext),
                "getBrowserContexts" => params_of(params).map(Self::GetBrowserContexts),
                "getTargetInfo" => params_of(params).map(Self::GetTargetInfo),
                "getTargets" => params_of(params).map(Self::GetTargets),
                "setAutoAttach" => params_of(params).map(Self::SetAutoAttach),
                "setDiscoverTargets" => params_of(params).map(Self::SetDiscoverTargets),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
pub mod tracing {
    /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#method-end>
    #[derive(Clone)]
    pub struct EndParams {}

    impl crate::FromValue for EndParams {
        fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
            let _ = crate::as_object(value)?;
            Ok(Self {})
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#method-end>
    #[derive(Clone)]
    pub struct EndResult {}

    impl crate::ToValue for EndResult {
        fn to_value(&self) -> serde_json::Value {
            serde_json::Value::Object(serde_json::Map::new())
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#event-dataCollected>
    #[derive(Clone)]
    pub struct DataCollectedEvent {
        pub value: Vec<serde_json::Map<String, serde_json::Value>>,
    }

    impl crate::ToValue for DataCollectedEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#event-tracingComplete>
    #[derive(Clone)]
    pub struct TracingCompleteEvent {
        pub data_loss_occurred: bool,
        pub stream: Option<super::io::StreamHandle>,
        pub trace_format: Option<StreamFormat>,
        pub stream_compression: Option<StreamCompression>,
    }

    impl crate::ToValue for TracingCompleteEvent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "dataLossOccurred", &self.data_loss_occurred);
            crate::put_opt(&mut map, "stream", self.stream.as_ref());
            crate::put_opt(&mut map, "traceFormat", self.trace_format.as_ref());
            crate::put_opt(&mut map, "streamCompression", self.stream_compression.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#type-StreamFormat>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StreamFormat {
        Json,
        Proto,
    }

    impl crate::ToValue for StreamFormat {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::Json => "json",
                Self::Proto => "proto",
            })
        }
    }

    /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#type-StreamCompression>
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StreamCompression {
        None,
        Gzip,
    }

    impl crate::ToValue for StreamCompression {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(match self {
                Self::None => "none",
                Self::Gzip => "gzip",
            })
        }
    }

    use super::{CommandError, params_of};

    #[derive(Clone)]
    pub enum Command {
        /// <https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#method-end>
        End(EndParams),
    }

    impl Command {
        pub(super) fn parse(
            name: &str,
            params: Option<&serde_json::Value>,
        ) -> Result<Self, CommandError> {
            match name {
                "end" => params_of(params).map(Self::End),
                _ => Err(CommandError::MethodNotFound),
            }
        }
    }
}

#[rustfmt::skip]
#[derive(Clone)]
pub enum Command {
    Accessibility(accessibility::Command),
    Browser(browser::Command),
    Css(css::Command),
    Dom(dom::Command),
    Emulation(emulation::Command),
    Extensions(extensions::Command),
    Fetch(fetch::Command),
    Input(input::Command),
    Inspector(inspector::Command),
    Log(log::Command),
    Network(network::Command),
    Overlay(overlay::Command),
    Page(page::Command),
    Runtime(runtime::Command),
    Storage(storage::Command),
    Target(target::Command),
    Tracing(tracing::Command),
}

#[rustfmt::skip]
impl Command {
    pub fn parse(method: &str, params: Option<&serde_json::Value>) -> Result<Self, CommandError> {
        match method.split_once('.') {
            Some(("Accessibility", name)) => {
                accessibility::Command::parse(name, params).map(Self::Accessibility)
            }
            Some(("Browser", name)) => browser::Command::parse(name, params).map(Self::Browser),
            Some(("CSS", name)) => css::Command::parse(name, params).map(Self::Css),
            Some(("DOM", name)) => dom::Command::parse(name, params).map(Self::Dom),
            Some(("Emulation", name)) => {
                emulation::Command::parse(name, params).map(Self::Emulation)
            }
            Some(("Extensions", name)) => {
                extensions::Command::parse(name, params).map(Self::Extensions)
            }
            Some(("Fetch", name)) => fetch::Command::parse(name, params).map(Self::Fetch),
            Some(("Input", name)) => input::Command::parse(name, params).map(Self::Input),
            Some(("Inspector", name)) => {
                inspector::Command::parse(name, params).map(Self::Inspector)
            }
            Some(("Log", name)) => log::Command::parse(name, params).map(Self::Log),
            Some(("Network", name)) => network::Command::parse(name, params).map(Self::Network),
            Some(("Overlay", name)) => overlay::Command::parse(name, params).map(Self::Overlay),
            Some(("Page", name)) => page::Command::parse(name, params).map(Self::Page),
            Some(("Runtime", name)) => runtime::Command::parse(name, params).map(Self::Runtime),
            Some(("Storage", name)) => storage::Command::parse(name, params).map(Self::Storage),
            Some(("Target", name)) => target::Command::parse(name, params).map(Self::Target),
            Some(("Tracing", name)) => tracing::Command::parse(name, params).map(Self::Tracing),
            _ => Err(CommandError::MethodNotFound),
        }
    }
}

impl Method for accessibility::DisableParams {
    const NAME: &'static str = "Accessibility.disable";
    type Result = accessibility::DisableResult;
}

impl Method for accessibility::EnableParams {
    const NAME: &'static str = "Accessibility.enable";
    type Result = accessibility::EnableResult;
}

impl Method for accessibility::GetFullAxTreeParams {
    const NAME: &'static str = "Accessibility.getFullAXTree";
    type Result = accessibility::GetFullAxTreeResult;
}

impl Method for browser::CancelDownloadParams {
    const NAME: &'static str = "Browser.cancelDownload";
    type Result = browser::CancelDownloadResult;
}

impl Method for browser::CloseParams {
    const NAME: &'static str = "Browser.close";
    type Result = browser::CloseResult;
}

impl Method for browser::GetVersionParams {
    const NAME: &'static str = "Browser.getVersion";
    type Result = browser::GetVersionResult;
}

impl Method for browser::SetDownloadBehaviorParams {
    const NAME: &'static str = "Browser.setDownloadBehavior";
    type Result = browser::SetDownloadBehaviorResult;
}

impl Method for css::DisableParams {
    const NAME: &'static str = "CSS.disable";
    type Result = css::DisableResult;
}

impl Method for css::EnableParams {
    const NAME: &'static str = "CSS.enable";
    type Result = css::EnableResult;
}

impl Method for css::GetComputedStyleForNodeParams {
    const NAME: &'static str = "CSS.getComputedStyleForNode";
    type Result = css::GetComputedStyleForNodeResult;
}

impl Method for dom::DescribeNodeParams {
    const NAME: &'static str = "DOM.describeNode";
    type Result = dom::DescribeNodeResult;
}

impl Method for dom::DisableParams {
    const NAME: &'static str = "DOM.disable";
    type Result = dom::DisableResult;
}

impl Method for dom::EnableParams {
    const NAME: &'static str = "DOM.enable";
    type Result = dom::EnableResult;
}

impl Method for dom::FocusParams {
    const NAME: &'static str = "DOM.focus";
    type Result = dom::FocusResult;
}

impl Method for dom::GetAttributesParams {
    const NAME: &'static str = "DOM.getAttributes";
    type Result = dom::GetAttributesResult;
}

impl Method for dom::GetBoxModelParams {
    const NAME: &'static str = "DOM.getBoxModel";
    type Result = dom::GetBoxModelResult;
}

impl Method for dom::GetContentQuadsParams {
    const NAME: &'static str = "DOM.getContentQuads";
    type Result = dom::GetContentQuadsResult;
}

impl Method for dom::GetDocumentParams {
    const NAME: &'static str = "DOM.getDocument";
    type Result = dom::GetDocumentResult;
}

impl Method for dom::GetNodeForLocationParams {
    const NAME: &'static str = "DOM.getNodeForLocation";
    type Result = dom::GetNodeForLocationResult;
}

impl Method for dom::GetOuterHtmlParams {
    const NAME: &'static str = "DOM.getOuterHTML";
    type Result = dom::GetOuterHtmlResult;
}

impl Method for dom::QuerySelectorParams {
    const NAME: &'static str = "DOM.querySelector";
    type Result = dom::QuerySelectorResult;
}

impl Method for dom::QuerySelectorAllParams {
    const NAME: &'static str = "DOM.querySelectorAll";
    type Result = dom::QuerySelectorAllResult;
}

impl Method for dom::RemoveAttributeParams {
    const NAME: &'static str = "DOM.removeAttribute";
    type Result = dom::RemoveAttributeResult;
}

impl Method for dom::RemoveNodeParams {
    const NAME: &'static str = "DOM.removeNode";
    type Result = dom::RemoveNodeResult;
}

impl Method for dom::RequestChildNodesParams {
    const NAME: &'static str = "DOM.requestChildNodes";
    type Result = dom::RequestChildNodesResult;
}

impl Method for dom::ResolveNodeParams {
    const NAME: &'static str = "DOM.resolveNode";
    type Result = dom::ResolveNodeResult;
}

impl Method for dom::ScrollIntoViewIfNeededParams {
    const NAME: &'static str = "DOM.scrollIntoViewIfNeeded";
    type Result = dom::ScrollIntoViewIfNeededResult;
}

impl Method for dom::SetAttributeValueParams {
    const NAME: &'static str = "DOM.setAttributeValue";
    type Result = dom::SetAttributeValueResult;
}

impl Method for dom::SetFileInputFilesParams {
    const NAME: &'static str = "DOM.setFileInputFiles";
    type Result = dom::SetFileInputFilesResult;
}

impl Method for emulation::ClearDeviceMetricsOverrideParams {
    const NAME: &'static str = "Emulation.clearDeviceMetricsOverride";
    type Result = emulation::ClearDeviceMetricsOverrideResult;
}

impl Method for emulation::ClearGeolocationOverrideParams {
    const NAME: &'static str = "Emulation.clearGeolocationOverride";
    type Result = emulation::ClearGeolocationOverrideResult;
}

impl Method for emulation::SetDefaultBackgroundColorOverrideParams {
    const NAME: &'static str = "Emulation.setDefaultBackgroundColorOverride";
    type Result = emulation::SetDefaultBackgroundColorOverrideResult;
}

impl Method for emulation::SetDeviceMetricsOverrideParams {
    const NAME: &'static str = "Emulation.setDeviceMetricsOverride";
    type Result = emulation::SetDeviceMetricsOverrideResult;
}

impl Method for emulation::SetEmulatedMediaParams {
    const NAME: &'static str = "Emulation.setEmulatedMedia";
    type Result = emulation::SetEmulatedMediaResult;
}

impl Method for emulation::SetFocusEmulationEnabledParams {
    const NAME: &'static str = "Emulation.setFocusEmulationEnabled";
    type Result = emulation::SetFocusEmulationEnabledResult;
}

impl Method for emulation::SetGeolocationOverrideParams {
    const NAME: &'static str = "Emulation.setGeolocationOverride";
    type Result = emulation::SetGeolocationOverrideResult;
}

impl Method for emulation::SetLocaleOverrideParams {
    const NAME: &'static str = "Emulation.setLocaleOverride";
    type Result = emulation::SetLocaleOverrideResult;
}

impl Method for emulation::SetTimezoneOverrideParams {
    const NAME: &'static str = "Emulation.setTimezoneOverride";
    type Result = emulation::SetTimezoneOverrideResult;
}

impl Method for emulation::SetUserAgentOverrideParams {
    const NAME: &'static str = "Emulation.setUserAgentOverride";
    type Result = emulation::SetUserAgentOverrideResult;
}

impl Method for extensions::ClearStorageItemsParams {
    const NAME: &'static str = "Extensions.clearStorageItems";
    type Result = extensions::ClearStorageItemsResult;
}

impl Method for extensions::GetExtensionsParams {
    const NAME: &'static str = "Extensions.getExtensions";
    type Result = extensions::GetExtensionsResult;
}

impl Method for extensions::GetStorageItemsParams {
    const NAME: &'static str = "Extensions.getStorageItems";
    type Result = extensions::GetStorageItemsResult;
}

impl Method for extensions::LoadUnpackedParams {
    const NAME: &'static str = "Extensions.loadUnpacked";
    type Result = extensions::LoadUnpackedResult;
}

impl Method for extensions::RemoveStorageItemsParams {
    const NAME: &'static str = "Extensions.removeStorageItems";
    type Result = extensions::RemoveStorageItemsResult;
}

impl Method for extensions::SetStorageItemsParams {
    const NAME: &'static str = "Extensions.setStorageItems";
    type Result = extensions::SetStorageItemsResult;
}

impl Method for extensions::TriggerActionParams {
    const NAME: &'static str = "Extensions.triggerAction";
    type Result = extensions::TriggerActionResult;
}

impl Method for extensions::UninstallParams {
    const NAME: &'static str = "Extensions.uninstall";
    type Result = extensions::UninstallResult;
}

impl Method for fetch::ContinueRequestParams {
    const NAME: &'static str = "Fetch.continueRequest";
    type Result = fetch::ContinueRequestResult;
}

impl Method for fetch::ContinueResponseParams {
    const NAME: &'static str = "Fetch.continueResponse";
    type Result = fetch::ContinueResponseResult;
}

impl Method for fetch::ContinueWithAuthParams {
    const NAME: &'static str = "Fetch.continueWithAuth";
    type Result = fetch::ContinueWithAuthResult;
}

impl Method for fetch::DisableParams {
    const NAME: &'static str = "Fetch.disable";
    type Result = fetch::DisableResult;
}

impl Method for fetch::EnableParams {
    const NAME: &'static str = "Fetch.enable";
    type Result = fetch::EnableResult;
}

impl Method for fetch::FailRequestParams {
    const NAME: &'static str = "Fetch.failRequest";
    type Result = fetch::FailRequestResult;
}

impl Method for fetch::FulfillRequestParams {
    const NAME: &'static str = "Fetch.fulfillRequest";
    type Result = fetch::FulfillRequestResult;
}

impl Method for input::DispatchKeyEventParams {
    const NAME: &'static str = "Input.dispatchKeyEvent";
    type Result = input::DispatchKeyEventResult;
}

impl Method for input::DispatchMouseEventParams {
    const NAME: &'static str = "Input.dispatchMouseEvent";
    type Result = input::DispatchMouseEventResult;
}

impl Method for input::DispatchTouchEventParams {
    const NAME: &'static str = "Input.dispatchTouchEvent";
    type Result = input::DispatchTouchEventResult;
}

impl Method for input::EmulateTouchFromMouseEventParams {
    const NAME: &'static str = "Input.emulateTouchFromMouseEvent";
    type Result = input::EmulateTouchFromMouseEventResult;
}

impl Method for input::InsertTextParams {
    const NAME: &'static str = "Input.insertText";
    type Result = input::InsertTextResult;
}

impl Method for input::SetInterceptDragsParams {
    const NAME: &'static str = "Input.setInterceptDrags";
    type Result = input::SetInterceptDragsResult;
}

impl Method for inspector::DisableParams {
    const NAME: &'static str = "Inspector.disable";
    type Result = inspector::DisableResult;
}

impl Method for inspector::EnableParams {
    const NAME: &'static str = "Inspector.enable";
    type Result = inspector::EnableResult;
}

impl Method for log::DisableParams {
    const NAME: &'static str = "Log.disable";
    type Result = log::DisableResult;
}

impl Method for log::EnableParams {
    const NAME: &'static str = "Log.enable";
    type Result = log::EnableResult;
}

impl Method for network::ClearBrowserCacheParams {
    const NAME: &'static str = "Network.clearBrowserCache";
    type Result = network::ClearBrowserCacheResult;
}

impl Method for network::ClearBrowserCookiesParams {
    const NAME: &'static str = "Network.clearBrowserCookies";
    type Result = network::ClearBrowserCookiesResult;
}

impl Method for network::DeleteCookiesParams {
    const NAME: &'static str = "Network.deleteCookies";
    type Result = network::DeleteCookiesResult;
}

impl Method for network::DisableParams {
    const NAME: &'static str = "Network.disable";
    type Result = network::DisableResult;
}

impl Method for network::EnableParams {
    const NAME: &'static str = "Network.enable";
    type Result = network::EnableResult;
}

impl Method for network::GetAllCookiesParams {
    const NAME: &'static str = "Network.getAllCookies";
    type Result = network::GetAllCookiesResult;
}

impl Method for network::GetCookiesParams {
    const NAME: &'static str = "Network.getCookies";
    type Result = network::GetCookiesResult;
}

impl Method for network::GetRequestPostDataParams {
    const NAME: &'static str = "Network.getRequestPostData";
    type Result = network::GetRequestPostDataResult;
}

impl Method for network::GetResponseBodyParams {
    const NAME: &'static str = "Network.getResponseBody";
    type Result = network::GetResponseBodyResult;
}

impl Method for network::SetBlockedUrLsParams {
    const NAME: &'static str = "Network.setBlockedURLs";
    type Result = network::SetBlockedUrLsResult;
}

impl Method for network::SetBypassServiceWorkerParams {
    const NAME: &'static str = "Network.setBypassServiceWorker";
    type Result = network::SetBypassServiceWorkerResult;
}

impl Method for network::SetCacheDisabledParams {
    const NAME: &'static str = "Network.setCacheDisabled";
    type Result = network::SetCacheDisabledResult;
}

impl Method for network::SetCookieParams {
    const NAME: &'static str = "Network.setCookie";
    type Result = network::SetCookieResult;
}

impl Method for network::SetCookiesParams {
    const NAME: &'static str = "Network.setCookies";
    type Result = network::SetCookiesResult;
}

impl Method for network::SetExtraHttpHeadersParams {
    const NAME: &'static str = "Network.setExtraHTTPHeaders";
    type Result = network::SetExtraHttpHeadersResult;
}

impl Method for network::SetUserAgentOverrideParams {
    const NAME: &'static str = "Network.setUserAgentOverride";
    type Result = network::SetUserAgentOverrideResult;
}

impl Method for overlay::DisableParams {
    const NAME: &'static str = "Overlay.disable";
    type Result = overlay::DisableResult;
}

impl Method for overlay::EnableParams {
    const NAME: &'static str = "Overlay.enable";
    type Result = overlay::EnableResult;
}

impl Method for page::AddScriptToEvaluateOnNewDocumentParams {
    const NAME: &'static str = "Page.addScriptToEvaluateOnNewDocument";
    type Result = page::AddScriptToEvaluateOnNewDocumentResult;
}

impl Method for page::BringToFrontParams {
    const NAME: &'static str = "Page.bringToFront";
    type Result = page::BringToFrontResult;
}

impl Method for page::CaptureScreenshotParams {
    const NAME: &'static str = "Page.captureScreenshot";
    type Result = page::CaptureScreenshotResult;
}

impl Method for page::CrashParams {
    const NAME: &'static str = "Page.crash";
    type Result = page::CrashResult;
}

impl Method for page::CreateIsolatedWorldParams {
    const NAME: &'static str = "Page.createIsolatedWorld";
    type Result = page::CreateIsolatedWorldResult;
}

impl Method for page::DisableParams {
    const NAME: &'static str = "Page.disable";
    type Result = page::DisableResult;
}

impl Method for page::EnableParams {
    const NAME: &'static str = "Page.enable";
    type Result = page::EnableResult;
}

impl Method for page::GetFrameTreeParams {
    const NAME: &'static str = "Page.getFrameTree";
    type Result = page::GetFrameTreeResult;
}

impl Method for page::GetLayoutMetricsParams {
    const NAME: &'static str = "Page.getLayoutMetrics";
    type Result = page::GetLayoutMetricsResult;
}

impl Method for page::GetNavigationHistoryParams {
    const NAME: &'static str = "Page.getNavigationHistory";
    type Result = page::GetNavigationHistoryResult;
}

impl Method for page::GetResourceTreeParams {
    const NAME: &'static str = "Page.getResourceTree";
    type Result = page::GetResourceTreeResult;
}

impl Method for page::HandleJavaScriptDialogParams {
    const NAME: &'static str = "Page.handleJavaScriptDialog";
    type Result = page::HandleJavaScriptDialogResult;
}

impl Method for page::NavigateParams {
    const NAME: &'static str = "Page.navigate";
    type Result = page::NavigateResult;
}

impl Method for page::NavigateToHistoryEntryParams {
    const NAME: &'static str = "Page.navigateToHistoryEntry";
    type Result = page::NavigateToHistoryEntryResult;
}

impl Method for page::ReloadParams {
    const NAME: &'static str = "Page.reload";
    type Result = page::ReloadResult;
}

impl Method for page::RemoveScriptToEvaluateOnNewDocumentParams {
    const NAME: &'static str = "Page.removeScriptToEvaluateOnNewDocument";
    type Result = page::RemoveScriptToEvaluateOnNewDocumentResult;
}

impl Method for page::ScreencastFrameAckParams {
    const NAME: &'static str = "Page.screencastFrameAck";
    type Result = page::ScreencastFrameAckResult;
}

impl Method for page::SetDocumentContentParams {
    const NAME: &'static str = "Page.setDocumentContent";
    type Result = page::SetDocumentContentResult;
}

impl Method for page::SetFontFamiliesParams {
    const NAME: &'static str = "Page.setFontFamilies";
    type Result = page::SetFontFamiliesResult;
}

impl Method for page::SetLifecycleEventsEnabledParams {
    const NAME: &'static str = "Page.setLifecycleEventsEnabled";
    type Result = page::SetLifecycleEventsEnabledResult;
}

impl Method for page::StartScreencastParams {
    const NAME: &'static str = "Page.startScreencast";
    type Result = page::StartScreencastResult;
}

impl Method for page::StopLoadingParams {
    const NAME: &'static str = "Page.stopLoading";
    type Result = page::StopLoadingResult;
}

impl Method for page::StopScreencastParams {
    const NAME: &'static str = "Page.stopScreencast";
    type Result = page::StopScreencastResult;
}

impl Method for runtime::AddBindingParams {
    const NAME: &'static str = "Runtime.addBinding";
    type Result = runtime::AddBindingResult;
}

impl Method for runtime::CallFunctionOnParams {
    const NAME: &'static str = "Runtime.callFunctionOn";
    type Result = runtime::CallFunctionOnResult;
}

impl Method for runtime::CompileScriptParams {
    const NAME: &'static str = "Runtime.compileScript";
    type Result = runtime::CompileScriptResult;
}

impl Method for runtime::DisableParams {
    const NAME: &'static str = "Runtime.disable";
    type Result = runtime::DisableResult;
}

impl Method for runtime::EnableParams {
    const NAME: &'static str = "Runtime.enable";
    type Result = runtime::EnableResult;
}

impl Method for runtime::EvaluateParams {
    const NAME: &'static str = "Runtime.evaluate";
    type Result = runtime::EvaluateResult;
}

impl Method for runtime::GetPropertiesParams {
    const NAME: &'static str = "Runtime.getProperties";
    type Result = runtime::GetPropertiesResult;
}

impl Method for runtime::ReleaseObjectParams {
    const NAME: &'static str = "Runtime.releaseObject";
    type Result = runtime::ReleaseObjectResult;
}

impl Method for runtime::ReleaseObjectGroupParams {
    const NAME: &'static str = "Runtime.releaseObjectGroup";
    type Result = runtime::ReleaseObjectGroupResult;
}

impl Method for runtime::RunIfWaitingForDebuggerParams {
    const NAME: &'static str = "Runtime.runIfWaitingForDebugger";
    type Result = runtime::RunIfWaitingForDebuggerResult;
}

impl Method for runtime::RunScriptParams {
    const NAME: &'static str = "Runtime.runScript";
    type Result = runtime::RunScriptResult;
}

impl Method for storage::ClearCookiesParams {
    const NAME: &'static str = "Storage.clearCookies";
    type Result = storage::ClearCookiesResult;
}

impl Method for storage::GetCookiesParams {
    const NAME: &'static str = "Storage.getCookies";
    type Result = storage::GetCookiesResult;
}

impl Method for storage::GetStorageKeyParams {
    const NAME: &'static str = "Storage.getStorageKey";
    type Result = storage::GetStorageKeyResult;
}

impl Method for storage::SetCookiesParams {
    const NAME: &'static str = "Storage.setCookies";
    type Result = storage::SetCookiesResult;
}

impl Method for target::AttachToBrowserTargetParams {
    const NAME: &'static str = "Target.attachToBrowserTarget";
    type Result = target::AttachToBrowserTargetResult;
}

impl Method for target::AttachToTargetParams {
    const NAME: &'static str = "Target.attachToTarget";
    type Result = target::AttachToTargetResult;
}

impl Method for target::CloseTargetParams {
    const NAME: &'static str = "Target.closeTarget";
    type Result = target::CloseTargetResult;
}

impl Method for target::CreateBrowserContextParams {
    const NAME: &'static str = "Target.createBrowserContext";
    type Result = target::CreateBrowserContextResult;
}

impl Method for target::CreateTargetParams {
    const NAME: &'static str = "Target.createTarget";
    type Result = target::CreateTargetResult;
}

impl Method for target::DetachFromTargetParams {
    const NAME: &'static str = "Target.detachFromTarget";
    type Result = target::DetachFromTargetResult;
}

impl Method for target::DisposeBrowserContextParams {
    const NAME: &'static str = "Target.disposeBrowserContext";
    type Result = target::DisposeBrowserContextResult;
}

impl Method for target::GetBrowserContextsParams {
    const NAME: &'static str = "Target.getBrowserContexts";
    type Result = target::GetBrowserContextsResult;
}

impl Method for target::GetTargetInfoParams {
    const NAME: &'static str = "Target.getTargetInfo";
    type Result = target::GetTargetInfoResult;
}

impl Method for target::GetTargetsParams {
    const NAME: &'static str = "Target.getTargets";
    type Result = target::GetTargetsResult;
}

impl Method for target::SetAutoAttachParams {
    const NAME: &'static str = "Target.setAutoAttach";
    type Result = target::SetAutoAttachResult;
}

impl Method for target::SetDiscoverTargetsParams {
    const NAME: &'static str = "Target.setDiscoverTargets";
    type Result = target::SetDiscoverTargetsResult;
}

impl Method for tracing::EndParams {
    const NAME: &'static str = "Tracing.end";
    type Result = tracing::EndResult;
}

impl Event for browser::DownloadProgressEvent {
    const METHOD: &'static str = "Browser.downloadProgress";
}

impl Event for browser::DownloadWillBeginEvent {
    const METHOD: &'static str = "Browser.downloadWillBegin";
}

impl Event for css::StyleSheetAddedEvent {
    const METHOD: &'static str = "CSS.styleSheetAdded";
}

impl Event for fetch::AuthRequiredEvent {
    const METHOD: &'static str = "Fetch.authRequired";
}

impl Event for fetch::RequestPausedEvent {
    const METHOD: &'static str = "Fetch.requestPaused";
}

impl Event for inspector::TargetCrashedEvent {
    const METHOD: &'static str = "Inspector.targetCrashed";
}

impl Event for inspector::TargetReloadedAfterCrashEvent {
    const METHOD: &'static str = "Inspector.targetReloadedAfterCrash";
}

impl Event for network::LoadingFailedEvent {
    const METHOD: &'static str = "Network.loadingFailed";
}

impl Event for network::LoadingFinishedEvent {
    const METHOD: &'static str = "Network.loadingFinished";
}

impl Event for network::RequestWillBeSentEvent {
    const METHOD: &'static str = "Network.requestWillBeSent";
}

impl Event for network::ResponseReceivedEvent {
    const METHOD: &'static str = "Network.responseReceived";
}

impl Event for page::DocumentOpenedEvent {
    const METHOD: &'static str = "Page.documentOpened";
}

impl Event for page::DomContentEventFiredEvent {
    const METHOD: &'static str = "Page.domContentEventFired";
}

impl Event for page::FrameAttachedEvent {
    const METHOD: &'static str = "Page.frameAttached";
}

impl Event for page::FrameDetachedEvent {
    const METHOD: &'static str = "Page.frameDetached";
}

impl Event for page::FrameNavigatedEvent {
    const METHOD: &'static str = "Page.frameNavigated";
}

impl Event for page::JavascriptDialogClosedEvent {
    const METHOD: &'static str = "Page.javascriptDialogClosed";
}

impl Event for page::JavascriptDialogOpeningEvent {
    const METHOD: &'static str = "Page.javascriptDialogOpening";
}

impl Event for page::LifecycleEventEvent {
    const METHOD: &'static str = "Page.lifecycleEvent";
}

impl Event for page::LoadEventFiredEvent {
    const METHOD: &'static str = "Page.loadEventFired";
}

impl Event for page::NavigatedWithinDocumentEvent {
    const METHOD: &'static str = "Page.navigatedWithinDocument";
}

impl Event for page::ScreencastFrameEvent {
    const METHOD: &'static str = "Page.screencastFrame";
}

impl Event for runtime::BindingCalledEvent {
    const METHOD: &'static str = "Runtime.bindingCalled";
}

impl Event for runtime::ConsoleApiCalledEvent {
    const METHOD: &'static str = "Runtime.consoleAPICalled";
}

impl Event for runtime::ExceptionThrownEvent {
    const METHOD: &'static str = "Runtime.exceptionThrown";
}

impl Event for runtime::ExecutionContextCreatedEvent {
    const METHOD: &'static str = "Runtime.executionContextCreated";
}

impl Event for runtime::ExecutionContextDestroyedEvent {
    const METHOD: &'static str = "Runtime.executionContextDestroyed";
}

impl Event for runtime::ExecutionContextsClearedEvent {
    const METHOD: &'static str = "Runtime.executionContextsCleared";
}

impl Event for target::AttachedToTargetEvent {
    const METHOD: &'static str = "Target.attachedToTarget";
}

impl Event for target::DetachedFromTargetEvent {
    const METHOD: &'static str = "Target.detachedFromTarget";
}

impl Event for target::TargetCrashedEvent {
    const METHOD: &'static str = "Target.targetCrashed";
}

impl Event for target::TargetCreatedEvent {
    const METHOD: &'static str = "Target.targetCreated";
}

impl Event for target::TargetDestroyedEvent {
    const METHOD: &'static str = "Target.targetDestroyed";
}

impl Event for tracing::DataCollectedEvent {
    const METHOD: &'static str = "Tracing.dataCollected";
}

impl Event for tracing::TracingCompleteEvent {
    const METHOD: &'static str = "Tracing.tracingComplete";
}

pub trait FromValue: Sized {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError>;
}

pub trait ToValue {
    #[must_use]
    fn to_value(&self) -> serde_json::Value;
}

pub trait Method {
    const NAME: &'static str;
    type Result: ToValue;
}

pub trait Event: ToValue {
    const METHOD: &'static str;
}

// https://chromedevtools.github.io/devtools-protocol/tot/ — a command carries an id, a method and its params; a reply carries the id and either the result or an error; an event carries a method and its params; sessionId scopes a message to a flattened session
#[derive(Clone)]
pub struct CommandMessage<P> {
    pub id: serde_json::Value,
    pub method: String,
    pub params: Option<P>,
    pub session_id: Option<String>,
}

impl<P: ToValue> ToValue for CommandMessage<P> {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        put(&mut map, "id", self.id.clone());
        put(&mut map, "method", self.method.to_value());
        if let Some(params) = &self.params {
            put(&mut map, "params", params.to_value());
        }
        if let Some(session_id) = &self.session_id {
            put(&mut map, "sessionId", session_id.to_value());
        }
        serde_json::Value::Object(map)
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/
#[derive(Clone)]
pub enum Reply<R> {
    Success {
        id: serde_json::Value,
        result: R,
        session_id: Option<String>,
    },
    Error {
        id: serde_json::Value,
        error: Error,
        session_id: Option<String>,
    },
}

impl<R: ToValue> ToValue for Reply<R> {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        match self {
            Self::Success {
                id,
                result,
                session_id,
            } => {
                put(&mut map, "id", id.clone());
                put(&mut map, "result", result.to_value());
                if let Some(session_id) = session_id {
                    put(&mut map, "sessionId", session_id.to_value());
                }
            }
            Self::Error {
                id,
                error,
                session_id,
            } => {
                put(&mut map, "id", id.clone());
                put(&mut map, "error", error.to_value());
                if let Some(session_id) = session_id {
                    put(&mut map, "sessionId", session_id.to_value());
                }
            }
        }
        serde_json::Value::Object(map)
    }
}

// https://www.jsonrpc.org/specification#error-object
#[derive(Clone)]
pub struct Error {
    pub code: i64,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

impl ToValue for Error {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        put(&mut map, "code", self.code.to_value());
        put(&mut map, "message", self.message.to_value());
        if let Some(data) = &self.data {
            put(&mut map, "data", data.clone());
        }
        serde_json::Value::Object(map)
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/
#[derive(Clone)]
pub struct EventMessage<P> {
    pub method: String,
    pub params: P,
    pub session_id: Option<String>,
}

impl<P: ToValue> ToValue for EventMessage<P> {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        put(&mut map, "method", self.method.to_value());
        put(&mut map, "params", self.params.to_value());
        if let Some(session_id) = &self.session_id {
            put(&mut map, "sessionId", session_id.to_value());
        }
        serde_json::Value::Object(map)
    }
}

#[derive(Debug)]
pub struct ParseError(String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug)]
pub enum CommandError {
    MethodNotFound,
    ParamsNotObject,
    InvalidParams(ParseError),
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MethodNotFound => formatter.write_str("method not found"),
            Self::ParamsNotObject => formatter.write_str("params must be an object"),
            Self::InvalidParams(error) => write!(formatter, "invalid params: {error}"),
        }
    }
}

impl std::error::Error for CommandError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::MethodNotFound | Self::ParamsNotObject => None,
            Self::InvalidParams(error) => Some(error),
        }
    }
}

impl FromValue for String {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        as_str(value).map(str::to_owned)
    }
}

impl FromValue for bool {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        value.as_bool().ok_or_else(|| err("expected a boolean"))
    }
}

impl FromValue for i64 {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        value.as_i64().ok_or_else(|| err("expected an integer"))
    }
}

impl FromValue for f64 {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        value.as_f64().ok_or_else(|| err("expected a number"))
    }
}

impl FromValue for serde_json::Value {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        Ok(value.clone())
    }
}

impl FromValue for serde_json::Map<String, serde_json::Value> {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        as_object(value).cloned()
    }
}

impl<T: FromValue> FromValue for Vec<T> {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        let items = value.as_array().ok_or_else(|| err("expected an array"))?;
        let mut out = Self::with_capacity(items.len());
        for item in items {
            out.push(T::from_value(item)?);
        }
        Ok(out)
    }
}

impl<T: FromValue> FromValue for Box<T> {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        T::from_value(value).map(Self::new)
    }
}

impl ToValue for String {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::String(self.clone())
    }
}

impl ToValue for bool {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Bool(*self)
    }
}

impl ToValue for i64 {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Number(serde_json::Number::from(*self))
    }
}

impl ToValue for f64 {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Number::from_f64(*self)
            .map_or(serde_json::Value::Null, serde_json::Value::Number)
    }
}

impl ToValue for serde_json::Value {
    fn to_value(&self) -> serde_json::Value {
        self.clone()
    }
}

impl ToValue for serde_json::Map<String, serde_json::Value> {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Object(self.clone())
    }
}

impl<T: ToValue> ToValue for Vec<T> {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Array(self.iter().map(ToValue::to_value).collect())
    }
}

impl<T: ToValue> ToValue for Box<T> {
    fn to_value(&self) -> serde_json::Value {
        (**self).to_value()
    }
}

impl<T: ToValue + ?Sized> ToValue for &T {
    fn to_value(&self) -> serde_json::Value {
        (**self).to_value()
    }
}

#[cold]
#[inline(never)]
fn err(message: &str) -> ParseError {
    ParseError(message.to_owned())
}

#[cold]
#[inline(never)]
fn missing_field(name: &str) -> ParseError {
    ParseError(format!("missing field `{name}`"))
}

#[inline(never)]
fn as_object(
    value: &serde_json::Value,
) -> Result<&serde_json::Map<String, serde_json::Value>, ParseError> {
    value.as_object().ok_or_else(|| err("expected an object"))
}

#[inline(never)]
fn as_str(value: &serde_json::Value) -> Result<&str, ParseError> {
    value.as_str().ok_or_else(|| err("expected a string"))
}

#[inline(never)]
fn req_parse<T: FromValue>(
    map: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<T, ParseError> {
    let value = map.get(name).ok_or_else(|| missing_field(name))?;
    T::from_value(value)
}

#[inline(never)]
fn opt_parse<T: FromValue>(
    map: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<Option<T>, ParseError> {
    match map.get(name) {
        Some(value) if !value.is_null() => T::from_value(value).map(Some),
        _ => Ok(None),
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-CallArgument — a present null is a value, not a missing field
#[inline(never)]
fn opt_present<'a>(
    map: &'a serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Option<&'a serde_json::Value> {
    map.get(name)
}

#[inline(never)]
fn put(map: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: serde_json::Value) {
    map.insert(key.to_owned(), value);
}

#[inline(never)]
fn put_val<T: ToValue>(map: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: &T) {
    put(map, key, value.to_value());
}

#[inline(never)]
fn put_opt<T: ToValue>(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: Option<&T>,
) {
    if let Some(value) = value {
        put(map, key, value.to_value());
    }
}

#[inline(never)]
fn str_value(value: &str) -> serde_json::Value {
    serde_json::Value::String(value.to_owned())
}

fn params_of<T: FromValue>(params: Option<&serde_json::Value>) -> Result<T, CommandError> {
    match params {
        None => T::from_value(&serde_json::Value::Object(serde_json::Map::new()))
            .map_err(CommandError::InvalidParams),
        Some(object @ serde_json::Value::Object(_)) => {
            T::from_value(object).map_err(CommandError::InvalidParams)
        }
        Some(_) => Err(CommandError::ParamsNotObject),
    }
}
