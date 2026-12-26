# pi_append_log

当前版本提供追加日志公共 trait、默认 V1 块 codec、固定八位文件 Layout 和文件存储实现；网络与对象存储后端尚未实现。文件 segment 使用无后缀的八位编号，最大编号是 active，其余编号是 closed；允许结构编号缺号，rotate 保留旧 segment 并创建下一个编号。archive 使用同一 namespace 内的 rename，暂不支持跨磁盘 copy。

文件后端基于 `pi_async_fs`，公共错误使用 `pi_result`。文件后端采用单 owner：同一物理 root 的多任务必须共享同一个 `Arc<FileAppendLog<L>>`，而不是重复 build。调用方负责排除同 root 的其他 owner、其他进程、旁路 I/O 和 locator 别名；库不检测或拒绝重复 build。`append` 接受任意 `DetachableWriteBuffer`，`append_stream` 支持把异步 chunk 流作为一个连续逻辑 block 写入。首次底层 append 后的错误或取消只使当前 owner 进入 `InvalidState`，保留已写前缀；后续操作需 drop 当前 owner 并按恢复规则重新 build。测试使用 Tokio，库本身不绑定具体异步运行时。

概念见 [concepts.md](design/append-log/concepts.md)，范围、设计取舍与源码入口见 [design.md](design/append-log/design.md)。具体接口契约与主流程位于源码壳。0.5.0 增加正反向零拷贝扫描、显式归档修饰和通用解码视图构造，并完善默认八位 ID 的边界检查。验证覆盖与限制见设计文档。

## 0.7.0 更新说明

- 移除了 `pi_logger` 依赖及 `pi_append_log::observability` 重导出。使用该入口的应用需在 `Cargo.toml` 中直接添加 `pi_logger = "0.11"`，并将导入路径改为 `pi_logger::observability`。

## 0.6.0 更新说明

- 恢复回调的 `BlockVisitContext` 新增 `block_seq: u64`，表示 envelope 中的非零块序号。只读取字段的 visitor 无需修改；手工构造该结构时须填写序号，穷尽解构时须接收新字段或使用 `..`。
- 新增独立的流式恢复 trait。调用 `build_streaming` ，由调用方保证独占。后端验证 envelope，业务方异步拉取块内字节，在块验证通过后提交结果。文件后端已提供默认 V1 的只读 mmap 流式恢复。
- 新增独立的可选的crc验证。

## 0.5.3 更新说明

- 文件独占的部署可显式使用 `unsafe FileAppendLogBuilder::build_mmap()`，无需将整段复制到堆上。原有安全 `build()` 不变。
- 默认 codec 不再附加 64 MiB 上限。V1 格式边界不变；显式上限仍用于编码和严格解码，但不参与尾界探测。
- `pi_async_fs` 依赖升级至 `0.1.9`。

## 0.5.2 更新说明

- 文件后端新增 `FileAppendLog::active_path()`。它同步返回已发布活动段的路径快照，不执行文件 I/O；并发轮转时可能返回旧路径。通用 trait 和 `rotate()` 的返回值不变。
- 发布锁文件更新 `pi_async_fs` 至 `0.1.8`、`crc32fast` 至 `1.5.6`。

## 0.5.1 更新说明

- Builder 提前停止后跳过未读关闭段，仍完成活动段恢复。
- 空活动段通过独立的 `visit_empty_active` 通知，已有 visitor 可沿用默认行为。
- 文件后端依赖 `pi_async_fs 0.1.5`。实现公开 trait 或显式使用本库错误类型的调用方应使用 `pi_result 0.2`。

## 安装与扫描

```toml
[dependencies]
pi_append_log = "0.5"
pi_result = "0.2"
```

扫描器只读取调用方提供的单段稳定字节，不打开文件，不复制 payload，也不建立块位置数组。

```rust
use pi_append_log::{BlockEncoder, DefaultBlockCodec, ReadOrder};
use pi_append_log::scan::{BlockScanner, TailMode};

fn main() -> pi_result::Result<()> {
    let codec = DefaultBlockCodec::default();
    let mut bytes = codec.encode(1, 0, b"first")?;
    bytes.extend_from_slice(&codec.encode(2, 0, b"second")?);
    let mut scanner = BlockScanner::new(
        &codec, &bytes, ReadOrder::Backward, TailMode::Strict,
    )?;
    assert_eq!(scanner.boundary().valid_end, bytes.len());
    while let Some(located) = scanner.next_block()? {
        println!("{}: {}", located.offset, located.block.block_seq());
    }
    Ok(())
}
```

- Strict 在构造时校验全部输入；RecoverActive 可舍弃损坏末块、半写或垃圾尾部，无完整块时有效长度为 0。保留前缀内损坏仍报错。
- 正反遍历均返回原输入相对偏移和借用视图；失败不推进游标，耗尽后稳定返回 None。不检查跨块序号单调性。
- mmap 等输入须由调用方保证借用期间字节稳定；扫描有效尾界不代表文件已截断或持久化。

## 大文件恢复

部署能保证文件独占时，可用文件后端专用的 `unsafe FileAppendLogBuilder::build_mmap(&decoder, order, &mut visitor)` 恢复。通用的 `AppendLogBuilder::build` 仍是安全接口，沿用缓冲读取；不会自动切换到 mmap。

