use std::io;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    BrowserHandle, ExtensionActionError, ExtensionId, ExtensionInstallSource, ExtensionProfile,
    ExtensionRequirements, ExtensionTriggerError, ExtensionUninstallError, GrantedPermissions,
    InstallLifetime, MatchPattern, Permission, UnpackedExtensionError,
};
use serde_json::{Value, json};

use crate::cli::{ExtensionAction, ExtensionGrantArg, ExtensionMode, ExtensionSourceArg};

// https://developer.chrome.com/docs/extensions/reference/api — the CLI talks to the running daemon over the same CDP surface an embedder uses
#[derive(Debug, thiserror::Error)]
pub(crate) enum ExtensionError {
    #[error(transparent)]
    DataHome(#[from] io::Error),
    #[error("extension profile: {0}")]
    Profile(#[source] io::Error),
    #[error(transparent)]
    Install(#[from] browser::ExtensionInstallError),
    #[error(transparent)]
    Uninstall(#[from] ExtensionUninstallError),
    #[error(transparent)]
    Unpacked(#[from] UnpackedExtensionError),
    #[error(transparent)]
    Action(#[from] ExtensionActionError),
    #[error(transparent)]
    Trigger(#[from] ExtensionTriggerError),
    #[error("invalid grant {0:?}; expected an API permission name or a host match pattern")]
    InvalidGrant(String),
    #[error("unknown extension id {0:?}")]
    InvalidId(String),
    #[error("{0}")]
    GrantRequired(Box<GrantRequired>),
    #[error(
        "no daemon is running for profile {0:?}; `extension trigger-action` needs a running daemon"
    )]
    DaemonRequired(String),
    #[error("cdp: {0}")]
    Cdp(#[source] io::Error),
    #[error("async runtime: {0}")]
    Runtime(#[source] io::Error),
    #[error("cdp returned an unexpected result: {0}")]
    Protocol(String),
}

impl ExtensionError {
    pub(crate) fn exit_code(&self) -> u8 {
        match self {
            Self::GrantRequired(_) | Self::InvalidGrant(_) => 2,
            _ => 1,
        }
    }
}

#[derive(Debug)]
pub(crate) struct GrantRequired {
    entries: Vec<DeclaredGrant>,
    flags: GrantFlags,
}

#[derive(Clone, Copy, Debug)]
struct GrantFlags {
    declared: &'static str,
    listed: &'static str,
}

const INSTALL_GRANT_FLAGS: GrantFlags = GrantFlags {
    declared: "--grant-declared",
    listed: "--grant <PERM>",
};

const STARTUP_GRANT_FLAGS: GrantFlags = GrantFlags {
    declared: "--extension-grant-declared",
    listed: "--extension-grant <PERM>",
};

#[derive(Debug)]
struct DeclaredGrant {
    label: String,
    name: String,
    api: Vec<Permission>,
    hosts: Vec<MatchPattern>,
}

impl std::fmt::Display for GrantRequired {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, entry) in self.entries.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            writeln!(
                formatter,
                "no grant was given for {} ({}); it declares:",
                entry.label, entry.name
            )?;
            writeln!(
                formatter,
                "  API permissions: {}",
                names(entry.api.iter().map(|permission| permission.name()))
            )?;
            writeln!(
                formatter,
                "  host permissions: {}",
                names(entry.hosts.iter().map(MatchPattern::as_str))
            )?;
        }
        write!(
            formatter,
            "grant exactly what it declares with `{}`, or grant a narrower set with `{}` \
             (repeatable; an API permission name or a host match pattern)",
            self.flags.declared, self.flags.listed
        )
    }
}

fn names<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let items: Vec<&str> = items.collect();
    if items.is_empty() {
        "none".to_owned()
    } else {
        items.join(", ")
    }
}

pub(crate) fn run(mode: ExtensionMode) -> Result<(), ExtensionError> {
    let data_home = crate::cli::default_data_home()?;
    let endpoint = crate::daemon::running_endpoint(&mode.profile, &data_home);
    match mode.action {
        ExtensionAction::Install { source, grant } => {
            install(endpoint, &mode.profile, &data_home, &source, grant)
        }
        ExtensionAction::List { json } => list(endpoint, &mode.profile, &data_home, json),
        ExtensionAction::Uninstall { id } => uninstall(endpoint, &mode.profile, &data_home, &id),
        ExtensionAction::TriggerAction { id, tab } => {
            let Some(addr) = endpoint else {
                return Err(ExtensionError::DaemonRequired(
                    mode.profile.name().as_str().to_owned(),
                ));
            };
            trigger_action(addr, &id, &tab)
        }
    }
}

// https://developer.chrome.com/docs/extensions/develop/concepts/declare-permissions — a daemon flag with no grant refuses before the daemon starts
pub(crate) fn resolve_startup_grant(
    paths: &[PathBuf],
    grant: Option<&ExtensionGrantArg>,
) -> Result<Option<ExtensionGrantArg>, ExtensionError> {
    if paths.is_empty() {
        return Ok(None);
    }
    if let Some(grant) = grant {
        return Ok(Some(grant.clone()));
    }
    let mut entries = Vec::with_capacity(paths.len());
    for path in paths {
        let source = browser::read_unpacked_extension(path)?;
        entries.push(declared_grant(
            format!("--extension {}", path.display()),
            requirements(source)?,
        ));
    }
    Err(ExtensionError::GrantRequired(Box::new(GrantRequired {
        entries,
        flags: STARTUP_GRANT_FLAGS,
    })))
}

pub(crate) async fn install_startup(
    browser: &BrowserHandle,
    paths: &[PathBuf],
    grant: Option<&ExtensionGrantArg>,
) -> Result<(), ExtensionError> {
    if paths.is_empty() {
        return Ok(());
    }
    let Some(grant) = grant else {
        return Err(ExtensionError::GrantRequired(Box::new(GrantRequired {
            entries: Vec::new(),
            flags: STARTUP_GRANT_FLAGS,
        })));
    };
    let listed = match grant {
        ExtensionGrantArg::Declared => None,
        ExtensionGrantArg::Listed(values) => Some(granted(values)?),
    };
    for path in paths {
        let source = browser::read_unpacked_extension(path)?;
        let id = match &listed {
            None => {
                browser
                    .install_extension_declared(source, InstallLifetime::Session)
                    .await?
            }
            Some(granted) => {
                browser
                    .install_extension(source, granted.clone(), InstallLifetime::Session)
                    .await?
            }
        };
        logging::info!(
            target: "daemon",
            "installed session extension {id} from {}",
            path.display()
        );
    }
    Ok(())
}

fn install(
    endpoint: Option<std::net::SocketAddr>,
    profile: &browser::Profile,
    data_home: &Path,
    source: &ExtensionSourceArg,
    grant: Option<ExtensionGrantArg>,
) -> Result<(), ExtensionError> {
    let Some(grant) = grant else {
        let requirements = requirements(install_source(source)?)?;
        return Err(ExtensionError::GrantRequired(Box::new(GrantRequired {
            entries: vec![declared_grant(source_label(source), requirements)],
            flags: INSTALL_GRANT_FLAGS,
        })));
    };
    let id = if let Some(addr) = endpoint {
        call(
            addr,
            "Tinybrowser.installExtension",
            &json!({
                "source": daemon_source(source)?,
                "grant": daemon_grant(&grant)?,
                "lifetime": InstallLifetime::Persistent.as_str(),
            }),
            "id",
        )?
    } else {
        let resolved = install_source(source)?;
        let profile =
            ExtensionProfile::open(data_home, profile).map_err(ExtensionError::Profile)?;
        match grant {
            ExtensionGrantArg::Declared => {
                block_on(profile.install_declared(resolved, InstallLifetime::Persistent))??
                    .to_string()
            }
            ExtensionGrantArg::Listed(values) => {
                let granted = granted(&values)?;
                block_on(profile.install(resolved, granted, InstallLifetime::Persistent))??
                    .to_string()
            }
        }
    };
    println!("{id}");
    Ok(())
}

fn list(
    endpoint: Option<std::net::SocketAddr>,
    profile: &browser::Profile,
    data_home: &Path,
    as_json: bool,
) -> Result<(), ExtensionError> {
    let extensions = if let Some(addr) = endpoint {
        let mut client = cdp::Client::connect(addr).map_err(ExtensionError::Cdp)?;
        let result = client
            .call("Tinybrowser.getExtensions", &json!({}), None)
            .map_err(ExtensionError::Cdp)?;
        parse_list(&result)?
    } else {
        let profile =
            ExtensionProfile::open(data_home, profile).map_err(ExtensionError::Profile)?;
        profile
            .installed()
            .into_iter()
            .map(|extension| ListedExtension {
                id: extension.id.to_string(),
                name: extension.name,
                version: extension.version.to_string(),
                lifetime: extension.lifetime.as_str().to_owned(),
                source: extension.source.as_str().to_owned(),
            })
            .collect()
    };
    if as_json {
        let rows: Vec<Value> = extensions
            .iter()
            .map(|extension| {
                json!({
                    "id": extension.id,
                    "name": extension.name,
                    "version": extension.version,
                    "lifetime": extension.lifetime,
                    "source": extension.source,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).unwrap_or_default()
        );
        return Ok(());
    }
    if extensions.is_empty() {
        println!("no extensions installed");
        return Ok(());
    }
    let width = extensions
        .iter()
        .map(|extension| extension.id.len())
        .max()
        .unwrap_or(2);
    println!(
        "{:<width$}  {:<24}  {:<10}  LIFETIME   SOURCE",
        "ID", "NAME", "VERSION"
    );
    for extension in &extensions {
        println!(
            "{:<width$}  {:<24}  {:<10}  {:<10} {}",
            extension.id, extension.name, extension.version, extension.lifetime, extension.source
        );
    }
    Ok(())
}

fn uninstall(
    endpoint: Option<std::net::SocketAddr>,
    profile: &browser::Profile,
    data_home: &Path,
    raw: &str,
) -> Result<(), ExtensionError> {
    let id = ExtensionId::parse(raw).map_err(|_| ExtensionError::InvalidId(raw.to_owned()))?;
    if let Some(addr) = endpoint {
        call_unit(addr, "Extensions.uninstall", &json!({ "id": raw }))?;
        return Ok(());
    }
    let profile = ExtensionProfile::open(data_home, profile).map_err(ExtensionError::Profile)?;
    profile.uninstall(id)?;
    Ok(())
}

fn trigger_action(addr: std::net::SocketAddr, raw: &str, tab: &str) -> Result<(), ExtensionError> {
    let mut client = cdp::Client::connect(addr).map_err(ExtensionError::Cdp)?;
    let result = client
        .call(
            "Extensions.triggerAction",
            &json!({ "id": raw, "targetId": tab }),
            None,
        )
        .map_err(ExtensionError::Cdp)?;
    if let Some(target) = result.get("targetId").and_then(Value::as_str) {
        println!("{target}");
    } else {
        println!("clicked");
    }
    Ok(())
}

struct ListedExtension {
    id: String,
    name: String,
    version: String,
    lifetime: String,
    source: String,
}

fn parse_list(result: &Value) -> Result<Vec<ListedExtension>, ExtensionError> {
    let entries = result
        .get("extensions")
        .and_then(Value::as_array)
        .ok_or_else(|| ExtensionError::Protocol(result.to_string()))?;
    Ok(entries
        .iter()
        .map(|entry| ListedExtension {
            id: entry
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            version: entry
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            lifetime: entry
                .get("lifetime")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            source: entry
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect())
}

fn source_label(source: &ExtensionSourceArg) -> String {
    match source {
        ExtensionSourceArg::Path(path) => format!("--path {}", path.display()),
        ExtensionSourceArg::Archive(path) => format!("--archive {}", path.display()),
        ExtensionSourceArg::WebStore(id) => format!("--web-store {id}"),
    }
}

fn install_source(source: &ExtensionSourceArg) -> Result<ExtensionInstallSource, ExtensionError> {
    Ok(match source {
        ExtensionSourceArg::Path(path) => browser::read_unpacked_extension(path)?,
        ExtensionSourceArg::Archive(path) => ExtensionInstallSource::Archive {
            bytes: std::fs::read(path)?,
        },
        ExtensionSourceArg::WebStore(raw) => ExtensionInstallSource::WebStore {
            id: ExtensionId::parse(raw).map_err(|_| ExtensionError::InvalidId(raw.clone()))?,
        },
    })
}

fn daemon_source(source: &ExtensionSourceArg) -> Result<Value, ExtensionError> {
    Ok(match source {
        ExtensionSourceArg::Path(path) => json!({ "type": "path", "path": path }),
        ExtensionSourceArg::Archive(path) => {
            let bytes = BASE64_STANDARD.encode(std::fs::read(path)?);
            json!({ "type": "archive", "base64": bytes })
        }
        ExtensionSourceArg::WebStore(id) => json!({ "type": "webStore", "id": id }),
    })
}

fn daemon_grant(grant: &ExtensionGrantArg) -> Result<Value, ExtensionError> {
    Ok(match grant {
        ExtensionGrantArg::Declared => json!({ "type": "declared" }),
        ExtensionGrantArg::Listed(values) => {
            let granted = granted(values)?;
            json!({
                "type": "listed",
                "permissions": granted.api().map(Permission::name).collect::<Vec<_>>(),
                "hostPermissions": granted
                    .hosts()
                    .iter()
                    .map(MatchPattern::as_str)
                    .collect::<Vec<_>>(),
            })
        }
    })
}

fn declared_grant(label: String, requirements: ExtensionRequirements) -> DeclaredGrant {
    DeclaredGrant {
        label,
        name: requirements.name,
        api: requirements.api,
        hosts: requirements.hosts,
    }
}

fn requirements(source: ExtensionInstallSource) -> Result<ExtensionRequirements, ExtensionError> {
    Ok(block_on(browser::extension_requirements(source))??)
}

fn call(
    addr: std::net::SocketAddr,
    method: &str,
    params: &Value,
    field: &str,
) -> Result<String, ExtensionError> {
    let result = call_value(addr, method, params)?;
    result
        .get(field)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| ExtensionError::Protocol(result.to_string()))
}

fn call_unit(
    addr: std::net::SocketAddr,
    method: &str,
    params: &Value,
) -> Result<(), ExtensionError> {
    call_value(addr, method, params).map(|_| ())
}

fn call_value(
    addr: std::net::SocketAddr,
    method: &str,
    params: &Value,
) -> Result<Value, ExtensionError> {
    let mut client = cdp::Client::connect(addr).map_err(ExtensionError::Cdp)?;
    client
        .call(method, params, None)
        .map_err(ExtensionError::Cdp)
}

fn granted(values: &[String]) -> Result<GrantedPermissions, ExtensionError> {
    let mut api = Vec::new();
    let mut hosts = Vec::new();
    for value in values {
        if value.contains("://") || value == "<all_urls>" {
            hosts.push(
                MatchPattern::parse(value)
                    .map_err(|_| ExtensionError::InvalidGrant(value.clone()))?,
            );
        } else {
            let permission = Permission::from_name(value)
                .ok_or_else(|| ExtensionError::InvalidGrant(value.clone()))?;
            api.push(permission);
        }
    }
    Ok(GrantedPermissions::new(api, hosts))
}

fn block_on<F: std::future::Future>(future: F) -> Result<F::Output, ExtensionError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(ExtensionError::Runtime)?;
    Ok(runtime.block_on(future))
}
