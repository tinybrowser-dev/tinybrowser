// https://urlpattern.spec.whatwg.org/

mod canonicalize;
mod component;
mod constructor_string;
mod init;
mod parser;
mod tokenizer;

use rquickjs::{Array, Ctx, Exception, FromJs, Function, Result, Value};

use canonicalize::Encoding;
use component::Component;
use init::{Kind, UrlPatternInit, special_scheme_default_port};

pub(super) const PROTOCOL: usize = 0;
pub(super) const USERNAME: usize = 1;
pub(super) const PASSWORD: usize = 2;
pub(super) const HOSTNAME: usize = 3;
pub(super) const PORT: usize = 4;
pub(super) const PATHNAME: usize = 5;
pub(super) const SEARCH: usize = 6;
pub(super) const HASH: usize = 7;
const BASE_URL: usize = 8;
const COMPONENTS: usize = 8;

enum PatternError {
    Invalid(String),
    Script(rquickjs::Error),
}

impl PatternError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
        match self {
            Self::Invalid(message) => Exception::throw_type(ctx, &message),
            Self::Script(error) => error,
        }
    }
}

impl From<rquickjs::Error> for PatternError {
    fn from(error: rquickjs::Error) -> Self {
        Self::Script(error)
    }
}

type PatternResult<T> = std::result::Result<T, PatternError>;

// https://urlpattern.spec.whatwg.org/#protocol-component-matches-a-special-scheme
type MatchesSpecialScheme<'a> = &'a dyn Fn(&str) -> PatternResult<bool>;

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let host = super::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        host,
        ctx,
        [
            ("__tbUrlPatternCompile", 3, wrap_compile),
            ("__tbUrlPatternInitInput", 1, wrap_init_input),
            ("__tbUrlPatternStringInput", 2, wrap_string_input),
        ],
    );
    Ok(())
}

// https://urlpattern.spec.whatwg.org/#dictdef-urlpatterninit
impl<'js> FromJs<'js> for UrlPatternInit {
    fn from_js(_: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        let members = Array::from_value(value)?;
        let mut init = Self::default();
        for (index, component) in init.components.iter_mut().enumerate() {
            *component = members.get(index)?;
        }
        init.base_url = members.get(BASE_URL)?;
        Ok(init)
    }
}

// https://urlpattern.spec.whatwg.org/#url-pattern-create
fn compile<'js>(
    ctx: Ctx<'js>,
    input: Value<'js>,
    base_url: Option<String>,
    matches_special_scheme: Function<'js>,
) -> Result<Array<'js>> {
    let matches = |regexp: &str| -> PatternResult<bool> {
        Ok(matches_special_scheme.call::<_, bool>((regexp,))?)
    };
    let init = if input.is_string() {
        constructor_string::parse(&String::from_js(&ctx, input)?, &matches).and_then(|mut init| {
            if base_url.is_none() && init.components[PROTOCOL].is_none() {
                return Err(PatternError::invalid(
                    "A relative pattern string needs a base URL",
                ));
            }
            if base_url.is_some() {
                init.base_url = base_url;
            }
            Ok(init)
        })
    } else if base_url.is_some() {
        Err(PatternError::invalid(
            "A base URL is only allowed with a pattern string",
        ))
    } else {
        Ok(UrlPatternInit::from_js(&ctx, input)?)
    };
    let components = init
        .and_then(|init| create(&init, &matches))
        .map_err(|error| error.throw(&ctx))?;
    let result = Array::new(ctx.clone())?;
    for (index, component) in components.into_iter().enumerate() {
        let entry = Array::new(ctx.clone())?;
        entry.set(0, component.pattern)?;
        entry.set(1, component.regexp)?;
        entry.set(2, component.group_names)?;
        entry.set(3, component.has_regexp_groups)?;
        result.set(index, entry)?;
    }
    Ok(result)
}

// https://urlpattern.spec.whatwg.org/#url-pattern-create
fn create(
    init: &UrlPatternInit,
    matches_special_scheme: MatchesSpecialScheme<'_>,
) -> PatternResult<[Component; COMPONENTS]> {
    let processed = init::process(
        init,
        Kind::Pattern,
        <[Option<String>; COMPONENTS]>::default(),
    )?;
    let mut inputs = processed.map(|component| component.unwrap_or_else(|| "*".to_owned()));
    if special_scheme_default_port(&inputs[PROTOCOL]).is_some_and(|port| inputs[PORT] == port) {
        inputs[PORT].clear();
    }
    let [
        protocol,
        username,
        password,
        hostname,
        port,
        pathname,
        search,
        hash,
    ] = &inputs;
    let protocol = Component::compile(protocol, Encoding::Protocol)?;
    let hostname_encoding = if component::is_ipv6_hostname_pattern(hostname) {
        Encoding::Ipv6Hostname
    } else {
        Encoding::Hostname
    };
    let pathname_encoding = if matches_special_scheme(&protocol.regexp)? {
        Encoding::Pathname
    } else {
        Encoding::OpaquePathname
    };
    Ok([
        protocol,
        Component::compile(username, Encoding::Username)?,
        Component::compile(password, Encoding::Password)?,
        Component::compile(hostname, hostname_encoding)?,
        Component::compile(port, Encoding::Port)?,
        Component::compile(pathname, pathname_encoding)?,
        Component::compile(search, Encoding::Search)?,
        Component::compile(hash, Encoding::Hash)?,
    ])
}

// https://urlpattern.spec.whatwg.org/#url-pattern-match
fn init_input(input: UrlPatternInit) -> Option<Vec<String>> {
    let empty = std::array::from_fn(|_| Some(String::new()));
    init::process(&input, Kind::Url, empty)
        .ok()
        .map(|components| {
            components
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect()
        })
}

// https://urlpattern.spec.whatwg.org/#url-pattern-match
fn string_input(input: String, base_url: Option<String>) -> Option<Vec<String>> {
    let url = match base_url {
        Some(base_url) => url::Url::parse(&base_url).ok()?.join(&input).ok()?,
        None => url::Url::parse(&input).ok()?,
    };
    Some(vec![
        url.scheme().to_owned(),
        url.username().to_owned(),
        url.password().unwrap_or_default().to_owned(),
        url.host_str().unwrap_or_default().to_owned(),
        url.port().map_or_default(|port| port.to_string()),
        url.path().to_owned(),
        url.query().unwrap_or_default().to_owned(),
        url.fragment().unwrap_or_default().to_owned(),
    ])
}

crate::js::host_fn::host_fn!(wrap_compile = compile(ctx, input: Value<'js>, base_url: Option<String>, matches_special_scheme: Function<'js>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_init_input = init_input(input: UrlPatternInit) -> Option<Vec<String>>);
crate::js::host_fn::host_fn!(wrap_string_input = string_input(input: String, base_url: Option<String>) -> Option<Vec<String>>);
