//! Single-worker coordinator over the persistent SQLite `jobs` queue.
use crate::catalog::{Catalog, Job, ScanProgress};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};

#[derive(Clone, Debug)]
pub enum JobEvent {
    Progress(ScanProgress),
    Error(String),
    Finished,
    Updated,
}

#[derive(Clone)]
pub struct JobRunner {
    catalog: Catalog,
    paused: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    cancel_active: Arc<AtomicBool>,
    pause_requested: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    active_job_id: Arc<Mutex<Option<String>>>,
    wake: Arc<(Mutex<bool>, Condvar)>,
}

impl JobRunner {
    pub fn start(catalog: Catalog, emit: impl Fn(JobEvent) + Send + Sync + 'static) -> Self {
        let paused = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(false));
        let cancel_active = Arc::new(AtomicBool::new(false));
        let pause_requested = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let active_job_id = Arc::new(Mutex::new(None::<String>));
        let wake = Arc::new((Mutex::new(false), Condvar::new()));
        let emit = Arc::new(emit);

        let runner = Self {
            catalog: catalog.clone(),
            paused: paused.clone(),
            running: running.clone(),
            cancel_active: cancel_active.clone(),
            pause_requested: pause_requested.clone(),
            shutdown: shutdown.clone(),
            active_job_id: active_job_id.clone(),
            wake: wake.clone(),
        };

        std::thread::spawn(move || loop {
            {
                let (lock, cvar) = &*wake;
                let mut signaled = lock.lock().unwrap();
                while !*signaled && !shutdown.load(Ordering::SeqCst) {
                    if !paused.load(Ordering::SeqCst) && catalog.has_queued_job().unwrap_or(false) {
                        break;
                    }
                    signaled = cvar.wait(signaled).unwrap();
                }
                *signaled = false;
            }
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            if paused.load(Ordering::SeqCst) {
                continue;
            }
            let job = match catalog.claim_next_job() {
                Ok(Some(job)) => job,
                Ok(None) => continue,
                Err(error) => {
                    emit(JobEvent::Error(error.to_string()));
                    continue;
                }
            };

            let Some(root_id) = job.root_id.clone() else {
                let _ = catalog.finish_job(&job.id, "failed", None, Some("Trabajo sin fuente"));
                emit(JobEvent::Updated);
                continue;
            };

            cancel_active.store(false, Ordering::SeqCst);
            pause_requested.store(false, Ordering::SeqCst);
            *active_job_id.lock().unwrap() = Some(job.id.clone());
            running.store(true, Ordering::SeqCst);
            emit(JobEvent::Updated);

            let job_id = job.id.clone();
            let progress_catalog = catalog.clone();
            let progress_emit = emit.clone();
            let result = catalog.scan(&root_id, &cancel_active, |progress| {
                let _ = progress_catalog.update_job_progress(&job_id, &progress);
                progress_emit(JobEvent::Progress(progress));
            });

            *active_job_id.lock().unwrap() = None;
            running.store(false, Ordering::SeqCst);

            match result {
                Ok(progress) => {
                    let status = if progress.canceled {
                        if pause_requested.load(Ordering::SeqCst) {
                            "paused"
                        } else {
                            "canceled"
                        }
                    } else {
                        "completed"
                    };
                    let _ = catalog.finish_job(&job.id, status, Some(&progress), None);
                }
                Err(error) => {
                    let message = error.to_string();
                    let non_retryable = message.contains("Fuente desconectada")
                        || message.contains("no encontrada")
                        || message.contains("QueryReturnedNoRows");
                    if !non_retryable && job.attempts < job.max_attempts {
                        let _ = catalog.requeue_job_after_error(&job.id, &message);
                        emit(JobEvent::Error(format!(
                            "Reintentando escaneo ({}/{}): {message}",
                            job.attempts, job.max_attempts
                        )));
                        std::thread::sleep(Duration::from_millis(250));
                    } else {
                        let _ = catalog.finish_job(&job.id, "failed", None, Some(&message));
                        emit(JobEvent::Error(message));
                    }
                }
            }
            pause_requested.store(false, Ordering::SeqCst);
            cancel_active.store(false, Ordering::SeqCst);
            emit(JobEvent::Finished);
            emit(JobEvent::Updated);
        });

