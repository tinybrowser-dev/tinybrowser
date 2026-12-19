// https://w3c.github.io/webdriver-bidi/

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `EmptyParams`
pub type EmptyParams = Extensible;

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `EmptyResult`
pub type EmptyResult = Extensible;

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `ErrorCode`
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ErrorCode {
    InvalidArgument,
    InvalidSelector,
    InvalidSessionId,
    InvalidWebExtension,
    MoveTargetOutOfBounds,
    NoSuchAlert,
    NoSuchNetworkCollector,
    NoSuchElement,
    NoSuchFrame,
    NoSuchHandle,
    NoSuchHistoryEntry,
    NoSuchIntercept,
    NoSuchNetworkData,
    NoSuchNode,
    NoSuchRequest,
    NoSuchScreencast,
    NoSuchScript,
    NoSuchStoragePartition,
    NoSuchUserContext,
    NoSuchWebExtension,
    SessionNotCreated,
    UnableToCaptureScreen,
    UnableToCloseBrowser,
    UnableToSetCookie,
    UnableToSetFileInput,
    UnavailableNetworkData,
    UnderspecifiedStoragePartition,
    UnknownCommand,
    UnknownError,
    UnsupportedOperation,
}

#[rustfmt::skip]
impl ErrorCode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid argument",
            Self::InvalidSelector => "invalid selector",
            Self::InvalidSessionId => "invalid session id",
            Self::InvalidWebExtension => "invalid web extension",
            Self::MoveTargetOutOfBounds => "move target out of bounds",
            Self::NoSuchAlert => "no such alert",
            Self::NoSuchNetworkCollector => "no such network collector",
            Self::NoSuchElement => "no such element",
            Self::NoSuchFrame => "no such frame",
            Self::NoSuchHandle => "no such handle",
            Self::NoSuchHistoryEntry => "no such history entry",
            Self::NoSuchIntercept => "no such intercept",
            Self::NoSuchNetworkData => "no such network data",
            Self::NoSuchNode => "no such node",
            Self::NoSuchRequest => "no such request",
            Self::NoSuchScreencast => "no such screencast",
            Self::NoSuchScript => "no such script",
            Self::NoSuchStoragePartition => "no such storage partition",
            Self::NoSuchUserContext => "no such user context",
            Self::NoSuchWebExtension => "no such web extension",
            Self::SessionNotCreated => "session not created",
            Self::UnableToCaptureScreen => "unable to capture screen",
            Self::UnableToCloseBrowser => "unable to close browser",
            Self::UnableToSetCookie => "unable to set cookie",
            Self::UnableToSetFileInput => "unable to set file input",
            Self::UnavailableNetworkData => "unavailable network data",
            Self::UnderspecifiedStoragePartition => "underspecified storage partition",
            Self::UnknownCommand => "unknown command",
            Self::UnknownError => "unknown error",
            Self::UnsupportedOperation => "unsupported operation",
        }
    }
}

#[rustfmt::skip]
impl crate::FromValue for ErrorCode {
    fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
        match crate::as_str(value)? {
            "invalid argument" => Ok(Self::InvalidArgument),
            "invalid selector" => Ok(Self::InvalidSelector),
            "invalid session id" => Ok(Self::InvalidSessionId),
            "invalid web extension" => Ok(Self::InvalidWebExtension),
            "move target out of bounds" => Ok(Self::MoveTargetOutOfBounds),
            "no such alert" => Ok(Self::NoSuchAlert),
            "no such network collector" => Ok(Self::NoSuchNetworkCollector),
            "no such element" => Ok(Self::NoSuchElement),
            "no such frame" => Ok(Self::NoSuchFrame),
            "no such handle" => Ok(Self::NoSuchHandle),
            "no such history entry" => Ok(Self::NoSuchHistoryEntry),
            "no such intercept" => Ok(Self::NoSuchIntercept),
            "no such network data" => Ok(Self::NoSuchNetworkData),
            "no such node" => Ok(Self::NoSuchNode),
            "no such request" => Ok(Self::NoSuchRequest),
            "no such screencast" => Ok(Self::NoSuchScreencast),
            "no such script" => Ok(Self::NoSuchScript),
            "no such storage partition" => Ok(Self::NoSuchStoragePartition),
            "no such user context" => Ok(Self::NoSuchUserContext),
            "no such web extension" => Ok(Self::NoSuchWebExtension),
            "session not created" => Ok(Self::SessionNotCreated),
            "unable to capture screen" => Ok(Self::UnableToCaptureScreen),
            "unable to close browser" => Ok(Self::UnableToCloseBrowser),
            "unable to set cookie" => Ok(Self::UnableToSetCookie),
            "unable to set file input" => Ok(Self::UnableToSetFileInput),
            "unavailable network data" => Ok(Self::UnavailableNetworkData),
            "underspecified storage partition" => Ok(Self::UnderspecifiedStoragePartition),
            "unknown command" => Ok(Self::UnknownCommand),
            "unknown error" => Ok(Self::UnknownError),
            "unsupported operation" => Ok(Self::UnsupportedOperation),
            _ => Err(crate::err("invalid ErrorCode")),
        }
    }
}

#[rustfmt::skip]
impl crate::ToValue for ErrorCode {
    fn to_value(&self) -> serde_json::Value {
        crate::str_value(self.as_str())
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `Extensible`
#[derive(Clone, Default)]
pub struct Extensible {
    pub extensible: serde_json::Map<String, serde_json::Value>,
}

#[rustfmt::skip]
impl crate::FromValue for Extensible {
    fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
        let map = crate::as_object(value)?;
        Ok(Self {
            extensible: crate::parse_rest_values(map, &[]),
        })
    }
}

#[rustfmt::skip]
impl crate::ToValue for Extensible {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        crate::extend_map(&mut map, &self.extensible);
        serde_json::Value::Object(map)
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `js-int`
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct JsInt(i64);

#[rustfmt::skip]
impl JsInt {
    pub const MIN: i64 = -9_007_199_254_740_991;
    pub const MAX: i64 = 9_007_199_254_740_991;

    #[must_use]
    pub fn new(value: i64) -> Option<Self> {
        if (Self::MIN..=Self::MAX).contains(&value) {
            Some(Self(value))
        } else {
            None
        }
    }

    #[must_use]
    pub fn saturating(value: i64) -> Self {
        Self(value.clamp(Self::MIN, Self::MAX))
    }

    #[must_use]
    pub fn get(self) -> i64 {
        self.0
    }
}

#[rustfmt::skip]
impl From<u32> for JsInt {
    fn from(value: u32) -> Self {
        Self(i64::from(value))
    }
}

#[rustfmt::skip]
impl From<i32> for JsInt {
    fn from(value: i32) -> Self {
        Self(i64::from(value))
    }
}

#[rustfmt::skip]
impl crate::FromValue for JsInt {
    fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
        let value = crate::parse_integer(value)?;
        i64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("JsInt out of range"))
    }
}

#[rustfmt::skip]
impl crate::ToValue for JsInt {
    fn to_value(&self) -> serde_json::Value {
        crate::ToValue::to_value(&self.0)
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `js-uint`
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct JsUint(u64);

#[rustfmt::skip]
impl JsUint {
    pub const MIN: u64 = 0;
    pub const MAX: u64 = 9_007_199_254_740_991;

    #[must_use]
    pub fn new(value: u64) -> Option<Self> {
        if value <= Self::MAX {
            Some(Self(value))
        } else {
            None
        }
    }

    #[must_use]
    pub fn saturating(value: u64) -> Self {
        Self(value.min(Self::MAX))
    }

    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }
}

#[rustfmt::skip]
impl From<u32> for JsUint {
    fn from(value: u32) -> Self {
        Self(u64::from(value))
    }
}

#[rustfmt::skip]
impl crate::FromValue for JsUint {
    fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
        let value = crate::parse_integer(value)?;
        u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("JsUint out of range"))
    }
}

#[rustfmt::skip]
impl crate::ToValue for JsUint {
    fn to_value(&self) -> serde_json::Value {
        crate::ToValue::to_value(&self.0)
    }
}

#[rustfmt::skip]
pub mod browser {
    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.ClientWindow`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct ClientWindow(pub String);

    impl crate::FromValue for ClientWindow {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for ClientWindow {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.ClientWindowInfo`
    #[derive(Clone)]
    pub struct ClientWindowInfo {
        pub active: bool,
        pub client_window: ClientWindow,
        pub height: crate::JsUint,
        pub state: ClientWindowInfoState,
        pub width: crate::JsUint,
        pub x: crate::JsInt,
        pub y: crate::JsInt,
    }

