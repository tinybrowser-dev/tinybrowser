use std::sync::Arc;

use ::extensions::{Debuggee, DetachReason, ExtensionApiEvent, ExtensionId, StructuredValue};
use serde_json::{Value, json};
use url::Url;

use super::api::ExtensionApi;
use crate::actor::TabId;

// https://developer.chrome.com/docs/extensions/reference/api/debugger — the browser owns the extension-facing session; the transport owns the protocol connection below it.
pub trait DebuggerTransport: Send + Sync {
    fn attach(
        &self,
        tab: TabId,
        extension: ExtensionId,
        request_id: u64,
        sink: Arc<dyn DebuggerSink>,
    ) -> Result<(), String>;
    fn detach(&self, tab: TabId, extension: ExtensionId, request_id: u64) -> Result<(), String>;
    fn send(
        &self,
        tab: TabId,
        extension: ExtensionId,
        request_id: u64,
        session_id: Option<&str>,
        method: &str,
        params: Option<&Value>,
    ) -> Result<(), String>;
    fn targets(&self, request_id: u64, sink: Arc<dyn DebuggerSink>);
    fn attached_client(&self, tab: TabId) -> Option<ExtensionId>;
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/render_frame_devtools_agent_host.cc — ForceDetachRestrictedSessions: the session ends before the restricted document can answer it.
    fn force_detach(&self, tab: TabId, extension: ExtensionId, reason: DetachReason);
    fn detach_extension(&self, extension: ExtensionId);
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#event-onEvent — a transport reports protocol messages and their replies without naming an extension.
pub trait DebuggerSink: Send + Sync {
    fn debugger_event(&self, method: &str, params: Option<Value>, session_id: Option<&str>);
    fn command_result(&self, request_id: u64, result: Option<Value>, error: Option<String>);
    fn detached(&self, reason: DetachReason);
}

pub(crate) struct ExtensionDebuggerSink {
    api: Arc<ExtensionApi>,
    extension: ExtensionId,
    target: Debuggee,
}

impl ExtensionDebuggerSink {
    pub(crate) fn new(api: Arc<ExtensionApi>, extension: ExtensionId, target: Debuggee) -> Self {
        Self {
            api,
            extension,
            target,
        }
    }
}

impl DebuggerSink for ExtensionDebuggerSink {
    fn debugger_event(&self, method: &str, params: Option<Value>, session_id: Option<&str>) {
        let event = ExtensionApiEvent::Debugger(::extensions::DebuggerApiEvent::Event {
            target: self.target.clone(),
            session_id: session_id.map(ToOwned::to_owned),
            method: method.to_owned(),
            params: params.map(|params| StructuredValue::from_json(&params)),
        });
        let _delivered = self.api.broadcast(self.extension, None, &event);
    }

    fn command_result(&self, request_id: u64, result: Option<Value>, error: Option<String>) {
        let event = ExtensionApiEvent::Debugger(::extensions::DebuggerApiEvent::CommandResult {
            request_id,
            result: result.map(|result| StructuredValue::from_json(&result)),
            error,
        });
        let _delivered = self.api.broadcast(self.extension, None, &event);
    }

