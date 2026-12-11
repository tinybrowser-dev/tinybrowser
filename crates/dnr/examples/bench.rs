// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use dnr::{
    Engine, Extension, ExtensionId, FrameState, HostAccess, Method, Request, RequestState,
    ResourceType, Ruleset, RulesetId, RulesetKind, parse_ruleset,
};
use url::Url;

const BASE: &str = "chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/";
const EXTENSIONS: usize = 2;
const RULESETS: usize = 3;
const RULES: usize = 30_000;
const ITERATIONS: u32 = 100_000;

fn main() {
    let base = Url::parse(BASE).expect("base url");
    let mut parsed = 0;
    let mut json_bytes = 0;
    let parse_start = Instant::now();
    let mut extensions = Vec::new();
    let per_ruleset = RULES / (EXTENSIONS * RULESETS);
    for extension_index in 0..EXTENSIONS {
        let mut rulesets = Vec::new();
        for ruleset_index in 0..RULESETS {
            let json = generate(extension_index, ruleset_index, per_ruleset);
            json_bytes += json.len();
            let outcome = parse_ruleset(RulesetKind::Static, &base, json.as_bytes());
            assert_eq!(outcome.ruleset_error, None);
            assert!(outcome.errors.is_empty(), "{:?}", outcome.errors.first());
            parsed += outcome.rules.len();
            rulesets.push(Ruleset::new(
                RulesetId::new(format!("ruleset-{extension_index}-{ruleset_index}")),
                RulesetKind::Static,
                outcome.rules,
            ));
        }
        extensions.push(Extension::new(
            ExtensionId::from_bytes(&[u8::try_from(extension_index).expect("index fits")]),
            u64::try_from(extension_index).expect("index fits"),
            rulesets,
            HostAccess::unrestricted(),
        ));
    }
    let parse_time = parse_start.elapsed();

    let build_start = Instant::now();
    let engine = Engine::new(extensions).expect("valid engine");
    let build_time = build_start.elapsed();

    let hit = request("https://blocked-12345.example/asset-5.png");
    let miss = request("https://allowed.example/index.html");
    let hit_time = measure(&engine, &hit);
    let miss_time = measure(&engine, &miss);
    let mixed_time = {
        let start = Instant::now();
        let mut state = RequestState::new();
        let frames = FrameState::new();
        for index in 0..ITERATIONS {
            let request = if index % 2 == 0 { &hit } else { &miss };
            black_box(engine.evaluate(black_box(request), &frames, &mut state));
        }
        start.elapsed()
    };
    let empty = Engine::new(vec![Extension::new(
        ExtensionId::from_bytes(b"empty"),
        0,
        Vec::new(),
        HostAccess::unrestricted(),
    )])
    .expect("valid engine");
    let overhead = measure(&empty, &miss);

    println!("rules generated: {parsed} across {EXTENSIONS} extensions x {RULESETS} rulesets");
    println!("ruleset json: {} KiB", json_bytes / 1024);
    println!(
        "parse: {:.1} ms ({:.2} us/rule)",
        millis(parse_time),
        micros(parse_time) / f64::from(u32::try_from(parsed).expect("fits"))
    );
    println!(
        "index build: {:.1} ms ({:.2} us/rule)",
        millis(build_time),
        micros(build_time) / f64::from(u32::try_from(parsed).expect("fits"))
    );
    println!("evaluate matching request: {hit_time:.2} us/request ({ITERATIONS} iterations)");
    println!("evaluate non-matching request: {miss_time:.2} us/request");
    println!(
        "evaluate alternating requests: {:.2} us/request",
        micros(mixed_time) / f64::from(ITERATIONS)
    );
    println!("evaluate with no rules (request overhead): {overhead:.2} us/request");
    assert!(
        engine
            .evaluate(&hit, &FrameState::new(), &mut RequestState::new())
            .action
            .is_some()
    );
}

fn generate(extension: usize, ruleset: usize, count: usize) -> String {
    let mut json = String::from("[");
    for index in 0..count {
        if index > 0 {
            json.push(',');
        }
        let id = ruleset * count + index + 1;
        let host = format!("blocked-{}", id % 50_000);
        write!(
            json,
            r#"{{"id": {id}, "priority": {}, "action": {{"type": "block"}},
                "condition": {{"urlFilter": "||{host}.example/asset-{}.png",
                              "resourceTypes": ["image"], "initiatorDomains": ["site-{extension}.test"]}}}}"#,
            id % 5 + 1,
            id % 10
        )
        .expect("writing to a string cannot fail");
    }
    json.push(']');
    json
}

fn request(text: &str) -> Request {
    Request::new(
        Url::parse(text).expect("url"),
        Method::Get,
        ResourceType::Image,
    )
    .initiator(Url::parse("https://site-0.test/").expect("url"))
}

fn measure(engine: &Engine, request: &Request) -> f64 {
    let frames = FrameState::new();
    let mut state = RequestState::new();
    for _ in 0..1_000 {
        black_box(engine.evaluate(black_box(request), &frames, &mut state));
    }
    let start = Instant::now();
    for _ in 0..ITERATIONS {
        black_box(engine.evaluate(black_box(request), &frames, &mut state));
    }
    micros(start.elapsed()) / f64::from(ITERATIONS)
}

fn micros(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}

fn millis(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}
