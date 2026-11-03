use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pi_append_log::file::{DefaultFileLayout, FileAppendLogBuilder};
use pi_append_log::format::{BlockEncoder, DefaultBlockCodec};
use pi_append_log::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, ClosedStructure, ReadOrder,
};
use pi_result::{ClassifyErrorKind, ErrorKind};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    // 测试专用临时目录；Drop 时递归删除，避免测试文件污染系统临时目录。
    path: PathBuf,
}

impl TempDir {
    // 使用进程号和原子递增编号生成测试隔离目录，避免并行测试冲突。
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
    // 测试结束后清理目录；Windows 下由测试显式关闭文件句柄后再执行清理。
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
struct Collector {
    // 保存 Visitor 收到的完整 envelope，便于验证读取数量和原始字节顺序。
    payloads: Vec<Vec<u8>>,
    // 记录每个 block 后是否跨越物理结构边界。
    boundaries: Vec<(bool, bool)>,
    structure_keys: Vec<String>,
}

impl AppendLogVisitor for Collector {
    fn visit(
        &mut self,
        block: &[u8],
        context: pi_append_log::BlockVisitContext<'_>,
    ) -> pi_result::Result<bool> {
        self.payloads.push(block.to_vec());
        self.structure_keys.push(context.structure_key.to_owned());
        self.boundaries
            .push((context.is_first_in_structure, context.is_last_in_structure));
        Ok(false)
    }
}

fn builder(root: PathBuf) -> FileAppendLogBuilder<DefaultFileLayout> {
    FileAppendLogBuilder::new(root.clone(), DefaultFileLayout::new(root))
}

#[derive(Clone)]
struct WideLayout(PathBuf);

impl pi_append_log::Layout for WideLayout {
    type StructureId = u64;
    type Name = PathBuf;

    fn segment_name(&self, id: &u64) -> PathBuf {
        self.0.join(format!("segment-{id}"))
    }

    fn archive_name(&self, id: &u64) -> PathBuf {
        self.0.join(format!("segment-{id}.archive"))
    }

    fn parse_segment_name(&self, name: &PathBuf) -> Option<u64> {
        name.strip_prefix(&self.0)
            .ok()?
            .to_str()?
            .strip_prefix("segment-")?
            .parse()
            .ok()
    }

    fn parse_archive_name(&self, name: &PathBuf) -> Option<u64> {
        let segment = name.to_str()?.strip_suffix(".archive")?;
        self.parse_segment_name(&PathBuf::from(segment))
    }
}

#[tokio::test]
async fn custom_layout_keys_preserve_wide_ids_without_resource_names() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    fs::write(
        temp.path.join("segment-100000001"),
        codec.encode(1, 0, b"closed").unwrap(),
    )
    .unwrap();
    fs::write(
        temp.path.join("segment-100000002"),
        codec.encode(2, 0, b"active").unwrap(),
    )
    .unwrap();
    let mut visitor = Collector::default();
    let result = FileAppendLogBuilder::new(temp.path.clone(), WideLayout(temp.path.clone()))
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .unwrap();
    assert_eq!(visitor.structure_keys, vec!["100000001", "100000002"]);
    assert_eq!(result.recovered_closed[0].structure_key(), "100000001");
    let closed = result.storage.rotate().await.unwrap().unwrap();
    assert_eq!(closed.structure_key(), "100000002");
    let retained = closed.clone();
    result.storage.archive(closed, None, None).await.unwrap();
    assert_eq!(retained.structure_key(), "100000002");
    assert!(temp.path.join("segment-100000002.archive").exists());
}

#[tokio::test]
// 验证：轮转后生成 Closed；active 尾部半写可在重启时截断；未归档 Closed 被返回；恢复后仍可追加并归档。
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
    let first_size = log
        .append(first.clone(), AppendOptions::default())
        .await
        .expect("append first");
    assert_eq!(first_size, first.len() as u64);
    let second_size = log
        .append(second.clone(), AppendOptions::default())
        .await
        .expect("append second");
    assert_eq!(second_size, (first.len() + second.len()) as u64);
    let closed = log
        .rotate()
        .await
        .expect("rotate")
        .expect("non-empty closed");
    assert_eq!(closed.structure_key(), "00000001");
    drop(log);

    assert!(
        temp.path.join("00000001").exists(),
        "rotate must not rename the old segment"
    );
    assert!(
        temp.path.join("00000002").exists(),
        "rotate must create the next segment"
    );
    let active = temp.path.join("00000002");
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
    assert_eq!(
        recovered.recovered_closed[0].structure_key(),
        closed.structure_key()
    );
    assert_ne!(recovered.recovered_closed[0], closed);
    assert_eq!(recovered_visitor.payloads.len(), 2);
    assert_eq!(
        recovered_visitor.boundaries,
        vec![(true, false), (false, true)]
    );

    let recovered_storage = recovered.storage;
    let recovered_closed = recovered
        .recovered_closed
        .into_iter()
        .next()
        .expect("one recovered closed handle");
    let error = recovered_storage
        .archive(closed, None, None)
        .await
        .expect_err("new owner must reject old owner's closed handle");
    assert_eq!(error.classify_error_kind(), ErrorKind::InvalidInput);

    recovered_storage
        .append(
            codec.encode(3, 0, b"third").expect("encode third"),
            AppendOptions::default(),
        )
        .await
        .expect("invalid foreign handle must not invalidate recovered owner");
    let retained = recovered_closed.clone();
    recovered_storage
        .archive(recovered_closed, None, None)
        .await
        .expect("archive recovered closed");
    assert_eq!(retained.structure_key(), "00000001");
    recovered_storage
        .archive(retained, None, None)
        .await
        .expect("same owner idempotent archive");
    assert!(temp.path.join("00000001.archive").exists());
    assert!(
        !temp.path.join("00000001").exists(),
        "archiving removes the segment path"
    );
}