    fn detached(&self, reason: DetachReason) {
        let event = ExtensionApiEvent::Debugger(::extensions::DebuggerApiEvent::Detach {
            target: self.target.clone(),
            reason,
        });
        let _delivered = self.api.broadcast(self.extension, None, &event);
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — kFileUrlsRequireFileAccess
const FILE_URLS_REQUIRE_FILE_ACCESS: &str =
    "Cannot navigate to a file URL without local file access.";
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_constants.h
const CANNOT_ACCESS_CHROME_URL: &str = "Cannot access a chrome:// URL";
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_constants.h
const CANNOT_ACCESS_EXTENSION_URL: &str =
    "Cannot access a chrome-extension:// URL of different extension";
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_constants.h
const CANNOT_ACCESS_PAGE: &str = "Cannot access contents of the page. Extension manifest must request permission to access the respective host.";
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_constants.h
const CANNOT_SCRIPT_GALLERY: &str = "The extensions gallery cannot be scripted.";
// https://source.chromium.org/chromium/chromium/src/+/main:content/public/common/url_constants.cc — kUnreachableWebDataURL
const UNREACHABLE_WEB_DATA_URL: &str = "chrome-error://chromewebdata/";
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — kValidSchemes
const VALID_SCHEMES: [&str; 11] = [
    "http",
    "https",
    "file",
    "ftp",
    "chrome",
    web_origin::EXTENSION_SCHEME,
    "filesystem",
    "ws",
    "wss",
    "data",
    "uuid-in-package",
];
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_urls.cc — kChromeWebstoreBaseURL and kNewChromeWebstoreBaseURL
const WEBSTORE_HOSTS: [&str; 2] = ["chrome.google.com", "chromewebstore.google.com"];

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/page_handler.cc — Response::ServerError
const SERVER_ERROR: i64 = -32000;
// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/target_handler.cc — Response::InvalidParams
const INVALID_PARAMS: i64 = -32602;
// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/target_handler.cc — kNotAllowedError
const NOT_ALLOWED: &str = "Not allowed";

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — ExtensionDevToolsClientHost: the extension a session acts for and the permissions it holds; IsTrusted() is false for every extension but Perfetto, which this engine does not ship.
pub(crate) struct DebuggerClient {
    extension: ExtensionId,
    tab_permission: bool,
}

impl DebuggerClient {
    pub(crate) fn new(extension: ExtensionId, tab_permission: bool) -> Self {
        Self {
            extension,
            tab_permission,
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — ExtensionMayAttachToWebContents then ExtensionMayAttachToRenderFrameHost: the committed URL, the pending URL, then every frame in the tree.
    pub(crate) fn may_attach_to_tab<'a>(
        &self,
        committed: &str,
        pending: Option<&str>,
        frames: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), String> {
        self.may_attach_to_url(committed)?;
        if let Some(pending) = pending {
            self.may_attach_to_url(pending)?;
        }
        for frame in frames {
            self.may_attach_to_url_or_inner_url(frame)?;
        }
        Ok(())
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — ExtensionMayAttachToURLOrInnerURL; a cid: frame only exists under a file: page, which is refused first.
    pub(crate) fn may_attach_to_url_or_inner_url(&self, url: &str) -> Result<(), String> {
        self.may_attach_to_url(url)?;
        if let Some(inner) = inner_url(url) {
            self.may_attach_to_url(inner.as_str())?;
        }
        Ok(())
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — ExtensionMayAttachToURL
    fn may_attach_to_url(&self, url: &str) -> Result<(), String> {
        if url.is_empty() || url == "about:" {
            return Ok(());
        }
        let parsed = Url::parse(url).ok();
        if parsed.as_ref().is_some_and(is_about_blank) || url == UNREACHABLE_WEB_DATA_URL {
            return Ok(());
        }
        let restriction = parsed.and_then(|parsed| {
            if parsed.scheme() == "blob" {
                origin_url(&parsed)
            } else {
                Some(parsed)
            }
        });
        let Some(restriction) = restriction else {
            return Err(self.cannot_access_page(url));
        };
        if restriction.scheme() == web_origin::EXTENSION_SCHEME && !self.owns(&restriction) {
            return Err(CANNOT_ACCESS_EXTENSION_URL.to_owned());
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — util::AllowFileAccess; this engine has no per-extension file access switch, so it is always off.
        if restriction.scheme() == "file" {
            return Err(FILE_URLS_REQUIRE_FILE_ACCESS.to_owned());
        }
        self.is_restricted_url(&restriction)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/permissions/permissions_data.cc — PermissionsData::IsRestrictedUrl; no component extension runs here, so CanExecuteScriptEverywhere never applies, and no policy delegate is installed.
    fn is_restricted_url(&self, url: &Url) -> Result<(), String> {
        if !VALID_SCHEMES.contains(&url.scheme())
            && url.as_str() != "about:blank"
            && url.as_str() != "about:srcdoc"
        {
            return Err(self.cannot_access_page(url.as_str()));
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/common/extensions/chrome_extensions_client.cc — IsScriptableURL
        if is_webstore_domain(url) {
            return Err(CANNOT_SCRIPT_GALLERY.to_owned());
        }
        if url.scheme() == "chrome" {
            return Err(CANNOT_ACCESS_CHROME_URL.to_owned());
        }
        if url.scheme() == web_origin::EXTENSION_SCHEME && !self.owns(url) {
            return Err(CANNOT_ACCESS_EXTENSION_URL.to_owned());
        }
        Ok(())
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/permissions/permissions_data.cc — kCannotAccessPageWithUrl names the URL only to an extension holding the "tabs" permission.
    fn cannot_access_page(&self, url: &str) -> String {
        if self.tab_permission {
            format!(
                "Cannot access contents of url \"{url}\". Extension manifest must request permission to access this host."
            )
        } else {
            CANNOT_ACCESS_PAGE.to_owned()
        }
    }

    fn owns(&self, url: &Url) -> bool {
        url.host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(&self.extension.to_string()))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — an extension client gets the protocol a regular, untrusted page session gets; the target's own handlers refuse what such a session may not do.
    pub(crate) fn check_command(
        &self,
        own_target: &str,
        method: &str,
        params: Option<&Value>,
    ) -> Result<(), String> {
        let string_param = |name: &str| {
            params
                .and_then(|params| params.get(name))
                .and_then(Value::as_str)
        };
        match method {
            "Page.navigate" => match string_param("url").and_then(|url| Url::parse(url).ok()) {
                Some(url) => self.check_navigation_allowed(&url),
                None => Ok(()),
            },
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/target_handler.cc — access_mode_ is kAutoAttachOnly for an untrusted client.
            "Target.setDiscoverTargets"
            | "Target.attachToTarget"
            | "Target.createTarget"
            | "Target.getTargets"
            | "Target.activateTarget"
            | "Target.loadTarget"
            | "Target.attachToBrowserTarget"
            | "Target.createBrowserContext"
            | "Target.getBrowserContexts"
            | "Target.disposeBrowserContext"
            | "Target.getDevToolsTarget"
            | "Target.openDevTools" => Err(protocol_error(SERVER_ERROR, NOT_ALLOWED)),
            "Target.exposeDevToolsProtocol" => Err(protocol_error(INVALID_PARAMS, NOT_ALLOWED)),
            "Target.autoAttachRelated" => Err(protocol_error(
                SERVER_ERROR,
                "Target.autoAttachRelated is only supported on the Browser target",
            )),
            "Target.getTargetInfo" => match string_param("targetId") {
                Some(target) if target != own_target => {
                    Err(protocol_error(SERVER_ERROR, NOT_ALLOWED))
                }
                Some(_) | None => Ok(()),
            },
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/target_handler.cc — CloseTarget also lets the client close targets it auto-attached; the browser does not see those sessions, so only the owner target passes here.
            "Target.closeTarget" => match string_param("targetId") {
                Some(target) if target == own_target => Ok(()),
                Some(_) | None => Err(protocol_error(SERVER_ERROR, NOT_ALLOWED)),
            },
            _ => Ok(()),
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/page_handler.cc — PageHandler::CheckNavigationAllowed; MayReadLocalFiles() is util::AllowFileAccess, always off here, and no page in this engine is WebUI.
    fn check_navigation_allowed(&self, url: &Url) -> Result<(), String> {
        let inner = if url.scheme() == "view-source" {
            Url::parse(url.path()).ok()
        } else {
            Some(url.clone())
        };
        let inner_scheme = inner.as_ref().map(Url::scheme);
        if inner_scheme == Some("file") {
            return Err(protocol_error(
                SERVER_ERROR,
                "Navigating to local URL is not allowed",
            ));
        }
        if matches!(inner_scheme, Some("chrome-untrusted" | "devtools")) {
            return Err(protocol_error(
                SERVER_ERROR,
                "Navigating to a URL with a privileged scheme is not allowed",
            ));
        }
        if self.may_attach_to_url_or_inner_url(url.as_str()).is_err()
            && let url::Origin::Tuple(scheme, ..) = web_origin::from_url(url)
            && !matches!(scheme.as_str(), "chrome" | "chrome-untrusted" | "devtools")
        {
            return Err(protocol_error(SERVER_ERROR, NOT_ALLOWED));
        }
        Ok(())
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — DebuggerSendCommandFunction::SendResponseBody: the error is the protocol error object written as JSON.
pub(crate) fn protocol_error(code: i64, message: &str) -> String {
    json!({"code": code, "message": message}).to_string()
}

// https://source.chromium.org/chromium/chromium/src/+/main:url/gurl.h — GURL::IsAboutBlank
fn is_about_blank(url: &Url) -> bool {
    url.scheme() == "about" && url.path() == "blank"
}

// https://source.chromium.org/chromium/chromium/src/+/main:url/gurl.h — GURL::inner_url is set for filesystem: URLs only.
fn inner_url(url: &str) -> Option<Url> {
    let parsed = Url::parse(url).ok()?;
    if parsed.scheme() != "filesystem" {
        return None;
    }
    Url::parse(parsed.path()).ok()
}

// https://url.spec.whatwg.org/#concept-url-origin — url::Origin::Create(url).GetURL(): an opaque origin has no URL.
fn origin_url(url: &Url) -> Option<Url> {
    let origin = web_origin::from_url(url);
    match origin {
        url::Origin::Tuple(..) => Url::parse(&web_origin::serialize(&origin)).ok(),
        url::Origin::Opaque(_) => None,
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_urls.cc — IsWebstoreDomain: GURL::DomainIs matches the host and its subdomains.
fn is_webstore_domain(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    WEBSTORE_HOSTS.iter().any(|webstore| {
        host == *webstore
            || host
                .strip_suffix(webstore)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use ::extensions::ExtensionId;

    use super::DebuggerClient;

    fn client() -> (DebuggerClient, ExtensionId) {
        let own = ExtensionId::from_bytes(b"debugger");
        (
            DebuggerClient::new(own, false),
            ExtensionId::from_bytes(b"other"),
        )
    }

    #[test]
    fn a_tab_is_attachable_only_when_every_url_it_holds_is() {
        let (client, other) = client();
        let own = format!("chrome-extension://{}/page.html", client.extension);
        let other = format!("chrome-extension://{other}/page.html");
        assert_eq!(client.may_attach_to_tab("", None, ["about:blank"]), Ok(()));
        assert_eq!(
            client.may_attach_to_tab("https://example.test/", None, [own.as_str()]),
            Ok(())
        );
        assert_eq!(
            client.may_attach_to_tab("https://example.test/", Some(other.as_str()), []),
            Err(super::CANNOT_ACCESS_EXTENSION_URL.to_owned()),
            "the pending URL is checked"
        );
        assert_eq!(
            client.may_attach_to_tab(
                "https://example.test/",
                None,
                ["https://example.test/", other.as_str()]
            ),
            Err(super::CANNOT_ACCESS_EXTENSION_URL.to_owned()),
            "every frame is checked"
        );
        assert_eq!(
            client.may_attach_to_tab("file:///etc/hosts", None, []),
            Err(super::FILE_URLS_REQUIRE_FILE_ACCESS.to_owned())
        );
        assert_eq!(
            client.may_attach_to_tab("chrome://settings/", None, []),
            Err(super::CANNOT_ACCESS_CHROME_URL.to_owned())
        );
        assert_eq!(
            client.may_attach_to_tab("https://chromewebstore.google.com/detail/x", None, []),
            Err(super::CANNOT_SCRIPT_GALLERY.to_owned())
        );
        assert_eq!(
            client.may_attach_to_tab("devtools://devtools/inspector.html", None, []),
            Err(super::CANNOT_ACCESS_PAGE.to_owned())
        );
        assert_eq!(
            client.may_attach_to_tab("about:blank", None, ["filesystem:file:///temporary/a"]),
            Err(super::FILE_URLS_REQUIRE_FILE_ACCESS.to_owned()),
            "a filesystem: URL is checked by its inner URL"
        );
    }
}
