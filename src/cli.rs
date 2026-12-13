use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io;
use std::iter::Peekable;
use std::path::PathBuf;

use browser::{
    AgentOptions, BrowserConfig, FontConfig, IdentitySpec, InvalidCa, InvalidIdentity,
    InvalidProxy, InvalidResolveRule, NativeOptions, Profile, ProfileError, Proxy, ProxyConfig,
    RendererCallPolicy, RendererSandbox, ServiceWorkerIdleTimeout, TrustedCa, UserAgent,
    ValidIdentity,
};
use logging::Level;

pub(crate) struct ServeConfig {
    pub(crate) config: BrowserConfig,
    pub(crate) data_home: PathBuf,
    pub(crate) port: Option<u16>,
    pub(crate) sandbox: RendererSandbox,
    pub(crate) process_limit: usize,
    pub(crate) fonts: FontConfig,
    pub(crate) renderer_env: Vec<(String, String)>,
    pub(crate) log: LogConfig,
    pub(crate) extensions: Vec<PathBuf>,
    pub(crate) extension_grant: Option<ExtensionGrantArg>,
    pub(crate) extension_test: bool,
}

pub(crate) struct RendererConfig {
    pub(crate) sandbox: RendererSandbox,
    pub(crate) fonts: FontConfig,
    pub(crate) log: LogConfig,
}

pub(crate) struct StartConfig {
    pub(crate) profile: Profile,
    pub(crate) port: Option<u16>,
    pub(crate) command_index: usize,
    pub(crate) extensions: Vec<PathBuf>,
    pub(crate) extension_grant: Option<ExtensionGrantArg>,
}

