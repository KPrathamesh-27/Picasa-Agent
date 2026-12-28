use photoagent_intelligence::clip_tagger::ClipTagger;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Debug)]
struct CountingSemaphore {
    permits: Mutex<usize>,
    cv: Condvar,
}

impl CountingSemaphore {
    fn new(permits: usize) -> Self {
        Self {
            permits: Mutex::new(permits),
            cv: Condvar::new(),
        }
    }
}

#[derive(Debug)]
pub struct ResourcePermit {
    sem: Arc<CountingSemaphore>,
}

impl Drop for ResourcePermit {
    fn drop(&mut self) {
        if let Ok(mut p) = self.sem.permits.lock() {
            *p += 1;
            self.sem.cv.notify_one();
        }
    }
}

/// Coordinates heavy GPU and storage-bound background workloads.
/// Serializing GPU tasks reduces concurrent VRAM pressure, though WDDM/DWM/WebView
/// allocations remain outside this coordinator's control.
pub struct ResourceCoordinator {
    gpu_permit: Arc<CountingSemaphore>,
    hdd_slots: Arc<CountingSemaphore>,
    ssd_slots: Arc<CountingSemaphore>,
}

impl ResourceCoordinator {
    pub fn new() -> Self {
        Self {
            gpu_permit: Arc::new(CountingSemaphore::new(1)),
            hdd_slots: Arc::new(CountingSemaphore::new(1)),
            ssd_slots: Arc::new(CountingSemaphore::new(2)),
        }
    }

    pub fn acquire_gpu_blocking(&self, cancel: &AtomicBool) -> Result<ResourcePermit, String> {
        acquire_with_cancel(&self.gpu_permit, cancel, "GPU slot")
    }

    pub fn acquire_storage_blocking(
        &self,
        is_hdd: bool,
        cancel: &AtomicBool,
    ) -> Result<ResourcePermit, String> {
        let sem = if is_hdd {
            &self.hdd_slots
        } else {
            &self.ssd_slots
        };
        acquire_with_cancel(
            sem,
            cancel,
            if is_hdd {
                "HDD I/O slot"
            } else {
                "SSD I/O slot"
            },
        )
    }
}

fn acquire_with_cancel(
    sem: &Arc<CountingSemaphore>,
    cancel: &AtomicBool,
    label: &str,
) -> Result<ResourcePermit, String> {
    let mut guard = sem.permits.lock().map_err(|e| e.to_string())?;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(format!("Cancelled while waiting for {label}"));
        }
        if *guard > 0 {
            *guard -= 1;
            return Ok(ResourcePermit {
                sem: Arc::clone(sem),
            });
        }
        let (next, _) = sem
            .cv
            .wait_timeout(guard, Duration::from_millis(50))
            .map_err(|e| e.to_string())?;
        guard = next;
    }
}

/// Manages cached ONNX sessions separately from execution permits so sessions can be
/// reused across tasks and explicitly unloaded on shutdown.
pub struct ModelSessionRegistry {
    clip: Mutex<Option<(PathBuf, ClipTagger)>>,
}

impl ModelSessionRegistry {
    pub fn new() -> Self {
        Self {
            clip: Mutex::new(None),
        }
    }

    pub fn with_clip_tagger<R>(
        &self,
        dir: &Path,
        f: impl FnOnce(&mut ClipTagger) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut guard = self.clip.lock().map_err(|e| e.to_string())?;
        let needs_load = guard
            .as_ref()
            .map(|(cached_dir, _)| cached_dir != dir)
            .unwrap_or(true);
        if needs_load {
            *guard = None;
            let loaded = ClipTagger::load(dir)?;
            *guard = Some((dir.to_path_buf(), loaded));
        }
        let (_, ref mut tagger) = guard.as_mut().expect("clip tagger loaded");
        f(tagger)
    }

    pub fn unload_all(&self) {
        if let Ok(mut guard) = self.clip.lock() {
            *guard = None;
        }
    }
}

/// Tracks active background tasks and coordinates cooperative shutdown.
pub struct BackgroundTaskSupervisor {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
    shutting_down: AtomicBool,
}

pub struct TaskGuard<'a> {
    supervisor: &'a BackgroundTaskSupervisor,
    task_id: String,
}

impl Drop for TaskGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.supervisor.active.lock() {
            map.remove(&self.task_id);
        }
    }
}

impl BackgroundTaskSupervisor {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            shutting_down: AtomicBool::new(false),
        }
    }

    pub fn register<'a>(
        &'a self,
        task_id: &str,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<TaskGuard<'a>, String> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("Application shutting down".to_owned());
        }
        let mut map = self.active.lock().map_err(|e| e.to_string())?;
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("Application shutting down".to_owned());
        }
        map.insert(task_id.to_owned(), cancel_flag);
        Ok(TaskGuard {
            supervisor: self,
            task_id: task_id.to_owned(),
        })
    }

    /// Signals all active tasks to cancel and waits up to `timeout` for clean exit.
    /// Returns any task IDs that remained active past the deadline.
    pub fn shutdown_and_wait(&self, timeout: Duration) -> Vec<String> {
        self.shutting_down.store(true, Ordering::Release);
        if let Ok(map) = self.active.lock() {
            for flag in map.values() {
                flag.store(true, Ordering::Release);
            }
        }
        let deadline = Instant::now() + timeout;
        loop {
            let remaining: Vec<String> = self
                .active
                .lock()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            if remaining.is_empty() || Instant::now() >= deadline {
                if !remaining.is_empty() {
                    tracing::warn!(
                        task = "shutdown",
                        stuck_tasks = ?remaining,
                        "shutdown deadline reached with active background tasks"
                    );
                }
                return remaining;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_permit_releases_on_drop_and_respects_cancel() {
        let coord = ResourceCoordinator::new();
        let cancel = AtomicBool::new(false);
        let permit = coord.acquire_gpu_blocking(&cancel).expect("first permit");

        let waiting_cancel = AtomicBool::new(true);
        let err = coord.acquire_gpu_blocking(&waiting_cancel).unwrap_err();
        assert!(err.contains("Cancelled"));

        drop(permit);
        assert!(coord.acquire_gpu_blocking(&cancel).is_ok());
    }

    #[test]
    fn supervisor_rejects_after_shutdown_and_reports_stuck_tasks() {
        let sup = BackgroundTaskSupervisor::new();
        let flag = Arc::new(AtomicBool::new(false));
        let guard = sup.register("classify", Arc::clone(&flag)).unwrap();

        // While guard is still held, shutdown times out and reports "classify" as stuck.
        let stuck = sup.shutdown_and_wait(Duration::from_millis(40));
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(stuck, vec!["classify".to_owned()]);

        // New registrations are rejected during shutdown.
        let err = sup
            .register("duplicates", Arc::new(AtomicBool::new(false)))
            .err()
            .unwrap();
        assert!(err.contains("shutting down"));

        drop(guard);
        assert!(sup.shutdown_and_wait(Duration::from_millis(40)).is_empty());
    }
}
