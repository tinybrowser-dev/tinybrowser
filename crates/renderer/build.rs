use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use rquickjs::{CatchResultExt, Context, Runtime, context::EvalOptions};

const CORE: &[&str] = &["primordials.js", "remote_object.js", "bindings.js"];

const STANDALONE: &[&str] = &[
    "brands.js",
    "chrome.js",
    "collections.js",
    "events/abort.js",
    "events/custom_event.js",
    "events/event_ctor.js",
    "events/event_target_ctor.js",
    "events/security_policy_violation_event.js",
    "intl.js",
    "parsing/dom_parser_ctor.js",
];

struct Bundle {
    name: &'static str,
    order: &'static str,
    extends: Option<&'static str>,
}

const BUNDLES: &[Bundle] = &[
    Bundle {
        name: "WINDOW",
        order: "web/order.txt",
        extends: None,
    },
    Bundle {
        name: "WORKER",
        order: "web/worker_order.txt",
        extends: None,
    },
    Bundle {
        name: "ISOLATED_CORE",
        order: "web/isolated_core_order.txt",
        extends: None,
    },
    Bundle {
        name: "ISOLATED_EXTRA",
        order: "web/isolated_extra_order.txt",
        extends: Some("ISOLATED_CORE"),
    },
];

const ENGINE_FILENAME: &str = "tinybrowser-shim";

fn main() {
    let mut contracts = generate_bindings();
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set")).join("js_shims");
    fs::create_dir_all(&out).expect("create js_shims dir");
    println!("cargo:rustc-env=TINYBROWSER_ENGINE_FILENAME={ENGINE_FILENAME}");

    let postcard = root.join("src/js/intl_data.postcard");
    println!("cargo:rerun-if-changed={}", postcard.display());
    let icu = fs::read(&postcard).expect("read ICU data");
    fs::write(out.join("intl_data.br"), compress(&icu)).expect("write ICU data");

    compile_modules(&root.join("src/js/scripts"), &out, &mut contracts);
}

fn compile_modules(scripts: &Path, out: &Path, contracts: &mut Contracts) {
    let read = |name: &str| {
        let path = scripts.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
    };
    let orders: Vec<Vec<String>> = BUNDLES
        .iter()
        .map(|bundle| module_order(&read(bundle.order), bundle.order))
        .collect();
    let names: BTreeSet<&str> = CORE
        .iter()
        .chain(STANDALONE)
        .copied()
        .chain(orders.iter().flatten().map(String::as_str))
        .collect();
    let sources: Vec<(&str, String)> = names.iter().map(|name| (*name, read(name))).collect();
    let modules = contracts.javascript(&sources);

    let core: Vec<&str> = CORE.to_vec();
    check_imports(&modules, &core);
    for name in STANDALONE {
        check_imports(&modules, &[&core[..], &[name]].concat());
    }
    for (bundle, order) in BUNDLES.iter().zip(&orders) {
        let mut loaded = core.clone();
        if let Some(base) = bundle.extends {
            let base = BUNDLES
                .iter()
                .position(|candidate| candidate.name == base)
                .unwrap_or_else(|| panic!("{} extends unknown bundle {base}", bundle.name));
            loaded.extend(orders[base].iter().map(String::as_str));
        }
        loaded.extend(order.iter().map(String::as_str));
        check_imports(&modules, &loaded);
    }

    write_bytecode(out, &modules);
    let mut statics = String::from("shims! {\n");
    for name in modules.keys() {
        writeln!(
            statics,
            "    {} = \"{}\";",
            static_name(name),
            bytecode_name(name)
        )
        .expect("write shim static");
    }
    statics.push_str("}\n");
    let lists = BUNDLES
        .iter()
        .zip(&orders)
        .map(|(bundle, order)| (bundle.name, order.iter().map(String::as_str).collect()))
        .chain([("CORE", core)]);
    for (list, members) in lists {
        let members: Vec<String> = members
            .into_iter()
            .map(|name: &str| format!("&{}", static_name(name)))
            .collect();
        writeln!(
            statics,
            "pub(super) static {list}: &[&CompiledScript] = &[{}];",
            members.join(", ")
        )
        .expect("write shim list");
    }
    fs::write(out.join("shims.rs"), statics).expect("write shim statics");
}

fn module_order(text: &str, order: &str) -> Vec<String> {
    let mut modules = Vec::new();
    for file in text.lines().map(str::trim) {
        if file.is_empty() || file.starts_with('#') {
            continue;
        }
        let module = format!("web/{file}");
        assert!(!modules.contains(&module), "duplicate {order} entry {file}");
        modules.push(module);
    }
    assert!(!modules.is_empty(), "{order} lists no modules");
    modules
}

// https://tc39.es/ecma262/#sec-moduledeclarationlinking
fn check_imports(modules: &BTreeMap<&str, webidl_bindgen::Javascript>, loaded: &[&str]) {
    let mut available: HashMap<&str, &str> = HashMap::new();
    for name in loaded {
        let module = &modules[name];
        let directory = name.rsplit_once('/').map_or("", |(directory, _)| directory);
        for import in &module.imports {
            let provider = resolve(directory, &import.module);
            for imported in &import.names {
                assert_eq!(
                    available.get(imported.as_str()).copied(),
                    Some(provider.as_str()),
                    "{name} imports {imported} from {provider}, which no earlier module of its bundle exports"
                );
            }
        }
        for helper in &module.idl_helpers {
            assert!(
                available.contains_key(helper.as_str()),
                "the IDL bindings of {name} call {helper}, which bindings.js does not export"
            );
        }
        for export in &module.exports {
            if let Some(other) = available.insert(export, name) {
                panic!("{name} and {other} both export {export}");
            }
        }
    }
}

