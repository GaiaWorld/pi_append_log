//! AL-03；公共契约 src/file.rs、src/storage.rs；不导入生产芯。
use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, BlockEncoder, BlockVisitContext,
    ClosedStructure, DefaultBlockCodec, Layout, ReadOrder,
};
use pi_result::{ClassifyErrorKind, ErrorKind, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "pi_al03_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn root(&self) -> PathBuf {
        self.0.join("log")
    }
    fn populated(&self) -> PathBuf {
        let root = self.root();
        fs::create_dir(&root).unwrap();
        root
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn builder(root: &Path) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(root, DefaultFileLayout::new(root))
}
fn block(seq: u64) -> Vec<u8> {
    DefaultBlockCodec::default()
        .encode(seq, 0, &[seq as u8; 4])
        .unwrap()
}
fn damaged(seq: u64) -> Vec<u8> {
    let mut b = block(seq);
    *b.last_mut().unwrap() ^= 1;
    b
}
fn orders() -> [ReadOrder; 2] {
    [ReadOrder::Forward, ReadOrder::Backward]
}
fn error_kind<T>(result: Result<T>, expected: ErrorKind) {
    match result {
        Ok(_) => panic!("expected {expected:?}, got success"),
        Err(e) => assert_eq!(e.classify_error_kind(), expected),
    }
}

pub async fn recovery_does_not_truncate_valid_tail_above_configured_limit() {
    let codec = DefaultBlockCodec::default();
    let capped = DefaultBlockCodec::new(4);
    let oversized = codec.encode(2, 0, b"larger").unwrap();
    let input = [block(1), oversized, b"torn tail".to_vec()].concat();
    for order in orders() {
        let sandbox = Sandbox::new();
        let root = sandbox.populated();
        let active = root.join("00000001");
        fs::write(&active, &input).unwrap();
        for mmap in [false, true] {
            let mut visitor = Visitor::default();
            let result = if mmap {
                // SAFETY: The sandbox is private and the visitor does not modify it.
                unsafe {
                    builder(&root)
                        .build_mmap(&capped, order, &mut visitor)
                        .await
                }
            } else {
                builder(&root).build(&capped, order, &mut visitor).await
            };
            assert!(result.is_err());
            assert!(visitor.records.is_empty());
            assert_eq!(fs::read(&active).unwrap(), input);
        }
    }
}

pub async fn mmap_recovers_large_blocks_and_repairs_tail_before_delivery() {
    use std::io::Write;

    struct MmapVisitor<'a> {
        active: &'a Path,
        valid_len: u64,
        records: Vec<(usize, bool, bool)>,
    }
    impl AppendLogVisitor for MmapVisitor<'_> {
        fn visit(&mut self, bytes: &[u8], ctx: BlockVisitContext<'_>) -> Result<bool> {
            assert_eq!(fs::metadata(self.active).unwrap().len(), self.valid_len);
            assert_eq!(ctx.structure_key, "00000001");
            self.records.push((
                bytes.len(),
                ctx.is_first_in_structure,
                ctx.is_last_in_structure,
            ));
            Ok(false)
        }
    }

    let codec = DefaultBlockCodec::default();
    let big = codec.encode(2, 0, &vec![0; 64 * 1024 * 1024 + 1]).unwrap();
    let small = block(1);
    let valid_len = (small.len() + big.len()) as u64;
    for order in orders() {
        let sandbox = Sandbox::new();
        let root = sandbox.populated();
        let active = root.join("00000001");
        let mut file = fs::File::create(&active).unwrap();
        file.write_all(&small).unwrap();
        file.write_all(&big).unwrap();
        file.write_all(b"torn tail").unwrap();
        drop(file);
        let mut visitor = MmapVisitor {
            active: &active,
            valid_len,
            records: Vec::new(),
        };
        // SAFETY: This test alone owns the sandbox; the visitor only reads metadata.
        let result =
            unsafe { builder(&root).build_mmap(&codec, order, &mut visitor).await }.unwrap();
        let mut expected = [(small.len(), true, false), (big.len(), false, true)];
        if order == ReadOrder::Backward {
            expected.reverse();
        }
        assert_eq!(visitor.records, expected);
        assert_eq!(
            result
                .storage
                .append(block(3), AppendOptions::default())
                .await
                .unwrap(),
            valid_len + block(3).len() as u64
        );
    }
}

