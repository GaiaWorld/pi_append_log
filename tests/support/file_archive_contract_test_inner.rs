//! AL-05 contract 实现面：仅使用公共 API；文件用于观察结果和构造明确故障状态。
use pi_append_log::file::{DefaultFileLayout, FileAppendLog, FileAppendLogBuilder, FileClosed};
use pi_append_log::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, BlockEncoder, BlockVisitContext,
    ClosedStructure, DefaultBlockCodec, Layout, ReadOrder,
};
use pi_result::{ClassifyErrorKind, ErrorKind, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub async fn archive_propagates_custom_layout_unsupported_without_changes() {
    for (prefix, suffix) in [
        (Some(""), None),
        (None, Some("")),
        (Some(""), Some("")),
        (Some("checkpoint-"), None),
        (None, Some(".bak")),
    ] {
        let s = Sandbox::new();
        fs::write(s.0.join("seg-1"), block(1)).unwrap();
        fs::write(s.0.join("seg-2"), block(2)).unwrap();
        let mut r = recover(&s.0, Plain(s.0.clone())).await;
        let closed = r.recovered_closed.pop().expect("closed 1 from this owner");
        let before = snapshot(&s.0);
        let result = r.storage.archive(closed, prefix, suffix).await;
        // 先验证整个目录不变，再验证精确错误分类，避免以 is_err 隐藏错误替换。
        assert_eq!(snapshot(&s.0), before);
        error(result, ErrorKind::Unsupported);
    }
}

pub async fn archive_does_not_search_other_affix_targets() {
    for (prefix, group_name, other_name) in [
        (None, "00000001.archive", "checkpoint-00000001.archive"),
        (
            Some("checkpoint-"),
            "checkpoint-00000001.archive",
            "00000001.archive",
        ),
    ] {
        let (s, log, closed) = fixture().await;
        let source = s.0.join("00000001");
        let target = s.0.join(group_name);
        let other = s.0.join(other_name);
        // 串行故障状态夹具，不扩大为支持生产旁路并发修改的合同。
        fs::rename(&source, &other).unwrap();
        assert!(!source.exists());
        assert!(!target.exists());
        assert_eq!(fs::read(&other).unwrap(), block(1));
        let before = snapshot(&s.0);
        for _ in 0..2 {
            let result = log.archive(closed.clone(), prefix, None).await;
            assert_eq!(snapshot(&s.0), before);
            error(result, ErrorKind::NotFound);
        }
    }
}
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "pi_al05_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[derive(Default)]
struct Visitor(Vec<Vec<u8>>);
impl AppendLogVisitor for Visitor {
    fn visit(&mut self, b: &[u8], _: BlockVisitContext<'_>) -> Result<bool> {
        self.0.push(b.to_vec());
        Ok(false)
    }
}
fn block(n: u64) -> Vec<u8> {
    DefaultBlockCodec::default()
        .encode(n, 0, &[n as u8; 4])
        .unwrap()
}
fn snapshot(p: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v: Vec<_> = fs::read_dir(p)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let b = fs::read(&p).unwrap();
            (p, b)
        })
        .collect();
    v.sort();
    v
}
fn error<T>(r: Result<T>, k: ErrorKind) {
    match r {
        Err(e) => assert_eq!(e.classify_error_kind(), k),
        Ok(_) => panic!("expected {k:?}"),
    }
}
async fn recover<L: Layout<StructureId = u64, Name = PathBuf> + Clone>(
    root: &Path,
    layout: L,
) -> pi_append_log::BuildResult<FileAppendLog<L>> {
    FileAppendLogBuilder::new(root, layout)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor::default(),
        )
        .await
        .expect("AL-03 prerequisite")
}
async fn fixture() -> (Sandbox, FileAppendLog<DefaultFileLayout>, FileClosed) {
    let s = Sandbox::new();
    fs::write(s.0.join("00000001"), block(1)).unwrap();
    fs::write(s.0.join("00000002"), block(2)).unwrap();
    let mut r = recover(&s.0, DefaultFileLayout::new(&s.0)).await;
    let c = r.recovered_closed.pop().expect("closed 1");
    (s, r.storage, c)
}
fn affixes() -> Vec<(Option<&'static str>, Option<&'static str>, &'static str)> {
    vec![
        (None, None, "00000001.archive"),
        (Some("checkpoint-"), None, "checkpoint-00000001.archive"),
        (Some("raw"), Some("bak"), "raw00000001bak"),
    ]
}
pub fn default_affixes_are_literal() {
    let s = Sandbox::new();
    let l = DefaultFileLayout::new(&s.0);
    for (p, t, n) in affixes().into_iter().chain([
        (Some(""), None, "00000001.archive"),
        (None, Some(""), "00000001"),
        (Some(""), Some(""), "00000001"),
        (None, Some(".bak"), "00000001.bak"),
        (Some("checkpoint-"), Some(""), "checkpoint-00000001"),
    ]) {
        assert_eq!(
            l.archive_name_with_affixes(&1, p, t)
                .expect("literal affixes"),
            s.0.join(n)
        );
    }
    assert!(snapshot(&s.0).is_empty());
}
pub fn invalid_affixes_are_rejected() {
    let s = Sandbox::new();
    let l = DefaultFileLayout::new(&s.0);
    let mut bad = vec!["/", "a/b", "../", r"a\b", r"\", r"C:\", "\0"];
    if cfg!(windows) {
        bad.extend(["<", ">", ":", "\"", "|", "?", "*", "\u{1}"]);
    }
    for x in bad {
        for (p, t) in [(Some(x), None), (None, Some(x))] {
            error(
                l.archive_name_with_affixes(&1, p, t),
                ErrorKind::InvalidInput,
            );
        }
    }
    if cfg!(windows) {
        for x in [".", " "] {
            error(
                l.archive_name_with_affixes(&1, None, Some(x)),
                ErrorKind::InvalidInput,
            );
        }
    }
    assert!(snapshot(&s.0).is_empty());
}
pub fn standard_parser_does_not_accept_modified_names() {
    let s = Sandbox::new();
    let l = DefaultFileLayout::new(&s.0);
    assert_eq!(l.parse_archive_name(&s.0.join("00000001.archive")), Some(1));
    for n in ["checkpoint-00000001.archive", "00000001.bak", "00000001"] {
        assert_eq!(l.parse_archive_name(&s.0.join(n)), None);
    }
}
#[derive(Clone)]
struct Plain(PathBuf);
impl Layout for Plain {
    type StructureId = u64;
    type Name = PathBuf;
    fn segment_name(&self, id: &u64) -> PathBuf {
        self.0.join(format!("seg-{id}"))
    }
    fn archive_name(&self, id: &u64) -> PathBuf {
        self.0.join(format!("arc-{id}"))
    }
    fn parse_segment_name(&self, p: &PathBuf) -> Option<u64> {
        if p.parent()? != self.0 {
            return None;
        }
        p.file_name()?.to_str()?.strip_prefix("seg-")?.parse().ok()
    }
    fn parse_archive_name(&self, p: &PathBuf) -> Option<u64> {
        if p.parent()? != self.0 {
            return None;
        }
        p.file_name()?.to_str()?.strip_prefix("arc-")?.parse().ok()
    }
}
pub fn custom_layout_default_affixes_remain_compatible() {
    let s = Sandbox::new();
    let l = Plain(s.0.clone());
    let id = 100_000_001;
    assert_eq!(
        l.archive_name_with_affixes(&id, None, None).unwrap(),
        l.archive_name(&id)
    );
    for (p, t) in [
        (Some(""), None),
        (None, Some("")),
        (Some(""), Some("")),
        (Some("checkpoint-"), None),
        (None, Some(".bak")),
    ] {
        error(
            l.archive_name_with_affixes(&id, p, t),
            ErrorKind::Unsupported,
        );
    }
}
pub async fn source_only_is_renamed_and_same_parameters_retry() {
    for (p, t, n) in affixes() {
        let (s, log, c) = fixture().await;
        let retained = c.clone();
        for _ in 0..2 {
            log.archive(c.clone(), p, t)
                .await
                .expect("same-group archive");
        }
        assert_eq!(retained.structure_key(), "00000001");
        let mut expected = vec![(s.0.join(n), block(1)), (s.0.join("00000002"), block(2))];
        expected.sort();
        assert_eq!(snapshot(&s.0), expected);
    }
}
// 以下状态矩阵使用串行故障夹具，不承诺生产中支持旁路并发修改。
async fn matrix(source: bool, target: bool, expected: Option<ErrorKind>) {
    for (p, t, n) in affixes() {
        let (s, log, c) = fixture().await;
        if !source {
            fs::remove_file(s.0.join("00000001")).unwrap();
        }
        if target {
            fs::write(s.0.join(n), b"different target sentinel").unwrap();
        }
        let before = snapshot(&s.0);
        for _ in 0..2 {
            let r = log.archive(c.clone(), p, t).await;
            if let Some(k) = expected {
                error(r, k);
            } else {
                r.expect("target-only retry succeeds without comparing contents");
            }
            assert_eq!(snapshot(&s.0), before);
        }
    }
}
pub async fn coexisting_source_and_target_are_conflict() {
    matrix(true, true, Some(ErrorKind::Conflict)).await;
}
pub async fn missing_source_and_target_are_not_found() {
    matrix(false, false, Some(ErrorKind::NotFound)).await;
}
pub async fn target_only_succeeds_without_content_comparison() {
    matrix(false, true, None).await;
}
pub async fn same_path_is_noop_and_recovers_as_segment() {
    let (s, log, c) = fixture().await;
    let before = snapshot(&s.0);
    for _ in 0..2 {
        log.archive(c.clone(), Some(""), Some(""))
            .await
            .expect("same path no-op");
        assert_eq!(snapshot(&s.0), before);
    }
    drop(log);
    let mut v = Visitor::default();
    let r = FileAppendLogBuilder::new(&s.0, DefaultFileLayout::new(&s.0))
        .build(&DefaultBlockCodec::default(), ReadOrder::Forward, &mut v)
        .await
        .unwrap();
    assert_eq!(v.0, vec![block(1), block(2)]);
    assert_eq!(r.recovered_closed.len(), 1);
    assert_eq!(r.recovered_closed[0].structure_key(), c.structure_key());
    assert_ne!(r.recovered_closed[0], c);
    assert_eq!(snapshot(&s.0), before);
}
pub async fn same_path_missing_source_is_not_found() {
    let (s, log, c) = fixture().await;
    fs::remove_file(s.0.join("00000001")).unwrap();
    let before = snapshot(&s.0);
    for _ in 0..2 {
        error(
            log.archive(c.clone(), Some(""), Some("")).await,
            ErrorKind::NotFound,
        );
        assert_eq!(snapshot(&s.0), before);
    }
}
pub async fn recovered_handle_archives_with_new_owner() {
    let (s, log, old) = fixture().await;
    drop(log);
    let mut r = recover(&s.0, DefaultFileLayout::new(&s.0)).await;
    let c = r.recovered_closed.pop().unwrap();
    assert_eq!(c.structure_key(), old.structure_key());
    assert_ne!(c, old);
    for _ in 0..2 {
        r.storage
            .archive(c.clone(), Some("checkpoint-"), None)
            .await
            .unwrap();
    }
    assert_eq!(c.structure_key(), "00000001");
    drop(r);
    let mut v = Visitor::default();
    let r = FileAppendLogBuilder::new(&s.0, DefaultFileLayout::new(&s.0))
        .build(&DefaultBlockCodec::default(), ReadOrder::Forward, &mut v)
        .await
        .unwrap();
    assert!(r.recovered_closed.is_empty());
    assert_eq!(v.0, vec![block(2)]);
    assert_eq!(
        fs::read(s.0.join("checkpoint-00000001.archive")).unwrap(),
        block(1)
    );
}
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Validate(u64),
    Name(u64),
}
#[derive(Clone)]
struct Probe {
    plain: Plain,
    events: Arc<Mutex<Vec<Event>>>,
    reject: Arc<AtomicBool>,
    target: Option<PathBuf>,
}
impl Probe {
    fn new(root: &Path) -> Self {
        Self {
            plain: Plain(root.to_owned()),
            events: Arc::default(),
            reject: Arc::default(),
            target: None,
        }
    }
    fn record(&self, e: Event) {
        self.events.lock().unwrap().push(e);
    }
    fn clear(&self) {
        self.events.lock().unwrap().clear();
    }
}
impl Layout for Probe {
    type StructureId = u64;
    type Name = PathBuf;
    fn validate_structure_id(&self, id: &u64) -> Result<()> {
        self.record(Event::Validate(*id));
        if self.reject.load(Ordering::Relaxed) {
            Err(ErrorKind::ResourceExhausted.into())
        } else {
            Ok(())
        }
    }
    fn segment_name(&self, id: &u64) -> PathBuf {
        self.record(Event::Name(*id));
        self.plain.segment_name(id)
    }
    fn archive_name(&self, id: &u64) -> PathBuf {
        self.record(Event::Name(*id));
        self.plain.archive_name(id)
    }
    fn archive_name_with_affixes(
        &self,
        id: &u64,
        p: Option<&str>,
        t: Option<&str>,
    ) -> Result<PathBuf> {
        self.record(Event::Name(*id));
        if p.is_some() || t.is_some() {
            if let Some(target) = &self.target {
                return Ok(target.clone());
            }
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(self.plain.archive_name(id))
    }
    fn parse_segment_name(&self, p: &PathBuf) -> Option<u64> {
        self.plain.parse_segment_name(p)
    }
    fn parse_archive_name(&self, p: &PathBuf) -> Option<u64> {
        self.plain.parse_archive_name(p)
    }
}
async fn probe_fixture(s: &Sandbox, l: Probe, id: u64) -> (FileAppendLog<Probe>, FileClosed) {
    fs::write(s.0.join(format!("seg-{id}")), block(1)).unwrap();
    fs::write(s.0.join(format!("seg-{}", id + 1)), block(2)).unwrap();
    let mut r = recover(&s.0, l).await;
    (r.storage, r.recovered_closed.pop().unwrap())
}
pub async fn old_owner_handle_is_rejected_before_naming() {
    let s = Sandbox::new();
    let l = Probe::new(&s.0);
    let (old, c) = probe_fixture(&s, l.clone(), 1).await;
    drop(old);
    let r = recover(&s.0, l.clone()).await;
    l.clear();
    let before = snapshot(&s.0);
    assert!(
        r.storage.archive(c, None, None).await.is_err(),
        "old owner cannot authorize archive"
    );
    assert!(
        l.events
            .lock()
            .unwrap()
            .iter()
            .all(|e| !matches!(e, Event::Name(_)))
    );
    assert_eq!(snapshot(&s.0), before);
    let b = block(3);
    r.storage
        .append(b.clone(), AppendOptions::default())
        .await
        .unwrap();
    assert_eq!(fs::read(s.0.join("seg-2")).unwrap(), [block(2), b].concat());
}
pub async fn archive_identity_is_validated_before_any_naming() {
    let s = Sandbox::new();
    let l = Probe::new(&s.0);
    let id = 100_000_001;
    let (log, c) = probe_fixture(&s, l.clone(), id).await;
    l.clear();
    let keep = c.clone();
    log.archive(c, None, None).await.unwrap();
    let events = l.events.lock().unwrap().clone();
    assert!(
        events.contains(&Event::Name(id)),
        "archive must ask layout for names"
    );
    for (i, e) in events.iter().enumerate() {
        if let Event::Name(n) = e {
            assert!(
                events[..i].contains(&Event::Validate(*n)),
                "validation before every identity naming: {events:?}"
            );
        }
    }
    assert_eq!(keep.structure_key(), "100000001");
    assert_eq!(fs::read(s.0.join("arc-100000001")).unwrap(), block(1));
    assert!(!s.0.join("seg-100000001").exists());
    assert_eq!(fs::read(s.0.join("seg-100000002")).unwrap(), block(2));
}
pub async fn archive_revalidates_identity_and_propagates_rejection() {
    let s = Sandbox::new();
    let l = Probe::new(&s.0);
    let (log, c) = probe_fixture(&s, l.clone(), 1).await;
    l.reject.store(true, Ordering::Relaxed);
    l.clear();
    let before = snapshot(&s.0);
    error(
        log.archive(c, None, None).await,
        ErrorKind::ResourceExhausted,
    );
    let events = l.events.lock().unwrap().clone();
    assert!(events.contains(&Event::Validate(1)));
    assert!(!events.iter().any(|e| matches!(e, Event::Name(_))));
    assert_eq!(snapshot(&s.0), before);
}
pub async fn custom_affix_target_must_be_direct_child() {
    for kind in 0..4 {
        let s = Sandbox::new();
        let outside = Sandbox::new();
        let mut l = Probe::new(&s.0);
        l.target = Some(match kind {
            0 => PathBuf::from("relative-archive"),
            1 => s.0.clone(),
            2 => s.0.join("nested/target"),
            _ => outside.0.join("escaped"),
        });
        let (log, c) = probe_fixture(&s, l, 1).await;
        let before = snapshot(&s.0);
        error(
            log.archive(c, Some("checkpoint-"), None).await,
            ErrorKind::InvalidInput,
        );
        assert_eq!(snapshot(&s.0), before);
        assert!(snapshot(&outside.0).is_empty());
    }
}
pub async fn invalid_archive_affixes_preserve_owner_and_files() {
    for (p, t) in [
        (Some("../"), None),
        (None, Some("/target")),
        (Some(r"a\b"), None),
        (None, Some(r"\target")),
    ] {
        let (s, log, c) = fixture().await;
        let before = snapshot(&s.0);
        error(log.archive(c, p, t).await, ErrorKind::InvalidInput);
        assert_eq!(snapshot(&s.0), before);
        let b = block(3);
        log.append(b.clone(), AppendOptions::default())
            .await
            .unwrap();
        assert_eq!(
            fs::read(s.0.join("00000002")).unwrap(),
            [block(2), b].concat()
        );
    }
}
pub async fn shared_arc_owner_accepts_closed_handle() {
    let (s, log, c) = fixture().await;
    let log = Arc::new(log);
    let other = Arc::clone(&log);
    let (a, b) = tokio::join!(
        log.archive(c.clone(), Some("checkpoint-"), None),
        other.archive(c, Some("checkpoint-"), None)
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(
        snapshot(&s.0),
        vec![
            (s.0.join("00000002"), block(2)),
            (s.0.join("checkpoint-00000001.archive"), block(1))
        ]
    );
}