fn resolve(directory: &str, specifier: &str) -> String {
    if let Some(name) = specifier.strip_prefix("../") {
        let parent = directory.rsplit_once('/').map_or("", |(parent, _)| parent);
        return resolve(parent, &format!("./{name}"));
    }
    let name = specifier
        .strip_prefix("./")
        .unwrap_or_else(|| panic!("module specifier {specifier} must be relative"));
    if directory.is_empty() {
        name.to_owned()
    } else {
        format!("{directory}/{name}")
    }
}

fn static_name(module: &str) -> String {
    module
        .trim_end_matches(".js")
        .replace('/', "_")
        .to_ascii_uppercase()
}

fn bytecode_name(module: &str) -> String {
    module.replace('/', "_").replace(".js", ".qbc")
}

fn write_bytecode(out: &Path, modules: &BTreeMap<&str, webidl_bindgen::Javascript>) {
    let host_endian = if 1_u16.to_ne_bytes()[0] == 1 {
        "little"
    } else {
        "big"
    };
    let target_endian =
        env::var("CARGO_CFG_TARGET_ENDIAN").expect("CARGO_CFG_TARGET_ENDIAN is set");
    assert_eq!(
        host_endian, target_endian,
        "QuickJS bytecode uses the byte order of the host that compiles it"
    );
    let runtime = Runtime::new().expect("create the QuickJS runtime");
    let context = Context::full(&runtime).expect("create the QuickJS context");
    context.with(|ctx| {
        for (name, module) in modules {
            let mut options = EvalOptions::default();
            options.filename = Some(format!("{ENGINE_FILENAME}/{name}"));
            let source = format!(
                "(function(host, exports) {{ 'use strict'; {}\n}})",
                module.source
            );
            let script = ctx
                .compile_script(source, options)
                .catch(&ctx)
                .unwrap_or_else(|err| panic!("compile {name}: {err}"));
            fs::write(out.join(bytecode_name(name)), script.as_bytes())
                .expect("write shim bytecode");
        }
    });
}

fn compress(bytes: &[u8]) -> Vec<u8> {
    let quality = if env::var("PROFILE").as_deref() == Ok("release") {
        11
    } else {
        1
    };
    let params = brotli::enc::BrotliEncoderParams {
        quality,
        lgwin: 22,
        ..brotli::enc::BrotliEncoderParams::default()
    };
    let mut compressed = Vec::new();
    brotli::BrotliCompress(&mut &bytes[..], &mut compressed, &params).expect("brotli compress");
    compressed
}

struct Contracts {
    idl: Vec<(String, String)>,
    providers: HashSet<String>,
}

impl Contracts {
    fn javascript<'name>(
        &mut self,
        sources: &[(&'name str, String)],
    ) -> BTreeMap<&'name str, webidl_bindgen::Javascript> {
        let idl: Vec<_> = self
            .idl
            .iter()
            .map(|(name, text)| webidl_bindgen::Source { name, text })
            .collect();
        let modules: Vec<_> = sources
            .iter()
            .map(|(name, text)| webidl_bindgen::Source { name, text })
            .collect();
        let compiled = webidl_bindgen::compile_javascript(&idl, &modules)
            .unwrap_or_else(|error| panic!("JS modules: {error}"));
        for interface in compiled.iter().flat_map(|module| &module.interfaces) {
            assert!(
                self.providers.insert(interface.clone()),
                "conflicting binding implementations of {interface}"
            );
        }
        sources
            .iter()
            .map(|(name, _)| *name)
            .zip(compiled)
            .collect()
    }
}

fn generate_bindings() -> Contracts {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut contracts = Contracts {
        idl: Vec::new(),
        providers: HashSet::new(),
    };
    binding_sources(
        &root.join("../webidl-bindgen/idl"),
        "idl",
        &mut contracts.idl,
    );
    let mut implementations = Vec::new();
    binding_sources(&root.join("src/js"), "rs", &mut implementations);
    let extracts: Vec<_> = contracts
        .idl
        .iter()
        .map(|(name, text)| webidl_bindgen::Source { name, text })
        .collect();
    let implementations: Vec<_> = implementations
        .iter()
        .map(|(name, text)| webidl_bindgen::Source { name, text })
        .collect();
    let table_path = root.join("src/js/bindings/reflected-enumerated.txt");
    println!("cargo:rerun-if-changed={}", table_path.display());
    let table =
        fs::read_to_string(&table_path).expect("read the reflected-enumerated metadata table");
    let reflected = webidl_bindgen::parse_reflected_enumerated(&webidl_bindgen::Source {
        name: &table_path.display().to_string(),
        text: &table,
    })
    .unwrap_or_else(|error| panic!("reflected-enumerated metadata: {error}"));
    let bindings =
        webidl_bindgen::compile_contracts_with_reflection(&extracts, &implementations, &reflected)
            .unwrap_or_else(|error| panic!("upstream IDL contracts: {error}"));
    for binding in bindings {
        contracts.providers.insert(binding.interface.clone());
        fs::write(
            out.join(&binding.interface).with_extension("rs"),
            binding.rust,
        )
        .expect("write generated contract");
    }
    contracts
}

fn binding_sources(directory: &Path, extension: &str, sources: &mut Vec<(String, String)>) {
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut paths: Vec<_> = fs::read_dir(directory)
        .expect("read binding input directory")
        .map(|entry| entry.expect("read binding input entry").path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            binding_sources(&path, extension, sources);
        } else if path.extension().is_some_and(|item| item == extension) {
            println!("cargo:rerun-if-changed={}", path.display());
            sources.push((
                path.display().to_string(),
                fs::read_to_string(&path).expect("read binding input"),
            ));
        }
    }
}