调用方须在建图、回调和取消后的底层清理期间，阻止其他进程、句柄和路径别名修改、截断或替换相关文件；decoder 和 visitor 也不得这样做。活动段先校验有效前缀，释放映射后才截断、刷新；如需交付历史块，再映射保留前缀。恢复完成后不持有映射。

映射路径不分配整段堆缓冲或块位置数组，但仍需要可映射的地址空间，CRC 验证也会访问有效数据页。映射失败直接返回错误，不回退到整段堆读取。默认 codec 不再额外限制单块为 64 MiB。显式上限只约束编码和严格解码，不参与尾界探测；恢复遇到合法但超过显式上限的块会报错，不会把它当坏尾截断。

## 归档命名

调用 archive(closed, prefix, suffix)，prefix 自带分隔符，suffix 自带扩展名，不自动补字符。默认文件布局示例：

| prefix | suffix | ID 为 1 时的目标 |
| --- | --- | --- |
| None | None | 00000001.archive |
| Some("checkpoint-") | None | checkpoint-00000001.archive |
| None | Some(".bak") | 00000001.bak |
| None | Some("") | 00000001 |

拒绝斜杠、反斜杠、路径前缀及当前平台非法文件名。源目标同路径且源存在时无操作成功；文件名不变，重启仍参与 segment 恢复。不同路径不覆盖已有源和目标；只保证同组参数重试，不搜索其他修饰名。parse_archive_name 只解析 Layout 自身的标准归档名。

## 0.4 -> 0.5 迁移说明

- archive 从 archive(closed) 改为 archive(closed, None, None)，保留默认命名；需要修饰时显式传参。
- Layout 新增带默认实现的 validate_structure_id；自定义布局现有实现仍兼容。默认 archive_name_with_affixes 对显式修饰返回 Unsupported，需要支持时覆写。
- DefaultFileLayout 仅支持 ID 1..=99_999_999。非空结构耗尽后 rotate 返回 ResourceExhausted，owner 仍可追加；空结构仍返回 None。自定义布局与稳定 key 保留宽 ID 能力。
- DecodedBlock::new 允许外部 decoder 构造借用视图，仅校验切片归属、非空 encoded 和非零序号；格式与 CRC 校验仍由 decoder 负责。
- 0.5.0 的默认 codec 上限为 64 MiB；当前默认不再附加此限制，实际 payload 仍受 V1 格式和平台限制，需要业务上限时使用 `DefaultBlockCodec::new(max_payload_len)`。不增加 rotate 取消保护，不保证父目录 create/rename 掉电耐久。

## 稳定结构 Key

`AppendLog::Closed` 实现公开的 `ClosedStructure` trait，通过 `structure_key()` 返回借用句柄的 `&str`，用于关联 checkpoint、索引或 manifest 元数据。文件后端统一按 `u64` 结构 ID 生成至少八位十进制 key（例如 `00000001`）；自定义 Layout 的路径命名不影响 key，宽于八位的 ID 保留完整数字，不截断。key 不含 root、owner 或 `.archive`，在同一逻辑日志范围内唯一，owner 重建和归档后保持不变。不同 root 或删除重建不保证唯一，外部应使用 `(log_identity, key)`。

`AppendLogVisitor::visit` 的 `BlockVisitContext<'_>` 同时提供 `structure_key: &str` 和物理首尾边界。Forward/Backward 以及 active/closed 使用同一 key 规范；context 中的 key 只保证在本次调用期间有效，需要长期保存时应复制。active 有 key，但不是可归档的 Closed。字符串不能构造 `FileClosed` 或授权归档；archive 仍要求同一 owner 的句柄，重建后应使用本次 build 的 `recovered_closed`，即使旧句柄 key 相同也会被拒绝。

如果活动段新建为空、原先为空或恢复后被截断为空，Builder 会在该段的遍历位置调用一次 `AppendLogVisitor::visit_empty_active(structure_key)`；Backward 下先于关闭段的回调。默认返回 `Ok(false)` 继续读取，现有 visitor 无需实现该方法。空关闭段没有此通知，普通 `visit` 只接收真实的完整块。

任一 visitor 回调返回 `Ok(true)` 表示成功中断历史读取：不再回调，也不再打开尚未读取的关闭段。当前段已完整读取并校验；若活动段还未读取，Builder 仍会校验它并修复可截断的尾部。成功返回的 `recovered_closed` 包含已发现但未读取的关闭段句柄，不证明其内容已校验。回调返回错误则使 build 失败。

`log_identity` 由调用方持久维护：同一逻辑日志的 owner 重建应沿用它，不同日志或删除后重新创建的日志应使用不同值。它不是 owner token，也不是库自动生成的 root 身份。`ClosedStructure` 的借用绑定句柄生命周期，与 visitor 的单次调用借用不同；需要脱离句柄保存时同样应复制 key。`Debug` 仅用于诊断，不是持久身份或序列化协议。

## 0.1 -> 0.2 迁移说明

0.2 是破坏性升级：

- Layout 的 active/closed 命名替换为 segment_name/archive_name；segment 无后缀，最大 ID 为 active，允许缺号，rotate 不重命名旧 segment。
- AppendLog 的 Block 关联类型已移除；append 改用 DetachableWriteBuffer，并新增 append_stream。公共错误改用 pi_result::Result。
- 文件归档仍是在同一 namespace 内执行 rename，不支持跨磁盘 copy。
