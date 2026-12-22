// https://w3c.github.io/ServiceWorker/

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rquickjs::{Ctx, Exception, Result};
use service_workers::{JobError, UpdateViaCache, WorkerType};

use crate::js::world::World;
use crate::protocol::ServiceWorkerOutcome;

fn worker_type(ctx: &Ctx<'_>, raw: &str) -> Result<WorkerType> {
    match raw {
        "classic" => Ok(WorkerType::Classic),
        "module" => Ok(WorkerType::Module),
        _ => Err(Exception::throw_type(ctx, "Invalid service worker type")),
    }
}

fn update_via_cache(ctx: &Ctx<'_>, raw: &str) -> Result<UpdateViaCache> {
    match raw {
        "imports" => Ok(UpdateViaCache::Imports),
        "all" => Ok(UpdateViaCache::All),
        "none" => Ok(UpdateViaCache::None),
        _ => Err(Exception::throw_type(
            ctx,
            "Invalid service worker updateViaCache",
        )),
    }
}

fn error_json(error: JobError) -> String {
    serde_json::json!({ "error": error }).to_string()
}

fn job_json(job: std::result::Result<u64, JobError>) -> String {
    match job {
        Ok(job) => serde_json::json!({ "job": job }).to_string(),
        Err(error) => error_json(error),
    }
}

