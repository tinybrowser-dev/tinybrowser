use std::collections::HashMap;

use renderer::ScriptKey;
use rt::SyncMutex;

const MAX_BYTES: usize = 16 * 1024 * 1024;

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/code_cache/generated_code_cache.h — bytecode is keyed by the site a renderer is locked to, which the browser knows, so a renderer can only reach what its own site saved
pub(crate) trait ScriptCache: Send + Sync {
    fn load(&self, partition: &str, key: &ScriptKey) -> Option<Vec<u8>>;
    fn store(&self, partition: &str, key: &ScriptKey, bytecode: Vec<u8>);
    fn clear_partition(&self, partition: &str);
    fn clear(&self);
}

#[derive(Default)]
struct Entries {
    partitions: HashMap<String, HashMap<ScriptKey, Entry>>,
    bytes: usize,
    uses: u64,
}

struct Entry {
    bytecode: Vec<u8>,
    last_used: u64,
}

#[derive(Default)]
pub(crate) struct MemoryScriptCache(SyncMutex<Entries>);

impl Entries {
    fn next_use(&mut self) -> u64 {
        self.uses += 1;
        self.uses
    }

    fn remove(&mut self, partition: &str, key: &ScriptKey) {
        let Some(scripts) = self.partitions.get_mut(partition) else {
            return;
        };
        if let Some(entry) = scripts.remove(key) {
            self.bytes -= entry.bytecode.len();
        }
        if scripts.is_empty() {
            self.partitions.remove(partition);
        }
    }

    fn least_recently_used(&self) -> Option<(String, ScriptKey)> {
        self.partitions
            .iter()
            .flat_map(|(partition, scripts)| {
                scripts
                    .iter()
                    .map(move |(key, entry)| (entry.last_used, partition, key))
            })
            .min_by_key(|(last_used, _, _)| *last_used)
            .map(|(_, partition, key)| (partition.clone(), *key))
    }
}

impl ScriptCache for MemoryScriptCache {
    fn load(&self, partition: &str, key: &ScriptKey) -> Option<Vec<u8>> {
        let mut entries = self.0.lock();
        let last_used = entries.next_use();
        let entry = entries.partitions.get_mut(partition)?.get_mut(key)?;
        entry.last_used = last_used;
        Some(entry.bytecode.clone())
    }

    fn store(&self, partition: &str, key: &ScriptKey, bytecode: Vec<u8>) {
        if bytecode.len() > MAX_BYTES {
            return;
        }
        let mut entries = self.0.lock();
        entries.remove(partition, key);
        while entries.bytes + bytecode.len() > MAX_BYTES {
            let Some((partition, key)) = entries.least_recently_used() else {
                break;
            };
            entries.remove(&partition, &key);
        }
        let last_used = entries.next_use();
        entries.bytes += bytecode.len();
        entries
            .partitions
            .entry(partition.to_owned())
            .or_default()
            .insert(
                *key,
                Entry {
                    bytecode,
                    last_used,
                },
            );
    }

    fn clear_partition(&self, partition: &str) {
        let mut entries = self.0.lock();
        if let Some(scripts) = entries.partitions.remove(partition) {
            entries.bytes -= scripts
                .values()
                .map(|entry| entry.bytecode.len())
                .sum::<usize>();
        }
    }

    fn clear(&self) {
        *self.0.lock() = Entries::default();
    }
}