pub async fn mmap_checks_corruption_and_repairs_active_after_visitor_stop() {
    let codec = DefaultBlockCodec::default();
    for (first, second) in [
        (vec![], [damaged(2), block(3), b"tail".to_vec()].concat()),
        (damaged(1), block(2)),
    ] {
        let sandbox = Sandbox::new();
        let root = sandbox.populated();
        let active = root.join("00000002");
        fs::write(root.join("00000001"), first).unwrap();
        fs::write(&active, &second).unwrap();
        let mut visitor = Visitor::default();
        // SAFETY: The sandbox is private and the visitor only copies its borrowed blocks.
        let result = unsafe {
            builder(&root)
                .build_mmap(&codec, ReadOrder::Forward, &mut visitor)
                .await
        };
        error_kind(result, ErrorKind::Corrupted);
        assert!(visitor.records.is_empty());
        assert_eq!(fs::read(&active).unwrap(), second);
    }

    let sandbox = Sandbox::new();
    let root = sandbox.populated();
    let active = root.join("00000003");
    fs::write(root.join("00000001"), block(1)).unwrap();
    fs::write(root.join("00000002"), damaged(2)).unwrap();
    fs::write(&active, b"torn tail").unwrap();
    let mut visitor = Visitor {
        stop: true,
        ..Default::default()
    };
    // SAFETY: The sandbox is private and no callback modifies it.
    let result = unsafe {
        builder(&root)
            .build_mmap(&codec, ReadOrder::Forward, &mut visitor)
            .await
    }
    .unwrap();
    assert_eq!(visitor.records.len(), 1);
    assert_eq!(fs::metadata(&active).unwrap().len(), 0);
    assert_eq!(result.recovered_closed.len(), 2);
}
#[derive(Default)]
struct Visitor {
    records: Vec<(Vec<u8>, String, bool, bool)>,
    stop: bool,
    fail: bool,
}
impl AppendLogVisitor for Visitor {
    fn visit(&mut self, bytes: &[u8], ctx: BlockVisitContext<'_>) -> Result<bool> {
        self.records.push((
            bytes.to_vec(),
            ctx.structure_key.to_owned(),
            ctx.is_first_in_structure,
            ctx.is_last_in_structure,
        ));
        if self.fail {
            Err(ErrorKind::PermissionDenied.into())
        } else {
            Ok(self.stop)
        }
    }
}