impl StartConfig {
    pub(crate) fn serve_args(&self, args: &[OsString]) -> Vec<OsString> {
        let mut forwarded = args.to_vec();
        if let Some(slot) = forwarded.get_mut(self.command_index) {
            *slot = OsString::from("serve");
        }
        forwarded
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LogConfig {
    pub(crate) level: Level,
    pub(crate) file: Option<PathBuf>,
}

pub(crate) enum Mode {
    Serve(Box<ServeConfig>),
    Start(StartConfig),
    Stop { profile: Profile },
    Status { profile: Profile },
    Renderer(RendererConfig),
    Extension(ExtensionMode),
}

pub(crate) struct ExtensionMode {
    pub(crate) profile: Profile,
    pub(crate) action: ExtensionAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionAction {
    Install {
        source: ExtensionSourceArg,
        grant: Option<ExtensionGrantArg>,
    },
    List {
        json: bool,
    },
    Uninstall {
        id: String,
    },
    TriggerAction {
        id: String,
        tab: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionSourceArg {
    Path(PathBuf),
    Archive(PathBuf),
    WebStore(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionGrantArg {
    Declared,
    Listed(Vec<String>),
}

pub(crate) enum Outcome {
    Help(&'static CommandSpec),
    Version,
    Run(Box<Mode>),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CliError {
    #[error("Invalid UTF-8 was detected in one or more arguments")]
    NotUtf8,
    #[error("missing command; expected daemon or extension")]
    MissingCommand,
    #[error("missing subcommand for 'daemon'; expected start, status, stop, or serve")]
    MissingDaemonCommand,
    #[error(
        "missing subcommand for 'extension'; expected install, list, uninstall, or trigger-action"
    )]
    MissingExtensionCommand,
    #[error(
        "'extension install' requires exactly one of --path <DIR>, --archive <FILE>, or --web-store <ID|URL>"
    )]
    ExtensionSourceMissing,
    #[error("'extension install' accepts only one of --path, --archive, or --web-store")]
    ExtensionSourceRepeated,
    #[error("'--grant <PERM>' and '--grant-declared' cannot be combined")]
    ConflictingExtensionGrant,
    #[error("'extension {0}' requires an extension id")]
    ExtensionIdMissing(&'static str),
    #[error("'extension trigger-action' requires '--tab <TARGET_ID>'")]
    ExtensionTabMissing,
    #[error(
        "invalid value '{0}' for '--web-store <ID|URL>'; expected a Chrome Web Store id or url"
    )]
    InvalidWebStore(String),
    #[error("a value is required for '--{flag} {placeholder}' but none was supplied")]
    MissingValue {
        flag: &'static str,
        placeholder: &'static str,
    },
    #[error("the argument '{spelling}' was provided more than once")]
    Repeated { spelling: &'static str },
    #[error("'--log-level <LEVEL>' and '--verbose' cannot be combined")]
    ConflictingLogLevel,
    #[error("unexpected value for '--{flag}'")]
    UnexpectedValue { flag: &'static str },
    #[error("unexpected argument '{0}' found")]
    UnexpectedArgument(String),
    #[error("invalid value '{0}' for '--port <PORT>'")]
    InvalidPort(String),
    #[error(transparent)]
    InvalidProfile(#[from] ProfileError),
    #[error(transparent)]
    InvalidLogLevel(#[from] logging::ParseLevelError),
    #[error(transparent)]
    InvalidResolve(#[from] InvalidResolveRule),
    #[error(transparent)]
    InvalidProxy(#[from] InvalidProxy),
    #[error("--user-agent: {0}")]
    InvalidUserAgent(#[from] InvalidIdentity),
    #[error("invalid value '{0}' for '--identity'; expected tinybrowser or chrome")]
    InvalidIdentityPreset(String),
    #[error("'--identity' and '--user-agent' cannot be used together")]
    ConflictingIdentity,
    #[error("--tls-ca {}: {source}", path.display())]
    TlsCa { path: PathBuf, source: TlsCaError },
    #[error(
        "invalid value '{0}' for 'TINYBROWSER_RENDERER_REQUEST_TIMEOUT_MS'; expected a positive integer"
    )]
    InvalidRendererRequestTimeout(String),
    #[error(
        "invalid value '{0}' for 'TINYBROWSER_SERVICE_WORKER_IDLE_MS'; expected a positive integer"
    )]
    InvalidServiceWorkerIdleTimeout(String),
    #[error(
        "invalid value '{0}' for 'TINYBROWSER_RENDERER_PROCESS_LIMIT'; expected a positive integer"
    )]
    InvalidRendererProcessLimit(String),
    #[error(transparent)]
    DataHome(#[from] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TlsCaError {
    #[error(transparent)]
    Read(#[from] io::Error),
    #[error(transparent)]
    Parse(#[from] InvalidCa),
}

pub(crate) struct CommandSpec {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    pub(crate) about: &'static str,
    pub(crate) usage: &'static str,
    pub(crate) subcommands: &'static [&'static CommandSpec],
    pub(crate) options: &'static [OptionGroup],
    pub(crate) sections: &'static [HelpSection],
}

pub(crate) struct OptionGroup {
    pub(crate) heading: &'static str,
    pub(crate) options: &'static [OptionSpec],
}

pub(crate) struct OptionSpec {
    pub(crate) short: Option<&'static str>,
    pub(crate) long: &'static str,
    pub(crate) description: &'static [&'static str],
}

pub(crate) struct HelpSection {
    pub(crate) heading: &'static str,
    pub(crate) lines: &'static [&'static str],
}

impl CommandSpec {
    pub(crate) fn render_help(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}\n", self.about);
        let _ = writeln!(out, "Usage: {}", self.usage);

        if !self.subcommands.is_empty() {
            out.push_str("\nCommands:\n");
            let width = self
                .subcommands
                .iter()
                .map(|cmd| cmd.name.len())
                .max()
                .unwrap_or(0);
            for cmd in self.subcommands {
                let _ = writeln!(out, "  {:<width$}  {}", cmd.name, cmd.summary);
            }
        }

        for group in self.options {
            let _ = writeln!(out, "\n{}:", group.heading);
            for opt in group.options {
                match opt.short {
                    Some(short) => {
                        let _ = writeln!(out, "  {short}, {}", opt.long);
                    }
                    None => {
                        let _ = writeln!(out, "      {}", opt.long);
                    }
                }
                for line in opt.description {
                    let _ = writeln!(out, "          {line}");
                }
            }
        }

        for section in self.sections {
            let _ = writeln!(out, "\n{}:", section.heading);
            for line in section.lines {
                let _ = writeln!(out, "  {line}");
            }
        }

        out
    }
}

const HELP_OPTION: OptionSpec = OptionSpec {
    short: Some("-h"),
    long: "--help",
    description: &["Print help to stdout and exit 0"],
};

const ROOT_HELP_OPTION: OptionSpec = OptionSpec {
    short: Some("-h"),
    long: "--help",
    description: &["Print help to stdout and exit 0 (use `<COMMAND> --help` for subcommand help)"],
};

const VERSION_OPTION: OptionSpec = OptionSpec {
    short: Some("-v, -V"),
    long: "--version",
    description: &["Print `tinybrowser <version>` to stdout and exit 0"],
};

const PROFILE_OPTION: OptionSpec = OptionSpec {
    short: None,
    long: "--profile <NAME>",
    description: &["Profile name (`[A-Za-z0-9._-]+`, max 64 bytes) [default: default]"],
};

const RENDERER_OPTION: OptionSpec = OptionSpec {
    short: None,
    long: "--renderer",
    description: &[
        "Internal: run a child renderer worker over inherited file descriptor 0.",
        "Spawned automatically by the daemon; cannot be combined with commands or daemon options.",
    ],
};

const ROOT_OPTIONS: &[OptionGroup] = &[OptionGroup {
    heading: "Options",
    options: &[RENDERER_OPTION, VERSION_OPTION, ROOT_HELP_OPTION],
}];

const STANDARD_OPTIONS: &[OptionGroup] = &[OptionGroup {
    heading: "Options",
    options: &[VERSION_OPTION, HELP_OPTION],
}];

const DAEMON_CONTROL_OPTIONS: &[OptionGroup] = &[OptionGroup {
    heading: "Options",
    options: &[PROFILE_OPTION, VERSION_OPTION, HELP_OPTION],
}];

const DAEMON_RUN_OPTIONS: &[OptionGroup] = &[OptionGroup {
    heading: "Options",
    options: &[
        PROFILE_OPTION,
        OptionSpec {
            short: None,
            long: "--port <PORT>",
            description: &[
                "Bind `127.0.0.1:<PORT>` (`0..=65535`; default `0` selects an ephemeral port)",
            ],
        },
        OptionSpec {
            short: None,
            long: "--proxy <URI>",
            description: &[
                "Outbound HTTP/HTTPS proxy (`http://<host>[:<port>]` or `https://<host>[:<port>]`)",
            ],
        },
        OptionSpec {
            short: None,
            long: "--identity <NAME>",
            description: &["Browser identity: `tinybrowser` (default) or `chrome`"],
        },
        OptionSpec {
            short: None,
            long: "--user-agent <VALUE>",
            description: &[
                "Custom `User-Agent` header value; cannot be combined with `--identity`",
            ],
        },
        OptionSpec {
            short: None,
            long: "--resolve <PATTERN=ADDR>",
            description: &[
                "Override DNS resolution (repeatable): `<host|*.domain>=<ip>[:<port>|fail]`",
            ],
        },
        OptionSpec {
            short: None,
            long: "--tls-ca <PATH>",
            description: &["Trust an additional PEM CA certificate file (repeatable)"],
        },
        OptionSpec {
            short: None,
            long: "--extension-test-api",
            description: &["Expose the chrome.test API for the extension API test corpus"],
        },
        OptionSpec {
            short: None,
            long: "--allow-user-scripts",
            description: &["Enable the chrome.userScripts API for extensions"],
        },
        OptionSpec {
            short: None,
            long: "--log-level <LEVEL>",
            description: &[
                "Minimum log level: `error`, `warn`, `info`, `debug`, or `trace` [default: info]",
                "Overrides `TINYBROWSER_LOG`.",
            ],
        },
        OptionSpec {
            short: None,
            long: "--log-file <PATH>",
            description: &[
                "Write logs to `<PATH>` instead of `$XDG_DATA_HOME/tinybrowser/logs/<profile>.log`",
            ],
        },
        OptionSpec {
            short: None,
            long: "--verbose",
            description: &["Shorthand for `--log-level=debug`"],
        },
        OptionSpec {
            short: None,
            long: "--no-sandbox",
            description: &[
                "Disable the renderer OS process sandbox (Landlock/seccomp, Seatbelt, Job Object).",
                "Dangerous: use only inside an already-isolated container or sandbox where the host",
                "kernel does not permit the renderer sandbox.",
            ],
        },
        OptionSpec {
            short: None,
            long: "--extension <PATH>",
            description: &["Install an unpacked extension directory persistently (repeatable)"],
        },
        OptionSpec {
            short: None,
            long: "--extension-grant <PERM>",
            description: &[
                "Grant one API permission name or host match pattern to every --extension (repeatable; required unless --extension-grant-declared is used)",
            ],
        },
        OptionSpec {
            short: None,
            long: "--extension-grant-declared",
            description: &[
                "Grant every permission each --extension manifest declares (required unless --extension-grant is used)",
            ],
        },
        VERSION_OPTION,
        HELP_OPTION,
    ],
}];

const ROOT_SECTIONS: &[HelpSection] = &[
    HelpSection {
        heading: "Workflow",
        lines: &[
            "1. Start the browser once per profile (stays open across tabs and commands):",
            "     tinybrowser daemon start",
            "   Waits until the server is bound and a renderer is verified ready, then prints:",
            r#"     {"profile":"default","pid":12345,"host":"127.0.0.1","port":41234,"url":"http://127.0.0.1:41234"}"#,
            "   Running `tinybrowser daemon start` again for the same profile reuses the running daemon.",
            "2. Connect any CDP or W3C WebDriver client to `http://127.0.0.1:<port>`:",
            "   - Playwright / CDP: `chromium.connectOverCDP(\"http://127.0.0.1:<port>\")`",
            "     One blank page target is pre-created at startup (`browser.contexts()[0].pages()[0]`).",
            r#"   - W3C WebDriver: `POST http://127.0.0.1:<port>/session` with body `{"capabilities":{}}`"#,
            "3. Inspect or stop explicitly when done:",
            "     tinybrowser daemon status",
            "     tinybrowser daemon stop",
        ],
    },
    HelpSection {
        heading: "Exit codes",
        lines: &[
            "0  Success (`--help`, `--version`, `daemon start`, `daemon stop`, healthy `daemon status`, or clean `daemon serve` exit)",
            "1  Runtime, renderer startup, bind, or I/O failure, or `daemon status` when daemon is stopped/unhealthy",
            "2  Command-line usage or flag validation error (details written to stderr)",
        ],
    },
    HelpSection {
        heading: "Documentation",
        lines: &[
            "Full documentation, WebAssembly cheatsheet, and source pointers: https://tinybrowser.ericc.ch/#documentation",
        ],
    },
];

const DAEMON_SECTIONS: &[HelpSection] = &[
    HelpSection {
        heading: "Endpoints (http://127.0.0.1:<port>)",
        lines: &[
            "GET  /json/version         CDP browser metadata and `webSocketDebuggerUrl`",
            "GET  /json/list            CDP open page targets (alias: `GET /json`)",
            "PUT  /json/new?<url>       Open a page target at `url` and return its descriptor (empty opens about:blank)",
            "WS   /devtools/browser     CDP browser WebSocket (flattened `sessionId` routing)",
            "WS   /devtools/page/<id>   CDP page target WebSocket",
            r#"GET  /status               WebDriver readiness probe (`{"value":{"ready":true,"message":"ready"}}`)"#,
            "POST /session              WebDriver Classic create session",
            "*    /session/<id>/...     WebDriver Classic session commands (`url`, `execute/sync`, `execute/async`,",
            "                           `element`, `elements`, `screenshot`, `window`, `cookie`, `timeouts`,",
            "                           `actions`, `permissions`)",
            "WS   /session              WebDriver BiDi WebSocket (standalone BiDi session)",
            "WS   /session/<id>         WebDriver BiDi WebSocket attached to an existing Classic session",
        ],
    },
    HelpSection {
        heading: "Request requirements",
        lines: &[
            "- `Host` header must name a loopback host (`127.0.0.1`, `localhost`, or `[::1]`).",
            "- Omit the `Origin` header (requests with `Origin` return `403 Forbidden`).",
            "- Browser Fetch Metadata headers indicating a page request (`Sec-Fetch-Site` other than `none`,",
            "  `Sec-Fetch-Mode` other than `cors`, `Sec-Fetch-Dest` other than `empty`, or `Sec-Fetch-User`)",
            "  return `403 Forbidden`.",
            "- WebDriver `POST` requests with a `Content-Type` header must use `application/json`.",
            "- `PUT /json/new?<url>` takes the URL raw after `?`; percent-encode a fragment's `#` as `%23`",
            "  because an HTTP request never sends a fragment.",
        ],
    },
    HelpSection {
        heading: "Paths",
        lines: &[
            "Runtime endpoint: `$XDG_RUNTIME_DIR/tinybrowser/<profile>/daemon.json`",
            "Profile lock:     `$XDG_RUNTIME_DIR/tinybrowser/<profile>/lock`",
            "Startup lock:     `$XDG_RUNTIME_DIR/tinybrowser/<profile>/start.lock`",
            "Profile storage:  `$XDG_DATA_HOME/tinybrowser/profiles/<profile>/`",
            "Default log file: `$XDG_DATA_HOME/tinybrowser/logs/<profile>.log`",
        ],
    },
];

static ROOT_SPEC: CommandSpec = CommandSpec {
    name: "tinybrowser",
    summary: "Tiny headless web browser",
    about: "Tiny headless web browser (CDP + W3C WebDriver on one loopback port).",
    usage: "tinybrowser <COMMAND> [OPTIONS]",
    subcommands: &[&DAEMON_SPEC, &EXTENSION_SPEC],
    options: ROOT_OPTIONS,
    sections: ROOT_SECTIONS,
};

static DAEMON_SPEC: CommandSpec = CommandSpec {
    name: "daemon",
    summary: "Manage the profile-locked browser daemon",
    about: "Manage the profile-locked browser daemon (CDP + W3C WebDriver on one loopback port).",
    usage: "tinybrowser daemon <COMMAND> [OPTIONS]",
    subcommands: &[
        &DAEMON_START_SPEC,
        &DAEMON_STATUS_SPEC,
        &DAEMON_STOP_SPEC,
        &DAEMON_SERVE_SPEC,
    ],
    options: STANDARD_OPTIONS,
    sections: DAEMON_SECTIONS,
};

static DAEMON_START_SPEC: CommandSpec = CommandSpec {
    name: "start",
    summary: "Start the browser daemon in the background and wait until ready",
    about: "Start the browser daemon in the background and wait until ready.",
    usage: "tinybrowser daemon start [OPTIONS]",
    subcommands: &[],
    options: DAEMON_RUN_OPTIONS,
    sections: &[],
};

static DAEMON_STATUS_SPEC: CommandSpec = CommandSpec {
    name: "status",
    summary: "Report daemon status and endpoint as JSON (exits 1 when stopped or crashed)",
    about: "Report daemon status and endpoint as JSON (exits 1 when stopped or crashed).",
    usage: "tinybrowser daemon status [OPTIONS]",
    subcommands: &[],
    options: DAEMON_CONTROL_OPTIONS,
    sections: &[],
};

static DAEMON_STOP_SPEC: CommandSpec = CommandSpec {
    name: "stop",
    summary: "Gracefully stop the running daemon for a profile",
    about: "Gracefully stop the running daemon for a profile.",
    usage: "tinybrowser daemon stop [OPTIONS]",
    subcommands: &[],
    options: DAEMON_CONTROL_OPTIONS,
    sections: &[],
};

static DAEMON_SERVE_SPEC: CommandSpec = CommandSpec {
    name: "serve",
    summary: "Run the browser daemon in the foreground (for supervisors / containers)",
    about: "Run the browser daemon in the foreground (for supervisors / containers).",
    usage: "tinybrowser daemon serve [OPTIONS]",
    subcommands: &[],
    options: DAEMON_RUN_OPTIONS,
    sections: &[],
};

static EXTENSION_SPEC: CommandSpec = CommandSpec {
    name: "extension",
    summary: "Install, list, and uninstall Chrome Web Store extensions",
    about: "Install, list, uninstall, and trigger installed MV3 extensions.",
    usage: "tinybrowser extension <COMMAND> [OPTIONS]",
    subcommands: &[
        &EXTENSION_INSTALL_SPEC,
        &EXTENSION_LIST_SPEC,
        &EXTENSION_UNINSTALL_SPEC,
        &EXTENSION_TRIGGER_ACTION_SPEC,
    ],
    options: STANDARD_OPTIONS,
    sections: EXTENSION_SECTIONS,
};

const EXTENSION_OPTIONS: &[OptionGroup] = &[OptionGroup {
    heading: "Options",
    options: &[
        PROFILE_OPTION,
        OptionSpec {
            short: None,
            long: "--json",
            description: &["Print the result as JSON"],
        },
        VERSION_OPTION,
        HELP_OPTION,
    ],
}];

const EXTENSION_PLAIN_OPTIONS: &[OptionGroup] = &[OptionGroup {
    heading: "Options",
    options: &[PROFILE_OPTION, VERSION_OPTION, HELP_OPTION],
}];

static EXTENSION_INSTALL_SPEC: CommandSpec = CommandSpec {
    name: "install",
    summary: "Install an unpacked directory, archive, or Chrome Web Store extension",
    about: "Install an unpacked directory, a `.crx` archive, or a Chrome Web Store extension.\n\n\
            A running daemon owns the profile, so the install goes through it; without a daemon the \
            profile is edited directly. Either way the install is persistent and requires exactly \
            one grant flag.",
    usage: "tinybrowser extension install (--path <DIR>|--archive <FILE>|--web-store <ID|URL>) [OPTIONS]",
    subcommands: &[],
    options: &[
        OptionGroup {
            heading: "Source (exactly one)",
            options: &[
                OptionSpec {
                    short: None,
                    long: "--path <DIR>",
                    description: &["Install an unpacked extension directory"],
                },
                OptionSpec {
                    short: None,
                    long: "--archive <FILE>",
                    description: &["Install a `.crx`/zip archive"],
                },
                OptionSpec {
                    short: None,
                    long: "--web-store <ID|URL>",
                    description: &["Install from the Chrome Web Store by id or listing url"],
                },
            ],
        },
        OptionGroup {
            heading: "Grant",
            options: &[
                OptionSpec {
                    short: None,
                    long: "--grant <PERM>",
                    description: &[
                        "Grant one API permission name or host match pattern (repeatable; required unless --grant-declared is used)",
                    ],
                },
                OptionSpec {
                    short: None,
                    long: "--grant-declared",
                    description: &[
                        "Grant every permission the manifest declares (required unless --grant is used)",
                    ],
                },
            ],
        },
        OptionGroup {
            heading: "Options",
            options: &[PROFILE_OPTION, VERSION_OPTION, HELP_OPTION],
        },
    ],
    sections: &[],
};

static EXTENSION_LIST_SPEC: CommandSpec = CommandSpec {
    name: "list",
    summary: "List installed extensions",
    about: "List installed extensions for the selected profile (or the running daemon).",
    usage: "tinybrowser extension list [OPTIONS]",
    subcommands: &[],
    options: EXTENSION_OPTIONS,
    sections: &[],
};

static EXTENSION_UNINSTALL_SPEC: CommandSpec = CommandSpec {
    name: "uninstall",
    summary: "Uninstall an extension by id",
    about: "Uninstall an extension by id from the running daemon or the selected profile.",
    usage: "tinybrowser extension uninstall <ID> [OPTIONS]",
    subcommands: &[],
    options: EXTENSION_PLAIN_OPTIONS,
    sections: &[],
};

static EXTENSION_TRIGGER_ACTION_SPEC: CommandSpec = CommandSpec {
    name: "trigger-action",
    summary: "Open an extension's action popup for a tab",
    about: "Open an extension's `action.default_popup` in a new tab tied to <TARGET_ID>.\n\n\
            Requires a running daemon. When the extension declares no popup, the action click is \
            queued for the extension instead and the command reports `clicked`.",
    usage: "tinybrowser extension trigger-action <ID> --tab <TARGET_ID> [OPTIONS]",
    subcommands: &[],
    options: &[OptionGroup {
        heading: "Options",
        options: &[
            OptionSpec {
                short: None,
                long: "--tab <TARGET_ID>",
                description: &[
                    "Target tab id (a CDP target id, as printed by `daemon status` clients)",
                ],
            },
            PROFILE_OPTION,
            VERSION_OPTION,
            HELP_OPTION,
        ],
    }],
    sections: &[],
};

const EXTENSION_SECTIONS: &[HelpSection] = &[
    HelpSection {
        heading: "Behaviour",
        lines: &[
            "A running daemon owns the profile; the install goes through it and both states are persistent.",
            "`extension install` requires exactly one of `--grant-declared` or `--grant <PERM>`.",
            "With no grant flag it reads the manifest and exits 2 listing what the extension declares.",
            "`--grant` narrows the grant; `--grant-declared` grants exactly what the manifest asks for.",
        ],
    },
    HelpSection {
        heading: "Exit codes",
        lines: &[
            "0  Success",
            "1  Runtime failure, unknown extension, or a daemon that cannot honour the request",
            "2  Command-line usage, a missing grant, or flag validation error",
        ],
    },
];

pub(crate) fn parse(args: impl Iterator<Item = OsString>) -> Result<Outcome, CliError> {
    Scanner::new(args).scan()
}

struct Scanner<I: Iterator<Item = OsString>> {
    args: Peekable<I>,
    index: usize,
    saw_any: bool,
    end_of_flags: bool,
    path: CommandPath,
    action_index: Option<usize>,
    log_level: Option<LogFlag>,
    log_file: Option<PathBuf>,
    sandbox: Option<RendererSandbox>,
    profile: Option<Profile>,
    port: Option<u16>,
    identity: Option<IdentitySpec>,
    identity_flag: Option<&'static str>,
    network: AgentOptions,
    native: NativeOptions,
    tls_ca: Vec<PathBuf>,
    font_config: Option<PathBuf>,
    font_dirs: Vec<PathBuf>,
    font_dirs_override: bool,
    font_user_dirs: Vec<PathBuf>,
    first_flag: Option<&'static str>,
    first_daemon_run_flag: Option<&'static str>,
    extension: ExtensionScan,
    daemon_extensions: DaemonExtensionScan,
}

#[derive(Default)]
struct ExtensionScan {
    source: Option<ExtensionSourceArg>,
    grants: Vec<String>,
    grant_declared: bool,
    json: bool,
    tab: Option<String>,
    id: Option<String>,
}

#[derive(Default)]
struct DaemonExtensionScan {
    paths: Vec<PathBuf>,
    grants: Vec<String>,
    grant_declared: bool,
    test_api: bool,
    allow_user_scripts: bool,
}

#[derive(Clone, Copy)]
enum LogFlag {
    Level(Level),
    Verbose,
}

impl LogFlag {
    fn name(self) -> &'static str {
        match self {
            Self::Level(_) => "log-level",
            Self::Verbose => "verbose",
        }
    }

    fn repeated_spelling(self) -> &'static str {
        match self {
            Self::Level(_) => "--log-level <LEVEL>",
            Self::Verbose => "--verbose",
        }
    }

    fn level(self) -> Level {
        match self {
            Self::Level(level) => level,
            Self::Verbose => Level::Debug,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommandPath {
    Root,
    Daemon(Option<DaemonAction>),
    Extension(Option<ExtensionActionKind>),
    Renderer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DaemonAction {
    Start,
    Serve,
    Stop,
    Status,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtensionActionKind {
    Install,
    List,
    Uninstall,
    TriggerAction,
}

impl CommandPath {
    fn spec(self) -> &'static CommandSpec {
        match self {
            Self::Root | Self::Renderer => &ROOT_SPEC,
            Self::Daemon(None) => &DAEMON_SPEC,
            Self::Daemon(Some(DaemonAction::Start)) => &DAEMON_START_SPEC,
            Self::Daemon(Some(DaemonAction::Serve)) => &DAEMON_SERVE_SPEC,
            Self::Daemon(Some(DaemonAction::Stop)) => &DAEMON_STOP_SPEC,
            Self::Daemon(Some(DaemonAction::Status)) => &DAEMON_STATUS_SPEC,
            Self::Extension(None) => &EXTENSION_SPEC,
            Self::Extension(Some(ExtensionActionKind::Install)) => &EXTENSION_INSTALL_SPEC,
            Self::Extension(Some(ExtensionActionKind::List)) => &EXTENSION_LIST_SPEC,
            Self::Extension(Some(ExtensionActionKind::Uninstall)) => &EXTENSION_UNINSTALL_SPEC,
            Self::Extension(Some(ExtensionActionKind::TriggerAction)) => {
                &EXTENSION_TRIGGER_ACTION_SPEC
            }
        }
    }
}

impl<I: Iterator<Item = OsString>> Scanner<I> {
    fn new(args: I) -> Self {
        Self {
            args: args.peekable(),
            index: 0,
            saw_any: false,
            end_of_flags: false,
            path: CommandPath::Root,
            action_index: None,
            log_level: None,
            log_file: None,
            sandbox: None,
            profile: None,
            port: None,
            identity: None,
            identity_flag: None,
            network: AgentOptions::default(),
            native: NativeOptions::default(),
            tls_ca: Vec::new(),
            font_config: None,
            font_dirs: Vec::new(),
            font_dirs_override: false,
            font_user_dirs: Vec::new(),
            first_flag: None,
            first_daemon_run_flag: None,
            extension: ExtensionScan::default(),
            daemon_extensions: DaemonExtensionScan::default(),
        }
    }

    fn scan(mut self) -> Result<Outcome, CliError> {
        while let Some(arg) = self.next_arg() {
            let token_index = self.index - 1;
            self.saw_any = true;
            let text = arg.to_str().ok_or(CliError::NotUtf8)?;
            if let Some(outcome) = self.token(text, token_index)? {
                return Ok(outcome);
            }
        }
        self.finish()
    }

    fn next_arg(&mut self) -> Option<OsString> {
        let arg = self.args.next()?;
        self.index += 1;
        Some(arg)
    }

    fn record_flag(&mut self, name: &'static str) {
        if self.first_flag.is_none() {
            self.first_flag = Some(name);
        }
    }

    fn set_log(&mut self, flag: LogFlag) -> Result<(), CliError> {
        match self.log_level {
            None => self.log_level = Some(flag),
            Some(existing) if existing.name() == flag.name() => {
                return Err(CliError::Repeated {
                    spelling: flag.repeated_spelling(),
                });
            }
            Some(_) => return Err(CliError::ConflictingLogLevel),
        }
        self.record_flag(flag.name());
        Ok(())
    }

    fn set_identity(
        &mut self,
        identity: IdentitySpec,
        spelling: &'static str,
    ) -> Result<(), CliError> {
        match self.identity_flag {
            Some(existing) if existing == spelling => {
                return Err(CliError::Repeated { spelling });
            }
            Some(_) => return Err(CliError::ConflictingIdentity),
            None => {}
        }
        self.identity_flag = Some(spelling);
        self.identity = Some(identity);
        Ok(())
    }

    fn token(&mut self, text: &str, token_index: usize) -> Result<Option<Outcome>, CliError> {
        if self.end_of_flags {
            return Err(CliError::UnexpectedArgument(text.to_owned()));
        }
        if text == "--" {
            self.end_of_flags = true;
            return Ok(None);
        }
        if let Some(long) = text.strip_prefix("--") {
            return self.long(long);
        }
        if let Some(short) = text.strip_prefix('-')
            && !short.is_empty()
        {
            return self.short(short);
        }
        self.subcommand(text, token_index)
    }

    fn subcommand(&mut self, text: &str, token_index: usize) -> Result<Option<Outcome>, CliError> {
        match self.path {
            CommandPath::Root => match text {
                "daemon" => {
                    self.path = CommandPath::Daemon(None);
                    Ok(None)
                }
                "extension" => {
                    self.path = CommandPath::Extension(None);
                    Ok(None)
                }
                _ => Err(CliError::UnexpectedArgument(text.to_owned())),
            },
            CommandPath::Daemon(None) => {
                let action = match text {
                    "start" => DaemonAction::Start,
                    "serve" => DaemonAction::Serve,
                    "stop" => DaemonAction::Stop,
                    "status" => DaemonAction::Status,
                    _ => return Err(CliError::UnexpectedArgument(text.to_owned())),
                };
                self.path = CommandPath::Daemon(Some(action));
                self.action_index = Some(token_index);
                Ok(None)
            }
            CommandPath::Extension(None) => {
                let action = match text {
                    "install" => ExtensionActionKind::Install,
                    "list" => ExtensionActionKind::List,
                    "uninstall" => ExtensionActionKind::Uninstall,
                    "trigger-action" => ExtensionActionKind::TriggerAction,
                    _ => return Err(CliError::UnexpectedArgument(text.to_owned())),
                };
                self.path = CommandPath::Extension(Some(action));
                self.action_index = Some(token_index);
                Ok(None)
            }
            CommandPath::Extension(Some(
                ExtensionActionKind::Uninstall | ExtensionActionKind::TriggerAction,
            )) => {
                if self.extension.id.is_some() {
                    return Err(CliError::UnexpectedArgument(text.to_owned()));
                }
                self.extension.id = Some(text.to_owned());
                Ok(None)
            }
            CommandPath::Daemon(Some(_))
            | CommandPath::Extension(Some(_))
            | CommandPath::Renderer => Err(CliError::UnexpectedArgument(text.to_owned())),
        }
    }

    fn long(&mut self, long: &str) -> Result<Option<Outcome>, CliError> {
        let (name, inline) = match long.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (long, None),
        };
        match name {
            "version" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue { flag: "version" });
                }
                Ok(Some(Outcome::Version))
            }
            "help" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue { flag: "help" });
                }
                Ok(Some(Outcome::Help(self.path.spec())))
            }
            "renderer" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue { flag: "renderer" });
                }
                match self.path {
                    CommandPath::Root => {
                        self.path = CommandPath::Renderer;
                        Ok(None)
                    }
                    CommandPath::Renderer => Err(CliError::Repeated {
                        spelling: "--renderer",
                    }),
                    CommandPath::Daemon(_) | CommandPath::Extension(_) => {
                        Err(unexpected("renderer"))
                    }
                }
            }
            "log-level" => {
                let raw = self.value("log-level", "<LEVEL>", inline)?;
                self.set_log(LogFlag::Level(raw.parse()?))?;
                Ok(None)
            }
            "log-file" => {
                let raw = self.value("log-file", "<PATH>", inline)?;
                if self.log_file.is_some() {
                    return Err(CliError::Repeated {
                        spelling: "--log-file <PATH>",
                    });
                }
                self.log_file = Some(PathBuf::from(&raw));
                self.record_flag("log-file");
                Ok(None)
            }
            "verbose" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue { flag: "verbose" });
                }
                self.set_log(LogFlag::Verbose)?;
                Ok(None)
            }
            "no-sandbox" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue { flag: "no-sandbox" });
                }
                if self.sandbox.is_some() {
                    return Err(CliError::Repeated {
                        spelling: "--no-sandbox",
                    });
                }
                self.sandbox = Some(RendererSandbox::Disabled);
                self.record_flag("no-sandbox");
                Ok(None)
            }
            "profile" => {
                let raw = self.value("profile", "<NAME>", inline)?;
                let profile = Profile::parse(&raw)?;
                if self.profile.is_some() {
                    return Err(CliError::Repeated {
                        spelling: "--profile <NAME>",
                    });
                }
                self.profile = Some(profile);
                self.record_flag("profile");
                Ok(None)
            }
            "renderer-font-config"
            | "renderer-font-dir"
            | "renderer-font-user-dir"
            | "renderer-font-dirs-override" => self.renderer_font_flag(name, inline),
            "json" | "path" | "archive" | "web-store" | "grant" | "grant-declared" | "tab" => {
                self.extension_flag(name, inline)
            }
            _ => self.daemon_run_flag(name, inline),
        }
    }

    fn extension_flag(
        &mut self,
        name: &str,
        inline: Option<&str>,
    ) -> Result<Option<Outcome>, CliError> {
        let CommandPath::Extension(Some(action)) = self.path else {
            return Err(unexpected(name));
        };
        match name {
            "json" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue { flag: "json" });
                }
                if action != ExtensionActionKind::List {
                    return Err(unexpected("json"));
                }
                self.extension.json = true;
            }
            "tab" => {
                if action != ExtensionActionKind::TriggerAction {
                    return Err(unexpected("tab"));
                }
                let raw = self.value("tab", "<TARGET_ID>", inline)?;
                if self.extension.tab.replace(raw).is_some() {
                    return Err(CliError::Repeated {
                        spelling: "--tab <TARGET_ID>",
                    });
                }
            }
            "grant" => {
                if action != ExtensionActionKind::Install {
                    return Err(unexpected("grant"));
                }
                let raw = self.value("grant", "<PERM>", inline)?;
                self.extension.grants.push(raw);
            }
            "grant-declared" => {
                if action != ExtensionActionKind::Install {
                    return Err(unexpected("grant-declared"));
                }
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue {
                        flag: "grant-declared",
                    });
                }
                if self.extension.grant_declared {
                    return Err(CliError::Repeated {
                        spelling: "--grant-declared",
                    });
                }
                self.extension.grant_declared = true;
            }
            "path" | "archive" | "web-store" => {
                if action != ExtensionActionKind::Install {
                    return Err(unexpected(name));
                }
                let (flag, placeholder) = match name {
                    "path" => ("path", "<DIR>"),
                    "archive" => ("archive", "<FILE>"),
                    _ => ("web-store", "<ID|URL>"),
                };
                let raw = self.value(flag, placeholder, inline)?;
                if self.extension.source.is_some() {
                    return Err(CliError::ExtensionSourceRepeated);
                }
                self.extension.source = Some(match flag {
                    "path" => ExtensionSourceArg::Path(PathBuf::from(raw)),
                    "archive" => ExtensionSourceArg::Archive(PathBuf::from(raw)),
                    _ => ExtensionSourceArg::WebStore(web_store_id(&raw)?),
                });
            }
            _ => return Err(unexpected(name)),
        }
        Ok(None)
    }

    fn renderer_font_flag(
        &mut self,
        name: &str,
        inline: Option<&str>,
    ) -> Result<Option<Outcome>, CliError> {
        if self.path != CommandPath::Renderer {
            return Err(unexpected(name));
        }
        match name {
            "renderer-font-config" => {
                if self.font_config.is_some() {
                    return Err(CliError::Repeated {
                        spelling: "--renderer-font-config <PATH>",
                    });
                }
                let raw = self.value("renderer-font-config", "<PATH>", inline)?;
                self.font_config = Some(PathBuf::from(raw));
            }
            "renderer-font-dir" => {
                let raw = self.value("renderer-font-dir", "<PATH>", inline)?;
                self.font_dirs.push(PathBuf::from(raw));
            }
            "renderer-font-user-dir" => {
                let raw = self.value("renderer-font-user-dir", "<PATH>", inline)?;
                self.font_user_dirs.push(PathBuf::from(raw));
            }
            "renderer-font-dirs-override" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue {
                        flag: "renderer-font-dirs-override",
                    });
                }
                if self.font_dirs_override {
                    return Err(CliError::Repeated {
                        spelling: "--renderer-font-dirs-override",
                    });
                }
                self.font_dirs_override = true;
            }
            _ => return Err(unexpected(name)),
        }
        Ok(None)
    }

    fn daemon_run_flag(
        &mut self,
        name: &str,
        inline: Option<&str>,
    ) -> Result<Option<Outcome>, CliError> {
        let flag_name = match name {
            "extension-test-api" => set_switch(
                &mut self.daemon_extensions.test_api,
                "extension-test-api",
                "--extension-test-api",
                inline,
            )?,
            "allow-user-scripts" => set_switch(
                &mut self.daemon_extensions.allow_user_scripts,
                "allow-user-scripts",
                "--allow-user-scripts",
                inline,
            )?,
            "port" => {
                let raw = self.value("port", "<PORT>", inline)?;
                let port: u16 = raw
                    .parse()
                    .map_err(|_| CliError::InvalidPort(raw.clone()))?;
                if self.port.is_some() {
                    return Err(CliError::Repeated {
                        spelling: "--port <PORT>",
                    });
                }
                self.port = Some(port);
                "port"
            }
            "resolve" => {
                let raw = self.value("resolve", "<PATTERN=ADDR>", inline)?;
                let rule = raw.parse()?;
                self.native.resolve.push(rule);
                "resolve"
            }
            "tls-ca" => {
                let raw = self.value("tls-ca", "<PATH>", inline)?;
                self.tls_ca.push(PathBuf::from(&raw));
                "tls-ca"
            }
            "proxy" => {
                let raw = self.value("proxy", "<URI>", inline)?;
                let proxy = raw.parse::<Proxy>()?;
                if !matches!(self.native.proxy, ProxyConfig::None) {
                    return Err(CliError::Repeated {
                        spelling: "--proxy <URI>",
                    });
                }
                self.native.proxy = ProxyConfig::All(proxy);
                "proxy"
            }
            "identity" => {
                let raw = self.value("identity", "<NAME>", inline)?;
                let identity = if raw.eq_ignore_ascii_case("tinybrowser") {
                    IdentitySpec::Tinybrowser
                } else if raw.eq_ignore_ascii_case("chrome") {
                    IdentitySpec::Chrome
                } else {
                    return Err(CliError::InvalidIdentityPreset(raw));
                };
                self.set_identity(identity, "--identity <NAME>")?;
                "identity"
            }
            "user-agent" => {
                let raw = self.value("user-agent", "<VALUE>", inline)?;
                let user_agent = UserAgent::parse(&raw).map_err(InvalidIdentity::from)?;
                self.set_identity(IdentitySpec::Custom(user_agent), "--user-agent <VALUE>")?;
                "user-agent"
            }
            "extension" => {
                let raw = self.value("extension", "<PATH>", inline)?;
                self.daemon_extensions.paths.push(PathBuf::from(raw));
                "extension"
            }
            "extension-grant" => {
                let raw = self.value("extension-grant", "<PERM>", inline)?;
                self.daemon_extensions.grants.push(raw);
                "extension-grant"
            }
            "extension-grant-declared" => {
                if inline.is_some() {
                    return Err(CliError::UnexpectedValue {
                        flag: "extension-grant-declared",
                    });
                }
                if self.daemon_extensions.grant_declared {
                    return Err(CliError::Repeated {
                        spelling: "--extension-grant-declared",
                    });
                }
                self.daemon_extensions.grant_declared = true;
                "extension-grant-declared"
            }
            _ => return Err(unexpected(name)),
        };
        self.record_flag(flag_name);
        if self.first_daemon_run_flag.is_none() {
            self.first_daemon_run_flag = Some(flag_name);
        }
        Ok(None)
    }

    fn short(&self, short: &str) -> Result<Option<Outcome>, CliError> {
        match short {
            "v" | "V" => Ok(Some(Outcome::Version)),
            "h" => Ok(Some(Outcome::Help(self.path.spec()))),
            _ => Err(CliError::UnexpectedArgument(format!("-{short}"))),
        }
    }

    fn value(
        &mut self,
        flag: &'static str,
        placeholder: &'static str,
        inline: Option<&str>,
    ) -> Result<String, CliError> {
        let missing = || CliError::MissingValue { flag, placeholder };
        if let Some(raw) = inline {
            if raw.is_empty() {
                return Err(missing());
            }
            return Ok(raw.to_owned());
        }
        let Some(next) = self.args.peek() else {
            return Err(missing());
        };
        let Some(text) = next.to_str() else {
            return Err(CliError::NotUtf8);
        };
        if text.starts_with('-') {
            return Err(missing());
        }
        match self.next_arg() {
            Some(arg) => arg.into_string().map_err(|_| CliError::NotUtf8),
            None => Err(missing()),
        }
    }

    fn finish(mut self) -> Result<Outcome, CliError> {
        if !self.saw_any {
            return Ok(Outcome::Help(&ROOT_SPEC));
        }
        let mode = match self.path {
            CommandPath::Root => return Err(CliError::MissingCommand),
            CommandPath::Daemon(None) => {
                if self.first_flag.is_some() {
                    return Err(CliError::MissingDaemonCommand);
                }
                return Ok(Outcome::Help(&DAEMON_SPEC));
            }
            CommandPath::Extension(None) => {
                if self.first_flag.is_some() {
                    return Err(CliError::MissingExtensionCommand);
                }
                return Ok(Outcome::Help(&EXTENSION_SPEC));
            }
            CommandPath::Extension(Some(action)) => Mode::Extension(self.extension_mode(action)?),
            CommandPath::Renderer => {
                if let Some(flag) = self.first_daemon_run_flag {
                    return Err(unexpected(flag));
                }
                if self.profile.is_some() {
                    return Err(unexpected("profile"));
                }
                let log = self.log_config();
                Mode::Renderer(RendererConfig {
                    sandbox: self.sandbox.unwrap_or(RendererSandbox::Enabled),
                    fonts: FontConfig {
                        config_file: self.font_config,
                        dirs: self.font_dirs_override.then_some(self.font_dirs),
                        user_dirs: self.font_user_dirs,
                    },
                    log,
                })
            }
            CommandPath::Daemon(Some(DaemonAction::Stop)) => {
                self.reject_control_flags()?;
                Mode::Stop {
                    profile: self.profile.unwrap_or_default(),
                }
            }
            CommandPath::Daemon(Some(DaemonAction::Status)) => {
                self.reject_control_flags()?;
                Mode::Status {
                    profile: self.profile.unwrap_or_default(),
                }
            }
            CommandPath::Daemon(Some(DaemonAction::Start)) => {
                if self.daemon_extensions.grant_declared
                    && !self.daemon_extensions.grants.is_empty()
                {
                    return Err(CliError::ConflictingExtensionGrant);
                }
                let extension_grant = if self.daemon_extensions.grant_declared {
                    Some(ExtensionGrantArg::Declared)
                } else if self.daemon_extensions.grants.is_empty() {
                    None
                } else {
                    Some(ExtensionGrantArg::Listed(std::mem::take(
                        &mut self.daemon_extensions.grants,
                    )))
                };
                Mode::Start(StartConfig {
                    profile: self.profile.unwrap_or_default(),
                    port: self.port,
                    command_index: self.action_index.unwrap_or(0),
                    extensions: std::mem::take(&mut self.daemon_extensions.paths),
                    extension_grant,
                })
            }
            CommandPath::Daemon(Some(DaemonAction::Serve)) => {
                Mode::Serve(Box::new(self.serve_config()?))
            }
        };
        Ok(Outcome::Run(Box::new(mode)))
    }

    fn extension_mode(mut self, action: ExtensionActionKind) -> Result<ExtensionMode, CliError> {
        let profile = self.profile.take().unwrap_or_default();
        let action = match action {
            ExtensionActionKind::Install => {
                let Some(source) = self.extension.source.take() else {
                    return Err(CliError::ExtensionSourceMissing);
                };
                if self.extension.grant_declared && !self.extension.grants.is_empty() {
                    return Err(CliError::ConflictingExtensionGrant);
                }
                let grant = if self.extension.grant_declared {
                    Some(ExtensionGrantArg::Declared)
                } else if self.extension.grants.is_empty() {
                    None
                } else {
                    Some(ExtensionGrantArg::Listed(self.extension.grants))
                };
                ExtensionAction::Install { source, grant }
            }
            ExtensionActionKind::List => {
                if self.extension.id.is_some() {
                    return Err(CliError::UnexpectedArgument(
                        self.extension.id.unwrap_or_default(),
                    ));
                }
                ExtensionAction::List {
                    json: self.extension.json,
                }
            }
            ExtensionActionKind::Uninstall => ExtensionAction::Uninstall {
                id: self
                    .extension
                    .id
                    .take()
                    .ok_or(CliError::ExtensionIdMissing("uninstall"))?,
            },
            ExtensionActionKind::TriggerAction => {
                let id = self
                    .extension
                    .id
                    .take()
                    .ok_or(CliError::ExtensionIdMissing("trigger-action"))?;
                let tab = self
                    .extension
                    .tab
                    .take()
                    .ok_or(CliError::ExtensionTabMissing)?;
                ExtensionAction::TriggerAction { id, tab }
            }
        };
        Ok(ExtensionMode { profile, action })
    }

    fn reject_control_flags(&self) -> Result<(), CliError> {
        if let Some(flag) = self.first_daemon_run_flag {
            return Err(unexpected(flag));
        }
        if let Some(log) = &self.log_level {
            return Err(unexpected(log.name()));
        }
        if self.log_file.is_some() {
            return Err(unexpected("log-file"));
        }
        if self.sandbox.is_some() {
            return Err(unexpected("no-sandbox"));
        }
        if !self.daemon_extensions.paths.is_empty() {
            return Err(unexpected("extension"));
        }
        if !self.daemon_extensions.grants.is_empty() {
            return Err(unexpected("extension-grant"));
        }
        if self.daemon_extensions.grant_declared {
            return Err(unexpected("extension-grant-declared"));
        }
        Ok(())
    }

    fn serve_config(mut self) -> Result<ServeConfig, CliError> {
        if self.daemon_extensions.grant_declared && !self.daemon_extensions.grants.is_empty() {
            return Err(CliError::ConflictingExtensionGrant);
        }
        let extension_grant = if self.daemon_extensions.grant_declared {
            Some(ExtensionGrantArg::Declared)
        } else if self.daemon_extensions.grants.is_empty() {
            None
        } else {
            Some(ExtensionGrantArg::Listed(std::mem::take(
                &mut self.daemon_extensions.grants,
            )))
        };
        if let Some(identity) = self.identity.take() {
            self.network.identity = ValidIdentity::try_from(identity)?;
        }
        for path in &self.tls_ca {
            self.native.tls_cas.push(read_ca(path)?);
        }
        let log = self.log_config();
        let renderer_call_policy = renderer_call_policy_from_env()?;
        Ok(ServeConfig {
            config: BrowserConfig {
                profile: self.profile.unwrap_or_default(),
                network: self.network,
                proxy: self.native.proxy,
                resolve: self.native.resolve,
                tls_ca: self.native.tls_cas,
                log_level: log.level,
                renderer_call_policy,
                service_worker_idle_timeout: service_worker_idle_timeout_from_env()?,
                allow_user_scripts: self.daemon_extensions.allow_user_scripts,
            },
            data_home: default_data_home()?,
            port: self.port,
            sandbox: self.sandbox.unwrap_or(RendererSandbox::Enabled),
            process_limit: process_limit_from_env()?,
            fonts: font_config_from_env(),
            renderer_env: renderer_env(),
            log,
            extensions: std::mem::take(&mut self.daemon_extensions.paths),
            extension_grant,
            extension_test: self.daemon_extensions.test_api,
        })
    }

    fn log_config(&self) -> LogConfig {
        let level = self
            .log_level
            .map(LogFlag::level)
            .or_else(env_level)
            .unwrap_or(Level::Info);
        LogConfig {
            level,
            file: self.log_file.clone(),
        }
    }
}

