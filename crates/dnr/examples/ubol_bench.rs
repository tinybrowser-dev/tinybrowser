// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dnr::{
    Engine, Extension, ExtensionId, FrameState, HostAccess, Method, Request, RequestState,
    ResourceType, Ruleset, RulesetId, RulesetKind, parse_ruleset,
};
use url::Url;

const BASE: &str = "chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/";
const ITERATIONS: u32 = 2_000;

fn main() {
    let paths = ruleset_paths();
    let base = Url::parse(BASE).expect("base url");
    let (parse, rejected, rulesets, rules) = parse_sets(&paths, &base);
    println!(
        "rules: {rules} accepted, {rejected} rejected across {} files",
        paths.len()
    );
    println!(
        "parse: {:.1} ms ({:.2} us/rule)",
        millis(parse),
        per_rule(rules, parse)
    );

    let started = Instant::now();
    let engine = Engine::new(vec![Extension::new(
        ExtensionId::from_bytes(b"test-benchmark"),
        0,
        rulesets,
        HostAccess::unrestricted(),
    )])
    .expect("engine");
    let index = started.elapsed();
    println!(
        "index build: {:.1} ms ({:.2} us/rule)",
        millis(index),
        per_rule(rules, index)
    );

    for (request, name) in &requests() {
        measure(&engine, request, name);
    }
}

fn ruleset_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .flat_map(|path| {
            if path.is_dir() {
                json_files(&path)
            } else {
                vec![path]
            }
        })
        .collect();
    paths.sort();
    if paths.is_empty() {
        eprintln!("usage: ubol_bench <ruleset.json|directory>...");
        std::process::exit(2);
    }
    paths
}

fn parse_sets(paths: &[PathBuf], base: &Url) -> (Duration, usize, Vec<Ruleset>, usize) {
    let mut parse = Duration::ZERO;
    let mut rejected = 0;
    let mut rulesets = Vec::new();
    for path in paths {
        let bytes = std::fs::read(path).expect("ruleset readable");
        let started = Instant::now();
        let outcome = parse_ruleset(RulesetKind::Static, base, &bytes);
        parse += started.elapsed();
        assert_eq!(outcome.ruleset_error, None, "{}", path.display());
        rejected += outcome.errors.len();
        rulesets.push(Ruleset::new(
            RulesetId::new(path.display().to_string()),
            RulesetKind::Static,
            outcome.rules,
        ));
    }
    let rules = rulesets
        .iter()
        .map(|ruleset| ruleset.rules().len())
        .sum::<usize>();
    (parse, rejected, rulesets, rules)
}

fn requests() -> Vec<(Request, &'static str)> {
    [
        (
            "miss script",
            "https://example.com/app.js",
            ResourceType::Script,
        ),
        (
            "miss image",
            "https://cdn.example.com/photo.jpg",
            ResourceType::Image,
        ),
        (
            "miss xhr",
            "https://api.example.com/data",
            ResourceType::XmlHttpRequest,
        ),
        (
            "hit domain",
            "https://adserver.inflightinternet.com/",
            ResourceType::XmlHttpRequest,
        ),
        (
            "hit tracker",
            "https://www.googletagmanager.com/gtag/js",
            ResourceType::Script,
        ),
    ]
    .into_iter()
    .map(|(name, url, kind)| {
        (
            Request::new(Url::parse(url).expect("url"), Method::Get, kind)
                .initiator(Url::parse("https://publisher.example/").expect("initiator")),
            name,
        )
    })
    .collect()
}

fn measure(engine: &Engine, request: &Request, name: &str) {
    let frames = FrameState::new();
    let mut state = RequestState::new();
    for _ in 0..100 {
        black_box(engine.evaluate(request, &frames, &mut state));
    }
    let started = Instant::now();
    for _ in 0..ITERATIONS {
        let mut state = RequestState::new();
        black_box(engine.evaluate(black_box(request), &frames, &mut state));
    }
    let per_request = started.elapsed() / ITERATIONS;
    println!("{name:<12}: {:.2} us/request", micros(per_request));
}

fn json_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).expect("directory readable") {
        let path = entry.expect("directory entry").path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            files.push(path);
        }
    }
    files
}

fn per_rule(rules: usize, duration: Duration) -> f64 {
    let count = u32::try_from(rules).expect("rule count fits u32");
    micros(duration) / f64::from(count)
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}
