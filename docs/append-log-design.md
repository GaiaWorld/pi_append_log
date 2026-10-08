# pi_append_log 追加日志技术设计提案

> **状态说明：**当前 crate 已实现默认 V1 codec、默认文件 Layout 和文件存储；网络存储和对象存储尚未实现。

## 1. 目标与非目标

### 目标

- 定义与具体格式和存储介质无关的只追加数据块接口。
- 以完整 block 为提交单位，明确成功、失败、持久化、轮转和归档语义。
- 将历史恢复限制在一次性的 Builder 初始化阶段，运行期只允许追加及生命周期操作。
- 允许文件、网络和对象存储后端在共同契约下采用不同物理策略。
- 提出可正向、反向恢复，并能识别半写与垃圾尾部的默认 V1 envelope。

### 非目标

- 网络和对象存储后端尚未实现。
- 不提供运行期读取、随机读取、查询、删除或原地更新。
- 不规定具体轮转阈值、归档介质、并发调度器或运行时。
- 不在 `append` 内自动轮转。
- 在数值 Magic、CRC32 参数和 flags 分配冻结前，不承诺 V1 的字节级稳定性。

## 2. Trait 与公共类型决策

公共 API 分为 `src/storage/mod.rs` 与 `src/format/mod.rs`，由 crate 根重新导出。领域名称固定为 `AppendLog`、`AppendLogBuilder`、`AppendLogVisitor`、`Layout`、`BlockEncoder` 和 `BlockDecoder`；`Closed` 是 `AppendLog` 的关联类型。不使用 WAL、Journal 或 BlockStorage，以免把通用抽象绑定到某种用途或介质。

`AppendLog: Send + Sync`。运行期追加不固定 `Block` 关联类型；`append` 和 `append_stream` 对每次调用的输入类型做静态泛型分发，并要求输入实现 `pi_async_fs::DetachableWriteBuffer`。拥有型缓冲可直接移动，共享载体可共享底层存储，借用输入由底层按取消与生命周期要求安全脱离。

错误统一使用 `pi_result::Result`，以稳定的 `ErrorKind` 分类公开失败，同时保留本地与远端 I/O 的来源和上下文。运行期 `AppendLog` 的方法使用 `&self`，具体实现必须在内部协调并发追加、轮转和归档。

`AppendLog::Closed: ClosedStructure` 是具体实现定义的已封闭结构句柄。公开 trait `ClosedStructure: Clone + Send + Sync + 'static` 提供 `fn structure_key(&self) -> &str`；返回值借用句柄，用于关联业务元数据，不暴露内部表示、路径或归档授权。这样可以把轮转时机与归档时机解耦。文件后端的 `FileClosed` 同时携带产生它的 owner token、`u64 structure_id` 和稳定 key，只能交回同一 owner 归档；`Arc<FileAppendLog<_>>` 的克隆仍属于同一 owner，但旧 owner drop 后重新 build 得到的新 owner 不能归档旧句柄，即使 key 相同。没有字符串转 `FileClosed` 接口。

文件后端的 Layout 泛型约束为 `StructureId = u64`，统一使用至少八位十进制 ID 生成 key，例如 `00000001`；自定义 Layout 支持更宽 ID 时保留完整数字，不截断，也不把资源路径或 Debug 当作序列化。rotate、recovered_closed、active/closed visitor 均使用同一生成函数。key 不含 root、owner 或归档后缀，在同一逻辑日志范围内唯一，owner 重建及 archive 不改变 key。跨不同 root 或删除重建不保证唯一，外部使用 `(log_identity, key)`。

`Layout` 只负责稳定结构身份与活动、已封闭、归档资源名称之间的映射，以及从资源名称解析结构身份。它不负责资源列举、写入、轮转或决定归档时机，因此文件、网络和对象存储后端都可以使用同一抽象；文件后端可以使用路径作为 Name，对象存储可以使用对象键，网络后端可以使用远端流名称。

