// SPDX-License-Identifier: GPL-3.0-or-later
//! Guard for suggestions that feed back into themselves (with the losses fed back into the currents, a new
//! build changes the losses, which change the currents and so the next suggestion). The suggestions are
//! discrete (turns, wire steps, standard part values), so applying them frame after frame either settles or
//! repeats a cycle; on a cycle the safest suggestion of the cycle is kept until the key (everything else the
//! suggestion depends on) changes.

use std::cmp::Ordering;

/// Suggestions remembered per key (longer cycles than this are not caught; none seen so far).
const MEMORY: usize = 8;

#[derive(Debug, Clone)]
pub struct Settle<K, T> {
    key: Option<K>,
    seen: Vec<T>,
    /// Kept once a cycle was found, until the key changes.
    settled: Option<T>,
}

impl<K, T> Default for Settle<K, T> {
    fn default() -> Self {
        Settle { key: None, seen: Vec::new(), settled: None }
    }
}

impl<K: PartialEq, T: Clone> Settle<K, T> {
    /// The suggestion to apply: `g`, or on a cycle the safest of the cycle (`safer(a, b)` = Greater when `a` is
    /// the safer one). `same` compares what gets applied.
    pub fn pick(&mut self, key: K, g: T, same: impl Fn(&T, &T) -> bool, safer: impl Fn(&T, &T) -> Ordering) -> T {
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.seen.clear();
            self.settled = None;
        }
        if let Some(s) = &self.settled {
            return s.clone();
        }
        if let Some(i) = self.seen.iter().position(|s| same(s, &g)) {
            if i + 1 == self.seen.len() {
                return g; // settled on its own
            }
            self.settled = self.seen[i..].iter().max_by(|a, b| safer(a, b)).cloned();
            return self.settled.clone().unwrap_or(g);
        }
        if self.seen.len() == MEMORY {
            self.seen.remove(0);
        }
        self.seen.push(g.clone());
        g
    }
}
