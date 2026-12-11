use std::error::Error;
use std::path::PathBuf;

use extensions::{
    ExtensionId, ExtensionPackage, ExtensionSource, verify_crx3, web_store_download_url,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let mut web_store = None;
    let mut path = None;
    while let Some(argument) = arguments.next() {
        if argument == "--web-store" {
            let id = arguments
                .next()
                .ok_or("--web-store needs an extension id")?;
            web_store = Some(ExtensionId::parse(&id)?);
        } else {
            path = Some(PathBuf::from(argument));
        }
    }
    let path = path.ok_or("usage: verify-crx [--web-store ID] <file.crx>")?;
    let bytes = std::fs::read(&path)?;

    if let Some(id) = web_store {
        let source = ExtensionSource::WebStore { id, crx3: bytes };
        let package = ExtensionPackage::parse(source)?;
        report(&package, Some(id));
    } else {
        let verified = verify_crx3(&bytes, false)?;
        println!("crx id: {id}", id = verified.id);
        println!("crx public key: {} bytes", verified.public_key.len());
        println!("crx archive: {} bytes", verified.archive.len());
        let package = ExtensionPackage::parse(ExtensionSource::Archive { bytes })?;
        report(&package, None);
    }
    Ok(())
}

fn report(package: &ExtensionPackage, requested: Option<ExtensionId>) {
    if let Some(id) = requested {
        println!("web store request: {id}");
        println!(
            "web store download url: {}",
            web_store_download_url(&id, "143.0")
                .map_or_else(|error| format!("<{error}>"), |url| url.to_string())
        );
    }
    println!("package id: {id}", id = package.id());
    println!("name: {}", package.display_name());
    println!("version: {}", package.manifest().version);
    println!("files: {}", package.files().len());
    println!("permissions: {}", package.manifest().permissions.api.len());
    println!(
        "host patterns: {}",
        package.manifest().host_permissions.hosts.len()
    );
    println!(
        "content scripts: {}",
        package.manifest().content_scripts.len()
    );
    println!("ignored keys: {:?}", package.manifest().ignored_keys);
    println!(
        "ignored permissions: {:?}",
        package.manifest().permissions.ignored
    );
    if let Some(background) = &package.manifest().background {
        println!(
            "background service worker: {} (module: {})",
            background.service_worker, background.module
        );
    }
}
