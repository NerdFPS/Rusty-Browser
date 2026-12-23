//! Slow work away from the thread of the page.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

const THREADS: usize = 8;
/// A thread with nothing to do for this long ends: an idle page has none.
const IDLE: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Count {
    threads: usize,
    /// Jobs queued or running.
    jobs: usize,
}

pub(crate) struct Pool {
    queue: Sender<Job>,
    jobs: Arc<Mutex<Receiver<Job>>>,
    count: Arc<Mutex<Count>>,
}

impl Pool {
    pub fn new() -> Self {
        let (queue, jobs) = channel();
        Self {
            queue,
            jobs: Arc::new(Mutex::new(jobs)),
            count: Arc::default(),
        }
    }

    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        let mut count = lock(&self.count);
        count.jobs += 1;
        let _ = self.queue.send(Box::new(job));
        if count.jobs <= count.threads || count.threads >= THREADS {
            return;
        }
        let (jobs, counter) = (Arc::clone(&self.jobs), Arc::clone(&self.count));
        let started = std::thread::Builder::new()
            .name("page-network".into())
            .spawn(move || work(&jobs, &counter));
        if started.is_ok() {
            count.threads += 1;
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work(jobs: &Mutex<Receiver<Job>>, count: &Mutex<Count>) {
    loop {
        let job = lock(jobs).recv_timeout(IDLE);
        match job {
            Ok(job) => {
                let _ = catch_unwind(AssertUnwindSafe(job));
                lock(count).jobs -= 1;
            }
            Err(e) => {
                let mut count = lock(count);
                // One may have been queued just now.
                if e == RecvTimeoutError::Timeout && count.jobs >= count.threads {
                    continue;
                }
                count.threads -= 1;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_everything_with_few_threads() {
        let pool = Pool::new();
        let (tx, rx) = channel();
        for i in 0..100 {
            let tx = tx.clone();
            pool.run(move || {
                assert!(i != 50, "one that fails");
                tx.send(i).unwrap();
            });
        }
        drop(tx);
        assert_eq!(rx.iter().count(), 99);
        assert!(lock(&pool.count).threads <= THREADS);
    }
}
