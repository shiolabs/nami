//! What a page shows, asked for as the program starts, alongside gpui's own start (a fifth of a
//! second before the first frame), so the window opens with it: `Early::start` in main; then
//! `ready` as the window's first frame is made (what's there by then is in it), and `take_or`
//! away from the window for what wasn't.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub struct Early<T>(Mutex<State<T>>);

enum State<T> {
    NotStarted,
    Going(Receiver<T>),
    Taken,
}

impl<T: Send + 'static> Early<T> {
    pub const fn new() -> Self {
        Early(Mutex::new(State::NotStarted))
    }

    /// `work`, now, on a thread of its own.
    pub fn start(&self, work: impl FnOnce() -> T + Send + 'static) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        if let Ok(mut s) = self.0.lock() {
            *s = State::Going(rx);
        }
    }

    /// What was started, if it's done (without waiting); then it's taken.
    pub fn ready(&self) -> Option<T> {
        let mut s = self.0.lock().ok()?;
        let State::Going(rx) = &*s else { return None };
        match rx.try_recv() {
            Ok(done) => {
                *s = State::Taken;
                Some(done)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *s = State::NotStarted;
                None
            }
        }
    }

    /// What was started (waited for, if it's still going), or `work` done now if nothing was;
    /// None if it's been taken already (`ready`). (Away from the window: it may wait.)
    pub fn take_or(&self, work: impl FnOnce() -> T) -> Option<T> {
        let was = self.0.lock().ok().map(|mut s| std::mem::replace(&mut *s, State::Taken))?;
        match was {
            State::Taken => None,
            State::Going(rx) => Some(rx.recv().unwrap_or_else(|_| work())),
            State::NotStarted => Some(work()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Early;

    #[test]
    fn started_then_taken_once() {
        static IT: Early<u32> = Early::new();
        // Not started: done when asked.
        assert_eq!(IT.ready(), None);
        assert_eq!(IT.take_or(|| 1), Some(1));
        static TWO: Early<u32> = Early::new();
        TWO.start(|| 2);
        assert_eq!(TWO.take_or(|| 3), Some(2));
        assert_eq!(TWO.take_or(|| 4), None);
        static FIVE: Early<u32> = Early::new();
        FIVE.start(|| 5);
        let mut got = None;
        for _ in 0..200 {
            got = FIVE.ready();
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((got, FIVE.take_or(|| 6)), (Some(5), None));
    }
}
