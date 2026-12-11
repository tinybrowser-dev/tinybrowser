// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rulesets

use std::path::{Path, PathBuf};

use dnr::{RulesetKind, parse_ruleset};
use url::Url;

const BASE: &str = "chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/";

fn main() {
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
        eprintln!("usage: parse_ubol <ruleset.json|directory>...");
        std::process::exit(2);
    }

    let base = Url::parse(BASE).expect("static base url");
    let mut total = 0;
    let mut accepted = 0;
    let mut rejected = 0;
    println!(
        "{:<48} {:>7} {:>9} {:>9}",
        "file", "rules", "accepted", "rejected"
    );
    for path in &paths {
        let bytes = std::fs::read(path).unwrap_or_else(|error| {
            eprintln!("cannot read {}: {error}", path.display());
            std::process::exit(1);
        });
        let name = path
            .strip_prefix(std::env::current_dir().unwrap_or_default())
            .unwrap_or(path)
            .display()
            .to_string();
        let outcome = parse_ruleset(RulesetKind::Static, &base, &bytes);
        if let Some(error) = outcome.ruleset_error {
            println!("{name:<48} ruleset error: {error}");
            rejected += 1;
            continue;
        }
        total += outcome.rules.len() + outcome.errors.len();
        accepted += outcome.rules.len();
        rejected += outcome.errors.len();
        println!(
            "{name:<48} {:>7} {:>9} {:>9}",
            outcome.rules.len() + outcome.errors.len(),
            outcome.rules.len(),
            outcome.errors.len()
        );
        for error in &outcome.errors {
            println!("  {error}");
        }
    }
    println!(
        "total {total} rules: {accepted} accepted, {rejected} rejected, {} files",
        paths.len()
    );
    if rejected > 0 {
        std::process::exit(1);
    }
}

fn json_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("cannot read directory {}: {error}", directory.display());
            std::process::exit(1);
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(json_files(&path));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            files.push(path);
        }
    }
    files
}
