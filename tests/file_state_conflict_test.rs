use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pi_append_log::file::{DefaultFileLayout, FileAppendLog, FileAppendLogBuilder, FileClosed};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{AppendLog, AppendLogBuilder, AppendOptions, ReadOrder};
use pi_result::{ClassifyErrorKind, ErrorKind};

static NEXT_ID: AtomicU64 = AtomicU64::new(4000);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pi_append_log_file_state_conflict_{}_{}",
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

fn builder(path: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(path.clone(), DefaultFileLayout::new(path))
}

async fn divergent_closed_and_archive_state() -> (
    TempDir,
    FileAppendLog<DefaultFileLayout>,
    FileClosed,
    PathBuf,
    PathBuf,
    Vec<u8>,
) {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = pi_append_log_test_visitor::Collector;
    let log = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build")
        .storage;
    log.append(
        codec
            .encode(1, 0, b"conflicting state")
            .expect("encode block"),
        AppendOptions::default(),
    )
    .await
    .expect("append before rotate");
    let closed = log
        .rotate()
        .await
        .expect("rotate")
        .expect("non-empty closed");
    let closed_path = temp.0.join("00000001");
    let archive_path = temp.0.join("00000001.archive");
    fs::copy(&closed_path, &archive_path).expect("copy closed to same-id archive");
    let original = fs::read(&closed_path).expect("read original closed bytes");
    (temp, log, closed, closed_path, archive_path, original)
}

struct PartialRotateFixture {
    _temp: TempDir,
    log: FileAppendLog<DefaultFileLayout>,
    closed_path: PathBuf,
    next_active_path: PathBuf,
    closed_before_followup: Vec<u8>,
    next_active_before_followup: Vec<u8>,
}

async fn partial_rotate_with_conflicting_next_active() -> PartialRotateFixture {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = pi_append_log_test_visitor::Collector;
    let log = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build")
        .storage;
    log.append(
        codec
            .encode(1, 0, b"block before partial rotate")
            .expect("encode initial block"),
        AppendOptions::default(),
    )
    .await
    .expect("append before partial rotate");

    let old_active_path = temp.0.join("00000001");
    let closed_path = temp.0.join("00000001");
    let next_active_path = temp.0.join("00000002");
    fs::write(&next_active_path, b"preexisting next active bytes")
        .expect("create conflicting next active after build");

    assert!(
        log.rotate().await.is_err(),
        "creating the next active over an existing file must fail"
    );
    assert!(
        closed_path.exists(),
        "old segment must remain after failed next create"
    );
    assert!(
        old_active_path.exists(),
        "rotate must not rename the old segment"
    );

    let closed_before_followup = fs::read(&closed_path).expect("read closed bytes");
    let next_active_before_followup =
        fs::read(&next_active_path).expect("read conflicting next active bytes");

    PartialRotateFixture {
        _temp: temp,
        log,
        closed_path,
        next_active_path,
        closed_before_followup,
        next_active_before_followup,
    }
}

#[tokio::test]
async fn rotate_partial_success_rejects_followup_append() {
    let fixture = partial_rotate_with_conflicting_next_active().await;
    let codec = DefaultBlockCodec::default();

    let error = fixture
        .log
        .append(
            codec
                .encode(2, 0, b"append after partial rotate")
                .expect("encode followup block"),
            AppendOptions::default(),
        )
        .await
        .expect_err("partially rotated instance must reject followup append");

    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidState);
}

#[tokio::test]
async fn rotate_partial_success_does_not_modify_closed_or_conflicting_next_active() {
    let fixture = partial_rotate_with_conflicting_next_active().await;
    let codec = DefaultBlockCodec::default();

    let _append_result = fixture
        .log
        .append(
            codec
                .encode(2, 0, b"append after partial rotate")
                .expect("encode followup block"),
            AppendOptions::default(),
        )
        .await;

    assert_eq!(
        fs::read(&fixture.closed_path).expect("read closed after rejected append"),
        fixture.closed_before_followup,
        "followup append modified the already closed structure"
    );
    assert_eq!(
        fs::read(&fixture.next_active_path).expect("read conflicting next active after append"),
        fixture.next_active_before_followup,
        "followup append modified the preexisting next active"
    );
}

#[tokio::test]
async fn build_treats_maximum_segment_as_active() {
    let temp = TempDir::new();
    fs::write(temp.0.join("00000001"), []).expect("create first segment");
    fs::write(temp.0.join("00000002"), []).expect("create second segment");
    let codec = DefaultBlockCodec::default();
    let mut visitor = pi_append_log_test_visitor::Collector;

    let result = builder(temp.0.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("maximum segment must be selected as active");
    assert_eq!(result.recovered_closed.len(), 1);
}
#[tokio::test]
async fn archive_rejects_divergent_closed_and_archive_state_as_conflict() {
    let (_temp, log, closed, _closed_path, _archive_path, _original) =
        divergent_closed_and_archive_state().await;

    let error = match log.archive(closed, None, None).await {
        Ok(()) => panic!("coexisting same-id closed and archive must be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.classify_error_kind(), ErrorKind::Conflict);
}

#[tokio::test]
async fn archive_conflict_preserves_both_structures() {
    let (_temp, log, closed, closed_path, archive_path, original) =
        divergent_closed_and_archive_state().await;

    let result = log.archive(closed, None, None).await;
    let closed_after = fs::read(&closed_path).expect("closed must remain after conflict");
    let archive_after = fs::read(&archive_path).expect("archive must remain after conflict");

    assert_eq!(closed_after, original, "closed bytes changed on conflict");
    assert_eq!(archive_after, original, "archive bytes changed on conflict");
    assert!(result.is_err(), "archive conflict must return an error");
    assert_eq!(
        result
            .expect_err("conflict error was asserted above")
            .classify_error_kind(),
        ErrorKind::Conflict
    );
}

mod pi_append_log_test_visitor {
    pub struct Collector;

    impl pi_append_log::AppendLogVisitor for Collector {
        fn visit(
            &mut self,
            _block: &[u8],
            _context: pi_append_log::BlockVisitContext<'_>,
        ) -> pi_result::Result<bool> {
            Ok(false)
        }
    }
}
