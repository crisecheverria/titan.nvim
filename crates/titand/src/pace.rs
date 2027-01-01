//! When titand's loop runs next: at once when a client, a tool or a
//! session says something, often for a moment after that, and now and then
//! when all is quiet, for what goes by the clock (timers, watches, files).
//! A tick each 8 ms, all day, kept the processor from resting.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::task::{Wake, Waker};
use std::time::{Duration, Instant};

/// The least time between two ticks: what arrives meanwhile goes in one.
pub const QUICK: Duration = Duration::from_millis(8);
/// The most, with nothing happening.
pub const SLOW: Duration = Duration::from_millis(250);
/// How long ticks stay quick after something happened: one tick's doings
/// can be the next one's news.
const LINGER: Duration = Duration::from_millis(100);

/// Puts one `wake` in the loop's inputs when a session says something, and
/// no more until the loop has seen it.
struct Bell<T> {
    rung: Arc<AtomicBool>,
    inputs: Mutex<Sender<T>>,
    wake: fn() -> T,
}

impl<T: Send + 'static> Wake for Bell<T> {
    fn wake(self: Arc<Self>) {
        if !self.rung.swap(true, Ordering::SeqCst)
            && let Ok(inputs) = self.inputs.lock()
        {
            let _ = inputs.send((self.wake)());
        }
    }
}

pub struct Pace {
    rung: Arc<AtomicBool>,
    ticked: Instant,
    /// Ticks are quick until then.
    until: Instant,
}

impl Pace {
    /// The pace, and what sessions wake the loop with: a `wake` in `inputs`.
    pub fn new<T: Send + 'static>(inputs: Sender<T>, wake: fn() -> T) -> (Self, Waker) {
        let rung = Arc::new(AtomicBool::new(false));
        let bell = Bell { rung: rung.clone(), inputs: Mutex::new(inputs), wake };
        let now = Instant::now();
        (Self { rung, ticked: now, until: now + LINGER }, Arc::new(bell).into())
    }

    /// Waits until the next tick is due, and gives what came in for it.
    /// `busy`: something is awaited that wakes nobody.
    pub fn next<T>(&mut self, inputs: &Receiver<T>, busy: bool) -> Vec<T> {
        let quick = busy || Instant::now() < self.until;
        let rest = (self.ticked + if quick { QUICK } else { SLOW }).saturating_duration_since(Instant::now());
        let first = inputs.recv_timeout(rest).ok();
        if first.is_some() {
            std::thread::sleep((self.ticked + QUICK).saturating_duration_since(Instant::now()));
            self.until = Instant::now() + LINGER;
        }
        // Before the inputs are taken: a wake from here on is for the next tick.
        self.rung.store(false, Ordering::SeqCst);
        let all = first.into_iter().chain(inputs.try_iter()).collect();
        self.ticked = Instant::now();
        all
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    /// A pace that has gone quiet.
    fn quiet() -> (Pace, Waker, Receiver<u8>, Sender<u8>) {
        let (tx, rx) = channel();
        let (mut pace, waker) = Pace::new(tx.clone(), || 0);
        pace.until = Instant::now();
        (pace, waker, rx, tx)
    }

    #[test]
    fn it_is_slow_when_quiet_and_quick_when_something_is_awaited() {
        let (mut pace, _waker, rx, _tx) = quiet();
        pace.next(&rx, false);
        let at = Instant::now();
        assert!(pace.next(&rx, false).is_empty());
        assert!(at.elapsed() >= SLOW - QUICK, "{:?}", at.elapsed());
        let at = Instant::now();
        pace.next(&rx, true);
        assert!(at.elapsed() < SLOW / 2, "{:?}", at.elapsed());
    }

    #[test]
    fn a_wake_ends_the_wait_and_many_are_one() {
        let (mut pace, waker, rx, _tx) = quiet();
        pace.next(&rx, false);
        let from = waker.clone();
        let ring = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            from.wake_by_ref();
            from.wake_by_ref();
        });
        let at = Instant::now();
        assert_eq!(pace.next(&rx, false), [0]);
        assert!(at.elapsed() < SLOW / 2, "{:?}", at.elapsed());
        ring.join().unwrap();
        // The next one is heard too.
        while !pace.next(&rx, false).is_empty() {}
        waker.wake_by_ref();
        assert_eq!(pace.next(&rx, false), [0]);
    }

    #[test]
    fn what_comes_close_together_goes_in_one_tick() {
        let (mut pace, _waker, rx, tx) = quiet();
        pace.next(&rx, false);
        for n in 1..=3 {
            tx.send(n).unwrap();
        }
        let at = Instant::now();
        assert_eq!(pace.next(&rx, false), [1, 2, 3]);
        assert!(at.elapsed() < SLOW / 2, "{:?}", at.elapsed());
    }
}
