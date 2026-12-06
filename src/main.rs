mod cli;
mod daemon;

use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use browser::{Profile, default_data_home};
use cli::{Cli, DaemonMode, Mode};
use logging::Level;

fn main() -> ExitCode {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match cli::parse(raw_args.iter().cloned()) {
        Ok(cli::Outcome::Version) => {
            println!("tinybrowser {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(cli::Outcome::Help(spec)) => {
            print!("{}", spec.render_help());
            ExitCode::SUCCESS
        }
        Ok(cli::Outcome::Run(cli)) => {
            let mut handshake = if matches!(cli.mode, Mode::Daemon(DaemonMode::Serve(_))) {
                daemon::HandshakeChannel::from_env()
            } else {
                None
            };
            let needs_logger = matches!(
                cli.mode,
                Mode::Daemon(DaemonMode::Serve(_)) | Mode::Renderer
            );
            if needs_logger && let Err(error) = install_logger(&cli) {
                if let Some(channel) = handshake.take() {
                    channel.send_failed(&error.to_string());
                } else {
                    eprintln!("error: {error}");
                    if let Some(source) = std::error::Error::source(&error) {
                        eprintln!("  caused by: {source}");
                    }
                }
                return ExitCode::from(2);
            }
            let code = run(*cli, &raw_args, handshake);
            if needs_logger && !logging::flush() {
                logging::error!(target: "logging", "file log did not flush before exit");
            }
            code
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: Cli, raw_args: &[OsString], handshake: Option<daemon::HandshakeChannel>) -> ExitCode {
    let sandbox = cli.sandbox;
    match cli.mode {
        Mode::Renderer => match browser::child::serve(sandbox) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                logging::error!(target: "renderer", "{error}");
                ExitCode::from(1)
            }
        },
        Mode::Extension => {
            eprintln!(
                "error: 'tinybrowser extension' is reserved for future Chrome Web Store extension management and is not yet implemented"
            );
            ExitCode::from(1)
        }
        Mode::Daemon(DaemonMode::Serve(config)) => {
            run_browser_process(handshake, |handshake| async move {
                let home = default_data_home()?;
                daemon::serve(
                    &config.profile,
                    &home,
                    config.port,
                    config.network,
                    config.native,
                    sandbox,
                    handshake,
                )
                .await
            })
        }
        Mode::Daemon(DaemonMode::Start {
            config,
            command_index,
        }) => {
            let mut serve_args = raw_args.to_vec();
            if let Some(slot) = serve_args.get_mut(command_index) {
                *slot = OsString::from("serve");
            }
            match default_data_home()
                .and_then(|home| daemon::start(&config.profile, &home, config.port, &serve_args))
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Mode::Daemon(DaemonMode::Stop { profile }) => {
            match default_data_home().and_then(|home| daemon::stop(&profile, &home)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Mode::Daemon(DaemonMode::Status { profile }) => {
            match default_data_home().and_then(|home| daemon::status(&profile, &home)) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(1),
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::from(1)
                }
            }
        }
    }
}

fn install_logger(cli: &Cli) -> Result<(), logging::InstallError> {
    let requested = cli.log_level.or(if cli.verbose {
        Some(Level::Debug)
    } else {
        None
    });
    let level = requested.or_else(env_level).unwrap_or(Level::Info);
    let file = cli.log_file.clone().or_else(|| match &cli.mode {
        Mode::Daemon(DaemonMode::Serve(config)) => profile_log_file(&config.profile),
        Mode::Daemon(
            DaemonMode::Start { .. } | DaemonMode::Stop { .. } | DaemonMode::Status { .. },
        )
        | Mode::Extension
        | Mode::Renderer => None,
    });
    logging::install(level, file, std::time::SystemTime::now)
}

fn env_level() -> Option<Level> {
    std::env::var("TINYBROWSER_LOG")
        .ok()
        .and_then(|value| value.parse().ok())
}

fn profile_log_file(profile: &Profile) -> Option<PathBuf> {
    let home = default_data_home().ok()?;
    Some(daemon::profile_log_file(profile.name(), &home))
}

fn run_browser_process<F>(
    handshake: Option<daemon::HandshakeChannel>,
    build: impl FnOnce(Option<daemon::HandshakeChannel>) -> F,
) -> ExitCode
where
    F: Future<Output = io::Result<()>>,
{
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            if let Some(channel) = handshake {
                channel.send_failed(&format!("runtime failed: {error}"));
            }
            logging::error!(target: "daemon", "runtime failed: {error}");
            return ExitCode::from(1);
        }
    };
    match runtime.block_on(build(handshake)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            logging::error!(target: "daemon", "{error}");
            ExitCode::from(1)
        }
    }
}
