use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use futures_core::Stream;
use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, ReadOrder};

static NEXT_ID: AtomicU64 = AtomicU64::new(12000);
const TEST_TIMEOUT: Duration = Duration::from_secs(5);
type Chunk = Box<[u8]>;
type ChunkResult = pi_result::Result<Chunk>;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pi_append_log_multi_instance_{}_{}",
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
struct Collector {
    blocks: Vec<Vec<u8>>,
}

impl AppendLogVisitor for Collector {
    fn visit(
        &mut self,
        block: &[u8],
        _context: pi_append_log::BlockVisitContext,
    ) -> pi_result::Result<bool> {
        self.blocks.push(block.to_vec());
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

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(first) = self.first.take() {
            return Poll::Ready(Some(Ok(first)));
        }
        if !self.gate.released.load(Ordering::SeqCst) {
            self.gate.between_chunks.store(true, Ordering::SeqCst);
            *self.gate.stream_waker.lock().expect("lock stream waker") =
                Some(context.waker().clone());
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

fn builder(path: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(path.clone(), DefaultFileLayout::new(path))
}

async fn build_log(path: PathBuf) -> pi_append_log::file::FileAppendLog<DefaultFileLayout> {
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    builder(path)
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build")
        .storage
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_instance_append_cannot_interleave_first_instance_stream() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let first = Arc::new(build_log(temp.0.clone()).await);
    let second = Arc::new(build_log(temp.0.clone()).await);
    let streamed_block = codec
        .encode(1, 0, b"streamed block")
        .expect("encode streamed block");
    let ordinary_block = codec
        .encode(2, 0, b"ordinary block")
        .expect("encode ordinary block");
    let split = streamed_block.len() / 2;
    let gate = Arc::new(StreamGate {
        between_chunks: AtomicBool::new(false),
        released: AtomicBool::new(false),
        stream_waker: Mutex::new(None),
    });
    let stream = GatedChunkStream {
        first: Some(streamed_block[..split].to_vec().into_boxed_slice()),
        second: Some(streamed_block[split..].to_vec().into_boxed_slice()),
        gate: Arc::clone(&gate),
    };
    let stream_log = Arc::clone(&first);
    let stream_future = async move {
        stream_log
            .append_stream(stream, AppendOptions { durable: false })
            .await
    };
    tokio::pin!(stream_future);
    let wake = Arc::new(ObservableWake {
        notified: tokio::sync::Notify::new(),
    });
    let waker = Waker::from(Arc::clone(&wake));
    let mut context = Context::from_waker(&waker);
    loop {
        match Future::poll(stream_future.as_mut(), &mut context) {
            Poll::Pending if gate.between_chunks.load(Ordering::SeqCst) => break,
            Poll::Ready(result) => panic!("append_stream completed early: {result:?}"),
            Poll::Pending => tokio::time::timeout(TEST_TIMEOUT, wake.notified.notified())
                .await
                .expect("stream stopped waking"),
        }
    }
    let append_log = Arc::clone(&second);
    let ordinary_input = ordinary_block.clone();
    let append_future = async move {
        append_log
            .append(ordinary_input, AppendOptions { durable: false })
            .await
    };
    tokio::pin!(append_future);
    assert!(
        tokio::time::timeout(Duration::from_millis(200), append_future.as_mut())
            .await
            .is_err(),
        "second-instance append completed while the first stream was between chunks"
    );
    gate.release();
    tokio::time::timeout(TEST_TIMEOUT, stream_future.as_mut())
        .await
        .expect("stream timeout")
        .expect("stream append failed");
    tokio::time::timeout(TEST_TIMEOUT, append_future.as_mut())
        .await
        .expect("append timeout")
        .expect("ordinary append failed");
    drop(stream_future);
    drop(append_future);
    drop(first);
    drop(second);
    let mut visitor = Collector::default();
    builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("restart");
    assert_eq!(visitor.blocks, vec![streamed_block, ordinary_block]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_instance_rotate_cannot_interleave_first_instance_stream() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let first = Arc::new(build_log(temp.0.clone()).await);
    let second = Arc::new(build_log(temp.0.clone()).await);
    let streamed_block = codec
        .encode(1, 0, b"streamed block")
        .expect("encode streamed block");
    let split = streamed_block.len() / 2;
    let gate = Arc::new(StreamGate {
        between_chunks: AtomicBool::new(false),
        released: AtomicBool::new(false),
        stream_waker: Mutex::new(None),
    });
    let stream = GatedChunkStream {
        first: Some(streamed_block[..split].to_vec().into_boxed_slice()),
        second: Some(streamed_block[split..].to_vec().into_boxed_slice()),
        gate: Arc::clone(&gate),
    };
    let stream_log = Arc::clone(&first);
    let stream_future = async move {
        stream_log
            .append_stream(stream, AppendOptions { durable: false })
            .await
    };
    tokio::pin!(stream_future);
    let wake = Arc::new(ObservableWake {
        notified: tokio::sync::Notify::new(),
    });
    let waker = Waker::from(Arc::clone(&wake));
    let mut context = Context::from_waker(&waker);
    loop {
        match Future::poll(stream_future.as_mut(), &mut context) {
            Poll::Pending if gate.between_chunks.load(Ordering::SeqCst) => break,
            Poll::Ready(result) => panic!("append_stream completed early: {result:?}"),
            Poll::Pending => tokio::time::timeout(TEST_TIMEOUT, wake.notified.notified())
                .await
                .expect("stream stopped waking"),
        }
    }
    let rotate_log = Arc::clone(&second);
    let rotate_future = async move { rotate_log.rotate().await };
    tokio::pin!(rotate_future);
    assert!(
        tokio::time::timeout(Duration::from_millis(200), rotate_future.as_mut())
            .await
            .is_err(),
        "second-instance rotate completed while the first stream was between chunks"
    );
    gate.release();
    tokio::time::timeout(TEST_TIMEOUT, stream_future.as_mut())
        .await
        .expect("stream timeout")
        .expect("stream append failed");
    let closed = tokio::time::timeout(TEST_TIMEOUT, rotate_future.as_mut())
        .await
        .expect("rotate timeout")
        .expect("rotate failed")
        .expect("closed structure");
    drop(stream_future);
    drop(rotate_future);
    drop(first);
    drop(second);
    assert!(temp.0.join("00000001").exists());
    assert_eq!(
        fs::metadata(temp.0.join("00000002"))
            .expect("new active")
            .len(),
        0
    );
    let mut visitor = Collector::default();
    let restarted = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("restart");
    assert_eq!(visitor.blocks, vec![streamed_block]);
    assert_eq!(restarted.recovered_closed.len(), 1);
    let _ = closed;
}

#[tokio::test]
async fn normal_rotate_keeps_second_instance_usable() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let first = build_log(temp.0.clone()).await;
    let second = build_log(temp.0.clone()).await;
    let first_block = codec
        .encode(1, 0, b"first complete block")
        .expect("encode first block");
    first
        .append(first_block, AppendOptions::default())
        .await
        .expect("first append");
    first
        .rotate()
        .await
        .expect("rotate")
        .expect("non-empty closed structure");

    let second_block = codec
        .encode(2, 0, b"second complete block")
        .expect("encode second block");
    second
        .append(second_block, AppendOptions::default())
        .await
        .expect("second instance append after first instance rotation");

    let first_followup = codec
        .encode(3, 0, b"first followup block")
        .expect("encode first followup block");
    first
        .append(first_followup, AppendOptions::default())
        .await
        .expect("first instance remains usable after second instance append");
    let second_followup = codec
        .encode(4, 0, b"second followup block")
        .expect("encode second followup block");
    second
        .append(second_followup, AppendOptions::default())
        .await
        .expect("second instance remains usable after followup append");
}