`AppendOptions` 只有公共字段 `durable: bool`，默认值为 `true`。`ReadOrder` 使用 `Forward` 和 `Backward`，分别表示从旧到新和从新到旧访问已提交历史。`BuildResult` 只返回恢复完成的 storage 与重启发现的未归档 Closed，不返回 BlockSeq。

`log_identity` 由上层持久维护，标识一个逻辑日志的存续范围；owner 重建沿用该值，不同日志或删除后重建的日志应分配不同值。它与进程内 owner token 无关，也不是库自动赋予 root 的全局身份。持久元数据以 `(log_identity, key)` 关联结构，不能持久化 Debug 输出来代替该组合。`structure_key()` 返回值的借用绑定 Closed 句柄生命周期；句柄的 `'static` trait 约束不使返回的 `&str` 成为 `'static`，脱离句柄保存时需要复制。visitor key 则只保证在本次 visit 调用期间有效。

## 3. 静态泛型分发与不使用 BoxFuture

Traits 使用 Rust 原生 `async fn`。Builder 的 visitor 以泛型 `V` 静态分发，返回的 storage 由关联类型静态确定。这样无需 `BoxFuture`、堆分配、手写 Future 生命周期或异步 trait 宏依赖，也让实现可由编译器单态化。

代价是这些包含原生异步方法的 traits 不以 trait object 动态分发为当前目标；具体异步方法返回 Future 的额外 `Send` 能力由实现和调用环境决定。crate 使用 edition 2024；Cargo manifest 当前不声明 MSRV。实际兼容版本取决于依赖和工具链要求，以 CI 与发布验证结果为准。

## 4. Builder 一次性恢复

`AppendLogBuilder::build(self, decoder, order, visitor)` 消耗 Builder。历史扫描、损坏识别、有效尾部定位、必要修复以及活动物理结构初始化必须在 build 阶段完成。成功后返回 `BuildResult { storage, recovered_closed }`；运行期 `AppendLog` 不提供 read，避免恢复读取与并发写入交错，并使“可写”成为初始化完成后的明确状态。未归档已封闭结构参与恢复，归档结构不参与正常恢复。

`ReadOrder::Forward` 从最旧到最新访问；`Backward` 从最新到最旧访问。访问顺序只影响 visitor 的观察顺序，不减少 Builder 完成初始化所需的工作。Visitor 通过 `BlockVisitContext` 获得当前 block 在所属物理结构中的首尾位置。

## 4.1 文件后端的单 owner 结构与生命周期

文件后端采用单 owner 模型。同一物理 `root` 在一个 owner 生命周期内只能存在一个通过 `build` 获得的 `FileAppendLog`。Builder 不使用全局 registry 协调重复 Builder 或重复实例，也不检测或拒绝重复 build；调用方必须在 build 及返回 storage 的整个生命周期内，排除同一物理 root 的其他 owner、其他进程、旁路 I/O，以及 symlink、junction、大小写或其他 locator 别名。`LocalFileNamespace` 只表示文件资源范围和文件 I/O 语境，不是进程内共享控制对象。

需要多任务并发时，调用方必须共享同一个 `Arc<FileAppendLog<L>>`，而不是对同一 root 重复 build。单 owner 内的 `append`、`append_stream`、`rotate` 和 `archive` 由同一个 operation 锁串行化。目标结构为：

```text
FileAppendLog<L> {
    root: PathBuf,
    layout: L,
    active_id: AtomicI64,
    owner: Arc<OwnerToken>,
    operation: Arc<async_lock::Mutex<()>>,
    namespace: LocalFileNamespace,
}
```

`active_id > 0` 表示有效当前 segment ID，`active_id < 0` 表示该 owner 已进入 Invalid；storage 仅在 build 完成后构造，因此不需要为 0 定义运行态语义。默认文件布局的结构 ID 必须能够表示为正 `i64`。`operation` 的内层 `Arc` 是为了使用 `lock_arc`，让 `MutexGuardArc` 能随 `GuardedDetached`/`GuardedRecovery` 一直存活到后台 I/O 真正停止；它不表示、也不支持多个独立 owner。