fn set_switch(
    slot: &mut bool,
    name: &'static str,
    spelling: &'static str,
    inline: Option<&str>,
) -> Result<&'static str, CliError> {
    if inline.is_some() {
        return Err(CliError::UnexpectedValue { flag: name });
    }
    if *slot {
        return Err(CliError::Repeated { spelling });
    }
    *slot = true;
    Ok(name)
}

fn env_level() -> Option<Level> {
    std::env::var("TINYBROWSER_LOG")
        .ok()
        .and_then(|value| value.parse().ok())
}

pub(crate) fn default_data_home() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    #[cfg(windows)]
    {
        for var in ["LOCALAPPDATA", "APPDATA"] {
            if let Some(dir) = std::env::var_os(var).filter(|value| !value.is_empty()) {
                return Ok(PathBuf::from(dir));
            }
        }
        if let Some(home) = std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
            return Ok(PathBuf::from(home).join("AppData").join("Local"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
            return Ok(PathBuf::from(home)
                .join("Library")
                .join("Application Support"));
        }
    }
    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(home).join(".local/share"));
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "cannot determine data directory: XDG_DATA_HOME and HOME are unset",
    ))
}

fn renderer_call_policy_from_env() -> Result<RendererCallPolicy, CliError> {
    parse_renderer_call_policy(
        std::env::var_os("TINYBROWSER_RENDERER_REQUEST_TIMEOUT_MS").as_deref(),
    )
}

