use futures_core::Stream;
use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, Layout, ReadOrder,
};
use pi_result::{ClassifyErrorKind, ErrorKind};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

static NEXT_ID: AtomicU64 = AtomicU64::new(31000);
const TEST_TIMEOUT: Duration = Duration::from_secs(5);
type Chunk = Box<[u8]>;
type ChunkResult = pi_result::Result<Chunk>;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pi_append_log_namespace_identity_{}_{}",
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

#[derive(Default)]
struct Collector;
impl AppendLogVisitor for Collector {
    fn visit(&mut self, _: &[u8], _: pi_append_log::BlockVisitContext) -> pi_result::Result<bool> {
        Ok(false)
    }
}
struct StreamGate {
    between_chunks: AtomicBool,
    released: AtomicBool,
    stream_waker: Mutex<Option<Waker>>,
}
impl StreamGate {
    fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
        if let Some(waker) = self.stream_waker.lock().expect("lock stream waker").take() {
            waker.wake();
        }
    }
}
struct GatedChunkStream {
    first: Option<Chunk>,
    second: Option<Chunk>,
    gate: Arc<StreamGate>,
}
impl Stream for GatedChunkStream {
    type Item = ChunkResult;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(first) = self.first.take() {
            return Poll::Ready(Some(Ok(first)));
        }
        if !self.gate.released.load(Ordering::SeqCst) {
            self.gate.between_chunks.store(true, Ordering::SeqCst);
            *self.gate.stream_waker.lock().expect("lock stream waker") = Some(cx.waker().clone());
            return Poll::Pending;
        }
        Poll::Ready(self.second.take().map(Ok))
    }
}
struct ObservableWake {
    notified: tokio::sync::Notify,
}
impl Wake for ObservableWake {
    fn wake(self: Arc<Self>) {
        self.notified.notify_one();
    }
}
fn flip_ascii(path: &Path) -> PathBuf {
    PathBuf::from(
        path.to_string_lossy()
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else {
                    c
                }
            })
            .collect::<String>(),
    )
}
fn builder(root: PathBuf, layout: DefaultFileLayout) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(root, layout)
}
async fn build_log(
    root: PathBuf,
    layout: DefaultFileLayout,
) -> pi_append_log::file::FileAppendLog<DefaultFileLayout> {
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector;
    builder(root, layout)
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build")
        .storage
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn windows_case_aliases_share_operation_for_same_absolute_root() {
    let temp = TempDir::new();
    let a = temp.0.join("CaseAliasRoot");
    let b = flip_ascii(&a);
    let codec = DefaultBlockCodec::default();
    let first = Arc::new(build_log(a.clone(), DefaultFileLayout::new(a.clone())).await);
    let second = Arc::new(build_log(b.clone(), DefaultFileLayout::new(b.clone())).await);
    assert_eq!(
        fs::canonicalize(&a).expect("canonical A"),
        fs::canonicalize(&b).expect("canonical B")
    );
    let streamed = codec.encode(1, 0, b"streamed block").expect("encode");
    let ordinary = codec.encode(2, 0, b"ordinary block").expect("encode");
    let split = streamed.len() / 2;
    let gate = Arc::new(StreamGate {
        between_chunks: AtomicBool::new(false),
        released: AtomicBool::new(false),
        stream_waker: Mutex::new(None),
    });
    let stream = GatedChunkStream {
        first: Some(streamed[..split].to_vec().into_boxed_slice()),
        second: Some(streamed[split..].to_vec().into_boxed_slice()),
        gate: Arc::clone(&gate),
    };
    let log = Arc::clone(&first);
    let stream_future = async move {
        log.append_stream(stream, AppendOptions { durable: false })
            .await
    };
    tokio::pin!(stream_future);
    let wake = Arc::new(ObservableWake {
        notified: tokio::sync::Notify::new(),
    });
    let waker = Waker::from(Arc::clone(&wake));
    let mut cx = Context::from_waker(&waker);
    loop {
        match Future::poll(stream_future.as_mut(), &mut cx) {
            Poll::Pending if gate.between_chunks.load(Ordering::SeqCst) => break,
            Poll::Ready(r) => panic!("completed early: {r:?}"),
            Poll::Pending => {
                tokio::time::timeout(TEST_TIMEOUT, wake.notified.notified())
                    .await
                    .expect("stream stopped waking");
            }
        }
    }
    let log = Arc::clone(&second);
    let append_future = async move { log.append(ordinary, AppendOptions { durable: false }).await };
    tokio::pin!(append_future);
    assert!(
        tokio::time::timeout(Duration::from_millis(200), append_future.as_mut())
            .await
            .is_err(),
        "alias append completed while stream was pending"
    );
    gate.release();
    tokio::time::timeout(TEST_TIMEOUT, stream_future.as_mut())
        .await
        .expect("stream timeout")
        .expect("stream failed");
    tokio::time::timeout(TEST_TIMEOUT, append_future.as_mut())
        .await
        .expect("append timeout")
        .expect("append failed");
}

#[tokio::test]
async fn relative_root_is_rejected_as_invalid_input() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(format!(
        "pi_append_log_relative_{}_{}",
        std::process::id(),
        id
    ));
    let _cleanup = Cleanup(root.clone());
    assert!(!root.exists());
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector;
    let error = builder(root.clone(), DefaultFileLayout::new(root.clone()))
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await;
    let error_result = error;
    let error = match error_result {
        Ok(_) => panic!("relative root accepted"),
        Err(error) => error,
    };
    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidInput);
    assert!(!root.exists());
}
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone)]
struct EscapingLayout {
    segment: PathBuf,
    archive: PathBuf,
}

impl Layout for EscapingLayout {
    type StructureId = u64;
    type Name = PathBuf;

    fn segment_name(&self, id: &u64) -> PathBuf {
        self.segment.join(format!("{id:08}"))
    }

    fn archive_name(&self, id: &u64) -> PathBuf {
        self.archive.join(format!("{id:08}.archive"))
    }

    fn parse_segment_name(&self, _: &PathBuf) -> Option<u64> {
        None
    }

    fn parse_archive_name(&self, _: &PathBuf) -> Option<u64> {
        None
    }
}

#[derive(Clone, Copy)]
enum EscapedName {
    Segment,
    Archive,
}

async fn assert_single_layout_escape_is_rejected(escaped: EscapedName) {
    let temp = TempDir::new();
    let root = temp.0.join("root");
    let outside = temp.0.join("outside");
    let escaped_path = outside.clone();
    let layout = match escaped {
        EscapedName::Segment => EscapingLayout {
            segment: escaped_path,
            archive: root.clone(),
        },
        EscapedName::Archive => EscapingLayout {
            segment: root.clone(),
            archive: escaped_path,
        },
    };
    assert!(!root.exists());
    assert!(!outside.exists());
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector;
    let error_result = FileAppendLogBuilder::new(root.clone(), layout)
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await;
    let error = match error_result {
        Ok(_) => panic!("layout path escaped root"),
        Err(error) => error,
    };
    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidInput);
    assert!(!root.exists(), "root was created before validation");
    assert!(
        !outside.exists(),
        "outside target was created before validation"
    );
}

#[tokio::test]
async fn segment_layout_path_outside_root_is_rejected() {
    assert_single_layout_escape_is_rejected(EscapedName::Segment).await;
}

#[tokio::test]
async fn archive_layout_path_outside_root_is_rejected() {
    assert_single_layout_escape_is_rejected(EscapedName::Archive).await;
}