        runner
    }

    fn signal(&self) {
        let (lock, cvar) = &*self.wake;
        let mut signaled = lock.lock().unwrap();
        *signaled = true;
        cvar.notify_all();
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn enqueue_scan(&self, root_id: &str) -> Result<Job, String> {
        let job = self
            .catalog
            .enqueue_scan_job(root_id)
            .map_err(|e| e.to_string())?;
        self.signal();
        Ok(job)
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        if self.running.load(Ordering::SeqCst) {
            self.pause_requested.store(true, Ordering::SeqCst);
            self.cancel_active.store(true, Ordering::SeqCst);
        }
        self.signal();
    }

    pub fn resume(&self) -> Result<(), String> {
        self.paused.store(false, Ordering::SeqCst);
        self.pause_requested.store(false, Ordering::SeqCst);
        self.catalog
            .resume_paused_jobs()
            .map_err(|e| e.to_string())?;
        self.signal();
        Ok(())
    }

    pub fn cancel_active(&self) {
        self.pause_requested.store(false, Ordering::SeqCst);
        self.cancel_active.store(true, Ordering::SeqCst);
    }

    pub fn cancel_job(&self, job_id: &str) -> Result<(), String> {
        let is_active = self.active_job_id.lock().unwrap().as_deref() == Some(job_id);
        if is_active {
            self.pause_requested.store(false, Ordering::SeqCst);
            self.cancel_active.store(true, Ordering::SeqCst);
            return Ok(());
        }
        self.catalog.cancel_job(job_id).map_err(|e| e.to_string())?;
        self.signal();
        Ok(())
    }

    pub fn retry_job(&self, job_id: &str) -> Result<Job, String> {
        let job = self.catalog.retry_job(job_id).map_err(|e| e.to_string())?;
        self.signal();
        Ok(job)
    }

    pub fn clear_finished(&self) -> Result<usize, String> {
        self.catalog
            .clear_finished_jobs()
            .map_err(|e| e.to_string())
    }

    pub fn list_jobs(&self) -> Result<Vec<Job>, String> {
        self.catalog.list_jobs().map_err(|e| e.to_string())
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.cancel_active.store(true, Ordering::SeqCst);
        self.signal();
    }
}

impl Drop for JobRunner {
    fn drop(&mut self) {
        // Note: JobRunner is Clone; only the app shutdown path should call `shutdown()`.
        // Leaving worker alive across clones is intentional.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn wav(path: &std::path::Path) {
        let mut w = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 44100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..4410 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn runner_processes_queued_scan_and_respects_pause_resume() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("pack");
        fs::create_dir(&root).unwrap();
        wav(&root.join("kick.wav"));
        let catalog = Catalog::open(temp.path().join("catalog.sqlite")).unwrap();
        let root_id = catalog.add_root(&root).unwrap();
        let runner = JobRunner::start(catalog.clone(), |_| {});

        runner.pause();
        let queued = runner.enqueue_scan(&root_id).unwrap();
        assert_eq!(queued.status, "queued");
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(
            catalog.list_jobs().unwrap()[0].status,
            "queued",
            "paused queue must not start new scan jobs"
        );

        runner.resume().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            let jobs = catalog.list_jobs().unwrap();
            if jobs[0].status == "completed" {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let finished = &catalog.list_jobs().unwrap()[0];
        assert_eq!(finished.status, "completed");
        assert_eq!(finished.indexed, 1);
        assert_eq!(catalog.query(Default::default()).unwrap().total, 1);

        let cleared = runner.clear_finished().unwrap();
        assert_eq!(cleared, 1);
        assert!(catalog.list_jobs().unwrap().is_empty());
        runner.shutdown();
    }
}