pub(crate) fn install(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    install_container(&host, world)?;
    install_registration(ctx, &host, world)
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-register
fn install_container(host: &rquickjs::Object<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let register_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerRegister",
        rquickjs::prelude::Func::from(
            move |ctx: Ctx<'_>,
                  script_url: String,
                  scope: Option<String>,
                  kind: String,
                  update: String,
                  client_url: String|
                  -> Result<String> {
                let worker_type = worker_type(&ctx, &kind)?;
                let update_via_cache = update_via_cache(&ctx, &update)?;
                let Some(register_world) = register_world.upgrade() else {
                    return Ok(error_json(JobError::NotFound));
                };
                let (frame, services) = {
                    let world = register_world.borrow();
                    (world.target(), Arc::clone(&world.runtime.services))
                };
                let reply = services.register_service_worker(
                    frame,
                    &script_url,
                    scope.as_deref(),
                    worker_type,
                    update_via_cache,
                    &client_url,
                );
                Ok(match reply {
                    Ok(ServiceWorkerOutcome::Registration(registration)) => {
                        serde_json::json!({ "registration": registration }).to_string()
                    }
                    Ok(ServiceWorkerOutcome::Job(job)) => {
                        serde_json::json!({ "job": job }).to_string()
                    }
                    Err(error) => error_json(error),
                })
            },
        ),
    )?;

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    let client_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerClient",
        rquickjs::prelude::Func::from(
            move |focused: bool, visibility_state: String| -> Option<String> {
                let client_world = client_world.upgrade()?;
                let (frame, client_url, services) = {
                    let world = client_world.borrow();
                    (
                        world.frame()?,
                        world.doc().document_url.to_string(),
                        Arc::clone(&world.runtime.services),
                    )
                };
                let frame_type = if frame == crate::protocol::FrameId::MAIN {
                    "top-level"
                } else {
                    "nested"
                };
                services
                    .service_worker_client(
                        frame,
                        &client_url,
                        frame_type,
                        focused,
                        &visibility_state,
                    )
                    .and_then(|client| serde_json::to_string(&client).ok())
            },
        ),
    )?;

    Ok(())
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration
fn install_registration(
    _ctx: &Ctx<'_>,
    host: &rquickjs::Object<'_>,
    world: &Rc<RefCell<World>>,
) -> Result<()> {
    let get_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerGetRegistration",
        rquickjs::prelude::Func::from(move |client_url: String| -> Option<String> {
            let get_world = get_world.upgrade()?;
            let (frame, services) = {
                let world = get_world.borrow();
                (world.target(), Arc::clone(&world.runtime.services))
            };
            services
                .service_worker_registration(frame, &client_url)
                .and_then(|registration| registration.to_json())
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    let get_all_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerGetRegistrations",
        rquickjs::prelude::Func::from(move |client_url: String| -> Vec<String> {
            let Some(get_all_world) = get_all_world.upgrade() else {
                return Vec::new();
            };
            let (frame, services) = {
                let world = get_all_world.borrow();
                (world.target(), Arc::clone(&world.runtime.services))
            };
            services
                .service_worker_registrations(frame, &client_url)
                .iter()
                .filter_map(service_workers::RegistrationSnapshot::to_json)
                .collect()
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-update
    let update_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerUpdate",
        rquickjs::prelude::Func::from(move |scope: String, client_url: String| -> String {
            let Some(update_world) = update_world.upgrade() else {
                return error_json(JobError::NotFound);
            };
            let (frame, services) = {
                let world = update_world.borrow();
                (world.target(), Arc::clone(&world.runtime.services))
            };
            job_json(services.update_service_worker(frame, &scope, &client_url))
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister
    let unregister_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerUnregister",
        rquickjs::prelude::Func::from(move |scope: String, client_url: String| -> String {
            let Some(unregister_world) = unregister_world.upgrade() else {
                return error_json(JobError::NotFound);
            };
            let (frame, services) = {
                let world = unregister_world.borrow();
                (world.target(), Arc::clone(&world.runtime.services))
            };
            job_json(services.unregister_service_worker(frame, &scope, &client_url))
        }),
    )?;

    install_service_worker_ports(host, world)?;

    Ok(())
}

// https://w3c.github.io/ServiceWorker/#service-worker-postmessage
fn install_service_worker_ports(
    host: &rquickjs::Object<'_>,
    world: &Rc<RefCell<World>>,
) -> Result<()> {
    let post_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerPostMessage",
        rquickjs::prelude::Func::from(
            move |scope: String,
                  data: String,
                  ports: Vec<String>,
                  worker_id: Option<u64>|
                  -> bool {
                let Some(post_world) = post_world.upgrade() else {
                    return false;
                };
                let (frame, client_url, services) = {
                    let world = post_world.borrow();
                    (
                        world.target(),
                        world.doc().document_url.to_string(),
                        Arc::clone(&world.runtime.services),
                    )
                };
                services.post_service_worker_message(
                    frame,
                    &scope,
                    &data,
                    &client_url,
                    &ports,
                    worker_id,
                )
            },
        ),
    )?;

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    let relay_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerPortRegister",
        rquickjs::prelude::Func::from(move |endpoint: Option<String>| -> Option<String> {
            let relay_world = relay_world.upgrade()?;
            let (frame, client_url, services) = {
                let world = relay_world.borrow();
                (
                    world.target(),
                    world.doc().document_url.to_string(),
                    Arc::clone(&world.runtime.services),
                )
            };
            let endpoint = endpoint.and_then(|raw| raw.parse::<u64>().ok());
            services.service_worker_port_register(frame, &client_url, endpoint)
        }),
    )?;

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    let post_port_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerPortPost",
        rquickjs::prelude::Func::from(move |token: String, data: String| {
            if let Some(post_port_world) = post_port_world.upgrade() {
                let services = Arc::clone(&post_port_world.borrow().runtime.services);
                services.service_worker_port_post(&token, &data);
            }
        }),
    )?;

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
    let focus_world = Rc::downgrade(world);
    host.set(
        "__tbFocusWindow",
        rquickjs::prelude::Func::from(move || {
            let Some(focus_world) = focus_world.upgrade() else {
                return;
            };
            let (frame, services) = {
                let world = focus_world.borrow();
                let Some(frame) = world.frame() else {
                    return;
                };
                world.runtime.shared.lock().focused_frame = frame;
                (frame, Arc::clone(&world.runtime.services))
            };
            services.service_worker_focus_frame(frame);
        }),
    )?;

    Ok(())
}

fn install_worker_info(host: &rquickjs::Object<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let info_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerScope",
        rquickjs::prelude::Func::from(move || {
            info_world
                .upgrade()
                .and_then(|world| {
                    world
                        .borrow()
                        .service_worker()
                        .map(|(_, scope)| scope.to_owned())
                })
                .unwrap_or_default()
        }),
    )?;
    let id_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerId",
        rquickjs::prelude::Func::from(move || {
            id_world
                .upgrade()
                .and_then(|world| world.borrow().service_worker().map(|(worker, _)| worker))
                .unwrap_or(0)
        }),
    )?;
    let skip_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerSkipWaiting",
        rquickjs::prelude::Func::from(move || {
            let Some(skip_world) = skip_world.upgrade() else {
                return;
            };
            let world = skip_world.borrow();
            let Some((worker, _)) = world.service_worker() else {
                return;
            };
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.skip_service_worker_waiting(worker);
        }),
    )?;
    Ok(())
}