// https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — a test daemon injects a shorter idle limit through the same option production uses
fn service_worker_idle_timeout_from_env() -> Result<ServiceWorkerIdleTimeout, CliError> {
    parse_service_worker_idle_timeout(
        std::env::var_os("TINYBROWSER_SERVICE_WORKER_IDLE_MS").as_deref(),
    )
}

fn parse_service_worker_idle_timeout(
    value: Option<&OsStr>,
) -> Result<ServiceWorkerIdleTimeout, CliError> {
    let Some(value) = value else {
        return Ok(ServiceWorkerIdleTimeout::default());
    };
    let text = value.to_string_lossy();
    text.parse::<u64>()
        .ok()
        .and_then(|millis| ServiceWorkerIdleTimeout::with_millis(millis).ok())
        .ok_or_else(|| CliError::InvalidServiceWorkerIdleTimeout(text.into_owned()))
}

fn parse_renderer_call_policy(value: Option<&OsStr>) -> Result<RendererCallPolicy, CliError> {
    let Some(value) = value else {
        return Ok(RendererCallPolicy::default());
    };
    let text = value.to_string_lossy();
    text.parse::<u64>()
        .ok()
        .and_then(|millis| RendererCallPolicy::with_request_timeout_millis(millis).ok())
        .ok_or_else(|| CliError::InvalidRendererRequestTimeout(text.into_owned()))
}

