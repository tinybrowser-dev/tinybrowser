use std::collections::BTreeSet;

use ::extensions::{Manifest, MatchPattern, Permission};

// https://developer.chrome.com/docs/extensions/develop/concepts/declare-permissions — the caller grants; the manifest only asks
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantedPermissions {
    api: BTreeSet<Permission>,
    hosts: Vec<MatchPattern>,
}

impl GrantedPermissions {
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn new(
        api: impl IntoIterator<Item = Permission>,
        hosts: impl IntoIterator<Item = MatchPattern>,
    ) -> Self {
        Self {
            api: api.into_iter().collect(),
            hosts: deduplicated(hosts),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — the install command carries no grant, so the remote end grants exactly what the package declares
    #[must_use]
    pub fn declared(manifest: &Manifest) -> Self {
        Self::new(
            manifest.permissions.api.iter().copied(),
            manifest
                .permissions
                .hosts
                .iter()
                .chain(manifest.host_permissions.hosts.iter())
                .cloned(),
        )
    }

    pub fn api(&self) -> impl Iterator<Item = Permission> + '_ {
        self.api.iter().copied()
    }

    #[must_use]
    pub fn hosts(&self) -> &[MatchPattern] {
        &self.hosts
    }

    #[must_use]
    pub(crate) fn allows_api(&self, permission: Permission) -> bool {
        self.api.contains(&permission)
    }

    #[must_use]
    pub(crate) fn allows_host(&self, pattern: &MatchPattern) -> bool {
        self.hosts.iter().any(|granted| granted == pattern)
    }
}

fn deduplicated(hosts: impl IntoIterator<Item = MatchPattern>) -> Vec<MatchPattern> {
    let mut unique: Vec<MatchPattern> = Vec::new();
    for host in hosts {
        if !unique.contains(&host) {
            unique.push(host);
        }
    }
    unique
}
