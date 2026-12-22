// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Fixed-capacity zero-allocation ring buffer and multi-session store for
//! live hardware telemetry time-series (GPU, VRAM, temperature, RAM, disk).

use std::collections::HashMap;

use colab_protocol::TelemetrySampleEvent;

/// Default ring buffer capacity (300 samples = 15 minutes at 3s cadence,
/// or 10 minutes at 2s cadence).
pub const DEFAULT_TELEMETRY_RING_CAPACITY: usize = 300;

/// Fixed-capacity circular buffer storing chronological [`TelemetrySampleEvent`]
/// frames without performing heap allocations on [`TelemetryRingBuffer::push`].
#[derive(Debug, Clone)]
pub struct TelemetryRingBuffer {
    slots: Box<[Option<TelemetrySampleEvent>]>,
    head: usize,
    len: usize,
}

impl TelemetryRingBuffer {
    /// Allocates a fixed-capacity ring buffer once up front.
    ///
    /// A requested capacity of `0` is normalized to `1` so modular indexing
    /// invariants always hold without division-by-zero hazards.
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        let slots = vec![None; cap].into_boxed_slice();
        Self {
            slots,
            head: 0,
            len: 0,
        }
    }

    /// Creates a ring buffer sized to [`DEFAULT_TELEMETRY_RING_CAPACITY`].
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_TELEMETRY_RING_CAPACITY)
    }

    /// Appends a new sample in-place, overwriting the oldest entry when full.
    ///
    /// Performs zero heap allocations on the hot path.
    pub fn push(&mut self, sample: TelemetrySampleEvent) {
        let cap = self.slots.len();
        self.slots[self.head] = Some(sample);
        self.head = (self.head + 1) % cap;
        if self.len < cap {
            self.len += 1;
        }
    }

    /// Returns the number of samples currently retained (`0..=capacity()`).
    pub fn len(&self) -> usize {
        self.len
    }

    /// Returns the fixed maximum number of samples this buffer can hold.
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Returns `true` when no samples have been recorded yet.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Clears all retained samples while preserving the allocated slot storage.
    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
        self.head = 0;
        self.len = 0;
    }

    /// Returns the most recently pushed sample, if any.
    pub fn latest(&self) -> Option<&TelemetrySampleEvent> {
        if self.len == 0 {
            return None;
        }
        let cap = self.slots.len();
        let idx = (self.head + cap - 1) % cap;
        self.slots[idx].as_ref()
    }

    /// Iterates over retained samples in chronological order (oldest to newest)
    /// without allocating.
    pub fn iter(&self) -> TelemetryRingIter<'_> {
        let cap = self.slots.len();
        let start = if self.len < cap { 0 } else { self.head };
        TelemetryRingIter {
            slots: &self.slots,
            index: start,
            remaining: self.len,
        }
    }
}

impl Default for TelemetryRingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Zero-allocation chronological iterator over a [`TelemetryRingBuffer`].
pub struct TelemetryRingIter<'a> {
    slots: &'a [Option<TelemetrySampleEvent>],
    index: usize,
    remaining: usize,
}

impl<'a> Iterator for TelemetryRingIter<'a> {
    type Item = &'a TelemetrySampleEvent;

    fn next(&mut self) -> Option<Self::Item> {
        while self.remaining > 0 {
            let slot = &self.slots[self.index];
            self.index = (self.index + 1) % self.slots.len();
            self.remaining -= 1;
            if let Some(sample) = slot.as_ref() {
                return Some(sample);
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for TelemetryRingIter<'_> {}

/// Multi-session telemetry store indexing fixed-size ring buffers by
/// `(account_id, session)`.
#[derive(Debug, Clone)]
pub struct TelemetryStore {
    ring_capacity: usize,
    buffers: HashMap<(String, String), TelemetryRingBuffer>,
}

impl TelemetryStore {
    /// Creates a store whose per-session ring buffers each hold `ring_capacity`
    /// samples.
    pub fn with_capacity(ring_capacity: usize) -> Self {
        Self {
            ring_capacity: ring_capacity.max(1),
            buffers: HashMap::new(),
        }
    }

    /// Creates a store using [`DEFAULT_TELEMETRY_RING_CAPACITY`].
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_TELEMETRY_RING_CAPACITY)
    }

    /// Records a newly arrived telemetry sample into its session's ring buffer.
    pub fn record(&mut self, sample: TelemetrySampleEvent) {
        let key = (sample.account_id.clone(), sample.session.clone());
        let cap = self.ring_capacity;
        self.buffers
            .entry(key)
            .or_insert_with(|| TelemetryRingBuffer::with_capacity(cap))
            .push(sample);
    }

    /// Returns the time-series ring buffer for `(account_id, session)`, if any.
    pub fn history(&self, account_id: &str, session: &str) -> Option<&TelemetryRingBuffer> {
        self.buffers
            .get(&(account_id.to_owned(), session.to_owned()))
    }

    /// Returns the most recent telemetry sample for `(account_id, session)`.
    pub fn latest(&self, account_id: &str, session: &str) -> Option<&TelemetrySampleEvent> {
        self.history(account_id, session)
            .and_then(TelemetryRingBuffer::latest)
    }

    /// Removes retained telemetry history for a stopped session.
    pub fn remove_session(&mut self, account_id: &str, session: &str) {
        self.buffers
            .remove(&(account_id.to_owned(), session.to_owned()));
    }

    /// Clears all session histories.
    pub fn clear(&mut self) {
        self.buffers.clear();
    }
}

impl Default for TelemetryStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Estimates remaining runtime hours from a Compute Unit balance and hourly
/// consumption rate.
///
/// Returns `None` when `burn_rate_hourly <= 0.0` or inputs are non-finite
/// (meaning no Compute Units are currently being burned). Returns `Some(0.0)`
/// when the balance is zero or negative.
pub fn estimated_remaining_hours(balance: f64, burn_rate_hourly: f64) -> Option<f64> {
    if !balance.is_finite() || !burn_rate_hourly.is_finite() || burn_rate_hourly <= 0.0 {
        return None;
    }
    if balance <= 0.0 {
        return Some(0.0);
    }
    Some(balance / burn_rate_hourly)
}