`FileClosed` 绑定 owner token 与 `structure_id`。同一 storage 的 `Arc` 克隆共享 owner，可以归档该 owner 产生的句柄；旧 owner drop 后重新 build 会创建新 owner，不能归档旧 `FileClosed`。build 返回的 `recovered_closed` 必须绑定本次新 storage 的 owner，因此可以由该 storage 归档。

## 5. Visitor 中断语义

`AppendLogVisitor::visit` 接收完整 envelope 的借用字节切片和 `BlockVisitContext<'_>`。context 保留 Copy/Clone/Debug/Eq/PartialEq，增加 `structure_key: &str`；block 和 key 只保证在一次 `visit` 调用期间有效，需要长期保存的 Visitor 必须自行复制。同一物理结构在 Forward/Backward 中具有相同 key，active 也提供 key，但不因此成为可归档的 Closed；字符串不能授权归档。Builder 按完整 block 边界逐个解码并立即调用 Visitor，不构造 `Vec<Vec<u8>>` 作为历史结果。`is_first_in_structure` 和 `is_last_in_structure` 描述当前 block 在所属物理结构中的事实位置，不随 Forward 或 Backward 读取顺序改变：

- 第一个 block 为 `(true, false)`；
- 中间 block 为 `(false, false)`；
- 最后一个 block 为 `(false, true)`；
- 单 block 结构为 `(true, true)`。

例如物理结构为 `A1, A2` 和 `B1, B2` 时，Forward 访问顺序为 `A1(false), A2(true), B1(false), B2(true)`；Backward 访问顺序为 `B2(false), B1(true), A2(false), A1(true)`。

Visitor 返回值含义如下：

- `Ok(false)`：继续向 visitor 交付历史 block。
- `Ok(true)`：停止初始历史读取，但 Builder 必须继续完成初始化并返回 storage；这不是 build 取消。
- `Err(error)`：中止 build，不返回部分初始化的 storage，并把错误交给调用方。

即使 visitor 提前停止，实现也必须通过独立的尾部扫描、元数据或后端索引完成恢复，不能把“visitor 是否消费全部历史”等同于“初始化是否完成”。`BlockVisitContext<'_>` 描述物理结构身份和边界，不改变 `Ok(true)` 作为停止读取请求的语义。

BlockSeq 由具体 Visitor 或上层写入协调器维护，不进入 BuildResult。需要恢复下一序号的调用方应使用一个持续返回 `Ok(false)` 的 Visitor，严格解码完整 envelope 后统计最大 BlockSeq。有效 block 在成功追加顺序上必须严格递增，但允许空洞；AppendLog 只追加完整字节块，不分配或解释序号。

## 6. append、rotate 与 archive 契约

### append

`append(block, options) -> pi_result::Result<u64>` 接受任意 `pi_async_fs::DetachableWriteBuffer`，并以整个 block 为操作单位。`Ok(active_size)` 表示完整 block 已按照选项成功接受，返回值是该次追加完成时接收此 block 的活动物理目标大小。append 不自动调用 rotate，也不包含轮转阈值；上层根据返回大小及自身策略决定是否以及何时轮转。

`append_stream(stream, options) -> pi_result::Result<u64>` 将异步流中的非空 chunk 作为一个逻辑 block 连续追加。整个流消费期间，同一 owner 的 append、rotate 和 archive 不会插入 chunk 之间。空流或全部为空的流返回 `InvalidInput`；首个非空 chunk 的首次底层 append 开始前，stream 错误或取消没有文件副作用，不使 owner 失效。首次底层 append 开始后，流失败、取消、append/flush/byte_len 失败会保留已经追加的前缀并传播原错误，不执行回滚，同时只使当前 owner 进入 Invalid；后续当前 owner 的操作返回 `InvalidState`。该状态不写入共享 namespace，也不影响其他实例；调用方应 drop 当前 owner 并重新 build，由恢复规则建立新 owner。

