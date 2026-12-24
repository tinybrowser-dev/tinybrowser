use crate::fixture::Fixture;

#[test]
fn version_short_circuits_anywhere() {
    let fixture = Fixture::new("tinybrowser-version-global");
    for args in [
        &["daemon", "start", "--profile=default", "-v"][..],
        &["daemon", "-V"],
        &["extension", "--version"],
        &["--renderer", "--version"],
        &["daemon", "serve", "--port=0", "-V"],
        &["daemon", "stop", "-v"],
    ] {
        let output = fixture.run_cli(args);
        assert!(output.status.success(), "{args:?}");
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(out.contains("tinybrowser"), "{args:?}: {out}");
        assert!(out.contains(env!("CARGO_PKG_VERSION")), "{args:?}: {out}");
    }
}

#[test]
fn bare_invocation_prints_help() {
    let fixture = Fixture::new("tinybrowser-bare-help");
    let output = fixture.run_cli(&[]);
    assert!(output.status.success());
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        out.contains("Usage: tinybrowser <COMMAND> [OPTIONS]"),
        "{out}"
    );
}

#[test]
fn bare_daemon_prints_daemon_help() {
    let fixture = Fixture::new("tinybrowser-bare-daemon-help");
    let output = fixture.run_cli(&["daemon"]);
    assert!(output.status.success());
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        out.contains("Usage: tinybrowser daemon <COMMAND> [OPTIONS]"),
        "{out}"
    );
    assert!(out.contains("start"), "{out}");
    assert!(out.contains("serve"), "{out}");
}

#[test]
fn flags_without_command_are_rejected() {
    let fixture = Fixture::new("tinybrowser-missing-cmd");
    let output = fixture.run_cli(&["--port=0"]);
    assert_eq!(output.status.code(), Some(2));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("missing command"), "{err}");

    let daemon_output = fixture.run_cli(&["daemon", "--port=0"]);
    assert_eq!(daemon_output.status.code(), Some(2));
    let daemon_err = String::from_utf8_lossy(&daemon_output.stderr);
    assert!(daemon_err.contains("missing subcommand"), "{daemon_err}");
}

#[test]
fn rejects_unknown_log_level() {
    let fixture = Fixture::new("tinybrowser-log-level");
    let output = fixture.run_cli(&["daemon", "serve", "--log-level=noisy"]);
    assert_eq!(output.status.code(), Some(2));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("unknown log level"), "{err}");
}

#[test]
fn help_documents_root_and_subcommands() {
    let fixture = Fixture::new("tinybrowser-help");
    for flag in ["--help", "-h"] {
        let cases: [(&[&str], &[&str], &[&str]); 7] = [
            (
                &[flag],
                &[
                    "Usage: tinybrowser <COMMAND> [OPTIONS]",
                    "Commands:",
                    "\n  daemon     Manage the profile-locked browser daemon",
                    "\n  extension  Install, list, and uninstall Chrome Web Store extensions",
                    "Workflow:",
                    "tinybrowser daemon start",
                    "--renderer",
                ],
                &[],
            ),
            (
                &["daemon", flag],
                &[
                    "Usage: tinybrowser daemon <COMMAND> [OPTIONS]",
                    "\n  start   Start the browser daemon in the background and wait until ready",
                    "\n  status  Report daemon status and endpoint as JSON (exits 1 when stopped or crashed)",
                    "\n  stop    Gracefully stop the running daemon for a profile",
                    "\n  serve   Run the browser daemon in the foreground (for supervisors / containers)",
                    "Endpoints (http://127.0.0.1:<port>):",
                    "daemon.json",
                ],
                &[],
            ),
            (
                &["daemon", "start", flag],
                &[
                    "Usage: tinybrowser daemon start [OPTIONS]",
                    "--port <PORT>",
                    "--profile <NAME>",
                    "--no-sandbox",
                ],
                &[],
            ),
            (
                &["daemon", "status", flag],
                &[
                    "Usage: tinybrowser daemon status [OPTIONS]",
                    "--profile <NAME>",
                ],
                &["--port <PORT>"],
            ),
            (
                &["daemon", "stop", flag],
                &[
                    "Usage: tinybrowser daemon stop [OPTIONS]",
                    "--profile <NAME>",
                ],
                &["--port <PORT>"],
            ),
            (
                &["daemon", "serve", flag],
                &["Usage: tinybrowser daemon serve [OPTIONS]", "--port <PORT>"],
                &[],
            ),
            (
                &["extension", flag],
                &[
                    "Usage: tinybrowser extension <COMMAND> [OPTIONS]",
                    "Chrome Web Store",
                ],
                &[],
            ),
        ];
        for (args, expected, absent) in cases {
            let output = fixture.run_cli(args);
            assert!(output.status.success(), "{args:?}");
            let out = String::from_utf8_lossy(&output.stdout);
            for needle in expected {
                assert!(out.contains(needle), "{args:?}: {out}");
            }
            for needle in absent {
                assert!(!out.contains(needle), "{args:?}: {out}");
            }
        }
    }
}

