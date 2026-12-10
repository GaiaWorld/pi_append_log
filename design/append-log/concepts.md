# 追加日志概念

## 数据与身份

- **Payload**：业务内容；本库不解释 GKV、索引或 manifest 数据。
- **block / envelope**：一次追加的完整编码单位；V1 包含双 BodyLen、Magic、Version、Flags、BlockSeq、Payload 与 CRC32。字段和校验契约以 src/format.rs 为准。
- **BlockSeq**：非零逻辑块序号，由上层分配，恢复时通过 BlockVisitContext 交付；成功追加顺序应严格递增但允许空洞。现有 codec 只校验非零，文件日志不分配或验证跨块单调性。
- **StructureId**：物理结构身份，与 BlockSeq 无关；文件后端使用非零 u64，运行期 active 必须可表示为正 i64。默认文件布局固定八位，ID 范围为 1..=99_999_999；自定义 Layout 与稳定 key 不受八位文件名限制。
- **structure_key**：文件后端至少八位十进制 ID；宽 ID 不截断，不包含 root、owner 或归档修饰。跨日志关联使用调用方持久维护的 (log_identity, key)。key 不是归档授权。

## 结构生命周期

- **segment**：未归档资源；发现的最大 segment ID 是 active，其余为 closed，允许缺号。
- **active**：可继续追加的物理结构；只有 build 可恢复并截断其不完整尾部。
- **closed / FileClosed**：封闭结构及绑定 owner 的归档句柄；来自 rotate 或本次 build 的 recovered_closed。
- **archive**：同一 namespace 内 rename 后的资源；不参与正常恢复或下一 ID 分配。不支持跨盘 copy。
- **同路径归档**：目标名称等于源 segment 名称时，源存在即无操作成功，不改变资源名或恢复分类；重启仍作为 segment 恢复。该成功不意味着资源变成 archive。
- **归档修饰**：prefix 自带分隔符，suffix 自带扩展名，按字面组合，不自动补字符；默认文件布局缺省前缀为空、缺省后缀为 .archive，显式空字符串覆盖缺省值，允许生成与 segment 同名的目标。不改变稳定 key；标准归档名解析不承担任意修饰名解析。

## 所有权与恢复

- **owner**：一次 build 产生的运行期身份。同 root 的并发任务共享同一个 Arc<FileAppendLog<_>>；旧 owner 的句柄不能授权新 owner。
- **namespace**：本地资源范围和 I/O 语境，不提供跨实例锁或失效传播。调用方负责排除其他 owner、进程、旁路 I/O 与路径别名。
- **Invalid**：当前 owner 不可继续使用的状态；已写前缀不回滚，应丢弃 owner 并重新 build。
- **visitor**：初始化期间消费完整编码块与物理首尾事实；恢复后为空的活动段有独立通知。成功停止后不再回调或读取未读关闭段，活动段仍须完成恢复。字节和 key 仅本次调用有效。
- **scanner**：已实现对单段稳定 &[u8] 的零拷贝正反遍历，构造时全量验证有效前缀，返回位置与有效边界；不校验跨块序号，不建立块位置数组，不修复文件、不解释 payload。
- **有效前缀**：Strict 要求整段有效；RecoverActive 可丢弃损坏末块、半写或垃圾，无完整块时 valid_end=0；保留前缀损坏失败。next 失败不推进，耗尽稳定。
- **布局身份域**：Layout::validate_structure_id 声明可命名身份范围；默认实现不额外限制，自定义布局兼容。文件后端须先检查自身范围并调用该能力，再调用无 Result 命名方法；默认八位上限不限制稳定 key。
