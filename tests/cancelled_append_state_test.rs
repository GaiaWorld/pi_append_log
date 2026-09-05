use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendOptions, ReadOrder};
use pi_async_fs::{BufferFailure, DetachableWriteBuffer};
use pi_result::{ClassifyErrorKind, ErrorKind, RawResult};

static NEXT_ID: AtomicU64 = AtomicU64::new(12_000);
const TEST_TIMEOUT: Duration = Duration::from_secs(5);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pi_append_log_cancelled_append_{}_{}",
            std::process::id(),
            id
        ));
        fs::create_dir(&path).expect("create temporary directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ControlledState {
    released: bool,
    started: Option<tokio::sync::oneshot::Sender<()>>,
}

struct ControlledAccess {
    state: Mutex<ControlledState>,
    released: Condvar,
    dropped: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

impl ControlledAccess {
    fn release(&self) {
        let mut state = self.state.lock().expect("lock controlled state");
        state.released = true;
        self.released.notify_all();
    }
}

struct ControlledBuffer {
    bytes: Vec<u8>,
    access: Arc<ControlledAccess>,
}

impl AsRef<[u8]> for ControlledBuffer {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

struct ControlledDetached {
    bytes: Vec<u8>,
    access: Arc<ControlledAccess>,
}

impl AsRef<[u8]> for ControlledDetached {
    fn as_ref(&self) -> &[u8] {
        let mut state = self.access.state.lock().expect("lock controlled state");
        if let Some(started) = state.started.take() {
            let _ = started.send(());
        }
        while !state.released {
            state = self
                .access
                .released
                .wait(state)
                .expect("wait for controlled release");
        }
        &self.bytes
    }
}

impl Drop for ControlledDetached {
    fn drop(&mut self) {
        if let Some(dropped) = self.access.dropped.lock().expect("lock drop signal").take() {
            let _ = dropped.send(());
        }
    }
}

impl DetachableWriteBuffer for ControlledBuffer {
    type Detached = ControlledDetached;
    type Recovery = Arc<ControlledAccess>;

    fn try_detach(self) -> RawResult<(Self::Detached, Self::Recovery), BufferFailure<Self>> {
        let recovery = Arc::clone(&self.access);
        Ok((
            ControlledDetached {
                bytes: self.bytes,
                access: self.access,
            },
            recovery,
        ))
    }

    fn recover_from_detached(detached: Self::Detached, recovery: Self::Recovery) -> Self {
        let bytes = detached.bytes.clone();
        drop(detached);
        Self {
            bytes,
            access: recovery,
        }
    }
}

fn builder(path: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(path.clone(), DefaultFileLayout::new(path))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_append_after_backend_access_invalidates_instance() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = pi_append_log_test_visitor::Collector;
    let log = Arc::new(
        builder(temp.0.clone())
            .build(&codec, ReadOrder::Forward, &mut visitor)
            .await
            .expect("build")
            .storage,
    );
    let block = codec
        .encode(1, 0, b"cancelled ordinary append")
        .expect("encode controlled block");
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    let access = Arc::new(ControlledAccess {
        state: Mutex::new(ControlledState {
            released: false,
            started: Some(started_tx),
        }),
        released: Condvar::new(),
        dropped: Mutex::new(Some(dropped_tx)),
    });
    let controlled = ControlledBuffer {
        bytes: block,
        access: Arc::clone(&access),
    };

    let append_log = Arc::clone(&log);
    let append_task = tokio::spawn(async move {
        append_log
            .append(controlled, AppendOptions { durable: false })
            .await
    });
    tokio::time::timeout(TEST_TIMEOUT, started_rx)
        .await
        .expect("pi_async_fs never accessed the detached buffer")
        .expect("detached buffer dropped before backend access");

    append_task.abort();
    let join_error = append_task
        .await
        .expect_err("aborted append task must report cancellation");
    assert!(join_error.is_cancelled());

    access.release();
    tokio::time::timeout(TEST_TIMEOUT, dropped_rx)
        .await
        .expect("background append did not drain after release")
        .expect("controlled detached drop signal was lost");

    let followup_block = codec
        .encode(2, 0, b"must not follow a cancelled append")
        .expect("encode followup block");
    let followup = log
        .append(followup_block, AppendOptions { durable: false })
        .await;
    let error = followup.expect_err("cancelled append must invalidate the instance");
    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidState);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_append_after_backend_access_invalidates_shared_namespace() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut first_visitor = pi_append_log_test_visitor::Collector;
    let first = Arc::new(
        builder(temp.0.clone())
            .build(&codec, ReadOrder::Forward, &mut first_visitor)
            .await
            .expect("build first instance")
            .storage,
    );
    let mut second_visitor = pi_append_log_test_visitor::Collector;
    let second = Arc::new(
        builder(temp.0.clone())
            .build(&codec, ReadOrder::Forward, &mut second_visitor)
            .await
            .expect("build second instance")
            .storage,
    );
    let controlled_block = codec
        .encode(1, 0, b"cancelled cross-instance append")
        .expect("encode controlled block");
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    let access = Arc::new(ControlledAccess {
        state: Mutex::new(ControlledState {
            released: false,
            started: Some(started_tx),
        }),
        released: Condvar::new(),
        dropped: Mutex::new(Some(dropped_tx)),
    });
    let controlled = ControlledBuffer {
        bytes: controlled_block,
        access: Arc::clone(&access),
    };

    let first_log = Arc::clone(&first);
    let first_task = tokio::spawn(async move {
        first_log
            .append(controlled, AppendOptions { durable: false })
            .await
    });
    tokio::time::timeout(TEST_TIMEOUT, started_rx)
        .await
        .expect("pi_async_fs never accessed the detached buffer")
        .expect("detached buffer dropped before backend access");

    first_task.abort();
    let join_error = first_task
        .await
        .expect_err("aborted append task must report cancellation");
    assert!(join_error.is_cancelled());

    let second_block = codec
        .encode(2, 0, b"must reject after another instance is cancelled")
        .expect("encode second-instance block");
    let (started_call_tx, started_call_rx) = tokio::sync::oneshot::channel();
    let second_log = Arc::clone(&second);
    let second_task = tokio::spawn(async move {
        let _ = started_call_tx.send(());
        second_log
            .append(second_block, AppendOptions { durable: false })
            .await
    });
    started_call_rx
        .await
        .expect("second-instance append task never entered the call");

    access.release();
    tokio::time::timeout(TEST_TIMEOUT, dropped_rx)
        .await
        .expect("background append did not drain after release")
        .expect("controlled detached drop signal was lost");

    let second_result = tokio::time::timeout(TEST_TIMEOUT, second_task)
        .await
        .expect("second-instance append did not finish")
        .expect("second-instance append task panicked");
    let error = second_result
        .expect_err("cancelled append must invalidate every instance sharing the namespace");
    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidState);
}

mod pi_append_log_test_visitor {
    pub struct Collector;

    impl pi_append_log::AppendLogVisitor for Collector {
        fn visit(
            &mut self,
            _block: &[u8],
            _context: pi_append_log::BlockVisitContext,
        ) -> pi_result::Result<bool> {
            Ok(false)
        }
    }
}
