// https://developer.chrome.com/docs/extensions/reference/permissions-list

macro_rules! permissions {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Permission {
            $($variant),+
        }

        impl Permission {
            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }

            #[must_use]
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }
        }

        pub const ALL_PERMISSIONS: &[Permission] = &[$(Permission::$variant),+];

        impl std::fmt::Display for Permission {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.name())
            }
        }
    };
}

permissions! {
    AccessibilityFeaturesModify => "accessibilityFeatures.modifyAccessibilityFeatures",
    AccessibilityFeaturesRead => "accessibilityFeatures.readAccessibilityFeatures",
    ActiveTab => "activeTab",
    Alarms => "alarms",
    Audio => "audio",
    Background => "background",
    Bookmarks => "bookmarks",
    BrowsingData => "browsingData",
    CertificateProvider => "certificateProvider",
    ClipboardRead => "clipboardRead",
    ClipboardWrite => "clipboardWrite",
    ContentSettings => "contentSettings",
    ContextMenus => "contextMenus",
    Cookies => "cookies",
    Debugger => "debugger",
    DeclarativeContent => "declarativeContent",
    DeclarativeNetRequest => "declarativeNetRequest",
    DeclarativeNetRequestFeedback => "declarativeNetRequestFeedback",
    DeclarativeNetRequestWithHostAccess => "declarativeNetRequestWithHostAccess",
    DesktopCapture => "desktopCapture",
    DisplaySource => "displaySource",
    Dns => "dns",
    DocumentScan => "documentScan",
    Dom => "dom",
    Downloads => "downloads",
    DownloadsOpen => "downloads.open",
    EnterpriseDeviceAttributes => "enterprise.deviceAttributes",
    EnterpriseHardwarePlatform => "enterprise.hardwarePlatform",
    EnterpriseNetworkingAttributes => "enterprise.networkingAttributes",
    EnterprisePlatformKeys => "enterprise.platformKeys",
    Favicon => "favicon",
    FileBrowserHandler => "fileBrowserHandler",
    FileSystemProvider => "fileSystemProvider",
    FontSettings => "fontSettings",
    Gcm => "gcm",
    Geolocation => "geolocation",
    History => "history",
    Identity => "identity",
    IdentityEmail => "identity.email",
    Idle => "idle",
    KeyboardLock => "keyboardLock",
    Management => "management",
    NativeMessaging => "nativeMessaging",
    Notifications => "notifications",
    Offscreen => "offscreen",
    PageCapture => "pageCapture",
    PlatformKeys => "platformKeys",
    Power => "power",
    PrinterProvider => "printerProvider",
    Printing => "printing",
    Privacy => "privacy",
    Processes => "processes",
    Proxy => "proxy",
    ReadingList => "readingList",
    Scripting => "scripting",
    Search => "search",
    Sessions => "sessions",
    SidePanel => "sidePanel",
    SignedInDevices => "signedInDevices",
    Storage => "storage",
    SystemCpu => "system.cpu",
    SystemDisplay => "system.display",
    SystemMemory => "system.memory",
    SystemStorage => "system.storage",
    TabCapture => "tabCapture",
    TabGroups => "tabGroups",
    Tabs => "tabs",
    TopSites => "topSites",
    Tts => "tts",
    TtsEngine => "ttsEngine",
    UnlimitedStorage => "unlimitedStorage",
    UserScripts => "userScripts",
    VpnProvider => "vpnProvider",
    Wallpaper => "wallpaper",
    WebAuthenticationProxy => "webAuthenticationProxy",
    WebNavigation => "webNavigation",
    WebRequest => "webRequest",
    WebRequestAuthProvider => "webRequestAuthProvider",
    WebRequestBlocking => "webRequestBlocking",
}
