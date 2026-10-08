use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::DefaultBlockCodec;
use pi_append_log::{AppendLogBuilder, AppendLogVisitor, Layout, ReadOrder};
use pi_result::{ClassifyErrorKind, ErrorKind};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(31000);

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
    fn visit(
        &mut self,
        _: &[u8],
        _: pi_append_log::BlockVisitContext<'_>,
    ) -> pi_result::Result<bool> {
        Ok(false)
    }
}

fn builder(root: PathBuf, layout: DefaultFileLayout) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(root, layout)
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