fn process_limit_from_env() -> Result<usize, CliError> {
    match std::env::var_os("TINYBROWSER_RENDERER_PROCESS_LIMIT") {
        Some(value) => parse_process_limit(&value),
        None => Ok(default_process_limit()),
    }
}

fn parse_process_limit(value: &OsStr) -> Result<usize, CliError> {
    let text = value.to_string_lossy();
    match text.parse::<usize>() {
        Ok(limit) if limit > 0 => Ok(limit),
        Ok(_) | Err(_) => Err(CliError::InvalidRendererProcessLimit(text.into_owned())),
    }
}

fn default_process_limit() -> usize {
    if let Some(available_kib) = system_memory_kib() {
        return (available_kib / (64 * 1024)).clamp(1, 128);
    }
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .saturating_mul(2)
        .clamp(1, 128)
}

fn system_memory_kib() -> Option<usize> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        parse_meminfo_kib(&text, "MemAvailable:").or_else(|| parse_meminfo_kib(&text, "MemTotal:"))
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let bytes = std::str::from_utf8(&output.stdout)
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()?;
        usize::try_from(bytes / 1024).ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        None
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_meminfo_kib(text: &str, prefix: &str) -> Option<usize> {
    text.lines().find_map(|line| {
        line.strip_prefix(prefix)?
            .split_whitespace()
            .next()?
            .parse::<usize>()
            .ok()
    })
}

