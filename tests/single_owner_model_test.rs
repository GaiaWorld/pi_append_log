use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pi_append_log::file::{DefaultFileLayout, FileAppendLog, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, ReadOrder};
use pi_result::{ClassifyErrorKind, ErrorKind};

static NEXT_ID: AtomicU64 = AtomicU64::new(41000);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pi_append_log_single_owner_{}_{}",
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

fn builder(root: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(root.clone(), DefaultFileLayout::new(root))
}

async fn setup_new_owner_after_invalid_archive_attempt()
-> (TempDir, DefaultBlockCodec, FileAppendLog<DefaultFileLayout>) {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut first_visitor = Collector::default();
    let first = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut first_visitor)
        .await
        .expect("build first owner")
        .storage;
    let closed_block = codec
        .encode(1, 0, b"owned by first")
        .expect("encode closed block");
    first
        .append(closed_block, AppendOptions::default())
        .await
        .expect("append to first owner");
    let foreign_closed = first
        .rotate()
        .await
        .expect("rotate first owner")
        .expect("closed segment");
    drop(first);

    let mut second_visitor = Collector::default();
    let second = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut second_visitor)
        .await
        .expect("build second owner")
        .storage;
    let error = second
        .archive(foreign_closed, None, None)
        .await
        .expect_err("foreign closed handle accepted");
    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidInput);

    (temp, codec, second)
}

#[tokio::test]
async fn foreign_closed_handle_is_rejected_by_new_owner() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut first_visitor = Collector::default();
    let first = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut first_visitor)
        .await
        .expect("build first owner")
        .storage;
    let closed_block = codec
        .encode(1, 0, b"owned by first")
        .expect("encode closed block");
    first
        .append(closed_block, AppendOptions::default())
        .await
        .expect("append to first owner");
    let foreign_closed = first
        .rotate()
        .await
        .expect("rotate first owner")
        .expect("closed segment");
    drop(first);

    let mut second_visitor = Collector::default();
    let second = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut second_visitor)
        .await
        .expect("build second owner")
        .storage;

    let error = second
        .archive(foreign_closed, None, None)
        .await
        .expect_err("foreign closed handle accepted");

    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidInput);
}

#[tokio::test]
async fn new_owner_accepts_append_after_invalid_archive_attempt() {
    let (temp, codec, second) = setup_new_owner_after_invalid_archive_attempt().await;
    let own_block = codec
        .encode(2, 0, b"second active")
        .expect("encode second block");
    let expected_len = own_block.len() as u64;

    let actual_len = second
        .append(own_block.clone(), AppendOptions::default())
        .await
        .expect("second owner accepts append");

    assert_eq!(actual_len, expected_len);
    assert_eq!(
        fs::metadata(temp.0.join("00000002"))
            .expect("stat second active segment")
            .len(),
        expected_len
    );
    assert_eq!(
        fs::read(temp.0.join("00000002")).expect("read second active segment"),
        own_block
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_arc_owner_preserves_all_concurrent_appends() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    let log = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build owner")
        .storage;
    let shared = Arc::new(log);
    let mut tasks = Vec::new();
    let mut expected = Vec::new();
    for id in 0..8_u64 {
        let block = codec
            .encode(id + 1, 0, &vec![id as u8; 4096])
            .expect("encode complete block");
        expected.push(block.clone());
        let owner = Arc::clone(&shared);
        tasks.push(tokio::spawn(async move {
            owner.append(block, AppendOptions::default()).await
        }));
    }
    for task in tasks {
        task.await
            .expect("append task panicked")
            .expect("append failed");
    }
    drop(shared);

    let mut recovered_visitor = Collector::default();
    builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut recovered_visitor)
        .await
        .expect("recover owner");
    let mut recovered_blocks = recovered_visitor.blocks;
    let mut expected_blocks = expected;
    recovered_blocks.sort();
    expected_blocks.sort();
    assert_eq!(recovered_blocks, expected_blocks);
}
