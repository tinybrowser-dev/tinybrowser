// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=452

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RuleRef {
    pub(crate) ruleset: usize,
    pub(crate) rule: usize,
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=535 — one bucket per distinctive n-gram, fallback for rules with none
pub(crate) struct PatternIndex {
    buckets: HashMap<u64, Vec<RuleRef>>,
    fallback: Vec<RuleRef>,
}

impl PatternIndex {
    pub(crate) fn build(entries: impl IntoIterator<Item = (RuleRef, Vec<u64>)>) -> Self {
        let mut buckets: HashMap<u64, Vec<RuleRef>> = HashMap::new();
        let mut counts: HashMap<u64, usize> = HashMap::new();
        let mut fallback = Vec::new();
        for (reference, ngrams) in entries {
            let chosen = ngrams
                .iter()
                .copied()
                .min_by_key(|ngram| (counts.get(ngram).copied().unwrap_or(0), *ngram));
            if let Some(ngram) = chosen {
                *counts.entry(ngram).or_default() += 1;
                buckets.entry(ngram).or_default().push(reference);
            } else {
                fallback.push(reference);
            }
        }
        Self { buckets, fallback }
    }

    pub(crate) fn collect(&self, ngrams: &[u64], out: &mut Vec<RuleRef>) {
        if self.buckets.is_empty() {
            out.extend_from_slice(&self.fallback);
            return;
        }
        out.extend_from_slice(&self.fallback);
        for ngram in ngrams {
            if let Some(bucket) = self.buckets.get(ngram) {
                out.extend_from_slice(bucket);
            }
        }
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.buckets.is_empty() && self.fallback.is_empty()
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