#[test]
fn extension_without_a_subcommand_prints_help() {
    let fixture = Fixture::new("tinybrowser-extension-help");
    let output = fixture.run_cli(&["extension"]);
    assert!(output.status.success());
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        out.contains("Usage: tinybrowser extension <COMMAND> [OPTIONS]"),
        "{out}"
    );
    assert!(out.contains("install"), "{out}");
    assert!(out.contains("trigger-action"), "{out}");

    let missing = fixture.run_cli(&["extension", "install"]);
    assert_eq!(missing.status.code(), Some(2));
    let missing_err = String::from_utf8_lossy(&missing.stderr);
    assert!(
        missing_err.contains("requires exactly one of --path"),
        "{missing_err}"
    );

    for args in [
        &["extension", "--profile=default"][..],
        &["extension", "--port=4444"],
    ] {
        let bad = fixture.run_cli(args);
        assert_eq!(bad.status.code(), Some(2), "{args:?}");
        let bad_err = String::from_utf8_lossy(&bad.stderr);
        assert!(
            bad_err.contains("missing subcommand for 'extension'"),
            "{args:?}: {bad_err}"
        );
    }
}

#[test]
fn unknown_subcommands_and_positionals_are_rejected() {
    let fixture = Fixture::new("tinybrowser-bad-subcommands");
    for args in [
        &["start"][..],
        &["stop"],
        &["status"],
        &["serve"],
        &["webdriver"],
        &["renderer"],
        &["help"],
        &["daemon", "help"],
        &["daemon", "start", "stop"],
        &["--daemon"],
        &["--webdriver=9"],
        &["--", "daemon"],
        &["--", "nonsense"],
    ] {
        let output = fixture.run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains("unexpected argument"), "{args:?}: {err}");
    }
}

#[test]
fn stop_and_status_reject_daemon_only_flags() {
    let fixture = Fixture::new("tinybrowser-control-flags");
    for args in [
        &["daemon", "stop", "--port=4444"][..],
        &["daemon", "status", "--port=4444"],
        &["daemon", "stop", "--no-sandbox"],
        &["daemon", "status", "--verbose"],
        &["daemon", "stop", "--proxy=http://127.0.0.1:1"],
        &["daemon", "status", "--resolve=*.test=127.0.0.1"],
    ] {
        let output = fixture.run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains("unexpected argument"), "{args:?}: {err}");
    }
}