pub(super) async fn visit_empty_active() {
    #[derive(Default)]
    struct EmptyVisitor {
        events: Vec<String>,
        result: Option<Result<bool>>,
        stop_on_block: bool,
    }

    impl AppendLogVisitor for EmptyVisitor {
        fn visit(&mut self, bytes: &[u8], ctx: BlockVisitContext<'_>) -> Result<bool> {
            assert_eq!(bytes, block(1));
            self.events.push(format!("block:{}", ctx.structure_key));
            Ok(self.stop_on_block)
        }

        fn visit_empty_active(&mut self, structure_key: &str) -> Result<bool> {
            self.events.push(format!("empty:{structure_key}"));
            self.result.take().unwrap_or(Ok(false))
        }
    }

    let codec = DefaultBlockCodec::default();
    let sandbox = Sandbox::new();
    let root = sandbox.populated();
    let active = root.join("00000003");
    fs::write(root.join("00000001"), block(1)).unwrap();
    fs::write(root.join("00000002"), []).unwrap();
    for (order, expected) in [
        (ReadOrder::Backward, ["empty:00000003", "block:00000001"]),
        (ReadOrder::Forward, ["block:00000001", "empty:00000003"]),
    ] {
        fs::write(&active, &block(3)[..1]).unwrap();
        let mut visitor = EmptyVisitor::default();
        builder(&root)
            .build(&codec, order, &mut visitor)
            .await
            .unwrap();
        assert_eq!(visitor.events, expected);
        assert_eq!(fs::metadata(&active).unwrap().len(), 0);
    }

    fs::write(&active, &block(3)[..1]).unwrap();
    let mut visitor = EmptyVisitor {
        stop_on_block: true,
        ..Default::default()
    };
    builder(&root)
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .unwrap();
    assert_eq!(visitor.events, ["block:00000001"]);
    assert_eq!(fs::metadata(&active).unwrap().len(), 0);

    fs::write(root.join("00000001"), damaged(1)).unwrap();
    let mut visitor = EmptyVisitor {
        result: Some(Ok(true)),
        ..Default::default()
    };
    let built = builder(&root)
        .build(&codec, ReadOrder::Backward, &mut visitor)
        .await
        .unwrap();
    assert_eq!(visitor.events, ["empty:00000003"]);
    assert_eq!(built.recovered_closed.len(), 2);
    drop(built);

    let mut visitor = EmptyVisitor {
        result: Some(Err(ErrorKind::PermissionDenied.into())),
        ..Default::default()
    };
    error_kind(
        builder(&root)
            .build(&codec, ReadOrder::Backward, &mut visitor)
            .await,
        ErrorKind::PermissionDenied,
    );
    assert_eq!(visitor.events, ["empty:00000003"]);

    let mut visitor = EmptyVisitor::default();
    builder(&sandbox.0.join("new-log"))
        .build(&codec, ReadOrder::Backward, &mut visitor)
        .await
        .unwrap();
    assert_eq!(visitor.events, ["empty:00000001"]);
}
#[derive(Clone, Debug)]
enum Event {
    Validate(u64),
    Segment(u64),
    Archive(u64),
}
#[derive(Clone)]
struct ProbeLayout {
    root: PathBuf,
    events: Arc<Mutex<Vec<Event>>>,
    reject: Option<u64>,
    discovered: Option<u64>,
    bad: Option<(bool, PathBuf)>,
    bad_id: Option<u64>,
}
impl ProbeLayout {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            events: Arc::default(),
            reject: None,
            discovered: None,
            bad: None,
            bad_id: None,
        }
    }
    fn record(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }
    fn names_for(&self, id: u64) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, Event::Segment(n) | Event::Archive(n) if *n == id))
            .count()
    }
}
impl Layout for ProbeLayout {
    type StructureId = u64;
    type Name = PathBuf;
    fn validate_structure_id(&self, id: &u64) -> Result<()> {
        self.record(Event::Validate(*id));
        if self.reject == Some(*id) {
            Err(ErrorKind::ResourceExhausted.into())
        } else {
            Ok(())
        }
    }
    fn segment_name(&self, id: &u64) -> PathBuf {
        self.record(Event::Segment(*id));
        if self.bad_id.is_none_or(|bad_id| bad_id == *id) {
            if let Some((false, path)) = &self.bad {
                return path.clone();
            }
        }
        self.root.join(format!("seg-{id}"))
    }
    fn archive_name(&self, id: &u64) -> PathBuf {
        self.record(Event::Archive(*id));
        if self.bad_id.is_none_or(|bad_id| bad_id == *id) {
            if let Some((true, path)) = &self.bad {
                return path.clone();
            }
        }
        self.root.join(format!("arc-{id}"))
    }
    fn parse_segment_name(&self, name: &PathBuf) -> Option<u64> {
        if name == &self.root.join("seed") {
            return self.discovered;
        }
        if name.parent()? != self.root {
            return None;
        }
        name.file_name()?
            .to_str()?
            .strip_prefix("seg-")?
            .parse()
            .ok()
    }
    fn parse_archive_name(&self, name: &PathBuf) -> Option<u64> {
        if name.parent()? != self.root {
            return None;
        }
        name.file_name()?
            .to_str()?
            .strip_prefix("arc-")?
            .parse()
            .ok()
    }
}
fn assert_checked_before_names(layout: &ProbeLayout) {
    let events = layout.events.lock().unwrap();
    for (i, e) in events.iter().enumerate() {
        if let Event::Segment(id) | Event::Archive(id) = e {
            assert!(*id > 0 && *id <= i64::MAX as u64);
            assert!(
                events[..i]
                    .iter()
                    .any(|e| matches!(e, Event::Validate(n) if n == id)),
                "naming before validation: {events:?}"
            );
        }
    }
}
fn entries(root: &Path) -> Vec<PathBuf> {
    let mut names: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    names.sort();
    names
}

