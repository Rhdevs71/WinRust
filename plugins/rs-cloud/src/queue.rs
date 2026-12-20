//! The transfer queue: a small state machine, so pause/resume/cancel can never put a job in a
//! state the UI and the helper disagree about. Pure logic; the helper drives the actual bytes.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Upload,
    Download,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Active,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl State {
    /// Terminal states never leave again (a retry is a new job, or `Failed -> Queued` below).
    pub fn terminal(self) -> bool {
        matches!(self, State::Done | State::Cancelled)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: u64,
    pub kind: Kind,
    /// Drive entry the job moves (see `meta::Entry::id`); 0 for a fresh upload not yet recorded.
    pub entry: u64,
    pub name: String,
    pub total: u64,
    pub done: u64,
    pub state: State,
    /// Why it failed, for the UI. Never contains credentials or file contents.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueError {
    NoSuchJob,
    /// The transition is not allowed from the job's current state.
    BadTransition,
    /// Progress must only move forward and never past the total.
    BadProgress,
}

/// Jobs in insertion order. At most `parallel` run at once; the rest wait `Queued`.
pub struct Queue {
    jobs: Vec<Job>,
    next_id: u64,
    pub parallel: usize,
}

impl Default for Queue {
    fn default() -> Self {
        Queue { jobs: Vec::new(), next_id: 1, parallel: 2 }
    }
}

impl Queue {
    pub fn new(parallel: usize) -> Self {
        Queue { parallel: parallel.max(1), ..Queue::default() }
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn get(&self, id: u64) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Result<&mut Job, QueueError> {
        self.jobs.iter_mut().find(|j| j.id == id).ok_or(QueueError::NoSuchJob)
    }

    /// Add a job at the back of the queue; returns its id.
    pub fn push(&mut self, kind: Kind, entry: u64, name: String, total: u64) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.jobs.push(Job { id, kind, entry, name, total, done: 0, state: State::Queued, error: None });
        id
    }

    /// Ids that may start now: oldest `Queued` first, while fewer than `parallel` are `Active`.
    /// Starting is a separate step (`start`) so the caller can fail to open the file first.
    pub fn runnable(&self) -> Vec<u64> {
        let active = self.jobs.iter().filter(|j| j.state == State::Active).count();
        let room = self.parallel.saturating_sub(active);
        self.jobs.iter().filter(|j| j.state == State::Queued).take(room).map(|j| j.id).collect()
    }

    pub fn start(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state != State::Queued {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Active;
        job.error = None;
        Ok(())
    }

    /// Pause keeps `done`, so resume continues from the chunk boundary already reached.
    /// A queued job can pause too, before it ever starts.
    pub fn pause(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state != State::Active && job.state != State::Queued {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Paused;
        Ok(())
    }

    /// Resume goes back to `Queued` (not straight to `Active`): the parallel limit still applies.
    pub fn resume(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state != State::Paused {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Queued;
        Ok(())
    }

    /// Report bytes moved so far. Reaching the total does not finish the job by itself:
    /// the last chunk still has to be recorded (upload) or verified and renamed (download),
    /// and that step can fail. `finish` is the explicit end.
    pub fn progress(&mut self, id: u64, done: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state != State::Active {
            return Err(QueueError::BadTransition);
        }
        if done < job.done || done > job.total {
            return Err(QueueError::BadProgress);
        }
        job.done = done;
        Ok(())
    }

    /// Finish an active job whose bytes are all moved and whose final step succeeded.
    pub fn finish(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state != State::Active || job.done != job.total {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Done;
        Ok(())
    }

    /// The transfer itself reported success. Unlike `finish`, this also accepts a job the
    /// user paused in the final moments (state already `Paused`, last progress report
    /// refused) — the bytes are moved and verified, so the job is done, not stuck paused.
    pub fn complete(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state.terminal() || job.state == State::Failed {
            return Err(QueueError::BadTransition);
        }
        job.done = job.total;
        job.state = State::Done;
        job.error = None;
        Ok(())
    }

    pub fn fail(&mut self, id: u64, error: String) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state.terminal() || job.state == State::Failed {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Failed;
        job.error = Some(error);
        Ok(())
    }

    /// Retry a failed job from the bytes already moved (chunk-level resume).
    pub fn retry(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state != State::Failed {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Queued;
        job.error = None;
        Ok(())
    }

    pub fn cancel(&mut self, id: u64) -> Result<(), QueueError> {
        let job = self.get_mut(id)?;
        if job.state.terminal() {
            return Err(QueueError::BadTransition);
        }
        job.state = State::Cancelled;
        Ok(())
    }

    /// Drop finished jobs from the list (the UI's "clear completed").
    pub fn clear_finished(&mut self) {
        self.jobs.retain(|j| !j.state.terminal() && j.state != State::Failed);
    }

    /// Overall progress of everything not cancelled, for one status line: (done, total).
    pub fn totals(&self) -> (u64, u64) {
        self.jobs
            .iter()
            .filter(|j| j.state != State::Cancelled)
            .fold((0, 0), |(d, t), j| (d + j.done, t + j.total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue_with(n: usize) -> (Queue, Vec<u64>) {
        let mut q = Queue::new(2);
        let ids = (0..n).map(|i| q.push(Kind::Upload, 0, format!("f{i}"), 100)).collect();
        (q, ids)
    }

    #[test]
    fn parallel_limit_and_fifo_order() {
        let (mut q, ids) = queue_with(4);
        assert_eq!(q.runnable(), ids[..2]);
        q.start(ids[0]).unwrap();
        q.start(ids[1]).unwrap();
        assert_eq!(q.runnable(), Vec::<u64>::new());
        q.progress(ids[0], 100).unwrap();
        assert_eq!(q.get(ids[0]).unwrap().state, State::Active); // bytes done, not yet recorded
        q.finish(ids[0]).unwrap(); // frees a slot
        assert_eq!(q.get(ids[0]).unwrap().state, State::Done);
        assert_eq!(q.runnable(), vec![ids[2]]);
    }

    #[test]
    fn pause_resume_keeps_progress_and_requeues() {
        let (mut q, ids) = queue_with(1);
        q.start(ids[0]).unwrap();
        q.progress(ids[0], 40).unwrap();
        q.pause(ids[0]).unwrap();
        assert_eq!(q.progress(ids[0], 50), Err(QueueError::BadTransition)); // not active
        q.resume(ids[0]).unwrap();
        assert_eq!(q.get(ids[0]).unwrap().state, State::Queued);
        assert_eq!(q.get(ids[0]).unwrap().done, 40);
        q.start(ids[0]).unwrap();
        assert_eq!(q.progress(ids[0], 30), Err(QueueError::BadProgress)); // never backwards
        assert_eq!(q.progress(ids[0], 101), Err(QueueError::BadProgress)); // never past total
        q.progress(ids[0], 100).unwrap();
        q.finish(ids[0]).unwrap();
        assert_eq!(q.pause(ids[0]), Err(QueueError::BadTransition)); // done is terminal
        assert_eq!(q.cancel(ids[0]), Err(QueueError::BadTransition));
    }

    #[test]
    fn fail_retry_and_cancel() {
        let (mut q, ids) = queue_with(2);
        q.start(ids[0]).unwrap();
        q.progress(ids[0], 10).unwrap();
        q.fail(ids[0], "network".into()).unwrap();
        assert_eq!(q.fail(ids[0], "again".into()), Err(QueueError::BadTransition));
        q.retry(ids[0]).unwrap();
        assert_eq!(q.get(ids[0]).unwrap().done, 10); // resume, not restart
        assert_eq!(q.get(ids[0]).unwrap().error, None);
        q.cancel(ids[1]).unwrap();
        assert_eq!(q.resume(ids[1]), Err(QueueError::BadTransition));
        assert_eq!(q.start(999), Err(QueueError::NoSuchJob));
    }

    #[test]
    fn complete_accepts_a_job_paused_at_the_last_moment() {
        let (mut q, ids) = queue_with(1);
        q.start(ids[0]).unwrap();
        q.progress(ids[0], 90).unwrap();
        q.pause(ids[0]).unwrap(); // user paused while the last bytes were in flight
        q.complete(ids[0]).unwrap(); // but the transfer verified and finished
        assert_eq!(q.get(ids[0]).unwrap().state, State::Done);
        assert_eq!(q.get(ids[0]).unwrap().done, 100);
        assert_eq!(q.complete(ids[0]), Err(QueueError::BadTransition));
    }

    #[test]
    fn zero_byte_job_finishes_explicitly() {
        let mut q = Queue::default();
        let id = q.push(Kind::Download, 7, "empty".into(), 0);
        assert_eq!(q.finish(id), Err(QueueError::BadTransition)); // not started
        q.start(id).unwrap();
        q.finish(id).unwrap();
        assert_eq!(q.get(id).unwrap().state, State::Done);
    }

    #[test]
    fn queued_job_can_pause_before_starting() {
        let (mut q, ids) = queue_with(1);
        q.pause(ids[0]).unwrap();
        assert!(q.runnable().is_empty());
        q.resume(ids[0]).unwrap();
        assert_eq!(q.runnable(), ids);
    }

    #[test]
    fn totals_skip_cancelled_and_clear_finished_keeps_live_jobs() {
        let (mut q, ids) = queue_with(3);
        q.start(ids[0]).unwrap();
        q.progress(ids[0], 100).unwrap();
        q.finish(ids[0]).unwrap();
        q.cancel(ids[1]).unwrap();
        assert_eq!(q.totals(), (100, 200));
        q.clear_finished();
        assert_eq!(q.jobs().len(), 1);
        assert_eq!(q.jobs()[0].id, ids[2]);
    }
}
