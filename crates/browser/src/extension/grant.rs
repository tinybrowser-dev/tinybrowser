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

#[cfg(test)]
mod tests {
    use super::GrantedPermissions;
    use ::extensions::{MatchPattern, Permission};

    fn pattern(text: &str) -> MatchPattern {
        MatchPattern::parse(text).expect("pattern")
    }

    #[test]
    fn construction_sorts_the_api_set_and_drops_duplicate_hosts() {
        let granted = GrantedPermissions::new(
            [Permission::Storage, Permission::Tabs, Permission::Storage],
            [
                pattern("https://a.test/*"),
                pattern("https://a.test/*"),
                pattern("<all_urls>"),
            ],
        );
        assert_eq!(
            granted.api().collect::<Vec<_>>(),
            vec![Permission::Storage, Permission::Tabs]
        );
        assert_eq!(granted.hosts().len(), 2);
        assert!(granted.allows_host(&pattern("https://a.test/*")));
        assert!(granted.allows_host(&pattern("<all_urls>")));
        assert!(!granted.allows_host(&pattern("https://b.test/*")));
    }

    #[test]
    fn a_host_grant_is_an_exact_pattern_match() {
        let granted = GrantedPermissions::new([], [pattern("https://*.a.test/*")]);
        assert!(granted.allows_host(&pattern("https://*.a.test/*")));
        assert!(
            !granted.allows_host(&pattern("https://a.test/*")),
            "a wildcard grant is not the same pattern as its apex"
        );
        assert!(!granted.allows_host(&pattern("<all_urls>")));
    }
}