fn font_config_from_env() -> FontConfig {
    let config_file = std::env::var_os("FONTCONFIG_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let dirs = std::env::var_os("TINYBROWSER_FONT_DIRS").map(|value| {
        std::env::split_paths(&value)
            .filter(|entry| !entry.as_os_str().is_empty())
            .collect()
    });
    let user_dirs = if let Some(xdg_data) =
        std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty())
    {
        vec![PathBuf::from(xdg_data).join("fonts")]
    } else if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        vec![
            PathBuf::from(&home).join(".local/share/fonts"),
            PathBuf::from(home).join(".fonts"),
        ]
    } else {
        Vec::new()
    };
    FontConfig {
        config_file,
        dirs,
        user_dirs,
    }
}

fn renderer_env() -> Vec<(String, String)> {
    const FORWARDED: &[&str] = &[
        "FONTCONFIG_PATH",
        "XDG_DATA_DIRS",
        "LANG",
        "LC_ALL",
        "TZ",
        "SYSTEMROOT",
    ];
    FORWARDED
        .iter()
        .filter_map(|key| {
            let value = std::env::var(key).ok()?;
            Some(((*key).to_owned(), value))
        })
        .collect()
}

fn unexpected(name: &str) -> CliError {
    CliError::UnexpectedArgument(format!("--{name}"))
}

