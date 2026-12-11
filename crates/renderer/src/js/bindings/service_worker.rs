// https://w3c.github.io/ServiceWorker/

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rquickjs::{Ctx, Exception, Result};
use service_workers::{JobError, UpdateViaCache, WorkerType};

use crate::js::world::World;
use crate::protocol::{ServiceWorkerClient, ServiceWorkerOutcome};

fn client_id(world: &World) -> String {
    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a client is one document, so the tab and frame identify it for the lifetime of the page.
    let tab = world
        .runtime
        .tab
        .get()
        .map_or(0, dom::protocol::WindowId::get);
    format!("{}:{}", tab, world.frame().get())
}

fn client(world: &World) -> ServiceWorkerClient {
    ServiceWorkerClient {
        id: client_id(world),
        url: world.doc().document_url.to_string(),
    }
}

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
    let id_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerClientId",
        rquickjs::prelude::Func::from(move || client_id(&id_world.borrow())),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-register
    let register_world = Rc::clone(world);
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
                let (frame, caller, services) = {
                    let world = register_world.borrow();
                    let mut caller = client(&world);
                    caller.url = client_url;
                    (world.frame(), caller, Arc::clone(&world.runtime.services))
                };
                let reply = services.register_service_worker(
                    frame,
                    &script_url,
                    scope.as_deref(),
                    worker_type,
                    update_via_cache,
                    &caller,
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

    Ok(())
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration
fn install_registration(
    _ctx: &Ctx<'_>,
    host: &rquickjs::Object<'_>,
    world: &Rc<RefCell<World>>,
) -> Result<()> {
    let get_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerGetRegistration",
        rquickjs::prelude::Func::from(move |client_url: String| -> Option<String> {
            let (frame, services) = {
                let world = get_world.borrow();
                (world.frame(), Arc::clone(&world.runtime.services))
            };
            services
                .service_worker_registration(frame, &client_url)
                .and_then(|registration| registration.to_json())
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    let get_all_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerGetRegistrations",
        rquickjs::prelude::Func::from(move |client_url: String| -> Vec<String> {
            let (frame, services) = {
                let world = get_all_world.borrow();
                (world.frame(), Arc::clone(&world.runtime.services))
            };
            services
                .service_worker_registrations(frame, &client_url)
                .iter()
                .filter_map(service_workers::RegistrationSnapshot::to_json)
                .collect()
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-update
    let update_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerUpdate",
        rquickjs::prelude::Func::from(move |scope: String, client_url: String| -> String {
            let (frame, services) = {
                let world = update_world.borrow();
                (world.frame(), Arc::clone(&world.runtime.services))
            };
            job_json(services.update_service_worker(frame, &scope, &client_url))
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister
    let unregister_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerUnregister",
        rquickjs::prelude::Func::from(move |scope: String, client_url: String| -> String {
            let (frame, services) = {
                let world = unregister_world.borrow();
                (world.frame(), Arc::clone(&world.runtime.services))
            };
            job_json(services.unregister_service_worker(frame, &scope, &client_url))
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    let post_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerPostMessage",
        rquickjs::prelude::Func::from(move |scope: String, data: String| -> bool {
            let (frame, caller, services) = {
                let world = post_world.borrow();
                (
                    world.frame(),
                    client(&world),
                    Arc::clone(&world.runtime.services),
                )
            };
            services.post_service_worker_message(frame, &scope, &data, &caller)
        }),
    )?;

    Ok(())
}

// https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface
pub(crate) fn install_worker(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;

    let info_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerScope",
        rquickjs::prelude::Func::from(move || {
            info_world
                .borrow()
                .service_worker()
                .map_or_else(String::new, |(_, scope)| scope.to_owned())
        }),
    )?;
    let id_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerId",
        rquickjs::prelude::Func::from(move || {
            id_world
                .borrow()
                .service_worker()
                .map_or(0, |(worker, _)| worker)
        }),
    )?;
    let skip_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerSkipWaiting",
        rquickjs::prelude::Func::from(move || {
            let world = skip_world.borrow();
            let Some((worker, _)) = world.service_worker() else {
                return;
            };
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.skip_service_worker_waiting(worker);
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#client-postmessage
    let message_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerPostClientMessage",
        rquickjs::prelude::Func::from(move |client: String, data: String| {
            let world = message_world.borrow();
            let Some((worker, _)) = world.service_worker() else {
                return;
            };
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.post_client_message(worker, &client, &data);
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#installation-algorithm
    let install_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerInstallFinished",
        rquickjs::prelude::Func::from(move |worker: u64, success: bool| {
            let world = install_world.borrow();
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.service_worker_install_finished(worker, success);
        }),
    )?;

    // https://w3c.github.io/ServiceWorker/#activation-algorithm
    let activate_world = Rc::clone(world);
    host.set(
        "__tbServiceWorkerActivateFinished",
        rquickjs::prelude::Func::from(move |worker: u64| {
            let world = activate_world.borrow();
            let services = Arc::clone(&world.runtime.services);
            drop(world);
            services.service_worker_activate_finished(worker);
        }),
    )?;

    Ok(())
}
