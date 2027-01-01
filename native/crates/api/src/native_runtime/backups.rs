//! Only the real desktop and the explicitly bound HTTP service start a worker.
//! Opening the runtime for a check, a reader, or a probe never starts a timer.
use super::*;
use std::{
    io,
    sync::{atomic::AtomicU8, mpsc},
    thread,
    time::Duration,
};

const STOPPED: u8 = 0;
const WAITING: u8 = 1;
const RUNNING: u8 = 2;
const READY: u8 = 3;
const RETRY: u8 = 4;

pub struct BackupWorker {
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
    status: Arc<AtomicU8>,
}

impl Drop for BackupWorker {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.status.store(STOPPED, Ordering::Release);
    }
}

impl Runtime {
    pub fn start_automatic_backups(&self) -> io::Result<BackupWorker> {
        self.start_worker(Duration::from_secs(60))
    }

    fn start_worker(&self, interval: Duration) -> io::Result<BackupWorker> {
        self.backup
            .compare_exchange(STOPPED, WAITING, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| io::Error::new(io::ErrorKind::AlreadyExists, "备份检查已启动"))?;
        let (stop, receiver) = mpsc::channel();
        let runtime = self.clone();
        let worker = thread::Builder::new()
            .name("mathbank-backup".into())
            .spawn(move || {
                let mut done = None;
                let mut failures = 0u32;
                let mut wait = interval;
                while matches!(
                    receiver.recv_timeout(wait),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    wait = interval;
                    let today = chrono::Local::now().date_naive();
                    if done == Some(today) {
                        continue;
                    }
                    runtime.backup.store(RUNNING, Ordering::Release);
                    let status = match runtime.library.automatic_backup() {
                        Ok(Some(info)) if info["daily_ready"] == true => {
                            done = Some(today);
                            failures = 0;
                            READY
                        }
                        Ok(None) => WAITING,
                        _ => {
                            if failures == 0 {
                                eprintln!("MathBank: 当日自动备份未完成，稍后重试。");
                            }
                            failures = (failures + 1).min(7);
                            wait =
                                (interval * (1 << (failures - 1))).min(Duration::from_secs(3600));
                            RETRY
                        }
                    };
                    runtime.backup.store(status, Ordering::Release);
                }
            })
            .inspect_err(|_| self.backup.store(STOPPED, Ordering::Release))?;
        Ok(BackupWorker {
            stop,
            worker: Some(worker),
            status: self.backup.clone(),
        })
    }

    pub(super) fn backup_running(&self) -> bool {
        self.backup.load(Ordering::Acquire) == RUNNING
    }

    pub(super) fn backup_status(&self) -> &'static str {
        match self.backup.load(Ordering::Acquire) {
            WAITING => "waiting",
            RUNNING => "running",
            READY => "ready",
            RETRY => "retry",
            _ => "stopped",
        }
    }
}

#[test]
fn timer_is_opt_in_shared_and_joins_before_unlock() {
    let lab = tempfile::tempdir().unwrap();
    let project = mathbank_storage::native_library::create(&lab.path().join("worker")).unwrap();
    let runtime = Runtime::open(project.clone()).unwrap();
    let root = project.state().join("automatic-backup-v4");
    assert_eq!(runtime.health()["checks"]["automatic_backup"], "stopped");
    assert!(!root.exists());
    let worker = runtime.start_worker(Duration::from_millis(15)).unwrap();
    assert!(runtime.clone().start_automatic_backups().is_err());
    let end = std::time::Instant::now() + Duration::from_secs(15);
    while runtime.backup_status() != "ready" && std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(runtime.backup_status(), "ready");
    let index = root.join("index.json");
    let receipt = files::read(&index, 1 << 20).unwrap();
    assert_eq!(
        runtime.library.automatic_backup().unwrap().unwrap()["reused_snapshot"],
        true
    );
    assert_eq!(receipt, files::read(&index, 1 << 20).unwrap());
    drop(worker);
    assert_eq!(runtime.backup_status(), "stopped");
    drop(runtime);
    mathbank_storage::RuntimeLock::acquire(&project).unwrap();
}