#[tokio::test]
async fn active_with_complete_blocks_and_torn_tail_is_truncated_to_last_complete_boundary() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut visitor = Collector::default();
    let result = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("initial build");
    let first = codec.encode(1, 0, b"first").expect("encode first");
    let second = codec.encode(2, 0, b"second").expect("encode second");
    let third = codec.encode(3, 0, b"third").expect("encode third");
    result
        .storage
        .append(first.clone(), AppendOptions::default())
        .await
        .expect("append first");
    result
        .storage
        .append(second.clone(), AppendOptions::default())
        .await
        .expect("append second");
    drop(result.storage);

    let active = temp.path.join("00000001");
    let mut file = OpenOptions::new()
        .append(true)
        .open(&active)
        .expect("open active");
    file.write_all(&third[..third.len() / 2])
        .expect("write torn third block");
    drop(file);

    let mut recovered_visitor = Collector::default();
    let recovered = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut recovered_visitor)
        .await
        .expect("recover torn active tail");
    assert_eq!(
        recovered_visitor.payloads,
        vec![first.clone(), second.clone()]
    );
    let complete = [first, second].concat();
    assert_eq!(fs::read(&active).expect("read recovered active"), complete);
    recovered
        .storage
        .append(
            codec.encode(4, 0, b"fourth").expect("encode fourth"),
            AppendOptions::default(),
        )
        .await
        .expect("append after recovery");
}

#[tokio::test]
async fn recovery_allows_structure_id_gaps() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    fs::write(
        temp.path.join("00000001"),
        codec
            .encode(1, 0, b"closed-one")
            .expect("encode closed segment"),
    )
    .expect("write closed segment");
    fs::write(
        temp.path.join("00000003"),
        codec
            .encode(2, 0, b"active-three")
            .expect("encode active segment"),
    )
    .expect("write active segment");

    let mut visitor = Collector::default();
    let recovered = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut visitor)
        .await
        .expect("build must accept non-contiguous structure ids");

    assert_eq!(recovered.recovered_closed.len(), 1);
    assert!(temp.path.join("00000001").exists());
    assert!(temp.path.join("00000003").exists());
    assert!(!temp.path.join("00000002").exists());
    recovered
        .storage
        .append(
            codec
                .encode(3, 0, b"append-to-three")
                .expect("encode append"),
            AppendOptions::default(),
        )
        .await
        .expect("append must target maximum structure id");
    assert!(!temp.path.join("00000002").exists());
}

#[tokio::test]
// 验证空 active 执行 rotate 返回 None，不创建无意义的空结构。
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

#[tokio::test]
// 验证 Backward 读取虽然反转 block 访问顺序，但 is_first/is_last 仍描述物理结构中的真实位置。
async fn backward_read_preserves_physical_structure_boundaries() {
    let temp = TempDir::new();
    let codec = DefaultBlockCodec::default();
    let mut initial_visitor = Collector::default();
    let result = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut initial_visitor)
        .await
        .expect("build");
    result
        .storage
        .append(
            codec.encode(1, 0, b"first").unwrap(),
            AppendOptions::default(),
        )
        .await
        .unwrap();
    result
        .storage
        .append(
            codec.encode(2, 0, b"second").unwrap(),
            AppendOptions::default(),
        )
        .await
        .unwrap();
    let closed = result.storage.rotate().await.unwrap().unwrap();
    result
        .storage
        .append(
            codec.encode(3, 0, b"active").unwrap(),
            AppendOptions::default(),
        )
        .await
        .unwrap();
    drop(result.storage);

    let mut forward_visitor = Collector::default();
    let forward = builder(temp.path.clone())
        .build(&codec, ReadOrder::Forward, &mut forward_visitor)
        .await
        .expect("forward build");
    assert_eq!(
        forward_visitor.structure_keys,
        vec![closed.structure_key(), closed.structure_key(), "00000002"]
    );
    assert_eq!(
        forward_visitor.boundaries,
        vec![(true, false), (false, true), (true, true)]
    );
    drop(forward.storage);

    let mut backward_visitor = Collector::default();
    builder(temp.path.clone())
        .build(&codec, ReadOrder::Backward, &mut backward_visitor)
        .await
        .expect("backward build");
    assert_eq!(
        backward_visitor.boundaries,
        vec![(true, true), (false, true), (true, false)]
    );
    assert_eq!(
        backward_visitor.structure_keys,
        vec!["00000002", closed.structure_key(), closed.structure_key()]
    );
    let mut reversed = forward_visitor.payloads;
    reversed.reverse();
    assert_eq!(backward_visitor.payloads, reversed);
}
