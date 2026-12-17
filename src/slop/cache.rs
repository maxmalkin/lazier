pub struct Cache<K, V> {
    have: Option<(K, u64, V)>,
    asked: Option<(K, u64, u64)>,
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Cache { have: None, asked: None }
    }
}

impl<K: PartialEq + Clone, V> Cache<K, V> {
    pub fn need(&mut self, key: &K, rev: u64, seq: &mut u64) -> Option<u64> {
        let fresh = self.have.as_ref().is_some_and(|(k, r, _)| k == key && *r == rev);
        let asked = self.asked.as_ref().is_some_and(|(k, r, _)| k == key && *r == rev);
        if fresh || asked {
            return None;
        }
        *seq += 1;
        self.asked = Some((key.clone(), rev, *seq));
        Some(*seq)
    }

    pub fn fill(&mut self, seq: u64, value: V) -> bool {
        let Some((key, rev, _)) = self.asked.take_if(|a| a.2 == seq) else { return false };
        self.have = Some((key, rev, value));
        true
    }

    pub fn fill_key(&mut self, key: &K, value: V) -> bool {
        let Some((key, rev, _)) = self.asked.take_if(|a| a.0 == *key) else { return false };
        self.have = Some((key, rev, value));
        true
    }

    pub fn asking(&self, seq: u64) -> Option<&K> {
        self.asked.as_ref().filter(|a| a.2 == seq).map(|a| &a.0)
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.have.as_ref().filter(|(k, _, _)| k == key).map(|(_, _, v)| v)
    }

    pub fn clear(&mut self) {
        self.have = None;
        self.asked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_asked_once_until_the_revision_moves() {
        let mut c: Cache<u32, &str> = Cache::default();
        let mut seq = 0;
        assert_eq!(c.need(&1, 0, &mut seq), Some(1));
        assert_eq!(c.need(&1, 0, &mut seq), None);
        assert!(c.fill(1, "a"));
        assert_eq!(c.need(&1, 0, &mut seq), None);
        assert_eq!(c.get(&1), Some(&"a"));
        assert_eq!(c.need(&1, 1, &mut seq), Some(2));
        assert_eq!(c.get(&1), Some(&"a"));
        assert!(!c.fill(1, "stale"));
        assert!(c.fill(2, "b"));
        assert_eq!(c.get(&1), Some(&"b"));
        assert_eq!(c.get(&2), None);
    }

    #[test]
    fn a_reply_for_an_old_question_is_dropped() {
        let mut c: Cache<u32, &str> = Cache::default();
        let mut seq = 0;
        assert_eq!(c.need(&1, 0, &mut seq), Some(1));
        assert_eq!(c.need(&2, 0, &mut seq), Some(2));
        assert!(!c.fill(1, "old"));
        assert!(!c.fill_key(&1, "old"));
        assert!(c.fill_key(&2, "new"));
        assert_eq!(c.get(&2), Some(&"new"));
        c.clear();
        assert_eq!(c.get(&2), None);
        assert_eq!(c.need(&2, 0, &mut seq), Some(3));
    }
}
