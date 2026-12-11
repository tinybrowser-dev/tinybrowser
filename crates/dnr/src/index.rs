// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=452

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RuleRef {
    pub(crate) ruleset: usize,
    pub(crate) rule: usize,
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=535 — one bucket per distinctive n-gram, plus a domain map and a fallback list
#[derive(Clone, Copy, Debug)]
pub(crate) enum DomainKey<'a> {
    None,
    Request(&'a [String]),
    Initiator(&'a [String]),
}

pub(crate) struct PatternIndex {
    buckets: HashMap<u64, Vec<RuleRef>>,
    request_domains: HashMap<String, Vec<RuleRef>>,
    initiator_domains: HashMap<String, Vec<RuleRef>>,
    fallback: Vec<RuleRef>,
}

impl PatternIndex {
    pub(crate) fn build<'a>(
        entries: impl IntoIterator<Item = (RuleRef, Vec<u64>, DomainKey<'a>)>,
    ) -> Self {
        let mut buckets: HashMap<u64, Vec<RuleRef>> = HashMap::new();
        let mut request_domains: HashMap<String, Vec<RuleRef>> = HashMap::new();
        let mut initiator_domains: HashMap<String, Vec<RuleRef>> = HashMap::new();
        let mut counts: HashMap<u64, usize> = HashMap::new();
        let mut fallback = Vec::new();
        for (reference, ngrams, domains) in entries {
            let chosen = ngrams
                .iter()
                .copied()
                .min_by_key(|ngram| (counts.get(ngram).copied().unwrap_or(0), *ngram));
            if let Some(ngram) = chosen {
                *counts.entry(ngram).or_default() += 1;
                buckets.entry(ngram).or_default().push(reference);
                continue;
            }
            match domains {
                DomainKey::None => fallback.push(reference),
                DomainKey::Request(domains) => {
                    for domain in domains {
                        request_domains
                            .entry(domain.clone())
                            .or_default()
                            .push(reference);
                    }
                }
                DomainKey::Initiator(domains) => {
                    for domain in domains {
                        initiator_domains
                            .entry(domain.clone())
                            .or_default()
                            .push(reference);
                    }
                }
            }
        }
        Self {
            buckets,
            request_domains,
            initiator_domains,
            fallback,
        }
    }

    pub(crate) fn collect(
        &self,
        ngrams: &[u64],
        request_host: &str,
        initiator_host: Option<&str>,
        out: &mut Vec<RuleRef>,
    ) {
        out.extend_from_slice(&self.fallback);
        for ngram in ngrams {
            if let Some(bucket) = self.buckets.get(ngram) {
                out.extend_from_slice(bucket);
            }
        }
        collect_domains(&self.request_domains, request_host, out);
        if let Some(host) = initiator_host {
            collect_domains(&self.initiator_domains, host, out);
        }
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.buckets.is_empty()
            && self.request_domains.is_empty()
            && self.initiator_domains.is_empty()
            && self.fallback.is_empty()
    }
}

fn collect_domains(map: &HashMap<String, Vec<RuleRef>>, host: &str, out: &mut Vec<RuleRef>) {
    if map.is_empty() || host.is_empty() {
        return;
    }
    let mut remaining = host.trim_end_matches('.');
    loop {
        if let Some(bucket) = map.get(remaining) {
            out.extend_from_slice(bucket);
        }
        match remaining.find('.') {
            Some(dot) => remaining = &remaining[dot + 1..],
            None => return,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    BeforeRequest,
    Response,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher.cc;l=260 — the url pattern matcher and the regex matcher are searched independently and their winners combined
pub(crate) struct MatcherIndex {
    pub(crate) actions: PatternIndex,
    pub(crate) allow_all: PatternIndex,
    pub(crate) modify_headers: PatternIndex,
}

pub(crate) struct StageIndex {
    pub(crate) pattern: MatcherIndex,
    pub(crate) regex: MatcherIndex,
}
