# 追加日志设计

实现根：D:/dev/pi_append_log。概念见 [concepts.md](concepts.md)。
入口：src/storage.rs（独立 trait 与共享类型）↔ src/storage_inner.rs（默认归档命名和选项）、src/file.rs ↔ src/file_inner.rs（文件生命周期与默认布局行为）、src/format.rs ↔ src/format_inner.rs（V1 codec）、src/scan.rs ↔ src/scan_inner.rs（扫描，私有子模块）。具体参数、错误和核心流程以源码壳为单一来源。

本轮新增流式恢复契约、共享回调元数据，并实现文件后端的 V1 mmap 流式恢复。历史 AL-01～AL-06 的设计轻审及实现验收不覆盖本轮流式接口。

> **重要：这是设计结果，不会自动实现代码功能。只有用户主动、明确要求实现相应范围（例如“请按此设计实现”），才启动实现流程。**

## 问题与范围

为与业务 payload 和物理介质解耦的完整数据块，统一追加、独占初始化恢复、轮转与显式归档接口。当前已有默认 V1 codec、默认文件布局和文件存储；网络与对象存储尚未实现。

已按确认设计完成实现，保持公共声明与壳芯边界。trait、选项、数据视图等独立定义正常组织；默认布局的命名/解析、路径检查和文件生命周期行为位于 file_inner.rs，codec 与扫描分别位于 format_inner.rs 和 scan_inner.rs，壳保留薄委托；普通构造、访问器和身份定义按原结构组织。

## 已确认的可观察要求

- build 消耗 Builder，在独占 root 下完成发现、已读段校验、活动尾部恢复和必要刷新，再返回 storage 与新 owner 的 recovered_closed。visitor 返回 Ok(true) 后，不再读取尚未读取的关闭段，也不再回调；即使正序提前停止，仍完成活动段恢复。未读关闭段仍返回句柄，但未校验内容。visitor 错误使 build 失败。
- 若恢复后的活动段没有完整块且 visitor 尚未停止，按该段的遍历位置调用一次 visit_empty_active；倒序时它先于关闭段回调。默认继续读取。关闭段没有空段通知。
- 最大 segment ID 为 active，较小 ID 为 closed，允许缺号；archive 不参与正常恢复或新 ID 分配。closed 损坏失败；active 可丢弃损坏末块、半写与垃圾尾部，保留前缀须严格校验。
- append 接受完整非空块；append_stream 将非空 chunk 作为一个逻辑块串行写入，不自动轮转。成功返回完成时活动文件字节数。
- 底层追加开始后的错误或取消保留前缀、不回滚，仅使当前 owner 失效；后台脱离写缓冲继续持有操作锁直到结束。无效 owner 必须重新 build。
- 默认文件布局仅支持八位非零 ID 1..=99_999_999；自定义 Layout 与稳定 key 仍允许宽 ID。Layout::validate_structure_id 是可声明的身份域能力，默认实现不增加限制，兼容现有自定义布局；默认文件布局覆写它。文件后端在任何无 Result 命名前须检查后端身份域并调用该能力，不依赖具体类型判断。运行期 active 仍须可表示为正 i64。
- rotate 的空结构优先返回 None，不检查下一 ID。非空且下一 ID 超出 Layout 或后端范围时返回 ResourceExhausted，owner 保持可用，不创建超界文件；默认最大 ID 不创建九位文件。成功返回精确旧结构句柄，不隐式归档。不增加取消保护，也不保证取消后 owner 自动失效；下一文件创建/刷新有 await，随后同步发布 active ID。
- 归档 prefix/suffix 按字面组合；默认 prefix 为空串、suffix 为 .archive，Some 空串覆盖默认。Some("checkpoint-"), None 对 ID 1 得 checkpoint-00000001.archive。拒绝 /、反斜杠、路径前缀和当前平台非法文件名。parse_archive_name 只解析自身标准归档名，不要求解析任意修饰名。
- archive 校验 owner 与非 active 身份。同源目标时源存在则无操作成功，不改名，重启仍作为 segment 恢复；不存在返回 NotFound。不同路径两者存在返回 Conflict，都不存在返回 NotFound，仅目标存在即成功，仅源存在才 rename。单 owner 且无旁路修改前提下，只保证同组参数重试，不搜索其他修饰目标，不新增身份元数据或内容比较；重启使用 recovered_closed 的新 owner 句柄与同组参数。
- scanner 面向单段稳定 &[u8]，借用输入正反扫描、零拷贝，不执行文件 I/O 或截断 mmap。构造全量验证有效连续前缀，不检查跨块序号。Strict 全段有效；RecoverActive 可丢弃损坏末块/半写/垃圾，无完整块 valid_end=0，保留前缀损坏必须失败。next 失败不推进，耗尽稳定，不建立位置数组。具体契约见 src/scan.rs。
- codec 配置接受任意 usize；编码和严格解码执行配置上限，尾界探测只按 V1 格式及 CRC 校验。恢复时，合法但超过配置上限的块会在保留前缀的严格校验中报错，不触发截断。V1 u32 BodyLen 与平台长度限制不变。跨块序号单调性由上层负责。
- durable 默认 true；文件数据和元数据刷新不证明父目录 create/rename 掉电耐久。错误结果可能不确定，不能盲目重试。

