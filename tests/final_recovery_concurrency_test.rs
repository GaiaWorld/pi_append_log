use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendOptions, ReadOrder};

static NEXT_ID: AtomicU64 = AtomicU64::new(3000);

struct TempDir(PathBuf);

impl TempDir {
    // 为最终恢复和并发测试创建独立临时目录。
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("pi_append_log_final_{}_{}", std::process::id(), id));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    // 清理测试目录，避免遗留 active、closed 或 archive 文件。
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Visitor {
    // 只统计回调次数，用于验证 archive 忽略和恢复失败场景。
    blocks: usize,
}

impl pi_append_log::AppendLogVisitor for Visitor {
    fn visit(
        &mut self,
        _block: &[u8],
        _context: pi_append_log::BlockVisitContext<'_>,
    ) -> pi_result::Result<bool> {
        self.blocks += 1;
        Ok(false)
    }
}

fn builder(path: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(path.clone(), DefaultFileLayout::new(path))
}

#[tokio::test]
// 验证 closed 文件发生尾部损坏时，Builder 不进行静默截断，而是返回 InvalidData。
async fn closed_corruption_is_not_silently_repaired() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Visitor::default();
    let result = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .unwrap();
    result
        .storage
        .append(
            codec.encode(1, 0, b"closed").unwrap(),
            AppendOptions::default(),
        )
        .await
        .unwrap();
    result.storage.rotate().await.unwrap();
    drop(result.storage);
    let closed = temp.0.join("00000001");
    let mut file = OpenOptions::new().append(true).open(closed).unwrap();
    file.write_all(b"torn").unwrap();
    drop(file);

    let mut recovery_visitor = Visitor::default();
    let error = match builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut recovery_visitor)
        .await
    {
        Ok(_) => panic!("closed corruption must fail recovery"),
        Err(error) => error,
    };
    assert_eq!(
        pi_result::ClassifyErrorKind::classify_error_kind(&error),
        pi_result::ErrorKind::Corrupted
    );
}

#[tokio::test]
// 验证 archive 文件在重启恢复时被忽略，不再向 Visitor 交付已归档 block。
async fn archive_files_are_ignored_after_restart() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Visitor::default();
    let result = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .unwrap();
    result
        .storage
        .append(
            codec.encode(1, 0, b"archived").unwrap(),
            AppendOptions::default(),
        )
        .await
        .unwrap();
    let closed = result.storage.rotate().await.unwrap().unwrap();
    result.storage.archive(closed, None, None).await.unwrap();
    drop(result.storage);

    let mut recovery_visitor = Visitor::default();
    let recovered = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut recovery_visitor)
        .await
        .unwrap();
    assert_eq!(recovery_visitor.blocks, 0);
    drop(recovered.storage);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
// 验证并发 rotate 由内部状态锁串行化，最终目录中始终只有一个 active 文件。
async fn concurrent_rotate_calls_do_not_create_duplicate_active_files() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Visitor::default();
    let result = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .unwrap();
    let log = Arc::new(result.storage);
    log.append(
        codec.encode(1, 0, b"one").unwrap(),
        AppendOptions::default(),
    )
    .await
    .unwrap();
    let first = Arc::clone(&log);
    let second = Arc::clone(&log);
    let (a, b) = tokio::join!(first.rotate(), second.rotate());
    assert!(a.is_ok());
    assert!(b.is_ok());
    let mut segment_names: Vec<String> = fs::read_dir(&temp.0)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_none())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    segment_names.sort();
    assert_eq!(segment_names, vec!["00000001", "00000002"]);
    assert!(segment_names.windows(2).all(|pair| pair[0] != pair[1]));
    assert!(!temp.0.join("00000001.active").exists());
    assert!(!temp.0.join("00000001.closed").exists());
    assert!(!temp.0.join("00000002.active").exists());
    assert!(!temp.0.join("00000002.closed").exists());
}
