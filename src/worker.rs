//! The one thread that talks to the mouse. The GUI hands it closures over an `mpsc` channel so no
//! HID traffic ever runs on the UI thread, and jobs never overlap each other on the wire.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

type Job = Box<dyn FnOnce() + Send>;

pub struct HidWorker {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl HidWorker {
    pub fn new() -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let thread = std::thread::spawn(move || {
            for job in queue {
                // A panicking job must not take every later operation down with it.
                let _ = catch_unwind(AssertUnwindSafe(job));
            }
        });
        Self {
            jobs: Some(jobs),
            thread: Some(thread),
        }
    }

    /// Queue a job; it reports its own result back to the GUI.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Box::new(job));
        }
    }

    /// Wait for the queued jobs to end (used on exit, so a write is not cut in half).
    pub fn finish(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_run_in_order_and_survive_a_panic() {
        let (tx, rx) = mpsc::channel();
        let mut worker = HidWorker::new();
        let first = tx.clone();
        worker.run(move || first.send(1).unwrap());
        worker.run(|| panic!("job failure"));
        worker.run(move || tx.send(2).unwrap());
        worker.finish();
        assert_eq!(rx.iter().collect::<Vec<_>>(), [1, 2]);
    }
}