#[test]
fn repeated_single_value_flags_are_rejected() {
    let fixture = Fixture::new("tinybrowser-repeated-flags");
    for args in [
        &["daemon", "serve", "--verbose", "--verbose"][..],
        &["daemon", "serve", "--log-level=info", "--log-level=debug"],
        &["daemon", "serve", "--profile=a", "--profile=b"],
        &["daemon", "serve", "--port=1", "--port=2"],
        &["daemon", "serve", "--no-sandbox", "--no-sandbox"],
        &["--renderer", "--renderer"],
    ] {
        let output = fixture.run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn rejects_an_invalid_proxy_or_resolve_spec_before_starting() {
    let fixture = Fixture::new("tinybrowser-proxy-resolve");
    for (args, expected) in [
        (
            &[
                "daemon",
                "start",
                "--port=0",
                "--proxy=http://proxy.test/path",
            ][..],
            "proxy URI",
        ),
        (
            &["daemon", "start", "--port=0", "--resolve=not-a-spec"],
            "resolve spec",
        ),
    ] {
        let output = fixture.run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains(expected), "{args:?}: {err}");
    }
}

#[test]
fn unparseable_tls_ca_fails_start_and_serve() {
    for (command, code) in [("start", 1), ("serve", 2)] {
        let fixture = Fixture::new(&format!("tinybrowser-tls-ca-{command}"));
        let ca = fixture.data().join("not-a-cert.pem");
        std::fs::write(&ca, b"not a certificate").expect("write CA");
        let output = fixture.run_cli(&[
            "daemon",
            command,
            "--port=0",
            &format!("--tls-ca={}", ca.display()),
        ]);
        assert_eq!(output.status.code(), Some(code), "{command}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains(&format!("--tls-ca {}:", ca.display())),
            "{err}"
        );
        if command == "start" {
            assert!(!err.contains("unexpected argument"), "{err}");
        }
    }
}

#[test]
fn missing_tls_ca_file_fails_start_and_serve() {
    for (command, code) in [("start", 1), ("serve", 2)] {
        let fixture = Fixture::new(&format!("tinybrowser-tls-ca-missing-{command}"));
        let missing = fixture.data().join("missing/test-ca.pem");
        let output = fixture.run_cli(&[
            "daemon",
            command,
            "--port=0",
            &format!("--tls-ca={}", missing.display()),
        ]);
        assert_eq!(output.status.code(), Some(code), "{command}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains(&format!("--tls-ca {}:", missing.display())),
            "{err}"
        );
        if command == "start" {
            assert!(!err.contains("unexpected argument"), "{err}");
        }
    }
}

#[test]
fn help_wins_over_an_unreadable_tls_ca() {
    let fixture = Fixture::new("tinybrowser-help-tls-ca");
    let output = fixture.run_cli(&["daemon", "start", "--tls-ca=/missing", "--help"]);
    assert!(output.status.success(), "{output:?}");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        out.contains("Usage: tinybrowser daemon start [OPTIONS]"),
        "{out}"
    );
}

#[test]
fn renderer_rejects_daemon_flags_and_commands_in_either_order() {
    let fixture = Fixture::new("tinybrowser-renderer-flag-conflict");
    for args in [
        &["--renderer", "daemon"][..],
        &["daemon", "--renderer"],
        &["daemon", "start", "--renderer"],
        &["daemon", "serve", "--renderer"],
        &["extension", "--renderer"],
        &["--renderer", "--profile=default"],
        &["--profile=default", "--renderer"],
        &["--renderer", "--port=9"],
        &["--port=9", "--renderer"],
        &["--renderer", "--resolve=*.test=127.0.0.1"],
        &["--resolve=*.test=127.0.0.1", "--renderer"],
        &["--renderer", "--proxy=http://127.0.0.1:1"],
        &["--proxy=http://127.0.0.1:1", "--renderer"],
        &["--renderer", "--tls-ca=/missing"],
        &["--tls-ca=/missing", "--renderer"],
    ] {
        let output = fixture.run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains("unexpected argument"), "{args:?}: {err}");
    }
}

