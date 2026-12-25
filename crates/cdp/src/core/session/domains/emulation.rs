use browser::{DEFAULT_VIEWPORT, DeviceScaleFactor, Override, TabHandle, Viewport};
use cdp_protocol::emulation as cdp;

use crate::core::dispatch::{DispatchError, MAX_SCREENSHOT_DIM, Outcome, reply};
use crate::core::session::PageSession;

impl PageSession {
    pub(super) async fn emulation(&self, command: cdp::Command) -> Outcome {
        let tab = &self.tab;
        match command {
            // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setFocusEmulationEnabled — focus is page state the engine already reports as focused
            cdp::Command::SetFocusEmulationEnabled(_) => {
                reply::<cdp::SetFocusEmulationEnabledParams>(cdp::SetFocusEmulationEnabledResult {})
            }
            cdp::Command::SetDefaultBackgroundColorOverride(params) => {
                // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDefaultBackgroundColorOverride
                self.state().omit_background = params
                    .color
                    .and_then(|color| color.a)
                    .is_some_and(|alpha| alpha == 0.0);
                reply::<cdp::SetDefaultBackgroundColorOverrideParams>(
                    cdp::SetDefaultBackgroundColorOverrideResult {},
                )
            }
            cdp::Command::SetDeviceMetricsOverride(params) => {
                set_device_metrics_override(tab, &params).await?;
                reply::<cdp::SetDeviceMetricsOverrideParams>(cdp::SetDeviceMetricsOverrideResult {})
            }
            cdp::Command::ClearDeviceMetricsOverride(_) => {
                set_viewport(tab, DEFAULT_VIEWPORT).await?;
                reply::<cdp::ClearDeviceMetricsOverrideParams>(
                    cdp::ClearDeviceMetricsOverrideResult {},
                )
            }
            cdp::Command::SetEmulatedMedia(params) => {
                if !emulated_media_is_default(&params) {
                    return Err(DispatchError::MethodNotFound);
                }
                reply::<cdp::SetEmulatedMediaParams>(cdp::SetEmulatedMediaResult {})
            }
            cdp::Command::SetUserAgentOverride(params) => {
                user_agent_override(
                    tab,
                    UserAgentOverride {
                        user_agent: params.user_agent,
                        accept_language: params.accept_language,
                        platform: params.platform,
                        metadata: params.user_agent_metadata,
                    },
                )
                .await?;
                reply::<cdp::SetUserAgentOverrideParams>(cdp::SetUserAgentOverrideResult {})
            }
            cdp::Command::SetTimezoneOverride(params) => {
                set_timezone_override(tab, &params).await?;
                reply::<cdp::SetTimezoneOverrideParams>(cdp::SetTimezoneOverrideResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setLocaleOverride — the engine formats with its built-in locale
            cdp::Command::SetLocaleOverride(_) => {
                reply::<cdp::SetLocaleOverrideParams>(cdp::SetLocaleOverrideResult {})
            }
            cdp::Command::SetGeolocationOverride(params) => {
                validate_geolocation(&params)?;
                reply::<cdp::SetGeolocationOverrideParams>(cdp::SetGeolocationOverrideResult {})
            }
            cdp::Command::ClearGeolocationOverride(_) => {
                reply::<cdp::ClearGeolocationOverrideParams>(cdp::ClearGeolocationOverrideResult {})
            }
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDeviceMetricsOverride
async fn set_device_metrics_override(
    tab: &TabHandle,
    params: &cdp::SetDeviceMetricsOverrideParams,
) -> Result<(), DispatchError> {
    let width = viewport_side(params.width, "width")?;
    let height = viewport_side(params.height, "height")?;
    if width == 0 || height == 0 {
        return set_viewport(tab, DEFAULT_VIEWPORT).await;
    }
    if params.mobile {
        return Err(DispatchError::Failed(
            "mobile emulation is not supported".into(),
        ));
    }
    let device_scale_factor = if params.device_scale_factor == 0.0 {
        DeviceScaleFactor::DEFAULT
    } else {
        DeviceScaleFactor::new(params.device_scale_factor).ok_or_else(|| {
            DispatchError::Failed("deviceScaleFactor must be a positive number".into())
        })?
    };
    if f64::from(width) > MAX_SCREENSHOT_DIM || f64::from(height) > MAX_SCREENSHOT_DIM {
        return Err(DispatchError::Failed(format!(
            "viewport exceeds the {MAX_SCREENSHOT_DIM} pixel cap"
        )));
    }
    set_viewport(tab, Viewport::new(width, height, device_scale_factor)).await
}

fn viewport_side(value: i64, name: &str) -> Result<u32, DispatchError> {
    if value < 0 {
        return Err(DispatchError::InvalidParams(name.to_owned()));
    }
    u32::try_from(value).map_err(|_| {
        DispatchError::Failed(format!(
            "Emulation.setDeviceMetricsOverride {name} does not fit 32 bits"
        ))
    })
}

async fn set_viewport(tab: &TabHandle, viewport: Viewport) -> Result<(), DispatchError> {
    tab.set_viewport(viewport)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setEmulatedMedia — only the media the renderer already matches is accepted
fn emulated_media_is_default(params: &cdp::SetEmulatedMediaParams) -> bool {
    if params
        .media
        .as_deref()
        .is_some_and(|media| !media.is_empty() && media != "screen")
    {
        return false;
    }
    match &params.features {
        None => true,
        Some(features) => features.iter().all(|feature| {
            feature.value.is_empty()
                || matches!(
                    (feature.name.as_str(), feature.value.as_str()),
                    ("prefers-color-scheme", "light")
                        | (
                            "prefers-reduced-motion" | "prefers-contrast",
                            "no-preference"
                        )
                        | ("forced-colors", "none")
                )
        }),
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
async fn set_timezone_override(
    tab: &TabHandle,
    params: &cdp::SetTimezoneOverrideParams,
) -> Result<(), DispatchError> {
    let time_zone = if params.timezone_id.is_empty() {
        Override::Clear
    } else {
        Override::Set(
            browser::TimeZone::parse(&params.timezone_id)
                .map_err(|error| DispatchError::InvalidParams(error.to_string()))?,
        )
    };
    tab.set_time_zone(time_zone)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setGeolocationOverride
fn validate_geolocation(params: &cdp::SetGeolocationOverrideParams) -> Result<(), DispatchError> {
    if let Some(latitude) = params.latitude
        && !(-90.0..=90.0).contains(&latitude)
    {
        return Err(DispatchError::InvalidParams("latitude".to_owned()));
    }
    if let Some(longitude) = params.longitude
        && !(-180.0..=180.0).contains(&longitude)
    {
        return Err(DispatchError::InvalidParams("longitude".to_owned()));
    }
    if let Some(accuracy) = params.accuracy
        && accuracy < 0.0
    {
        return Err(DispatchError::InvalidParams("accuracy".to_owned()));
    }
    Ok(())
}

pub(super) struct UserAgentOverride {
    pub(super) user_agent: String,
    pub(super) accept_language: Option<String>,
    pub(super) platform: Option<String>,
    pub(super) metadata: Option<cdp::UserAgentMetadata>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
pub(super) async fn user_agent_override(
    tab: &TabHandle,
    request: UserAgentOverride,
) -> Result<(), DispatchError> {
    let identity = if request.user_agent.is_empty() {
        Override::Clear
    } else {
        Override::Set(custom_identity(request)?)
    };
    tab.set_identity(identity)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}

fn custom_identity(request: UserAgentOverride) -> Result<browser::ValidIdentity, DispatchError> {
    let user_agent = browser::UserAgent::parse(&request.user_agent)
        .map_err(|error| DispatchError::InvalidParams(error.to_string()))?;
    let mut identity = browser::Identity::custom(user_agent);
    if let Some(platform) = request.platform {
        identity.navigator_platform = platform;
    }
    if let Some(accept_language) = request.accept_language {
        let languages: Vec<String> = accept_language
            .split(',')
            .map(|part| part.split(';').next().unwrap_or_default().trim().to_owned())
            .filter(|tag| !tag.is_empty())
            .collect();
        if !languages.is_empty() {
            identity.languages = languages;
        }
    }
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#type-UserAgentMetadata
    if let Some(metadata) = request.metadata {
        if let Some(brands) = metadata.brands {
            identity.brands = brands.into_iter().map(brand).collect();
        }
        if let Some(full_version_list) = metadata.full_version_list {
            identity.full_version_list = full_version_list.into_iter().map(brand).collect();
        }
        identity.platform = metadata.platform;
        identity.platform_version = metadata.platform_version;
        identity.architecture = metadata.architecture;
        identity.model = metadata.model;
        identity.mobile = metadata.mobile;
        if let Some(bitness) = metadata.bitness {
            identity.bitness = bitness;
        }
        if let Some(wow64) = metadata.wow_64 {
            identity.wow64 = wow64;
        }
        if let Some(form_factors) = metadata.form_factors {
            identity.form_factors = form_factors;
        }
    }
    browser::ValidIdentity::try_from(identity)
        .map_err(|error| DispatchError::InvalidParams(error.to_string()))
}

fn brand(version: cdp::UserAgentBrandVersion) -> browser::Brand {
    browser::Brand {
        brand: version.brand,
        version: version.version,
    }
}
