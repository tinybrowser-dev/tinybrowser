use url::Url;

use crate::{
    Action, JobError, RegisterError, RegisterInput, RegisterOutcome, RegistrationSnapshot,
    Registry, StorageKey, UpdateViaCache, WorkerState, WorkerType,
};

fn key() -> StorageKey {
    StorageKey::new("https://example.test")
}

fn url(raw: &str) -> Url {
    Url::parse(raw).expect("test URL parses")
}

fn input(script: &str, scope: &str) -> RegisterInput {
    RegisterInput {
        script_url: url(script),
        scope: Some(url(scope)),
        worker_type: WorkerType::Classic,
        update_via_cache: UpdateViaCache::Imports,
        service_worker_allowed: None,
    }
}

fn drain(registry: &mut Registry) -> Vec<Action> {
    let mut actions = Vec::new();
    while let Some(action) = registry.next_action() {
        actions.push(action);
    }
    actions
}

fn snapshot(registry: &Registry) -> RegistrationSnapshot {
    registry
        .registration(&key(), &url("https://example.test/app/"))
        .expect("registration")
}

fn installed(registry: &mut Registry, script: &str, scope: &str) -> u64 {
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(script, scope),
        )
        .expect("register")
    else {
        panic!("a new registration queues a job");
    };
    let Action::FetchScript { worker, .. } = registry.next_action().expect("fetch") else {
        panic!("fetch action");
    };
    registry.script_loaded(job, true);
    let actions = drain(registry);
    assert!(matches!(actions[1], Action::Resolved { job: resolved, .. } if resolved == job));
    registry.install_finished(worker, true);
    let actions = drain(registry);
    let Action::Activate { worker: active, .. } = actions
        .into_iter()
        .find(|action| matches!(action, Action::Activate { .. }))
        .expect("activation")
    else {
        panic!("activation");
    };
    registry.activate_finished(active);
    drain(registry);
    let _ = worker;
    active
}

#[test]
fn a_new_registration_installs_and_activates_in_algorithm_order() {
    let mut registry = Registry::new();
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw.js",
                "https://example.test/app/",
            ),
        )
        .expect("register")
    else {
        panic!("new registration queues a job");
    };
    let Action::FetchScript {
        job: fetched,
        worker,
        script_url,
        ..
    } = registry.next_action().expect("fetch action")
    else {
        panic!("fetch action");
    };
    assert_eq!(fetched, job);
    assert_eq!(script_url.as_str(), "https://example.test/app/sw.js");

    registry.script_loaded(job, true);
    let actions = drain(&mut registry);
    assert!(
        matches!(&actions[0], Action::Changed { registration, .. }
            if registration.installing.as_ref().is_some_and(|w| w.id == worker && w.state == WorkerState::Installing)),
        "the installing worker is announced before the job resolves: {actions:?}"
    );
    assert!(
        matches!(&actions[1], Action::Resolved { job: resolved, registration }
            if *resolved == job && registration.installing.as_ref().is_some_and(|w| w.id == worker)),
        "register() resolves at the installing step: {actions:?}"
    );
    assert!(
        matches!(&actions[2], Action::Install { worker: installing, .. }
            if *installing == worker),
        "the install event follows the resolved promise: {actions:?}"
    );

    registry.install_finished(worker, true);
    let actions = drain(&mut registry);
    assert!(
        matches!(&actions[0], Action::Changed { registration, .. }
            if registration.waiting.as_ref().is_some_and(|w| w.id == worker && w.state == WorkerState::Installed)
                && registration.installing.is_none()),
        "install success moves the worker to waiting: {actions:?}"
    );
    let Action::Activate {
        worker: active,
        registration,
    } = &actions[2]
    else {
        panic!("first activation follows install: {actions:?}");
    };
    assert_eq!(*active, worker);
    assert_eq!(
        registration.active.as_ref().map(|w| w.state),
        Some(WorkerState::Activating)
    );
    assert!(registration.waiting.is_none());

    registry.activate_finished(worker);
    let actions = drain(&mut registry);
    assert!(
        matches!(&actions[0], Action::Changed { registration, .. }
            if registration.active.as_ref().is_some_and(|w| w.id == worker && w.state == WorkerState::Activated)),
        "activation finishes in the activated state: {actions:?}"
    );
    assert_eq!(
        snapshot(&registry).active.map(|w| w.state),
        Some(WorkerState::Activated)
    );
}

#[test]
fn a_failed_install_removes_a_first_registration_and_rejects_the_job() {
    let mut registry = Registry::new();
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw.js",
                "https://example.test/app/",
            ),
        )
        .expect("register")
    else {
        panic!("queued");
    };
    let _ = registry.next_action();
    registry.script_loaded(job, false);
    let actions = drain(&mut registry);
    assert!(
        matches!(actions.as_slice(), [Action::Rejected { job: failed, error: JobError::Type }] if *failed == job),
        "a failed fetch rejects with a TypeError: {actions:?}"
    );
    assert!(
        registry
            .registration(&key(), &url("https://example.test/app/"))
            .is_none()
    );
}