## 流式恢复接口

StreamingAppendLogBuilder 独立于 AppendLogBuilder：后端可只实现流式恢复。build_streaming 消耗 Builder，沿用 ReadOrder、BuildResult 与活动段修复语义，不接受连续切片 BlockDecoder。后端负责 envelope，业务 visitor 通过 StreamingBlockReader 异步拉取块内字节，按自己的格式决定每次读多少。正反向只改变段和块的交付顺序，块内始终正序。

build_streaming 是 unsafe 入口，由调用方通过外部协议保证独占；取消后仍须等底层操作及映射清理结束。文件后端在现有 FileAppendLogBuilder 上实现该 trait，用默认 V1 和只读 mmap，无需新的 Builder 类型；普通 build 和 build_mmap 保持不变。

业务解码只产生可丢弃的 Pending，不得发布当前块的业务结果；BlockVisitContext 提供 envelope 中的 BlockSeq。发布门槛见 src/storage.rs 的 StreamingLogVisitor::decode_block：文件 mmap 路径可复用对同一份稳定块字节（包含未消费 payload）的完整校验，不必复制余量或重复计算 CRC。关闭段首个回调前整段预检；活动段在回调前修复，不能把 I/O 或资源错误当坏尾。

文件后端计划用 BlockScanner 在稳定的只读映射上验证整段并定位块；倒序用 V1 尾部长度定位块头，块内仍正序交付。活动段需要截尾时先解除映射，再截断并刷新；若继续交付，重新映射并严格校验保留前缀，不沿用旧映射的验证结果。

已实现并验证：

- 文件 mmap 已覆盖双向交付、小缓冲短读与逻辑块尾、空库单次通知、关闭段预检零回调、活动段先修尾后回调、提前停止后仍恢复活动段，以及解码和提交失败不提交该块。物理提前 EOF、挂起读及读取余量失败属于需要底层读取的其他后端，mmap 路径不造不可达用例。
- 关闭段第二块损坏时，该段零回调；活动段修复后才回调。调用方独占日志，恢复和后续追加不考虑违反独占约定的旁路替换。
- 空库首次恢复：正序、倒序均在初始化并持久化空活动段后，以该段的稳定 key 恰好通知一次；不交付任何块，返回的 `recovered_closed` 为空，首次追加接续该活动段。
- 活动段开始修复前，探测或校验遇到 I/O、配置或资源错误，或坏块后仍有完整块时，断言报错且原段字节不变。截断已生效、随后刷新失败时，断言报错且不交付活动段（包括空段通知），不要求恢复原字节。提交失败不回滚已发布结果。
- 文件 mmap 路径走查逆向定位、完整 CRC 校验及向业务缓冲复制的边界，不增设整块缓冲。

## 关闭段 CRC 跳过接口

`ClosedSegmentCrc` 只作用于已关闭段，默认 Verify；显式 Skip 时省略块 CRC 比较，仍校验结构、长度、字段和块边界，活动段保持严格。自定义 `BlockDecoder` 通过可选能力 trait `CrcSkippableBlockDecoder` 提供 `decode_forward_without_crc`、`decode_backward_without_crc` 和 `find_last_complete_without_crc`，并由 `BlockDecoder::as_crc_skippable` 暴露；默认返回 None。未实现该能力的 decoder 请求 Skip 时在文件 I/O 和回调前返回 Unsupported。内置 V1 的严格入口不变，Skip 交付的 payload 可能已损坏。三个文件恢复入口均已接入该策略：`build` 和 `build_mmap` 查询传入的 decoder，`build_streaming` 使用内置 V1。关闭段在首个回调前按所选策略预检整段，不允许截尾。

CRC-01/CRC-02 已验收：固定 nightly 下格式检查和全目标编译通过；137 个集成测试全部通过，覆盖三个入口正反向恢复、关闭段结构损坏、活动段严格校验及自定义 decoder 的能力查询；独立实现审查和 zcode-lint 均通过。

## 技术路径与边界

文件后端提供显式 unsafe FileAppendLogBuilder::build_mmap。普通安全 build 保留整段缓冲读取。映射入口将独占义务集中在调用方，映射使用 pi_async_fs 的只读接口；仅借用映射运行 BlockScanner，不建立块位置数组，不在失败时回退整段堆读取。截断只在解除映射后执行，回调只在修复完成后执行。两种文件入口都正向预检关闭段；mmap 双向交付都会重新调用 decoder，活动段修复后可能再次预检，后续错误不撤销回调或截断。默认 V1 损坏样本覆盖预检失败零回调；自定义 decoder 故障注入覆盖交付失败保留先前回调。取消时底层映射清理可能继续，清理结束前不得释放独占保障。

