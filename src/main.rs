#![recursion_limit = "256"]

mod cli;
mod daemon;
mod extension;

use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::SystemTime;

use browser::Profile;
use cli::{LogConfig, Mode, RendererConfig, ServeConfig, StartConfig};
use daemon::{DaemonStatus, Readiness};

fn main() -> ExitCode {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut handshake = daemon::HandshakeChannel::from_env();
    match cli::parse(raw_args.iter().cloned()) {
        Ok(cli::Outcome::Version) => {
            println!("tinybrowser {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(cli::Outcome::Help(spec)) => {
            print!("{}", spec.render_help());
            ExitCode::SUCCESS
        }
        Ok(cli::Outcome::Run(mode)) => run(*mode, &raw_args, handshake),
        Err(error) => {
            report_startup(&mut handshake, &error);
            ExitCode::from(2)
        }
    }
}

fn run(mode: Mode, raw_args: &[OsString], handshake: Option<daemon::HandshakeChannel>) -> ExitCode {
    match mode {
        Mode::Serve(config) => serve(*config, handshake),
        Mode::Start(config) => start(&config, raw_args),
        Mode::Stop { profile } => stop(&profile),
        Mode::Status { profile } => status(&profile),
        Mode::Renderer(config) => renderer(&config),
        Mode::Extension(mode) => extension(mode),
    }
}

fn serve(mut config: ServeConfig, mut handshake: Option<daemon::HandshakeChannel>) -> ExitCode {
    match crate::extension::resolve_startup_grant(
        &config.extensions,
        config.extension_grant.as_ref(),
    ) {
        Ok(grant) => config.extension_grant = grant,
        Err(error) => {
            report(&error);
            return ExitCode::from(error.exit_code());
        }
    }
    let default_log = profile_log_file(&config.config.profile);
    if let Err(error) = install_logger(&config.log, default_log) {
        report_startup(&mut handshake, &error);
        return ExitCode::from(2);
    }
    let code = run_browser_process(handshake, |handshake| async move {
        daemon::serve(config, handshake).await
    });
    flush_logs();
    code
}

fn start(config: &StartConfig, raw_args: &[OsString]) -> ExitCode {
    if let Err(error) =
        crate::extension::resolve_startup_grant(&config.extensions, config.extension_grant.as_ref())
    {
        report(&error);
        return ExitCode::from(error.exit_code());
    }
    let serve_args = config.serve_args(raw_args);
    let result = cli::default_data_home()
        .map_err(daemon::DaemonError::from)
        .and_then(|home| daemon::start(&config.profile, &home, config.port, &serve_args));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            ExitCode::from(1)
        }
    }
}

fn stop(profile: &Profile) -> ExitCode {
    let result = cli::default_data_home()
        .map_err(daemon::DaemonError::from)
        .and_then(|home| daemon::stop(profile, &home));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            ExitCode::from(1)
        }
    }
}

fn status(profile: &Profile) -> ExitCode {
    let result = cli::default_data_home()
        .map_err(daemon::DaemonError::from)
        .and_then(|home| daemon::status(profile, &home));
    match result {
        Ok(status) => {
            daemon::publish_status(&status, profile);
            match status {
                DaemonStatus::Running {
                    readiness: Readiness::Ready,
                    ..
                } => ExitCode::SUCCESS,
                DaemonStatus::Running { .. }
                | DaemonStatus::Starting
                | DaemonStatus::Stopped
                | DaemonStatus::Crashed { .. } => ExitCode::from(1),
            }
        }
        Err(error) => {
            report(&error);
            ExitCode::from(1)
        }
    }
}

fn renderer(config: &RendererConfig) -> ExitCode {
    if let Err(error) = install_logger(&config.log, None) {
        report(&error);
        return ExitCode::from(2);
    }
    let code = match browser::child::serve(config.sandbox, config.fonts.clone()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            logging::error!(target: "renderer", "{}", error_chain(&error));
            ExitCode::from(1)
        }
    };
    flush_logs();
    code
}

fn extension(mode: cli::ExtensionMode) -> ExitCode {
    match crate::extension::run(mode) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            ExitCode::from(error.exit_code())
        }
    }
}

fn install_logger(
    log: &LogConfig,
    default_file: Option<PathBuf>,
) -> Result<(), logging::InstallError> {
    let sink = logging::NativeSink::new(log.file.clone().or(default_file))?;
    logging::install(log.level, Box::new(sink), SystemTime::now)
}

fn flush_logs() {
    match logging::flush() {
        logging::FlushOutcome::NoSink | logging::FlushOutcome::Flushed => {}
        logging::FlushOutcome::TimedOut => {
            logging::error!(target: "logging", "file log did not flush before exit");
        }
        logging::FlushOutcome::Disconnected => {
            logging::error!(target: "logging", "file log writer disconnected before exit");
        }
    }
}

fn profile_log_file(profile: &Profile) -> Option<PathBuf> {
    let home = cli::default_data_home().ok()?;
    Some(daemon::profile_log_file(profile.name(), &home))
}

fn report_startup(handshake: &mut Option<daemon::HandshakeChannel>, error: &dyn std::error::Error) {
    match handshake.take() {
        Some(channel) => channel.send_failed(&error_chain(error)),
        None => report(error),
    }
}

fn report(error: &dyn std::error::Error) {
    eprintln!("error: {error}");
    let mut source = error.source();
    while let Some(cause) = source {
        eprintln!("  caused by: {cause}");
        source = cause.source();
    }
}

pub(crate) fn error_chain(error: &dyn std::error::Error) -> String {
    let mut described = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        described.push_str(": ");
        described.push_str(&cause.to_string());
        source = cause.source();
    }
    described
}

fn run_browser_process<F, E>(
    handshake: Option<daemon::HandshakeChannel>,
    build: impl FnOnce(Option<daemon::HandshakeChannel>) -> F,
) -> ExitCode
where
    F: Future<Output = Result<(), E>>,
    E: std::error::Error,
{
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            if let Some(channel) = handshake {
                channel.send_failed(&error.to_string());
            }
            logging::error!(target: "daemon", "runtime failed: {error}");
            return ExitCode::from(1);
        }
    };
    match runtime.block_on(build(handshake)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            logging::error!(target: "daemon", "{}", error_chain(&error));
            ExitCode::from(1)
        }
    }
}
