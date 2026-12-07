pub mod cache;

pub use cache::{
    DecodedFrame, DecodedImage, MediaCache, MediaKind, cached_media_path_if_exists,
    decode_image_for_kind, decode_owned_for_kind, unmask_obfuscated_media,
};

use std::collections::HashMap;

/// Byte- and entry-bounded LRU cache for decoded textures/images so RAM + GPU
/// sprite atlases cannot grow unboundedly across long sessions.
pub struct LruCache<V> {
    entries: HashMap<String, (V, usize, u64)>,
    total_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    tick: u64,
}

impl<V> LruCache<V> {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            max_entries,
            max_bytes,
            tick: 0,
        }
    }

    pub fn get(&mut self, key: &str) -> Option<&V> {
        self.tick = self.tick.wrapping_add(1);
        let t = self.tick;
        self.entries.get_mut(key).map(|(val, _, last)| {
            *last = t;
            &*val
        })
    }

    pub fn get_cloned(&mut self, key: &str) -> Option<V>
    where
        V: Clone,
    {
        self.get(key).cloned()
    }

    pub fn peek(&self, key: &str) -> Option<&V> {
        self.entries.get(key).map(|(val, _, _)| val)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// Removes all entries and returns `(key, value)` pairs so GPU caches can drop evicted textures.
    pub fn clear(&mut self) -> Vec<(String, V)> {
        self.total_bytes = 0;
        self.entries.drain().map(|(k, (v, _, _))| (k, v)).collect()
    }

    /// Inserts a value and returns any evicted `(key, value)` pairs (including a replaced value
    /// if the key already existed) so callers can clear `requested_media` and release GPU resources.
    pub fn insert(&mut self, key: String, value: V, byte_len: usize) -> Vec<(String, V)> {
        self.tick = self.tick.wrapping_add(1);
        let t = self.tick;
        let mut evicted = Vec::new();
        if let Some((old_val, old_bytes, _)) = self.entries.insert(key.clone(), (value, byte_len, t))
        {
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            evicted.push((key, old_val));
        }
        self.total_bytes = self.total_bytes.saturating_add(byte_len);

        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, last))| *last)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((old_val, bytes, _)) = self.entries.remove(&oldest_key) {
                self.total_bytes = self.total_bytes.saturating_sub(bytes);
                evicted.push((oldest_key, old_val));
            }
        }
        evicted
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_lru_by_entries_and_bytes_and_returns_values() {
        let mut cache = LruCache::new(3, 100);
        assert!(cache.insert("a".into(), 1_u32, 40).is_empty());
        assert!(cache.insert("b".into(), 2_u32, 40).is_empty());
        // Touch "a" so "b" becomes LRU
        assert_eq!(cache.get_cloned("a"), Some(1));
        let evicted = cache.insert("c".into(), 3_u32, 40);
        assert_eq!(evicted, vec![("b".to_string(), 2)]);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 80);

        let cleared = cache.clear();
        assert_eq!(cleared.len(), 2);
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
    }
}