返回大小是该次 append 在线性化完成时的瞬时值，不是轮转承诺。返回后，并发 append 或 rotate 可以立即改变当前活动物理目标及其大小；需要把阈值判断与轮转组成更强原子操作的上层必须自行协调。

`AppendOptions::default().durable == true`。durable 为 true 时，成功必须跨越实现文档声明的持久化屏障：文件后端通常需要同步数据和恢复所需元数据；远端后端需要取得其耐久模型定义的确认。此保证不超过底层介质或服务的耐久能力。对文件后端而言，文件自身的数据和元数据 flush 成功不等价于父目录中的 rename/create 已达到掉电级持久化；如需求要求强掉电命名空间耐久，当前能力不足。durable 为 false 时，实现可在完整 block 被易失缓冲接受后返回，但不能放宽完整 block 的逻辑原子性。

`Err` 表示结果不确定：上层不可确认 block 是否已提交，也不能仅凭错误断言“没有写入”。超时、断连、进程崩溃或同步失败都可能发生在后端已经接受数据之后。

### rotate

`rotate` 显式结束当前非空活动物理结构，并创建或选择新的活动结构，返回精确指向刚刚封闭结构的 `Some(AppendLog::Closed)`。当前活动结构为空时返回 `Ok(None)` 并保持该空活动结构，避免产生无意义的空结构链。成功后，后续 append 指向活动结构。rotate 不隐式归档旧结构；失败时轮转是否已经发生可能不确定，后续 build 必须能恢复一致状态。

### active 尾部恢复与截断

具体后端 Builder 在 `build()` 的独占初始化阶段负责恢复 active。多个完整 block 后跟半写 block 或垃圾尾部时，Builder 截断到最后一个完整、连续且 CRC 有效的 block 结束位置，不报错；只有半写首块时该位置为 0，因此截断到 0 是同一规则的特例。截断和必要元数据持久化必须在返回可写 storage 前完成。

确定候选边界并截断后，Builder 仍必须从文件头正向严格验证保留的连续 block 链，防止尾部候选掩盖中间损坏。active 中间损坏以及 closed 结构中的半写、CRC 错误或结构错误都必须使 build 失败，不能静默修复。archive 结构不参与普通恢复。BlockDecoder 只做解析和校验，AppendLogVisitor 只消费完整 envelope 的借用切片，两者都不修改后端资源；截断仍由 Builder 在恢复阶段负责。

### archive

`archive(closed)` 只归档调用方传入的、绑定同一 owner token 的 `AppendLog::Closed` 结构，绝不根据“最后一个结构”隐式选择目标，也绝不归档当前活动结构。句柄可以来自该 owner 的 `rotate`，或来自创建该 owner 的 build 所返回的 `recovered_closed`。旧 owner 的句柄即使指向同一 root 和 `structure_id`，也不能由重新 build 后的新 owner 归档。归档时机由上层业务决定，失败时归档是否已经完成同样可能不确定。

这种设计避免了 `archive_last` 的歧义。例如在一次轮转后又发生下一次轮转时，上层仍可以准确归档第一次轮转返回的句柄，而不会误归档最近一次关闭的结构。

## 7. 多业务场景复用同一文件实现

三个典型使用方的差异主要在于“何时允许归档”和“如何命名文件”，不应复制三套追加、恢复和轮转实现。

### 数据库 WAL 的双日志

数据库可能同时维护数据日志和索引日志。一次 checkpoint 可以分别轮转两个日志并保存两个 `Closed` 句柄：

`data_closed = data_log.rotate()`，`index_closed = index_log.rotate()`。只有当该 checkpoint 对应的索引全部落地后，才能分别调用 `data_log.archive(data_closed)` 和 `index_log.archive(index_closed)`。等待期间即使某个日志再次轮转，也不会因为使用“最后一个”语义而归档错误文件。