#[test]
fn a_failed_install_of_an_update_keeps_the_active_worker() {
    let mut registry = Registry::new();
    let active = installed(
        &mut registry,
        "https://example.test/app/sw-v1.js",
        "https://example.test/app/",
    );
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw-v2.js",
                "https://example.test/app/",
            ),
        )
        .expect("update registration")
    else {
        panic!("queued");
    };
    let Action::FetchScript { worker, .. } = registry.next_action().expect("fetch") else {
        panic!("fetch");
    };
    registry.script_loaded(job, true);
    drain(&mut registry);
    registry.install_finished(worker, false);
    let actions = drain(&mut registry);
    let registration = snapshot(&registry);
    assert_eq!(registration.active.map(|w| w.id), Some(active));
    assert!(registration.installing.is_none());
    assert!(registration.waiting.is_none());
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::Changed { .. })),
        "the surviving active worker is announced: {actions:?}"
    );
}

// https://storage.spec.whatwg.org/#storage-key
#[test]
fn a_storage_key_is_an_origin() {
    assert_eq!(
        StorageKey::parse("https://example.test/path?q#f"),
        Some(StorageKey::new("https://example.test"))
    );
    assert_eq!(
        StorageKey::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/sw.js"),
        Some(StorageKey::new(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
        ))
    );
    assert_eq!(StorageKey::parse("data:text/plain,hello"), None);
    assert_eq!(StorageKey::parse("not a url"), None);
}

// https://developer.chrome.com/docs/extensions/develop/concepts/service-workers
#[test]
fn registering_an_extension_worker_uses_its_scheme_and_host_origin() {
    let mut registry = Registry::new();
    let extension = StorageKey::new("chrome-extension://abcdefghijklmnopabcdefghijklmnop");
    let register = |registry: &mut Registry| {
        registry.start_register(
            &extension,
            &url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/manifest.json"),
            RegisterInput {
                script_url: url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/js/sw.js"),
                scope: Some(url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/")),
                worker_type: WorkerType::Classic,
                update_via_cache: UpdateViaCache::Imports,
                service_worker_allowed: Some(url(
                    "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
                )),
            },
        )
    };
    let RegisterOutcome::Queued(job) = register(&mut registry).expect("register") else {
        panic!("a new registration queues a job");
    };
    let Action::FetchScript { worker, .. } = registry.next_action().expect("fetch") else {
        panic!("fetch");
    };
    registry.script_loaded(job, true);
    let actions = drain(&mut registry);
    assert!(
        actions.iter().any(
            |action| matches!(action, Action::Resolved { registration, .. }
            if registration.scope == "chrome-extension://abcdefghijklmnopabcdefghijklmnop/")
        ),
        "the extension worker registers: {actions:?}"
    );
    registry.install_finished(worker, true);
    drain(&mut registry);
    registry.activate_finished(worker);
    assert!(
        !drain(&mut registry).is_empty(),
        "the extension worker activates"
    );
}

#[test]
fn a_root_scope_needs_the_allowed_prefix_the_browser_grants_an_extension() {
    let extension = StorageKey::new("chrome-extension://abcdefghijklmnopabcdefghijklmnop");
    let mut registry = Registry::new();
    assert_eq!(
        registry.start_register(
            &extension,
            &url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/manifest.json"),
            RegisterInput {
                script_url: url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/js/sw.js"),
                scope: Some(url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/")),
                worker_type: WorkerType::Classic,
                update_via_cache: UpdateViaCache::Imports,
                service_worker_allowed: None,
            },
        ),
        Err(RegisterError::Security),
        "a scope above the script directory is rejected without the grant"
    );
    assert!(
        registry
            .start_register(
                &extension,
                &url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/manifest.json"),
                RegisterInput {
                    script_url: url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/js/sw.js"),
                    scope: Some(url("chrome-extension://abcdefghijklmnopabcdefghijklmnop/")),
                    worker_type: WorkerType::Classic,
                    update_via_cache: UpdateViaCache::Imports,
                    service_worker_allowed: Some(url(
                        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
                    )),
                },
            )
            .is_ok()
    );
}

#[test]
fn registering_without_a_scope_uses_the_script_directory() {
    let mut registry = Registry::new();
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            RegisterInput {
                script_url: url("https://example.test/app/sw.js"),
                scope: None,
                worker_type: WorkerType::Classic,
                update_via_cache: UpdateViaCache::Imports,
                service_worker_allowed: None,
            },
        )
        .expect("register")
    else {
        panic!("a new registration queues a job");
    };
    let Action::FetchScript { .. } = registry.next_action().expect("fetch") else {
        panic!("fetch");
    };
    registry.script_loaded(job, true);
    let actions = drain(&mut registry);
    assert!(
        matches!(&actions[1], Action::Resolved { job: resolved, registration }
            if *resolved == job && registration.scope == "https://example.test/app/"),
        "the default scope is the script's directory: {actions:?}"
    );
}

#[test]
fn registering_the_same_script_and_scope_resolves_without_a_job() {
    let mut registry = Registry::new();
    let active = installed(
        &mut registry,
        "https://example.test/app/sw.js",
        "https://example.test/app/",
    );
    let outcome = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw.js",
                "https://example.test/app/",
            ),
        )
        .expect("duplicate register");
    let RegisterOutcome::Resolved(registration) = outcome else {
        panic!("an identical registration resolves immediately");
    };
    assert_eq!(registration.active.map(|w| w.id), Some(active));
    assert!(registry.next_action().is_none(), "no algorithm step runs");
}

