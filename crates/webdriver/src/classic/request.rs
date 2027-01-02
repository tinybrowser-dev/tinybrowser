// https://w3c.github.io/webdriver/#processing-model

use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::time::Duration;

use bidi_protocol::permissions::PermissionState;
use bidi_protocol::{FromValue, JsInt, JsUint};
use browser::{PointerActionProps, WindowBounds};
use serde_json::{Map, Value};
use unicode_segmentation::UnicodeSegmentation;

use super::ELEMENT_KEY;
use crate::actions::{
    self, InputSource, KeyAction, PointerAction, PointerOrigin, ScrollAction, Tick, WheelOrigin,
};

#[derive(Debug)]
pub(super) struct InvalidArgument(pub(super) String);

fn invalid(message: impl Into<String>) -> InvalidArgument {
    InvalidArgument(message.into())
}

// https://w3c.github.io/webdriver/#dfn-getting-a-property — a property that is present with the value null is not undefined.
#[derive(Clone, Copy)]
pub(super) struct Properties<'a>(&'a Map<String, Value>);

impl<'a> Properties<'a> {
    pub(super) fn of(value: &'a Value, what: &str) -> Result<Self, InvalidArgument> {
        value
            .as_object()
            .map(Self)
            .ok_or_else(|| invalid(format!("{what} must be an object")))
    }

    fn get(self, name: &str) -> Option<&'a Value> {
        self.0.get(name)
    }

    fn property(self, name: &str) -> Result<&'a Value, InvalidArgument> {
        self.get(name)
            .ok_or_else(|| invalid(format!("{name} is required")))
    }

    fn optional<T: FromValue>(self, name: &str) -> Result<Option<T>, InvalidArgument> {
        self.get(name)
            .map(|value| T::from_value(value).map_err(|error| invalid(format!("{name}: {error}"))))
            .transpose()
    }

    fn required<T: FromValue>(self, name: &str) -> Result<T, InvalidArgument> {
        self.optional(name)?
            .ok_or_else(|| invalid(format!("{name} is required")))
    }

    fn list(self, name: &str) -> Result<&'a [Value], InvalidArgument> {
        self.property(name)?
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| invalid(format!("{name} must be an array")))
    }

    fn number_in(
        self,
        name: &str,
        range: RangeInclusive<f64>,
    ) -> Result<Option<f64>, InvalidArgument> {
        let Some(number) = self.optional::<f64>(name)? else {
            return Ok(None);
        };
        if !range.contains(&number) {
            return Err(invalid(format!(
                "{name} must be a number from {} to {}",
                range.start(),
                range.end()
            )));
        }
        Ok(Some(number))
    }

    fn integer_in(
        self,
        name: &str,
        range: RangeInclusive<i32>,
    ) -> Result<Option<i32>, InvalidArgument> {
        let Some(integer) = self.optional::<JsInt>(name)? else {
            return Ok(None);
        };
        i32::try_from(integer.get())
            .ok()
            .filter(|integer| range.contains(integer))
            .map(Some)
            .ok_or_else(|| {
                invalid(format!(
                    "{name} must be an integer from {} to {}",
                    range.start(),
                    range.end()
                ))
            })
    }
}

pub(super) trait Request: Sized {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument>;
}

// https://w3c.github.io/webdriver/#navigate-to
pub(super) struct NavigateTo {
    pub(super) url: String,
}

impl Request for NavigateTo {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        Ok(Self {
            url: parameters.required("url")?,
        })
    }
}

// https://w3c.github.io/webdriver/#switch-to-window
pub(super) struct SwitchToWindow {
    pub(super) handle: String,
}

impl Request for SwitchToWindow {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        Ok(Self {
            handle: parameters.required("handle")?,
        })
    }
}

// https://w3c.github.io/webdriver/#new-window — an unknown type hint is only a hint, so it opens a tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NewWindow {
    Tab,
    Window,
}

impl NewWindow {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Tab => "tab",
            Self::Window => "window",
        }
    }
}

impl Request for NewWindow {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        let hint = parameters.optional::<Option<String>>("type")?.flatten();
        Ok(match hint.as_deref() {
            Some("window") => Self::Window,
            _ => Self::Tab,
        })
    }
}

// https://w3c.github.io/webdriver/#switch-to-frame
pub(super) enum SwitchToFrame {
    TopLevel,
    Index(u16),
    Element(String),
}

impl Request for SwitchToFrame {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        match parameters.property("id")? {
            Value::Null => Ok(Self::TopLevel),
            id @ Value::Number(_) => JsUint::from_value(id)
                .ok()
                .and_then(|index| u16::try_from(index.get()).ok())
                .map(Self::Index)
                .ok_or_else(|| invalid("a frame index must be an integer from 0 to 65535")),
            id => web_element(id)
                .map(Self::Element)
                .ok_or_else(|| invalid("id must be null, a number or a web element")),
        }
    }
}