### B+ 树快照和更新日志

B+ 树可以使用同一个文件实现保存空块、根块快照和更新日志。先轮转并保存已封闭句柄，再持久化快照、发布根元数据；只有重启能够从新快照和更新日志恢复后，才归档对应的旧句柄。`rotate` 建立写入边界，`archive` 则等待快照和根元数据稳定后执行。

### LSM 日志

LSM 日志通常要等 memtable 刷成 SSTable 并成功提交 manifest 后才能归档。flush 成功本身不等于可以归档；manifest 发布成功后，旧日志才不再是恢复所必需。文件实现只负责执行 `archive(closed)`，不把 LSM 的 manifest 状态硬编码进存储层。

## 8. Layout 资源命名策略

结构身份必须与 envelope 中的 `BlockSeq` 分开。`BlockSeq` 是逻辑数据块序号，写入块格式并参与恢复；StructureId 是后端内部用于命名、排序和发现物理结构的稳定身份，不能混用。

`Layout` 至少需要提供以下能力：

`segment_name(structure_id)` 生成 segment 资源名称；`archive_name(structure_id)` 生成归档资源名称；`parse_segment_name` 与 `parse_archive_name` 从资源名称解析稳定身份。文件实现把 root 直接子项中的无后缀 segment 按编号发现，最大编号是 active，较小编号是 closed，允许缺号；archive 不参加恢复。Layout 不决定何时轮转或归档。

数据库 WAL、B+ 树和 LSM 可以分别注入不同 Layout 实现，例如使用不同前缀、扩展名、目录或对象键命名规则；如果差异只是固定前缀和扩展名，也可以先使用配置结构，只有命名规则出现行为差异时再实现独立 Layout 类型。

## 9. 默认 V1 格式

默认 V1 字节布局全部使用小端序：

`BodyLen:u32 LE + Magic:"pial" + Version:u16 LE + Flags:u16 LE + BlockSeq:u64 LE + Payload + BodyLen:u32 LE + CRC32:u32 LE`

规则如下：

- `BodyLen = 16 + payload_len`，其中 16 字节来自 Magic、Version、Flags 和 BlockSeq。
- `encoded_len = BodyLen + 12`，额外 12 字节来自前置 BodyLen、后置 BodyLen 和 CRC32。
- Magic 固定为 ASCII 字节 `pial`；公共常量同时提供四字节数组和按小端解释的 u32 值。
- Version 固定为 1。
- BlockSeq 从 1 开始；0 永久保留，不能表示有效 block。成功追加顺序必须严格递增，但允许空洞。BlockSeq 由具体 Visitor 或上层写入协调器维护；AppendLog 不解析或维护该序号。
- CRC32 使用 `crc32fast::Hasher` 的标准实现，覆盖从前置 BodyLen 开始，到末尾 CRC32 字段之前为止的所有字节，因此包含两份 BodyLen、全部 envelope 字段和 Payload。
- V1 暂不支持任何 Flags，严格 decoder 遇到非零 Flags 必须返回错误。
- DefaultBlockCodec 已实现 BlockEncoder 和 BlockDecoder；DecodedBlock 借用输入。

## 10. 正向解析

1. 读取前置 BodyLen；先验证其不小于 16，且推导出的 payload 不超过配置的最大值。
2. 使用 checked arithmetic 计算 `payload_len = BodyLen - 16` 和 `encoded_len = BodyLen + 12`，拒绝下溢、加法溢出以及转换为平台 `usize` 时的失败。
3. 读取完整候选记录；校验 Magic、Version、Flags 和非零 BlockSeq。
4. 校验后置 BodyLen 与前置 BodyLen 完全一致。
5. 按冻结的参数计算并校验 CRC32。
6. 只有所有检查成功后才向 visitor 交付 Payload 对应的 block，并前进 encoded_len。

解析器不能在长度和上限检查之前按外部长度分配内存。

## 11. 反向解析

