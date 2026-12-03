//! Tasks: work the user started that would freeze the interface on the UI
//! thread — a branch switch, a stage, a launch worked out — run on a worker
//! instead, named in the status bar while it runs, its answer applied on the
//! UI thread when it comes.

use std::sync::mpsc::TryRecvError;

use crate::state::{busy_text, Task, TaskOutput};

use super::App;

impl App {
    /// Run `work` on a worker thread and hand its answer to `done` on the UI
    /// thread; the status bar names it `label` while it runs. Work known by
    /// a `key` is not started again while it runs — a second press is
    /// dropped, not queued. Answers whether it started.
    pub(in crate::app) fn spawn_task<R: Send + 'static>(
        &mut self,
        key: Option<&str>,
        label: impl Into<String>,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut App, R) + 'static,
    ) -> bool {
        if key.is_some_and(|key| self.task_running(key)) {
            return false;
        }
        self.start_task(label.into(), key.map(str::to_string), work, done);
        true
    }

    /// Whether work under `key` still runs.
    pub(in crate::app) fn task_running(&self, key: &str) -> bool {
        self.state
            .tasks
            .iter()
            .any(|task| task.key.as_deref() == Some(key))
    }

    fn start_task<R: Send + 'static>(
        &mut self,
        label: String,
        key: Option<String>,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut App, R) + 'static,
    ) {
        let (tx, receiver) = std::sync::mpsc::channel::<TaskOutput>();
        std::thread::spawn(move || {
            let _ = tx.send(Box::new(work()));
        });
        self.state.tasks.push(Task {
            label,
            started: std::time::Instant::now(),
            key,
            receiver,
            done: Some(Box::new(move |app: &mut App, output: TaskOutput| {
                // Sent by this task's own worker, as an `R`.
                if let Ok(result) = output.downcast::<R>() {
                    done(app, *result);
                }
            })),
        });
    }

    /// Apply the answers of the tasks that finished, then redraw the busy
    /// indicator if what it shows changed.
    pub(in crate::app) fn poll_tasks(&mut self) {
        if !self.state.tasks.is_empty() {
            let mut finished = Vec::new();
            self.state
                .tasks
                .retain_mut(|task| match task.receiver.try_recv() {
                    Ok(output) => {
                        if let Some(done) = task.done.take() {
                            finished.push((done, output));
                        }
                        false
                    }
                    Err(TryRecvError::Empty) => true,
                    Err(TryRecvError::Disconnected) => {
                        // The worker panicked; the panic hook logged it.
                        log::warn!("task `{}` ended without an answer", task.label);
                        false
                    }
                });
            for (done, output) in finished {
                self.state.needs_redraw = true;
                done(self, output);
            }
        }
        let shown = self.busy_indicator();
        if shown != self.state.busy_shown {
            self.state.busy_shown = shown;
            self.state.needs_redraw = true;
        }
    }
}

impl App {
    /// The status bar's busy indicator: the oldest task, git job or panel
    /// work running long enough to be named, with its clock and how many
    /// more run.
    pub(in crate::app) fn busy_indicator(&self) -> Option<String> {
        let tasks = self
            .state
            .tasks
            .iter()
            .map(|task| (task.label.as_str(), task.started));
        let git = self
            .state
            .git_jobs
            .iter()
            .map(|job| (job.kind.busy_label(), job.started));
        let panels = self
            .layout_manager
            .iter_all_panels()
            .filter_map(|panel| panel.busy());
        busy_text(tasks.chain(git).chain(panels), std::time::Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::state::busy_text;

    #[test]
    fn quick_work_is_not_named() {
        let now = Instant::now();
        assert_eq!(
            busy_text([("Staging…", now - Duration::from_millis(50))], now),
            None
        );
        assert_eq!(busy_text([], now), None);
    }

    #[test]
    fn work_is_named_then_timed() {
        let now = Instant::now();
        let named = busy_text([("Staging…", now - Duration::from_millis(400))], now).unwrap();
        assert!(named.ends_with(" Staging…"), "{named}");
        let timed = busy_text([("Staging…", now - Duration::from_secs(3))], now).unwrap();
        assert!(timed.ends_with(" Staging… 3s"), "{timed}");
    }

    #[test]
    fn the_oldest_is_named_and_the_rest_counted() {
        let now = Instant::now();
        let text = busy_text(
            [
                ("Staging…", now - Duration::from_millis(300)),
                ("Committing…", now - Duration::from_secs(5)),
                ("Reverting…", now - Duration::from_millis(10)),
            ],
            now,
        )
        .unwrap();
        assert!(text.ends_with(" Committing… 5s +1"), "{text}");
    }
}