// https://developer.chrome.com/docs/webstore/using_webstore_api — a listing url is `…/detail/<slug>/<id>`; a bare 32-letter id is accepted too
fn web_store_id(raw: &str) -> Result<String, CliError> {
    if let Ok(id) = browser::ExtensionId::parse(raw) {
        return Ok(id.to_string());
    }
    let invalid = || CliError::InvalidWebStore(raw.to_owned());
    let url = url::Url::parse(raw).map_err(|_| invalid())?;
    let host = url.host_str().ok_or_else(invalid)?;
    let detail = match host {
        "chromewebstore.google.com" => ["detail"].as_slice(),
        "chrome.google.com" => ["webstore", "detail"].as_slice(),
        _ => return Err(invalid()),
    };
    let segments: Vec<&str> = url
        .path_segments()
        .ok_or_else(invalid)?
        .filter(|segment| !segment.is_empty())
        .collect();
    let rest = segments.strip_prefix(detail).ok_or_else(invalid)?;
    if rest.len() != 2 || rest[0].is_empty() {
        return Err(invalid());
    }
    browser::ExtensionId::parse(rest[1])
        .map(|id| id.to_string())
        .map_err(|_| invalid())
}

fn read_ca(path: &std::path::Path) -> Result<TrustedCa, CliError> {
    let pem = std::fs::read(path).map_err(|source| CliError::TlsCa {
        path: path.to_owned(),
        source: TlsCaError::Read(source),
    })?;
    TrustedCa::from_pem(&pem).map_err(|source| CliError::TlsCa {
        path: path.to_owned(),
        source: TlsCaError::Parse(source),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use browser::DEFAULT_RENDERER_REQUEST_TIMEOUT;
    use std::time::Duration;

    fn mode_from(args: impl Iterator<Item = OsString>) -> Mode {
        match parse(args) {
            Ok(Outcome::Run(mode)) => *mode,
            Ok(Outcome::Help(_)) => panic!("expected a mode, got help"),
            Ok(Outcome::Version) => panic!("expected a mode, got version"),
            Err(error) => panic!("parse failed: {error}"),
        }
    }

    #[test]
    fn start_forwards_argv_that_serves_the_same_config() {
        let invocation = [
            "daemon",
            "start",
            "--profile=work",
            "--port=9",
            "--proxy=http://127.0.0.1:1",
            "--resolve=example.test=127.0.0.1",
            "--identity=chrome",
            "--log-level=debug",
            "--log-file=/tmp/tinybrowser.log",
            "--no-sandbox",
        ];
        let Mode::Start(start) = mode_from(invocation.iter().map(OsString::from)) else {
            panic!("expected start");
        };
        let raw: Vec<OsString> = invocation.iter().map(OsString::from).collect();
        let forwarded = start.serve_args(&raw);
        assert_eq!(forwarded[0], raw[0]);
        assert_eq!(forwarded[1], OsString::from("serve"));
        assert_eq!(forwarded[2..], raw[2..]);

        let Mode::Serve(from_start) = mode_from(forwarded.into_iter()) else {
            panic!("forwarded argv must serve");
        };
        let mut direct = invocation;
        direct[1] = "serve";
        let Mode::Serve(from_serve) = mode_from(direct.iter().map(OsString::from)) else {
            panic!("expected serve");
        };

        assert_eq!(from_start.config.profile, from_serve.config.profile);
        assert_eq!(from_start.port, from_serve.port);
        assert_eq!(from_start.sandbox, from_serve.sandbox);
        assert_eq!(from_start.log, from_serve.log);
        assert_eq!(
            from_start.config.network.identity,
            from_serve.config.network.identity
        );
        assert_eq!(from_start.config.resolve, from_serve.config.resolve);
        assert_eq!(
            matches!(from_start.config.proxy, ProxyConfig::None),
            matches!(from_serve.config.proxy, ProxyConfig::None)
        );
        assert_eq!(
            from_start.config.tls_ca.len(),
            from_serve.config.tls_ca.len()
        );
    }

    #[test]
    fn verbose_and_log_level_are_mutually_exclusive() {
        for args in [
            &["daemon", "serve", "--verbose", "--log-level=info"][..],
            &["daemon", "serve", "--log-level=info", "--verbose"],
        ] {
            let outcome = parse(args.iter().map(OsString::from));
            assert!(
                matches!(outcome, Err(CliError::ConflictingLogLevel)),
                "{args:?} must be rejected"
            );
        }
    }

    fn network(args: &[&str]) -> browser::AgentOptions {
        match mode_from(args.iter().map(OsString::from)) {
            Mode::Serve(config) => config.config.network,
            Mode::Start(_)
            | Mode::Stop { .. }
            | Mode::Status { .. }
            | Mode::Renderer(_)
            | Mode::Extension(_) => panic!("expected serve"),
        }
    }

    fn parse_error(args: &[&str]) -> CliError {
        let Err(error) = parse(args.iter().map(OsString::from)) else {
            panic!("expected a parse error");
        };
        error
    }

    #[test]
    fn identity_flag_selects_the_built_in_identity() {
        let chrome = network(&["daemon", "serve", "--identity", "chrome"]);
        assert!(
            chrome
                .identity
                .as_identity()
                .user_agent
                .as_str()
                .contains("Chrome/")
        );
        assert_eq!(chrome.identity.as_identity().vendor, "Google Inc.");

        let tinybrowser = network(&["daemon", "serve", "--identity", "tinybrowser"]);
        assert_eq!(
            tinybrowser.identity,
            browser::AgentOptions::default().identity
        );
    }

    #[test]
    fn user_agent_flag_sets_a_custom_identity_even_when_it_names_chrome() {
        let custom = network(&["daemon", "serve", "--user-agent", "Mozilla/5.0 Chrome/1.0"]);
        assert_eq!(
            custom.identity.as_identity().user_agent.as_str(),
            "Mozilla/5.0 Chrome/1.0"
        );
        assert!(
            custom.identity.as_identity().brands.is_empty(),
            "a custom string never selects the chrome preset"
        );
    }

    #[test]
    fn identity_and_user_agent_cannot_be_combined() {
        let error = parse_error(&[
            "daemon",
            "start",
            "--identity",
            "chrome",
            "--user-agent",
            "probe/1.0",
        ]);
        assert!(matches!(error, CliError::ConflictingIdentity), "{error}");
    }

    #[test]
    fn an_identity_flag_cannot_repeat() {
        let error = parse_error(&[
            "daemon",
            "start",
            "--identity",
            "chrome",
            "--identity",
            "chrome",
        ]);
        assert!(
            matches!(
                error,
                CliError::Repeated {
                    spelling: "--identity <NAME>"
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn an_unknown_identity_preset_is_rejected() {
        let error = parse_error(&["daemon", "serve", "--identity", "firefox"]);
        assert!(
            matches!(error, CliError::InvalidIdentityPreset(ref value) if value == "firefox"),
            "{error}"
        );
    }

    #[test]
    fn a_user_agent_value_must_be_a_header_value() {
        let error = parse_error(&["daemon", "serve", "--user-agent", "bad\nvalue"]);
        assert!(matches!(error, CliError::InvalidUserAgent(_)), "{error}");
    }

    #[test]
    fn an_unset_renderer_request_timeout_uses_the_default() {
        assert_eq!(
            parse_renderer_call_policy(None).unwrap().request_timeout(),
            DEFAULT_RENDERER_REQUEST_TIMEOUT
        );
    }

    #[test]
    fn a_positive_renderer_request_timeout_is_milliseconds() {
        assert_eq!(
            parse_renderer_call_policy(Some(OsStr::new("2500")))
                .unwrap()
                .request_timeout(),
            Duration::from_millis(2_500)
        );
    }

    #[test]
    fn an_invalid_renderer_request_timeout_is_an_error() {
        for value in ["0", "-1", "abc", ""] {
            assert!(
                matches!(
                    parse_renderer_call_policy(Some(OsStr::new(value))),
                    Err(CliError::InvalidRendererRequestTimeout(ref text)) if text == value
                ),
                "{value:?} must be rejected"
            );
        }
    }

    #[test]
    fn an_unset_service_worker_idle_timeout_uses_the_default() {
        assert_eq!(
            parse_service_worker_idle_timeout(None).unwrap(),
            browser::ServiceWorkerIdleTimeout::default()
        );
    }

    #[test]
    fn a_positive_service_worker_idle_timeout_is_milliseconds() {
        assert_eq!(
            parse_service_worker_idle_timeout(Some(OsStr::new("2500")))
                .unwrap()
                .duration(),
            Duration::from_millis(2_500)
        );
    }

    #[test]
    fn an_invalid_service_worker_idle_timeout_is_an_error() {
        for value in ["0", "-1", "abc", ""] {
            assert!(
                matches!(
                    parse_service_worker_idle_timeout(Some(OsStr::new(value))),
                    Err(CliError::InvalidServiceWorkerIdleTimeout(ref text)) if text == value
                ),
                "{value:?} must be rejected"
            );
        }
    }

    #[test]
    fn a_positive_renderer_process_limit_is_used() {
        assert_eq!(parse_process_limit(OsStr::new("3")).unwrap(), 3);
    }

    #[test]
    fn an_invalid_renderer_process_limit_is_an_error() {
        for value in ["0", "-1", "many", ""] {
            assert!(
                matches!(
                    parse_process_limit(OsStr::new(value)),
                    Err(CliError::InvalidRendererProcessLimit(ref text)) if text == value
                ),
                "{value:?} must be rejected"
            );
        }
    }

    #[test]
    fn the_default_renderer_process_limit_stays_bounded() {
        assert!((1..=128).contains(&default_process_limit()));
    }

    fn extension_mode(args: &[&str]) -> ExtensionMode {
        match mode_from(args.iter().map(OsString::from)) {
            Mode::Extension(mode) => mode,
            other => panic!(
                "expected extension mode, got {}",
                match other {
                    Mode::Serve(_) => "serve",
                    Mode::Start(_) => "start",
                    Mode::Stop { .. } => "stop",
                    Mode::Status { .. } => "status",
                    Mode::Renderer(_) => "renderer",
                    Mode::Extension(_) => unreachable!(),
                }
            ),
        }
    }

    #[test]
    fn extension_install_requires_a_grant_flag() {
        let mode = extension_mode(&["extension", "install", "--path", "/tmp/ext"]);
        assert_eq!(mode.profile, Profile::default());
        match mode.action {
            ExtensionAction::Install { source, grant } => {
                assert_eq!(source, ExtensionSourceArg::Path(PathBuf::from("/tmp/ext")));
                assert_eq!(grant, None);
            }
            _ => panic!("expected install"),
        }

        let mode = extension_mode(&[
            "extension",
            "install",
            "--path",
            "/tmp/ext",
            "--grant-declared",
        ]);
        match mode.action {
            ExtensionAction::Install { grant, .. } => {
                assert_eq!(grant, Some(ExtensionGrantArg::Declared));
            }
            _ => panic!("expected install"),
        }
    }

    #[test]
    fn extension_install_parses_an_archive_with_a_listed_grant() {
        let mode = extension_mode(&[
            "extension",
            "install",
            "--archive",
            "/tmp/ext.crx",
            "--grant",
            "storage",
        ]);
        match mode.action {
            ExtensionAction::Install { source, grant } => {
                assert_eq!(
                    source,
                    ExtensionSourceArg::Archive(PathBuf::from("/tmp/ext.crx"))
                );
                assert_eq!(
                    grant,
                    Some(ExtensionGrantArg::Listed(vec!["storage".to_owned()]))
                );
            }
            _ => panic!("expected install"),
        }
    }

    #[test]
    fn extension_install_parses_both_chrome_web_store_listing_urls() {
        for url in [
            "https://chromewebstore.google.com/detail/ublock-origin-lite/cfhdojbkjhnklbpkdaibdccddilifddb?hl=en",
            "https://chrome.google.com/webstore/detail/ublock-origin-lite/cfhdojbkjhnklbpkdaibdccddilifddb?hl=en",
        ] {
            let mode = extension_mode(&[
                "extension",
                "install",
                "--web-store",
                url,
                "--grant",
                "storage",
                "--grant",
                "https://example.test/*",
            ]);
            match mode.action {
                ExtensionAction::Install { source, grant } => {
                    assert_eq!(
                        source,
                        ExtensionSourceArg::WebStore("cfhdojbkjhnklbpkdaibdccddilifddb".to_owned()),
                        "{url}"
                    );
                    assert_eq!(
                        grant,
                        Some(ExtensionGrantArg::Listed(vec![
                            "storage".to_owned(),
                            "https://example.test/*".to_owned()
                        ]))
                    );
                }
                _ => panic!("expected install"),
            }
        }
    }

    #[test]
    fn extension_install_parses_a_bare_web_store_id() {
        let mode = extension_mode(&[
            "extension",
            "install",
            "--web-store",
            "cfhdojbkjhnklbpkdaibdccddilifddb",
            "--grant",
            "storage",
        ]);
        match mode.action {
            ExtensionAction::Install { source, .. } => {
                assert_eq!(
                    source,
                    ExtensionSourceArg::WebStore("cfhdojbkjhnklbpkdaibdccddilifddb".to_owned())
                );
            }
            _ => panic!("expected install"),
        }
    }

    #[test]
    fn extension_install_rejects_a_bare_web_store_url() {
        let error = parse_error(&[
            "extension",
            "install",
            "--web-store",
            "https://chromewebstore.google.com/",
        ]);
        assert!(matches!(error, CliError::InvalidWebStore(_)), "{error}");
        let error = parse_error(&[
            "extension",
            "install",
            "--web-store",
            "https://example.test/detail/cfhdojbkjhnklbpkdaibdccddilifddb",
        ]);
        assert!(matches!(error, CliError::InvalidWebStore(_)), "{error}");
    }

    #[test]
    fn extension_install_rejects_two_sources() {
        let error = parse_error(&[
            "extension",
            "install",
            "--path",
            "/tmp/ext",
            "--archive",
            "/tmp/ext.crx",
        ]);
        assert!(
            matches!(error, CliError::ExtensionSourceRepeated),
            "{error}"
        );
    }

    #[test]
    fn extension_install_requires_a_source() {
        let error = parse_error(&["extension", "install"]);
        assert!(matches!(error, CliError::ExtensionSourceMissing), "{error}");
    }

    #[test]
    fn extension_install_rejects_an_invalid_web_store_id() {
        let error = parse_error(&["extension", "install", "--web-store", "not-an-id"]);
        assert!(
            matches!(error, CliError::InvalidWebStore(ref value) if value == "not-an-id"),
            "{error}"
        );
    }

    #[test]
    fn extension_install_grants_cannot_be_declared_and_listed() {
        let error = parse_error(&[
            "extension",
            "install",
            "--path",
            "/tmp/ext",
            "--grant",
            "storage",
            "--grant-declared",
        ]);
        assert!(
            matches!(error, CliError::ConflictingExtensionGrant),
            "{error}"
        );
    }

    #[test]
    fn extension_trigger_action_requires_a_tab() {
        let error = parse_error(&[
            "extension",
            "trigger-action",
            "cfhdojbkjhnklbpkdaibdccddilifddb",
        ]);
        assert!(matches!(error, CliError::ExtensionTabMissing), "{error}");
        let mode = extension_mode(&[
            "extension",
            "trigger-action",
            "cfhdojbkjhnklbpkdaibdccddilifddb",
            "--tab",
            "7",
        ]);
        assert_eq!(
            mode.action,
            ExtensionAction::TriggerAction {
                id: "cfhdojbkjhnklbpkdaibdccddilifddb".to_owned(),
                tab: "7".to_owned(),
            }
        );
    }

    #[test]
    fn extension_list_can_select_json() {
        let mode = extension_mode(&["extension", "list", "--json"]);
        assert_eq!(mode.action, ExtensionAction::List { json: true });
    }

    #[test]
    fn daemon_run_flags_install_persistent_extensions() {
        let Mode::Serve(config) = mode_from(
            [
                "daemon",
                "serve",
                "--extension",
                "/tmp/a",
                "--extension",
                "/tmp/b",
                "--extension-grant",
                "storage",
            ]
            .iter()
            .map(OsString::from),
        ) else {
            panic!("expected serve");
        };
        assert_eq!(
            config.extensions,
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]
        );
        assert_eq!(
            config.extension_grant,
            Some(ExtensionGrantArg::Listed(vec!["storage".to_owned()]))
        );

        let Mode::Serve(config) = mode_from(
            ["daemon", "serve", "--extension", "/tmp/a"]
                .iter()
                .map(OsString::from),
        ) else {
            panic!("expected serve");
        };
        assert_eq!(config.extension_grant, None);
    }

    #[test]
    fn daemon_start_flags_carry_the_extension_grant_to_the_serve_mode() {
        let Mode::Start(config) = mode_from(
            [
                "daemon",
                "start",
                "--extension",
                "/tmp/a",
                "--extension-grant-declared",
            ]
            .iter()
            .map(OsString::from),
        ) else {
            panic!("expected start");
        };
        assert_eq!(config.extensions, vec![PathBuf::from("/tmp/a")]);
        assert_eq!(config.extension_grant, Some(ExtensionGrantArg::Declared));

        let error = parse_error(&[
            "daemon",
            "start",
            "--extension",
            "/tmp/a",
            "--extension-grant",
            "storage",
            "--extension-grant-declared",
        ]);
        assert!(
            matches!(error, CliError::ConflictingExtensionGrant),
            "{error}"
        );
    }
}
