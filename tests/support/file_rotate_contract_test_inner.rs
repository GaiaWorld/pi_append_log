//! AL-04；只经公共 API，文件读取用于观察资源结果；不导入生产芯。
use pi_append_log::file::{DefaultFileLayout, FileAppendLog, FileAppendLogBuilder};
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
        atomic::{AtomicU64, Ordering},
    },
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "pi_al04_{}_{}",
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
struct Visitor;
impl AppendLogVisitor for Visitor {
    fn visit(&mut self, _: &[u8], _: BlockVisitContext<'_>) -> Result<bool> {
        Ok(false)
    }
}
fn block(seq: u64) -> Vec<u8> {
    DefaultBlockCodec::default()
        .encode(seq, 0, &[seq as u8; 4])
        .unwrap()
}
fn entries(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    v.sort();
    v
}
async fn build<L: Layout<StructureId = u64, Name = PathBuf> + Clone>(
    root: &Path,
    layout: L,
) -> FileAppendLog<L> {
    FileAppendLogBuilder::new(root, layout)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor,
        )
        .await
        .expect("AL-03 prerequisite build")
        .storage
}
fn exhausted<T>(r: Result<T>) {
    match r {
        Err(e) => assert_eq!(e.classify_error_kind(), ErrorKind::ResourceExhausted),
        Ok(_) => panic!("expected ResourceExhausted"),
    }
}
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Validate(u64),
    Segment(u64),
    Archive(u64),
}
#[derive(Clone)]
struct Probe {
    root: PathBuf,
    reject: Option<u64>,
    events: Arc<Mutex<Vec<Event>>>,
}
impl Probe {
    fn new(root: &Path, reject: Option<u64>) -> Self {
        Self {
            root: root.to_owned(),
            reject,
            events: Arc::default(),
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
        if self.reject == Some(*id) {
            Err(ErrorKind::ResourceExhausted.into())
        } else {
            Ok(())
        }
    }
    fn segment_name(&self, id: &u64) -> PathBuf {
        self.record(Event::Segment(*id));
        self.root.join(format!("seg-{id}"))
    }
    fn archive_name(&self, id: &u64) -> PathBuf {
        self.record(Event::Archive(*id));
        self.root.join(format!("arc-{id}"))
    }
    fn parse_segment_name(&self, p: &PathBuf) -> Option<u64> {
        if p.parent()? != self.root {
            return None;
        }
        p.file_name()?.to_str()?.strip_prefix("seg-")?.parse().ok()
    }
    fn parse_archive_name(&self, p: &PathBuf) -> Option<u64> {
        if p.parent()? != self.root {
            return None;
        }
        p.file_name()?.to_str()?.strip_prefix("arc-")?.parse().ok()
    }
}
async fn assert_append<L: Layout<StructureId = u64, Name = PathBuf> + Clone>(
    log: &FileAppendLog<L>,
    p: &Path,
    before: &[u8],
) {
    let b = block(2);
    assert_eq!(
        log.append(b.clone(), AppendOptions::default())
            .await
            .expect("same owner remains appendable"),
        (before.len() + b.len()) as u64
    );
    assert_eq!(fs::read(p).unwrap(), [before, &b].concat());
}

pub async fn conflicting_next_file_is_not_overwritten_by_failed_rotate() {
    let s = Sandbox::new();
    let current = s.0.join("00000001");
    let next = s.0.join("00000002");
    fs::write(&current, block(1)).unwrap();
    let log = build(&s.0, DefaultFileLayout::new(&s.0)).await;
    // 故障夹具：仅在 build 后放置冲突目标，模拟独占创建遭遇既存资源；不是支持旁路并发修改的合同。
    fs::write(&next, b"AL-04 conflicting next-file sentinel").unwrap();
    let current_before = fs::read(&current).unwrap();
    let next_before = fs::read(&next).unwrap();
    let result = log.rotate().await;
    // 先比较调用前后字节，不能用失败轮转后的内容建立基准。
    assert_eq!(
        fs::read(&current).unwrap(),
        current_before,
        "failed rotate modified current segment"
    );
    assert_eq!(
        fs::read(&next).unwrap(),
        next_before,
        "failed exclusive create overwrote conflicting next file"
    );
    assert!(
        result.is_err(),
        "exclusive creation must reject an existing next file"
    );
    assert_eq!(
        log.active_path().unwrap_err().classify_error_kind(),
        ErrorKind::InvalidState
    );
    assert_eq!(entries(&s.0), vec![current, next]);
}

pub async fn active_path_snapshots_follow_published_rotation() {
    let s = Sandbox::new();
    let layout = Probe::new(&s.0, None);
    let log = build(&s.0, layout).await;
    let original = log.active_path().unwrap();
    assert_eq!(original, s.0.join("seg-1"));
    assert!(log.rotate().await.unwrap().is_none());
    assert_eq!(log.active_path().unwrap(), original);

    log.append(block(1), AppendOptions::default())
        .await
        .unwrap();
    let closed = log.rotate().await.unwrap().expect("nonempty");
    assert_eq!(closed.structure_key(), "00000001");
    assert_eq!(log.active_path().unwrap(), s.0.join("seg-2"));
    assert_eq!(original, s.0.join("seg-1"));
}

pub async fn empty_rotate_precedes_next_identity_checks() {
    let s = Sandbox::new();
    let p = s.0.join("99999999");
    fs::write(&p, []).unwrap();
    let log = build(&s.0, DefaultFileLayout::new(&s.0)).await;
    for _ in 0..2 {
        assert!(
            log.rotate()
                .await
                .expect("empty at default limit")
                .is_none()
        );
    }
    assert_eq!(entries(&s.0), vec![p.clone()]);
    assert_append(&log, &p, &[]).await;
    for id in [7, i64::MAX as u64] {
        let s = Sandbox::new();
        let p = s.0.join(format!("seg-{id}"));
        fs::write(&p, []).unwrap();
        let layout = Probe::new(&s.0, Some(id + 1));
        let log = build(&s.0, layout.clone()).await;
        layout.clear();
        for _ in 0..2 {
            assert!(
                log.rotate()
                    .await
                    .expect("empty before checking next ID")
                    .is_none()
            );
        }
        assert!(layout.events.lock().unwrap().iter().all(|e| match e {
            Event::Validate(n) | Event::Segment(n) | Event::Archive(n) => *n != id + 1,
        }));
        assert_eq!(entries(&s.0), vec![p.clone()]);
        assert_eq!(fs::read(&p).unwrap(), Vec::<u8>::new());
        assert_append(&log, &p, &[]).await;
    }
}
pub async fn default_exhaustion_keeps_owner_appendable() {
    let s = Sandbox::new();
    let p = s.0.join("99999999");
    let a = block(1);
    fs::write(&p, &a).unwrap();
    let log = build(&s.0, DefaultFileLayout::new(&s.0)).await;
    exhausted(log.rotate().await);
    assert_eq!(entries(&s.0), vec![p.clone()]);
    assert_eq!(fs::read(&p).unwrap(), a);
    assert_append(&log, &p, &a).await;
}
pub async fn layout_exhaustion_precedes_naming_and_keeps_owner() {
    let s = Sandbox::new();
    let p = s.0.join("seg-7");
    let a = block(1);
    fs::write(&p, &a).unwrap();
    let layout = Probe::new(&s.0, Some(8));
    let log = build(&s.0, layout.clone()).await;
    layout.clear();
    exhausted(log.rotate().await);
    let events = layout.events.lock().unwrap().clone();
    assert!(
        events.contains(&Event::Validate(8)),
        "next ID must reach layout validation: {events:?}"
    );
    assert!(
        !events.contains(&Event::Segment(8)) && !events.contains(&Event::Archive(8)),
        "rejected ID must not be named: {events:?}"
    );
    assert_eq!(entries(&s.0), vec![p.clone()]);
    assert_eq!(fs::read(&p).unwrap(), a);
    assert_append(&log, &p, &a).await;
}
pub async fn backend_exhaustion_precedes_layout_and_keeps_owner() {
    let s = Sandbox::new();
    let id = i64::MAX as u64;
    let p = s.0.join(format!("seg-{id}"));
    let a = block(1);
    fs::write(&p, &a).unwrap();
    let layout = Probe::new(&s.0, None);
    let log = build(&s.0, layout.clone()).await;
    layout.clear();
    exhausted(log.rotate().await);
    assert!(layout.events.lock().unwrap().iter().all(|e| match e {
        Event::Validate(n) | Event::Segment(n) | Event::Archive(n) => *n != id + 1,
    }));
    assert_eq!(entries(&s.0), vec![p.clone()]);
    assert_eq!(fs::read(&p).unwrap(), a);
    assert_append(&log, &p, &a).await;
}
async fn identity_case<L: Layout<StructureId = u64, Name = PathBuf> + Clone>(
    root: &Path,
    layout: L,
    id: u64,
) {
    let a = block(1);
    let b = block(2);
    let p = layout.segment_name(&id);
    let q = layout.segment_name(&(id + 1));
    let r = layout.segment_name(&(id + 2));
    fs::write(&p, &a).unwrap();
    let log = build(root, layout.clone()).await;
    let first = log
        .rotate()
        .await
        .expect("legal rotate")
        .expect("nonempty closed");
    assert_eq!(first.structure_key(), format!("{id:08}"));
    assert_eq!(fs::read(&p).unwrap(), a);
    assert_eq!(fs::read(&q).unwrap(), Vec::<u8>::new());
    assert_eq!(
        log.append(b.clone(), AppendOptions::default())
            .await
            .unwrap(),
        b.len() as u64
    );
    let second = log.rotate().await.unwrap().expect("second nonempty closed");
    assert_eq!(second.structure_key(), format!("{:08}", id + 1));
    assert_ne!(first, second);
    assert_eq!(fs::read(&p).unwrap(), a);
    assert_eq!(fs::read(&q).unwrap(), b);
    assert_eq!(fs::read(&r).unwrap(), Vec::<u8>::new());
    let mut expected = vec![p, q, r];
    expected.sort();
    assert_eq!(entries(root), expected);
    drop(log);
    let rebuilt = FileAppendLogBuilder::new(root, layout)
        .build(
            &DefaultBlockCodec::default(),
            ReadOrder::Forward,
            &mut Visitor,
        )
        .await
        .unwrap();
    assert_eq!(rebuilt.recovered_closed.len(), 2);
    for old in [first, second] {
        let new = rebuilt
            .recovered_closed
            .iter()
            .find(|c| c.structure_key() == old.structure_key())
            .expect("exact closed ID recovered");
        assert_ne!(new, &old, "new build has a new owner");
    }
}
pub async fn successful_rotate_preserves_exact_closed_identity() {
    let s = Sandbox::new();
    identity_case(&s.0, DefaultFileLayout::new(&s.0), 1).await;
    let s = Sandbox::new();
    identity_case(&s.0, Probe::new(&s.0, None), 100_000_001).await;
}
pub async fn legal_next_identity_is_validated_before_naming() {
    let s = Sandbox::new();
    let a = block(1);
    fs::write(s.0.join("seg-7"), &a).unwrap();
    let layout = Probe::new(&s.0, None);
    let log = build(&s.0, layout.clone()).await;
    layout.clear();
    let closed = log.rotate().await.unwrap().expect("nonempty");
    assert_eq!(closed.structure_key(), "00000007");
    let events = layout.events.lock().unwrap().clone();
    assert!(events.contains(&Event::Validate(8)));
    assert!(events.contains(&Event::Segment(8)));
    for (i, e) in events.iter().enumerate() {
        if matches!(e, Event::Segment(8) | Event::Archive(8)) {
            assert!(
                events[..i].contains(&Event::Validate(8)),
                "validation before naming: {events:?}"
            );
        }
    }
    assert_eq!(fs::read(s.0.join("seg-8")).unwrap(), Vec::<u8>::new());
    assert_append(&log, &s.0.join("seg-8"), &[]).await;
    assert_eq!(fs::read(s.0.join("seg-7")).unwrap(), a);
}
pub async fn shared_owner_rotations_close_nonempty_structure_once() {
    let s = Sandbox::new();
    let a = block(1);
    fs::write(s.0.join("00000001"), &a).unwrap();
    let log = Arc::new(build(&s.0, DefaultFileLayout::new(&s.0)).await);
    let other = Arc::clone(&log);
    let (a_result, b_result) = tokio::join!(log.rotate(), other.rotate());
    let results = [a_result.unwrap(), b_result.unwrap()];
    assert_eq!(results.iter().filter(|r| r.is_none()).count(), 1);
    let closed: Vec<_> = results.iter().flatten().collect();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].structure_key(), "00000001");
    assert_eq!(
        entries(&s.0),
        vec![s.0.join("00000001"), s.0.join("00000002")]
    );
    assert_eq!(fs::read(s.0.join("00000001")).unwrap(), a);
    assert_eq!(fs::read(s.0.join("00000002")).unwrap(), Vec::<u8>::new());
    assert_append(&log, &s.0.join("00000002"), &[]).await;
}
