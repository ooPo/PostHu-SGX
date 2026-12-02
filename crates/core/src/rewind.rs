//! A rewind buffer: recent save states, kept as differences.
//!
//! Only the newest state is stored whole. Each older one is kept as the
//! difference from the state after it (the two XORed, with runs of zero
//! bytes squeezed out), so stepping back is one decode, and the oldest
//! entries can be dropped from the front when the buffer is full. Most of
//! the machine is unchanged from frame to frame, so a difference is
//! usually a few kilobytes.

use std::collections::VecDeque;

/// How to get from a newer state back to the one before it.
enum Delta {
    /// The older state XORed with the newer one, run-length encoded.
    Xor(Vec<u8>),
    /// The older state whole (when the two differ in length).
    Full(Vec<u8>),
}

impl Delta {
    fn len(&self) -> usize {
        match self {
            Delta::Xor(d) | Delta::Full(d) => d.len(),
        }
    }
}

pub struct Rewind {
    newest: Vec<u8>,
    deltas: VecDeque<Delta>,
    /// Bytes held by `deltas`.
    used: usize,
    budget: usize,
}

fn put_varint(out: &mut Vec<u8>, mut n: usize) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn get_varint(data: &[u8], pos: &mut usize) -> usize {
    let (mut n, mut shift) = (0, 0);
    loop {
        let b = data[*pos];
        *pos += 1;
        n |= usize::from(b & 0x7F) << shift;
        if b < 0x80 {
            return n;
        }
        shift += 7;
    }
}

/// `a` XOR `b` (same length) as (zero run, literal count, literals)...
fn encode_xor(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < a.len() {
        let start = i;
        while i < a.len() && a[i] == b[i] {
            i += 1;
        }
        let zeros = i - start;
        let lit_start = i;
        // Literals run until 8 equal bytes in a row (or the end).
        let mut equal = 0;
        while i < a.len() && equal < 8 {
            equal = if a[i] == b[i] { equal + 1 } else { 0 };
            i += 1;
        }
        if equal == 8 {
            i -= 8;
        } else {
            i -= equal;
        }
        put_varint(&mut out, zeros);
        put_varint(&mut out, i - lit_start);
        out.extend(
            a[lit_start..i]
                .iter()
                .zip(&b[lit_start..i])
                .map(|(x, y)| x ^ y),
        );
    }
    out
}

/// Applies an [`encode_xor`] difference to `state` in place.
fn apply_xor(state: &mut [u8], delta: &[u8]) {
    let (mut pos, mut i) = (0, 0);
    while pos < delta.len() {
        i += get_varint(delta, &mut pos);
        let n = get_varint(delta, &mut pos);
        for (s, d) in state[i..i + n].iter_mut().zip(&delta[pos..pos + n]) {
            *s ^= d;
        }
        pos += n;
        i += n;
    }
}

impl Rewind {
    /// A buffer that keeps differences up to about `budget` bytes.
    pub fn new(budget: usize) -> Self {
        Self {
            newest: Vec::new(),
            deltas: VecDeque::new(),
            used: 0,
            budget,
        }
    }

    pub fn clear(&mut self) {
        self.newest.clear();
        self.deltas.clear();
        self.used = 0;
    }

    /// States that can be stepped back to.
    pub fn len(&self) -> usize {
        self.deltas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty()
    }

    /// Bytes in use, including the newest state.
    pub fn bytes(&self) -> usize {
        self.used + self.newest.len()
    }

    /// Records a new state.
    pub fn push(&mut self, state: Vec<u8>) {
        if !self.newest.is_empty() {
            let delta = if self.newest.len() == state.len() {
                Delta::Xor(encode_xor(&self.newest, &state))
            } else {
                Delta::Full(std::mem::take(&mut self.newest))
            };
            self.used += delta.len();
            self.deltas.push_back(delta);
            while self.used > self.budget {
                let Some(old) = self.deltas.pop_front() else {
                    break;
                };
                self.used -= old.len();
            }
        }
        self.newest = state;
    }

    /// Steps back: the state recorded before the newest one, which becomes
    /// the newest. None when there is nothing older.
    pub fn pop(&mut self) -> Option<&[u8]> {
        let delta = self.deltas.pop_back()?;
        self.used -= delta.len();
        match delta {
            Delta::Xor(d) => apply_xor(&mut self.newest, &d),
            Delta::Full(state) => self.newest = state,
        }
        Some(&self.newest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic "machine state" that changes a little each step.
    fn state(step: u32, len: usize) -> Vec<u8> {
        let mut s: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
        for k in 0..20 {
            let i = (step as usize * 131 + k * 997) % len;
            s[i] = step.wrapping_mul(31).wrapping_add(k as u32) as u8;
        }
        s
    }

    #[test]
    fn steps_back_through_every_state() {
        let mut r = Rewind::new(1 << 20);
        for step in 0..100 {
            r.push(state(step, 50_000));
        }
        assert_eq!(r.len(), 99);
        assert!(
            r.bytes() < 50_000 + 99 * 200,
            "differences are small: {}",
            r.bytes()
        );
        for step in (0..99).rev() {
            assert_eq!(r.pop().unwrap(), state(step, 50_000).as_slice());
        }
        assert!(r.pop().is_none());
    }

    #[test]
    fn budget_drops_the_oldest_and_lengths_may_change() {
        let mut r = Rewind::new(1000);
        r.push(vec![1; 3000]);
        r.push(vec![2; 10]); // different length: stored whole, over budget
        assert_eq!(r.len(), 0, "dropped to stay within the budget");
        let mut r = Rewind::new(10_000);
        r.push(vec![1; 3000]);
        r.push(vec![2; 10]);
        r.push(vec![3; 10]);
        assert_eq!(r.pop().unwrap(), &[2; 10]);
        assert_eq!(r.pop().unwrap(), &[1; 3000]);
    }

    #[test]
    fn xor_encoding_round_trips_edge_cases() {
        for (a, b) in [
            (vec![], vec![]),
            (vec![5; 300], vec![5; 300]),
            (vec![0; 300], vec![9; 300]),
            ((0..=255).collect::<Vec<u8>>(), (0..=255).rev().collect()),
        ] {
            let d = encode_xor(&a, &b);
            let mut s = b.clone();
            apply_xor(&mut s, &d);
            assert_eq!(s, a);
        }
    }
}