`DefaultBlockCodec::find_last_complete` 从输入尾部向前搜索四字节 `pial` Magic 候选；对每个候选，从 Magic 前四字节读取前置 BodyLen，并用 checked arithmetic 计算候选结束位置。只有候选范围可表示且位于输入内时，才执行完整的 `decode_exact`，校验前后 BodyLen、Magic、Version、Flags、非零 BlockSeq 和 CRC32。首个通过完整校验的候选就是最靠后的有效候选，其结束位置作为结果。

payload 中出现的 `pial` 仅会成为候选；若完整校验失败，搜索继续向前，不会把 payload 内容误认成 block 边界。校验成功后，反向 visitor 按从新到旧的物理顺序交付。实现还可检查相邻有效记录的 BlockSeq 是否符合冻结的单调或连续策略，以提高损坏识别能力。

## 12. 半写记录与垃圾尾部

物理尾部可能包含半条记录、旧扇区内容或任意垃圾，不能直接信任最后四或八个字节。恢复器使用上述 Magic 候选搜索和完整 `decode_exact` 校验定位最靠后的有效 block 结束位置；找不到有效候选时边界为 0。文件后端随后可截断 active 尾部，并执行数据和元数据 flush；但目录项持久化边界尚未被 FileFlushMode 证明，不声称掉电级 rename/create 目录耐久。

## 13. 最大 Payload 与 checked arithmetic

DefaultBlockCodec 通过 `DefaultBlockCodec::new(max_payload_len)` 接收调用方指定的最大 Payload。`DefaultBlockCodec::default()` 使用 4 MiB，即 `4 * 1024 * 1024` 字节。Encoder 和 decoder 都必须使用同一配置上限；Decoder 在分配或读取大块数据前先检查上限。Encoder 必须拒绝超过实现上限或 `u32::MAX - 16` 的 payload。

所有 `u32` 到 `usize/u64` 的转换、`BodyLen - 16`、`BodyLen + 12`、文件偏移加减和候选起点计算都必须使用 checked arithmetic。任何溢出、下溢或不可表示的转换都作为格式错误处理。

## 14. Flags 未知位

V1 必须冻结已知 flags 掩码。默认严格 decoder 遇到未知位应拒绝记录，避免把压缩、加密或未来变换后的字节误当作普通明文 Payload。若未来定义“可安全忽略”的位，也必须由特定 Version 明确其语义，不得默认静默忽略。

## 15. 版本演进与旧格式多 Decoder

Magic 用于快速排除非目标格式，Version 选择具体 decoder。新版本可以改变 envelope、校验算法或扩展字段。写入端在一个物理结构中应产生明确版本，迁移可选择轮转边界。

兼容旧 CRC32 格式时，应由探测层根据 Magic、Version 或外部元数据选择多个 decoder，而不是让单个 decoder 猜测字段含义。每个 decoder 必须具有独立、完整且可验证的边界规则。DefaultBlockCodec 已实现 BlockDecoder；未来可扩展多个 decoder。

## 16. 不设置 HeaderLen 的权衡

V1 不设置 HeaderLen，可缩短固定头、简化正反解析，并使反向定位公式明确。代价是同一 Version 不能自然追加固定头字段；任何 envelope 结构变化都需要提升 Version，或仅通过已冻结的 Flags 表示 Payload 变换。

该选择偏向严格、可验证的版本边界，而不是在单一版本内提供任意扩展。若未来确定需要大量可选 envelope 元数据，应在新版本中重新评估 HeaderLen 或 TLV。

## 17. BlockSeq 位于 Envelope 的原因

BlockSeq 是恢复、物理顺序和去重相关元数据，不是业务 Payload。把它放在 envelope 中，可以在不理解 Payload、压缩内容或加密明文的情况下检测零值、重复、倒退、缺口和随机尾部碰撞，也便于不同存储后端共享恢复规则。

若 BlockSeq 位于 Payload，存储层必须理解业务格式，破坏介质抽象；加密或压缩还会阻止恢复器在完成变换前使用序号。