// https://w3c.github.io/webdriver/#set-window-rect — an omitted or null member keeps its value.
impl Request for WindowBounds {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        let member = |name: &str, minimum: i32| -> Result<Option<i64>, InvalidArgument> {
            let range = f64::from(minimum)..=f64::from(i32::MAX);
            let Some(number) = parameters.optional::<Option<f64>>(name)?.flatten() else {
                return Ok(None);
            };
            if !range.contains(&number) {
                return Err(invalid(format!("{name} is out of range")));
            }
            Ok(dom::number::f64_to_integer(number.trunc())
                .and_then(|integer| i64::try_from(integer).ok()))
        };
        let size = |name: &str| -> Result<Option<u32>, InvalidArgument> {
            Ok(member(name, 0)?.and_then(|size| u32::try_from(size.max(1)).ok()))
        };
        Ok(Self {
            x: member("x", i32::MIN)?,
            y: member("y", i32::MIN)?,
            width: size("width")?,
            height: size("height")?,
        })
    }
}

// https://w3c.github.io/webdriver/#dfn-table-of-location-strategies
#[derive(Clone, Copy)]
pub(super) enum LocationStrategy {
    CssSelector,
    LinkText,
    PartialLinkText,
    TagName,
    XPath,
}

// https://w3c.github.io/webdriver/#find-element
pub(super) struct FindElements {
    pub(super) strategy: LocationStrategy,
    pub(super) selector: String,
}

impl Request for FindElements {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        let using: String = parameters.required("using")?;
        let strategy = match using.as_str() {
            "css selector" => LocationStrategy::CssSelector,
            "link text" => LocationStrategy::LinkText,
            "partial link text" => LocationStrategy::PartialLinkText,
            "tag name" => LocationStrategy::TagName,
            "xpath" => LocationStrategy::XPath,
            _ => return Err(invalid(format!("unknown location strategy: {using}"))),
        };
        Ok(Self {
            strategy,
            selector: parameters.required("value")?,
        })
    }
}

// https://w3c.github.io/webdriver/#element-send-keys
// https://w3c.github.io/webdriver/#send-alert-text
pub(super) struct SendText {
    pub(super) text: String,
}

impl Request for SendText {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        Ok(Self {
            text: parameters.required("text")?,
        })
    }
}

// https://w3c.github.io/webdriver/#dfn-extract-the-script-arguments-from-a-request
pub(super) struct ExecuteScript {
    pub(super) script: String,
    pub(super) arguments: Vec<Value>,
}

impl Request for ExecuteScript {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        Ok(Self {
            script: parameters.required("script")?,
            arguments: parameters.required("args")?,
        })
    }
}

// https://w3c.github.io/webdriver/#add-cookie — only the presence of the required keys is checked before the window and its prompts.
pub(super) struct AddCookie {
    pub(super) cookie: Value,
}

impl Request for AddCookie {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        let cookie = parameters.property("cookie")?;
        let data = Properties::of(cookie, "cookie")?;
        data.property("name")?;
        data.property("value")?;
        Ok(Self {
            cookie: cookie.clone(),
        })
    }
}

// https://w3c.github.io/permissions/#webdriver-command-set-permission
pub(super) struct SetPermission {
    pub(super) name: String,
    pub(super) state: PermissionState,
}

impl Request for SetPermission {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        let descriptor = Properties::of(parameters.property("descriptor")?, "descriptor")?;
        let name: String = descriptor.required("name")?;
        if name.is_empty() {
            return Err(invalid("descriptor.name must not be empty"));
        }
        Ok(Self {
            name,
            state: parameters.required("state")?,
        })
    }
}

