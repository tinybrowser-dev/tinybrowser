use std::io;
use std::path::PathBuf;

use browser::{
    BrowserHandle, ExtensionActionError, ExtensionId, ExtensionInstallSource, ExtensionProfile,
    ExtensionTriggerError, ExtensionUninstallError, GrantedPermissions, InstallLifetime,
    MatchPattern, Permission, UnpackedExtensionError,
};
use serde_json::{Value, json};

use crate::cli::{ExtensionAction, ExtensionGrantArg, ExtensionMode, ExtensionSourceArg};

// https://developer.chrome.com/docs/extensions/reference/api — the CLI talks to the running daemon over the same CDP `Extensions` domain an embedder uses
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
    #[error(
        "a running daemon can only grant the manifest's declared permissions; use --grant-declared"
    )]
    DaemonCannotGrant,
    #[error(
        "a running daemon can only install an unpacked --path; stop the daemon to install an archive or Web Store extension"
    )]
    DaemonCannotInstallSource,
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

pub(crate) fn run(mode: ExtensionMode) -> Result<(), ExtensionError> {
    let data_home = crate::cli::default_data_home()?;
    let endpoint = crate::daemon::running_endpoint(&mode.profile, &data_home);
    match mode.action {
        ExtensionAction::Install { source, grant } => {
            install(endpoint, &mode.profile, &data_home, source, grant)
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

pub(crate) async fn install_startup(
    browser: &BrowserHandle,
    dirs: &[PathBuf],
    grant: &ExtensionGrantArg,
) -> Result<(), ExtensionError> {
    if dirs.is_empty() {
        return Ok(());
    }
    let listed = match grant {
        ExtensionGrantArg::Declared => None,
        ExtensionGrantArg::Listed(values) => Some(granted(values)?),
    };
    for directory in dirs {
        let source = browser::read_unpacked_extension(directory)?;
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
            directory.display()
        );
    }
    Ok(())
}

fn install(
    endpoint: Option<std::net::SocketAddr>,
    profile: &browser::Profile,
    data_home: &std::path::Path,
    source: ExtensionSourceArg,
    grant: ExtensionGrantArg,
) -> Result<(), ExtensionError> {
    if let Some(addr) = endpoint {
        if matches!(grant, ExtensionGrantArg::Listed(list) if !list.is_empty()) {
            return Err(ExtensionError::DaemonCannotGrant);
        }
        let ExtensionSourceArg::Path(path) = source else {
            return Err(ExtensionError::DaemonCannotInstallSource);
        };
        let id = call(
            addr,
            "Extensions.loadUnpacked",
            &json!({ "path": path }),
            "id",
        )?;
        println!("{id}");
        return Ok(());
    }
    let source = match source {
        ExtensionSourceArg::Path(path) => browser::read_unpacked_extension(&path)?,
        ExtensionSourceArg::Archive(path) => ExtensionInstallSource::Archive {
            bytes: std::fs::read(&path)?,
        },
        ExtensionSourceArg::WebStore(raw) => ExtensionInstallSource::WebStore {
            id: ExtensionId::parse(&raw).map_err(|_| ExtensionError::InvalidId(raw))?,
        },
    };
    let profile = ExtensionProfile::open(data_home, profile).map_err(ExtensionError::Profile)?;
    let id = match grant {
        ExtensionGrantArg::Declared => {
            block_on(profile.install_declared(source, InstallLifetime::Persistent))??
        }
        ExtensionGrantArg::Listed(values) => {
            let granted = granted(&values)?;
            block_on(profile.install(source, granted, InstallLifetime::Persistent))??
        }
    };
    println!("{id}");
    Ok(())
}

fn list(
    endpoint: Option<std::net::SocketAddr>,
    profile: &browser::Profile,
    data_home: &std::path::Path,
    as_json: bool,
) -> Result<(), ExtensionError> {
    let extensions = if let Some(addr) = endpoint {
        let mut client = cdp::Client::connect(addr).map_err(ExtensionError::Cdp)?;
        let result = client
            .call("Extensions.getExtensions", &json!({}), None)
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
    println!("{:<width$}  {:<24}  VERSION", "ID", "NAME");
    for extension in &extensions {
        println!(
            "{:<width$}  {:<24}  {}",
            extension.id, extension.name, extension.version
        );
    }
    Ok(())
}

fn uninstall(
    endpoint: Option<std::net::SocketAddr>,
    profile: &browser::Profile,
    data_home: &std::path::Path,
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
    if result.get("clicked").and_then(Value::as_bool) == Some(true) {
        println!("clicked");
    } else if let Some(target) = result.get("targetId").and_then(Value::as_str) {
        println!("{target}");
    } else {
        println!("{}", serde_json::to_string(&result).unwrap_or_default());
    }
    Ok(())
}

struct ListedExtension {
    id: String,
    name: String,
    version: String,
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
        })
        .collect())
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