#[test]
fn an_update_waits_for_skip_waiting_and_then_replaces_the_active_worker() {
    let mut registry = Registry::new();
    let active = installed(
        &mut registry,
        "https://example.test/app/sw-v1.js",
        "https://example.test/app/",
    );
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw-v2.js",
                "https://example.test/app/",
            ),
        )
        .expect("update registration")
    else {
        panic!("queued");
    };
    let Action::FetchScript { worker, .. } = registry.next_action().expect("fetch") else {
        panic!("fetch");
    };
    registry.script_loaded(job, true);
    drain(&mut registry);
    registry.install_finished(worker, true);
    let actions = drain(&mut registry);
    let waiting = snapshot(&registry).waiting.expect("waiting worker");
    assert_eq!(waiting.state, WorkerState::Installed);
    assert_eq!(snapshot(&registry).active.map(|w| w.id), Some(active));
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, Action::Activate { .. })),
        "an update does not activate while clients can use the old worker: {actions:?}"
    );

    registry.skip_waiting(waiting.id);
    let actions = drain(&mut registry);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::Terminate { worker } if *worker == active)),
        "skipWaiting terminates the old active worker: {actions:?}"
    );
    let Action::Activate { worker, .. } = actions
        .into_iter()
        .find(|action| matches!(action, Action::Activate { .. }))
        .expect("activation")
    else {
        panic!("activation");
    };
    assert_eq!(worker, waiting.id);
    registry.activate_finished(worker);
    drain(&mut registry);
    let registration = snapshot(&registry);
    assert_eq!(registration.active.map(|w| w.id), Some(waiting.id));
    assert!(registration.waiting.is_none());
}

#[test]
fn skip_waiting_from_an_installing_worker_activates_after_install() {
    let mut registry = Registry::new();
    let RegisterOutcome::Queued(job) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw.js",
                "https://example.test/app/",
            ),
        )
        .expect("register")
    else {
        panic!("queued");
    };
    let Action::FetchScript { worker, .. } = registry.next_action().expect("fetch") else {
        panic!("fetch");
    };
    registry.script_loaded(job, true);
    drain(&mut registry);
    registry.skip_waiting(worker);
    assert!(
        registry.next_action().is_none(),
        "nothing activates while the install event is still running"
    );
    registry.install_finished(worker, true);
    let actions = drain(&mut registry);
    assert!(
        actions.iter().any(|action| matches!(action, Action::Activate { worker: activated, .. } if *activated == worker)),
        "the install completion tries activation again: {actions:?}"
    );
}

#[test]
fn unregister_removes_the_registration_and_terminates_every_worker() {
    let mut registry = Registry::new();
    let active = installed(
        &mut registry,
        "https://example.test/app/sw.js",
        "https://example.test/app/",
    );
    let job = registry.unregister(&key(), &url("https://example.test/app/"));
    let actions = drain(&mut registry);
    let mut terminated: Vec<u64> = actions
        .iter()
        .filter_map(|action| match action {
            Action::Terminate { worker } => Some(*worker),
            _ => None,
        })
        .collect();
    terminated.sort_unstable();
    assert_eq!(terminated, vec![active]);
    assert!(
        actions.iter().any(|action| matches!(action, Action::Unregistered { job: id, removed } if *id == job && *removed)),
        "unregister resolves true: {actions:?}"
    );
    assert!(
        registry
            .registration(&key(), &url("https://example.test/app/"))
            .is_none()
    );
    assert_eq!(
        registry.registrations(&key()),
        Vec::new(),
        "the registration map entry is gone"
    );
}

#[test]
fn unregistering_an_unknown_scope_resolves_false() {
    let mut registry = Registry::new();
    let job = registry.unregister(&key(), &url("https://example.test/none/"));
    let actions = drain(&mut registry);
    assert_eq!(
        actions,
        vec![Action::Unregistered {
            job,
            removed: false
        },]
    );
}