    impl crate::ToValue for ClientWindowInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "active", &self.active);
            crate::put_val(&mut map, "clientWindow", &self.client_window);
            crate::put_val(&mut map, "height", &self.height);
            crate::put_val(&mut map, "state", &self.state);
            crate::put_val(&mut map, "width", &self.width);
            crate::put_val(&mut map, "x", &self.x);
            crate::put_val(&mut map, "y", &self.y);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.ClientWindowInfo#State`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ClientWindowInfoState {
        Fullscreen,
        Maximized,
        Minimized,
        Normal,
    }

    impl ClientWindowInfoState {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Fullscreen => "fullscreen",
                Self::Maximized => "maximized",
                Self::Minimized => "minimized",
                Self::Normal => "normal",
            }
        }
    }

    impl crate::ToValue for ClientWindowInfoState {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.CloseResult`
    pub type CloseResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.CreateUserContextParameters`
    #[derive(Clone, Default)]
    pub struct CreateUserContextParameters {
        pub accept_insecure_certs: Option<bool>,
        pub proxy: Option<crate::session::ProxyConfiguration>,
        pub unhandled_prompt_behavior: Option<crate::session::UserPromptHandler>,
    }

    impl crate::FromValue for CreateUserContextParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                accept_insecure_certs: crate::opt_parse(map, "acceptInsecureCerts")?,
                proxy: crate::opt_parse(map, "proxy")?,
                unhandled_prompt_behavior: crate::opt_parse(map, "unhandledPromptBehavior")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.CreateUserContextResult`
    pub type CreateUserContextResult = UserContextInfo;

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.DownloadBehavior`
    #[derive(Clone)]
    pub enum DownloadBehavior {
        DownloadBehaviorAllowed(DownloadBehaviorAllowed),
        DownloadBehaviorDenied(DownloadBehaviorDenied),
    }

    impl crate::FromValue for DownloadBehavior {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("allowed") => crate::FromValue::from_value(value).map(Self::DownloadBehaviorAllowed),
                Some("denied") => crate::FromValue::from_value(value).map(Self::DownloadBehaviorDenied),
                _ => Err(crate::err("invalid DownloadBehavior")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.DownloadBehaviorAllowed`
    #[derive(Clone)]
    pub struct DownloadBehaviorAllowed {
        pub r#type: DownloadBehaviorAllowedType,
        pub destination_folder: String,
    }

    impl crate::FromValue for DownloadBehaviorAllowed {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                destination_folder: crate::req_parse(map, "destinationFolder")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.DownloadBehaviorAllowed#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DownloadBehaviorAllowedType {
        Allowed,
    }

    impl DownloadBehaviorAllowedType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Allowed => "allowed",
            }
        }
    }

    impl crate::FromValue for DownloadBehaviorAllowedType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "allowed" => Ok(Self::Allowed),
                _ => Err(crate::err("invalid DownloadBehaviorAllowedType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.DownloadBehaviorDenied`
    #[derive(Clone)]
    pub struct DownloadBehaviorDenied {
        pub r#type: DownloadBehaviorDeniedType,
    }

    impl crate::FromValue for DownloadBehaviorDenied {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.DownloadBehaviorDenied#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DownloadBehaviorDeniedType {
        Denied,
    }

    impl DownloadBehaviorDeniedType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Denied => "denied",
            }
        }
    }

    impl crate::FromValue for DownloadBehaviorDeniedType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "denied" => Ok(Self::Denied),
                _ => Err(crate::err("invalid DownloadBehaviorDeniedType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.GetClientWindowsResult`
    #[derive(Clone)]
    pub struct GetClientWindowsResult {
        pub client_windows: Vec<ClientWindowInfo>,
    }

    impl crate::ToValue for GetClientWindowsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "clientWindows", &self.client_windows);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.GetUserContextsResult`
    #[derive(Clone)]
    pub struct GetUserContextsResult {
        pub user_contexts: crate::NonEmpty<UserContextInfo>,
    }

    impl crate::ToValue for GetUserContextsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "userContexts", &self.user_contexts);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.RemoveUserContextParameters`
    #[derive(Clone)]
    pub struct RemoveUserContextParameters {
        pub user_context: UserContext,
    }

    impl crate::FromValue for RemoveUserContextParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                user_context: crate::req_parse(map, "userContext")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.RemoveUserContextResult`
    pub type RemoveUserContextResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetClientWindowStateParameters`
    #[derive(Clone)]
    pub enum SetClientWindowStateParameters {
        Variant1(SetClientWindowStateParametersVariant1),
        Variant2(SetClientWindowStateParametersVariant2),
    }

    impl crate::FromValue for SetClientWindowStateParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("state").and_then(serde_json::Value::as_str) {
                Some("fullscreen" | "maximized" | "minimized") => crate::FromValue::from_value(value).map(Self::Variant1),
                Some("normal") => crate::FromValue::from_value(value).map(Self::Variant2),
                _ => Err(crate::err("invalid SetClientWindowStateParameters")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetClientWindowStateParameters#variant1`
    #[derive(Clone)]
    pub struct SetClientWindowStateParametersVariant1 {
        pub client_window: ClientWindow,
        pub state: SetClientWindowStateParametersVariant1State,
    }

    impl crate::FromValue for SetClientWindowStateParametersVariant1 {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                client_window: crate::req_parse(map, "clientWindow")?,
                state: crate::req_parse(map, "state")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetClientWindowStateParameters#variant1State`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetClientWindowStateParametersVariant1State {
        Fullscreen,
        Maximized,
        Minimized,
    }

    impl SetClientWindowStateParametersVariant1State {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Fullscreen => "fullscreen",
                Self::Maximized => "maximized",
                Self::Minimized => "minimized",
            }
        }
    }

    impl crate::FromValue for SetClientWindowStateParametersVariant1State {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "fullscreen" => Ok(Self::Fullscreen),
                "maximized" => Ok(Self::Maximized),
                "minimized" => Ok(Self::Minimized),
                _ => Err(crate::err("invalid SetClientWindowStateParametersVariant1State")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetClientWindowStateParameters#variant2`
    #[derive(Clone)]
    pub struct SetClientWindowStateParametersVariant2 {
        pub client_window: ClientWindow,
        pub state: SetClientWindowStateParametersVariant2State,
        pub width: Option<crate::JsUint>,
        pub height: Option<crate::JsUint>,
        pub x: Option<crate::JsInt>,
        pub y: Option<crate::JsInt>,
    }

    impl crate::FromValue for SetClientWindowStateParametersVariant2 {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                client_window: crate::req_parse(map, "clientWindow")?,
                state: crate::req_parse(map, "state")?,
                width: crate::opt_parse(map, "width")?,
                height: crate::opt_parse(map, "height")?,
                x: crate::opt_parse(map, "x")?,
                y: crate::opt_parse(map, "y")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetClientWindowStateParameters#variant2State`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetClientWindowStateParametersVariant2State {
        Normal,
    }

    impl SetClientWindowStateParametersVariant2State {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Normal => "normal",
            }
        }
    }

    impl crate::FromValue for SetClientWindowStateParametersVariant2State {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "normal" => Ok(Self::Normal),
                _ => Err(crate::err("invalid SetClientWindowStateParametersVariant2State")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetClientWindowStateResult`
    pub type SetClientWindowStateResult = ClientWindowInfo;

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetDownloadBehaviorParameters`
    #[derive(Clone)]
    pub struct SetDownloadBehaviorParameters {
        pub download_behavior: crate::Nullable<DownloadBehavior>,
        pub user_contexts: Option<crate::NonEmpty<UserContext>>,
    }

    impl crate::FromValue for SetDownloadBehaviorParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                download_behavior: crate::req_parse(map, "downloadBehavior")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.SetDownloadBehaviorResult`
    pub type SetDownloadBehaviorResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.UserContext`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct UserContext(pub String);

    impl crate::FromValue for UserContext {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for UserContext {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.UserContextInfo`
    #[derive(Clone)]
    pub struct UserContextInfo {
        pub user_context: UserContext,
    }

    impl crate::ToValue for UserContextInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "userContext", &self.user_context);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.close`
    #[derive(Clone, Copy)]
    pub struct Close;

    impl crate::Method for Close {
        const NAME: &'static str = "browser.close";
        type Params = crate::EmptyParams;
        type Result = CloseResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.createUserContext`
    #[derive(Clone, Copy)]
    pub struct CreateUserContext;

    impl crate::Method for CreateUserContext {
        const NAME: &'static str = "browser.createUserContext";
        type Params = CreateUserContextParameters;
        type Result = CreateUserContextResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.getClientWindows`
    #[derive(Clone, Copy)]
    pub struct GetClientWindows;

    impl crate::Method for GetClientWindows {
        const NAME: &'static str = "browser.getClientWindows";
        type Params = crate::EmptyParams;
        type Result = GetClientWindowsResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.getUserContexts`
    #[derive(Clone, Copy)]
    pub struct GetUserContexts;

    impl crate::Method for GetUserContexts {
        const NAME: &'static str = "browser.getUserContexts";
        type Params = crate::EmptyParams;
        type Result = GetUserContextsResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.removeUserContext`
    #[derive(Clone, Copy)]
    pub struct RemoveUserContext;

    impl crate::Method for RemoveUserContext {
        const NAME: &'static str = "browser.removeUserContext";
        type Params = RemoveUserContextParameters;
        type Result = RemoveUserContextResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.setClientWindowState`
    #[derive(Clone, Copy)]
    pub struct SetClientWindowState;

    impl crate::Method for SetClientWindowState {
        const NAME: &'static str = "browser.setClientWindowState";
        type Params = SetClientWindowStateParameters;
        type Result = SetClientWindowStateResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.setDownloadBehavior`
    #[derive(Clone, Copy)]
    pub struct SetDownloadBehavior;

    impl crate::Method for SetDownloadBehavior {
        const NAME: &'static str = "browser.setDownloadBehavior";
        type Params = SetDownloadBehaviorParameters;
        type Result = SetDownloadBehaviorResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.close`
        Close(crate::EmptyParams),
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.createUserContext`
        CreateUserContext(CreateUserContextParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.getClientWindows`
        GetClientWindows(crate::EmptyParams),
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.getUserContexts`
        GetUserContexts(crate::EmptyParams),
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.removeUserContext`
        RemoveUserContext(RemoveUserContextParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.setClientWindowState`
        SetClientWindowState(SetClientWindowStateParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browser> — `browser.setDownloadBehavior`
        SetDownloadBehavior(SetDownloadBehaviorParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "browser.close" => crate::FromValue::from_value(params).map(Self::Close).map_err(crate::CommandError::InvalidParams),
                "browser.createUserContext" => crate::FromValue::from_value(params).map(Self::CreateUserContext).map_err(crate::CommandError::InvalidParams),
                "browser.getClientWindows" => crate::FromValue::from_value(params).map(Self::GetClientWindows).map_err(crate::CommandError::InvalidParams),
                "browser.getUserContexts" => crate::FromValue::from_value(params).map(Self::GetUserContexts).map_err(crate::CommandError::InvalidParams),
                "browser.removeUserContext" => crate::FromValue::from_value(params).map(Self::RemoveUserContext).map_err(crate::CommandError::InvalidParams),
                "browser.setClientWindowState" => crate::FromValue::from_value(params).map(Self::SetClientWindowState).map_err(crate::CommandError::InvalidParams),
                "browser.setDownloadBehavior" => crate::FromValue::from_value(params).map(Self::SetDownloadBehavior).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod browsing_context {
    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.AccessibilityLocator`
    #[derive(Clone)]
    pub struct AccessibilityLocator {
        pub r#type: AccessibilityLocatorType,
        pub value: AccessibilityLocatorValue,
    }

    impl crate::FromValue for AccessibilityLocator {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for AccessibilityLocator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.AccessibilityLocator#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AccessibilityLocatorType {
        Accessibility,
    }

    impl AccessibilityLocatorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Accessibility => "accessibility",
            }
        }
    }

    impl crate::FromValue for AccessibilityLocatorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "accessibility" => Ok(Self::Accessibility),
                _ => Err(crate::err("invalid AccessibilityLocatorType")),
            }
        }
    }

    impl crate::ToValue for AccessibilityLocatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.AccessibilityLocator#Value`
    #[derive(Clone, Default)]
    pub struct AccessibilityLocatorValue {
        pub name: Option<String>,
        pub role: Option<String>,
    }

    impl crate::FromValue for AccessibilityLocatorValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::opt_parse(map, "name")?,
                role: crate::opt_parse(map, "role")?,
            })
        }
    }

    impl crate::ToValue for AccessibilityLocatorValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "name", self.name.as_ref());
            crate::put_opt(&mut map, "role", self.role.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ActivateParameters`
    #[derive(Clone)]
    pub struct ActivateParameters {
        pub context: BrowsingContext,
    }

    impl crate::FromValue for ActivateParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ActivateResult`
    pub type ActivateResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.BaseInfo`
    #[derive(Clone)]
    pub struct BaseInfo {
        pub children: crate::Nullable<InfoList>,
        pub client_window: crate::browser::ClientWindow,
        pub context: BrowsingContext,
        pub original_opener: crate::Nullable<BrowsingContext>,
        pub url: String,
        pub user_context: crate::browser::UserContext,
        pub parent: Option<crate::Nullable<BrowsingContext>>,
        pub title: Option<String>,
    }

    impl crate::ToValue for BaseInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "children", &self.children);
            crate::put_val(&mut map, "clientWindow", &self.client_window);
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "originalOpener", &self.original_opener);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "userContext", &self.user_context);
            crate::put_opt(&mut map, "parent", self.parent.as_ref());
            crate::put_opt(&mut map, "title", self.title.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.BaseNavigationInfo`
    #[derive(Clone)]
    pub struct BaseNavigationInfo {
        pub context: BrowsingContext,
        pub navigation: crate::Nullable<Navigation>,
        pub timestamp: crate::JsUint,
        pub url: String,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for BaseNavigationInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.BoxClipRectangle`
    #[derive(Clone)]
    pub struct BoxClipRectangle {
        pub r#type: BoxClipRectangleType,
        pub x: f64,
        pub y: f64,
        pub width: f64,
        pub height: f64,
    }

    impl crate::FromValue for BoxClipRectangle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                width: crate::req_parse(map, "width")?,
                height: crate::req_parse(map, "height")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.BoxClipRectangle#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum BoxClipRectangleType {
        Box,
    }

    impl BoxClipRectangleType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Box => "box",
            }
        }
    }

    impl crate::FromValue for BoxClipRectangleType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "box" => Ok(Self::Box),
                _ => Err(crate::err("invalid BoxClipRectangleType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.BrowsingContext`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct BrowsingContext(pub String);

    impl crate::FromValue for BrowsingContext {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for BrowsingContext {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CaptureScreenshotParameters`
    #[derive(Clone)]
    pub struct CaptureScreenshotParameters {
        pub context: BrowsingContext,
        pub origin: Option<CaptureScreenshotParametersOrigin>,
        pub format: Option<ImageFormat>,
        pub clip: Option<ClipRectangle>,
        pub image_size: Option<ImageSize>,
    }

    impl crate::FromValue for CaptureScreenshotParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                origin: crate::opt_parse(map, "origin")?,
                format: crate::opt_parse(map, "format")?,
                clip: crate::opt_parse(map, "clip")?,
                image_size: crate::opt_parse(map, "imageSize")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CaptureScreenshotParameters#Origin`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CaptureScreenshotParametersOrigin {
        Viewport,
        Document,
    }

    impl CaptureScreenshotParametersOrigin {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Viewport => "viewport",
                Self::Document => "document",
            }
        }
    }

    impl crate::FromValue for CaptureScreenshotParametersOrigin {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "viewport" => Ok(Self::Viewport),
                "document" => Ok(Self::Document),
                _ => Err(crate::err("invalid CaptureScreenshotParametersOrigin")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CaptureScreenshotResult`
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

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ClipRectangle`
    #[derive(Clone)]
    pub enum ClipRectangle {
        BoxClipRectangle(BoxClipRectangle),
        ElementClipRectangle(ElementClipRectangle),
    }

    impl crate::FromValue for ClipRectangle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("box") => crate::FromValue::from_value(value).map(Self::BoxClipRectangle),
                Some("element") => crate::FromValue::from_value(value).map(Self::ElementClipRectangle),
                _ => Err(crate::err("invalid ClipRectangle")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CloseParameters`
    #[derive(Clone)]
    pub struct CloseParameters {
        pub context: BrowsingContext,
        pub prompt_unload: Option<bool>,
    }

    impl crate::FromValue for CloseParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                prompt_unload: crate::opt_parse(map, "promptUnload")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CloseResult`
    pub type CloseResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ContextCreatedParameters`
    #[derive(Clone)]
    pub struct ContextCreatedParameters {
        pub children: crate::Nullable<InfoList>,
        pub client_window: crate::browser::ClientWindow,
        pub context: BrowsingContext,
        pub original_opener: crate::Nullable<BrowsingContext>,
        pub url: String,
        pub user_context: crate::browser::UserContext,
        pub parent: Option<crate::Nullable<BrowsingContext>>,
        pub title: Option<String>,
        pub has_planned_navigation: bool,
    }

    impl crate::ToValue for ContextCreatedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "children", &self.children);
            crate::put_val(&mut map, "clientWindow", &self.client_window);
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "originalOpener", &self.original_opener);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "userContext", &self.user_context);
            crate::put_opt(&mut map, "parent", self.parent.as_ref());
            crate::put_opt(&mut map, "title", self.title.as_ref());
            crate::put_val(&mut map, "hasPlannedNavigation", &self.has_planned_navigation);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ContextLocator`
    #[derive(Clone)]
    pub struct ContextLocator {
        pub r#type: ContextLocatorType,
        pub value: ContextLocatorValue,
    }

    impl crate::FromValue for ContextLocator {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for ContextLocator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ContextLocator#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ContextLocatorType {
        Context,
    }

    impl ContextLocatorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Context => "context",
            }
        }
    }

    impl crate::FromValue for ContextLocatorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "context" => Ok(Self::Context),
                _ => Err(crate::err("invalid ContextLocatorType")),
            }
        }
    }

    impl crate::ToValue for ContextLocatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ContextLocator#Value`
    #[derive(Clone)]
    pub struct ContextLocatorValue {
        pub context: BrowsingContext,
    }

    impl crate::FromValue for ContextLocatorValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
            })
        }
    }

    impl crate::ToValue for ContextLocatorValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CreateParameters`
    #[derive(Clone)]
    pub struct CreateParameters {
        pub r#type: CreateType,
        pub reference_context: Option<BrowsingContext>,
        pub background: Option<bool>,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::FromValue for CreateParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                reference_context: crate::opt_parse(map, "referenceContext")?,
                background: crate::opt_parse(map, "background")?,
                user_context: crate::opt_parse(map, "userContext")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CreateResult`
    #[derive(Clone)]
    pub struct CreateResult {
        pub context: BrowsingContext,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for CreateResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CreateType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CreateType {
        Tab,
        Window,
    }

    impl CreateType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Tab => "tab",
                Self::Window => "window",
            }
        }
    }

    impl crate::FromValue for CreateType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "tab" => Ok(Self::Tab),
                "window" => Ok(Self::Window),
                _ => Err(crate::err("invalid CreateType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CssLocator`
    #[derive(Clone)]
    pub struct CssLocator {
        pub r#type: CssLocatorType,
        pub value: String,
    }

    impl crate::FromValue for CssLocator {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for CssLocator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.CssLocator#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CssLocatorType {
        Css,
    }

    impl CssLocatorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Css => "css",
            }
        }
    }

    impl crate::FromValue for CssLocatorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "css" => Ok(Self::Css),
                _ => Err(crate::err("invalid CssLocatorType")),
            }
        }
    }

    impl crate::ToValue for CssLocatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.Download`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Download(pub String);

    impl crate::ToValue for Download {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.DownloadCanceledParams`
    #[derive(Clone)]
    pub struct DownloadCanceledParams {
        pub status: DownloadCanceledParamsStatus,
        pub download: Download,
        pub context: BrowsingContext,
        pub navigation: crate::Nullable<Navigation>,
        pub timestamp: crate::JsUint,
        pub url: String,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for DownloadCanceledParams {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "status", &self.status);
            crate::put_val(&mut map, "download", &self.download);
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.DownloadCanceledParams#Status`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DownloadCanceledParamsStatus {
        Canceled,
    }

    impl DownloadCanceledParamsStatus {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Canceled => "canceled",
            }
        }
    }

    impl crate::ToValue for DownloadCanceledParamsStatus {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.DownloadCompleteParams`
    #[derive(Clone)]
    pub struct DownloadCompleteParams {
        pub status: DownloadCompleteParamsStatus,
        pub download: Download,
        pub filepath: crate::Nullable<String>,
        pub context: BrowsingContext,
        pub navigation: crate::Nullable<Navigation>,
        pub timestamp: crate::JsUint,
        pub url: String,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for DownloadCompleteParams {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "status", &self.status);
            crate::put_val(&mut map, "download", &self.download);
            crate::put_val(&mut map, "filepath", &self.filepath);
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.DownloadCompleteParams#Status`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DownloadCompleteParamsStatus {
        Complete,
    }

    impl DownloadCompleteParamsStatus {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Complete => "complete",
            }
        }
    }

    impl crate::ToValue for DownloadCompleteParamsStatus {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.DownloadEndParams`
    #[derive(Clone)]
    pub enum DownloadEndParams {
        DownloadCanceledParams(DownloadCanceledParams),
        DownloadCompleteParams(DownloadCompleteParams),
    }

    impl crate::ToValue for DownloadEndParams {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::DownloadCanceledParams(value) => crate::ToValue::to_value(value),
                Self::DownloadCompleteParams(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.DownloadWillBeginParams`
    #[derive(Clone)]
    pub struct DownloadWillBeginParams {
        pub download: Download,
        pub suggested_filename: String,
        pub context: BrowsingContext,
        pub navigation: crate::Nullable<Navigation>,
        pub timestamp: crate::JsUint,
        pub url: String,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for DownloadWillBeginParams {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "download", &self.download);
            crate::put_val(&mut map, "suggestedFilename", &self.suggested_filename);
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ElementClipRectangle`
    #[derive(Clone)]
    pub struct ElementClipRectangle {
        pub r#type: ElementClipRectangleType,
        pub element: crate::script::SharedReference,
    }

    impl crate::FromValue for ElementClipRectangle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                element: crate::req_parse(map, "element")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ElementClipRectangle#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ElementClipRectangleType {
        Element,
    }

    impl ElementClipRectangleType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Element => "element",
            }
        }
    }

    impl crate::FromValue for ElementClipRectangleType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "element" => Ok(Self::Element),
                _ => Err(crate::err("invalid ElementClipRectangleType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.GetTreeParameters`
    #[derive(Clone, Default)]
    pub struct GetTreeParameters {
        pub max_depth: Option<crate::JsUint>,
        pub root: Option<BrowsingContext>,
    }

    impl crate::FromValue for GetTreeParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                max_depth: crate::opt_parse(map, "maxDepth")?,
                root: crate::opt_parse(map, "root")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.GetTreeResult`
    #[derive(Clone)]
    pub struct GetTreeResult {
        pub contexts: InfoList,
    }

    impl crate::ToValue for GetTreeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "contexts", &self.contexts);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.HandleUserPromptParameters`
    #[derive(Clone)]
    pub struct HandleUserPromptParameters {
        pub context: BrowsingContext,
        pub accept: Option<bool>,
        pub user_text: Option<String>,
    }

    impl crate::FromValue for HandleUserPromptParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                accept: crate::opt_parse(map, "accept")?,
                user_text: crate::opt_parse(map, "userText")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.HandleUserPromptResult`
    pub type HandleUserPromptResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.HistoryUpdatedParameters`
    #[derive(Clone)]
    pub struct HistoryUpdatedParameters {
        pub context: BrowsingContext,
        pub timestamp: crate::JsUint,
        pub url: String,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for HistoryUpdatedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ImageFormat`
    #[derive(Clone)]
    pub struct ImageFormat {
        pub r#type: String,
        pub quality: Option<ImageFormatQuality>,
    }

    impl crate::FromValue for ImageFormat {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                quality: crate::opt_parse(map, "quality")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ImageFormat#Quality`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ImageFormatQuality(f64);

    impl ImageFormatQuality {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = 1.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for ImageFormatQuality {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("ImageFormatQuality out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ImageSize`
    #[derive(Clone, Default)]
    pub struct ImageSize {
        pub max_width: Option<ImageSizeMaxWidth>,
        pub max_height: Option<ImageSizeMaxHeight>,
    }

    impl crate::FromValue for ImageSize {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                max_width: crate::opt_parse(map, "maxWidth")?,
                max_height: crate::opt_parse(map, "maxHeight")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ImageSize#MaxHeight`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct ImageSizeMaxHeight(u64);

    impl ImageSizeMaxHeight {
        pub const MIN: u64 = 1;
        pub const MAX: u64 = 9_007_199_254_740_991;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.clamp(Self::MIN, Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for ImageSizeMaxHeight {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("ImageSizeMaxHeight out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ImageSize#MaxWidth`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct ImageSizeMaxWidth(u64);

    impl ImageSizeMaxWidth {
        pub const MIN: u64 = 1;
        pub const MAX: u64 = 9_007_199_254_740_991;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.clamp(Self::MIN, Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for ImageSizeMaxWidth {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("ImageSizeMaxWidth out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.Info`
    pub type Info = BaseInfo;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.InfoList`
    pub type InfoList = Vec<Info>;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.InnerTextLocator`
    #[derive(Clone)]
    pub struct InnerTextLocator {
        pub r#type: InnerTextLocatorType,
        pub value: String,
        pub ignore_case: Option<bool>,
        pub match_type: Option<InnerTextLocatorMatchType>,
        pub max_depth: Option<crate::JsUint>,
    }

    impl crate::FromValue for InnerTextLocator {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
                ignore_case: crate::opt_parse(map, "ignoreCase")?,
                match_type: crate::opt_parse(map, "matchType")?,
                max_depth: crate::opt_parse(map, "maxDepth")?,
            })
        }
    }

    impl crate::ToValue for InnerTextLocator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            crate::put_opt(&mut map, "ignoreCase", self.ignore_case.as_ref());
            crate::put_opt(&mut map, "matchType", self.match_type.as_ref());
            crate::put_opt(&mut map, "maxDepth", self.max_depth.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.InnerTextLocator#MatchType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum InnerTextLocatorMatchType {
        Full,
        Partial,
    }

    impl InnerTextLocatorMatchType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Full => "full",
                Self::Partial => "partial",
            }
        }
    }

    impl crate::FromValue for InnerTextLocatorMatchType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "full" => Ok(Self::Full),
                "partial" => Ok(Self::Partial),
                _ => Err(crate::err("invalid InnerTextLocatorMatchType")),
            }
        }
    }

    impl crate::ToValue for InnerTextLocatorMatchType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.InnerTextLocator#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum InnerTextLocatorType {
        InnerText,
    }

    impl InnerTextLocatorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::InnerText => "innerText",
            }
        }
    }

    impl crate::FromValue for InnerTextLocatorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "innerText" => Ok(Self::InnerText),
                _ => Err(crate::err("invalid InnerTextLocatorType")),
            }
        }
    }

    impl crate::ToValue for InnerTextLocatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.LocateNodesParameters`
    #[derive(Clone)]
    pub struct LocateNodesParameters {
        pub context: BrowsingContext,
        pub locator: Locator,
        pub max_node_count: Option<LocateNodesParametersMaxNodeCount>,
        pub serialization_options: Option<crate::script::SerializationOptions>,
        pub start_nodes: Option<crate::NonEmpty<crate::script::SharedReference>>,
    }

    impl crate::FromValue for LocateNodesParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                locator: crate::req_parse(map, "locator")?,
                max_node_count: crate::opt_parse(map, "maxNodeCount")?,
                serialization_options: crate::opt_parse(map, "serializationOptions")?,
                start_nodes: crate::opt_parse(map, "startNodes")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.LocateNodesParameters#MaxNodeCount`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct LocateNodesParametersMaxNodeCount(u64);

    impl LocateNodesParametersMaxNodeCount {
        pub const MIN: u64 = 1;
        pub const MAX: u64 = 9_007_199_254_740_991;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.clamp(Self::MIN, Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for LocateNodesParametersMaxNodeCount {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("LocateNodesParametersMaxNodeCount out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.LocateNodesResult`
    #[derive(Clone)]
    pub struct LocateNodesResult {
        pub nodes: Vec<crate::script::NodeRemoteValue>,
    }

    impl crate::ToValue for LocateNodesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodes", &self.nodes);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.Locator`
    #[derive(Clone)]
    pub enum Locator {
        AccessibilityLocator(AccessibilityLocator),
        CssLocator(CssLocator),
        ContextLocator(ContextLocator),
        InnerTextLocator(InnerTextLocator),
        XPathLocator(XPathLocator),
    }

    impl crate::FromValue for Locator {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("accessibility") => crate::FromValue::from_value(value).map(Self::AccessibilityLocator),
                Some("css") => crate::FromValue::from_value(value).map(Self::CssLocator),
                Some("context") => crate::FromValue::from_value(value).map(Self::ContextLocator),
                Some("innerText") => crate::FromValue::from_value(value).map(Self::InnerTextLocator),
                Some("xpath") => crate::FromValue::from_value(value).map(Self::XPathLocator),
                _ => Err(crate::err("invalid Locator")),
            }
        }
    }

    impl crate::ToValue for Locator {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::AccessibilityLocator(value) => crate::ToValue::to_value(value),
                Self::CssLocator(value) => crate::ToValue::to_value(value),
                Self::ContextLocator(value) => crate::ToValue::to_value(value),
                Self::InnerTextLocator(value) => crate::ToValue::to_value(value),
                Self::XPathLocator(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.NavigateParameters`
    #[derive(Clone)]
    pub struct NavigateParameters {
        pub context: BrowsingContext,
        pub url: String,
        pub wait: Option<ReadinessState>,
    }

    impl crate::FromValue for NavigateParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                url: crate::req_parse(map, "url")?,
                wait: crate::opt_parse(map, "wait")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.NavigateResult`
    #[derive(Clone)]
    pub struct NavigateResult {
        pub navigation: crate::Nullable<Navigation>,
        pub url: String,
    }

    impl crate::ToValue for NavigateResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "url", &self.url);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.Navigation`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Navigation(pub String);

    impl crate::ToValue for Navigation {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.NavigationInfo`
    pub type NavigationInfo = BaseNavigationInfo;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ReadinessState`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ReadinessState {
        None,
        Interactive,
        Complete,
    }

    impl ReadinessState {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Interactive => "interactive",
                Self::Complete => "complete",
            }
        }
    }

    impl crate::FromValue for ReadinessState {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "interactive" => Ok(Self::Interactive),
                "complete" => Ok(Self::Complete),
                _ => Err(crate::err("invalid ReadinessState")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ReloadParameters`
    #[derive(Clone)]
    pub struct ReloadParameters {
        pub context: BrowsingContext,
        pub ignore_cache: Option<bool>,
        pub wait: Option<ReadinessState>,
    }

    impl crate::FromValue for ReloadParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                ignore_cache: crate::opt_parse(map, "ignoreCache")?,
                wait: crate::opt_parse(map, "wait")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.ReloadResult`
    pub type ReloadResult = NavigateResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.SetBypassCSPParameters`
    #[derive(Clone)]
    pub struct SetBypassCspParameters {
        pub bypass: crate::Nullable<SetBypassCspParametersBypass>,
        pub contexts: Option<crate::NonEmpty<BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetBypassCspParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                bypass: crate::req_parse(map, "bypass")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.SetBypassCSPParameters#Bypass`
    #[derive(Clone)]
    pub enum SetBypassCspParametersBypass {
        True,
    }

    impl crate::FromValue for SetBypassCspParametersBypass {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.as_bool() == Some(true) {
                return Ok(Self::True);
            }
            Err(crate::err("invalid SetBypassCspParametersBypass"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.SetBypassCSPResult`
    pub type SetBypassCspResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.SetViewportParameters`
    #[derive(Clone, Default)]
    pub struct SetViewportParameters {
        pub context: Option<BrowsingContext>,
        pub viewport: Option<crate::Nullable<Viewport>>,
        pub device_pixel_ratio: Option<crate::Nullable<SetViewportParametersDevicePixelRatio>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetViewportParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::opt_parse(map, "context")?,
                viewport: crate::opt_parse(map, "viewport")?,
                device_pixel_ratio: crate::opt_parse(map, "devicePixelRatio")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.SetViewportParameters#DevicePixelRatio`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SetViewportParametersDevicePixelRatio(f64);

    impl SetViewportParametersDevicePixelRatio {
        pub const MIN: f64 = 0.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if value > Self::MIN {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for SetViewportParametersDevicePixelRatio {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("SetViewportParametersDevicePixelRatio out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.SetViewportResult`
    pub type SetViewportResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.TraverseHistoryParameters`
    #[derive(Clone)]
    pub struct TraverseHistoryParameters {
        pub context: BrowsingContext,
        pub delta: crate::JsInt,
    }

    impl crate::FromValue for TraverseHistoryParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                delta: crate::req_parse(map, "delta")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.TraverseHistoryResult`
    pub type TraverseHistoryResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.UserPromptClosedParameters`
    #[derive(Clone)]
    pub struct UserPromptClosedParameters {
        pub context: BrowsingContext,
        pub accepted: bool,
        pub r#type: UserPromptType,
        pub user_context: Option<crate::browser::UserContext>,
        pub user_text: Option<String>,
    }

    impl crate::ToValue for UserPromptClosedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "accepted", &self.accepted);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "userText", self.user_text.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.UserPromptOpenedParameters`
    #[derive(Clone)]
    pub struct UserPromptOpenedParameters {
        pub context: BrowsingContext,
        pub handler: crate::session::UserPromptHandlerType,
        pub message: String,
        pub r#type: UserPromptType,
        pub user_context: Option<crate::browser::UserContext>,
        pub default_value: Option<String>,
    }

    impl crate::ToValue for UserPromptOpenedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "handler", &self.handler);
            crate::put_val(&mut map, "message", &self.message);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "defaultValue", self.default_value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.UserPromptType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum UserPromptType {
        Alert,
        Beforeunload,
        Confirm,
        Prompt,
    }

    impl UserPromptType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Alert => "alert",
                Self::Beforeunload => "beforeunload",
                Self::Confirm => "confirm",
                Self::Prompt => "prompt",
            }
        }
    }

    impl crate::ToValue for UserPromptType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.Viewport`
    #[derive(Clone)]
    pub struct Viewport {
        pub width: crate::JsUint,
        pub height: crate::JsUint,
    }

    impl crate::FromValue for Viewport {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                width: crate::req_parse(map, "width")?,
                height: crate::req_parse(map, "height")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.XPathLocator`
    #[derive(Clone)]
    pub struct XPathLocator {
        pub r#type: XPathLocatorType,
        pub value: String,
    }

    impl crate::FromValue for XPathLocator {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for XPathLocator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.XPathLocator#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum XPathLocatorType {
        Xpath,
    }

    impl XPathLocatorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Xpath => "xpath",
            }
        }
    }

    impl crate::FromValue for XPathLocatorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "xpath" => Ok(Self::Xpath),
                _ => Err(crate::err("invalid XPathLocatorType")),
            }
        }
    }

    impl crate::ToValue for XPathLocatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.activate`
    #[derive(Clone, Copy)]
    pub struct Activate;

    impl crate::Method for Activate {
        const NAME: &'static str = "browsingContext.activate";
        type Params = ActivateParameters;
        type Result = ActivateResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.captureScreenshot`
    #[derive(Clone, Copy)]
    pub struct CaptureScreenshot;

    impl crate::Method for CaptureScreenshot {
        const NAME: &'static str = "browsingContext.captureScreenshot";
        type Params = CaptureScreenshotParameters;
        type Result = CaptureScreenshotResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.close`
    #[derive(Clone, Copy)]
    pub struct Close;

    impl crate::Method for Close {
        const NAME: &'static str = "browsingContext.close";
        type Params = CloseParameters;
        type Result = CloseResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.create`
    #[derive(Clone, Copy)]
    pub struct Create;

    impl crate::Method for Create {
        const NAME: &'static str = "browsingContext.create";
        type Params = CreateParameters;
        type Result = CreateResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.getTree`
    #[derive(Clone, Copy)]
    pub struct GetTree;

    impl crate::Method for GetTree {
        const NAME: &'static str = "browsingContext.getTree";
        type Params = GetTreeParameters;
        type Result = GetTreeResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.handleUserPrompt`
    #[derive(Clone, Copy)]
    pub struct HandleUserPrompt;

    impl crate::Method for HandleUserPrompt {
        const NAME: &'static str = "browsingContext.handleUserPrompt";
        type Params = HandleUserPromptParameters;
        type Result = HandleUserPromptResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.locateNodes`
    #[derive(Clone, Copy)]
    pub struct LocateNodes;

    impl crate::Method for LocateNodes {
        const NAME: &'static str = "browsingContext.locateNodes";
        type Params = LocateNodesParameters;
        type Result = LocateNodesResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.navigate`
    #[derive(Clone, Copy)]
    pub struct Navigate;

    impl crate::Method for Navigate {
        const NAME: &'static str = "browsingContext.navigate";
        type Params = NavigateParameters;
        type Result = NavigateResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.reload`
    #[derive(Clone, Copy)]
    pub struct Reload;

    impl crate::Method for Reload {
        const NAME: &'static str = "browsingContext.reload";
        type Params = ReloadParameters;
        type Result = ReloadResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.setBypassCSP`
    #[derive(Clone, Copy)]
    pub struct SetBypassCsp;

    impl crate::Method for SetBypassCsp {
        const NAME: &'static str = "browsingContext.setBypassCSP";
        type Params = SetBypassCspParameters;
        type Result = SetBypassCspResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.setViewport`
    #[derive(Clone, Copy)]
    pub struct SetViewport;

    impl crate::Method for SetViewport {
        const NAME: &'static str = "browsingContext.setViewport";
        type Params = SetViewportParameters;
        type Result = SetViewportResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.traverseHistory`
    #[derive(Clone, Copy)]
    pub struct TraverseHistory;

    impl crate::Method for TraverseHistory {
        const NAME: &'static str = "browsingContext.traverseHistory";
        type Params = TraverseHistoryParameters;
        type Result = TraverseHistoryResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.contextCreated`
    #[derive(Clone, Copy)]
    pub struct ContextCreated;

    impl crate::EventMethod for ContextCreated {
        const METHOD: &'static str = "browsingContext.contextCreated";
        type Params = ContextCreatedParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.contextDestroyed`
    #[derive(Clone, Copy)]
    pub struct ContextDestroyed;

    impl crate::EventMethod for ContextDestroyed {
        const METHOD: &'static str = "browsingContext.contextDestroyed";
        type Params = Info;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.domContentLoaded`
    #[derive(Clone, Copy)]
    pub struct DomContentLoaded;

    impl crate::EventMethod for DomContentLoaded {
        const METHOD: &'static str = "browsingContext.domContentLoaded";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.downloadEnd`
    #[derive(Clone, Copy)]
    pub struct DownloadEnd;

    impl crate::EventMethod for DownloadEnd {
        const METHOD: &'static str = "browsingContext.downloadEnd";
        type Params = DownloadEndParams;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.downloadWillBegin`
    #[derive(Clone, Copy)]
    pub struct DownloadWillBegin;

    impl crate::EventMethod for DownloadWillBegin {
        const METHOD: &'static str = "browsingContext.downloadWillBegin";
        type Params = DownloadWillBeginParams;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.fragmentNavigated`
    #[derive(Clone, Copy)]
    pub struct FragmentNavigated;

    impl crate::EventMethod for FragmentNavigated {
        const METHOD: &'static str = "browsingContext.fragmentNavigated";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.historyUpdated`
    #[derive(Clone, Copy)]
    pub struct HistoryUpdated;

    impl crate::EventMethod for HistoryUpdated {
        const METHOD: &'static str = "browsingContext.historyUpdated";
        type Params = HistoryUpdatedParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.load`
    #[derive(Clone, Copy)]
    pub struct Load;

    impl crate::EventMethod for Load {
        const METHOD: &'static str = "browsingContext.load";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.navigationAborted`
    #[derive(Clone, Copy)]
    pub struct NavigationAborted;

    impl crate::EventMethod for NavigationAborted {
        const METHOD: &'static str = "browsingContext.navigationAborted";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.navigationCommitted`
    #[derive(Clone, Copy)]
    pub struct NavigationCommitted;

    impl crate::EventMethod for NavigationCommitted {
        const METHOD: &'static str = "browsingContext.navigationCommitted";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.navigationFailed`
    #[derive(Clone, Copy)]
    pub struct NavigationFailed;

    impl crate::EventMethod for NavigationFailed {
        const METHOD: &'static str = "browsingContext.navigationFailed";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.navigationStarted`
    #[derive(Clone, Copy)]
    pub struct NavigationStarted;

    impl crate::EventMethod for NavigationStarted {
        const METHOD: &'static str = "browsingContext.navigationStarted";
        type Params = NavigationInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.userPromptClosed`
    #[derive(Clone, Copy)]
    pub struct UserPromptClosed;

    impl crate::EventMethod for UserPromptClosed {
        const METHOD: &'static str = "browsingContext.userPromptClosed";
        type Params = UserPromptClosedParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.userPromptOpened`
    #[derive(Clone, Copy)]
    pub struct UserPromptOpened;

    impl crate::EventMethod for UserPromptOpened {
        const METHOD: &'static str = "browsingContext.userPromptOpened";
        type Params = UserPromptOpenedParameters;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.activate`
        Activate(ActivateParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.captureScreenshot`
        CaptureScreenshot(CaptureScreenshotParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.close`
        Close(CloseParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.create`
        Create(CreateParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.getTree`
        GetTree(GetTreeParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.handleUserPrompt`
        HandleUserPrompt(HandleUserPromptParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.locateNodes`
        LocateNodes(LocateNodesParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.navigate`
        Navigate(NavigateParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.reload`
        Reload(ReloadParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.setBypassCSP`
        SetBypassCsp(SetBypassCspParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.setViewport`
        SetViewport(SetViewportParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-browsingContext> — `browsingContext.traverseHistory`
        TraverseHistory(TraverseHistoryParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "browsingContext.activate" => crate::FromValue::from_value(params).map(Self::Activate).map_err(crate::CommandError::InvalidParams),
                "browsingContext.captureScreenshot" => crate::FromValue::from_value(params).map(Self::CaptureScreenshot).map_err(crate::CommandError::InvalidParams),
                "browsingContext.close" => crate::FromValue::from_value(params).map(Self::Close).map_err(crate::CommandError::InvalidParams),
                "browsingContext.create" => crate::FromValue::from_value(params).map(Self::Create).map_err(crate::CommandError::InvalidParams),
                "browsingContext.getTree" => crate::FromValue::from_value(params).map(Self::GetTree).map_err(crate::CommandError::InvalidParams),
                "browsingContext.handleUserPrompt" => crate::FromValue::from_value(params).map(Self::HandleUserPrompt).map_err(crate::CommandError::InvalidParams),
                "browsingContext.locateNodes" => crate::FromValue::from_value(params).map(Self::LocateNodes).map_err(crate::CommandError::InvalidParams),
                "browsingContext.navigate" => crate::FromValue::from_value(params).map(Self::Navigate).map_err(crate::CommandError::InvalidParams),
                "browsingContext.reload" => crate::FromValue::from_value(params).map(Self::Reload).map_err(crate::CommandError::InvalidParams),
                "browsingContext.setBypassCSP" => crate::FromValue::from_value(params).map(Self::SetBypassCsp).map_err(crate::CommandError::InvalidParams),
                "browsingContext.setViewport" => crate::FromValue::from_value(params).map(Self::SetViewport).map_err(crate::CommandError::InvalidParams),
                "browsingContext.traverseHistory" => crate::FromValue::from_value(params).map(Self::TraverseHistory).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod emulation {
    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.ForcedColorsModeTheme`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ForcedColorsModeTheme {
        Light,
        Dark,
    }

    impl ForcedColorsModeTheme {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Light => "light",
                Self::Dark => "dark",
            }
        }
    }

    impl crate::FromValue for ForcedColorsModeTheme {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "light" => Ok(Self::Light),
                "dark" => Ok(Self::Dark),
                _ => Err(crate::err("invalid ForcedColorsModeTheme")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates`
    #[derive(Clone)]
    pub struct GeolocationCoordinates {
        pub latitude: GeolocationCoordinatesLatitude,
        pub longitude: GeolocationCoordinatesLongitude,
        pub accuracy: Option<GeolocationCoordinatesAccuracy>,
        pub altitude: Option<crate::Nullable<f64>>,
        pub altitude_accuracy: Option<crate::Nullable<GeolocationCoordinatesAltitudeAccuracy>>,
        pub heading: Option<crate::Nullable<GeolocationCoordinatesHeading>>,
        pub speed: Option<crate::Nullable<GeolocationCoordinatesSpeed>>,
    }

    impl crate::FromValue for GeolocationCoordinates {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                latitude: crate::req_parse(map, "latitude")?,
                longitude: crate::req_parse(map, "longitude")?,
                accuracy: crate::opt_parse(map, "accuracy")?,
                altitude: crate::opt_parse(map, "altitude")?,
                altitude_accuracy: crate::opt_parse(map, "altitudeAccuracy")?,
                heading: crate::opt_parse(map, "heading")?,
                speed: crate::opt_parse(map, "speed")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates#Accuracy`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeolocationCoordinatesAccuracy(f64);

    impl GeolocationCoordinatesAccuracy {
        pub const MIN: f64 = 0.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if value >= Self::MIN {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for GeolocationCoordinatesAccuracy {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("GeolocationCoordinatesAccuracy out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates#AltitudeAccuracy`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeolocationCoordinatesAltitudeAccuracy(f64);

    impl GeolocationCoordinatesAltitudeAccuracy {
        pub const MIN: f64 = 0.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if value >= Self::MIN {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for GeolocationCoordinatesAltitudeAccuracy {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("GeolocationCoordinatesAltitudeAccuracy out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates#Heading`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeolocationCoordinatesHeading(f64);

    impl GeolocationCoordinatesHeading {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = 360.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for GeolocationCoordinatesHeading {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("GeolocationCoordinatesHeading out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates#Latitude`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeolocationCoordinatesLatitude(f64);

    impl GeolocationCoordinatesLatitude {
        pub const MIN: f64 = -90.0;
        pub const MAX: f64 = 90.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for GeolocationCoordinatesLatitude {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("GeolocationCoordinatesLatitude out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates#Longitude`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeolocationCoordinatesLongitude(f64);

    impl GeolocationCoordinatesLongitude {
        pub const MIN: f64 = -180.0;
        pub const MAX: f64 = 180.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for GeolocationCoordinatesLongitude {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("GeolocationCoordinatesLongitude out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationCoordinates#Speed`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeolocationCoordinatesSpeed(f64);

    impl GeolocationCoordinatesSpeed {
        pub const MIN: f64 = 0.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if value >= Self::MIN {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for GeolocationCoordinatesSpeed {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("GeolocationCoordinatesSpeed out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationPositionError`
    #[derive(Clone)]
    pub struct GeolocationPositionError {
        pub r#type: GeolocationPositionErrorType,
    }

    impl crate::FromValue for GeolocationPositionError {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.GeolocationPositionError#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum GeolocationPositionErrorType {
        PositionUnavailable,
    }

    impl GeolocationPositionErrorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::PositionUnavailable => "positionUnavailable",
            }
        }
    }

    impl crate::FromValue for GeolocationPositionErrorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "positionUnavailable" => Ok(Self::PositionUnavailable),
                _ => Err(crate::err("invalid GeolocationPositionErrorType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures`
    #[derive(Clone, Default)]
    pub struct MediaFeatures {
        pub any_hover: Option<crate::Nullable<MediaFeaturesAnyHover>>,
        pub any_pointer: Option<crate::Nullable<MediaFeaturesAnyPointer>>,
        pub color: Option<crate::Nullable<crate::JsUint>>,
        pub color_gamut: Option<crate::Nullable<MediaFeaturesColorGamut>>,
        pub color_index: Option<crate::Nullable<crate::JsUint>>,
        pub display_mode: Option<crate::Nullable<MediaFeaturesDisplayMode>>,
        pub dynamic_range: Option<crate::Nullable<MediaFeaturesDynamicRange>>,
        pub environment_blending: Option<crate::Nullable<MediaFeaturesEnvironmentBlending>>,
        pub forced_colors: Option<crate::Nullable<MediaFeaturesForcedColors>>,
        pub grid: Option<crate::Nullable<MediaFeaturesGrid>>,
        pub horizontal_viewport_segments: Option<crate::Nullable<crate::JsUint>>,
        pub hover: Option<crate::Nullable<MediaFeaturesHover>>,
        pub inverted_colors: Option<crate::Nullable<MediaFeaturesInvertedColors>>,
        pub monochrome: Option<crate::Nullable<crate::JsUint>>,
        pub nav_controls: Option<crate::Nullable<MediaFeaturesNavControls>>,
        pub overflow_block: Option<crate::Nullable<MediaFeaturesOverflowBlock>>,
        pub overflow_inline: Option<crate::Nullable<MediaFeaturesOverflowInline>>,
        pub pointer: Option<crate::Nullable<MediaFeaturesPointer>>,
        pub prefers_color_scheme: Option<crate::Nullable<MediaFeaturesPrefersColorScheme>>,
        pub prefers_contrast: Option<crate::Nullable<MediaFeaturesPrefersContrast>>,
        pub prefers_reduced_data: Option<crate::Nullable<MediaFeaturesPrefersReducedData>>,
        pub prefers_reduced_motion: Option<crate::Nullable<MediaFeaturesPrefersReducedMotion>>,
        pub prefers_reduced_transparency: Option<crate::Nullable<MediaFeaturesPrefersReducedTransparency>>,
        pub scan: Option<crate::Nullable<MediaFeaturesScan>>,
        pub scripting: Option<crate::Nullable<MediaFeaturesScripting>>,
        pub update: Option<crate::Nullable<MediaFeaturesUpdate>>,
        pub vertical_viewport_segments: Option<crate::Nullable<crate::JsUint>>,
        pub video_color_gamut: Option<crate::Nullable<MediaFeaturesVideoColorGamut>>,
        pub video_dynamic_range: Option<crate::Nullable<MediaFeaturesVideoDynamicRange>>,
    }

    impl crate::FromValue for MediaFeatures {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            crate::reject_unknown(map, &["any-hover", "any-pointer", "color", "color-gamut", "color-index", "display-mode", "dynamic-range", "environment-blending", "forced-colors", "grid", "horizontal-viewport-segments", "hover", "inverted-colors", "monochrome", "nav-controls", "overflow-block", "overflow-inline", "pointer", "prefers-color-scheme", "prefers-contrast", "prefers-reduced-data", "prefers-reduced-motion", "prefers-reduced-transparency", "scan", "scripting", "update", "vertical-viewport-segments", "video-color-gamut", "video-dynamic-range"])?;
            Ok(Self {
                any_hover: crate::opt_parse(map, "any-hover")?,
                any_pointer: crate::opt_parse(map, "any-pointer")?,
                color: crate::opt_parse(map, "color")?,
                color_gamut: crate::opt_parse(map, "color-gamut")?,
                color_index: crate::opt_parse(map, "color-index")?,
                display_mode: crate::opt_parse(map, "display-mode")?,
                dynamic_range: crate::opt_parse(map, "dynamic-range")?,
                environment_blending: crate::opt_parse(map, "environment-blending")?,
                forced_colors: crate::opt_parse(map, "forced-colors")?,
                grid: crate::opt_parse(map, "grid")?,
                horizontal_viewport_segments: crate::opt_parse(map, "horizontal-viewport-segments")?,
                hover: crate::opt_parse(map, "hover")?,
                inverted_colors: crate::opt_parse(map, "inverted-colors")?,
                monochrome: crate::opt_parse(map, "monochrome")?,
                nav_controls: crate::opt_parse(map, "nav-controls")?,
                overflow_block: crate::opt_parse(map, "overflow-block")?,
                overflow_inline: crate::opt_parse(map, "overflow-inline")?,
                pointer: crate::opt_parse(map, "pointer")?,
                prefers_color_scheme: crate::opt_parse(map, "prefers-color-scheme")?,
                prefers_contrast: crate::opt_parse(map, "prefers-contrast")?,
                prefers_reduced_data: crate::opt_parse(map, "prefers-reduced-data")?,
                prefers_reduced_motion: crate::opt_parse(map, "prefers-reduced-motion")?,
                prefers_reduced_transparency: crate::opt_parse(map, "prefers-reduced-transparency")?,
                scan: crate::opt_parse(map, "scan")?,
                scripting: crate::opt_parse(map, "scripting")?,
                update: crate::opt_parse(map, "update")?,
                vertical_viewport_segments: crate::opt_parse(map, "vertical-viewport-segments")?,
                video_color_gamut: crate::opt_parse(map, "video-color-gamut")?,
                video_dynamic_range: crate::opt_parse(map, "video-dynamic-range")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Any-hover`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesAnyHover {
        None,
        Hover,
    }

    impl MediaFeaturesAnyHover {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Hover => "hover",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesAnyHover {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "hover" => Ok(Self::Hover),
                _ => Err(crate::err("invalid MediaFeaturesAnyHover")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Any-pointer`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesAnyPointer {
        None,
        Coarse,
        Fine,
    }

    impl MediaFeaturesAnyPointer {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Coarse => "coarse",
                Self::Fine => "fine",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesAnyPointer {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "coarse" => Ok(Self::Coarse),
                "fine" => Ok(Self::Fine),
                _ => Err(crate::err("invalid MediaFeaturesAnyPointer")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Color-gamut`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesColorGamut {
        Srgb,
        P3,
        Rec2020,
    }

    impl MediaFeaturesColorGamut {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Srgb => "srgb",
                Self::P3 => "p3",
                Self::Rec2020 => "rec2020",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesColorGamut {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "srgb" => Ok(Self::Srgb),
                "p3" => Ok(Self::P3),
                "rec2020" => Ok(Self::Rec2020),
                _ => Err(crate::err("invalid MediaFeaturesColorGamut")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Display-mode`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesDisplayMode {
        Fullscreen,
        Standalone,
        MinimalUi,
        Browser,
        PictureInPicture,
    }

    impl MediaFeaturesDisplayMode {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Fullscreen => "fullscreen",
                Self::Standalone => "standalone",
                Self::MinimalUi => "minimal-ui",
                Self::Browser => "browser",
                Self::PictureInPicture => "picture-in-picture",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesDisplayMode {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "fullscreen" => Ok(Self::Fullscreen),
                "standalone" => Ok(Self::Standalone),
                "minimal-ui" => Ok(Self::MinimalUi),
                "browser" => Ok(Self::Browser),
                "picture-in-picture" => Ok(Self::PictureInPicture),
                _ => Err(crate::err("invalid MediaFeaturesDisplayMode")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Dynamic-range`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesDynamicRange {
        Standard,
        High,
    }

    impl MediaFeaturesDynamicRange {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Standard => "standard",
                Self::High => "high",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesDynamicRange {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "standard" => Ok(Self::Standard),
                "high" => Ok(Self::High),
                _ => Err(crate::err("invalid MediaFeaturesDynamicRange")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Environment-blending`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesEnvironmentBlending {
        Opaque,
        Additive,
        Subtractive,
    }

    impl MediaFeaturesEnvironmentBlending {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Opaque => "opaque",
                Self::Additive => "additive",
                Self::Subtractive => "subtractive",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesEnvironmentBlending {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "opaque" => Ok(Self::Opaque),
                "additive" => Ok(Self::Additive),
                "subtractive" => Ok(Self::Subtractive),
                _ => Err(crate::err("invalid MediaFeaturesEnvironmentBlending")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Forced-colors`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesForcedColors {
        None,
        Active,
    }

    impl MediaFeaturesForcedColors {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Active => "active",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesForcedColors {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "active" => Ok(Self::Active),
                _ => Err(crate::err("invalid MediaFeaturesForcedColors")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Grid`
    #[derive(Clone)]
    pub enum MediaFeaturesGrid {
        V0,
        V1,
    }

    impl crate::FromValue for MediaFeaturesGrid {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.as_i64() == Some(0) {
                return Ok(Self::V0);
            }
            if value.as_i64() == Some(1) {
                return Ok(Self::V1);
            }
            Err(crate::err("invalid MediaFeaturesGrid"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Hover`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesHover {
        None,
        Hover,
    }

    impl MediaFeaturesHover {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Hover => "hover",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesHover {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "hover" => Ok(Self::Hover),
                _ => Err(crate::err("invalid MediaFeaturesHover")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Inverted-colors`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesInvertedColors {
        None,
        Inverted,
    }

    impl MediaFeaturesInvertedColors {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Inverted => "inverted",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesInvertedColors {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "inverted" => Ok(Self::Inverted),
                _ => Err(crate::err("invalid MediaFeaturesInvertedColors")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Nav-controls`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesNavControls {
        None,
        Back,
    }

    impl MediaFeaturesNavControls {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Back => "back",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesNavControls {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "back" => Ok(Self::Back),
                _ => Err(crate::err("invalid MediaFeaturesNavControls")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Overflow-block`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesOverflowBlock {
        None,
        Scroll,
        OptionalPaged,
        Paged,
    }

    impl MediaFeaturesOverflowBlock {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Scroll => "scroll",
                Self::OptionalPaged => "optional-paged",
                Self::Paged => "paged",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesOverflowBlock {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "scroll" => Ok(Self::Scroll),
                "optional-paged" => Ok(Self::OptionalPaged),
                "paged" => Ok(Self::Paged),
                _ => Err(crate::err("invalid MediaFeaturesOverflowBlock")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Overflow-inline`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesOverflowInline {
        None,
        Scroll,
    }

    impl MediaFeaturesOverflowInline {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Scroll => "scroll",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesOverflowInline {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "scroll" => Ok(Self::Scroll),
                _ => Err(crate::err("invalid MediaFeaturesOverflowInline")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Pointer`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesPointer {
        None,
        Coarse,
        Fine,
    }

    impl MediaFeaturesPointer {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Coarse => "coarse",
                Self::Fine => "fine",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesPointer {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "coarse" => Ok(Self::Coarse),
                "fine" => Ok(Self::Fine),
                _ => Err(crate::err("invalid MediaFeaturesPointer")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Prefers-color-scheme`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesPrefersColorScheme {
        Light,
        Dark,
    }

    impl MediaFeaturesPrefersColorScheme {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Light => "light",
                Self::Dark => "dark",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesPrefersColorScheme {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "light" => Ok(Self::Light),
                "dark" => Ok(Self::Dark),
                _ => Err(crate::err("invalid MediaFeaturesPrefersColorScheme")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Prefers-contrast`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesPrefersContrast {
        NoPreference,
        More,
        Less,
        Custom,
    }

    impl MediaFeaturesPrefersContrast {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::NoPreference => "no-preference",
                Self::More => "more",
                Self::Less => "less",
                Self::Custom => "custom",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesPrefersContrast {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "no-preference" => Ok(Self::NoPreference),
                "more" => Ok(Self::More),
                "less" => Ok(Self::Less),
                "custom" => Ok(Self::Custom),
                _ => Err(crate::err("invalid MediaFeaturesPrefersContrast")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Prefers-reduced-data`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesPrefersReducedData {
        NoPreference,
        Reduce,
    }

    impl MediaFeaturesPrefersReducedData {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::NoPreference => "no-preference",
                Self::Reduce => "reduce",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesPrefersReducedData {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "no-preference" => Ok(Self::NoPreference),
                "reduce" => Ok(Self::Reduce),
                _ => Err(crate::err("invalid MediaFeaturesPrefersReducedData")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Prefers-reduced-motion`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesPrefersReducedMotion {
        NoPreference,
        Reduce,
    }

    impl MediaFeaturesPrefersReducedMotion {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::NoPreference => "no-preference",
                Self::Reduce => "reduce",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesPrefersReducedMotion {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "no-preference" => Ok(Self::NoPreference),
                "reduce" => Ok(Self::Reduce),
                _ => Err(crate::err("invalid MediaFeaturesPrefersReducedMotion")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Prefers-reduced-transparency`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesPrefersReducedTransparency {
        NoPreference,
        Reduce,
    }

    impl MediaFeaturesPrefersReducedTransparency {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::NoPreference => "no-preference",
                Self::Reduce => "reduce",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesPrefersReducedTransparency {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "no-preference" => Ok(Self::NoPreference),
                "reduce" => Ok(Self::Reduce),
                _ => Err(crate::err("invalid MediaFeaturesPrefersReducedTransparency")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Scan`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesScan {
        Interlace,
        Progressive,
    }

    impl MediaFeaturesScan {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Interlace => "interlace",
                Self::Progressive => "progressive",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesScan {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "interlace" => Ok(Self::Interlace),
                "progressive" => Ok(Self::Progressive),
                _ => Err(crate::err("invalid MediaFeaturesScan")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Scripting`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesScripting {
        None,
        InitialOnly,
        Enabled,
    }

    impl MediaFeaturesScripting {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::InitialOnly => "initial-only",
                Self::Enabled => "enabled",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesScripting {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "initial-only" => Ok(Self::InitialOnly),
                "enabled" => Ok(Self::Enabled),
                _ => Err(crate::err("invalid MediaFeaturesScripting")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Update`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesUpdate {
        None,
        Slow,
        Fast,
    }

    impl MediaFeaturesUpdate {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Slow => "slow",
                Self::Fast => "fast",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesUpdate {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "slow" => Ok(Self::Slow),
                "fast" => Ok(Self::Fast),
                _ => Err(crate::err("invalid MediaFeaturesUpdate")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Video-color-gamut`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesVideoColorGamut {
        Srgb,
        P3,
        Rec2020,
    }

    impl MediaFeaturesVideoColorGamut {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Srgb => "srgb",
                Self::P3 => "p3",
                Self::Rec2020 => "rec2020",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesVideoColorGamut {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "srgb" => Ok(Self::Srgb),
                "p3" => Ok(Self::P3),
                "rec2020" => Ok(Self::Rec2020),
                _ => Err(crate::err("invalid MediaFeaturesVideoColorGamut")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.MediaFeatures#Video-dynamic-range`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MediaFeaturesVideoDynamicRange {
        Standard,
        High,
    }

    impl MediaFeaturesVideoDynamicRange {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Standard => "standard",
                Self::High => "high",
            }
        }
    }

    impl crate::FromValue for MediaFeaturesVideoDynamicRange {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "standard" => Ok(Self::Standard),
                "high" => Ok(Self::High),
                _ => Err(crate::err("invalid MediaFeaturesVideoDynamicRange")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.NetworkConditions`
    pub type NetworkConditions = NetworkConditionsOffline;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.NetworkConditionsOffline`
    #[derive(Clone)]
    pub struct NetworkConditionsOffline {
        pub r#type: NetworkConditionsOfflineType,
    }

    impl crate::FromValue for NetworkConditionsOffline {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.NetworkConditionsOffline#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NetworkConditionsOfflineType {
        Offline,
    }

    impl NetworkConditionsOfflineType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Offline => "offline",
            }
        }
    }

    impl crate::FromValue for NetworkConditionsOfflineType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "offline" => Ok(Self::Offline),
                _ => Err(crate::err("invalid NetworkConditionsOfflineType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.ScreenOrientation`
    #[derive(Clone)]
    pub struct ScreenOrientation {
        pub natural: ScreenOrientationNatural,
        pub r#type: ScreenOrientationType,
    }

    impl crate::FromValue for ScreenOrientation {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                natural: crate::req_parse(map, "natural")?,
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.ScreenOrientationNatural`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ScreenOrientationNatural {
        Portrait,
        Landscape,
    }

    impl ScreenOrientationNatural {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Portrait => "portrait",
                Self::Landscape => "landscape",
            }
        }
    }

    impl crate::FromValue for ScreenOrientationNatural {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "portrait" => Ok(Self::Portrait),
                "landscape" => Ok(Self::Landscape),
                _ => Err(crate::err("invalid ScreenOrientationNatural")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.ScreenOrientationType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ScreenOrientationType {
        PortraitPrimary,
        PortraitSecondary,
        LandscapePrimary,
        LandscapeSecondary,
    }

    impl ScreenOrientationType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::PortraitPrimary => "portrait-primary",
                Self::PortraitSecondary => "portrait-secondary",
                Self::LandscapePrimary => "landscape-primary",
                Self::LandscapeSecondary => "landscape-secondary",
            }
        }
    }

    impl crate::FromValue for ScreenOrientationType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "portrait-primary" => Ok(Self::PortraitPrimary),
                "portrait-secondary" => Ok(Self::PortraitSecondary),
                "landscape-primary" => Ok(Self::LandscapePrimary),
                "landscape-secondary" => Ok(Self::LandscapeSecondary),
                _ => Err(crate::err("invalid ScreenOrientationType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetForcedColorsModeThemeOverrideParameters`
    #[derive(Clone)]
    pub struct SetForcedColorsModeThemeOverrideParameters {
        pub theme: crate::Nullable<ForcedColorsModeTheme>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetForcedColorsModeThemeOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                theme: crate::req_parse(map, "theme")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetForcedColorsModeThemeOverrideResult`
    pub type SetForcedColorsModeThemeOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetGeolocationOverrideParameters`
    #[derive(Clone)]
    pub enum SetGeolocationOverrideParameters {
        Coordinates(SetGeolocationOverrideParametersCoordinates),
        Error(SetGeolocationOverrideParametersError),
    }

    impl crate::FromValue for SetGeolocationOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match (value.get("coordinates").is_some(), value.get("error").is_some()) {
                (true, false) => crate::FromValue::from_value(value).map(Self::Coordinates),
                (false, true) => crate::FromValue::from_value(value).map(Self::Error),
                _ => Err(crate::err("invalid SetGeolocationOverrideParameters")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetGeolocationOverrideParameters#coordinates`
    #[derive(Clone)]
    pub struct SetGeolocationOverrideParametersCoordinates {
        pub coordinates: crate::Nullable<GeolocationCoordinates>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetGeolocationOverrideParametersCoordinates {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                coordinates: crate::req_parse(map, "coordinates")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetGeolocationOverrideParameters#error`
    #[derive(Clone)]
    pub struct SetGeolocationOverrideParametersError {
        pub error: GeolocationPositionError,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetGeolocationOverrideParametersError {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                error: crate::req_parse(map, "error")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetGeolocationOverrideResult`
    pub type SetGeolocationOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetLocaleOverrideParameters`
    #[derive(Clone)]
    pub struct SetLocaleOverrideParameters {
        pub locale: crate::Nullable<String>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetLocaleOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                locale: crate::req_parse(map, "locale")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetLocaleOverrideResult`
    pub type SetLocaleOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetMediaFeaturesOverrideParameters`
    #[derive(Clone)]
    pub struct SetMediaFeaturesOverrideParameters {
        pub features: crate::Nullable<MediaFeatures>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetMediaFeaturesOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                features: crate::req_parse(map, "features")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetMediaFeaturesOverrideResult`
    pub type SetMediaFeaturesOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetNetworkConditionsParameters`
    #[derive(Clone)]
    pub struct SetNetworkConditionsParameters {
        pub network_conditions: crate::Nullable<NetworkConditions>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetNetworkConditionsParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                network_conditions: crate::req_parse(map, "networkConditions")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetNetworkConditionsResult`
    pub type SetNetworkConditionsResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetScreenOrientationOverrideParameters`
    #[derive(Clone)]
    pub struct SetScreenOrientationOverrideParameters {
        pub screen_orientation: crate::Nullable<ScreenOrientation>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetScreenOrientationOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                screen_orientation: crate::req_parse(map, "screenOrientation")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetScreenOrientationOverrideResult`
    pub type SetScreenOrientationOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetScriptingEnabledParameters`
    #[derive(Clone)]
    pub struct SetScriptingEnabledParameters {
        pub enabled: crate::Nullable<SetScriptingEnabledParametersEnabled>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetScriptingEnabledParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                enabled: crate::req_parse(map, "enabled")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetScriptingEnabledParameters#Enabled`
    #[derive(Clone)]
    pub enum SetScriptingEnabledParametersEnabled {
        False,
    }

    impl crate::FromValue for SetScriptingEnabledParametersEnabled {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.as_bool() == Some(false) {
                return Ok(Self::False);
            }
            Err(crate::err("invalid SetScriptingEnabledParametersEnabled"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetScriptingEnabledResult`
    pub type SetScriptingEnabledResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetTimezoneOverrideParameters`
    #[derive(Clone)]
    pub struct SetTimezoneOverrideParameters {
        pub timezone: crate::Nullable<String>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetTimezoneOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                timezone: crate::req_parse(map, "timezone")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetTimezoneOverrideResult`
    pub type SetTimezoneOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetTouchOverrideParameters`
    #[derive(Clone)]
    pub struct SetTouchOverrideParameters {
        pub max_touch_points: crate::Nullable<SetTouchOverrideParametersMaxTouchPoints>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetTouchOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                max_touch_points: crate::req_parse(map, "maxTouchPoints")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetTouchOverrideParameters#MaxTouchPoints`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct SetTouchOverrideParametersMaxTouchPoints(u64);

    impl SetTouchOverrideParametersMaxTouchPoints {
        pub const MIN: u64 = 1;
        pub const MAX: u64 = 9_007_199_254_740_991;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.clamp(Self::MIN, Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for SetTouchOverrideParametersMaxTouchPoints {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("SetTouchOverrideParametersMaxTouchPoints out of range"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetTouchOverrideResult`
    pub type SetTouchOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetUserAgentOverrideParameters`
    #[derive(Clone)]
    pub struct SetUserAgentOverrideParameters {
        pub user_agent: crate::Nullable<String>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetUserAgentOverrideParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                user_agent: crate::req_parse(map, "userAgent")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.SetUserAgentOverrideResult`
    pub type SetUserAgentOverrideResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setForcedColorsModeThemeOverride`
    #[derive(Clone, Copy)]
    pub struct SetForcedColorsModeThemeOverride;

    impl crate::Method for SetForcedColorsModeThemeOverride {
        const NAME: &'static str = "emulation.setForcedColorsModeThemeOverride";
        type Params = SetForcedColorsModeThemeOverrideParameters;
        type Result = SetForcedColorsModeThemeOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setGeolocationOverride`
    #[derive(Clone, Copy)]
    pub struct SetGeolocationOverride;

    impl crate::Method for SetGeolocationOverride {
        const NAME: &'static str = "emulation.setGeolocationOverride";
        type Params = SetGeolocationOverrideParameters;
        type Result = SetGeolocationOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setLocaleOverride`
    #[derive(Clone, Copy)]
    pub struct SetLocaleOverride;

    impl crate::Method for SetLocaleOverride {
        const NAME: &'static str = "emulation.setLocaleOverride";
        type Params = SetLocaleOverrideParameters;
        type Result = SetLocaleOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setMediaFeaturesOverride`
    #[derive(Clone, Copy)]
    pub struct SetMediaFeaturesOverride;

    impl crate::Method for SetMediaFeaturesOverride {
        const NAME: &'static str = "emulation.setMediaFeaturesOverride";
        type Params = SetMediaFeaturesOverrideParameters;
        type Result = SetMediaFeaturesOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setNetworkConditions`
    #[derive(Clone, Copy)]
    pub struct SetNetworkConditions;

    impl crate::Method for SetNetworkConditions {
        const NAME: &'static str = "emulation.setNetworkConditions";
        type Params = SetNetworkConditionsParameters;
        type Result = SetNetworkConditionsResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setScreenOrientationOverride`
    #[derive(Clone, Copy)]
    pub struct SetScreenOrientationOverride;

    impl crate::Method for SetScreenOrientationOverride {
        const NAME: &'static str = "emulation.setScreenOrientationOverride";
        type Params = SetScreenOrientationOverrideParameters;
        type Result = SetScreenOrientationOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setScriptingEnabled`
    #[derive(Clone, Copy)]
    pub struct SetScriptingEnabled;

    impl crate::Method for SetScriptingEnabled {
        const NAME: &'static str = "emulation.setScriptingEnabled";
        type Params = SetScriptingEnabledParameters;
        type Result = SetScriptingEnabledResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setTimezoneOverride`
    #[derive(Clone, Copy)]
    pub struct SetTimezoneOverride;

    impl crate::Method for SetTimezoneOverride {
        const NAME: &'static str = "emulation.setTimezoneOverride";
        type Params = SetTimezoneOverrideParameters;
        type Result = SetTimezoneOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setTouchOverride`
    #[derive(Clone, Copy)]
    pub struct SetTouchOverride;

    impl crate::Method for SetTouchOverride {
        const NAME: &'static str = "emulation.setTouchOverride";
        type Params = SetTouchOverrideParameters;
        type Result = SetTouchOverrideResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setUserAgentOverride`
    #[derive(Clone, Copy)]
    pub struct SetUserAgentOverride;

    impl crate::Method for SetUserAgentOverride {
        const NAME: &'static str = "emulation.setUserAgentOverride";
        type Params = SetUserAgentOverrideParameters;
        type Result = SetUserAgentOverrideResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setForcedColorsModeThemeOverride`
        SetForcedColorsModeThemeOverride(SetForcedColorsModeThemeOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setGeolocationOverride`
        SetGeolocationOverride(SetGeolocationOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setLocaleOverride`
        SetLocaleOverride(SetLocaleOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setMediaFeaturesOverride`
        SetMediaFeaturesOverride(SetMediaFeaturesOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setNetworkConditions`
        SetNetworkConditions(SetNetworkConditionsParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setScreenOrientationOverride`
        SetScreenOrientationOverride(SetScreenOrientationOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setScriptingEnabled`
        SetScriptingEnabled(SetScriptingEnabledParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setTimezoneOverride`
        SetTimezoneOverride(SetTimezoneOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setTouchOverride`
        SetTouchOverride(SetTouchOverrideParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-emulation> — `emulation.setUserAgentOverride`
        SetUserAgentOverride(SetUserAgentOverrideParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "emulation.setForcedColorsModeThemeOverride" => crate::FromValue::from_value(params).map(Self::SetForcedColorsModeThemeOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setGeolocationOverride" => crate::FromValue::from_value(params).map(Self::SetGeolocationOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setLocaleOverride" => crate::FromValue::from_value(params).map(Self::SetLocaleOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setMediaFeaturesOverride" => crate::FromValue::from_value(params).map(Self::SetMediaFeaturesOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setNetworkConditions" => crate::FromValue::from_value(params).map(Self::SetNetworkConditions).map_err(crate::CommandError::InvalidParams),
                "emulation.setScreenOrientationOverride" => crate::FromValue::from_value(params).map(Self::SetScreenOrientationOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setScriptingEnabled" => crate::FromValue::from_value(params).map(Self::SetScriptingEnabled).map_err(crate::CommandError::InvalidParams),
                "emulation.setTimezoneOverride" => crate::FromValue::from_value(params).map(Self::SetTimezoneOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setTouchOverride" => crate::FromValue::from_value(params).map(Self::SetTouchOverride).map_err(crate::CommandError::InvalidParams),
                "emulation.setUserAgentOverride" => crate::FromValue::from_value(params).map(Self::SetUserAgentOverride).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod input {
    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.ElementOrigin`
    #[derive(Clone)]
    pub struct ElementOrigin {
        pub r#type: ElementOriginType,
        pub element: crate::script::SharedReference,
    }

    impl crate::FromValue for ElementOrigin {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                element: crate::req_parse(map, "element")?,
            })
        }
    }

    impl crate::ToValue for ElementOrigin {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "element", &self.element);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.ElementOrigin#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ElementOriginType {
        Element,
    }

    impl ElementOriginType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Element => "element",
            }
        }
    }

    impl crate::FromValue for ElementOriginType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "element" => Ok(Self::Element),
                _ => Err(crate::err("invalid ElementOriginType")),
            }
        }
    }

    impl crate::ToValue for ElementOriginType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.FileDialogInfo`
    #[derive(Clone)]
    pub struct FileDialogInfo {
        pub context: crate::browsing_context::BrowsingContext,
        pub user_context: Option<crate::browser::UserContext>,
        pub element: Option<crate::script::SharedReference>,
        pub multiple: bool,
    }

    impl crate::ToValue for FileDialogInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "element", self.element.as_ref());
            crate::put_val(&mut map, "multiple", &self.multiple);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeyDownAction`
    #[derive(Clone)]
    pub struct KeyDownAction {
        pub r#type: KeyDownActionType,
        pub value: String,
    }

    impl crate::FromValue for KeyDownAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for KeyDownAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeyDownAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum KeyDownActionType {
        KeyDown,
    }

    impl KeyDownActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::KeyDown => "keyDown",
            }
        }
    }

    impl crate::FromValue for KeyDownActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "keyDown" => Ok(Self::KeyDown),
                _ => Err(crate::err("invalid KeyDownActionType")),
            }
        }
    }

    impl crate::ToValue for KeyDownActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeySourceAction`
    #[derive(Clone)]
    pub enum KeySourceAction {
        PauseAction(PauseAction),
        KeyDownAction(KeyDownAction),
        KeyUpAction(KeyUpAction),
    }

    impl crate::FromValue for KeySourceAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("pause") => crate::FromValue::from_value(value).map(Self::PauseAction),
                Some("keyDown") => crate::FromValue::from_value(value).map(Self::KeyDownAction),
                Some("keyUp") => crate::FromValue::from_value(value).map(Self::KeyUpAction),
                _ => Err(crate::err("invalid KeySourceAction")),
            }
        }
    }

    impl crate::ToValue for KeySourceAction {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::PauseAction(value) => crate::ToValue::to_value(value),
                Self::KeyDownAction(value) => crate::ToValue::to_value(value),
                Self::KeyUpAction(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeySourceActions`
    #[derive(Clone)]
    pub struct KeySourceActions {
        pub r#type: KeySourceActionsType,
        pub id: String,
        pub actions: Vec<KeySourceAction>,
    }

    impl crate::FromValue for KeySourceActions {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                id: crate::req_parse(map, "id")?,
                actions: crate::req_parse(map, "actions")?,
            })
        }
    }

    impl crate::ToValue for KeySourceActions {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "actions", &self.actions);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeySourceActions#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum KeySourceActionsType {
        Key,
    }

    impl KeySourceActionsType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Key => "key",
            }
        }
    }

    impl crate::FromValue for KeySourceActionsType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "key" => Ok(Self::Key),
                _ => Err(crate::err("invalid KeySourceActionsType")),
            }
        }
    }

    impl crate::ToValue for KeySourceActionsType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeyUpAction`
    #[derive(Clone)]
    pub struct KeyUpAction {
        pub r#type: KeyUpActionType,
        pub value: String,
    }

    impl crate::FromValue for KeyUpAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for KeyUpAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.KeyUpAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum KeyUpActionType {
        KeyUp,
    }

    impl KeyUpActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::KeyUp => "keyUp",
            }
        }
    }

    impl crate::FromValue for KeyUpActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "keyUp" => Ok(Self::KeyUp),
                _ => Err(crate::err("invalid KeyUpActionType")),
            }
        }
    }

    impl crate::ToValue for KeyUpActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.NoneSourceAction`
    pub type NoneSourceAction = PauseAction;

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.NoneSourceActions`
    #[derive(Clone)]
    pub struct NoneSourceActions {
        pub r#type: NoneSourceActionsType,
        pub id: String,
        pub actions: Vec<NoneSourceAction>,
    }

    impl crate::FromValue for NoneSourceActions {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                id: crate::req_parse(map, "id")?,
                actions: crate::req_parse(map, "actions")?,
            })
        }
    }

    impl crate::ToValue for NoneSourceActions {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "actions", &self.actions);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.NoneSourceActions#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NoneSourceActionsType {
        None,
    }

    impl NoneSourceActionsType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
            }
        }
    }

    impl crate::FromValue for NoneSourceActionsType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                _ => Err(crate::err("invalid NoneSourceActionsType")),
            }
        }
    }

    impl crate::ToValue for NoneSourceActionsType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.Origin`
    #[derive(Clone)]
    pub enum Origin {
        Viewport,
        Pointer,
        ElementOrigin(ElementOrigin),
    }

    impl crate::FromValue for Origin {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.as_str() == Some("viewport") {
                return Ok(Self::Viewport);
            }
            if value.as_str() == Some("pointer") {
                return Ok(Self::Pointer);
            }
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("element") => crate::FromValue::from_value(value).map(Self::ElementOrigin),
                _ => Err(crate::err("invalid Origin")),
            }
        }
    }

    impl crate::ToValue for Origin {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::Viewport => crate::str_value("viewport"),
                Self::Pointer => crate::str_value("pointer"),
                Self::ElementOrigin(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PauseAction`
    #[derive(Clone)]
    pub struct PauseAction {
        pub r#type: PauseActionType,
        pub duration: Option<crate::JsUint>,
    }

    impl crate::FromValue for PauseAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                duration: crate::opt_parse(map, "duration")?,
            })
        }
    }

    impl crate::ToValue for PauseAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "duration", self.duration.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PauseAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PauseActionType {
        Pause,
    }

    impl PauseActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Pause => "pause",
            }
        }
    }

    impl crate::FromValue for PauseActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pause" => Ok(Self::Pause),
                _ => Err(crate::err("invalid PauseActionType")),
            }
        }
    }

    impl crate::ToValue for PauseActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PerformActionsParameters`
    #[derive(Clone)]
    pub struct PerformActionsParameters {
        pub context: crate::browsing_context::BrowsingContext,
        pub actions: Vec<SourceActions>,
    }

    impl crate::FromValue for PerformActionsParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                actions: crate::req_parse(map, "actions")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PerformActionsResult`
    pub type PerformActionsResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction`
    #[derive(Clone)]
    pub struct PointerDownAction {
        pub r#type: PointerDownActionType,
        pub button: crate::JsUint,
        pub width: Option<crate::JsUint>,
        pub height: Option<crate::JsUint>,
        pub pressure: Option<PointerDownActionPressure>,
        pub tangential_pressure: Option<PointerDownActionTangentialPressure>,
        pub twist: Option<PointerDownActionTwist>,
        pub altitude_angle: Option<PointerDownActionAltitudeAngle>,
        pub azimuth_angle: Option<PointerDownActionAzimuthAngle>,
    }

    impl crate::FromValue for PointerDownAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                button: crate::req_parse(map, "button")?,
                width: crate::opt_parse(map, "width")?,
                height: crate::opt_parse(map, "height")?,
                pressure: crate::opt_parse(map, "pressure")?,
                tangential_pressure: crate::opt_parse(map, "tangentialPressure")?,
                twist: crate::opt_parse(map, "twist")?,
                altitude_angle: crate::opt_parse(map, "altitudeAngle")?,
                azimuth_angle: crate::opt_parse(map, "azimuthAngle")?,
            })
        }
    }

    impl crate::ToValue for PointerDownAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "button", &self.button);
            crate::put_opt(&mut map, "width", self.width.as_ref());
            crate::put_opt(&mut map, "height", self.height.as_ref());
            crate::put_opt(&mut map, "pressure", self.pressure.as_ref());
            crate::put_opt(&mut map, "tangentialPressure", self.tangential_pressure.as_ref());
            crate::put_opt(&mut map, "twist", self.twist.as_ref());
            crate::put_opt(&mut map, "altitudeAngle", self.altitude_angle.as_ref());
            crate::put_opt(&mut map, "azimuthAngle", self.azimuth_angle.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction#AltitudeAngle`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerDownActionAltitudeAngle(f64);

    impl PointerDownActionAltitudeAngle {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = core::f64::consts::FRAC_PI_2;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerDownActionAltitudeAngle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerDownActionAltitudeAngle out of range"))
        }
    }

    impl crate::ToValue for PointerDownActionAltitudeAngle {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction#AzimuthAngle`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerDownActionAzimuthAngle(f64);

    impl PointerDownActionAzimuthAngle {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = core::f64::consts::TAU;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerDownActionAzimuthAngle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerDownActionAzimuthAngle out of range"))
        }
    }

    impl crate::ToValue for PointerDownActionAzimuthAngle {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction#Pressure`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerDownActionPressure(f64);

    impl PointerDownActionPressure {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = 1.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerDownActionPressure {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerDownActionPressure out of range"))
        }
    }

    impl crate::ToValue for PointerDownActionPressure {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction#TangentialPressure`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerDownActionTangentialPressure(f64);

    impl PointerDownActionTangentialPressure {
        pub const MIN: f64 = -1.0;
        pub const MAX: f64 = 1.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerDownActionTangentialPressure {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerDownActionTangentialPressure out of range"))
        }
    }

    impl crate::ToValue for PointerDownActionTangentialPressure {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction#Twist`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct PointerDownActionTwist(u64);

    impl PointerDownActionTwist {
        pub const MIN: u64 = 0;
        pub const MAX: u64 = 359;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if value <= Self::MAX {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.min(Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for PointerDownActionTwist {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("PointerDownActionTwist out of range"))
        }
    }

    impl crate::ToValue for PointerDownActionTwist {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerDownAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PointerDownActionType {
        PointerDown,
    }

    impl PointerDownActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::PointerDown => "pointerDown",
            }
        }
    }

    impl crate::FromValue for PointerDownActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pointerDown" => Ok(Self::PointerDown),
                _ => Err(crate::err("invalid PointerDownActionType")),
            }
        }
    }

    impl crate::ToValue for PointerDownActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction`
    #[derive(Clone)]
    pub struct PointerMoveAction {
        pub r#type: PointerMoveActionType,
        pub x: f64,
        pub y: f64,
        pub duration: Option<crate::JsUint>,
        pub origin: Option<Origin>,
        pub width: Option<crate::JsUint>,
        pub height: Option<crate::JsUint>,
        pub pressure: Option<PointerMoveActionPressure>,
        pub tangential_pressure: Option<PointerMoveActionTangentialPressure>,
        pub twist: Option<PointerMoveActionTwist>,
        pub altitude_angle: Option<PointerMoveActionAltitudeAngle>,
        pub azimuth_angle: Option<PointerMoveActionAzimuthAngle>,
    }

    impl crate::FromValue for PointerMoveAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                duration: crate::opt_parse(map, "duration")?,
                origin: crate::opt_parse(map, "origin")?,
                width: crate::opt_parse(map, "width")?,
                height: crate::opt_parse(map, "height")?,
                pressure: crate::opt_parse(map, "pressure")?,
                tangential_pressure: crate::opt_parse(map, "tangentialPressure")?,
                twist: crate::opt_parse(map, "twist")?,
                altitude_angle: crate::opt_parse(map, "altitudeAngle")?,
                azimuth_angle: crate::opt_parse(map, "azimuthAngle")?,
            })
        }
    }

    impl crate::ToValue for PointerMoveAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "x", &self.x);
            crate::put_val(&mut map, "y", &self.y);
            crate::put_opt(&mut map, "duration", self.duration.as_ref());
            crate::put_opt(&mut map, "origin", self.origin.as_ref());
            crate::put_opt(&mut map, "width", self.width.as_ref());
            crate::put_opt(&mut map, "height", self.height.as_ref());
            crate::put_opt(&mut map, "pressure", self.pressure.as_ref());
            crate::put_opt(&mut map, "tangentialPressure", self.tangential_pressure.as_ref());
            crate::put_opt(&mut map, "twist", self.twist.as_ref());
            crate::put_opt(&mut map, "altitudeAngle", self.altitude_angle.as_ref());
            crate::put_opt(&mut map, "azimuthAngle", self.azimuth_angle.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction#AltitudeAngle`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerMoveActionAltitudeAngle(f64);

    impl PointerMoveActionAltitudeAngle {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = core::f64::consts::FRAC_PI_2;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerMoveActionAltitudeAngle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerMoveActionAltitudeAngle out of range"))
        }
    }

    impl crate::ToValue for PointerMoveActionAltitudeAngle {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction#AzimuthAngle`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerMoveActionAzimuthAngle(f64);

    impl PointerMoveActionAzimuthAngle {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = core::f64::consts::TAU;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerMoveActionAzimuthAngle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerMoveActionAzimuthAngle out of range"))
        }
    }

    impl crate::ToValue for PointerMoveActionAzimuthAngle {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction#Pressure`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerMoveActionPressure(f64);

    impl PointerMoveActionPressure {
        pub const MIN: f64 = 0.0;
        pub const MAX: f64 = 1.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerMoveActionPressure {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerMoveActionPressure out of range"))
        }
    }

    impl crate::ToValue for PointerMoveActionPressure {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction#TangentialPressure`
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PointerMoveActionTangentialPressure(f64);

    impl PointerMoveActionTangentialPressure {
        pub const MIN: f64 = -1.0;
        pub const MAX: f64 = 1.0;

        #[must_use]
        pub fn new(value: f64) -> Option<Self> {
            if (Self::MIN..=Self::MAX).contains(&value) {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn get(self) -> f64 {
            self.0
        }
    }

    impl crate::FromValue for PointerMoveActionTangentialPressure {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_f64(value)?;
            Self::new(value).ok_or_else(|| crate::err("PointerMoveActionTangentialPressure out of range"))
        }
    }

    impl crate::ToValue for PointerMoveActionTangentialPressure {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction#Twist`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct PointerMoveActionTwist(u64);

    impl PointerMoveActionTwist {
        pub const MIN: u64 = 0;
        pub const MAX: u64 = 359;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if value <= Self::MAX {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.min(Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for PointerMoveActionTwist {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("PointerMoveActionTwist out of range"))
        }
    }

    impl crate::ToValue for PointerMoveActionTwist {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerMoveAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PointerMoveActionType {
        PointerMove,
    }

    impl PointerMoveActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::PointerMove => "pointerMove",
            }
        }
    }

    impl crate::FromValue for PointerMoveActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pointerMove" => Ok(Self::PointerMove),
                _ => Err(crate::err("invalid PointerMoveActionType")),
            }
        }
    }

    impl crate::ToValue for PointerMoveActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerParameters`
    #[derive(Clone, Default)]
    pub struct PointerParameters {
        pub pointer_type: Option<PointerType>,
    }

    impl crate::FromValue for PointerParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                pointer_type: crate::opt_parse(map, "pointerType")?,
            })
        }
    }

    impl crate::ToValue for PointerParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "pointerType", self.pointer_type.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerSourceAction`
    #[derive(Clone)]
    pub enum PointerSourceAction {
        PauseAction(PauseAction),
        PointerDownAction(PointerDownAction),
        PointerUpAction(PointerUpAction),
        PointerMoveAction(PointerMoveAction),
    }

    impl crate::FromValue for PointerSourceAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("pause") => crate::FromValue::from_value(value).map(Self::PauseAction),
                Some("pointerDown") => crate::FromValue::from_value(value).map(Self::PointerDownAction),
                Some("pointerUp") => crate::FromValue::from_value(value).map(Self::PointerUpAction),
                Some("pointerMove") => crate::FromValue::from_value(value).map(Self::PointerMoveAction),
                _ => Err(crate::err("invalid PointerSourceAction")),
            }
        }
    }

    impl crate::ToValue for PointerSourceAction {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::PauseAction(value) => crate::ToValue::to_value(value),
                Self::PointerDownAction(value) => crate::ToValue::to_value(value),
                Self::PointerUpAction(value) => crate::ToValue::to_value(value),
                Self::PointerMoveAction(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerSourceActions`
    #[derive(Clone)]
    pub struct PointerSourceActions {
        pub r#type: PointerSourceActionsType,
        pub id: String,
        pub parameters: Option<PointerParameters>,
        pub actions: Vec<PointerSourceAction>,
    }

    impl crate::FromValue for PointerSourceActions {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                id: crate::req_parse(map, "id")?,
                parameters: crate::opt_parse(map, "parameters")?,
                actions: crate::req_parse(map, "actions")?,
            })
        }
    }

    impl crate::ToValue for PointerSourceActions {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "id", &self.id);
            crate::put_opt(&mut map, "parameters", self.parameters.as_ref());
            crate::put_val(&mut map, "actions", &self.actions);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerSourceActions#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PointerSourceActionsType {
        Pointer,
    }

    impl PointerSourceActionsType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Pointer => "pointer",
            }
        }
    }

    impl crate::FromValue for PointerSourceActionsType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pointer" => Ok(Self::Pointer),
                _ => Err(crate::err("invalid PointerSourceActionsType")),
            }
        }
    }

    impl crate::ToValue for PointerSourceActionsType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PointerType {
        Mouse,
        Pen,
        Touch,
    }

    impl PointerType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Mouse => "mouse",
                Self::Pen => "pen",
                Self::Touch => "touch",
            }
        }
    }

    impl crate::FromValue for PointerType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "mouse" => Ok(Self::Mouse),
                "pen" => Ok(Self::Pen),
                "touch" => Ok(Self::Touch),
                _ => Err(crate::err("invalid PointerType")),
            }
        }
    }

    impl crate::ToValue for PointerType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerUpAction`
    #[derive(Clone)]
    pub struct PointerUpAction {
        pub r#type: PointerUpActionType,
        pub button: crate::JsUint,
    }

    impl crate::FromValue for PointerUpAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                button: crate::req_parse(map, "button")?,
            })
        }
    }

    impl crate::ToValue for PointerUpAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "button", &self.button);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.PointerUpAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PointerUpActionType {
        PointerUp,
    }

    impl PointerUpActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::PointerUp => "pointerUp",
            }
        }
    }

    impl crate::FromValue for PointerUpActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pointerUp" => Ok(Self::PointerUp),
                _ => Err(crate::err("invalid PointerUpActionType")),
            }
        }
    }

    impl crate::ToValue for PointerUpActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.ReleaseActionsParameters`
    #[derive(Clone)]
    pub struct ReleaseActionsParameters {
        pub context: crate::browsing_context::BrowsingContext,
    }

    impl crate::FromValue for ReleaseActionsParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.ReleaseActionsResult`
    pub type ReleaseActionsResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.SetFilesParameters`
    #[derive(Clone)]
    pub struct SetFilesParameters {
        pub context: crate::browsing_context::BrowsingContext,
        pub element: crate::script::SharedReference,
        pub files: Vec<String>,
    }

    impl crate::FromValue for SetFilesParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                element: crate::req_parse(map, "element")?,
                files: crate::req_parse(map, "files")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.SetFilesResult`
    pub type SetFilesResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.SourceActions`
    #[derive(Clone)]
    pub enum SourceActions {
        NoneSourceActions(NoneSourceActions),
        KeySourceActions(KeySourceActions),
        PointerSourceActions(PointerSourceActions),
        WheelSourceActions(WheelSourceActions),
    }

    impl crate::FromValue for SourceActions {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("none") => crate::FromValue::from_value(value).map(Self::NoneSourceActions),
                Some("key") => crate::FromValue::from_value(value).map(Self::KeySourceActions),
                Some("pointer") => crate::FromValue::from_value(value).map(Self::PointerSourceActions),
                Some("wheel") => crate::FromValue::from_value(value).map(Self::WheelSourceActions),
                _ => Err(crate::err("invalid SourceActions")),
            }
        }
    }

    impl crate::ToValue for SourceActions {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::NoneSourceActions(value) => crate::ToValue::to_value(value),
                Self::KeySourceActions(value) => crate::ToValue::to_value(value),
                Self::PointerSourceActions(value) => crate::ToValue::to_value(value),
                Self::WheelSourceActions(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.WheelScrollAction`
    #[derive(Clone)]
    pub struct WheelScrollAction {
        pub r#type: WheelScrollActionType,
        pub x: crate::JsInt,
        pub y: crate::JsInt,
        pub delta_x: crate::JsInt,
        pub delta_y: crate::JsInt,
        pub duration: Option<crate::JsUint>,
        pub origin: Option<Origin>,
    }

    impl crate::FromValue for WheelScrollAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                x: crate::req_parse(map, "x")?,
                y: crate::req_parse(map, "y")?,
                delta_x: crate::req_parse(map, "deltaX")?,
                delta_y: crate::req_parse(map, "deltaY")?,
                duration: crate::opt_parse(map, "duration")?,
                origin: crate::opt_parse(map, "origin")?,
            })
        }
    }

    impl crate::ToValue for WheelScrollAction {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "x", &self.x);
            crate::put_val(&mut map, "y", &self.y);
            crate::put_val(&mut map, "deltaX", &self.delta_x);
            crate::put_val(&mut map, "deltaY", &self.delta_y);
            crate::put_opt(&mut map, "duration", self.duration.as_ref());
            crate::put_opt(&mut map, "origin", self.origin.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.WheelScrollAction#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WheelScrollActionType {
        Scroll,
    }

    impl WheelScrollActionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Scroll => "scroll",
            }
        }
    }

    impl crate::FromValue for WheelScrollActionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "scroll" => Ok(Self::Scroll),
                _ => Err(crate::err("invalid WheelScrollActionType")),
            }
        }
    }

    impl crate::ToValue for WheelScrollActionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.WheelSourceAction`
    #[derive(Clone)]
    pub enum WheelSourceAction {
        PauseAction(PauseAction),
        WheelScrollAction(WheelScrollAction),
    }

    impl crate::FromValue for WheelSourceAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("pause") => crate::FromValue::from_value(value).map(Self::PauseAction),
                Some("scroll") => crate::FromValue::from_value(value).map(Self::WheelScrollAction),
                _ => Err(crate::err("invalid WheelSourceAction")),
            }
        }
    }

    impl crate::ToValue for WheelSourceAction {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::PauseAction(value) => crate::ToValue::to_value(value),
                Self::WheelScrollAction(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.WheelSourceActions`
    #[derive(Clone)]
    pub struct WheelSourceActions {
        pub r#type: WheelSourceActionsType,
        pub id: String,
        pub actions: Vec<WheelSourceAction>,
    }

    impl crate::FromValue for WheelSourceActions {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                id: crate::req_parse(map, "id")?,
                actions: crate::req_parse(map, "actions")?,
            })
        }
    }

    impl crate::ToValue for WheelSourceActions {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "actions", &self.actions);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.WheelSourceActions#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WheelSourceActionsType {
        Wheel,
    }

    impl WheelSourceActionsType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Wheel => "wheel",
            }
        }
    }

    impl crate::FromValue for WheelSourceActionsType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "wheel" => Ok(Self::Wheel),
                _ => Err(crate::err("invalid WheelSourceActionsType")),
            }
        }
    }

    impl crate::ToValue for WheelSourceActionsType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.performActions`
    #[derive(Clone, Copy)]
    pub struct PerformActions;

    impl crate::Method for PerformActions {
        const NAME: &'static str = "input.performActions";
        type Params = PerformActionsParameters;
        type Result = PerformActionsResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.releaseActions`
    #[derive(Clone, Copy)]
    pub struct ReleaseActions;

    impl crate::Method for ReleaseActions {
        const NAME: &'static str = "input.releaseActions";
        type Params = ReleaseActionsParameters;
        type Result = ReleaseActionsResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.setFiles`
    #[derive(Clone, Copy)]
    pub struct SetFiles;

    impl crate::Method for SetFiles {
        const NAME: &'static str = "input.setFiles";
        type Params = SetFilesParameters;
        type Result = SetFilesResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.fileDialogOpened`
    #[derive(Clone, Copy)]
    pub struct FileDialogOpened;

    impl crate::EventMethod for FileDialogOpened {
        const METHOD: &'static str = "input.fileDialogOpened";
        type Params = FileDialogInfo;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.performActions`
        PerformActions(PerformActionsParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.releaseActions`
        ReleaseActions(ReleaseActionsParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-input> — `input.setFiles`
        SetFiles(SetFilesParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "input.performActions" => crate::FromValue::from_value(params).map(Self::PerformActions).map_err(crate::CommandError::InvalidParams),
                "input.releaseActions" => crate::FromValue::from_value(params).map(Self::ReleaseActions).map_err(crate::CommandError::InvalidParams),
                "input.setFiles" => crate::FromValue::from_value(params).map(Self::SetFiles).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod log {
    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.ConsoleLogEntry`
    #[derive(Clone)]
    pub struct ConsoleLogEntry {
        pub level: Level,
        pub source: crate::script::Source,
        pub text: crate::Nullable<String>,
        pub timestamp: crate::JsUint,
        pub stack_trace: Option<crate::script::StackTrace>,
        pub r#type: ConsoleLogEntryType,
        pub method: String,
        pub args: Vec<crate::script::RemoteValue>,
    }

    impl crate::ToValue for ConsoleLogEntry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "level", &self.level);
            crate::put_val(&mut map, "source", &self.source);
            crate::put_val(&mut map, "text", &self.text);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "stackTrace", self.stack_trace.as_ref());
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "method", &self.method);
            crate::put_val(&mut map, "args", &self.args);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.ConsoleLogEntry#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ConsoleLogEntryType {
        Console,
    }

    impl ConsoleLogEntryType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Console => "console",
            }
        }
    }

    impl crate::ToValue for ConsoleLogEntryType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.Entry`
    #[derive(Clone)]
    pub enum Entry {
        GenericLogEntry(GenericLogEntry),
        ConsoleLogEntry(ConsoleLogEntry),
        JavascriptLogEntry(JavascriptLogEntry),
    }

    impl crate::ToValue for Entry {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::GenericLogEntry(value) => crate::ToValue::to_value(value),
                Self::ConsoleLogEntry(value) => crate::ToValue::to_value(value),
                Self::JavascriptLogEntry(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.GenericLogEntry`
    #[derive(Clone)]
    pub struct GenericLogEntry {
        pub level: Level,
        pub source: crate::script::Source,
        pub text: crate::Nullable<String>,
        pub timestamp: crate::JsUint,
        pub stack_trace: Option<crate::script::StackTrace>,
        pub r#type: String,
    }

    impl crate::ToValue for GenericLogEntry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "level", &self.level);
            crate::put_val(&mut map, "source", &self.source);
            crate::put_val(&mut map, "text", &self.text);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "stackTrace", self.stack_trace.as_ref());
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.JavascriptLogEntry`
    #[derive(Clone)]
    pub struct JavascriptLogEntry {
        pub level: Level,
        pub source: crate::script::Source,
        pub text: crate::Nullable<String>,
        pub timestamp: crate::JsUint,
        pub stack_trace: Option<crate::script::StackTrace>,
        pub r#type: JavascriptLogEntryType,
    }

    impl crate::ToValue for JavascriptLogEntry {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "level", &self.level);
            crate::put_val(&mut map, "source", &self.source);
            crate::put_val(&mut map, "text", &self.text);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "stackTrace", self.stack_trace.as_ref());
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.JavascriptLogEntry#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum JavascriptLogEntryType {
        Javascript,
    }

    impl JavascriptLogEntryType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Javascript => "javascript",
            }
        }
    }

    impl crate::ToValue for JavascriptLogEntryType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.Level`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum Level {
        Debug,
        Info,
        Warn,
        Error,
    }

    impl Level {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Debug => "debug",
                Self::Info => "info",
                Self::Warn => "warn",
                Self::Error => "error",
            }
        }
    }

    impl crate::ToValue for Level {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-log> — `log.entryAdded`
    #[derive(Clone, Copy)]
    pub struct EntryAdded;

    impl crate::EventMethod for EntryAdded {
        const METHOD: &'static str = "log.entryAdded";
        type Params = Entry;
    }
}

#[rustfmt::skip]
pub mod network {
    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AddDataCollectorParameters`
    #[derive(Clone)]
    pub struct AddDataCollectorParameters {
        pub data_types: crate::NonEmpty<DataType>,
        pub max_encoded_data_size: crate::JsUint,
        pub collector_type: Option<CollectorType>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for AddDataCollectorParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                data_types: crate::req_parse(map, "dataTypes")?,
                max_encoded_data_size: crate::req_parse(map, "maxEncodedDataSize")?,
                collector_type: crate::opt_parse(map, "collectorType")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AddDataCollectorResult`
    #[derive(Clone)]
    pub struct AddDataCollectorResult {
        pub collector: Collector,
    }

    impl crate::ToValue for AddDataCollectorResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "collector", &self.collector);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AddInterceptParameters`
    #[derive(Clone)]
    pub struct AddInterceptParameters {
        pub phases: crate::NonEmpty<InterceptPhase>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub url_patterns: Option<Vec<UrlPattern>>,
    }

    impl crate::FromValue for AddInterceptParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                phases: crate::req_parse(map, "phases")?,
                contexts: crate::opt_parse(map, "contexts")?,
                url_patterns: crate::opt_parse(map, "urlPatterns")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AddInterceptResult`
    #[derive(Clone)]
    pub struct AddInterceptResult {
        pub intercept: Intercept,
    }

    impl crate::ToValue for AddInterceptResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "intercept", &self.intercept);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AuthChallenge`
    #[derive(Clone)]
    pub struct AuthChallenge {
        pub scheme: String,
        pub realm: String,
    }

    impl crate::ToValue for AuthChallenge {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "scheme", &self.scheme);
            crate::put_val(&mut map, "realm", &self.realm);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AuthCredentials`
    #[derive(Clone)]
    pub struct AuthCredentials {
        pub r#type: AuthCredentialsType,
        pub username: String,
        pub password: String,
    }

    impl crate::FromValue for AuthCredentials {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                username: crate::req_parse(map, "username")?,
                password: crate::req_parse(map, "password")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AuthCredentials#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AuthCredentialsType {
        Password,
    }

    impl AuthCredentialsType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Password => "password",
            }
        }
    }

    impl crate::FromValue for AuthCredentialsType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "password" => Ok(Self::Password),
                _ => Err(crate::err("invalid AuthCredentialsType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.AuthRequiredParameters`
    #[derive(Clone)]
    pub struct AuthRequiredParameters {
        pub context: crate::Nullable<crate::browsing_context::BrowsingContext>,
        pub is_blocked: bool,
        pub navigation: crate::Nullable<crate::browsing_context::Navigation>,
        pub redirect_count: crate::JsUint,
        pub request: RequestData,
        pub timestamp: crate::JsUint,
        pub user_context: Option<crate::Nullable<crate::browser::UserContext>>,
        pub intercepts: Option<crate::NonEmpty<Intercept>>,
        pub response: ResponseData,
    }

    impl crate::ToValue for AuthRequiredParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "isBlocked", &self.is_blocked);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "redirectCount", &self.redirect_count);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "intercepts", self.intercepts.as_ref());
            crate::put_val(&mut map, "response", &self.response);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Base64Value`
    #[derive(Clone)]
    pub struct Base64Value {
        pub r#type: Base64ValueType,
        pub value: String,
    }

    impl crate::FromValue for Base64Value {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for Base64Value {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Base64Value#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum Base64ValueType {
        Base64,
    }

    impl Base64ValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Base64 => "base64",
            }
        }
    }

    impl crate::FromValue for Base64ValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "base64" => Ok(Self::Base64),
                _ => Err(crate::err("invalid Base64ValueType")),
            }
        }
    }

    impl crate::ToValue for Base64ValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.BeforeRequestSentParameters`
    #[derive(Clone)]
    pub struct BeforeRequestSentParameters {
        pub context: crate::Nullable<crate::browsing_context::BrowsingContext>,
        pub is_blocked: bool,
        pub navigation: crate::Nullable<crate::browsing_context::Navigation>,
        pub redirect_count: crate::JsUint,
        pub request: RequestData,
        pub timestamp: crate::JsUint,
        pub user_context: Option<crate::Nullable<crate::browser::UserContext>>,
        pub intercepts: Option<crate::NonEmpty<Intercept>>,
        pub initiator: Option<Initiator>,
    }

    impl crate::ToValue for BeforeRequestSentParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "isBlocked", &self.is_blocked);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "redirectCount", &self.redirect_count);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "intercepts", self.intercepts.as_ref());
            crate::put_opt(&mut map, "initiator", self.initiator.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.BytesValue`
    #[derive(Clone)]
    pub enum BytesValue {
        StringValue(StringValue),
        Base64Value(Base64Value),
    }

    impl crate::FromValue for BytesValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("string") => crate::FromValue::from_value(value).map(Self::StringValue),
                Some("base64") => crate::FromValue::from_value(value).map(Self::Base64Value),
                _ => Err(crate::err("invalid BytesValue")),
            }
        }
    }

    impl crate::ToValue for BytesValue {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::StringValue(value) => crate::ToValue::to_value(value),
                Self::Base64Value(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Collector`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Collector(pub String);

    impl crate::FromValue for Collector {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Collector {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.CollectorType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum CollectorType {
        Blob,
    }

    impl CollectorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Blob => "blob",
            }
        }
    }

    impl crate::FromValue for CollectorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "blob" => Ok(Self::Blob),
                _ => Err(crate::err("invalid CollectorType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueRequestParameters`
    #[derive(Clone)]
    pub struct ContinueRequestParameters {
        pub request: Request,
        pub body: Option<BytesValue>,
        pub cookies: Option<Vec<CookieHeader>>,
        pub headers: Option<Vec<Header>>,
        pub method: Option<String>,
        pub url: Option<String>,
    }

    impl crate::FromValue for ContinueRequestParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request: crate::req_parse(map, "request")?,
                body: crate::opt_parse(map, "body")?,
                cookies: crate::opt_parse(map, "cookies")?,
                headers: crate::opt_parse(map, "headers")?,
                method: crate::opt_parse(map, "method")?,
                url: crate::opt_parse(map, "url")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueRequestResult`
    pub type ContinueRequestResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueResponseParameters`
    #[derive(Clone)]
    pub struct ContinueResponseParameters {
        pub request: Request,
        pub cookies: Option<Vec<SetCookieHeader>>,
        pub credentials: Option<AuthCredentials>,
        pub headers: Option<Vec<Header>>,
        pub reason_phrase: Option<String>,
        pub status_code: Option<crate::JsUint>,
    }

    impl crate::FromValue for ContinueResponseParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request: crate::req_parse(map, "request")?,
                cookies: crate::opt_parse(map, "cookies")?,
                credentials: crate::opt_parse(map, "credentials")?,
                headers: crate::opt_parse(map, "headers")?,
                reason_phrase: crate::opt_parse(map, "reasonPhrase")?,
                status_code: crate::opt_parse(map, "statusCode")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueResponseResult`
    pub type ContinueResponseResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueWithAuthParameters`
    #[derive(Clone)]
    pub enum ContinueWithAuthParameters {
        Credentials(ContinueWithAuthParametersCredentials),
        Variant2(ContinueWithAuthParametersVariant2),
    }

    impl crate::FromValue for ContinueWithAuthParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("action").and_then(serde_json::Value::as_str) {
                Some("provideCredentials") => crate::FromValue::from_value(value).map(Self::Credentials),
                Some("default" | "cancel") => crate::FromValue::from_value(value).map(Self::Variant2),
                _ => Err(crate::err("invalid ContinueWithAuthParameters")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueWithAuthParameters#credentials`
    #[derive(Clone)]
    pub struct ContinueWithAuthParametersCredentials {
        pub request: Request,
        pub action: ContinueWithAuthParametersCredentialsAction,
        pub credentials: AuthCredentials,
    }

    impl crate::FromValue for ContinueWithAuthParametersCredentials {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request: crate::req_parse(map, "request")?,
                action: crate::req_parse(map, "action")?,
                credentials: crate::req_parse(map, "credentials")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueWithAuthParameters#credentialsAction`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ContinueWithAuthParametersCredentialsAction {
        ProvideCredentials,
    }

    impl ContinueWithAuthParametersCredentialsAction {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ProvideCredentials => "provideCredentials",
            }
        }
    }

    impl crate::FromValue for ContinueWithAuthParametersCredentialsAction {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "provideCredentials" => Ok(Self::ProvideCredentials),
                _ => Err(crate::err("invalid ContinueWithAuthParametersCredentialsAction")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueWithAuthParameters#variant2`
    #[derive(Clone)]
    pub struct ContinueWithAuthParametersVariant2 {
        pub request: Request,
        pub action: ContinueWithAuthParametersVariant2Action,
    }

    impl crate::FromValue for ContinueWithAuthParametersVariant2 {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request: crate::req_parse(map, "request")?,
                action: crate::req_parse(map, "action")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueWithAuthParameters#variant2Action`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ContinueWithAuthParametersVariant2Action {
        Default,
        Cancel,
    }

    impl ContinueWithAuthParametersVariant2Action {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Default => "default",
                Self::Cancel => "cancel",
            }
        }
    }

    impl crate::FromValue for ContinueWithAuthParametersVariant2Action {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "default" => Ok(Self::Default),
                "cancel" => Ok(Self::Cancel),
                _ => Err(crate::err("invalid ContinueWithAuthParametersVariant2Action")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ContinueWithAuthResult`
    pub type ContinueWithAuthResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Cookie`
    #[derive(Clone)]
    pub struct Cookie {
        pub name: String,
        pub value: BytesValue,
        pub domain: String,
        pub path: String,
        pub size: crate::JsUint,
        pub http_only: bool,
        pub secure: bool,
        pub same_site: SameSite,
        pub expiry: Option<crate::JsUint>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::ToValue for Cookie {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "value", &self.value);
            crate::put_val(&mut map, "domain", &self.domain);
            crate::put_val(&mut map, "path", &self.path);
            crate::put_val(&mut map, "size", &self.size);
            crate::put_val(&mut map, "httpOnly", &self.http_only);
            crate::put_val(&mut map, "secure", &self.secure);
            crate::put_val(&mut map, "sameSite", &self.same_site);
            crate::put_opt(&mut map, "expiry", self.expiry.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.CookieHeader`
    #[derive(Clone)]
    pub struct CookieHeader {
        pub name: String,
        pub value: BytesValue,
    }

    impl crate::FromValue for CookieHeader {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.DataType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DataType {
        Request,
        Response,
    }

    impl DataType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Request => "request",
                Self::Response => "response",
            }
        }
    }

    impl crate::FromValue for DataType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "request" => Ok(Self::Request),
                "response" => Ok(Self::Response),
                _ => Err(crate::err("invalid DataType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.DisownDataParameters`
    #[derive(Clone)]
    pub struct DisownDataParameters {
        pub data_type: DataType,
        pub collector: Collector,
        pub request: Request,
    }

    impl crate::FromValue for DisownDataParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                data_type: crate::req_parse(map, "dataType")?,
                collector: crate::req_parse(map, "collector")?,
                request: crate::req_parse(map, "request")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.DisownDataResult`
    pub type DisownDataResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.FailRequestParameters`
    #[derive(Clone)]
    pub struct FailRequestParameters {
        pub request: Request,
    }

    impl crate::FromValue for FailRequestParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request: crate::req_parse(map, "request")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.FailRequestResult`
    pub type FailRequestResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.FetchErrorParameters`
    #[derive(Clone)]
    pub struct FetchErrorParameters {
        pub context: crate::Nullable<crate::browsing_context::BrowsingContext>,
        pub is_blocked: bool,
        pub navigation: crate::Nullable<crate::browsing_context::Navigation>,
        pub redirect_count: crate::JsUint,
        pub request: RequestData,
        pub timestamp: crate::JsUint,
        pub user_context: Option<crate::Nullable<crate::browser::UserContext>>,
        pub intercepts: Option<crate::NonEmpty<Intercept>>,
        pub error_text: String,
    }

    impl crate::ToValue for FetchErrorParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "isBlocked", &self.is_blocked);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "redirectCount", &self.redirect_count);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "intercepts", self.intercepts.as_ref());
            crate::put_val(&mut map, "errorText", &self.error_text);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.FetchTimingInfo`
    #[derive(Clone)]
    pub struct FetchTimingInfo {
        pub time_origin: f64,
        pub request_time: f64,
        pub redirect_start: f64,
        pub redirect_end: f64,
        pub fetch_start: f64,
        pub dns_start: f64,
        pub dns_end: f64,
        pub connect_start: f64,
        pub connect_end: f64,
        pub tls_start: f64,
        pub request_start: f64,
        pub response_start: f64,
        pub response_end: f64,
    }

    impl crate::ToValue for FetchTimingInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "timeOrigin", &self.time_origin);
            crate::put_val(&mut map, "requestTime", &self.request_time);
            crate::put_val(&mut map, "redirectStart", &self.redirect_start);
            crate::put_val(&mut map, "redirectEnd", &self.redirect_end);
            crate::put_val(&mut map, "fetchStart", &self.fetch_start);
            crate::put_val(&mut map, "dnsStart", &self.dns_start);
            crate::put_val(&mut map, "dnsEnd", &self.dns_end);
            crate::put_val(&mut map, "connectStart", &self.connect_start);
            crate::put_val(&mut map, "connectEnd", &self.connect_end);
            crate::put_val(&mut map, "tlsStart", &self.tls_start);
            crate::put_val(&mut map, "requestStart", &self.request_start);
            crate::put_val(&mut map, "responseStart", &self.response_start);
            crate::put_val(&mut map, "responseEnd", &self.response_end);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.GetDataParameters`
    #[derive(Clone)]
    pub struct GetDataParameters {
        pub data_type: DataType,
        pub collector: Option<Collector>,
        pub disown: Option<bool>,
        pub request: Request,
    }

    impl crate::FromValue for GetDataParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                data_type: crate::req_parse(map, "dataType")?,
                collector: crate::opt_parse(map, "collector")?,
                disown: crate::opt_parse(map, "disown")?,
                request: crate::req_parse(map, "request")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.GetDataResult`
    #[derive(Clone)]
    pub struct GetDataResult {
        pub bytes: BytesValue,
    }

    impl crate::ToValue for GetDataResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "bytes", &self.bytes);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Header`
    #[derive(Clone)]
    pub struct Header {
        pub name: String,
        pub value: BytesValue,
    }

    impl crate::FromValue for Header {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for Header {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Initiator`
    #[derive(Clone, Default)]
    pub struct Initiator {
        pub column_number: Option<crate::JsUint>,
        pub line_number: Option<crate::JsUint>,
        pub request: Option<Request>,
        pub stack_trace: Option<crate::script::StackTrace>,
        pub r#type: Option<InitiatorType>,
    }

    impl crate::ToValue for Initiator {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "columnNumber", self.column_number.as_ref());
            crate::put_opt(&mut map, "lineNumber", self.line_number.as_ref());
            crate::put_opt(&mut map, "request", self.request.as_ref());
            crate::put_opt(&mut map, "stackTrace", self.stack_trace.as_ref());
            crate::put_opt(&mut map, "type", self.r#type.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Initiator#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum InitiatorType {
        Parser,
        Script,
        Preflight,
        Other,
    }

    impl InitiatorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Parser => "parser",
                Self::Script => "script",
                Self::Preflight => "preflight",
                Self::Other => "other",
            }
        }
    }

    impl crate::ToValue for InitiatorType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Intercept`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Intercept(pub String);

    impl crate::FromValue for Intercept {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Intercept {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.InterceptPhase`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum InterceptPhase {
        BeforeRequestSent,
        ResponseStarted,
        AuthRequired,
    }

    impl InterceptPhase {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::BeforeRequestSent => "beforeRequestSent",
                Self::ResponseStarted => "responseStarted",
                Self::AuthRequired => "authRequired",
            }
        }
    }

    impl crate::FromValue for InterceptPhase {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "beforeRequestSent" => Ok(Self::BeforeRequestSent),
                "responseStarted" => Ok(Self::ResponseStarted),
                "authRequired" => Ok(Self::AuthRequired),
                _ => Err(crate::err("invalid InterceptPhase")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ProvideResponseParameters`
    #[derive(Clone)]
    pub struct ProvideResponseParameters {
        pub request: Request,
        pub body: Option<BytesValue>,
        pub cookies: Option<Vec<SetCookieHeader>>,
        pub headers: Option<Vec<Header>>,
        pub reason_phrase: Option<String>,
        pub status_code: Option<crate::JsUint>,
    }

    impl crate::FromValue for ProvideResponseParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                request: crate::req_parse(map, "request")?,
                body: crate::opt_parse(map, "body")?,
                cookies: crate::opt_parse(map, "cookies")?,
                headers: crate::opt_parse(map, "headers")?,
                reason_phrase: crate::opt_parse(map, "reasonPhrase")?,
                status_code: crate::opt_parse(map, "statusCode")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ProvideResponseResult`
    pub type ProvideResponseResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.RemoveDataCollectorParameters`
    #[derive(Clone)]
    pub struct RemoveDataCollectorParameters {
        pub collector: Collector,
    }

    impl crate::FromValue for RemoveDataCollectorParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                collector: crate::req_parse(map, "collector")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.RemoveDataCollectorResult`
    pub type RemoveDataCollectorResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.RemoveInterceptParameters`
    #[derive(Clone)]
    pub struct RemoveInterceptParameters {
        pub intercept: Intercept,
    }

    impl crate::FromValue for RemoveInterceptParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                intercept: crate::req_parse(map, "intercept")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.RemoveInterceptResult`
    pub type RemoveInterceptResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.Request`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Request(pub String);

    impl crate::FromValue for Request {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Request {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.RequestData`
    #[derive(Clone)]
    pub struct RequestData {
        pub request: Request,
        pub url: String,
        pub method: String,
        pub headers: Vec<Header>,
        pub cookies: Vec<Cookie>,
        pub headers_size: crate::JsUint,
        pub body_size: crate::Nullable<crate::JsUint>,
        pub destination: String,
        pub initiator_type: crate::Nullable<String>,
        pub timings: FetchTimingInfo,
    }

    impl crate::ToValue for RequestData {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "method", &self.method);
            crate::put_val(&mut map, "headers", &self.headers);
            crate::put_val(&mut map, "cookies", &self.cookies);
            crate::put_val(&mut map, "headersSize", &self.headers_size);
            crate::put_val(&mut map, "bodySize", &self.body_size);
            crate::put_val(&mut map, "destination", &self.destination);
            crate::put_val(&mut map, "initiatorType", &self.initiator_type);
            crate::put_val(&mut map, "timings", &self.timings);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ResponseCompletedParameters`
    #[derive(Clone)]
    pub struct ResponseCompletedParameters {
        pub context: crate::Nullable<crate::browsing_context::BrowsingContext>,
        pub is_blocked: bool,
        pub navigation: crate::Nullable<crate::browsing_context::Navigation>,
        pub redirect_count: crate::JsUint,
        pub request: RequestData,
        pub timestamp: crate::JsUint,
        pub user_context: Option<crate::Nullable<crate::browser::UserContext>>,
        pub intercepts: Option<crate::NonEmpty<Intercept>>,
        pub response: ResponseData,
    }

    impl crate::ToValue for ResponseCompletedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "isBlocked", &self.is_blocked);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "redirectCount", &self.redirect_count);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "intercepts", self.intercepts.as_ref());
            crate::put_val(&mut map, "response", &self.response);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ResponseContent`
    #[derive(Clone)]
    pub struct ResponseContent {
        pub size: crate::JsUint,
    }

    impl crate::ToValue for ResponseContent {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "size", &self.size);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ResponseData`
    #[derive(Clone)]
    pub struct ResponseData {
        pub url: String,
        pub protocol: String,
        pub status: crate::JsUint,
        pub status_text: String,
        pub from_cache: bool,
        pub headers: Vec<Header>,
        pub mime_type: String,
        pub bytes_received: crate::JsUint,
        pub headers_size: crate::Nullable<crate::JsUint>,
        pub body_size: crate::Nullable<crate::JsUint>,
        pub content: ResponseContent,
        pub auth_challenges: Option<Vec<AuthChallenge>>,
    }

    impl crate::ToValue for ResponseData {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "url", &self.url);
            crate::put_val(&mut map, "protocol", &self.protocol);
            crate::put_val(&mut map, "status", &self.status);
            crate::put_val(&mut map, "statusText", &self.status_text);
            crate::put_val(&mut map, "fromCache", &self.from_cache);
            crate::put_val(&mut map, "headers", &self.headers);
            crate::put_val(&mut map, "mimeType", &self.mime_type);
            crate::put_val(&mut map, "bytesReceived", &self.bytes_received);
            crate::put_val(&mut map, "headersSize", &self.headers_size);
            crate::put_val(&mut map, "bodySize", &self.body_size);
            crate::put_val(&mut map, "content", &self.content);
            crate::put_opt(&mut map, "authChallenges", self.auth_challenges.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.ResponseStartedParameters`
    #[derive(Clone)]
    pub struct ResponseStartedParameters {
        pub context: crate::Nullable<crate::browsing_context::BrowsingContext>,
        pub is_blocked: bool,
        pub navigation: crate::Nullable<crate::browsing_context::Navigation>,
        pub redirect_count: crate::JsUint,
        pub request: RequestData,
        pub timestamp: crate::JsUint,
        pub user_context: Option<crate::Nullable<crate::browser::UserContext>>,
        pub intercepts: Option<crate::NonEmpty<Intercept>>,
        pub response: ResponseData,
    }

    impl crate::ToValue for ResponseStartedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            crate::put_val(&mut map, "isBlocked", &self.is_blocked);
            crate::put_val(&mut map, "navigation", &self.navigation);
            crate::put_val(&mut map, "redirectCount", &self.redirect_count);
            crate::put_val(&mut map, "request", &self.request);
            crate::put_val(&mut map, "timestamp", &self.timestamp);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "intercepts", self.intercepts.as_ref());
            crate::put_val(&mut map, "response", &self.response);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SameSite`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SameSite {
        Strict,
        Lax,
        None,
        Default,
    }

    impl SameSite {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Strict => "strict",
                Self::Lax => "lax",
                Self::None => "none",
                Self::Default => "default",
            }
        }
    }

    impl crate::FromValue for SameSite {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "strict" => Ok(Self::Strict),
                "lax" => Ok(Self::Lax),
                "none" => Ok(Self::None),
                "default" => Ok(Self::Default),
                _ => Err(crate::err("invalid SameSite")),
            }
        }
    }

    impl crate::ToValue for SameSite {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SetCacheBehaviorParameters`
    #[derive(Clone)]
    pub struct SetCacheBehaviorParameters {
        pub cache_behavior: SetCacheBehaviorParametersCacheBehavior,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
    }

    impl crate::FromValue for SetCacheBehaviorParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                cache_behavior: crate::req_parse(map, "cacheBehavior")?,
                contexts: crate::opt_parse(map, "contexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SetCacheBehaviorParameters#CacheBehavior`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetCacheBehaviorParametersCacheBehavior {
        Default,
        Bypass,
    }

    impl SetCacheBehaviorParametersCacheBehavior {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Default => "default",
                Self::Bypass => "bypass",
            }
        }
    }

    impl crate::FromValue for SetCacheBehaviorParametersCacheBehavior {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "default" => Ok(Self::Default),
                "bypass" => Ok(Self::Bypass),
                _ => Err(crate::err("invalid SetCacheBehaviorParametersCacheBehavior")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SetCacheBehaviorResult`
    pub type SetCacheBehaviorResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SetCookieHeader`
    #[derive(Clone)]
    pub struct SetCookieHeader {
        pub name: String,
        pub value: BytesValue,
        pub domain: Option<String>,
        pub http_only: Option<bool>,
        pub expiry: Option<String>,
        pub max_age: Option<crate::JsInt>,
        pub path: Option<String>,
        pub same_site: Option<SameSite>,
        pub secure: Option<bool>,
    }

    impl crate::FromValue for SetCookieHeader {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
                domain: crate::opt_parse(map, "domain")?,
                http_only: crate::opt_parse(map, "httpOnly")?,
                expiry: crate::opt_parse(map, "expiry")?,
                max_age: crate::opt_parse(map, "maxAge")?,
                path: crate::opt_parse(map, "path")?,
                same_site: crate::opt_parse(map, "sameSite")?,
                secure: crate::opt_parse(map, "secure")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SetExtraHeadersParameters`
    #[derive(Clone)]
    pub struct SetExtraHeadersParameters {
        pub headers: Vec<Header>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SetExtraHeadersParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                headers: crate::req_parse(map, "headers")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.SetExtraHeadersResult`
    pub type SetExtraHeadersResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.StringValue`
    #[derive(Clone)]
    pub struct StringValue {
        pub r#type: StringValueType,
        pub value: String,
    }

    impl crate::FromValue for StringValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for StringValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.StringValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StringValueType {
        String,
    }

    impl StringValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::String => "string",
            }
        }
    }

    impl crate::FromValue for StringValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "string" => Ok(Self::String),
                _ => Err(crate::err("invalid StringValueType")),
            }
        }
    }

    impl crate::ToValue for StringValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.UrlPattern`
    #[derive(Clone)]
    pub enum UrlPattern {
        UrlPatternPattern(UrlPatternPattern),
        UrlPatternString(UrlPatternString),
    }

    impl crate::FromValue for UrlPattern {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("pattern") => crate::FromValue::from_value(value).map(Self::UrlPatternPattern),
                Some("string") => crate::FromValue::from_value(value).map(Self::UrlPatternString),
                _ => Err(crate::err("invalid UrlPattern")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.UrlPatternPattern`
    #[derive(Clone)]
    pub struct UrlPatternPattern {
        pub r#type: UrlPatternPatternType,
        pub protocol: Option<String>,
        pub hostname: Option<String>,
        pub port: Option<String>,
        pub pathname: Option<String>,
        pub search: Option<String>,
    }

    impl crate::FromValue for UrlPatternPattern {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                protocol: crate::opt_parse(map, "protocol")?,
                hostname: crate::opt_parse(map, "hostname")?,
                port: crate::opt_parse(map, "port")?,
                pathname: crate::opt_parse(map, "pathname")?,
                search: crate::opt_parse(map, "search")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.UrlPatternPattern#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum UrlPatternPatternType {
        Pattern,
    }

    impl UrlPatternPatternType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Pattern => "pattern",
            }
        }
    }

    impl crate::FromValue for UrlPatternPatternType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pattern" => Ok(Self::Pattern),
                _ => Err(crate::err("invalid UrlPatternPatternType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.UrlPatternString`
    #[derive(Clone)]
    pub struct UrlPatternString {
        pub r#type: UrlPatternStringType,
        pub pattern: String,
    }

    impl crate::FromValue for UrlPatternString {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                pattern: crate::req_parse(map, "pattern")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.UrlPatternString#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum UrlPatternStringType {
        String,
    }

    impl UrlPatternStringType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::String => "string",
            }
        }
    }

    impl crate::FromValue for UrlPatternStringType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "string" => Ok(Self::String),
                _ => Err(crate::err("invalid UrlPatternStringType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.addDataCollector`
    #[derive(Clone, Copy)]
    pub struct AddDataCollector;

    impl crate::Method for AddDataCollector {
        const NAME: &'static str = "network.addDataCollector";
        type Params = AddDataCollectorParameters;
        type Result = AddDataCollectorResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.addIntercept`
    #[derive(Clone, Copy)]
    pub struct AddIntercept;

    impl crate::Method for AddIntercept {
        const NAME: &'static str = "network.addIntercept";
        type Params = AddInterceptParameters;
        type Result = AddInterceptResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.continueRequest`
    #[derive(Clone, Copy)]
    pub struct ContinueRequest;

    impl crate::Method for ContinueRequest {
        const NAME: &'static str = "network.continueRequest";
        type Params = ContinueRequestParameters;
        type Result = ContinueRequestResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.continueResponse`
    #[derive(Clone, Copy)]
    pub struct ContinueResponse;

    impl crate::Method for ContinueResponse {
        const NAME: &'static str = "network.continueResponse";
        type Params = ContinueResponseParameters;
        type Result = ContinueResponseResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.continueWithAuth`
    #[derive(Clone, Copy)]
    pub struct ContinueWithAuth;

    impl crate::Method for ContinueWithAuth {
        const NAME: &'static str = "network.continueWithAuth";
        type Params = ContinueWithAuthParameters;
        type Result = ContinueWithAuthResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.disownData`
    #[derive(Clone, Copy)]
    pub struct DisownData;

    impl crate::Method for DisownData {
        const NAME: &'static str = "network.disownData";
        type Params = DisownDataParameters;
        type Result = DisownDataResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.failRequest`
    #[derive(Clone, Copy)]
    pub struct FailRequest;

    impl crate::Method for FailRequest {
        const NAME: &'static str = "network.failRequest";
        type Params = FailRequestParameters;
        type Result = FailRequestResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.getData`
    #[derive(Clone, Copy)]
    pub struct GetData;

    impl crate::Method for GetData {
        const NAME: &'static str = "network.getData";
        type Params = GetDataParameters;
        type Result = GetDataResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.provideResponse`
    #[derive(Clone, Copy)]
    pub struct ProvideResponse;

    impl crate::Method for ProvideResponse {
        const NAME: &'static str = "network.provideResponse";
        type Params = ProvideResponseParameters;
        type Result = ProvideResponseResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.removeDataCollector`
    #[derive(Clone, Copy)]
    pub struct RemoveDataCollector;

    impl crate::Method for RemoveDataCollector {
        const NAME: &'static str = "network.removeDataCollector";
        type Params = RemoveDataCollectorParameters;
        type Result = RemoveDataCollectorResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.removeIntercept`
    #[derive(Clone, Copy)]
    pub struct RemoveIntercept;

    impl crate::Method for RemoveIntercept {
        const NAME: &'static str = "network.removeIntercept";
        type Params = RemoveInterceptParameters;
        type Result = RemoveInterceptResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.setCacheBehavior`
    #[derive(Clone, Copy)]
    pub struct SetCacheBehavior;

    impl crate::Method for SetCacheBehavior {
        const NAME: &'static str = "network.setCacheBehavior";
        type Params = SetCacheBehaviorParameters;
        type Result = SetCacheBehaviorResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.setExtraHeaders`
    #[derive(Clone, Copy)]
    pub struct SetExtraHeaders;

    impl crate::Method for SetExtraHeaders {
        const NAME: &'static str = "network.setExtraHeaders";
        type Params = SetExtraHeadersParameters;
        type Result = SetExtraHeadersResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.authRequired`
    #[derive(Clone, Copy)]
    pub struct AuthRequired;

    impl crate::EventMethod for AuthRequired {
        const METHOD: &'static str = "network.authRequired";
        type Params = AuthRequiredParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.beforeRequestSent`
    #[derive(Clone, Copy)]
    pub struct BeforeRequestSent;

    impl crate::EventMethod for BeforeRequestSent {
        const METHOD: &'static str = "network.beforeRequestSent";
        type Params = BeforeRequestSentParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.fetchError`
    #[derive(Clone, Copy)]
    pub struct FetchError;

    impl crate::EventMethod for FetchError {
        const METHOD: &'static str = "network.fetchError";
        type Params = FetchErrorParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.responseCompleted`
    #[derive(Clone, Copy)]
    pub struct ResponseCompleted;

    impl crate::EventMethod for ResponseCompleted {
        const METHOD: &'static str = "network.responseCompleted";
        type Params = ResponseCompletedParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.responseStarted`
    #[derive(Clone, Copy)]
    pub struct ResponseStarted;

    impl crate::EventMethod for ResponseStarted {
        const METHOD: &'static str = "network.responseStarted";
        type Params = ResponseStartedParameters;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.addDataCollector`
        AddDataCollector(AddDataCollectorParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.addIntercept`
        AddIntercept(AddInterceptParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.continueRequest`
        ContinueRequest(ContinueRequestParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.continueResponse`
        ContinueResponse(ContinueResponseParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.continueWithAuth`
        ContinueWithAuth(ContinueWithAuthParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.disownData`
        DisownData(DisownDataParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.failRequest`
        FailRequest(FailRequestParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.getData`
        GetData(GetDataParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.provideResponse`
        ProvideResponse(ProvideResponseParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.removeDataCollector`
        RemoveDataCollector(RemoveDataCollectorParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.removeIntercept`
        RemoveIntercept(RemoveInterceptParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.setCacheBehavior`
        SetCacheBehavior(SetCacheBehaviorParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-network> — `network.setExtraHeaders`
        SetExtraHeaders(SetExtraHeadersParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "network.addDataCollector" => crate::FromValue::from_value(params).map(Self::AddDataCollector).map_err(crate::CommandError::InvalidParams),
                "network.addIntercept" => crate::FromValue::from_value(params).map(Self::AddIntercept).map_err(crate::CommandError::InvalidParams),
                "network.continueRequest" => crate::FromValue::from_value(params).map(Self::ContinueRequest).map_err(crate::CommandError::InvalidParams),
                "network.continueResponse" => crate::FromValue::from_value(params).map(Self::ContinueResponse).map_err(crate::CommandError::InvalidParams),
                "network.continueWithAuth" => crate::FromValue::from_value(params).map(Self::ContinueWithAuth).map_err(crate::CommandError::InvalidParams),
                "network.disownData" => crate::FromValue::from_value(params).map(Self::DisownData).map_err(crate::CommandError::InvalidParams),
                "network.failRequest" => crate::FromValue::from_value(params).map(Self::FailRequest).map_err(crate::CommandError::InvalidParams),
                "network.getData" => crate::FromValue::from_value(params).map(Self::GetData).map_err(crate::CommandError::InvalidParams),
                "network.provideResponse" => crate::FromValue::from_value(params).map(Self::ProvideResponse).map_err(crate::CommandError::InvalidParams),
                "network.removeDataCollector" => crate::FromValue::from_value(params).map(Self::RemoveDataCollector).map_err(crate::CommandError::InvalidParams),
                "network.removeIntercept" => crate::FromValue::from_value(params).map(Self::RemoveIntercept).map_err(crate::CommandError::InvalidParams),
                "network.setCacheBehavior" => crate::FromValue::from_value(params).map(Self::SetCacheBehavior).map_err(crate::CommandError::InvalidParams),
                "network.setExtraHeaders" => crate::FromValue::from_value(params).map(Self::SetExtraHeaders).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod permissions {
    /// <https://w3c.github.io/permissions/#webdriver-bidi-module-permissions> — `permissions.PermissionDescriptor`
    #[derive(Clone)]
    pub struct PermissionDescriptor {
        pub name: String,
    }

    impl crate::FromValue for PermissionDescriptor {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
            })
        }
    }

    /// <https://w3c.github.io/permissions/#webdriver-bidi-module-permissions> — `permissions.PermissionState`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PermissionState {
        Granted,
        Denied,
        Prompt,
    }

    impl PermissionState {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Granted => "granted",
                Self::Denied => "denied",
                Self::Prompt => "prompt",
            }
        }
    }

    impl crate::FromValue for PermissionState {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "granted" => Ok(Self::Granted),
                "denied" => Ok(Self::Denied),
                "prompt" => Ok(Self::Prompt),
                _ => Err(crate::err("invalid PermissionState")),
            }
        }
    }

    /// <https://w3c.github.io/permissions/#webdriver-bidi-module-permissions> — `permissions.SetPermissionParameters`
    #[derive(Clone)]
    pub struct SetPermissionParameters {
        pub descriptor: PermissionDescriptor,
        pub state: PermissionState,
        pub origin: String,
        pub embedded_origin: Option<String>,
        pub user_context: Option<String>,
    }

    impl crate::FromValue for SetPermissionParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                descriptor: crate::req_parse(map, "descriptor")?,
                state: crate::req_parse(map, "state")?,
                origin: crate::req_parse(map, "origin")?,
                embedded_origin: crate::opt_parse(map, "embeddedOrigin")?,
                user_context: crate::opt_parse(map, "userContext")?,
            })
        }
    }

    /// <https://w3c.github.io/permissions/#webdriver-bidi-module-permissions> — `permissions.setPermission`
    #[derive(Clone, Copy)]
    pub struct SetPermission;

    impl crate::Method for SetPermission {
        const NAME: &'static str = "permissions.setPermission";
        type Params = SetPermissionParameters;
        type Result = crate::EmptyResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/permissions/#webdriver-bidi-module-permissions> — `permissions.setPermission`
        SetPermission(SetPermissionParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "permissions.setPermission" => crate::FromValue::from_value(params).map(Self::SetPermission).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod script {
    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.AddPreloadScriptParameters`
    #[derive(Clone)]
    pub struct AddPreloadScriptParameters {
        pub function_declaration: String,
        pub arguments: Option<Vec<ChannelValue>>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
        pub sandbox: Option<String>,
    }

    impl crate::FromValue for AddPreloadScriptParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                function_declaration: crate::req_parse(map, "functionDeclaration")?,
                arguments: crate::opt_parse(map, "arguments")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
                sandbox: crate::opt_parse(map, "sandbox")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.AddPreloadScriptResult`
    #[derive(Clone)]
    pub struct AddPreloadScriptResult {
        pub script: PreloadScript,
    }

    impl crate::ToValue for AddPreloadScriptResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "script", &self.script);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ArrayBufferRemoteValue`
    #[derive(Clone)]
    pub struct ArrayBufferRemoteValue {
        pub r#type: ArrayBufferRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for ArrayBufferRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for ArrayBufferRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ArrayBufferRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ArrayBufferRemoteValueType {
        Arraybuffer,
    }

    impl ArrayBufferRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Arraybuffer => "arraybuffer",
            }
        }
    }

    impl crate::FromValue for ArrayBufferRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "arraybuffer" => Ok(Self::Arraybuffer),
                _ => Err(crate::err("invalid ArrayBufferRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for ArrayBufferRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ArrayLocalValue`
    #[derive(Clone)]
    pub struct ArrayLocalValue {
        pub r#type: ArrayLocalValueType,
        pub value: ListLocalValue,
    }

    impl crate::FromValue for ArrayLocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for ArrayLocalValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ArrayLocalValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ArrayLocalValueType {
        Array,
    }

    impl ArrayLocalValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Array => "array",
            }
        }
    }

    impl crate::FromValue for ArrayLocalValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "array" => Ok(Self::Array),
                _ => Err(crate::err("invalid ArrayLocalValueType")),
            }
        }
    }

    impl crate::ToValue for ArrayLocalValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ArrayRemoteValue`
    #[derive(Clone)]
    pub struct ArrayRemoteValue {
        pub r#type: ArrayRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<ListRemoteValue>,
    }

    impl crate::FromValue for ArrayRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for ArrayRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ArrayRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ArrayRemoteValueType {
        Array,
    }

    impl ArrayRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Array => "array",
            }
        }
    }

    impl crate::FromValue for ArrayRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "array" => Ok(Self::Array),
                _ => Err(crate::err("invalid ArrayRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for ArrayRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.AudioWorkletRealmInfo`
    #[derive(Clone)]
    pub struct AudioWorkletRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: AudioWorkletRealmInfoType,
    }

    impl crate::ToValue for AudioWorkletRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.AudioWorkletRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AudioWorkletRealmInfoType {
        AudioWorklet,
    }

    impl AudioWorkletRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::AudioWorklet => "audio-worklet",
            }
        }
    }

    impl crate::ToValue for AudioWorkletRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.BigIntValue`
    #[derive(Clone)]
    pub struct BigIntValue {
        pub r#type: BigIntValueType,
        pub value: String,
    }

    impl crate::FromValue for BigIntValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for BigIntValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.BigIntValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum BigIntValueType {
        Bigint,
    }

    impl BigIntValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Bigint => "bigint",
            }
        }
    }

    impl crate::FromValue for BigIntValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "bigint" => Ok(Self::Bigint),
                _ => Err(crate::err("invalid BigIntValueType")),
            }
        }
    }

    impl crate::ToValue for BigIntValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.BooleanValue`
    #[derive(Clone)]
    pub struct BooleanValue {
        pub r#type: BooleanValueType,
        pub value: bool,
    }

    impl crate::FromValue for BooleanValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for BooleanValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.BooleanValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum BooleanValueType {
        Boolean,
    }

    impl BooleanValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Boolean => "boolean",
            }
        }
    }

    impl crate::FromValue for BooleanValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "boolean" => Ok(Self::Boolean),
                _ => Err(crate::err("invalid BooleanValueType")),
            }
        }
    }

    impl crate::ToValue for BooleanValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.CallFunctionParameters`
    #[derive(Clone)]
    pub struct CallFunctionParameters {
        pub function_declaration: String,
        pub await_promise: bool,
        pub target: Target,
        pub arguments: Option<Vec<LocalValue>>,
        pub result_ownership: Option<ResultOwnership>,
        pub serialization_options: Option<SerializationOptions>,
        pub this: Option<LocalValue>,
        pub user_activation: Option<bool>,
    }

    impl crate::FromValue for CallFunctionParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                function_declaration: crate::req_parse(map, "functionDeclaration")?,
                await_promise: crate::req_parse(map, "awaitPromise")?,
                target: crate::req_parse(map, "target")?,
                arguments: crate::opt_parse(map, "arguments")?,
                result_ownership: crate::opt_parse(map, "resultOwnership")?,
                serialization_options: crate::opt_parse(map, "serializationOptions")?,
                this: crate::opt_parse(map, "this")?,
                user_activation: crate::opt_parse(map, "userActivation")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.CallFunctionResult`
    pub type CallFunctionResult = EvaluationResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.Channel`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Channel(pub String);

    impl crate::FromValue for Channel {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Channel {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ChannelProperties`
    #[derive(Clone)]
    pub struct ChannelProperties {
        pub channel: Channel,
        pub serialization_options: Option<SerializationOptions>,
        pub ownership: Option<ResultOwnership>,
    }

    impl crate::FromValue for ChannelProperties {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                channel: crate::req_parse(map, "channel")?,
                serialization_options: crate::opt_parse(map, "serializationOptions")?,
                ownership: crate::opt_parse(map, "ownership")?,
            })
        }
    }

    impl crate::ToValue for ChannelProperties {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "channel", &self.channel);
            crate::put_opt(&mut map, "serializationOptions", self.serialization_options.as_ref());
            crate::put_opt(&mut map, "ownership", self.ownership.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ChannelValue`
    #[derive(Clone)]
    pub struct ChannelValue {
        pub r#type: ChannelValueType,
        pub value: ChannelProperties,
    }

    impl crate::FromValue for ChannelValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for ChannelValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ChannelValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ChannelValueType {
        Channel,
    }

    impl ChannelValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Channel => "channel",
            }
        }
    }

    impl crate::FromValue for ChannelValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "channel" => Ok(Self::Channel),
                _ => Err(crate::err("invalid ChannelValueType")),
            }
        }
    }

    impl crate::ToValue for ChannelValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ContextTarget`
    #[derive(Clone)]
    pub struct ContextTarget {
        pub context: crate::browsing_context::BrowsingContext,
        pub sandbox: Option<String>,
    }

    impl crate::FromValue for ContextTarget {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
                sandbox: crate::opt_parse(map, "sandbox")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DateLocalValue`
    #[derive(Clone)]
    pub struct DateLocalValue {
        pub r#type: DateLocalValueType,
        pub value: String,
    }

    impl crate::FromValue for DateLocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for DateLocalValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DateLocalValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DateLocalValueType {
        Date,
    }

    impl DateLocalValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Date => "date",
            }
        }
    }

    impl crate::FromValue for DateLocalValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "date" => Ok(Self::Date),
                _ => Err(crate::err("invalid DateLocalValueType")),
            }
        }
    }

    impl crate::ToValue for DateLocalValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DateRemoteValue`
    #[derive(Clone)]
    pub struct DateRemoteValue {
        pub r#type: DateRemoteValueType,
        pub value: String,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for DateRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for DateRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DateRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DateRemoteValueType {
        Date,
    }

    impl DateRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Date => "date",
            }
        }
    }

    impl crate::FromValue for DateRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "date" => Ok(Self::Date),
                _ => Err(crate::err("invalid DateRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for DateRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DedicatedWorkerRealmInfo`
    #[derive(Clone)]
    pub struct DedicatedWorkerRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: DedicatedWorkerRealmInfoType,
        pub owners: (Realm,),
    }

    impl crate::ToValue for DedicatedWorkerRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "owners", &self.owners);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DedicatedWorkerRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DedicatedWorkerRealmInfoType {
        DedicatedWorker,
    }

    impl DedicatedWorkerRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::DedicatedWorker => "dedicated-worker",
            }
        }
    }

    impl crate::ToValue for DedicatedWorkerRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DisownParameters`
    #[derive(Clone)]
    pub struct DisownParameters {
        pub handles: Vec<Handle>,
        pub target: Target,
    }

    impl crate::FromValue for DisownParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                handles: crate::req_parse(map, "handles")?,
                target: crate::req_parse(map, "target")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.DisownResult`
    pub type DisownResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ErrorRemoteValue`
    #[derive(Clone)]
    pub struct ErrorRemoteValue {
        pub r#type: ErrorRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for ErrorRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for ErrorRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ErrorRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ErrorRemoteValueType {
        Error,
    }

    impl ErrorRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Error => "error",
            }
        }
    }

    impl crate::FromValue for ErrorRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "error" => Ok(Self::Error),
                _ => Err(crate::err("invalid ErrorRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for ErrorRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluateParameters`
    #[derive(Clone)]
    pub struct EvaluateParameters {
        pub expression: String,
        pub target: Target,
        pub await_promise: bool,
        pub result_ownership: Option<ResultOwnership>,
        pub serialization_options: Option<SerializationOptions>,
        pub user_activation: Option<bool>,
    }

    impl crate::FromValue for EvaluateParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                expression: crate::req_parse(map, "expression")?,
                target: crate::req_parse(map, "target")?,
                await_promise: crate::req_parse(map, "awaitPromise")?,
                result_ownership: crate::opt_parse(map, "resultOwnership")?,
                serialization_options: crate::opt_parse(map, "serializationOptions")?,
                user_activation: crate::opt_parse(map, "userActivation")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluateResult`
    pub type EvaluateResult = EvaluationResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluationResult`
    #[derive(Clone)]
    pub enum EvaluationResult {
        EvaluationResultSuccess(EvaluationResultSuccess),
        EvaluationResultException(EvaluationResultException),
    }

    impl crate::FromValue for EvaluationResult {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("success") => crate::FromValue::from_value(value).map(Self::EvaluationResultSuccess),
                Some("exception") => crate::FromValue::from_value(value).map(Self::EvaluationResultException),
                _ => Err(crate::err("invalid EvaluationResult")),
            }
        }
    }

    impl crate::ToValue for EvaluationResult {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::EvaluationResultSuccess(value) => crate::ToValue::to_value(value),
                Self::EvaluationResultException(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluationResultException`
    #[derive(Clone)]
    pub struct EvaluationResultException {
        pub r#type: EvaluationResultExceptionType,
        pub exception_details: ExceptionDetails,
        pub realm: Realm,
    }

    impl crate::FromValue for EvaluationResultException {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                exception_details: crate::req_parse(map, "exceptionDetails")?,
                realm: crate::req_parse(map, "realm")?,
            })
        }
    }

    impl crate::ToValue for EvaluationResultException {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "exceptionDetails", &self.exception_details);
            crate::put_val(&mut map, "realm", &self.realm);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluationResultException#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum EvaluationResultExceptionType {
        Exception,
    }

    impl EvaluationResultExceptionType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Exception => "exception",
            }
        }
    }

    impl crate::FromValue for EvaluationResultExceptionType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "exception" => Ok(Self::Exception),
                _ => Err(crate::err("invalid EvaluationResultExceptionType")),
            }
        }
    }

    impl crate::ToValue for EvaluationResultExceptionType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluationResultSuccess`
    #[derive(Clone)]
    pub struct EvaluationResultSuccess {
        pub r#type: EvaluationResultSuccessType,
        pub result: RemoteValue,
        pub realm: Realm,
    }

    impl crate::FromValue for EvaluationResultSuccess {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                result: crate::req_parse(map, "result")?,
                realm: crate::req_parse(map, "realm")?,
            })
        }
    }

    impl crate::ToValue for EvaluationResultSuccess {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "result", &self.result);
            crate::put_val(&mut map, "realm", &self.realm);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.EvaluationResultSuccess#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum EvaluationResultSuccessType {
        Success,
    }

    impl EvaluationResultSuccessType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Success => "success",
            }
        }
    }

    impl crate::FromValue for EvaluationResultSuccessType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "success" => Ok(Self::Success),
                _ => Err(crate::err("invalid EvaluationResultSuccessType")),
            }
        }
    }

    impl crate::ToValue for EvaluationResultSuccessType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ExceptionDetails`
    #[derive(Clone)]
    pub struct ExceptionDetails {
        pub column_number: crate::JsUint,
        pub exception: RemoteValue,
        pub line_number: crate::JsUint,
        pub stack_trace: StackTrace,
        pub text: String,
    }

    impl crate::FromValue for ExceptionDetails {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                column_number: crate::req_parse(map, "columnNumber")?,
                exception: crate::req_parse(map, "exception")?,
                line_number: crate::req_parse(map, "lineNumber")?,
                stack_trace: crate::req_parse(map, "stackTrace")?,
                text: crate::req_parse(map, "text")?,
            })
        }
    }

    impl crate::ToValue for ExceptionDetails {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "columnNumber", &self.column_number);
            crate::put_val(&mut map, "exception", &self.exception);
            crate::put_val(&mut map, "lineNumber", &self.line_number);
            crate::put_val(&mut map, "stackTrace", &self.stack_trace);
            crate::put_val(&mut map, "text", &self.text);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.FunctionRemoteValue`
    #[derive(Clone)]
    pub struct FunctionRemoteValue {
        pub r#type: FunctionRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for FunctionRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for FunctionRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.FunctionRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum FunctionRemoteValueType {
        Function,
    }

    impl FunctionRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Function => "function",
            }
        }
    }

    impl crate::FromValue for FunctionRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "function" => Ok(Self::Function),
                _ => Err(crate::err("invalid FunctionRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for FunctionRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.GeneratorRemoteValue`
    #[derive(Clone)]
    pub struct GeneratorRemoteValue {
        pub r#type: GeneratorRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for GeneratorRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for GeneratorRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.GeneratorRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum GeneratorRemoteValueType {
        Generator,
    }

    impl GeneratorRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Generator => "generator",
            }
        }
    }

    impl crate::FromValue for GeneratorRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "generator" => Ok(Self::Generator),
                _ => Err(crate::err("invalid GeneratorRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for GeneratorRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.GetRealmsParameters`
    #[derive(Clone, Default)]
    pub struct GetRealmsParameters {
        pub context: Option<crate::browsing_context::BrowsingContext>,
        pub r#type: Option<RealmType>,
    }

    impl crate::FromValue for GetRealmsParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::opt_parse(map, "context")?,
                r#type: crate::opt_parse(map, "type")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.GetRealmsResult`
    #[derive(Clone)]
    pub struct GetRealmsResult {
        pub realms: Vec<RealmInfo>,
    }

    impl crate::ToValue for GetRealmsResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realms", &self.realms);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.Handle`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Handle(pub String);

    impl crate::FromValue for Handle {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Handle {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.HTMLCollectionRemoteValue`
    #[derive(Clone)]
    pub struct HtmlCollectionRemoteValue {
        pub r#type: HtmlCollectionRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<ListRemoteValue>,
    }

    impl crate::FromValue for HtmlCollectionRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for HtmlCollectionRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.HTMLCollectionRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum HtmlCollectionRemoteValueType {
        Htmlcollection,
    }

    impl HtmlCollectionRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Htmlcollection => "htmlcollection",
            }
        }
    }

    impl crate::FromValue for HtmlCollectionRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "htmlcollection" => Ok(Self::Htmlcollection),
                _ => Err(crate::err("invalid HtmlCollectionRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for HtmlCollectionRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.InternalId`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct InternalId(pub String);

    impl crate::FromValue for InternalId {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for InternalId {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ListLocalValue`
    pub type ListLocalValue = Vec<LocalValue>;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ListRemoteValue`
    pub type ListRemoteValue = Vec<RemoteValue>;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.LocalValue`
    #[derive(Clone)]
    pub enum LocalValue {
        RemoteReference(RemoteReference),
        PrimitiveProtocolValue(PrimitiveProtocolValue),
        ChannelValue(ChannelValue),
        ArrayLocalValue(ArrayLocalValue),
        DateLocalValue(DateLocalValue),
        MapLocalValue(MapLocalValue),
        ObjectLocalValue(ObjectLocalValue),
        RegExpLocalValue(RegExpLocalValue),
        SetLocalValue(SetLocalValue),
    }

    impl crate::FromValue for LocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::RemoteReference(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::PrimitiveProtocolValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::ChannelValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::ArrayLocalValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::DateLocalValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::MapLocalValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::ObjectLocalValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::RegExpLocalValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::SetLocalValue(parsed));
            }
            Err(crate::err("invalid LocalValue"))
        }
    }

    impl crate::ToValue for LocalValue {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::RemoteReference(value) => crate::ToValue::to_value(value),
                Self::PrimitiveProtocolValue(value) => crate::ToValue::to_value(value),
                Self::ChannelValue(value) => crate::ToValue::to_value(value),
                Self::ArrayLocalValue(value) => crate::ToValue::to_value(value),
                Self::DateLocalValue(value) => crate::ToValue::to_value(value),
                Self::MapLocalValue(value) => crate::ToValue::to_value(value),
                Self::ObjectLocalValue(value) => crate::ToValue::to_value(value),
                Self::RegExpLocalValue(value) => crate::ToValue::to_value(value),
                Self::SetLocalValue(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MapLocalValue`
    #[derive(Clone)]
    pub struct MapLocalValue {
        pub r#type: MapLocalValueType,
        pub value: MappingLocalValue,
    }

    impl crate::FromValue for MapLocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for MapLocalValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MapLocalValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MapLocalValueType {
        Map,
    }

    impl MapLocalValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Map => "map",
            }
        }
    }

    impl crate::FromValue for MapLocalValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "map" => Ok(Self::Map),
                _ => Err(crate::err("invalid MapLocalValueType")),
            }
        }
    }

    impl crate::ToValue for MapLocalValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MappingLocalValue`
    pub type MappingLocalValue = Vec<(MappingLocalValueItemItem0, LocalValue)>;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MappingLocalValue#itemItem0`
    #[derive(Clone)]
    pub enum MappingLocalValueItemItem0 {
        LocalValue(LocalValue),
        Text(String),
    }

    impl crate::FromValue for MappingLocalValueItemItem0 {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::LocalValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::Text(parsed));
            }
            Err(crate::err("invalid MappingLocalValueItemItem0"))
        }
    }

    impl crate::ToValue for MappingLocalValueItemItem0 {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::LocalValue(value) => crate::ToValue::to_value(value),
                Self::Text(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MappingRemoteValue`
    pub type MappingRemoteValue = Vec<(MappingRemoteValueItemItem0, RemoteValue)>;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MappingRemoteValue#itemItem0`
    #[derive(Clone)]
    pub enum MappingRemoteValueItemItem0 {
        RemoteValue(RemoteValue),
        Text(String),
    }

    impl crate::FromValue for MappingRemoteValueItemItem0 {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::RemoteValue(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::Text(parsed));
            }
            Err(crate::err("invalid MappingRemoteValueItemItem0"))
        }
    }

    impl crate::ToValue for MappingRemoteValueItemItem0 {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::RemoteValue(value) => crate::ToValue::to_value(value),
                Self::Text(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MapRemoteValue`
    #[derive(Clone)]
    pub struct MapRemoteValue {
        pub r#type: MapRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<MappingRemoteValue>,
    }

    impl crate::FromValue for MapRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for MapRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MapRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum MapRemoteValueType {
        Map,
    }

    impl MapRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Map => "map",
            }
        }
    }

    impl crate::FromValue for MapRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "map" => Ok(Self::Map),
                _ => Err(crate::err("invalid MapRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for MapRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.MessageParameters`
    #[derive(Clone)]
    pub struct MessageParameters {
        pub channel: Channel,
        pub data: RemoteValue,
        pub source: Source,
    }

    impl crate::ToValue for MessageParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "channel", &self.channel);
            crate::put_val(&mut map, "data", &self.data);
            crate::put_val(&mut map, "source", &self.source);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeListRemoteValue`
    #[derive(Clone)]
    pub struct NodeListRemoteValue {
        pub r#type: NodeListRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<ListRemoteValue>,
    }

    impl crate::FromValue for NodeListRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for NodeListRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeListRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NodeListRemoteValueType {
        Nodelist,
    }

    impl NodeListRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Nodelist => "nodelist",
            }
        }
    }

    impl crate::FromValue for NodeListRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "nodelist" => Ok(Self::Nodelist),
                _ => Err(crate::err("invalid NodeListRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for NodeListRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeProperties`
    #[derive(Clone)]
    pub struct NodeProperties {
        pub node_type: crate::JsUint,
        pub child_node_count: crate::JsUint,
        pub attributes: Option<NodePropertiesAttributes>,
        pub children: Option<Vec<NodeRemoteValue>>,
        pub local_name: Option<String>,
        pub mode: Option<NodePropertiesMode>,
        pub namespace_uri: Option<crate::Nullable<String>>,
        pub node_value: Option<String>,
        pub shadow_root: Option<crate::Nullable<Box<NodeRemoteValue>>>,
    }

    impl crate::FromValue for NodeProperties {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                node_type: crate::req_parse(map, "nodeType")?,
                child_node_count: crate::req_parse(map, "childNodeCount")?,
                attributes: crate::opt_parse(map, "attributes")?,
                children: crate::opt_parse(map, "children")?,
                local_name: crate::opt_parse(map, "localName")?,
                mode: crate::opt_parse(map, "mode")?,
                namespace_uri: crate::opt_parse(map, "namespaceURI")?,
                node_value: crate::opt_parse(map, "nodeValue")?,
                shadow_root: crate::opt_parse(map, "shadowRoot")?,
            })
        }
    }

    impl crate::ToValue for NodeProperties {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "nodeType", &self.node_type);
            crate::put_val(&mut map, "childNodeCount", &self.child_node_count);
            crate::put_opt(&mut map, "attributes", self.attributes.as_ref());
            crate::put_opt(&mut map, "children", self.children.as_ref());
            crate::put_opt(&mut map, "localName", self.local_name.as_ref());
            crate::put_opt(&mut map, "mode", self.mode.as_ref());
            crate::put_opt(&mut map, "namespaceURI", self.namespace_uri.as_ref());
            crate::put_opt(&mut map, "nodeValue", self.node_value.as_ref());
            crate::put_opt(&mut map, "shadowRoot", self.shadow_root.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeProperties#Attributes`
    #[derive(Clone, Default)]
    pub struct NodePropertiesAttributes {
        pub extensible: std::collections::BTreeMap<String, String>,
    }

    impl crate::FromValue for NodePropertiesAttributes {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extensible: crate::parse_rest_map(map, &[])?,
            })
        }
    }

    impl crate::ToValue for NodePropertiesAttributes {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::extend_btree(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeProperties#Mode`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NodePropertiesMode {
        Open,
        Closed,
    }

    impl NodePropertiesMode {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Open => "open",
                Self::Closed => "closed",
            }
        }
    }

    impl crate::FromValue for NodePropertiesMode {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "open" => Ok(Self::Open),
                "closed" => Ok(Self::Closed),
                _ => Err(crate::err("invalid NodePropertiesMode")),
            }
        }
    }

    impl crate::ToValue for NodePropertiesMode {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeRemoteValue`
    #[derive(Clone)]
    pub struct NodeRemoteValue {
        pub r#type: NodeRemoteValueType,
        pub shared_id: Option<SharedId>,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<Box<NodeProperties>>,
    }

    impl crate::FromValue for NodeRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                shared_id: crate::opt_parse(map, "sharedId")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for NodeRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "sharedId", self.shared_id.as_ref());
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NodeRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NodeRemoteValueType {
        Node,
    }

    impl NodeRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Node => "node",
            }
        }
    }

    impl crate::FromValue for NodeRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "node" => Ok(Self::Node),
                _ => Err(crate::err("invalid NodeRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for NodeRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NullValue`
    #[derive(Clone)]
    pub struct NullValue {
        pub r#type: NullValueType,
    }

    impl crate::FromValue for NullValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    impl crate::ToValue for NullValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NullValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NullValueType {
        Null,
    }

    impl NullValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Null => "null",
            }
        }
    }

    impl crate::FromValue for NullValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "null" => Ok(Self::Null),
                _ => Err(crate::err("invalid NullValueType")),
            }
        }
    }

    impl crate::ToValue for NullValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NumberValue`
    #[derive(Clone)]
    pub struct NumberValue {
        pub r#type: NumberValueType,
        pub value: NumberValueValue,
    }

    impl crate::FromValue for NumberValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for NumberValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NumberValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum NumberValueType {
        Number,
    }

    impl NumberValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Number => "number",
            }
        }
    }

    impl crate::FromValue for NumberValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "number" => Ok(Self::Number),
                _ => Err(crate::err("invalid NumberValueType")),
            }
        }
    }

    impl crate::ToValue for NumberValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.NumberValue#Value`
    #[derive(Clone)]
    pub enum NumberValueValue {
        Number(f64),
        SpecialNumber(SpecialNumber),
    }

    impl crate::FromValue for NumberValueValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::Number(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::SpecialNumber(parsed));
            }
            Err(crate::err("invalid NumberValueValue"))
        }
    }

    impl crate::ToValue for NumberValueValue {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::Number(value) => crate::ToValue::to_value(value),
                Self::SpecialNumber(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ObjectLocalValue`
    #[derive(Clone)]
    pub struct ObjectLocalValue {
        pub r#type: ObjectLocalValueType,
        pub value: MappingLocalValue,
    }

    impl crate::FromValue for ObjectLocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for ObjectLocalValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ObjectLocalValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ObjectLocalValueType {
        Object,
    }

    impl ObjectLocalValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Object => "object",
            }
        }
    }

    impl crate::FromValue for ObjectLocalValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "object" => Ok(Self::Object),
                _ => Err(crate::err("invalid ObjectLocalValueType")),
            }
        }
    }

    impl crate::ToValue for ObjectLocalValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ObjectRemoteValue`
    #[derive(Clone)]
    pub struct ObjectRemoteValue {
        pub r#type: ObjectRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<MappingRemoteValue>,
    }

    impl crate::FromValue for ObjectRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for ObjectRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ObjectRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ObjectRemoteValueType {
        Object,
    }

    impl ObjectRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Object => "object",
            }
        }
    }

    impl crate::FromValue for ObjectRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "object" => Ok(Self::Object),
                _ => Err(crate::err("invalid ObjectRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for ObjectRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.PaintWorkletRealmInfo`
    #[derive(Clone)]
    pub struct PaintWorkletRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: PaintWorkletRealmInfoType,
    }

    impl crate::ToValue for PaintWorkletRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.PaintWorkletRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PaintWorkletRealmInfoType {
        PaintWorklet,
    }

    impl PaintWorkletRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::PaintWorklet => "paint-worklet",
            }
        }
    }

    impl crate::ToValue for PaintWorkletRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.PreloadScript`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct PreloadScript(pub String);

    impl crate::FromValue for PreloadScript {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for PreloadScript {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.PrimitiveProtocolValue`
    #[derive(Clone)]
    pub enum PrimitiveProtocolValue {
        UndefinedValue(UndefinedValue),
        NullValue(NullValue),
        StringValue(StringValue),
        NumberValue(NumberValue),
        BooleanValue(BooleanValue),
        BigIntValue(BigIntValue),
    }

    impl crate::FromValue for PrimitiveProtocolValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("undefined") => crate::FromValue::from_value(value).map(Self::UndefinedValue),
                Some("null") => crate::FromValue::from_value(value).map(Self::NullValue),
                Some("string") => crate::FromValue::from_value(value).map(Self::StringValue),
                Some("number") => crate::FromValue::from_value(value).map(Self::NumberValue),
                Some("boolean") => crate::FromValue::from_value(value).map(Self::BooleanValue),
                Some("bigint") => crate::FromValue::from_value(value).map(Self::BigIntValue),
                _ => Err(crate::err("invalid PrimitiveProtocolValue")),
            }
        }
    }

    impl crate::ToValue for PrimitiveProtocolValue {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::UndefinedValue(value) => crate::ToValue::to_value(value),
                Self::NullValue(value) => crate::ToValue::to_value(value),
                Self::StringValue(value) => crate::ToValue::to_value(value),
                Self::NumberValue(value) => crate::ToValue::to_value(value),
                Self::BooleanValue(value) => crate::ToValue::to_value(value),
                Self::BigIntValue(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.PromiseRemoteValue`
    #[derive(Clone)]
    pub struct PromiseRemoteValue {
        pub r#type: PromiseRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for PromiseRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for PromiseRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.PromiseRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PromiseRemoteValueType {
        Promise,
    }

    impl PromiseRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Promise => "promise",
            }
        }
    }

    impl crate::FromValue for PromiseRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "promise" => Ok(Self::Promise),
                _ => Err(crate::err("invalid PromiseRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for PromiseRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ProxyRemoteValue`
    #[derive(Clone)]
    pub struct ProxyRemoteValue {
        pub r#type: ProxyRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for ProxyRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for ProxyRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ProxyRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ProxyRemoteValueType {
        Proxy,
    }

    impl ProxyRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Proxy => "proxy",
            }
        }
    }

    impl crate::FromValue for ProxyRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "proxy" => Ok(Self::Proxy),
                _ => Err(crate::err("invalid ProxyRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for ProxyRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.Realm`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Realm(pub String);

    impl crate::FromValue for Realm {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Realm {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RealmDestroyedParameters`
    #[derive(Clone)]
    pub struct RealmDestroyedParameters {
        pub realm: Realm,
    }

    impl crate::ToValue for RealmDestroyedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RealmInfo`
    #[derive(Clone)]
    pub enum RealmInfo {
        WindowRealmInfo(WindowRealmInfo),
        DedicatedWorkerRealmInfo(DedicatedWorkerRealmInfo),
        SharedWorkerRealmInfo(SharedWorkerRealmInfo),
        ServiceWorkerRealmInfo(ServiceWorkerRealmInfo),
        WorkerRealmInfo(WorkerRealmInfo),
        PaintWorkletRealmInfo(PaintWorkletRealmInfo),
        AudioWorkletRealmInfo(AudioWorkletRealmInfo),
        WorkletRealmInfo(WorkletRealmInfo),
    }

    impl crate::ToValue for RealmInfo {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::WindowRealmInfo(value) => crate::ToValue::to_value(value),
                Self::DedicatedWorkerRealmInfo(value) => crate::ToValue::to_value(value),
                Self::SharedWorkerRealmInfo(value) => crate::ToValue::to_value(value),
                Self::ServiceWorkerRealmInfo(value) => crate::ToValue::to_value(value),
                Self::WorkerRealmInfo(value) => crate::ToValue::to_value(value),
                Self::PaintWorkletRealmInfo(value) => crate::ToValue::to_value(value),
                Self::AudioWorkletRealmInfo(value) => crate::ToValue::to_value(value),
                Self::WorkletRealmInfo(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RealmTarget`
    #[derive(Clone)]
    pub struct RealmTarget {
        pub realm: Realm,
    }

    impl crate::FromValue for RealmTarget {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                realm: crate::req_parse(map, "realm")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RealmType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RealmType {
        Window,
        DedicatedWorker,
        SharedWorker,
        ServiceWorker,
        Worker,
        PaintWorklet,
        AudioWorklet,
        Worklet,
    }

    impl RealmType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Window => "window",
                Self::DedicatedWorker => "dedicated-worker",
                Self::SharedWorker => "shared-worker",
                Self::ServiceWorker => "service-worker",
                Self::Worker => "worker",
                Self::PaintWorklet => "paint-worklet",
                Self::AudioWorklet => "audio-worklet",
                Self::Worklet => "worklet",
            }
        }
    }

    impl crate::FromValue for RealmType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "window" => Ok(Self::Window),
                "dedicated-worker" => Ok(Self::DedicatedWorker),
                "shared-worker" => Ok(Self::SharedWorker),
                "service-worker" => Ok(Self::ServiceWorker),
                "worker" => Ok(Self::Worker),
                "paint-worklet" => Ok(Self::PaintWorklet),
                "audio-worklet" => Ok(Self::AudioWorklet),
                "worklet" => Ok(Self::Worklet),
                _ => Err(crate::err("invalid RealmType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RegExpLocalValue`
    #[derive(Clone)]
    pub struct RegExpLocalValue {
        pub r#type: RegExpLocalValueType,
        pub value: RegExpValue,
    }

    impl crate::FromValue for RegExpLocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for RegExpLocalValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RegExpLocalValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RegExpLocalValueType {
        Regexp,
    }

    impl RegExpLocalValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Regexp => "regexp",
            }
        }
    }

    impl crate::FromValue for RegExpLocalValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "regexp" => Ok(Self::Regexp),
                _ => Err(crate::err("invalid RegExpLocalValueType")),
            }
        }
    }

    impl crate::ToValue for RegExpLocalValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RegExpRemoteValue`
    #[derive(Clone)]
    pub struct RegExpRemoteValue {
        pub r#type: RegExpRemoteValueType,
        pub value: RegExpValue,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for RegExpRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for RegExpRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RegExpRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum RegExpRemoteValueType {
        Regexp,
    }

    impl RegExpRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Regexp => "regexp",
            }
        }
    }

    impl crate::FromValue for RegExpRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "regexp" => Ok(Self::Regexp),
                _ => Err(crate::err("invalid RegExpRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for RegExpRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RegExpValue`
    #[derive(Clone)]
    pub struct RegExpValue {
        pub pattern: String,
        pub flags: Option<String>,
    }

    impl crate::FromValue for RegExpValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                pattern: crate::req_parse(map, "pattern")?,
                flags: crate::opt_parse(map, "flags")?,
            })
        }
    }

    impl crate::ToValue for RegExpValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "pattern", &self.pattern);
            crate::put_opt(&mut map, "flags", self.flags.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RemoteObjectReference`
    #[derive(Clone)]
    pub struct RemoteObjectReference {
        pub handle: Handle,
        pub shared_id: Option<SharedId>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for RemoteObjectReference {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                handle: crate::req_parse(map, "handle")?,
                shared_id: crate::opt_parse(map, "sharedId")?,
                extensible: crate::parse_rest_values(map, &["handle", "sharedId"]),
            })
        }
    }

    impl crate::ToValue for RemoteObjectReference {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "handle", &self.handle);
            crate::put_opt(&mut map, "sharedId", self.shared_id.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RemoteReference`
    #[derive(Clone)]
    pub enum RemoteReference {
        SharedReference(SharedReference),
        RemoteObjectReference(RemoteObjectReference),
    }

    impl crate::FromValue for RemoteReference {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::SharedReference(parsed));
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::RemoteObjectReference(parsed));
            }
            Err(crate::err("invalid RemoteReference"))
        }
    }

    impl crate::ToValue for RemoteReference {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::SharedReference(value) => crate::ToValue::to_value(value),
                Self::RemoteObjectReference(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RemoteValue`
    #[derive(Clone)]
    pub enum RemoteValue {
        PrimitiveProtocolValue(PrimitiveProtocolValue),
        SymbolRemoteValue(SymbolRemoteValue),
        ArrayRemoteValue(ArrayRemoteValue),
        ObjectRemoteValue(ObjectRemoteValue),
        FunctionRemoteValue(FunctionRemoteValue),
        RegExpRemoteValue(RegExpRemoteValue),
        DateRemoteValue(DateRemoteValue),
        MapRemoteValue(MapRemoteValue),
        SetRemoteValue(SetRemoteValue),
        WeakMapRemoteValue(WeakMapRemoteValue),
        WeakSetRemoteValue(WeakSetRemoteValue),
        GeneratorRemoteValue(GeneratorRemoteValue),
        ErrorRemoteValue(ErrorRemoteValue),
        ProxyRemoteValue(ProxyRemoteValue),
        PromiseRemoteValue(PromiseRemoteValue),
        TypedArrayRemoteValue(TypedArrayRemoteValue),
        ArrayBufferRemoteValue(ArrayBufferRemoteValue),
        NodeListRemoteValue(NodeListRemoteValue),
        HtmlCollectionRemoteValue(HtmlCollectionRemoteValue),
        NodeRemoteValue(NodeRemoteValue),
        WindowProxyRemoteValue(WindowProxyRemoteValue),
    }

    impl crate::FromValue for RemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("undefined" | "null" | "string" | "number" | "boolean" | "bigint") => crate::FromValue::from_value(value).map(Self::PrimitiveProtocolValue),
                Some("symbol") => crate::FromValue::from_value(value).map(Self::SymbolRemoteValue),
                Some("array") => crate::FromValue::from_value(value).map(Self::ArrayRemoteValue),
                Some("object") => crate::FromValue::from_value(value).map(Self::ObjectRemoteValue),
                Some("function") => crate::FromValue::from_value(value).map(Self::FunctionRemoteValue),
                Some("regexp") => crate::FromValue::from_value(value).map(Self::RegExpRemoteValue),
                Some("date") => crate::FromValue::from_value(value).map(Self::DateRemoteValue),
                Some("map") => crate::FromValue::from_value(value).map(Self::MapRemoteValue),
                Some("set") => crate::FromValue::from_value(value).map(Self::SetRemoteValue),
                Some("weakmap") => crate::FromValue::from_value(value).map(Self::WeakMapRemoteValue),
                Some("weakset") => crate::FromValue::from_value(value).map(Self::WeakSetRemoteValue),
                Some("generator") => crate::FromValue::from_value(value).map(Self::GeneratorRemoteValue),
                Some("error") => crate::FromValue::from_value(value).map(Self::ErrorRemoteValue),
                Some("proxy") => crate::FromValue::from_value(value).map(Self::ProxyRemoteValue),
                Some("promise") => crate::FromValue::from_value(value).map(Self::PromiseRemoteValue),
                Some("typedarray") => crate::FromValue::from_value(value).map(Self::TypedArrayRemoteValue),
                Some("arraybuffer") => crate::FromValue::from_value(value).map(Self::ArrayBufferRemoteValue),
                Some("nodelist") => crate::FromValue::from_value(value).map(Self::NodeListRemoteValue),
                Some("htmlcollection") => crate::FromValue::from_value(value).map(Self::HtmlCollectionRemoteValue),
                Some("node") => crate::FromValue::from_value(value).map(Self::NodeRemoteValue),
                Some("window") => crate::FromValue::from_value(value).map(Self::WindowProxyRemoteValue),
                _ => Err(crate::err("invalid RemoteValue")),
            }
        }
    }

    impl crate::ToValue for RemoteValue {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::PrimitiveProtocolValue(value) => crate::ToValue::to_value(value),
                Self::SymbolRemoteValue(value) => crate::ToValue::to_value(value),
                Self::ArrayRemoteValue(value) => crate::ToValue::to_value(value),
                Self::ObjectRemoteValue(value) => crate::ToValue::to_value(value),
                Self::FunctionRemoteValue(value) => crate::ToValue::to_value(value),
                Self::RegExpRemoteValue(value) => crate::ToValue::to_value(value),
                Self::DateRemoteValue(value) => crate::ToValue::to_value(value),
                Self::MapRemoteValue(value) => crate::ToValue::to_value(value),
                Self::SetRemoteValue(value) => crate::ToValue::to_value(value),
                Self::WeakMapRemoteValue(value) => crate::ToValue::to_value(value),
                Self::WeakSetRemoteValue(value) => crate::ToValue::to_value(value),
                Self::GeneratorRemoteValue(value) => crate::ToValue::to_value(value),
                Self::ErrorRemoteValue(value) => crate::ToValue::to_value(value),
                Self::ProxyRemoteValue(value) => crate::ToValue::to_value(value),
                Self::PromiseRemoteValue(value) => crate::ToValue::to_value(value),
                Self::TypedArrayRemoteValue(value) => crate::ToValue::to_value(value),
                Self::ArrayBufferRemoteValue(value) => crate::ToValue::to_value(value),
                Self::NodeListRemoteValue(value) => crate::ToValue::to_value(value),
                Self::HtmlCollectionRemoteValue(value) => crate::ToValue::to_value(value),
                Self::NodeRemoteValue(value) => crate::ToValue::to_value(value),
                Self::WindowProxyRemoteValue(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RemovePreloadScriptParameters`
    #[derive(Clone)]
    pub struct RemovePreloadScriptParameters {
        pub script: PreloadScript,
    }

    impl crate::FromValue for RemovePreloadScriptParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                script: crate::req_parse(map, "script")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.RemovePreloadScriptResult`
    pub type RemovePreloadScriptResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ResultOwnership`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ResultOwnership {
        Root,
        None,
    }

    impl ResultOwnership {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Root => "root",
                Self::None => "none",
            }
        }
    }

    impl crate::FromValue for ResultOwnership {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "root" => Ok(Self::Root),
                "none" => Ok(Self::None),
                _ => Err(crate::err("invalid ResultOwnership")),
            }
        }
    }

    impl crate::ToValue for ResultOwnership {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SerializationOptions`
    #[derive(Clone, Default)]
    pub struct SerializationOptions {
        pub max_dom_depth: Option<crate::Nullable<crate::JsUint>>,
        pub max_object_depth: Option<crate::Nullable<crate::JsUint>>,
        pub include_shadow_tree: Option<SerializationOptionsIncludeShadowTree>,
    }

    impl crate::FromValue for SerializationOptions {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                max_dom_depth: crate::opt_parse(map, "maxDomDepth")?,
                max_object_depth: crate::opt_parse(map, "maxObjectDepth")?,
                include_shadow_tree: crate::opt_parse(map, "includeShadowTree")?,
            })
        }
    }

    impl crate::ToValue for SerializationOptions {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "maxDomDepth", self.max_dom_depth.as_ref());
            crate::put_opt(&mut map, "maxObjectDepth", self.max_object_depth.as_ref());
            crate::put_opt(&mut map, "includeShadowTree", self.include_shadow_tree.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SerializationOptions#IncludeShadowTree`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SerializationOptionsIncludeShadowTree {
        None,
        Open,
        All,
    }

    impl SerializationOptionsIncludeShadowTree {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::None => "none",
                Self::Open => "open",
                Self::All => "all",
            }
        }
    }

    impl crate::FromValue for SerializationOptionsIncludeShadowTree {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "none" => Ok(Self::None),
                "open" => Ok(Self::Open),
                "all" => Ok(Self::All),
                _ => Err(crate::err("invalid SerializationOptionsIncludeShadowTree")),
            }
        }
    }

    impl crate::ToValue for SerializationOptionsIncludeShadowTree {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ServiceWorkerRealmInfo`
    #[derive(Clone)]
    pub struct ServiceWorkerRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: ServiceWorkerRealmInfoType,
    }

    impl crate::ToValue for ServiceWorkerRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.ServiceWorkerRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ServiceWorkerRealmInfoType {
        ServiceWorker,
    }

    impl ServiceWorkerRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ServiceWorker => "service-worker",
            }
        }
    }

    impl crate::ToValue for ServiceWorkerRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SetLocalValue`
    #[derive(Clone)]
    pub struct SetLocalValue {
        pub r#type: SetLocalValueType,
        pub value: ListLocalValue,
    }

    impl crate::FromValue for SetLocalValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for SetLocalValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SetLocalValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetLocalValueType {
        Set,
    }

    impl SetLocalValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Set => "set",
            }
        }
    }

    impl crate::FromValue for SetLocalValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "set" => Ok(Self::Set),
                _ => Err(crate::err("invalid SetLocalValueType")),
            }
        }
    }

    impl crate::ToValue for SetLocalValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SetRemoteValue`
    #[derive(Clone)]
    pub struct SetRemoteValue {
        pub r#type: SetRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
        pub value: Option<ListRemoteValue>,
    }

    impl crate::FromValue for SetRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
                value: crate::opt_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for SetRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            crate::put_opt(&mut map, "value", self.value.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SetRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SetRemoteValueType {
        Set,
    }

    impl SetRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Set => "set",
            }
        }
    }

    impl crate::FromValue for SetRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "set" => Ok(Self::Set),
                _ => Err(crate::err("invalid SetRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for SetRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SharedId`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct SharedId(pub String);

    impl crate::FromValue for SharedId {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for SharedId {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SharedReference`
    #[derive(Clone)]
    pub struct SharedReference {
        pub shared_id: SharedId,
        pub handle: Option<Handle>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for SharedReference {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                shared_id: crate::req_parse(map, "sharedId")?,
                handle: crate::opt_parse(map, "handle")?,
                extensible: crate::parse_rest_values(map, &["sharedId", "handle"]),
            })
        }
    }

    impl crate::ToValue for SharedReference {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "sharedId", &self.shared_id);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SharedWorkerRealmInfo`
    #[derive(Clone)]
    pub struct SharedWorkerRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: SharedWorkerRealmInfoType,
    }

    impl crate::ToValue for SharedWorkerRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SharedWorkerRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SharedWorkerRealmInfoType {
        SharedWorker,
    }

    impl SharedWorkerRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::SharedWorker => "shared-worker",
            }
        }
    }

    impl crate::ToValue for SharedWorkerRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.Source`
    #[derive(Clone)]
    pub struct Source {
        pub realm: Realm,
        pub context: Option<crate::browsing_context::BrowsingContext>,
        pub user_context: Option<crate::browser::UserContext>,
    }

    impl crate::ToValue for Source {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_opt(&mut map, "context", self.context.as_ref());
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SpecialNumber`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SpecialNumber {
        NaN,
        NegativeZero,
        Infinity,
        NegativeInfinity,
    }

    impl SpecialNumber {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::NaN => "NaN",
                Self::NegativeZero => "-0",
                Self::Infinity => "Infinity",
                Self::NegativeInfinity => "-Infinity",
            }
        }
    }

    impl crate::FromValue for SpecialNumber {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "NaN" => Ok(Self::NaN),
                "-0" => Ok(Self::NegativeZero),
                "Infinity" => Ok(Self::Infinity),
                "-Infinity" => Ok(Self::NegativeInfinity),
                _ => Err(crate::err("invalid SpecialNumber")),
            }
        }
    }

    impl crate::ToValue for SpecialNumber {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.StackFrame`
    #[derive(Clone)]
    pub struct StackFrame {
        pub column_number: crate::JsUint,
        pub function_name: String,
        pub line_number: crate::JsUint,
        pub url: String,
    }

    impl crate::FromValue for StackFrame {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                column_number: crate::req_parse(map, "columnNumber")?,
                function_name: crate::req_parse(map, "functionName")?,
                line_number: crate::req_parse(map, "lineNumber")?,
                url: crate::req_parse(map, "url")?,
            })
        }
    }

    impl crate::ToValue for StackFrame {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "columnNumber", &self.column_number);
            crate::put_val(&mut map, "functionName", &self.function_name);
            crate::put_val(&mut map, "lineNumber", &self.line_number);
            crate::put_val(&mut map, "url", &self.url);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.StackTrace`
    #[derive(Clone)]
    pub struct StackTrace {
        pub call_frames: Vec<StackFrame>,
    }

    impl crate::FromValue for StackTrace {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                call_frames: crate::req_parse(map, "callFrames")?,
            })
        }
    }

    impl crate::ToValue for StackTrace {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "callFrames", &self.call_frames);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.StringValue`
    #[derive(Clone)]
    pub struct StringValue {
        pub r#type: StringValueType,
        pub value: String,
    }

    impl crate::FromValue for StringValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    impl crate::ToValue for StringValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.StringValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StringValueType {
        String,
    }

    impl StringValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::String => "string",
            }
        }
    }

    impl crate::FromValue for StringValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "string" => Ok(Self::String),
                _ => Err(crate::err("invalid StringValueType")),
            }
        }
    }

    impl crate::ToValue for StringValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SymbolRemoteValue`
    #[derive(Clone)]
    pub struct SymbolRemoteValue {
        pub r#type: SymbolRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for SymbolRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for SymbolRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.SymbolRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SymbolRemoteValueType {
        Symbol,
    }

    impl SymbolRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Symbol => "symbol",
            }
        }
    }

    impl crate::FromValue for SymbolRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "symbol" => Ok(Self::Symbol),
                _ => Err(crate::err("invalid SymbolRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for SymbolRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.Target`
    #[derive(Clone)]
    pub enum Target {
        ContextTarget(ContextTarget),
        RealmTarget(RealmTarget),
    }

    impl crate::FromValue for Target {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.get("context").is_some() {
                return crate::FromValue::from_value(value).map(Self::ContextTarget);
            }
            if value.get("realm").is_some() {
                return crate::FromValue::from_value(value).map(Self::RealmTarget);
            }
            Err(crate::err("invalid Target"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.TypedArrayRemoteValue`
    #[derive(Clone)]
    pub struct TypedArrayRemoteValue {
        pub r#type: TypedArrayRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for TypedArrayRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for TypedArrayRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.TypedArrayRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum TypedArrayRemoteValueType {
        Typedarray,
    }

    impl TypedArrayRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Typedarray => "typedarray",
            }
        }
    }

    impl crate::FromValue for TypedArrayRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "typedarray" => Ok(Self::Typedarray),
                _ => Err(crate::err("invalid TypedArrayRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for TypedArrayRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.UndefinedValue`
    #[derive(Clone)]
    pub struct UndefinedValue {
        pub r#type: UndefinedValueType,
    }

    impl crate::FromValue for UndefinedValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
            })
        }
    }

    impl crate::ToValue for UndefinedValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.UndefinedValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum UndefinedValueType {
        Undefined,
    }

    impl UndefinedValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Undefined => "undefined",
            }
        }
    }

    impl crate::FromValue for UndefinedValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "undefined" => Ok(Self::Undefined),
                _ => Err(crate::err("invalid UndefinedValueType")),
            }
        }
    }

    impl crate::ToValue for UndefinedValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WeakMapRemoteValue`
    #[derive(Clone)]
    pub struct WeakMapRemoteValue {
        pub r#type: WeakMapRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for WeakMapRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for WeakMapRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WeakMapRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WeakMapRemoteValueType {
        Weakmap,
    }

    impl WeakMapRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Weakmap => "weakmap",
            }
        }
    }

    impl crate::FromValue for WeakMapRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "weakmap" => Ok(Self::Weakmap),
                _ => Err(crate::err("invalid WeakMapRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for WeakMapRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WeakSetRemoteValue`
    #[derive(Clone)]
    pub struct WeakSetRemoteValue {
        pub r#type: WeakSetRemoteValueType,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for WeakSetRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for WeakSetRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WeakSetRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WeakSetRemoteValueType {
        Weakset,
    }

    impl WeakSetRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Weakset => "weakset",
            }
        }
    }

    impl crate::FromValue for WeakSetRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "weakset" => Ok(Self::Weakset),
                _ => Err(crate::err("invalid WeakSetRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for WeakSetRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WindowProxyProperties`
    #[derive(Clone)]
    pub struct WindowProxyProperties {
        pub context: crate::browsing_context::BrowsingContext,
    }

    impl crate::FromValue for WindowProxyProperties {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                context: crate::req_parse(map, "context")?,
            })
        }
    }

    impl crate::ToValue for WindowProxyProperties {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WindowProxyRemoteValue`
    #[derive(Clone)]
    pub struct WindowProxyRemoteValue {
        pub r#type: WindowProxyRemoteValueType,
        pub value: WindowProxyProperties,
        pub handle: Option<Handle>,
        pub internal_id: Option<InternalId>,
    }

    impl crate::FromValue for WindowProxyRemoteValue {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
                handle: crate::opt_parse(map, "handle")?,
                internal_id: crate::opt_parse(map, "internalId")?,
            })
        }
    }

    impl crate::ToValue for WindowProxyRemoteValue {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "value", &self.value);
            crate::put_opt(&mut map, "handle", self.handle.as_ref());
            crate::put_opt(&mut map, "internalId", self.internal_id.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WindowProxyRemoteValue#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WindowProxyRemoteValueType {
        Window,
    }

    impl WindowProxyRemoteValueType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Window => "window",
            }
        }
    }

    impl crate::FromValue for WindowProxyRemoteValueType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "window" => Ok(Self::Window),
                _ => Err(crate::err("invalid WindowProxyRemoteValueType")),
            }
        }
    }

    impl crate::ToValue for WindowProxyRemoteValueType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WindowRealmInfo`
    #[derive(Clone)]
    pub struct WindowRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: WindowRealmInfoType,
        pub context: crate::browsing_context::BrowsingContext,
        pub user_context: Option<crate::browser::UserContext>,
        pub sandbox: Option<String>,
    }

    impl crate::ToValue for WindowRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            crate::put_val(&mut map, "context", &self.context);
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "sandbox", self.sandbox.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WindowRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WindowRealmInfoType {
        Window,
    }

    impl WindowRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Window => "window",
            }
        }
    }

    impl crate::ToValue for WindowRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WorkerRealmInfo`
    #[derive(Clone)]
    pub struct WorkerRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: WorkerRealmInfoType,
    }

    impl crate::ToValue for WorkerRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WorkerRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WorkerRealmInfoType {
        Worker,
    }

    impl WorkerRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Worker => "worker",
            }
        }
    }

    impl crate::ToValue for WorkerRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WorkletRealmInfo`
    #[derive(Clone)]
    pub struct WorkletRealmInfo {
        pub realm: Realm,
        pub origin: String,
        pub r#type: WorkletRealmInfoType,
    }

    impl crate::ToValue for WorkletRealmInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "realm", &self.realm);
            crate::put_val(&mut map, "origin", &self.origin);
            crate::put_val(&mut map, "type", &self.r#type);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.WorkletRealmInfo#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum WorkletRealmInfoType {
        Worklet,
    }

    impl WorkletRealmInfoType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Worklet => "worklet",
            }
        }
    }

    impl crate::ToValue for WorkletRealmInfoType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.addPreloadScript`
    #[derive(Clone, Copy)]
    pub struct AddPreloadScript;

    impl crate::Method for AddPreloadScript {
        const NAME: &'static str = "script.addPreloadScript";
        type Params = AddPreloadScriptParameters;
        type Result = AddPreloadScriptResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.callFunction`
    #[derive(Clone, Copy)]
    pub struct CallFunction;

    impl crate::Method for CallFunction {
        const NAME: &'static str = "script.callFunction";
        type Params = CallFunctionParameters;
        type Result = CallFunctionResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.disown`
    #[derive(Clone, Copy)]
    pub struct Disown;

    impl crate::Method for Disown {
        const NAME: &'static str = "script.disown";
        type Params = DisownParameters;
        type Result = DisownResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.evaluate`
    #[derive(Clone, Copy)]
    pub struct Evaluate;

    impl crate::Method for Evaluate {
        const NAME: &'static str = "script.evaluate";
        type Params = EvaluateParameters;
        type Result = EvaluateResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.getRealms`
    #[derive(Clone, Copy)]
    pub struct GetRealms;

    impl crate::Method for GetRealms {
        const NAME: &'static str = "script.getRealms";
        type Params = GetRealmsParameters;
        type Result = GetRealmsResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.removePreloadScript`
    #[derive(Clone, Copy)]
    pub struct RemovePreloadScript;

    impl crate::Method for RemovePreloadScript {
        const NAME: &'static str = "script.removePreloadScript";
        type Params = RemovePreloadScriptParameters;
        type Result = RemovePreloadScriptResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.message`
    #[derive(Clone, Copy)]
    pub struct Message;

    impl crate::EventMethod for Message {
        const METHOD: &'static str = "script.message";
        type Params = MessageParameters;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.realmCreated`
    #[derive(Clone, Copy)]
    pub struct RealmCreated;

    impl crate::EventMethod for RealmCreated {
        const METHOD: &'static str = "script.realmCreated";
        type Params = RealmInfo;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.realmDestroyed`
    #[derive(Clone, Copy)]
    pub struct RealmDestroyed;

    impl crate::EventMethod for RealmDestroyed {
        const METHOD: &'static str = "script.realmDestroyed";
        type Params = RealmDestroyedParameters;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.addPreloadScript`
        AddPreloadScript(AddPreloadScriptParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.callFunction`
        CallFunction(CallFunctionParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.disown`
        Disown(DisownParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.evaluate`
        Evaluate(EvaluateParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.getRealms`
        GetRealms(GetRealmsParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-script> — `script.removePreloadScript`
        RemovePreloadScript(RemovePreloadScriptParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "script.addPreloadScript" => crate::FromValue::from_value(params).map(Self::AddPreloadScript).map_err(crate::CommandError::InvalidParams),
                "script.callFunction" => crate::FromValue::from_value(params).map(Self::CallFunction).map_err(crate::CommandError::InvalidParams),
                "script.disown" => crate::FromValue::from_value(params).map(Self::Disown).map_err(crate::CommandError::InvalidParams),
                "script.evaluate" => crate::FromValue::from_value(params).map(Self::Evaluate).map_err(crate::CommandError::InvalidParams),
                "script.getRealms" => crate::FromValue::from_value(params).map(Self::GetRealms).map_err(crate::CommandError::InvalidParams),
                "script.removePreloadScript" => crate::FromValue::from_value(params).map(Self::RemovePreloadScript).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod session {
    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.AutodetectProxyConfiguration`
    #[derive(Clone)]
    pub struct AutodetectProxyConfiguration {
        pub proxy_type: AutodetectProxyConfigurationProxyType,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for AutodetectProxyConfiguration {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                proxy_type: crate::req_parse(map, "proxyType")?,
                extensible: crate::parse_rest_values(map, &["proxyType"]),
            })
        }
    }

    impl crate::ToValue for AutodetectProxyConfiguration {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "proxyType", &self.proxy_type);
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.AutodetectProxyConfiguration#ProxyType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum AutodetectProxyConfigurationProxyType {
        Autodetect,
    }

    impl AutodetectProxyConfigurationProxyType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Autodetect => "autodetect",
            }
        }
    }

    impl crate::FromValue for AutodetectProxyConfigurationProxyType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "autodetect" => Ok(Self::Autodetect),
                _ => Err(crate::err("invalid AutodetectProxyConfigurationProxyType")),
            }
        }
    }

    impl crate::ToValue for AutodetectProxyConfigurationProxyType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.CapabilitiesRequest`
    #[derive(Clone, Default)]
    pub struct CapabilitiesRequest {
        pub always_match: Option<CapabilityRequest>,
        pub first_match: Option<Vec<CapabilityRequest>>,
    }

    impl crate::FromValue for CapabilitiesRequest {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                always_match: crate::opt_parse(map, "alwaysMatch")?,
                first_match: crate::opt_parse(map, "firstMatch")?,
            })
        }
    }

    impl crate::ToValue for CapabilitiesRequest {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "alwaysMatch", self.always_match.as_ref());
            crate::put_opt(&mut map, "firstMatch", self.first_match.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.CapabilityRequest`
    #[derive(Clone, Default)]
    pub struct CapabilityRequest {
        pub accept_insecure_certs: Option<bool>,
        pub browser_name: Option<String>,
        pub browser_version: Option<String>,
        pub platform_name: Option<String>,
        pub proxy: Option<ProxyConfiguration>,
        pub unhandled_prompt_behavior: Option<UserPromptHandler>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for CapabilityRequest {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                accept_insecure_certs: crate::opt_parse(map, "acceptInsecureCerts")?,
                browser_name: crate::opt_parse(map, "browserName")?,
                browser_version: crate::opt_parse(map, "browserVersion")?,
                platform_name: crate::opt_parse(map, "platformName")?,
                proxy: crate::opt_parse(map, "proxy")?,
                unhandled_prompt_behavior: crate::opt_parse(map, "unhandledPromptBehavior")?,
                extensible: crate::parse_rest_values(map, &["acceptInsecureCerts", "browserName", "browserVersion", "platformName", "proxy", "unhandledPromptBehavior"]),
            })
        }
    }

    impl crate::ToValue for CapabilityRequest {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "acceptInsecureCerts", self.accept_insecure_certs.as_ref());
            crate::put_opt(&mut map, "browserName", self.browser_name.as_ref());
            crate::put_opt(&mut map, "browserVersion", self.browser_version.as_ref());
            crate::put_opt(&mut map, "platformName", self.platform_name.as_ref());
            crate::put_opt(&mut map, "proxy", self.proxy.as_ref());
            crate::put_opt(&mut map, "unhandledPromptBehavior", self.unhandled_prompt_behavior.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.CapabilityResponse`
    #[derive(Clone)]
    pub struct CapabilityResponse {
        pub accept_insecure_certs: bool,
        pub browser_name: String,
        pub browser_version: String,
        pub platform_name: String,
        pub set_window_rect: bool,
        pub user_agent: String,
        pub proxy: Option<ProxyConfiguration>,
        pub unhandled_prompt_behavior: Option<UserPromptHandler>,
        pub web_socket_url: Option<String>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for CapabilityResponse {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                accept_insecure_certs: crate::req_parse(map, "acceptInsecureCerts")?,
                browser_name: crate::req_parse(map, "browserName")?,
                browser_version: crate::req_parse(map, "browserVersion")?,
                platform_name: crate::req_parse(map, "platformName")?,
                set_window_rect: crate::req_parse(map, "setWindowRect")?,
                user_agent: crate::req_parse(map, "userAgent")?,
                proxy: crate::opt_parse(map, "proxy")?,
                unhandled_prompt_behavior: crate::opt_parse(map, "unhandledPromptBehavior")?,
                web_socket_url: crate::opt_parse(map, "webSocketUrl")?,
                extensible: crate::parse_rest_values(map, &["acceptInsecureCerts", "browserName", "browserVersion", "platformName", "setWindowRect", "userAgent", "proxy", "unhandledPromptBehavior", "webSocketUrl"]),
            })
        }
    }

    impl crate::ToValue for CapabilityResponse {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "acceptInsecureCerts", &self.accept_insecure_certs);
            crate::put_val(&mut map, "browserName", &self.browser_name);
            crate::put_val(&mut map, "browserVersion", &self.browser_version);
            crate::put_val(&mut map, "platformName", &self.platform_name);
            crate::put_val(&mut map, "setWindowRect", &self.set_window_rect);
            crate::put_val(&mut map, "userAgent", &self.user_agent);
            crate::put_opt(&mut map, "proxy", self.proxy.as_ref());
            crate::put_opt(&mut map, "unhandledPromptBehavior", self.unhandled_prompt_behavior.as_ref());
            crate::put_opt(&mut map, "webSocketUrl", self.web_socket_url.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.DirectProxyConfiguration`
    #[derive(Clone)]
    pub struct DirectProxyConfiguration {
        pub proxy_type: DirectProxyConfigurationProxyType,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for DirectProxyConfiguration {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                proxy_type: crate::req_parse(map, "proxyType")?,
                extensible: crate::parse_rest_values(map, &["proxyType"]),
            })
        }
    }

    impl crate::ToValue for DirectProxyConfiguration {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "proxyType", &self.proxy_type);
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.DirectProxyConfiguration#ProxyType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum DirectProxyConfigurationProxyType {
        Direct,
    }

    impl DirectProxyConfigurationProxyType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Direct => "direct",
            }
        }
    }

    impl crate::FromValue for DirectProxyConfigurationProxyType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "direct" => Ok(Self::Direct),
                _ => Err(crate::err("invalid DirectProxyConfigurationProxyType")),
            }
        }
    }

    impl crate::ToValue for DirectProxyConfigurationProxyType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.EndResult`
    pub type EndResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.ManualProxyConfiguration`
    #[derive(Clone)]
    pub struct ManualProxyConfiguration {
        pub proxy_type: ManualProxyConfigurationProxyType,
        pub http_proxy: Option<String>,
        pub ssl_proxy: Option<String>,
        pub socks_proxy: Option<String>,
        pub socks_version: Option<ManualProxyConfigurationSocksVersion>,
        pub no_proxy: Option<Vec<String>>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for ManualProxyConfiguration {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                proxy_type: crate::req_parse(map, "proxyType")?,
                http_proxy: crate::opt_parse(map, "httpProxy")?,
                ssl_proxy: crate::opt_parse(map, "sslProxy")?,
                socks_proxy: crate::opt_parse(map, "socksProxy")?,
                socks_version: crate::opt_parse(map, "socksVersion")?,
                no_proxy: crate::opt_parse(map, "noProxy")?,
                extensible: crate::parse_rest_values(map, &["proxyType", "httpProxy", "sslProxy", "socksProxy", "socksVersion", "noProxy"]),
            })
        }
    }

    impl crate::ToValue for ManualProxyConfiguration {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "proxyType", &self.proxy_type);
            crate::put_opt(&mut map, "httpProxy", self.http_proxy.as_ref());
            crate::put_opt(&mut map, "sslProxy", self.ssl_proxy.as_ref());
            crate::put_opt(&mut map, "socksProxy", self.socks_proxy.as_ref());
            crate::put_opt(&mut map, "socksVersion", self.socks_version.as_ref());
            crate::put_opt(&mut map, "noProxy", self.no_proxy.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.ManualProxyConfiguration#ProxyType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ManualProxyConfigurationProxyType {
        Manual,
    }

    impl ManualProxyConfigurationProxyType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Manual => "manual",
            }
        }
    }

    impl crate::FromValue for ManualProxyConfigurationProxyType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "manual" => Ok(Self::Manual),
                _ => Err(crate::err("invalid ManualProxyConfigurationProxyType")),
            }
        }
    }

    impl crate::ToValue for ManualProxyConfigurationProxyType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.ManualProxyConfiguration#SocksVersion`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub struct ManualProxyConfigurationSocksVersion(u64);

    impl ManualProxyConfigurationSocksVersion {
        pub const MIN: u64 = 0;
        pub const MAX: u64 = 255;

        #[must_use]
        pub fn new(value: u64) -> Option<Self> {
            if value <= Self::MAX {
                Some(Self(value))
            } else {
                None
            }
        }

        #[must_use]
        pub fn saturating(value: u64) -> Self {
            Self(value.min(Self::MAX))
        }

        #[must_use]
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl crate::FromValue for ManualProxyConfigurationSocksVersion {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let value = crate::parse_integer(value)?;
            u64::try_from(value).ok().and_then(Self::new).ok_or_else(|| crate::err("ManualProxyConfigurationSocksVersion out of range"))
        }
    }

    impl crate::ToValue for ManualProxyConfigurationSocksVersion {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.NewParameters`
    #[derive(Clone)]
    pub struct NewParameters {
        pub capabilities: CapabilitiesRequest,
    }

    impl crate::FromValue for NewParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                capabilities: crate::req_parse(map, "capabilities")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.NewResult`
    #[derive(Clone)]
    pub struct NewResult {
        pub session_id: String,
        pub capabilities: CapabilityResponse,
    }

    impl crate::FromValue for NewResult {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                session_id: crate::req_parse(map, "sessionId")?,
                capabilities: crate::req_parse(map, "capabilities")?,
            })
        }
    }

    impl crate::ToValue for NewResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "sessionId", &self.session_id);
            crate::put_val(&mut map, "capabilities", &self.capabilities);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.PacProxyConfiguration`
    #[derive(Clone)]
    pub struct PacProxyConfiguration {
        pub proxy_type: PacProxyConfigurationProxyType,
        pub proxy_autoconfig_url: String,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for PacProxyConfiguration {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                proxy_type: crate::req_parse(map, "proxyType")?,
                proxy_autoconfig_url: crate::req_parse(map, "proxyAutoconfigUrl")?,
                extensible: crate::parse_rest_values(map, &["proxyType", "proxyAutoconfigUrl"]),
            })
        }
    }

    impl crate::ToValue for PacProxyConfiguration {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "proxyType", &self.proxy_type);
            crate::put_val(&mut map, "proxyAutoconfigUrl", &self.proxy_autoconfig_url);
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.PacProxyConfiguration#ProxyType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum PacProxyConfigurationProxyType {
        Pac,
    }

    impl PacProxyConfigurationProxyType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Pac => "pac",
            }
        }
    }

    impl crate::FromValue for PacProxyConfigurationProxyType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "pac" => Ok(Self::Pac),
                _ => Err(crate::err("invalid PacProxyConfigurationProxyType")),
            }
        }
    }

    impl crate::ToValue for PacProxyConfigurationProxyType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.ProxyConfiguration`
    #[derive(Clone)]
    pub enum ProxyConfiguration {
        AutodetectProxyConfiguration(AutodetectProxyConfiguration),
        DirectProxyConfiguration(DirectProxyConfiguration),
        ManualProxyConfiguration(ManualProxyConfiguration),
        PacProxyConfiguration(PacProxyConfiguration),
        SystemProxyConfiguration(SystemProxyConfiguration),
    }

    impl crate::FromValue for ProxyConfiguration {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("proxyType").and_then(serde_json::Value::as_str) {
                Some("autodetect") => crate::FromValue::from_value(value).map(Self::AutodetectProxyConfiguration),
                Some("direct") => crate::FromValue::from_value(value).map(Self::DirectProxyConfiguration),
                Some("manual") => crate::FromValue::from_value(value).map(Self::ManualProxyConfiguration),
                Some("pac") => crate::FromValue::from_value(value).map(Self::PacProxyConfiguration),
                Some("system") => crate::FromValue::from_value(value).map(Self::SystemProxyConfiguration),
                _ => Err(crate::err("invalid ProxyConfiguration")),
            }
        }
    }

    impl crate::ToValue for ProxyConfiguration {
        fn to_value(&self) -> serde_json::Value {
            match self {
                Self::AutodetectProxyConfiguration(value) => crate::ToValue::to_value(value),
                Self::DirectProxyConfiguration(value) => crate::ToValue::to_value(value),
                Self::ManualProxyConfiguration(value) => crate::ToValue::to_value(value),
                Self::PacProxyConfiguration(value) => crate::ToValue::to_value(value),
                Self::SystemProxyConfiguration(value) => crate::ToValue::to_value(value),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.StatusResult`
    #[derive(Clone)]
    pub struct StatusResult {
        pub ready: bool,
        pub message: String,
    }

    impl crate::ToValue for StatusResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "ready", &self.ready);
            crate::put_val(&mut map, "message", &self.message);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.SubscribeParameters`
    #[derive(Clone)]
    pub struct SubscribeParameters {
        pub events: crate::NonEmpty<String>,
        pub contexts: Option<crate::NonEmpty<crate::browsing_context::BrowsingContext>>,
        pub user_contexts: Option<crate::NonEmpty<crate::browser::UserContext>>,
    }

    impl crate::FromValue for SubscribeParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                events: crate::req_parse(map, "events")?,
                contexts: crate::opt_parse(map, "contexts")?,
                user_contexts: crate::opt_parse(map, "userContexts")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.SubscribeResult`
    #[derive(Clone)]
    pub struct SubscribeResult {
        pub subscription: Subscription,
    }

    impl crate::ToValue for SubscribeResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "subscription", &self.subscription);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.Subscription`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Subscription(pub String);

    impl crate::FromValue for Subscription {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Subscription {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.SystemProxyConfiguration`
    #[derive(Clone)]
    pub struct SystemProxyConfiguration {
        pub proxy_type: SystemProxyConfigurationProxyType,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for SystemProxyConfiguration {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                proxy_type: crate::req_parse(map, "proxyType")?,
                extensible: crate::parse_rest_values(map, &["proxyType"]),
            })
        }
    }

    impl crate::ToValue for SystemProxyConfiguration {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "proxyType", &self.proxy_type);
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.SystemProxyConfiguration#ProxyType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum SystemProxyConfigurationProxyType {
        System,
    }

    impl SystemProxyConfigurationProxyType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::System => "system",
            }
        }
    }

    impl crate::FromValue for SystemProxyConfigurationProxyType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "system" => Ok(Self::System),
                _ => Err(crate::err("invalid SystemProxyConfigurationProxyType")),
            }
        }
    }

    impl crate::ToValue for SystemProxyConfigurationProxyType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.UnsubscribeByAttributesRequest`
    #[derive(Clone)]
    pub struct UnsubscribeByAttributesRequest {
        pub events: crate::NonEmpty<String>,
    }

    impl crate::FromValue for UnsubscribeByAttributesRequest {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                events: crate::req_parse(map, "events")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.UnsubscribeByIDRequest`
    #[derive(Clone)]
    pub struct UnsubscribeByIdRequest {
        pub subscriptions: crate::NonEmpty<Subscription>,
    }

    impl crate::FromValue for UnsubscribeByIdRequest {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                subscriptions: crate::req_parse(map, "subscriptions")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.UnsubscribeParameters`
    #[derive(Clone)]
    pub enum UnsubscribeParameters {
        UnsubscribeByAttributesRequest(UnsubscribeByAttributesRequest),
        UnsubscribeByIdRequest(UnsubscribeByIdRequest),
    }

    impl crate::FromValue for UnsubscribeParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.get("subscriptions").is_some() {
                return crate::FromValue::from_value(value).map(Self::UnsubscribeByIdRequest);
            }
            if value.get("events").is_some() {
                return crate::FromValue::from_value(value).map(Self::UnsubscribeByAttributesRequest);
            }
            Err(crate::err("invalid UnsubscribeParameters"))
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.UnsubscribeResult`
    pub type UnsubscribeResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.UserPromptHandler`
    #[derive(Clone, Default)]
    pub struct UserPromptHandler {
        pub alert: Option<UserPromptHandlerType>,
        pub before_unload: Option<UserPromptHandlerType>,
        pub confirm: Option<UserPromptHandlerType>,
        pub default: Option<UserPromptHandlerType>,
        pub file: Option<UserPromptHandlerType>,
        pub prompt: Option<UserPromptHandlerType>,
    }

    impl crate::FromValue for UserPromptHandler {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                alert: crate::opt_parse(map, "alert")?,
                before_unload: crate::opt_parse(map, "beforeUnload")?,
                confirm: crate::opt_parse(map, "confirm")?,
                default: crate::opt_parse(map, "default")?,
                file: crate::opt_parse(map, "file")?,
                prompt: crate::opt_parse(map, "prompt")?,
            })
        }
    }

    impl crate::ToValue for UserPromptHandler {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "alert", self.alert.as_ref());
            crate::put_opt(&mut map, "beforeUnload", self.before_unload.as_ref());
            crate::put_opt(&mut map, "confirm", self.confirm.as_ref());
            crate::put_opt(&mut map, "default", self.default.as_ref());
            crate::put_opt(&mut map, "file", self.file.as_ref());
            crate::put_opt(&mut map, "prompt", self.prompt.as_ref());
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.UserPromptHandlerType`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum UserPromptHandlerType {
        Accept,
        Dismiss,
        Ignore,
    }

    impl UserPromptHandlerType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Accept => "accept",
                Self::Dismiss => "dismiss",
                Self::Ignore => "ignore",
            }
        }
    }

    impl crate::FromValue for UserPromptHandlerType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "accept" => Ok(Self::Accept),
                "dismiss" => Ok(Self::Dismiss),
                "ignore" => Ok(Self::Ignore),
                _ => Err(crate::err("invalid UserPromptHandlerType")),
            }
        }
    }

    impl crate::ToValue for UserPromptHandlerType {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.end`
    #[derive(Clone, Copy)]
    pub struct End;

    impl crate::Method for End {
        const NAME: &'static str = "session.end";
        type Params = crate::EmptyParams;
        type Result = EndResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.new`
    #[derive(Clone, Copy)]
    pub struct New;

    impl crate::Method for New {
        const NAME: &'static str = "session.new";
        type Params = NewParameters;
        type Result = NewResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.status`
    #[derive(Clone, Copy)]
    pub struct Status;

    impl crate::Method for Status {
        const NAME: &'static str = "session.status";
        type Params = crate::EmptyParams;
        type Result = StatusResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.subscribe`
    #[derive(Clone, Copy)]
    pub struct Subscribe;

    impl crate::Method for Subscribe {
        const NAME: &'static str = "session.subscribe";
        type Params = SubscribeParameters;
        type Result = SubscribeResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.unsubscribe`
    #[derive(Clone, Copy)]
    pub struct Unsubscribe;

    impl crate::Method for Unsubscribe {
        const NAME: &'static str = "session.unsubscribe";
        type Params = UnsubscribeParameters;
        type Result = UnsubscribeResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.end`
        End(crate::EmptyParams),
        /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.new`
        New(NewParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.status`
        Status(crate::EmptyParams),
        /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.subscribe`
        Subscribe(SubscribeParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-session> — `session.unsubscribe`
        Unsubscribe(UnsubscribeParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "session.end" => crate::FromValue::from_value(params).map(Self::End).map_err(crate::CommandError::InvalidParams),
                "session.new" => crate::FromValue::from_value(params).map(Self::New).map_err(crate::CommandError::InvalidParams),
                "session.status" => crate::FromValue::from_value(params).map(Self::Status).map_err(crate::CommandError::InvalidParams),
                "session.subscribe" => crate::FromValue::from_value(params).map(Self::Subscribe).map_err(crate::CommandError::InvalidParams),
                "session.unsubscribe" => crate::FromValue::from_value(params).map(Self::Unsubscribe).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod storage {
    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.BrowsingContextPartitionDescriptor`
    #[derive(Clone)]
    pub struct BrowsingContextPartitionDescriptor {
        pub r#type: BrowsingContextPartitionDescriptorType,
        pub context: crate::browsing_context::BrowsingContext,
    }

    impl crate::FromValue for BrowsingContextPartitionDescriptor {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                context: crate::req_parse(map, "context")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.BrowsingContextPartitionDescriptor#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum BrowsingContextPartitionDescriptorType {
        Context,
    }

    impl BrowsingContextPartitionDescriptorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Context => "context",
            }
        }
    }

    impl crate::FromValue for BrowsingContextPartitionDescriptorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "context" => Ok(Self::Context),
                _ => Err(crate::err("invalid BrowsingContextPartitionDescriptorType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.CookieFilter`
    #[derive(Clone, Default)]
    pub struct CookieFilter {
        pub name: Option<String>,
        pub value: Option<crate::network::BytesValue>,
        pub domain: Option<String>,
        pub path: Option<String>,
        pub size: Option<crate::JsUint>,
        pub http_only: Option<bool>,
        pub secure: Option<bool>,
        pub same_site: Option<crate::network::SameSite>,
        pub expiry: Option<crate::JsUint>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for CookieFilter {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::opt_parse(map, "name")?,
                value: crate::opt_parse(map, "value")?,
                domain: crate::opt_parse(map, "domain")?,
                path: crate::opt_parse(map, "path")?,
                size: crate::opt_parse(map, "size")?,
                http_only: crate::opt_parse(map, "httpOnly")?,
                secure: crate::opt_parse(map, "secure")?,
                same_site: crate::opt_parse(map, "sameSite")?,
                expiry: crate::opt_parse(map, "expiry")?,
                extensible: crate::parse_rest_values(map, &["name", "value", "domain", "path", "size", "httpOnly", "secure", "sameSite", "expiry"]),
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.DeleteCookiesParameters`
    #[derive(Clone, Default)]
    pub struct DeleteCookiesParameters {
        pub filter: Option<CookieFilter>,
        pub partition: Option<PartitionDescriptor>,
    }

    impl crate::FromValue for DeleteCookiesParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                filter: crate::opt_parse(map, "filter")?,
                partition: crate::opt_parse(map, "partition")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.DeleteCookiesResult`
    #[derive(Clone)]
    pub struct DeleteCookiesResult {
        pub partition_key: PartitionKey,
    }

    impl crate::ToValue for DeleteCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "partitionKey", &self.partition_key);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.GetCookiesParameters`
    #[derive(Clone, Default)]
    pub struct GetCookiesParameters {
        pub filter: Option<CookieFilter>,
        pub partition: Option<PartitionDescriptor>,
    }

    impl crate::FromValue for GetCookiesParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                filter: crate::opt_parse(map, "filter")?,
                partition: crate::opt_parse(map, "partition")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.GetCookiesResult`
    #[derive(Clone)]
    pub struct GetCookiesResult {
        pub cookies: Vec<crate::network::Cookie>,
        pub partition_key: PartitionKey,
    }

    impl crate::ToValue for GetCookiesResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "cookies", &self.cookies);
            crate::put_val(&mut map, "partitionKey", &self.partition_key);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.PartialCookie`
    #[derive(Clone)]
    pub struct PartialCookie {
        pub name: String,
        pub value: crate::network::BytesValue,
        pub domain: String,
        pub path: Option<String>,
        pub http_only: Option<bool>,
        pub secure: Option<bool>,
        pub same_site: Option<crate::network::SameSite>,
        pub expiry: Option<crate::JsUint>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for PartialCookie {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                name: crate::req_parse(map, "name")?,
                value: crate::req_parse(map, "value")?,
                domain: crate::req_parse(map, "domain")?,
                path: crate::opt_parse(map, "path")?,
                http_only: crate::opt_parse(map, "httpOnly")?,
                secure: crate::opt_parse(map, "secure")?,
                same_site: crate::opt_parse(map, "sameSite")?,
                expiry: crate::opt_parse(map, "expiry")?,
                extensible: crate::parse_rest_values(map, &["name", "value", "domain", "path", "httpOnly", "secure", "sameSite", "expiry"]),
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.PartitionDescriptor`
    #[derive(Clone)]
    pub enum PartitionDescriptor {
        BrowsingContextPartitionDescriptor(BrowsingContextPartitionDescriptor),
        StorageKeyPartitionDescriptor(StorageKeyPartitionDescriptor),
    }

    impl crate::FromValue for PartitionDescriptor {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("context") => crate::FromValue::from_value(value).map(Self::BrowsingContextPartitionDescriptor),
                Some("storageKey") => crate::FromValue::from_value(value).map(Self::StorageKeyPartitionDescriptor),
                _ => Err(crate::err("invalid PartitionDescriptor")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.PartitionKey`
    #[derive(Clone, Default)]
    pub struct PartitionKey {
        pub user_context: Option<String>,
        pub source_origin: Option<String>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::ToValue for PartitionKey {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_opt(&mut map, "userContext", self.user_context.as_ref());
            crate::put_opt(&mut map, "sourceOrigin", self.source_origin.as_ref());
            crate::extend_map(&mut map, &self.extensible);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.SetCookieParameters`
    #[derive(Clone)]
    pub struct SetCookieParameters {
        pub cookie: PartialCookie,
        pub partition: Option<PartitionDescriptor>,
    }

    impl crate::FromValue for SetCookieParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                cookie: crate::req_parse(map, "cookie")?,
                partition: crate::opt_parse(map, "partition")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.SetCookieResult`
    #[derive(Clone)]
    pub struct SetCookieResult {
        pub partition_key: PartitionKey,
    }

    impl crate::ToValue for SetCookieResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "partitionKey", &self.partition_key);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.StorageKeyPartitionDescriptor`
    #[derive(Clone)]
    pub struct StorageKeyPartitionDescriptor {
        pub r#type: StorageKeyPartitionDescriptorType,
        pub user_context: Option<String>,
        pub source_origin: Option<String>,
        pub extensible: serde_json::Map<String, serde_json::Value>,
    }

    impl crate::FromValue for StorageKeyPartitionDescriptor {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                user_context: crate::opt_parse(map, "userContext")?,
                source_origin: crate::opt_parse(map, "sourceOrigin")?,
                extensible: crate::parse_rest_values(map, &["type", "userContext", "sourceOrigin"]),
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.StorageKeyPartitionDescriptor#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum StorageKeyPartitionDescriptorType {
        StorageKey,
    }

    impl StorageKeyPartitionDescriptorType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::StorageKey => "storageKey",
            }
        }
    }

    impl crate::FromValue for StorageKeyPartitionDescriptorType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "storageKey" => Ok(Self::StorageKey),
                _ => Err(crate::err("invalid StorageKeyPartitionDescriptorType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.deleteCookies`
    #[derive(Clone, Copy)]
    pub struct DeleteCookies;

    impl crate::Method for DeleteCookies {
        const NAME: &'static str = "storage.deleteCookies";
        type Params = DeleteCookiesParameters;
        type Result = DeleteCookiesResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.getCookies`
    #[derive(Clone, Copy)]
    pub struct GetCookies;

    impl crate::Method for GetCookies {
        const NAME: &'static str = "storage.getCookies";
        type Params = GetCookiesParameters;
        type Result = GetCookiesResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.setCookie`
    #[derive(Clone, Copy)]
    pub struct SetCookie;

    impl crate::Method for SetCookie {
        const NAME: &'static str = "storage.setCookie";
        type Params = SetCookieParameters;
        type Result = SetCookieResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.deleteCookies`
        DeleteCookies(DeleteCookiesParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.getCookies`
        GetCookies(GetCookiesParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-storage> — `storage.setCookie`
        SetCookie(SetCookieParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "storage.deleteCookies" => crate::FromValue::from_value(params).map(Self::DeleteCookies).map_err(crate::CommandError::InvalidParams),
                "storage.getCookies" => crate::FromValue::from_value(params).map(Self::GetCookies).map_err(crate::CommandError::InvalidParams),
                "storage.setCookie" => crate::FromValue::from_value(params).map(Self::SetCookie).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod tinybrowser_extension_test {
    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.ConfigureParameters`
    #[derive(Clone, Default)]
    pub struct ConfigureParameters {
        pub custom_arg: Option<String>,
        pub test_server_port: Option<crate::JsUint>,
        pub test_data_directory: Option<String>,
    }

    impl crate::FromValue for ConfigureParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                custom_arg: crate::opt_parse(map, "customArg")?,
                test_server_port: crate::opt_parse(map, "testServerPort")?,
                test_data_directory: crate::opt_parse(map, "testDataDirectory")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.ConfigureResult`
    pub type ConfigureResult = crate::EmptyResult;

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.FinishedParameters`
    #[derive(Clone)]
    pub struct FinishedParameters {
        pub test_name: String,
        pub passed: bool,
        pub remaining_tests: crate::JsUint,
        pub assertion_description: String,
        pub message: crate::Nullable<String>,
    }

    impl crate::ToValue for FinishedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "testName", &self.test_name);
            crate::put_val(&mut map, "passed", &self.passed);
            crate::put_val(&mut map, "remainingTests", &self.remaining_tests);
            crate::put_val(&mut map, "assertionDescription", &self.assertion_description);
            crate::put_val(&mut map, "message", &self.message);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.LogParameters`
    #[derive(Clone)]
    pub struct LogParameters {
        pub message: String,
    }

    impl crate::ToValue for LogParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "message", &self.message);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.MessageParameters`
    #[derive(Clone)]
    pub struct MessageParameters {
        pub id: crate::JsUint,
        pub message: String,
    }

    impl crate::ToValue for MessageParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "message", &self.message);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.ReplyMessageParameters`
    #[derive(Clone)]
    pub struct ReplyMessageParameters {
        pub id: crate::JsUint,
        pub response: Option<String>,
        pub error: Option<String>,
    }

    impl crate::FromValue for ReplyMessageParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                id: crate::req_parse(map, "id")?,
                response: crate::opt_parse(map, "response")?,
                error: crate::opt_parse(map, "error")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.ReplyMessageResult`
    pub type ReplyMessageResult = crate::EmptyResult;

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.ResultParameters`
    #[derive(Clone)]
    pub struct ResultParameters {
        pub passed: bool,
        pub message: crate::Nullable<String>,
    }

    impl crate::ToValue for ResultParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "passed", &self.passed);
            crate::put_val(&mut map, "message", &self.message);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.ScriptResultParameters`
    #[derive(Clone)]
    pub struct ScriptResultParameters {
        pub result: serde_json::Value,
    }

    impl crate::ToValue for ScriptResultParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "result", &self.result);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.SendMessageParameters`
    #[derive(Clone)]
    pub struct SendMessageParameters {
        pub extension: String,
        pub message: String,
        pub last_message: bool,
    }

    impl crate::FromValue for SendMessageParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extension: crate::req_parse(map, "extension")?,
                message: crate::req_parse(map, "message")?,
                last_message: crate::req_parse(map, "lastMessage")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.SendMessageResult`
    pub type SendMessageResult = crate::EmptyResult;

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.extensionTest.StartedParameters`
    #[derive(Clone)]
    pub struct StartedParameters {
        pub test_name: String,
    }

    impl crate::ToValue for StartedParameters {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "testName", &self.test_name);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.configure`
    #[derive(Clone, Copy)]
    pub struct Configure;

    impl crate::Method for Configure {
        const NAME: &'static str = "tinybrowser:extensionTest.configure";
        type Params = ConfigureParameters;
        type Result = ConfigureResult;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.replyMessage`
    #[derive(Clone, Copy)]
    pub struct ReplyMessage;

    impl crate::Method for ReplyMessage {
        const NAME: &'static str = "tinybrowser:extensionTest.replyMessage";
        type Params = ReplyMessageParameters;
        type Result = ReplyMessageResult;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.sendMessage`
    #[derive(Clone, Copy)]
    pub struct SendMessage;

    impl crate::Method for SendMessage {
        const NAME: &'static str = "tinybrowser:extensionTest.sendMessage";
        type Params = SendMessageParameters;
        type Result = SendMessageResult;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.finished`
    #[derive(Clone, Copy)]
    pub struct Finished;

    impl crate::EventMethod for Finished {
        const METHOD: &'static str = "tinybrowser:extensionTest.finished";
        type Params = FinishedParameters;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.log`
    #[derive(Clone, Copy)]
    pub struct Log;

    impl crate::EventMethod for Log {
        const METHOD: &'static str = "tinybrowser:extensionTest.log";
        type Params = LogParameters;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.message`
    #[derive(Clone, Copy)]
    pub struct Message;

    impl crate::EventMethod for Message {
        const METHOD: &'static str = "tinybrowser:extensionTest.message";
        type Params = MessageParameters;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.result`
    #[derive(Clone, Copy)]
    pub struct Result;

    impl crate::EventMethod for Result {
        const METHOD: &'static str = "tinybrowser:extensionTest.result";
        type Params = ResultParameters;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.scriptResult`
    #[derive(Clone, Copy)]
    pub struct ScriptResult;

    impl crate::EventMethod for ScriptResult {
        const METHOD: &'static str = "tinybrowser:extensionTest.scriptResult";
        type Params = ScriptResultParameters;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.started`
    #[derive(Clone, Copy)]
    pub struct Started;

    impl crate::EventMethod for Started {
        const METHOD: &'static str = "tinybrowser:extensionTest.started";
        type Params = StartedParameters;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.configure`
        Configure(ConfigureParameters),
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.replyMessage`
        ReplyMessage(ReplyMessageParameters),
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:extensionTest.sendMessage`
        SendMessage(SendMessageParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "tinybrowser:extensionTest.configure" => crate::FromValue::from_value(params).map(Self::Configure).map_err(crate::CommandError::InvalidParams),
                "tinybrowser:extensionTest.replyMessage" => crate::FromValue::from_value(params).map(Self::ReplyMessage).map_err(crate::CommandError::InvalidParams),
                "tinybrowser:extensionTest.sendMessage" => crate::FromValue::from_value(params).map(Self::SendMessage).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod tinybrowser_web_extension {
    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ActionStateParameters`
    #[derive(Clone)]
    pub struct ActionStateParameters {
        pub extension: String,
        pub tab: Option<crate::JsUint>,
    }

    impl crate::FromValue for ActionStateParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extension: crate::req_parse(map, "extension")?,
                tab: crate::opt_parse(map, "tab")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ActionStateResult`
    #[derive(Clone)]
    pub struct ActionStateResult {
        pub extension: String,
        pub tab: crate::Nullable<crate::JsUint>,
        pub badge_text: String,
        pub badge_background_color: crate::Nullable<(crate::JsUint, crate::JsUint, crate::JsUint, crate::JsUint)>,
        pub badge_text_color: crate::Nullable<(crate::JsUint, crate::JsUint, crate::JsUint, crate::JsUint)>,
        pub title: crate::Nullable<String>,
        pub popup: crate::Nullable<String>,
        pub enabled: bool,
    }

    impl crate::ToValue for ActionStateResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "extension", &self.extension);
            crate::put_val(&mut map, "tab", &self.tab);
            crate::put_val(&mut map, "badgeText", &self.badge_text);
            crate::put_val(&mut map, "badgeBackgroundColor", &self.badge_background_color);
            crate::put_val(&mut map, "badgeTextColor", &self.badge_text_color);
            crate::put_val(&mut map, "title", &self.title);
            crate::put_val(&mut map, "popup", &self.popup);
            crate::put_val(&mut map, "enabled", &self.enabled);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionArchivePath`
    #[derive(Clone)]
    pub struct ExtensionArchivePath {
        pub r#type: ExtensionArchivePathType,
        pub path: String,
    }

    impl crate::FromValue for ExtensionArchivePath {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                path: crate::req_parse(map, "path")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionArchivePath#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionArchivePathType {
        ArchivePath,
    }

    impl ExtensionArchivePathType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ArchivePath => "archivePath",
            }
        }
    }

    impl crate::FromValue for ExtensionArchivePathType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "archivePath" => Ok(Self::ArchivePath),
                _ => Err(crate::err("invalid ExtensionArchivePathType")),
            }
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionBase64`
    #[derive(Clone)]
    pub struct ExtensionBase64 {
        pub r#type: ExtensionBase64Type,
        pub value: String,
    }

    impl crate::FromValue for ExtensionBase64 {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionBase64#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionBase64Type {
        Base64,
    }

    impl ExtensionBase64Type {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Base64 => "base64",
            }
        }
    }

    impl crate::FromValue for ExtensionBase64Type {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "base64" => Ok(Self::Base64),
                _ => Err(crate::err("invalid ExtensionBase64Type")),
            }
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionData`
    #[derive(Clone)]
    pub enum ExtensionData {
        ExtensionPath(ExtensionPath),
        ExtensionArchivePath(ExtensionArchivePath),
        ExtensionBase64(ExtensionBase64),
        ExtensionWebStore(ExtensionWebStore),
    }

    impl crate::FromValue for ExtensionData {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("path") => crate::FromValue::from_value(value).map(Self::ExtensionPath),
                Some("archivePath") => crate::FromValue::from_value(value).map(Self::ExtensionArchivePath),
                Some("base64") => crate::FromValue::from_value(value).map(Self::ExtensionBase64),
                Some("webStore") => crate::FromValue::from_value(value).map(Self::ExtensionWebStore),
                _ => Err(crate::err("invalid ExtensionData")),
            }
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionInfo`
    #[derive(Clone)]
    pub struct ExtensionInfo {
        pub id: String,
        pub name: String,
        pub version: String,
        pub lifetime: ExtensionInfoLifetime,
        pub source: ExtensionInfoSource,
    }

    impl crate::ToValue for ExtensionInfo {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "id", &self.id);
            crate::put_val(&mut map, "name", &self.name);
            crate::put_val(&mut map, "version", &self.version);
            crate::put_val(&mut map, "lifetime", &self.lifetime);
            crate::put_val(&mut map, "source", &self.source);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionInfo#Lifetime`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionInfoLifetime {
        Persistent,
        Session,
    }

    impl ExtensionInfoLifetime {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Persistent => "persistent",
                Self::Session => "session",
            }
        }
    }

    impl crate::ToValue for ExtensionInfoLifetime {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionInfo#Source`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionInfoSource {
        Unpacked,
        Archive,
        WebStore,
    }

    impl ExtensionInfoSource {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Unpacked => "unpacked",
                Self::Archive => "archive",
                Self::WebStore => "webStore",
            }
        }
    }

    impl crate::ToValue for ExtensionInfoSource {
        fn to_value(&self) -> serde_json::Value {
            crate::str_value(self.as_str())
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionPath`
    #[derive(Clone)]
    pub struct ExtensionPath {
        pub r#type: ExtensionPathType,
        pub path: String,
    }

    impl crate::FromValue for ExtensionPath {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                path: crate::req_parse(map, "path")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionPath#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionPathType {
        Path,
    }

    impl ExtensionPathType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Path => "path",
            }
        }
    }

    impl crate::FromValue for ExtensionPathType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "path" => Ok(Self::Path),
                _ => Err(crate::err("invalid ExtensionPathType")),
            }
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionWebStore`
    #[derive(Clone)]
    pub struct ExtensionWebStore {
        pub r#type: ExtensionWebStoreType,
        pub id: String,
    }

    impl crate::FromValue for ExtensionWebStore {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                id: crate::req_parse(map, "id")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ExtensionWebStore#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionWebStoreType {
        WebStore,
    }

    impl ExtensionWebStoreType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::WebStore => "webStore",
            }
        }
    }

    impl crate::FromValue for ExtensionWebStoreType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "webStore" => Ok(Self::WebStore),
                _ => Err(crate::err("invalid ExtensionWebStoreType")),
            }
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.GetExtensionsResult`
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

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.Grant`
    #[derive(Clone)]
    pub enum Grant {
        Declared,
        ListedGrant(ListedGrant),
    }

    impl crate::FromValue for Grant {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            if value.as_str() == Some("declared") {
                return Ok(Self::Declared);
            }
            if let Ok(parsed) = crate::FromValue::from_value(value) {
                return Ok(Self::ListedGrant(parsed));
            }
            Err(crate::err("invalid Grant"))
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.InstallParameters`
    #[derive(Clone)]
    pub struct InstallParameters {
        pub extension_data: ExtensionData,
        pub grant: Grant,
    }

    impl crate::FromValue for InstallParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extension_data: crate::req_parse(map, "extensionData")?,
                grant: crate::req_parse(map, "grant")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.InstallResult`
    #[derive(Clone)]
    pub struct InstallResult {
        pub extension: String,
    }

    impl crate::ToValue for InstallResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "extension", &self.extension);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.ListedGrant`
    #[derive(Clone)]
    pub struct ListedGrant {
        pub permissions: Vec<String>,
        pub host_permissions: Vec<String>,
    }

    impl crate::FromValue for ListedGrant {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                permissions: crate::req_parse(map, "permissions")?,
                host_permissions: crate::req_parse(map, "hostPermissions")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.TriggerActionParameters`
    #[derive(Clone)]
    pub struct TriggerActionParameters {
        pub extension: String,
        pub context: String,
    }

    impl crate::FromValue for TriggerActionParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extension: crate::req_parse(map, "extension")?,
                context: crate::req_parse(map, "context")?,
            })
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser.webExtension.TriggerActionResult`
    #[derive(Clone)]
    pub struct TriggerActionResult {
        pub context: crate::Nullable<String>,
    }

    impl crate::ToValue for TriggerActionResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "context", &self.context);
            serde_json::Value::Object(map)
        }
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.actionState`
    #[derive(Clone, Copy)]
    pub struct ActionState;

    impl crate::Method for ActionState {
        const NAME: &'static str = "tinybrowser:webExtension.actionState";
        type Params = ActionStateParameters;
        type Result = ActionStateResult;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.getExtensions`
    #[derive(Clone, Copy)]
    pub struct GetExtensions;

    impl crate::Method for GetExtensions {
        const NAME: &'static str = "tinybrowser:webExtension.getExtensions";
        type Params = crate::EmptyParams;
        type Result = GetExtensionsResult;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.install`
    #[derive(Clone, Copy)]
    pub struct Install;

    impl crate::Method for Install {
        const NAME: &'static str = "tinybrowser:webExtension.install";
        type Params = InstallParameters;
        type Result = InstallResult;
    }

    /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.triggerAction`
    #[derive(Clone, Copy)]
    pub struct TriggerAction;

    impl crate::Method for TriggerAction {
        const NAME: &'static str = "tinybrowser:webExtension.triggerAction";
        type Params = TriggerActionParameters;
        type Result = TriggerActionResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.actionState`
        ActionState(ActionStateParameters),
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.getExtensions`
        GetExtensions(crate::EmptyParams),
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.install`
        Install(InstallParameters),
        /// <https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/sdk/vendor/webdriver-bidi/tinybrowser.cddl> — `tinybrowser:webExtension.triggerAction`
        TriggerAction(TriggerActionParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "tinybrowser:webExtension.actionState" => crate::FromValue::from_value(params).map(Self::ActionState).map_err(crate::CommandError::InvalidParams),
                "tinybrowser:webExtension.getExtensions" => crate::FromValue::from_value(params).map(Self::GetExtensions).map_err(crate::CommandError::InvalidParams),
                "tinybrowser:webExtension.install" => crate::FromValue::from_value(params).map(Self::Install).map_err(crate::CommandError::InvalidParams),
                "tinybrowser:webExtension.triggerAction" => crate::FromValue::from_value(params).map(Self::TriggerAction).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
pub mod web_extension {
    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.Extension`
    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub struct Extension(pub String);

    impl crate::FromValue for Extension {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            crate::FromValue::from_value(value).map(Self)
        }
    }

    impl crate::ToValue for Extension {
        fn to_value(&self) -> serde_json::Value {
            crate::ToValue::to_value(&self.0)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionArchivePath`
    #[derive(Clone)]
    pub struct ExtensionArchivePath {
        pub r#type: ExtensionArchivePathType,
        pub path: String,
    }

    impl crate::FromValue for ExtensionArchivePath {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                path: crate::req_parse(map, "path")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionArchivePath#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionArchivePathType {
        ArchivePath,
    }

    impl ExtensionArchivePathType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ArchivePath => "archivePath",
            }
        }
    }

    impl crate::FromValue for ExtensionArchivePathType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "archivePath" => Ok(Self::ArchivePath),
                _ => Err(crate::err("invalid ExtensionArchivePathType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionBase64Encoded`
    #[derive(Clone)]
    pub struct ExtensionBase64Encoded {
        pub r#type: ExtensionBase64EncodedType,
        pub value: String,
    }

    impl crate::FromValue for ExtensionBase64Encoded {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                value: crate::req_parse(map, "value")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionBase64Encoded#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionBase64EncodedType {
        Base64,
    }

    impl ExtensionBase64EncodedType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Base64 => "base64",
            }
        }
    }

    impl crate::FromValue for ExtensionBase64EncodedType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "base64" => Ok(Self::Base64),
                _ => Err(crate::err("invalid ExtensionBase64EncodedType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionData`
    #[derive(Clone)]
    pub enum ExtensionData {
        ExtensionArchivePath(ExtensionArchivePath),
        ExtensionBase64Encoded(ExtensionBase64Encoded),
        ExtensionPath(ExtensionPath),
    }

    impl crate::FromValue for ExtensionData {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("archivePath") => crate::FromValue::from_value(value).map(Self::ExtensionArchivePath),
                Some("base64") => crate::FromValue::from_value(value).map(Self::ExtensionBase64Encoded),
                Some("path") => crate::FromValue::from_value(value).map(Self::ExtensionPath),
                _ => Err(crate::err("invalid ExtensionData")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionPath`
    #[derive(Clone)]
    pub struct ExtensionPath {
        pub r#type: ExtensionPathType,
        pub path: String,
    }

    impl crate::FromValue for ExtensionPath {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                r#type: crate::req_parse(map, "type")?,
                path: crate::req_parse(map, "path")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.ExtensionPath#Type`
    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum ExtensionPathType {
        Path,
    }

    impl ExtensionPathType {
        #[must_use]
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Path => "path",
            }
        }
    }

    impl crate::FromValue for ExtensionPathType {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            match crate::as_str(value)? {
                "path" => Ok(Self::Path),
                _ => Err(crate::err("invalid ExtensionPathType")),
            }
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.InstallParameters`
    #[derive(Clone)]
    pub struct InstallParameters {
        pub extension_data: ExtensionData,
    }

    impl crate::FromValue for InstallParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extension_data: crate::req_parse(map, "extensionData")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.InstallResult`
    #[derive(Clone)]
    pub struct InstallResult {
        pub extension: Extension,
    }

    impl crate::ToValue for InstallResult {
        fn to_value(&self) -> serde_json::Value {
            let mut map = serde_json::Map::new();
            crate::put_val(&mut map, "extension", &self.extension);
            serde_json::Value::Object(map)
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.UninstallParameters`
    #[derive(Clone)]
    pub struct UninstallParameters {
        pub extension: Extension,
    }

    impl crate::FromValue for UninstallParameters {
        fn from_value(value: &serde_json::Value) -> core::result::Result<Self, crate::ParseError> {
            let map = crate::as_object(value)?;
            Ok(Self {
                extension: crate::req_parse(map, "extension")?,
            })
        }
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.UninstallResult`
    pub type UninstallResult = crate::EmptyResult;

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.install`
    #[derive(Clone, Copy)]
    pub struct Install;

    impl crate::Method for Install {
        const NAME: &'static str = "webExtension.install";
        type Params = InstallParameters;
        type Result = InstallResult;
    }

    /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.uninstall`
    #[derive(Clone, Copy)]
    pub struct Uninstall;

    impl crate::Method for Uninstall {
        const NAME: &'static str = "webExtension.uninstall";
        type Params = UninstallParameters;
        type Result = UninstallResult;
    }

    #[derive(Clone)]
    pub enum Command {
        /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.install`
        Install(InstallParameters),
        /// <https://w3c.github.io/webdriver-bidi/#module-webExtension> — `webExtension.uninstall`
        Uninstall(UninstallParameters),
    }

    impl Command {
        pub(crate) fn parse(method: &str, params: &serde_json::Value) -> core::result::Result<Self, crate::CommandError> {
            match method {
                "webExtension.install" => crate::FromValue::from_value(params).map(Self::Install).map_err(crate::CommandError::InvalidParams),
                "webExtension.uninstall" => crate::FromValue::from_value(params).map(Self::Uninstall).map_err(crate::CommandError::InvalidParams),
                _ => Err(crate::CommandError::UnknownCommand),
            }
        }
    }
}

#[rustfmt::skip]
#[derive(Clone)]
pub enum Command {
    Browser(browser::Command),
    BrowsingContext(browsing_context::Command),
    Emulation(emulation::Command),
    Input(input::Command),
    Network(network::Command),
    Permissions(permissions::Command),
    Script(script::Command),
    Session(session::Command),
    Storage(storage::Command),
    TinybrowserExtensionTest(tinybrowser_extension_test::Command),
    TinybrowserWebExtension(tinybrowser_web_extension::Command),
    WebExtension(web_extension::Command),
}

#[rustfmt::skip]
impl Command {
    /// <https://w3c.github.io/webdriver-bidi/#handle-an-incoming-message>
    pub fn parse(method: &str, params: &serde_json::Value) -> Result<Self, CommandError> {
        match method.rsplit_once('.').map(|(module, _)| module) {
            Some("browser") => browser::Command::parse(method, params).map(Self::Browser),
            Some("browsingContext") => browsing_context::Command::parse(method, params).map(Self::BrowsingContext),
            Some("emulation") => emulation::Command::parse(method, params).map(Self::Emulation),
            Some("input") => input::Command::parse(method, params).map(Self::Input),
            Some("network") => network::Command::parse(method, params).map(Self::Network),
            Some("permissions") => permissions::Command::parse(method, params).map(Self::Permissions),
            Some("script") => script::Command::parse(method, params).map(Self::Script),
            Some("session") => session::Command::parse(method, params).map(Self::Session),
            Some("storage") => storage::Command::parse(method, params).map(Self::Storage),
            Some("tinybrowser:extensionTest") => tinybrowser_extension_test::Command::parse(method, params).map(Self::TinybrowserExtensionTest),
            Some("tinybrowser:webExtension") => tinybrowser_web_extension::Command::parse(method, params).map(Self::TinybrowserWebExtension),
            Some("webExtension") => web_extension::Command::parse(method, params).map(Self::WebExtension),
            _ => Err(CommandError::UnknownCommand),
        }
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `CommandResponse`
#[derive(Clone)]
pub struct CommandResponse<R> {
    pub r#type: CommandResponseType,
    pub id: JsUint,
    pub result: R,
    pub extensible: serde_json::Map<String, serde_json::Value>,
}

#[rustfmt::skip]
impl<R: crate::ToValue> crate::ToValue for CommandResponse<R> {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        crate::put(&mut map, "type", self.r#type.to_value());
        crate::put(&mut map, "id", self.id.to_value());
        crate::put(&mut map, "result", self.result.to_value());
        crate::extend_map(&mut map, &self.extensible);
        serde_json::Value::Object(map)
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `CommandResponse.type`
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub enum CommandResponseType {
    Success,
}

#[rustfmt::skip]
impl CommandResponseType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
        }
    }
}

#[rustfmt::skip]
impl crate::ToValue for CommandResponseType {
    fn to_value(&self) -> serde_json::Value {
        crate::str_value(self.as_str())
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `ErrorResponse`
#[derive(Clone)]
pub struct ErrorResponse {
    pub r#type: ErrorResponseType,
    pub id: Nullable<JsUint>,
    pub error: ErrorCode,
    pub message: String,
    pub stacktrace: Option<String>,
    pub extensible: serde_json::Map<String, serde_json::Value>,
}

#[rustfmt::skip]
impl crate::ToValue for ErrorResponse {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        crate::put_val(&mut map, "type", &self.r#type);
        crate::put_val(&mut map, "id", &self.id);
        crate::put_val(&mut map, "error", &self.error);
        crate::put_val(&mut map, "message", &self.message);
        crate::put_opt(&mut map, "stacktrace", self.stacktrace.as_ref());
        crate::extend_map(&mut map, &self.extensible);
        serde_json::Value::Object(map)
    }
}

#[rustfmt::skip]
impl crate::FromValue for ErrorResponse {
    fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
        let map = crate::as_object(value)?;
        Ok(Self {
            r#type: crate::req_parse(map, "type")?,
            id: crate::req_parse(map, "id")?,
            error: crate::req_parse(map, "error")?,
            message: crate::req_parse(map, "message")?,
            stacktrace: crate::opt_parse(map, "stacktrace")?,
            extensible: crate::parse_rest_values(map, &["type", "id", "error", "message", "stacktrace"]),
        })
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `ErrorResponse.type`
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub enum ErrorResponseType {
    Error,
}

#[rustfmt::skip]
impl ErrorResponseType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
        }
    }
}

#[rustfmt::skip]
impl crate::ToValue for ErrorResponseType {
    fn to_value(&self) -> serde_json::Value {
        crate::str_value(self.as_str())
    }
}

#[rustfmt::skip]
impl crate::FromValue for ErrorResponseType {
    fn from_value(value: &serde_json::Value) -> Result<Self, crate::ParseError> {
        match crate::as_str(value)? {
            "error" => Ok(Self::Error),
            _ => Err(crate::err("invalid ErrorResponseType")),
        }
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `Event`
#[derive(Clone)]
pub struct Event<P> {
    pub r#type: EventType,
    pub method: String,
    pub params: P,
    pub extensible: serde_json::Map<String, serde_json::Value>,
}

#[rustfmt::skip]
impl<P: crate::ToValue> crate::ToValue for Event<P> {
    fn to_value(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        crate::put(&mut map, "type", self.r#type.to_value());
        crate::put(&mut map, "method", self.method.to_value());
        crate::put(&mut map, "params", self.params.to_value());
        crate::extend_map(&mut map, &self.extensible);
        serde_json::Value::Object(map)
    }
}

#[rustfmt::skip]
/// <https://w3c.github.io/webdriver-bidi/#protocol> — `Event.type`
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub enum EventType {
    Event,
}

#[rustfmt::skip]
impl EventType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
        }
    }
}

#[rustfmt::skip]
impl crate::ToValue for EventType {
    fn to_value(&self) -> serde_json::Value {
        crate::str_value(self.as_str())
    }
}

pub trait FromValue: Sized {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError>;
}

pub trait ToValue {
    #[must_use]
    fn to_value(&self) -> serde_json::Value;
}

#[derive(Debug)]
pub struct ParseError(String);

impl core::fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

/// <https://w3c.github.io/webdriver-bidi/#commands>
pub trait Method {
    const NAME: &'static str;
    type Params: FromValue;
    type Result: ToValue;
}

/// <https://w3c.github.io/webdriver-bidi/#events>
pub trait EventMethod {
    const METHOD: &'static str;
    type Params: ToValue;
}

/// <https://w3c.github.io/webdriver-bidi/#handle-an-incoming-message>
#[derive(Debug)]
pub enum CommandError {
    UnknownCommand,
    InvalidParams(ParseError),
}

/// <https://www.rfc-editor.org/rfc/rfc8610#section-2.2.2> — `T / null`: a present null, distinct from a missing field
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Nullable<T> {
    Null,
    Value(T),
}

impl<T: ToValue> ToValue for Nullable<T> {
    fn to_value(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Value(value) => value.to_value(),
        }
    }
}

impl<T: FromValue> FromValue for Nullable<T> {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        if value.is_null() {
            Ok(Self::Null)
        } else {
            T::from_value(value).map(Self::Value)
        }
    }
}

/// <https://www.rfc-editor.org/rfc/rfc8610#section-3.2> — `[+T]`: one or more
#[derive(Clone, Eq, Hash, PartialEq)]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    #[must_use]
    pub fn new(items: Vec<T>) -> Option<Self> {
        if items.is_empty() {
            None
        } else {
            Some(Self(items))
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }

    #[must_use]
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T: ToValue> ToValue for NonEmpty<T> {
    fn to_value(&self) -> serde_json::Value {
        self.0.to_value()
    }
}

impl<T: FromValue> FromValue for NonEmpty<T> {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        let items = Vec::<T>::from_value(value)?;
        Self::new(items).ok_or_else(|| err("expected at least one element"))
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

impl FromValue for u64 {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        value
            .as_u64()
            .ok_or_else(|| err("expected an unsigned integer"))
    }
}

impl FromValue for f64 {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        parse_f64(value)
    }
}

impl FromValue for serde_json::Value {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        Ok(value.clone())
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        if value.is_null() {
            Ok(None)
        } else {
            T::from_value(value).map(Some)
        }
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

impl<T: FromValue> FromValue for (T,) {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        let items = as_array_len(value, 1)?;
        Ok((T::from_value(&items[0])?,))
    }
}

impl<A: FromValue, B: FromValue> FromValue for (A, B) {
    fn from_value(value: &serde_json::Value) -> Result<Self, ParseError> {
        let items = as_array_len(value, 2)?;
        Ok((A::from_value(&items[0])?, B::from_value(&items[1])?))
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

impl ToValue for u64 {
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

impl<T: ToValue> ToValue for Option<T> {
    fn to_value(&self) -> serde_json::Value {
        match self {
            Some(value) => value.to_value(),
            None => serde_json::Value::Null,
        }
    }
}

impl<T: ToValue> ToValue for [T] {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Array(self.iter().map(ToValue::to_value).collect())
    }
}

impl<T: ToValue> ToValue for Vec<T> {
    fn to_value(&self) -> serde_json::Value {
        self.as_slice().to_value()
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

impl<T: ToValue> ToValue for (T,) {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Array(vec![self.0.to_value()])
    }
}

impl<A: ToValue, B: ToValue> ToValue for (A, B) {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Array(vec![self.0.to_value(), self.1.to_value()])
    }
}

impl<A: ToValue, B: ToValue, C: ToValue, D: ToValue> ToValue for (A, B, C, D) {
    fn to_value(&self) -> serde_json::Value {
        serde_json::Value::Array(vec![
            self.0.to_value(),
            self.1.to_value(),
            self.2.to_value(),
            self.3.to_value(),
        ])
    }
}

/// <https://w3c.github.io/webdriver-bidi/#transport>
/// <https://tc39.es/ecma262/#sec-numeric-types-number-tostring> — an integral Number serializes without a fraction, as JSON.stringify writes it
pub fn to_json<T: serde::Serialize>(value: &T) -> serde_json::Result<String> {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, JsNumberFormatter);
    value.serialize(&mut serializer)?;
    String::from_utf8(out).map_err(<serde_json::Error as serde::ser::Error>::custom)
}

struct JsNumberFormatter;

impl serde_json::ser::Formatter for JsNumberFormatter {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "an f64 with no fraction and a magnitude below 2^53 is an exact integer"
    )]
    fn write_f64<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        value: f64,
    ) -> std::io::Result<()> {
        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
            serde_json::ser::CompactFormatter.write_i64(writer, value as i64)
        } else {
            serde_json::ser::CompactFormatter.write_f64(writer, value)
        }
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

// https://www.rfc-editor.org/rfc/rfc8610#section-3.5.1 — a CDDL map matches a JSON object, never an array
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
fn as_array_len(value: &serde_json::Value, len: usize) -> Result<&[serde_json::Value], ParseError> {
    let items = value.as_array().ok_or_else(|| err("expected an array"))?;
    if items.len() != len {
        return Err(err("unexpected tuple length"));
    }
    Ok(items)
}

#[inline(never)]
fn req_parse<T: FromValue>(
    map: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<T, ParseError> {
    let value = map.get(name).ok_or_else(|| missing_field(name))?;
    T::from_value(value)
}

// https://www.rfc-editor.org/rfc/rfc8610#section-3.2 — an optional field that is present must match its type, so null only where the type allows null
#[inline(never)]
fn opt_parse<T: FromValue>(
    map: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<Option<T>, ParseError> {
    match map.get(name) {
        Some(value) => T::from_value(value).map(Some),
        None => Ok(None),
    }
}

#[inline(never)]
fn reject_unknown(
    map: &serde_json::Map<String, serde_json::Value>,
    known: &[&str],
) -> Result<(), ParseError> {
    for key in map.keys() {
        if !known.contains(&key.as_str()) {
            return Err(err("unknown field"));
        }
    }
    Ok(())
}

#[inline(never)]
fn parse_rest_values(
    map: &serde_json::Map<String, serde_json::Value>,
    known: &[&str],
) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    for (key, value) in map {
        if !known.contains(&key.as_str()) {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}

fn parse_rest_map<T: FromValue>(
    map: &serde_json::Map<String, serde_json::Value>,
    known: &[&str],
) -> Result<std::collections::BTreeMap<String, T>, ParseError> {
    let mut out = std::collections::BTreeMap::new();
    for (key, value) in map {
        if !known.contains(&key.as_str()) {
            out.insert(key.clone(), T::from_value(value)?);
        }
    }
    Ok(out)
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
fn extend_map(
    map: &mut serde_json::Map<String, serde_json::Value>,
    extra: &serde_json::Map<String, serde_json::Value>,
) {
    for (key, value) in extra {
        map.insert(key.clone(), value.clone());
    }
}

fn extend_btree<T: ToValue>(
    map: &mut serde_json::Map<String, serde_json::Value>,
    extra: &std::collections::BTreeMap<String, T>,
) {
    for (key, value) in extra {
        map.insert(key.clone(), value.to_value());
    }
}

#[inline(never)]
fn str_value(value: &str) -> serde_json::Value {
    serde_json::Value::String(value.to_owned())
}

#[inline(never)]
fn parse_f64(value: &serde_json::Value) -> Result<f64, ParseError> {
    value.as_f64().ok_or_else(|| err("expected a number"))
}

// https://www.rfc-editor.org/rfc/rfc8610#section-3.8.1 — an integer range matches a JSON number with no fraction, as Chromium and Firefox read `640.0`
#[expect(
    clippy::cast_possible_truncation,
    reason = "an f64 with no fraction and a magnitude below 2^53 is an exact integer"
)]
#[inline(never)]
fn parse_integer(value: &serde_json::Value) -> Result<i128, ParseError> {
    if let Some(value) = value.as_i64() {
        Ok(i128::from(value))
    } else if let Some(value) = value.as_u64() {
        Ok(i128::from(value))
    } else if let Some(value) = value.as_f64() {
        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
            Ok(value as i128)
        } else {
            Err(err("expected an integer"))
        }
    } else {
        Err(err("expected an integer"))
    }
}
