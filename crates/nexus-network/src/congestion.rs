//! How fast to send. This is CUBIC, the method most of the internet uses,
//! except that it does not slow down for a packet that merely got lost.
//!
//! Plain CUBIC takes every loss for a full connection and sends 30% slower.
//! On Wi-Fi, mobile and long connections a packet in a thousand goes missing
//! for other reasons, which holds it to a fraction of the speed. BBR does not
//! have that problem, but the version in noq 1.4 got stuck at a fifth of the
//! speed when a phone's connection became slower (1.5 has the same code).

use std::any::Any;
use std::sync::Arc;
use std::time::{Duration, Instant};

use noq_proto::congestion::{Controller, ControllerFactory, ControllerMetrics, CubicConfig};
use noq_proto::RttEstimator;

/// Losing more than this share of what is sent means the connection is full
/// (BBR draws the line at the same place).
const FULL_LOSS: f64 = 0.02;
/// Losses are judged over at least this much, so that one lost packet on a
/// slow connection is not a large share.
const LEAST_BYTES: u64 = 100 * 1200;
/// A round trip this much over the shortest one (and a quarter of it) means
/// packets are waiting in a queue somewhere.
const QUEUE: Duration = Duration::from_millis(10);

/// What was lost lately, and whether packets are queueing.
#[derive(Debug, Clone, Default)]
struct Losses {
    acked: u64,
    lost: u64,
    queueing: bool,
}

impl Losses {
    fn acked(&mut self, bytes: u64, window: u64, rtt: Duration, shortest: Duration) {
        self.acked += bytes;
        self.queueing = rtt > shortest + shortest / 4 + QUEUE;
        // What happened a few round trips ago counts for less and less.
        if self.acked + self.lost > (2 * window).max(4 * LEAST_BYTES) {
            self.acked /= 2;
            self.lost /= 2;
        }
    }

    /// Whether these losses mean the connection is full.
    fn lost(&mut self, bytes: u64) -> bool {
        self.lost += bytes;
        self.queueing || self.lost as f64 > (self.acked + self.lost).max(LEAST_BYTES) as f64 * FULL_LOSS
    }
}

#[derive(Debug, Clone, Default)]
pub struct Config(Arc<CubicConfig>);

impl ControllerFactory for Config {
    fn build(self: Arc<Self>, now: Instant, current_mtu: u16) -> Box<dyn Controller> {
        Box::new(Steady { cubic: self.0.clone().build(now, current_mtu), losses: Losses::default(), slowed: false })
    }
}

#[derive(Debug)]
struct Steady {
    cubic: Box<dyn Controller>,
    losses: Losses,
    /// Whether the last loss was passed on to `cubic`.
    slowed: bool,
}

impl Controller for Steady {
    fn on_sent(&mut self, now: Instant, bytes: u64, largest_pn: u64) {
        self.cubic.on_sent(now, bytes, largest_pn);
    }

    fn on_packet_sent(&mut self, now: Instant, bytes: u16, pn: u64) {
        self.cubic.on_packet_sent(now, bytes, pn);
    }

    fn on_cwnd_limited(&mut self) {
        self.cubic.on_cwnd_limited();
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, pn: u64, app_limited: bool, rtt: &RttEstimator) {
        self.losses.acked(bytes, self.cubic.window(), rtt.get(), rtt.min());
        self.cubic.on_ack(now, sent, bytes, pn, app_limited, rtt);
    }

    fn on_end_acks(&mut self, now: Instant, in_flight: u64, app_limited: bool, largest_packet_num_acked: Option<u64>) {
        self.cubic.on_end_acks(now, in_flight, app_limited, largest_packet_num_acked);
    }

    fn on_congestion_event(&mut self, now: Instant, sent: Instant, is_persistent_congestion: bool, is_ecn: bool, lost_bytes: u64, largest_lost_pn: u64) {
        let full = self.losses.lost(lost_bytes);
        self.slowed = full || is_persistent_congestion || is_ecn;
        if !self.slowed {
            return;
        }
        let before = self.cubic.window();
        self.cubic.on_congestion_event(now, sent, is_persistent_congestion, is_ecn, lost_bytes, largest_lost_pn);
        if self.cubic.window() < before {
            // These losses are dealt with.
            self.losses = Losses { queueing: self.losses.queueing, ..Losses::default() };
        }
    }

    fn on_packet_lost(&mut self, lost_bytes: u16, pn: u64, now: Instant) {
        self.cubic.on_packet_lost(lost_bytes, pn, now);
    }

    fn on_spurious_congestion_event(&mut self) {
        // Nothing to take back if the loss was passed over.
        if self.slowed {
            self.cubic.on_spurious_congestion_event();
        }
    }

    fn on_mtu_update(&mut self, new_mtu: u16) {
        self.cubic.on_mtu_update(new_mtu);
    }

    fn on_ack_frequency_update(&mut self, ack_eliciting_threshold: u64, requested_max_ack_delay: Duration) {
        self.cubic.on_ack_frequency_update(ack_eliciting_threshold, requested_max_ack_delay);
    }

    fn window(&self) -> u64 {
        self.cubic.window()
    }

    fn metrics(&self) -> ControllerMetrics {
        self.cubic.metrics()
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Self { cubic: self.cubic.clone_box(), losses: self.losses.clone(), slowed: self.slowed })
    }

    fn initial_window(&self) -> u64 {
        self.cubic.initial_window()
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const PACKET: u64 = 1200;

    /// Sends 2000 packets and loses one in every `every`; says how many of
    /// the losses count.
    fn count(every: u64, rtt: Duration) -> u64 {
        let mut losses = Losses::default();
        let mut counted = 0;
        for i in 1..=2000 {
            if i % every == 0 {
                counted += losses.lost(PACKET) as u64;
            } else {
                losses.acked(PACKET, 100_000, rtt, 40 * MS);
            }
        }
        counted
    }

    #[test]
    fn a_stray_loss_is_passed_over() {
        assert_eq!(count(1000, 42 * MS), 0);
        assert_eq!(count(100, 42 * MS), 0);
        // Also as the very first thing on a new connection.
        assert!(!Losses::default().lost(PACKET));
    }

    #[test]
    fn many_losses_mean_the_connection_is_full() {
        assert!(count(20, 42 * MS) > 50);
        assert!(Losses::default().lost(10 * PACKET));
    }

    #[test]
    fn any_loss_counts_while_packets_queue() {
        assert_eq!(count(1000, 80 * MS), 2);
    }
}
