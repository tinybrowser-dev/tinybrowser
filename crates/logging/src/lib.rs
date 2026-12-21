mod crash;
#[cfg(not(target_family = "wasm"))]
mod file;
mod format;
#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::NativeSink;

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }

    const fn code(self) -> u8 {
        match self {
            Self::Error => 0,
            Self::Warn => 1,
            Self::Info => 2,
            Self::Debug => 3,
            Self::Trace => 4,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Error),
            1 => Some(Self::Warn),
            2 => Some(Self::Info),
            3 => Some(Self::Debug),
            4 => Some(Self::Trace),
            _ => None,
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Level {
    type Err = ParseLevelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "error" => Ok(Self::Error),
            "warn" | "warning" => Ok(Self::Warn),
            "info" => Ok(Self::Info),
            "debug" => Ok(Self::Debug),
            "trace" => Ok(Self::Trace),
            _ => Err(ParseLevelError),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseLevelError;

impl fmt::Display for ParseLevelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown log level; expected error, warn, info, debug, or trace")
    }
}

impl std::error::Error for ParseLevelError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Queued,
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlushOutcome {
    NoSink,
    Flushed,
    TimedOut,
    Disconnected,
}

pub trait Sink: Send + Sync {
    fn emit(&self, level: Level, line: String);
    fn emit_crash(&self, level: Level, line: &str);
    fn flush(&self) -> FlushOutcome;
}

#[derive(Debug)]
pub enum InstallError {
    AlreadyInstalled,
    Open { path: PathBuf, source: io::Error },
    SpawnWriter(io::Error),
}

impl fmt::Display for InstallError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyInstalled => formatter.write_str("logger already installed"),
            Self::Open { path, .. } => {
                write!(formatter, "cannot open log file {}", path.display())
            }
            Self::SpawnWriter(_) => formatter.write_str("cannot start the log writer"),
        }
    }
}

impl std::error::Error for InstallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Open { source, .. } | Self::SpawnWriter(source) => Some(source),
            Self::AlreadyInstalled => None,
        }
    }
}

pub fn install(
    level: Level,
    sink: Box<dyn Sink>,
    clock: fn() -> SystemTime,
) -> Result<(), InstallError> {
    let _guard = INSTALL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if LOGGER.get().is_some() {
        return Err(InstallError::AlreadyInstalled);
    }
    let logger = Logger::new(level, sink, clock);
    LOGGER
        .set(logger)
        .map_err(|_| InstallError::AlreadyInstalled)?;
    crash::install(LOGGER.get().ok_or(InstallError::AlreadyInstalled)?);
    Ok(())
}

pub fn set_level(level: Level) -> bool {
    let Some(logger) = LOGGER.get() else {
        return false;
    };
    logger.set_level(level);
    true
}

struct Logger {
    level: AtomicU8,
    clock: fn() -> SystemTime,
    sink: Box<dyn Sink>,
}

impl Logger {
    fn new(level: Level, sink: Box<dyn Sink>, clock: fn() -> SystemTime) -> Self {
        Self {
            level: AtomicU8::new(level.code()),
            clock,
            sink,
        }
    }

    fn enabled(&self, level: Level) -> bool {
        Level::from_code(self.level.load(Ordering::Relaxed)).is_some_and(|current| level <= current)
    }

    fn level(&self) -> Option<Level> {
        Level::from_code(self.level.load(Ordering::Relaxed))
    }

    fn set_level(&self, level: Level) {
        self.level.store(level.code(), Ordering::Relaxed);
    }

    fn log(&self, level: Level, target: &str, args: fmt::Arguments<'_>) {
        if self.enabled(level) {
            self.sink
                .emit(level, format::record((self.clock)(), level, target, args));
        }
    }

    fn log_forwarded(&self, line: &str) {
        self.sink.emit(Level::Info, format::forwarded(line));
    }

    fn flush(&self) -> FlushOutcome {
        self.sink.flush()
    }
}

static LOGGER: OnceLock<Logger> = OnceLock::new();
static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static DROPPED_LINES: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub fn enabled(level: Level) -> bool {
    LOGGER.get().is_some_and(|logger| logger.enabled(level))
}

#[must_use]
pub fn level() -> Option<Level> {
    LOGGER.get().and_then(Logger::level)
}