原生 async trait 与泛型静态分发，不引入 BoxFuture 或异步 trait 宏；不以 trait object 为当前目标。文件实现基于 pi_async_fs 的 LocalFileNamespace 与 FileIo，不绑定运行时；现有集成测试由 Tokio 驱动。

同一物理 root 只能有一个 owner；多任务共享 Arc<FileAppendLog<_>>。库不检测重复 build，调用方排除其他进程、owner、旁路 I/O 和路径别名。operation 锁仅在单 owner 内协调。

芯与芯零依赖。文件恢复经 BlockDecoder 壳使用格式能力；扫描也仅依赖公开 decoder 与独立共享定义。每个芯是配对壳的私有子模块，配对函数使用委托所需的 pub(super)，私有表示不穿越公共边界。

V1 字节布局、CRC 覆盖和长度上限见 src/format.rs；默认 codec 不额外限制 Payload，Flags 为零、Magic 为 pial。版本变化显式选择 decoder；不在同一 Version 内临时扩展固定头。压缩、加密、远端幂等和对象发布协议不属于本次范围。

## 实现与验证现状

AL-01～AL-06 已完成，dev-impl 状态为 FLOW_COMPLETE；已确认契约保持不变，没有遗留业务桩。

- 通用解码视图：DecodedBlock::new 已实现 encoded 非空、payload 实际子切片归属（含空子切片边界）和非零序号检查，flags 原样保留，不强加 V1 或 CRC。tests/decoded_block_test.rs 覆盖非 V1 外部 decoder、无复制借用、非法输入及边界。
- 扫描：scan_inner 已实现构造时全量验证有效前缀、正反向零拷贝遍历和有效边界。tests/block_scanner_test.rs 覆盖顺序/偏移、借用地址、空输入、损坏末块/半写/垃圾、中间损坏、非单调序号、稳定耗尽，以及故障 decoder 下失败不推进。
- 文件 build 与布局：默认八位身份域、后端正 i64 范围和命名前 Layout 校验、直属路径校验、发现与活动尾部恢复；visitor 停止后跳过未读关闭段，仍完成活动段恢复。tests/file_build_contract_test.rs 及恢复测试覆盖相关契约，自定义宽 ID 行为保留。
- 轮转：已实现刷新、空结构优先、非空下一 ID 校验、独占创建与刷新后发布。tests/file_rotate_contract_test.rs 覆盖身份耗尽后 owner 可用、不生成九位默认文件、精确旧身份和共享 owner 串行化。
- 归档：DefaultFileLayout 已实现字面修饰、缺省/显式空与非法名校验；自定义 Layout 的默认行为仍是 None/None 使用标准名，显式修饰返回 Unsupported，需支持时覆写。archive 已实现 owner 校验、同路径无操作、不同路径存在性矩阵和同组参数重试。tests/file_archive_contract_test.rs 覆盖这些行为及重启后的新 owner 句柄。
- 既有交接项已落实：tests/append_stream_test.rs 的首 chunk 前取消场景只 build 一次并复用同一 Arc owner，验证取消后仍可追加及精确字节；tests/default_codec_test.rs 覆盖默认接受超过 64 MiB 的块，以及显式上限仍有效。追加、恢复、冲突、取消和共享 owner 并发测试全部通过。

历史 AL-01～AL-06 验证：cargo fmt --check、cargo check --all-targets --offline -j1 --quiet、cargo test --offline -j1 --quiet 全部通过；117 个集成测试 0 失败，单元测试与文档测试各 0 个。

本轮实现验证：cargo fmt --all -- --check、cargo check --locked --offline --all-targets -j 1、cargo test --locked --offline -j 1 --quiet 和 cargo doc --locked --offline --no-deps -j 1 均通过；131 个集成测试 0 失败，其中 7 个为文件后端流式恢复用例。测试临时目录使用 D 盘的 target/zcode-test-temp。zcode-lint 使用固定 nightly-2026-07-14-x86_64-pc-windows-msvc 与 Dylint 6.3.2 复跑通过（0 诊断），壳芯规则已完成机械复核。

验证限制：文件 flush 和 rename 不证明父目录 create/rename 的掉电耐久。当前测试未能确定性注入底层 flush 故障、精确取消时点，以及 rename 已提交但返回错误的情形；相关分支与语义仅经源码核对，不能宣称这些边界已动态验证。已有取消场景测试通过不等于覆盖全部精确取消时点。

## 兼容迁移

既有 0.1 → 0.2 迁移仍适用：Layout 改用 segment_name/archive_name，AppendLog 移除 Block 关联类型，追加采用 DetachableWriteBuffer 并增加 append_stream，错误统一 pi_result::Result。archive 为 archive(closed, prefix, suffix)，旧单参调用迁为 archive(closed, None, None)。新增 Layout 校验方法有默认实现，现有自定义布局无需新增方法；默认布局新增覆写及修饰委托。0.4 → 0.5 的 archive 参数迁移见 README.md。