#[test]
fn scope_matching_uses_the_longest_prefix_across_registrations() {
    let mut registry = Registry::new();
    installed(
        &mut registry,
        "https://example.test/a/sw.js",
        "https://example.test/a/",
    );
    installed(
        &mut registry,
        "https://example.test/a/deep/sw.js",
        "https://example.test/a/deep/",
    );
    // https://w3c.github.io/ServiceWorker/#scope-match-algorithm — prefix matching is string based.
    assert_eq!(
        registry
            .matching(&key(), &url("https://example.test/a/deep/page.html"))
            .map(|registration| registration.scope),
        Some("https://example.test/a/deep/".into())
    );
    assert_eq!(
        registry
            .matching(&key(), &url("https://example.test/a/other.html"))
            .map(|registration| registration.scope),
        Some("https://example.test/a/".into())
    );
    assert_eq!(
        registry
            .matching(&key(), &url("https://example.test/prefix-of/file"))
            .map(|registration| registration.scope),
        None
    );
    assert_eq!(
        registry
            .matching(
                &StorageKey::new("https://other.test"),
                &url("https://example.test/a/x")
            )
            .map(|registration| registration.scope),
        None,
        "another storage key never matches"
    );
}

#[test]
fn registration_urls_are_validated_and_normalized() {
    let mut registry = Registry::new();
    assert_eq!(
        registry.start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw.js",
                "https://example.test/app%2Fsw/"
            )
        ),
        Err(RegisterError::InvalidUrl)
    );
    assert_eq!(
        registry.start_register(
            &key(),
            &url("https://example.test/page.html"),
            input("https://example.test/app/sw.js", "data:text/html,")
        ),
        Err(RegisterError::InvalidUrl)
    );
    assert_eq!(
        registry.start_register(
            &key(),
            &url("https://example.test/page.html"),
            input(
                "https://example.test/app/sw.js",
                "https://example.test/other/"
            )
        ),
        Err(RegisterError::Security)
    );
    assert_eq!(
        registry.start_register(
            &key(),
            &url("https://example.test/page.html"),
            input("https://example.test/app/sw.js", "https://example.test/app")
        ),
        Err(RegisterError::Security)
    );
    assert_eq!(
        registry
            .start_register(
                &key(),
                &url("https://example.test/page.html"),
                input(
                    "https://example.test/app/sw.js",
                    "https://example.test/app/"
                )
            )
            .map(|_| ()),
        Ok(())
    );
    assert_eq!(
        registry.start_register(
            &key(),
            &url("https://other.test/page.html"),
            RegisterInput {
                script_url: url("https://example.test/app/sw.js"),
                scope: Some(url("https://example.test/app/")),
                worker_type: WorkerType::Classic,
                update_via_cache: UpdateViaCache::Imports,
                service_worker_allowed: None,
            }
        ),
        Err(RegisterError::Security)
    );
}

#[test]
fn a_later_register_waits_for_the_running_job() {
    let mut registry = Registry::new();
    let RegisterOutcome::Queued(first) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input("https://example.test/a/sw.js", "https://example.test/a/"),
        )
        .expect("register a")
    else {
        panic!("queued");
    };
    let RegisterOutcome::Queued(second) = registry
        .start_register(
            &key(),
            &url("https://example.test/page.html"),
            input("https://example.test/b/sw.js", "https://example.test/b/"),
        )
        .expect("register b")
    else {
        panic!("queued");
    };
    let Action::FetchScript { job, worker, .. } = registry.next_action().expect("first fetch")
    else {
        panic!("fetch");
    };
    assert_eq!(job, first);
    assert!(registry.next_action().is_none(), "one job runs at a time");
    registry.script_loaded(first, true);
    let actions = drain(&mut registry);
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, Action::FetchScript { job, .. } if *job == second)),
        "the second job starts only after the first finishes: {actions:?}"
    );
    registry.install_finished(worker, true);
    let actions = drain(&mut registry);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::FetchScript { job, .. } if *job == second)),
        "the queued register runs next: {actions:?}"
    );
}

#[test]
fn updating_an_unknown_registration_is_not_found() {
    let mut registry = Registry::new();
    assert_eq!(
        registry.update(&key(), &url("https://example.test/missing/")),
        Err(JobError::NotFound)
    );
}

#[test]
fn the_worker_running_claim_is_tracked_per_version() {
    let mut registry = Registry::new();
    let active = installed(
        &mut registry,
        "https://example.test/app/sw.js",
        "https://example.test/app/",
    );
    assert!(!registry.is_running(active));
    registry.worker_started(active);
    assert!(registry.is_running(active));
    registry.worker_stopped(active);
    assert!(!registry.is_running(active));
    assert!(
        !registry.is_running(active + 1000),
        "an unknown worker is never running"
    );
}