#[must_use]
pub fn dropped_lines() -> u64 {
    DROPPED_LINES.load(Ordering::Relaxed)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn note_dropped_line() {
    DROPPED_LINES.fetch_add(1, Ordering::Relaxed);
}

pub fn log(level: Level, target: &str, args: fmt::Arguments<'_>) {
    if let Some(logger) = LOGGER.get() {
        logger.log(level, target, args);
    }
}

pub fn log_forwarded(line: &str) {
    if let Some(logger) = LOGGER.get() {
        logger.log_forwarded(line);
    }
}

#[must_use]
pub fn flush() -> FlushOutcome {
    LOGGER.get().map_or(FlushOutcome::NoSink, Logger::flush)
}

#[macro_export]
macro_rules! error {
    (target: $target:expr, $($arg:tt)*) => {
        if $crate::enabled($crate::Level::Error) {
            $crate::log($crate::Level::Error, $target, format_args!($($arg)*))
        }
    };
    ($($arg:tt)*) => {
        if $crate::enabled($crate::Level::Error) {
            $crate::log($crate::Level::Error, module_path!(), format_args!($($arg)*))
        }
    };
}

#[macro_export]
macro_rules! warn {
    (target: $target:expr, $($arg:tt)*) => {
        if $crate::enabled($crate::Level::Warn) {
            $crate::log($crate::Level::Warn, $target, format_args!($($arg)*))
        }
    };
    ($($arg:tt)*) => {
        if $crate::enabled($crate::Level::Warn) {
            $crate::log($crate::Level::Warn, module_path!(), format_args!($($arg)*))
        }
    };
}

#[macro_export]
macro_rules! info {
    (target: $target:expr, $($arg:tt)*) => {
        if $crate::enabled($crate::Level::Info) {
            $crate::log($crate::Level::Info, $target, format_args!($($arg)*))
        }
    };
    ($($arg:tt)*) => {
        if $crate::enabled($crate::Level::Info) {
            $crate::log($crate::Level::Info, module_path!(), format_args!($($arg)*))
        }
    };
}

#[macro_export]
macro_rules! debug {
    (target: $target:expr, $($arg:tt)*) => {
        if $crate::enabled($crate::Level::Debug) {
            $crate::log($crate::Level::Debug, $target, format_args!($($arg)*))
        }
    };
    ($($arg:tt)*) => {
        if $crate::enabled($crate::Level::Debug) {
            $crate::log($crate::Level::Debug, module_path!(), format_args!($($arg)*))
        }
    };
}

#[macro_export]
macro_rules! trace {
    (target: $target:expr, $($arg:tt)*) => {
        if $crate::enabled($crate::Level::Trace) {
            $crate::log($crate::Level::Trace, $target, format_args!($($arg)*))
        }
    };
    ($($arg:tt)*) => {
        if $crate::enabled($crate::Level::Trace) {
            $crate::log($crate::Level::Trace, module_path!(), format_args!($($arg)*))
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, PoisonError};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<String>>>);

    impl Capture {
        fn lines(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    impl Sink for Capture {
        fn emit(&self, _level: Level, line: String) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line);
        }

        fn emit_crash(&self, _level: Level, line: &str) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line.to_owned());
        }

        fn flush(&self) -> FlushOutcome {
            FlushOutcome::Flushed
        }
    }

    #[test]
    fn levels_parse_and_display() {
        assert_eq!("error".parse::<Level>(), Ok(Level::Error));
        assert_eq!("WARNING".parse::<Level>(), Ok(Level::Warn));
        assert_eq!("Info".parse::<Level>(), Ok(Level::Info));
        assert_eq!("debug".parse::<Level>(), Ok(Level::Debug));
        assert_eq!("trace".parse::<Level>(), Ok(Level::Trace));
        assert!("verbose".parse::<Level>().is_err());
        assert_eq!(Level::Warn.to_string(), "WARN");
    }

    #[test]
    fn threshold_filters_less_severe_records() {
        let logger = Logger::new(Level::Info, Box::new(Capture::default()), SystemTime::now);
        assert!(logger.enabled(Level::Error));
        assert!(logger.enabled(Level::Info));
        assert!(!logger.enabled(Level::Debug));
    }

    #[test]
    fn set_level_changes_the_active_threshold() {
        let logger = Logger::new(Level::Info, Box::new(Capture::default()), SystemTime::now);
        logger.set_level(Level::Debug);
        assert!(logger.enabled(Level::Debug));
        assert_eq!(logger.level(), Some(Level::Debug));
    }

    #[test]
    fn records_stamp_with_the_injected_clock() {
        let capture = Capture::default();
        let logger = Logger::new(Level::Info, Box::new(capture.clone()), || {
            SystemTime::UNIX_EPOCH
        });
        logger.log(Level::Info, "test", format_args!("stamped"));
        assert_eq!(
            capture.lines(),
            vec!["1970-01-01T00:00:00.000Z INFO test stamped\n".to_owned()]
        );
    }

    #[test]
    fn disabled_macros_do_not_evaluate_arguments() {
        let mut evaluated = false;
        crate::info!(target: "test", "{}", {
            evaluated = true;
            "value"
        });
        assert!(!evaluated, "a filtered macro must not run its arguments");
    }
}
