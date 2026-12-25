use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Budget {
    bytes: AtomicUsize,
    high_water: AtomicUsize,
}

pub(crate) struct Retained<T> {
    value: Option<T>,
    bytes: usize,
    budget: Arc<Budget>,
}

impl Budget {
    pub fn retain<T>(self: &Arc<Self>, value: T, bytes: usize) -> Result<Retained<T>, T> {
        let Ok(previous) =
            self.bytes
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                    current
                        .checked_add(bytes)
                        .filter(|total| *total <= MAX_BYTES)
                })
        else {
            return Err(value);
        };
        self.high_water
            .fetch_max(previous + bytes, Ordering::Relaxed);
        Ok(Retained {
            value: Some(value),
            bytes,
            budget: self.clone(),
        })
    }
    pub fn metrics(&self) -> (usize, usize) {
        (
            self.bytes.load(Ordering::Acquire),
            self.high_water.load(Ordering::Relaxed),
        )
    }
}

impl<T> Retained<T> {
    pub fn take(mut self) -> T {
        self.value.take().unwrap()
    }
    pub fn replace(&mut self, value: T, bytes: usize) -> Result<(), T> {
        if bytes > self.bytes {
            let extra = bytes - self.bytes;
            let Ok(previous) =
                self.budget
                    .bytes
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                        current
                            .checked_add(extra)
                            .filter(|total| *total <= MAX_BYTES)
                    })
            else {
                return Err(value);
            };
            self.budget
                .high_water
                .fetch_max(previous + extra, Ordering::Relaxed);
        } else {
            self.budget
                .bytes
                .fetch_sub(self.bytes - bytes, Ordering::AcqRel);
        }
        self.value = Some(value);
        self.bytes = bytes;
        Ok(())
    }
}
impl<T> Drop for Retained<T> {
    fn drop(&mut self) {
        self.budget.bytes.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

/// A bounded queue with many senders and one receiver. `std::sync::mpsc` does the
/// same with three kinds of channel, each compiled again for every message type.
struct Queue<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
}

struct State<T> {
    items: VecDeque<Retained<T>>,
    senders: usize,
    receiving: bool,
    waiting: bool,
}

impl<T> Queue<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap()
    }
}

pub(crate) struct Sender<T> {
    queue: Arc<Queue<T>>,
    count: usize,
    budget: Arc<Budget>,
}
pub struct Receiver<T>(Arc<Queue<T>>);

pub(crate) fn channel<T>(count: usize, budget: Arc<Budget>) -> (Sender<T>, Receiver<T>) {
    let queue = Arc::new(Queue {
        state: Mutex::new(State {
            items: VecDeque::new(),
            senders: 1,
            receiving: true,
            waiting: false,
        }),
        ready: Condvar::new(),
    });
    (
        Sender {
            queue: queue.clone(),
            count,
            budget,
        },
        Receiver(queue),
    )
}
impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        self.queue.lock().senders += 1;
        Self {
            queue: self.queue.clone(),
            count: self.count,
            budget: self.budget.clone(),
        }
    }
}
impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        let mut state = self.queue.lock();
        state.senders -= 1;
        if state.senders == 0 && state.waiting {
            self.queue.ready.notify_one();
        }
    }
}
impl<T> Sender<T> {
    pub fn try_send(&self, value: T, bytes: usize) -> Result<(), mpsc::TrySendError<T>> {
        let value = self
            .budget
            .retain(value, bytes)
            .map_err(mpsc::TrySendError::Full)?;
        let mut state = self.queue.lock();
        if !state.receiving {
            return Err(mpsc::TrySendError::Disconnected(value.take()));
        }
        if state.items.len() >= self.count {
            return Err(mpsc::TrySendError::Full(value.take()));
        }
        state.items.push_back(value);
        // Waking a thread that is not waiting would still cost a system call.
        if state.waiting {
            self.queue.ready.notify_one();
        }
        Ok(())
    }
}
impl<T> Receiver<T> {
    pub fn recv(&self) -> Result<T, mpsc::RecvError> {
        let mut state = self.0.lock();
        loop {
            if let Some(value) = state.items.pop_front() {
                return Ok(value.take());
            }
            if state.senders == 0 {
                return Err(mpsc::RecvError);
            }
            state.waiting = true;
            state = self.0.ready.wait(state).unwrap();
            state.waiting = false;
        }
    }
    pub fn recv_timeout(&self, timeout: Duration) -> Result<T, mpsc::RecvTimeoutError> {
        let mut state = self.0.lock();
        state.waiting = true;
        let (mut state, _) = self
            .0
            .ready
            .wait_timeout_while(state, timeout, |state| state.items.is_empty() && state.senders > 0)
            .unwrap();
        state.waiting = false;
        match state.items.pop_front() {
            Some(value) => Ok(value.take()),
            None if state.senders == 0 => Err(mpsc::RecvTimeoutError::Disconnected),
            None => Err(mpsc::RecvTimeoutError::Timeout),
        }
    }
    pub fn try_recv(&self) -> Result<T, mpsc::TryRecvError> {
        let mut state = self.0.lock();
        match state.items.pop_front() {
            Some(value) => Ok(value.take()),
            None if state.senders == 0 => Err(mpsc::TryRecvError::Disconnected),
            None => Err(mpsc::TryRecvError::Empty),
        }
    }
}
impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let items = {
            let mut state = self.0.lock();
            state.receiving = false;
            std::mem::take(&mut state.items)
        };
        drop(items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_in_order_until_the_other_end_is_gone() {
        let budget = Arc::new(Budget::default());
        let (sender, receiver) = channel(2, budget.clone());
        let other = sender.clone();
        sender.try_send(1, 10).unwrap();
        other.try_send(2, 10).unwrap();
        assert!(matches!(sender.try_send(3, 10), Err(mpsc::TrySendError::Full(3))));
        assert_eq!(budget.metrics().0, 20);
        drop(sender);
        assert_eq!(receiver.try_recv(), Ok(1));
        assert_eq!(receiver.try_recv(), Ok(2));
        assert_eq!(receiver.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert_eq!(receiver.recv_timeout(Duration::from_millis(1)), Err(mpsc::RecvTimeoutError::Timeout));
        let waiting = std::thread::spawn(move || (receiver.recv(), receiver.recv(), receiver));
        std::thread::sleep(Duration::from_millis(20));
        other.try_send(4, 10).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        drop(other);
        let (first, second, receiver) = waiting.join().unwrap();
        assert_eq!((first, second), (Ok(4), Err(mpsc::RecvError)));
        assert_eq!(receiver.recv_timeout(Duration::MAX), Err(mpsc::RecvTimeoutError::Disconnected));

        let (sender, receiver) = channel(2, budget.clone());
        sender.try_send(5, 10).unwrap();
        drop(receiver);
        assert!(matches!(sender.try_send(6, 10), Err(mpsc::TrySendError::Disconnected(6))));
        assert_eq!(budget.metrics().0, 0);
    }
}