pub fn default_layout_accepts_exact_eight_digit_domain() {
    let s = Sandbox::new();
    let root = s.root();
    let layout = DefaultFileLayout::new(&root);
    for (id, name) in [(1, "00000001"), (42, "00000042"), (99_999_999, "99999999")] {
        layout
            .validate_structure_id(&id)
            .expect("legal eight-digit ID");
        assert_eq!(layout.segment_name(&id), root.join(name));
        assert_eq!(
            layout.archive_name(&id),
            root.join(format!("{name}.archive"))
        );
    }
    assert!(!root.exists());
}
pub fn default_layout_rejects_out_of_domain_ids() {
    let s = Sandbox::new();
    let root = s.root();
    let layout = DefaultFileLayout::new(&root);
    for id in [0, 100_000_000, i64::MAX as u64, u64::MAX] {
        error_kind(
            layout.validate_structure_id(&id),
            ErrorKind::ResourceExhausted,
        );
    }
    assert!(!root.exists());
}
pub async fn layout_rejection_precedes_names_and_io() {
    let s = Sandbox::new();
    let root = s.root();
    let mut layout = ProbeLayout::new(&root);
    layout.reject = Some(1);
    let result = FileAppendLogBuilder::new(&root, layout.clone())
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor::default(),
        )
        .await;
    error_kind(result, ErrorKind::ResourceExhausted);
    assert_eq!(layout.names_for(1), 0);
    assert!(!root.exists());
}
pub async fn backend_rejects_discovered_invalid_ids_before_naming() {
    for id in [0, i64::MAX as u64 + 1, u64::MAX] {
        let s = Sandbox::new();
        let root = s.populated();
        fs::write(root.join("seed"), block(1)).unwrap();
        let before = entries(&root);
        let mut layout = ProbeLayout::new(&root);
        layout.discovered = Some(id);
        let result = FileAppendLogBuilder::new(&root, layout.clone())
            .build(
                &DefaultBlockCodec::default(),
                ReadOrder::Forward,
                &mut Visitor::default(),
            )
            .await;
        error_kind(result, ErrorKind::ResourceExhausted);
        assert_eq!(layout.names_for(id), 0);
        assert!(
            !layout
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, Event::Validate(n) if *n == id))
        );
        assert_eq!(entries(&root), before);
        assert_eq!(fs::read(root.join("seed")).unwrap(), block(1));
    }
}
pub async fn discovered_layout_rejection_precedes_names() {
    let s = Sandbox::new();
    let root = s.populated();
    fs::write(root.join("seed"), block(1)).unwrap();
    let mut layout = ProbeLayout::new(&root);
    layout.discovered = Some(7);
    layout.reject = Some(7);
    error_kind(
        FileAppendLogBuilder::new(&root, layout.clone())
            .build(
                &DefaultBlockCodec::default(),
                ReadOrder::Forward,
                &mut Visitor::default(),
            )
            .await,
        ErrorKind::ResourceExhausted,
    );
    assert!(
        layout
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Validate(7)))
    );
    assert_eq!(layout.names_for(7), 0);
    assert_eq!(entries(&root), vec![root.join("seed")]);
    assert_eq!(fs::read(root.join("seed")).unwrap(), block(1));
}
pub async fn build_rejects_non_direct_or_illegal_layout_paths() {
    for archive in [false, true] {
        let s = Sandbox::new();
        let root = s.root();
        let mut paths = vec![
            PathBuf::from("relative"),
            root.clone(),
            root.join("sub/name"),
            root.join("../escape"),
            root.join("bad name"),
        ];
        if cfg!(windows) {
            paths.extend(
                ["bad:name", "bad*name", "CON", "trailing.", "trailing "].map(|n| root.join(n)),
            );
        }
        for path in paths {
            let mut layout = ProbeLayout::new(&root);
            layout.bad = Some((archive, path.clone()));
            let result = FileAppendLogBuilder::new(&root, layout)
                .build(
                    &DefaultBlockCodec::default(),
                    ReadOrder::Forward,
                    &mut Visitor::default(),
                )
                .await;
            error_kind(result, ErrorKind::InvalidInput);
            assert!(!root.exists(), "unexpected I/O for {path:?}");
        }
    }
}
pub async fn discovered_id_rejects_illegal_paths_after_layout_validation() {
    for order in orders() {
        for archive in [false, true] {
            let example_count = if cfg!(windows) { 10 } else { 5 };
            for example in 0..example_count {
                let s = Sandbox::new();
                let root = s.populated();
                let closed = root.join("seg-2");
                let active = root.join("seg-7");
                let active_bytes = [block(7), block(8)[..13].to_vec()].concat();
                fs::write(&closed, block(2)).unwrap();
                fs::write(&active, &active_bytes).unwrap();
                let sentinel = s.0.join("escape");
                fs::write(&sentinel, b"untouched outside root").unwrap();
                let before_root = entries(&root);
                let before_parent = entries(&s.0);
                let mut paths = vec![
                    PathBuf::from("relative"),
                    root.clone(),
                    root.join("sub/name"),
                    root.join("../escape"),
                    root.join("bad\0name"),
                ];
                if cfg!(windows) {
                    paths.extend(
                        ["bad:name", "bad*name", "CON", "trailing.", "trailing "]
                            .map(|n| root.join(n)),
                    );
                }
                let mut layout = ProbeLayout::new(&root);
                layout.bad = Some((archive, paths[example].clone()));
                layout.bad_id = Some(7);
                // ID 1 不受故障注入影响；其预检不能替代发现后 ID 7 的检查。
                assert_eq!(layout.segment_name(&1), root.join("seg-1"));
                assert_eq!(layout.archive_name(&1), root.join("arc-1"));
                layout.events.lock().unwrap().clear();
                let result = FileAppendLogBuilder::new(&root, layout.clone())
                    .build(
                        &DefaultBlockCodec::default(),
                        order,
                        &mut Visitor::default(),
                    )
                    .await;
                error_kind(result, ErrorKind::InvalidInput);
                assert!(
                    layout.names_for(7) > 0,
                    "must reach discovered ID path validation"
                );
                assert_checked_before_names(&layout);
                assert_eq!(entries(&root), before_root);
                assert_eq!(entries(&s.0), before_parent);
                assert_eq!(fs::read(&closed).unwrap(), block(2));
                assert_eq!(fs::read(&active).unwrap(), active_bytes);
                assert_eq!(fs::read(&sentinel).unwrap(), b"untouched outside root");
            }
        }
    }
}