## 18. 文件、网络与对象存储扩展

### 文件存储

文件后端把一个物理结构映射为一个固定八位编号 segment，segment 无后缀，归档资源使用 `.archive`。最大 segment 编号是 active，较小编号是 closed；允许结构编号缺号。rotate 不重命名旧 segment，而是 flush 当前 segment 后直接创建下一个编号。`durable=true` 会在完整 block 或完整 stream 写入后通过 `pi_async_fs::FileIo` 执行强刷新；轮转和归档使用带提交证据的严格状态转换；archive 当前仅支持同一 namespace 内 rename，不支持跨磁盘 copy，恢复时 active 尾部可截断，closed 损坏直接失败，archive 不参与普通恢复。当前文件实现使用 `pi_async_fs::LocalFileNamespace` 和 `FileIo`，不绑定异步运行时；集成测试由 Tokio 驱动。这里的 namespace 仅表示文件资源范围和 `LocalFileNamespace` I/O 语境，不承担进程内跨实例锁、失效传播或重复 owner 协调。

### 网络存储、不确定结果与幂等

网络断开或超时会产生不确定结果：服务端可能已经提交，而客户端没有收到确认。因此 `Err` 不能等同于“未提交”。安全重试需要协议携带稳定幂等键。BlockSeq 可以参与去重或冲突检查，但只有在日志身份、会话和序号分配规则也被冻结时才足够。服务端应对同一幂等键和相同内容返回原结果，对同一键但不同内容返回冲突。

### 对象存储不可原地 append

对象存储通常不能原地 append。实现可把每个 block 或一批 block 写成不可变对象，再通过 manifest 或索引对象发布逻辑顺序；轮转可对应完成一个批次并切换新前缀，归档可对应复制、改变存储层级并更新 manifest。发布流程必须使用条件写、版本号或等价并发控制，并处理崩溃后的孤儿对象，不能用普通覆盖写假装原子 append。当前不实现对象存储。

## 19. 压缩、加密 Flags 与 CRC 顺序

Flags 可在未来表示 Payload 已压缩或加密。建议写入顺序为：业务明文 -> 可选压缩 -> 可选认证加密 -> envelope 编码 -> 对最终编码且不含末尾 CRC 字段的全部字节计算 CRC32。

读取顺序相反：先验证长度、envelope 和 CRC32，再按 Flags 解密并验证认证标签，最后解压。CRC32 用于快速识别随机介质损坏，不能替代认证加密的完整性标签；认证失败必须视为记录无效。

若加密需要 nonce、key id 或 tag，V1 固定头没有扩展区。应由新 Version 明确定义新布局，或冻结一种位于 Payload 内部的自描述加密封装，不能临时改变 V1 envelope。

## 20. 当前交付边界与待冻结事项

本阶段已交付公共 trait、公共类型、中文 rustdoc、默认 V1 codec、默认文件 Layout、文件存储和 Tokio 集成测试。网络与对象存储后端仍未实现。

后续网络和对象存储实现仍需冻结各自的幂等协议、资源发布协议和故障恢复规则。最大 Payload 由 DefaultBlockCodec::new 的调用方配置，默认值为 4 MiB。Magic 已固定为 ASCII pial，CRC32 已固定为 crc32fast::Hasher 覆盖末尾 CRC32 之前的完整 block，Version 已固定为 1，V1 Flags 已固定为零，BlockSeq 已固定为成功追加顺序严格递增但允许空洞。

## 0.1 -> 0.2 Migration Notes

0.2 是破坏性升级。迁移时将 Layout 的 active/closed 命名改为 segment_name/archive_name；segment 不带后缀，最大 ID 是 active，允许缺号，rotate 不重命名旧 segment。AppendLog 移除 Block 关联类型，append 改用 DetachableWriteBuffer 并新增 append_stream，公共错误统一为 pi_result::Result。文件归档仍只在同一 namespace 内执行 rename，不支持跨磁盘 copy。
