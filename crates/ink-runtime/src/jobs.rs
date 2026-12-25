//! Threads which run boxed jobs in the order they arrive. A channel of `std::sync::mpsc` has
//! three kinds of queue, all compiled again for every type of message.
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    thread,
};

type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

struct Queue<S> {
    /// The jobs which wait, and whether more may come.
    waiting: Mutex<(VecDeque<Job<S>>, bool)>,
    ready: Condvar,
}

/// The sending end. Each thread keeps an `S` of its own for its jobs, and ends after the
/// last job once this is dropped.
pub struct Jobs<S> {
    queue: Arc<Queue<S>>,
    limit: usize,
}

impl<S: Default + 'static> Jobs<S> {
    /// At most `limit` jobs wait for one of the `threads`.
    pub fn new(name: &str, threads: usize, limit: usize) -> Self {
        let queue = Arc::new(Queue { waiting: Mutex::new((VecDeque::new(), true)), ready: Condvar::new() });
        for _ in 0..threads {
            let queue = queue.clone();
            thread::Builder::new().name(name.into()).spawn(move || run(&queue)).expect("start worker thread");
        }
        Self { queue, limit }
    }

    /// Queues `job` without waiting. Returns false if too many already wait.
    pub fn send(&self, job: impl FnOnce(&mut S) + Send + 'static) -> bool {
        let mut waiting = self.queue.waiting.lock().unwrap();
        if waiting.0.len() >= self.limit {
            return false;
        }
        waiting.0.push_back(Box::new(job));
        self.queue.ready.notify_one();
        true
    }
}

fn run<S: Default>(queue: &Queue<S>) {
    let mut state = S::default();
    loop {
        let mut waiting = queue
            .ready
            .wait_while(queue.waiting.lock().unwrap(), |(jobs, open)| jobs.is_empty() && *open)
            .unwrap();
        let Some(job) = waiting.0.pop_front() else { return };
        drop(waiting);
        job(&mut state);
    }
}

impl<S> Drop for Jobs<S> {
    fn drop(&mut self) {
        self.queue.waiting.lock().unwrap().1 = false;
        self.queue.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn runs_jobs_in_order_and_finishes_them_after_it_is_dropped() {
        let (report, reports) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let jobs = Jobs::<Vec<u32>>::new("test", 1, 2);
        let first = report.clone();
        assert!(jobs.send(move |_| {
            first.send(Vec::new()).unwrap();
            held.recv().unwrap();
        }));
        let timeout = Duration::from_secs(5);
        reports.recv_timeout(timeout).unwrap();
        for number in [1, 2] {
            let report = report.clone();
            assert!(jobs.send(move |seen| {
                seen.push(number);
                report.send(seen.clone()).unwrap();
            }));
        }
        assert!(!jobs.send(|_| panic!("a refused job does not run")));
        drop((jobs, report));
        release.send(()).unwrap();
        assert_eq!(reports.recv_timeout(timeout), Ok(vec![1]));
        assert_eq!(reports.recv_timeout(timeout), Ok(vec![1, 2]));
        assert_eq!(reports.recv_timeout(timeout), Err(mpsc::RecvTimeoutError::Disconnected));
    }
}
