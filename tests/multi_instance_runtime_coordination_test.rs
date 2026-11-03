use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, ReadOrder};

static NEXT_ID: AtomicU64 = AtomicU64::new(12000);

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
        _: pi_append_log::BlockVisitContext<'_>,
    ) -> pi_result::Result<bool> {
        self.blocks.push(block.to_vec());
        Ok(false)
    }
}

fn builder(path: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(path.clone(), DefaultFileLayout::new(path))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_arc_owner_coordinates_concurrent_appends() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    let log = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build")
        .storage;
    let shared = Arc::new(log);
    let first = codec
        .encode(1, 0, b"first complete block")
        .expect("encode first");
    let second = codec
        .encode(2, 0, b"second complete block")
        .expect("encode second");
    let left = {
        let owner = Arc::clone(&shared);
        tokio::spawn(async move { owner.append(first, AppendOptions::default()).await })
    };
    let right = {
        let owner = Arc::clone(&shared);
        tokio::spawn(async move { owner.append(second, AppendOptions::default()).await })
    };
    left.await
        .expect("first task panicked")
        .expect("first append failed");
    right
        .await
        .expect("second task panicked")
        .expect("second append failed");
    drop(shared);

    let mut recovered = Collector::default();
    builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut recovered)
        .await
        .expect("restart");
    assert_eq!(recovered.blocks.len(), 2);
}

#[tokio::test]
async fn one_arc_owner_remains_usable_after_serial_rotate() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    let shared = Arc::new(
        builder(temp.0.clone())
            .build(&codec, ReadOrder::Forward, &mut visitor)
            .await
            .expect("build")
            .storage,
    );
    shared
        .append(
            codec.encode(1, 0, b"before rotate").expect("encode before"),
            AppendOptions::default(),
        )
        .await
        .expect("append before rotate");
    let closed = shared
        .rotate()
        .await
        .expect("rotate")
        .expect("closed segment");
    shared
        .append(
            codec.encode(2, 0, b"after rotate").expect("encode after"),
            AppendOptions::default(),
        )
        .await
        .expect("append after rotate");
    shared
        .archive(closed, None, None)
        .await
        .expect("archive own closed handle");
}
