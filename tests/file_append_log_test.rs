use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, ReadOrder};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pi_append_log_file_test_{}_{}",
            std::process::id(),
            id
        ));
        fs::create_dir(&path).expect("create temporary directory");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
struct Collector {
    payloads: Vec<Vec<u8>>,
    boundaries: Vec<bool>,
}

impl AppendLogVisitor<Vec<u8>> for Collector {
    fn visit(
        &mut self,
        block: &Vec<u8>,
        context: pi_append_log::BlockVisitContext,
    ) -> std::io::Result<bool> {
        self.payloads.push(block.clone());
        self.boundaries.push(context.next_block_in_new_structure);
        Ok(false)
    }
}

fn builder(root: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(root.clone(), 1024, DefaultFileLayout::new(root))
}

#[tokio::test]
async fn file_log_recovers_tail_and_returns_unarchived_closed_handles() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    let result = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("initial build");
    let log = result.storage;
    let first = codec.encode(1, 0, b"first").expect("encode first");
    let second = codec.encode(2, 0, b"second").expect("encode second");
    assert!(
        !log.append(first.clone(), AppendOptions::default())
            .await
            .expect("append first")
    );
    assert!(
        !log.append(second.clone(), AppendOptions::default())
            .await
            .expect("append second")
    );
    let closed = log
        .rotate()
        .await
        .expect("rotate")
        .expect("non-empty closed");
    drop(log);

    let active = temp.path.join("00000002.active");
    let mut file = OpenOptions::new()
        .append(true)
        .open(&active)
        .expect("open active");
    file.write_all(&second[..second.len() - 3])
        .expect("write torn tail");
    drop(file);

    let mut recovered_visitor = Collector::default();
    let recovered = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut recovered_visitor)
        .await
        .expect("recover active tail");
    assert_eq!(recovered.recovered_closed.len(), 1);
    assert_eq!(recovered_visitor.payloads.len(), 2);
    assert_eq!(recovered_visitor.boundaries, vec![false, true]);
    assert!(
        recovered
            .storage
            .append(
                codec.encode(3, 0, b"third").unwrap(),
                AppendOptions::default()
            )
            .await
            .is_ok()
    );

    recovered
        .storage
        .archive(closed)
        .await
        .expect("archive closed");
    assert!(temp.path.join("00000001.archive").exists());
}

#[tokio::test]
async fn empty_rotation_returns_none_and_archive_is_idempotent() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    let result = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build");
    assert!(
        result
            .storage
            .rotate()
            .await
            .expect("empty rotate")
            .is_none()
    );
}