#[test]
fn log_file_flag_names_the_log_file() {
    let fixture = Fixture::new("tinybrowser-log-file");
    let path = fixture.data().join("explicit.log");
    let output = fixture.run_cli(&[
        "--log-file",
        path.to_str().expect("utf-8 path"),
        "--renderer",
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let logged = std::fs::read_to_string(&path).expect("log file created");
    assert!(logged.contains("INFO renderer ready"), "{logged}");
}

#[test]
fn no_sandbox_rejects_inline_value() {
    let fixture = Fixture::new("tinybrowser-no-sandbox-value");
    let output = fixture.run_cli(&["daemon", "serve", "--no-sandbox=true"]);
    assert_eq!(output.status.code(), Some(2));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("unexpected value for '--no-sandbox'"), "{err}");
}

#[cfg(target_os = "linux")]
fn proc_seccomp_mode(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Seccomp:") {
            return rest.trim().parse().ok();
        }
    }
    None
}

#[cfg(target_os = "linux")]
#[test]
fn renderer_processes_run_with_seccomp_by_default() {
    let mut fixture = Fixture::new("tinybrowser-seccomp-default");
    let daemon_pid = fixture.spawn_daemon();
    let mut client = fixture.connect();
    let _session = crate::fixture::load_page(
        &mut client,
        "data:text/html,<p>sandbox</p>",
        std::time::Duration::from_secs(10),
    );
    let modes = || -> Vec<Option<u32>> {
        crate::fixture::renderer_children(daemon_pid)
            .into_iter()
            .map(proc_seccomp_mode)
            .collect()
    };
    let after_load = modes();
    assert!(
        after_load.contains(&Some(2)),
        "the renderer that loaded the page must run in seccomp filter mode: {after_load:?}"
    );
    crate::fixture::poll_until("every renderer in seccomp filter mode", || {
        let modes = modes();
        (!modes.is_empty() && modes.iter().all(|mode| *mode == Some(2))).then_some(())
    });
}

#[cfg(target_os = "linux")]
#[test]
fn no_sandbox_disables_renderer_seccomp_and_logs_warning() {
    let mut fixture = Fixture::new("tinybrowser-seccomp-disabled");
    let log_path = fixture.data().join("no-sandbox.log");
    let daemon_pid = fixture.spawn_daemon_args(
        &[
            "--no-sandbox",
            "--log-file",
            log_path.to_str().expect("utf-8 path"),
        ],
        &[],
    );
    let mut client = fixture.connect();
    let _session = crate::fixture::load_page(
        &mut client,
        "data:text/html,<p>nosandbox</p>",
        std::time::Duration::from_secs(10),
    );
    let children = crate::fixture::poll_until("renderer children", || {
        let pids = crate::fixture::renderer_children(daemon_pid);
        (!pids.is_empty()).then_some(pids)
    });
    for pid in children {
        assert_eq!(
            proc_seccomp_mode(pid),
            Some(0),
            "--no-sandbox renderer pid {pid} must not engage seccomp"
        );
    }
    drop(client);
    let logged = crate::fixture::poll_until("sandbox warning logs", || {
        let text = std::fs::read_to_string(&log_path).ok()?;
        (text.contains("WARN browser::sandbox renderer OS sandbox disabled via --no-sandbox")
            && text
                .contains("WARN renderer::sandbox renderer OS sandbox disabled via --no-sandbox"))
        .then_some(text)
    });
    assert!(
        logged.contains("WARN browser::sandbox renderer OS sandbox disabled via --no-sandbox"),
        "{logged}"
    );
    assert!(
        logged.contains("WARN renderer::sandbox renderer OS sandbox disabled via --no-sandbox"),
        "{logged}"
    );
}

#[test]
fn log_file_rejects_missing_and_repeated_values() {
    let fixture = Fixture::new("tinybrowser-log-file-bad");
    for args in [
        &["daemon", "serve", "--log-file"][..],
        &["daemon", "serve", "--log-file="],
        &["daemon", "serve", "--log-file=a.log", "--log-file=b.log"],
    ] {
        let output = fixture.run_cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}