// https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface
pub(crate) fn install_worker(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    install_worker_info(&host, world)?;
    install_worker_clients(&host, world)?;

    // https://w3c.github.io/ServiceWorker/#client-postmessage
    let message_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerPostClientMessage",
        rquickjs::prelude::Func::from(move |client: String, data: String, ports: Vec<String>| {
            let Some(message_world) = message_world.upgrade() else {
                return;
            };
            let world = message_world.borrow();
            let Some((worker, _)) = world.service_worker() else {
                return;
            };
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            let client = service_workers::ClientId::new(client);
            services.post_client_message(worker, &client, &data, &ports);
        }),
    )?;

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    let worker_port_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerWorkerPortRegister",
        rquickjs::prelude::Func::from(
            move |client: String, endpoint: Option<String>| -> Option<String> {
                let worker_port_world = worker_port_world.upgrade()?;
                let world = worker_port_world.borrow();
                let (worker, _) = world.service_worker()?;
                let services = Arc::clone(&world.runtime.services);
                drop(world);
                let client = service_workers::ClientId::new(client);
                let endpoint = endpoint.and_then(|raw| raw.parse::<u64>().ok());
                services.service_worker_worker_port_register(worker, &client, endpoint)
            },
        ),
    )?;

    // https://w3c.github.io/ServiceWorker/#installation-algorithm
    let install_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerInstallFinished",
        rquickjs::prelude::Func::from(move |worker: u64, success: bool| {
            let Some(install_world) = install_world.upgrade() else {
                return;
            };
            let world = install_world.borrow();
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.service_worker_install_finished(worker, success);
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#activation-algorithm
    let activate_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerActivateFinished",
        rquickjs::prelude::Func::from(move |worker: u64| {
            let Some(activate_world) = activate_world.upgrade() else {
                return;
            };
            let world = activate_world.borrow();
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.service_worker_activate_finished(worker);
        }),
    )?;

    Ok(())
}

// https://w3c.github.io/ServiceWorker/#clients-matchall
fn install_worker_clients(host: &rquickjs::Object<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    // https://w3c.github.io/ServiceWorker/#clients-matchall
    let clients_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerClients",
        rquickjs::prelude::Func::from(
            move |include_uncontrolled: bool, client_type: Option<String>| -> Vec<String> {
                let Some(clients_world) = clients_world.upgrade() else {
                    return Vec::new();
                };
                let world = clients_world.borrow();
                let Some((worker, _)) = world.service_worker() else {
                    return Vec::new();
                };
                let services = Arc::clone(&world.runtime.services);
                drop(world);
                services
                    .service_worker_clients(worker, include_uncontrolled, client_type.as_deref())
                    .iter()
                    .filter_map(|info| serde_json::to_string(info).ok())
                    .collect()
            },
        ),
    )?;

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    let worker_client_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerWorkerClient",
        rquickjs::prelude::Func::from(move |client_type: String, url: String| -> Option<String> {
            let worker_client_world = worker_client_world.upgrade()?;
            let (frame, services) = {
                let world = worker_client_world.borrow();
                (world.target(), Arc::clone(&world.runtime.services))
            };
            services
                .service_worker_worker_client(frame, &url, &client_type)
                .and_then(|client| serde_json::to_string(&client).ok())
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
    let claim_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerClaim",
        rquickjs::prelude::Func::from(move || {
            let Some(claim_world) = claim_world.upgrade() else {
                return;
            };
            let world = claim_world.borrow();
            let Some((worker, _)) = world.service_worker() else {
                return;
            };
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.service_worker_claim(worker);
        }),
    )?;

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    let relay_world = Rc::downgrade(world);
    host.set(
        "__tbServiceWorkerPortPost",
        rquickjs::prelude::Func::from(move |token: String, data: String| {
            let Some(relay_world) = relay_world.upgrade() else {
                return;
            };
            let world = relay_world.borrow();
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.service_worker_port_post(&token, &data);
        }),
    )?;

    Ok(())
}