// https://w3c.github.io/webdriver/#dfn-represents-a-web-element
fn web_element(value: &Value) -> Option<String> {
    value
        .get(ELEMENT_KEY)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

// https://w3c.github.io/webdriver/#dfn-extract-an-action-sequence
pub(super) struct PerformActions {
    pub(super) sources: Vec<InputSource<String>>,
}

impl Request for PerformActions {
    fn from_parameters(parameters: Properties<'_>) -> Result<Self, InvalidArgument> {
        let mut seen = HashSet::new();
        let mut sources = Vec::new();
        for sequence in parameters.list("actions")? {
            let sequence = Properties::of(sequence, "action sequence")?;
            let kind: String = sequence.required("type")?;
            let id: String = sequence.required("id")?;
            sources.push(input_source(&kind, &id, sequence)?);
            if !seen.insert((kind, id.clone())) {
                return Err(invalid(format!("duplicate input source id: {id}")));
            }
        }
        Ok(Self { sources })
    }
}

// https://w3c.github.io/webdriver/#dfn-process-an-input-source-action-sequence
fn input_source(
    kind: &str,
    id: &str,
    sequence: Properties<'_>,
) -> Result<InputSource<String>, InvalidArgument> {
    let id = id.to_owned();
    match kind {
        "none" => Ok(InputSource::None(ticks(sequence, |subtype, _| {
            Err(invalid(format!("unknown null action type: {subtype}")))
        })?)),
        "key" => Ok(InputSource::Key {
            id,
            ticks: ticks(sequence, key_action)?,
        }),
        "pointer" => Ok(InputSource::Pointer {
            id,
            pointer_type: match sequence.get("parameters") {
                Some(parameters) => {
                    Properties::of(parameters, "parameters")?.optional("pointerType")?
                }
                None => None,
            },
            ticks: ticks(sequence, pointer_action)?,
        }),
        "wheel" => Ok(InputSource::Wheel(ticks(sequence, wheel_action)?)),
        _ => Err(invalid(format!("unknown input source type: {kind}"))),
    }
}

fn ticks<Action>(
    sequence: Properties<'_>,
    action: impl Fn(&str, Properties<'_>) -> Result<Action, InvalidArgument>,
) -> Result<Vec<Tick<Action>>, InvalidArgument> {
    sequence
        .list("actions")?
        .iter()
        .map(|item| {
            let item = Properties::of(item, "action")?;
            let subtype: String = item.required("type")?;
            if subtype == "pause" {
                return Ok(Tick::Pause(duration(item)?));
            }
            action(&subtype, item).map(Tick::Action)
        })
        .collect()
}

fn duration(item: Properties<'_>) -> Result<Option<Duration>, InvalidArgument> {
    Ok(item.optional("duration")?.map(actions::duration))
}

// https://w3c.github.io/webdriver/#dfn-process-a-key-action
fn key_action(subtype: &str, item: Properties<'_>) -> Result<KeyAction, InvalidArgument> {
    let action = match subtype {
        "keyDown" => KeyAction::Down,
        "keyUp" => KeyAction::Up,
        _ => return Err(invalid(format!("unknown key action type: {subtype}"))),
    };
    let key: String = item.required("value")?;
    if key.graphemes(true).count() != 1 {
        return Err(invalid("a key must be one grapheme cluster"));
    }
    Ok(action(key))
}

// https://w3c.github.io/webdriver/#dfn-process-a-pointer-action
fn pointer_action(
    subtype: &str,
    item: Properties<'_>,
) -> Result<PointerAction<String>, InvalidArgument> {
    match subtype {
        "pointerDown" => Ok(PointerAction::Down {
            button: item.required("button").map(actions::button)?,
            props: pointer_props(item)?,
        }),
        "pointerUp" => Ok(PointerAction::Up {
            button: item.required("button").map(actions::button)?,
            props: pointer_props(item)?,
        }),
        "pointerMove" => Ok(PointerAction::Move {
            duration: duration(item)?,
            origin: match item.get("origin") {
                None => PointerOrigin::Viewport,
                Some(origin) => match origin.as_str() {
                    Some("viewport") => PointerOrigin::Viewport,
                    Some("pointer") => PointerOrigin::Pointer,
                    _ => PointerOrigin::Element(origin_element(origin)?),
                },
            },
            offset: [item.required("x")?, item.required("y")?],
            props: pointer_props(item)?,
        }),
        "pointerCancel" => Ok(PointerAction::Cancel),
        _ => Err(invalid(format!("unknown pointer action type: {subtype}"))),
    }
}

// https://w3c.github.io/webdriver/#dfn-process-a-wheel-action
fn wheel_action(
    subtype: &str,
    item: Properties<'_>,
) -> Result<ScrollAction<String>, InvalidArgument> {
    if subtype != "scroll" {
        return Err(invalid(format!("unknown wheel action type: {subtype}")));
    }
    let integer = |name: &str| {
        item.required::<JsInt>(name)
            .map(|value| actions::number(value.get()))
    };
    Ok(ScrollAction {
        duration: duration(item)?,
        origin: match item.get("origin") {
            None => WheelOrigin::Viewport,
            Some(origin) if origin.as_str() == Some("viewport") => WheelOrigin::Viewport,
            Some(origin) => WheelOrigin::Element(origin_element(origin)?),
        },
        offset: [integer("x")?, integer("y")?],
        delta: [integer("deltaX")?, integer("deltaY")?],
    })
}

fn origin_element(origin: &Value) -> Result<String, InvalidArgument> {
    web_element(origin).ok_or_else(|| invalid(format!("invalid origin: {origin}")))
}

// https://w3c.github.io/webdriver/#dfn-process-a-pointer-up-or-pointer-down-action
fn pointer_props(item: Properties<'_>) -> Result<PointerActionProps, InvalidArgument> {
    const ANY_SIZE: RangeInclusive<f64> = 0.0..=f64::MAX;
    Ok(PointerActionProps {
        width: item.number_in("width", ANY_SIZE)?,
        height: item.number_in("height", ANY_SIZE)?,
        pressure: item.number_in("pressure", 0.0..=1.0)?,
        tangential_pressure: item.number_in("tangentialPressure", -1.0..=1.0)?,
        twist: item.integer_in("twist", 0..=359)?.map(f64::from),
        tilt_x: item.integer_in("tiltX", -90..=90)?.map(f64::from),
        tilt_y: item.integer_in("tiltY", -90..=90)?.map(f64::from),
        altitude_angle: item.number_in("altitudeAngle", 0.0..=std::f64::consts::FRAC_PI_2)?,
        azimuth_angle: item.number_in("azimuthAngle", 0.0..=std::f64::consts::TAU)?,
        modifiers: browser::Modifiers::empty(),
    })
}
