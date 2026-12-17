use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionVector(BTreeMap<String, u64>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionOrder {
    Before,
    After,
    Equal,
    Concurrent,
}

impl VersionVector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn increment(&mut self, device: &str) -> u64 {
        let count = self.0.entry(device.to_owned()).or_insert(0);
        *count += 1;
        *count
    }

    pub fn get(&self, device: &str) -> u64 {
        self.0.get(device).copied().unwrap_or(0)
    }

    pub fn merge(&mut self, other: &Self) {
        for (device, other_count) in &other.0 {
            let count = self.0.entry(device.clone()).or_insert(0);
            if *other_count > *count {
                *count = *other_count;
            }
        }
    }

    pub fn compare(&self, other: &Self) -> VersionOrder {
        let mut self_greater = false;
        let mut other_greater = false;

        for (device, self_count) in &self.0 {
            let other_count = other.get(device);
            if *self_count > other_count {
                self_greater = true;
            } else if *self_count < other_count {
                other_greater = true;
            }
        }

        for (device, other_count) in &other.0 {
            if !self.0.contains_key(device) && *other_count > 0 {
                other_greater = true;
            }
        }

        match (self_greater, other_greater) {
            (false, false) => VersionOrder::Equal,
            (true, false) => VersionOrder::After,
            (false, true) => VersionOrder::Before,
            (true, true) => VersionOrder::Concurrent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{VersionOrder, VersionVector};

    #[test]
    fn empty_vectors_are_equal() {
        let a = VersionVector::new();
        let b = VersionVector::new();

        assert_eq!(a.compare(&b), VersionOrder::Equal);
    }

    #[test]
    fn versions_are_ordered_by_counter() {
        let mut a = VersionVector::new();
        a.increment("laptop");

        let mut b = a.clone();
        b.increment("laptop");

        assert_eq!(b.compare(&a), VersionOrder::After);
        assert_eq!(a.compare(&b), VersionOrder::Before);
    }

    #[test]
    fn concurrent_versions_are_detected() {
        let mut a = VersionVector::new();
        a.increment("a");

        let mut b = VersionVector::new();
        b.increment("b");

        assert_eq!(a.compare(&b), VersionOrder::Concurrent);
        assert_eq!(b.compare(&a), VersionOrder::Concurrent);
    }

    #[test]
    fn merge_takes_maximum_per_device() {
        let mut a = VersionVector::new();
        a.increment("a");
        a.increment("a");

        let mut b = VersionVector::new();
        b.increment("a");
        b.increment("b");

        let mut merged = a.clone();
        merged.merge(&b);

        let mut expected = VersionVector::new();
        expected.increment("a");
        expected.increment("a");
        expected.increment("b");

        assert_eq!(merged, expected);
        assert_eq!(merged.get("a"), 2);
        assert_eq!(merged.get("b"), 1);

        let mut other_order = b.clone();
        other_order.merge(&a);
        assert_eq!(merged, other_order);
    }
}