pub async fn build_rejects_relative_root() {
    let root = PathBuf::from(format!(
        "al03_relative_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    assert!(!root.exists());
    let result = builder(&root)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor::default(),
        )
        .await;
    // 无论断言结果如何，清理非预期创建的相对目录。
    let created = root.exists();
    if created {
        fs::remove_dir_all(&root).unwrap();
    }
    error_kind(result, ErrorKind::InvalidInput);
    assert!(!created);
}
pub async fn empty_build_creates_appendable_first_segment() {
    let s = Sandbox::new();
    let root = s.root();
    let mut visitor = Visitor::default();
    let built = builder(&root)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut visitor,
        )
        .await
        .expect("empty build");
    assert!(visitor.records.is_empty());
    assert!(built.recovered_closed.is_empty());
    assert_eq!(fs::read(root.join("00000001")).unwrap(), Vec::<u8>::new());
    assert_eq!(
        built
            .storage
            .append(block(1), AppendOptions::default())
            .await
            .unwrap(),
        block(1).len() as u64
    );
    assert_eq!(fs::read(root.join("00000001")).unwrap(), block(1));
}
pub async fn default_max_id_build_remains_appendable() {
    let s = Sandbox::new();
    let root = s.populated();
    let active = root.join("99999999");
    fs::write(&active, []).unwrap();
    let built = builder(&root)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor::default(),
        )
        .await
        .expect("maximum ID build");
    built
        .storage
        .append(block(1), AppendOptions::default())
        .await
        .unwrap();
    assert_eq!(entries(&root), vec![active.clone()]);
    assert_eq!(fs::read(active).unwrap(), block(1));
}
pub async fn custom_wide_ids_and_positive_i64_limit_are_preserved() {
    for (closed, active) in [
        (100_000_001, 100_000_003),
        (i64::MAX as u64 - 2, i64::MAX as u64),
    ] {
        let s = Sandbox::new();
        let root = s.populated();
        let layout = ProbeLayout::new(&root);
        fs::write(root.join(format!("seg-{closed}")), block(1)).unwrap();
        fs::write(root.join(format!("seg-{active}")), block(2)).unwrap();
        let mut visitor = Visitor::default();
        let built = FileAppendLogBuilder::new(&root, layout.clone())
            .build(
                &DefaultBlockCodec::default(),
                ReadOrder::Forward,
                &mut visitor,
            )
            .await
            .expect("wide ID build");
        assert_eq!(
            visitor
                .records
                .iter()
                .map(|r| r.1.clone())
                .collect::<Vec<_>>(),
            vec![closed.to_string(), active.to_string()]
        );
        assert_eq!(built.recovered_closed.len(), 1);
        assert_eq!(
            built.recovered_closed[0].structure_key(),
            closed.to_string()
        );
        built
            .storage
            .append(block(3), AppendOptions::default())
            .await
            .unwrap();
        assert_eq!(
            fs::read(root.join(format!("seg-{active}"))).unwrap(),
            [block(2), block(3)].concat()
        );
        assert_checked_before_names(&layout);
    }
}
pub async fn recovery_orders_blocks_and_ignores_archives() {
    for order in orders() {
        let s = Sandbox::new();
        let root = s.populated();
        fs::write(root.join("00000001"), [block(1), block(2)].concat()).unwrap();
        fs::write(root.join("00000003"), [block(3), block(4)].concat()).unwrap();
        fs::write(root.join("99999999.archive"), b"corrupt archive").unwrap();
        let mut visitor = Visitor::default();
        let built = builder(&root)
            .build(&DefaultBlockCodec::default(), order, &mut visitor)
            .await
            .expect("gapped recovery");
        let mut expected = vec![
            (block(1), "00000001".into(), true, false),
            (block(2), "00000001".into(), false, true),
            (block(3), "00000003".into(), true, false),
            (block(4), "00000003".into(), false, true),
        ];
        if order == ReadOrder::Backward {
            expected.reverse();
        }
        assert_eq!(visitor.records, expected);
        assert_eq!(built.recovered_closed.len(), 1);
        assert_eq!(built.recovered_closed[0].structure_key(), "00000001");
        built
            .storage
            .append(block(5), AppendOptions::default())
            .await
            .unwrap();
        assert_eq!(
            fs::read(root.join("00000003")).unwrap(),
            [block(3), block(4), block(5)].concat()
        );
        assert_eq!(
            fs::read(root.join("99999999.archive")).unwrap(),
            b"corrupt archive"
        );
        assert_eq!(
            entries(&root),
            vec![
                root.join("00000001"),
                root.join("00000003"),
                root.join("99999999.archive")
            ]
        );
    }
}
fn tails() -> [Vec<u8>; 3] {
    [damaged(3), block(3)[..13].to_vec(), b"junk tail".to_vec()]
}
pub async fn active_tail_recovery_preserves_exact_valid_prefix() {
    for order in orders() {
        for tail in tails() {
            let s = Sandbox::new();
            let root = s.populated();
            let active = root.join("00000001");
            let prefix = [block(1), block(2)].concat();
            fs::write(&active, [prefix.clone(), tail].concat()).unwrap();
            let mut visitor = Visitor::default();
            let built = builder(&root)
                .build(&DefaultBlockCodec::default(), order, &mut visitor)
                .await
                .expect("recover trailing damage");
            let mut expected = vec![block(1), block(2)];
            if order == ReadOrder::Backward {
                expected.reverse();
            }
            assert_eq!(
                visitor
                    .records
                    .iter()
                    .map(|r| r.0.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(fs::read(&active).unwrap(), prefix);
            built
                .storage
                .append(block(5), AppendOptions::default())
                .await
                .unwrap();
            assert_eq!(fs::read(active).unwrap(), [prefix, block(5)].concat());
        }
    }
}
pub async fn active_without_complete_blocks_recovers_to_empty() {
    for order in orders() {
        for bytes in tails() {
            let s = Sandbox::new();
            let root = s.populated();
            let active = root.join("00000001");
            fs::write(&active, bytes).unwrap();
            let mut visitor = Visitor::default();
            let built = builder(&root)
                .build(&DefaultBlockCodec::default(), order, &mut visitor)
                .await
                .expect("discard wholly incomplete active");
            assert!(visitor.records.is_empty());
            assert_eq!(fs::metadata(&active).unwrap().len(), 0);
            built
                .storage
                .append(block(5), AppendOptions::default())
                .await
                .unwrap();
            assert_eq!(fs::read(active).unwrap(), block(5));
        }
    }
}
pub async fn closed_corruption_fails_without_repair() {
    for order in orders() {
        for tail in tails() {
            let s = Sandbox::new();
            let root = s.populated();
            let closed = root.join("00000001");
            let bytes = [block(1), tail].concat();
            fs::write(&closed, &bytes).unwrap();
            fs::write(root.join("00000003"), block(4)).unwrap();
            error_kind(
                builder(&root)
                    .build(
                        &DefaultBlockCodec::default(),
                        order,
                        &mut Visitor::default(),
                    )
                    .await,
                ErrorKind::Corrupted,
            );
            assert_eq!(fs::read(closed).unwrap(), bytes);
        }
    }
}
pub async fn active_retained_prefix_corruption_fails() {
    for order in orders() {
        for bytes in [
            [damaged(1), block(3)].concat(),
            [block(1), damaged(2), block(3)].concat(),
        ] {
            let s = Sandbox::new();
            let root = s.populated();
            fs::write(root.join("00000001"), bytes).unwrap();
            error_kind(
                builder(&root)
                    .build(
                        &DefaultBlockCodec::default(),
                        order,
                        &mut Visitor::default(),
                    )
                    .await,
                ErrorKind::Corrupted,
            );
        }
    }
}
pub async fn visitor_stop_still_repairs_unvisited_active_tail() {
    let s = Sandbox::new();
    let root = s.populated();
    let active = root.join("00000003");
    fs::write(root.join("00000001"), block(1)).unwrap();
    fs::write(&active, [block(2), block(3)[..13].to_vec()].concat()).unwrap();
    let mut visitor = Visitor {
        stop: true,
        ..Visitor::default()
    };
    let built = builder(&root)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut visitor,
        )
        .await
        .expect("recover active after stopping history");
    assert_eq!(visitor.records.len(), 1);
    assert_eq!(visitor.records[0].0, block(1));
    assert_eq!(fs::read(&active).unwrap(), block(2));
    assert_eq!(built.recovered_closed.len(), 1);
    assert_eq!(built.recovered_closed[0].structure_key(), "00000001");
    built
        .storage
        .append(block(4), AppendOptions::default())
        .await
        .unwrap();
    assert_eq!(fs::read(active).unwrap(), [block(2), block(4)].concat());
}
pub async fn visitor_stop_does_not_hide_active_corruption() {
    let s = Sandbox::new();
    let root = s.populated();
    fs::write(root.join("00000001"), block(1)).unwrap();
    fs::write(
        root.join("00000003"),
        [block(2), damaged(3), block(4)].concat(),
    )
    .unwrap();
    let mut visitor = Visitor {
        stop: true,
        ..Visitor::default()
    };
    error_kind(
        builder(&root)
            .build(
                &DefaultBlockCodec::default(),
                ReadOrder::Forward,
                &mut visitor,
            )
            .await,
        ErrorKind::Corrupted,
    );
}
pub async fn visitor_stop_skips_unread_closed_segments() {
    for (order, empty_active, first_seq, damaged_id) in [
        (ReadOrder::Forward, false, 1, 2),
        (ReadOrder::Backward, false, 3, 1),
        (ReadOrder::Backward, true, 2, 1),
    ] {
        let s = Sandbox::new();
        let root = s.populated();
        for id in [1, 2] {
            let source = if id == damaged_id {
                damaged(id)
            } else {
                block(id)
            };
            fs::write(root.join(format!("{id:08}")), source).unwrap();
        }
        let active_path = root.join("00000003");
        let active = if empty_active { Vec::new() } else { block(3) };
        fs::write(&active_path, &active).unwrap();
        let mut visitor = Visitor {
            stop: true,
            ..Visitor::default()
        };
        let built = builder(&root)
            .build(&DefaultBlockCodec::default(), order, &mut visitor)
            .await
            .expect("unread closed segments must not prevent recovery");
        assert_eq!(visitor.records.len(), 1);
        assert_eq!(visitor.records[0].0, block(first_seq));
        assert_eq!(
            built
                .recovered_closed
                .iter()
                .map(ClosedStructure::structure_key)
                .collect::<Vec<_>>(),
            ["00000001", "00000002"],
        );
        built
            .storage
            .append(block(4), AppendOptions::default())
            .await
            .unwrap();
        assert_eq!(fs::read(active_path).unwrap(), [active, block(4)].concat());
    }
}
pub async fn visitor_error_aborts_build_with_original_kind() {
    for order in orders() {
        let s = Sandbox::new();
        let root = s.populated();
        fs::write(root.join("00000001"), [block(1), block(2)].concat()).unwrap();
        let mut visitor = Visitor {
            fail: true,
            ..Visitor::default()
        };
        error_kind(
            builder(&root)
                .build(&DefaultBlockCodec::default(), order, &mut visitor)
                .await,
            ErrorKind::PermissionDenied,
        );
        assert_eq!(visitor.records.len(), 1);
    }
}
pub async fn rebuild_renews_owner_but_preserves_closed_key() {
    let s = Sandbox::new();
    let root = s.populated();
    fs::write(root.join("00000001"), block(1)).unwrap();
    fs::write(root.join("00000003"), block(2)).unwrap();
    let first = builder(&root)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor::default(),
        )
        .await
        .expect("first owner");
    let old = first.recovered_closed[0].clone();
    drop(first.storage);
    let second = builder(&root)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor::default(),
        )
        .await
        .expect("new owner");
    assert_eq!(second.recovered_closed.len(), 1);
    assert_ne!(old, second.recovered_closed[0]);
    assert_eq!(old.structure_key(), "00000001");
    assert_eq!(
        second.recovered_closed[0].structure_key(),
        old.structure_key()
    );
    second
        .storage
        .append(block(3), AppendOptions::default())
        .await
        .unwrap();
    assert_eq!(
        fs::read(root.join("00000003")).unwrap(),
        [block(2), block(3)].concat()
    );
}
