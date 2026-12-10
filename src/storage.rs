//! 与存储介质无关的追加日志接口和共享公共类型。

#[path = "storage_inner.rs"]
mod storage_inner;

use core::future::Future;

use crate::format::BlockDecoder;

/// 控制单次追加操作的选项。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppendOptions {
    /// 是否要求成功返回前跨越实现定义的持久化屏障。
    ///
    /// 为 `true` 时，只有完整数据块及恢复该数据块所需的元数据均已跨越实现文档中
    /// 声明的持久化边界，`append` 才能返回 `Ok(_)`。文件存储通常需要同步相关数据
    /// 和元数据；远端存储则需要取得其耐久模型所定义的确认。此选项不承诺超过底层
    /// 介质或服务自身耐久模型的能力。
    ///
    /// 为 `false` 时，实现可以在完整数据块进入易失性缓冲后确认成功，但数据块的完整
    /// 可见性以及错误结果不确定的契约保持不变。
    pub durable: bool,
}

impl Default for AppendOptions {
    /// # 用途
    ///
    /// 默认要求跨越持久化屏障后才确认追加成功。
    fn default() -> Self {
        Self::default_inner()
    }
}

/// Builder 初始化期间访问已提交历史数据块的顺序。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadOrder {
    /// 从最旧的数据块到最新的数据块访问已提交历史。
    Forward,
    /// 从最新的数据块到最旧的数据块访问已提交历史。
    Backward,
}

/// 追加日志初始化期间接收历史数据块的访问器。
///
/// 本访问器用于 `AppendLogBuilder::build`；流式历史恢复使用 `StreamingLogVisitor`。
/// 运行期 `AppendLog` 不提供读取操作。
pub trait AppendLogVisitor {
    /// 访问一个已提交的历史数据块及其物理结构边界上下文。
    ///
    /// block 和 `context.structure_key` 只保证在本次 visit 调用期间有效；Visitor 若要在
    /// 返回后继续使用数据或 key，必须自行复制。active 和 closed 都提供 key，但 active
    /// 不因此成为可归档的 `Closed` 句柄。
    /// Builder 不会把整个历史恢复结果以 `Vec<Vec<u8>>` 的形式交给 Visitor。
    ///
    /// `context.is_first_in_structure` 表示当前 block 是所属物理结构的第一个 block；
    /// `context.is_last_in_structure` 表示当前 block 是所属物理结构的最后一个 block。
    ///
    /// 返回 `Ok(false)` 表示继续读取；返回 `Ok(true)` 表示成功停止历史读取：不再回调
    /// visitor，也不再读取尚未开始读取的关闭结构。Builder 仍须完成活动结构的必要恢复，
    /// 才能返回可追加的 storage。返回 `Err(_)` 则使 build 失败，并将错误返回给调用方。
    fn visit(&mut self, block: &[u8], context: BlockVisitContext<'_>) -> pi_result::Result<bool>;

    /// 通知 visitor：活动结构恢复完成，但没有任何完整块。
    ///
    /// 结构创建时为空、原先为空或截断后为空均适用；关闭结构不触发此回调。
    /// `structure_key` 使用与 `visit` 相同的稳定 key，只在本次调用期间有效。
    /// 返回值语义与 `visit` 相同；默认继续读取，不向 `visit` 传递虚构数据块。
    fn visit_empty_active(&mut self, _structure_key: &str) -> pi_result::Result<bool> {
        Ok(false)
    }
}

/// 描述历史数据块在物理结构边界上的访问上下文。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockVisitContext<'a> {
    /// 当前物理结构在同一逻辑日志范围内的稳定 key，与读取方向及 active/closed 状态无关。
    ///
    /// 借用只保证在本次 visit 调用期间有效；长期保存时必须复制。跨日志使用
    /// `(log_identity, key)` 区分；字符串不提供归档授权。
    pub structure_key: &'a str,

    /// 日志 envelope 中的非零块序号；不是物理偏移，也不保证跨块递增。
    pub block_seq: u64,

    /// 当前数据块是否是所属物理结构中的第一个数据块。
    ///
    /// 单 block 物理结构中，该字段与 `is_last_in_structure` 同时为 `true`。
    pub is_first_in_structure: bool,

    /// 当前数据块是否是所属物理结构中的最后一个数据块。
    ///
    /// 该字段描述 block 在物理结构中的事实位置，不随 Forward 或 Backward 读取顺序改变。
    pub is_last_in_structure: bool,
}

/// 追加日志物理结构的命名与发现策略。
///
/// 此 trait 只负责结构身份与活动、已封闭、归档资源名称之间的映射，以及从资源名称
/// 解析结构身份。它不负责列举资源、创建资源、写入数据、轮转或决定归档时机，因此
/// 文件、网络和对象存储后端都可以使用同一抽象并提供各自的名称类型与命名规则。
pub trait Layout: Send + Sync {
    /// 后端用于区分物理结构的稳定身份类型。
    type StructureId: Clone + Ord + Send + Sync + 'static;

    /// 后端资源名称类型，例如文件路径、对象键或远端流名称。
    type Name: Clone + Send + Sync + 'static;

    /// 校验 structure_id 是否在本布局可命名的身份域内；不生成名称、不执行 I/O。
    /// 不支持的身份返回 ResourceExhausted；默认实现声明不额外限制身份域，保持自定义布局兼容。
    /// 后端仍须检查自身身份范围，并在调用无 Result 命名函数前调用此能力；不得判断布局具体类型。
    fn validate_structure_id(&self, _structure_id: &Self::StructureId) -> pi_result::Result<()> {
        Ok(())
    }

    /// 返回指定身份的 segment 资源名称。structure_id 须已通过 validate_structure_id，
    /// 并满足具体布局声明的合法身份前提；本函数不负责报告超界错误。
    fn segment_name(&self, structure_id: &Self::StructureId) -> Self::Name;

    /// 返回指定身份的标准归档名称；structure_id 的合法性前提同 segment_name。
    fn archive_name(&self, structure_id: &Self::StructureId) -> Self::Name;

    /// # 用途
    ///
    /// 根据 structure_id 和可选 prefix/suffix 生成归档目标。
    /// 两者为 None 时必须与 archive_name 一致；显式空字符串不等同于 None。
    /// prefix 是自带分隔符的字面前缀，suffix 是自带扩展名的字面后缀；不自动补任何字符。
    /// 默认文件布局按 prefix.unwrap_or(空串) + 八位 ID + suffix.unwrap_or(".archive") 组合。
    /// 例如 Some("checkpoint-"), None 生成 checkpoint-00000001.archive（ID 为 1）。
    /// structure_id 须满足当前布局身份域；后端调用前须经 validate_structure_id 校验。
    /// 拒绝 /、反斜杠、路径前缀及当前平台非法文件名；非法输入返回 InvalidInput。
    /// 允许生成与 segment 同名的目标；生成名称不代表已执行归档。
    /// parse_archive_name 只负责 Layout 自身的标准归档名，不要求解析任意修饰名。
    /// 默认方法仅支持 None/None；任一显式修饰（包括 Some 空串）返回 Unsupported。
    /// 自定义 Layout 需要显式修饰时必须覆写；DefaultFileLayout 已覆写并委托其配对芯。
    fn archive_name_with_affixes(
        &self,
        structure_id: &Self::StructureId,
        prefix: Option<&str>,
        suffix: Option<&str>,
    ) -> pi_result::Result<Self::Name> {
        storage_inner::default_archive_name(self, structure_id, prefix, suffix)
    }

    /// 尝试从 segment 资源名称解析稳定身份。
    ///
    /// 名称不属于当前布局，或名称格式不合法时返回 None。
    fn parse_segment_name(&self, name: &Self::Name) -> Option<Self::StructureId>;

    /// 尝试从 Layout 自身的标准归档结构资源名称解析稳定身份。
    /// 不要求识别 archive_name_with_affixes 生成的任意修饰名。
    ///
    /// 名称不属于当前布局，或名称格式不合法时返回 None。
    fn parse_archive_name(&self, name: &Self::Name) -> Option<Self::StructureId>;
}

/// 具有稳定结构 key 的已封闭结构句柄。
///
/// key 在同一逻辑日志范围内唯一，owner 重建和归档不改变它；跨不同日志、不同 root
/// 或删除重建不保证唯一，外部应使用 `(log_identity, key)`。key 用于关联恢复历史与
/// 业务元数据，不是归档授权，也不能据此构造句柄。
/// `log_identity` 由调用方持久维护；同一日志的 owner 重建沿用它，删除重建应更新它。
/// Debug 输出只用于诊断，不是持久身份或序列化协议。
pub trait ClosedStructure: Clone + Send + Sync + 'static {
    /// 返回该物理结构的稳定 key；借用生命周期绑定到此句柄。
    fn structure_key(&self) -> &str;
}

/// 已完成初始化的只追加数据块日志。
///
/// 实现可以安全地在线程间移动或共享；具体实现必须定义并保持其 owner 生命周期内的
/// 操作串行化语义。文件后端要求调用方在多任务间共享同一个 `Arc<FileAppendLog<_>>`，
/// 而不是对同一 root 重复 build。历史读取仅在 Builder 初始化阶段可用。
pub trait AppendLog: Send + Sync {
    /// 已通过 `rotate` 封闭、可在业务条件满足后交给 `archive` 的结构句柄。
    ///
    /// 上层可通过 `ClosedStructure::structure_key` 关联业务元数据，但不应依赖句柄内部
    /// 表示、文件名或路径。key 不能替代句柄授权。句柄将哪一个结构可以归档与何时
    /// 归档分离，具体实现可限制句柄只能由产生它的 owner 归档。
    type Closed: ClosedStructure;

    /// 追加一个完整数据块。
    ///
    /// 返回 `Ok(active_size)` 表示整个数据块已按照 `options` 成功接受，返回值是
    /// 该次追加完成时接收此数据块的活动物理目标大小。追加操作本身绝不自动轮转，
    /// 上层根据该大小及自身策略决定是否以及何时调用 `rotate`。
    ///
    /// 该大小是追加在线性化完成时的瞬时值；返回后，并发追加或轮转可以立即改变当前
    /// 活动物理目标及其大小。
    ///
    /// 返回 `Err(_)` 时，上层不可确认该数据块是否已经提交，必须把结果视为不确定，
    /// 不能据此盲目重试。成功调用的持久化边界由 `AppendOptions::durable` 定义。
    async fn append<'a, B>(&'a self, block: B, options: AppendOptions) -> pi_result::Result<u64>
    where
        B: pi_async_fs::DetachableWriteBuffer + Send + 'a,
        B::Detached: Send,
        B::Recovery: Send + 'a;

    /// 依次追加流中产生的非空数据块，并将整个流视为一个逻辑 block。
    ///
    /// 空流或全部为空 chunk 的流返回 `InvalidInput`，且不修改活动结构。首个非空
    /// chunk 的首次底层 append 开始前，stream 错误或 Future 取消也不使 owner 失效；这类失败没有文件副作用。首次底层 append
    /// 开始后，任何后续 stream 错误、append/flush/byte_len 错误或取消都可能留下部分前缀，
    /// 并只使当前 owner 进入 `InvalidState`。该状态不写入共享 namespace，也不影响其它实例；
    /// 调用方应丢弃当前 owner 并按恢复规则重新 build。
    ///
    /// 返回 `Err(_)` 时，上层不可确认完整逻辑 block 是否已提交，不能盲目重试。
    async fn append_stream<'a, S, B>(
        &'a self,
        stream: S,
        options: AppendOptions,
    ) -> pi_result::Result<u64>
    where
        S: futures_core::Stream<Item = pi_result::Result<B>> + Send + 'a,
        B: pi_async_fs::DetachableWriteBuffer + Send + 'a,
        B::Detached: Send,
        B::Recovery: Send + 'a;

    /// 结束当前活动物理追加目标，并创建或选择新的活动目标。
    ///
    /// 当前活动结构非空时，返回的 `Some(Closed)` 句柄精确指向刚刚封闭的结构。
    /// 当前活动结构为空时，返回 `Ok(None)`，并保持当前空活动结构，避免产生空结构链。
    /// 此操作不归档已封闭结构；归档是独立的显式步骤。返回错误时，调用方不能假定轮转
    /// 一定已完成或一定未发生。
    /// 文件后端先判断空结构；空结构即使 ID 已达上限也返回 None。非空且下一 ID 超过
    /// 后端或 Layout 身份域时返回 ResourceExhausted，owner 保持可用，不创建超界资源。
    /// 不增加取消保护，也不保证取消后 owner 自动失效。
    async fn rotate(&self) -> pi_result::Result<Option<Self::Closed>>;

    /// 归档指定的已封闭物理结构。
    ///
    /// 该结构必须由本实例的 `rotate` 返回，或由创建本实例的 build 返回的 `recovered_closed`
    /// 提供，且不能是当前活动结构。文件后端还会校验 owner 绑定；旧 owner 的句柄不能交给
    /// 重新 build 后的新 owner。归档时机由上层业务决定，例如多个日志都完成索引落地、B+ 树根快照发布或 LSM manifest 提交之后。
    /// 返回错误时，调用方不能假定归档是否完成。
    /// prefix 和 suffix 仅修饰 Layout 生成的归档名，不能改变稳定结构身份。
    /// 同一次归档重试必须使用同一组修饰参数；None/None 保持默认名称。
    /// 轮转成功后可立即调用；重启由 recovered_closed 提供新 owner 句柄再归档。
    /// prefix 自带分隔符、suffix 自带扩展名，按字面组合，不自动补字符。
    /// 文件后端在单 owner 且无旁路修改前提下，只保证同组参数重试，不搜索其他修饰目标。
    /// 源目标同路径时：源存在则无操作成功，不改名，重启仍按 segment 恢复；不存在返回 NotFound。
    /// 不同路径时：两者存在返回 Conflict；都不存在返回 NotFound；仅目标存在即成功，
    /// 不增加身份元数据或内容比较；仅源存在才 rename。布局/I/O 错误传播。
    async fn archive(
        &self,
        closed: Self::Closed,
        prefix: Option<&str>,
        suffix: Option<&str>,
    ) -> pi_result::Result<()>;
}

/// 一次性 Builder 成功恢复后的结果。
pub struct BuildResult<S>
where
    S: AppendLog,
{
    /// 已完成恢复并可继续追加的存储实例。
    pub storage: S,

    /// 重启时发现的已封闭但尚未归档的结构句柄；不证明各结构的内容已经读取或校验。
    ///
    /// 上层根据自身 checkpoint、快照或 manifest 状态决定何时逐个调用 archive。
    pub recovered_closed: Vec<S::Closed>,
}

/// 恢复历史并返回已初始化追加日志的一次性 Builder。
///
/// 消耗 `self` 可确保历史恢复只发生在初始化阶段。实现可直接使用原生异步 I/O，
/// 无需装箱 Future。
///
/// 文件后端采用单 owner 模型：Builder 不使用全局 registry 协调重复 Builder 或运行期实例，
/// 也不检测或拒绝重复 build。调用方必须在初始化及返回 storage 的整个生命周期内排除同一
/// 物理 root 的其它 owner、其它进程、绕过本 crate 的文件操作和 locator 别名。
pub trait AppendLogBuilder: Send {
    /// 此 Builder 初始化后产生的追加日志存储类型。
    type Storage: AppendLog;

    /// 使用 `decoder` 按照 `order` 读取已提交历史、调用 `visitor`，并完成存储初始化。
    ///
    /// Builder 必须使用严格 decoder 校验已读取的结构。归档结构不参与正常恢复。
    /// 活动结构仅在文件尾部存在连续半写或垃圾字节时才允许截断到已校验的连续完整边界；
    /// 活动结构保留前缀损坏、或已读取的关闭结构损坏，都须返回错误。
    /// 如果恢复后的活动结构没有完整块，且 visitor 尚未停止，则在该结构的遍历位置调用
    /// 一次 `AppendLogVisitor::visit_empty_active`；倒序时先于关闭结构的任何回调。
    /// Visitor 返回 `Ok(true)` 后停止历史读取，跳过尚未读取的关闭结构；活动结构即使
    /// 尚未读取也须完成校验、必要截断及持久化，期间不再回调 visitor。成功结果包含
    /// storage 和所有已发现的未归档关闭结构句柄，包含被跳过的结构。
    async fn build<D, V>(
        self,
        decoder: &D,
        order: ReadOrder,
        visitor: &mut V,
    ) -> pi_result::Result<BuildResult<Self::Storage>>
    where
        D: BlockDecoder + Send + Sync,
        V: AppendLogVisitor + Send;
}

/// 当前日志块内的业务字节流，不包含日志 envelope。
/// 每个 reader 只读一个块，且块内始终从首字节向末尾读取。
pub trait StreamingBlockReader: Send {
    /// # 用途
    ///
    /// 将当前块的后续业务字节读入 buf，成功时返回并推进实际读取字节数。
    /// 允许短读；Ok(n) 保证 n 不超过 buf.len()，只交付 buf[..n]。
    /// buf 非空且返回零表示已到逻辑块尾，不表示完整性验证通过；底层提前 EOF 是错误。
    /// buf 为空时返回零，不执行 I/O 或推进。分片不保证与写入分片对齐。
    ///
    /// 首次读取错误终止当前块。已开始但未完成的读取被取消也终止当前块；取消后缓冲区
    /// 内容和读进度不保证，禁止重试。后端须保留终止状态，即使 visitor 隐去错误或
    /// 取消并返回成功，也必须使 build 失败，不得提交当前块。
    fn read<'a>(
        &'a mut self,
        buf: &'a mut [u8],
    ) -> impl Future<Output = pi_result::Result<usize>> + Send + 'a;
}

/// 流式历史访问器：异步解码业务字节，在框架确认块完整后提交解码结果。
/// 每块先调用 decode_block，只有验证通过才调用 commit_block；回调不并发执行。
pub trait StreamingLogVisitor: Send {
    /// 尚未通过该块完整性验证的业务结果；验证或读取失败时由框架丢弃。
    type Pending: Send;

    /// # 用途
    ///
    /// 使用 reader 按业务格式选择读取长度；context 提供块序号和物理位置。
    /// reader 和 context 仅在本次回调期间借用，块内顺序不随遍历方向改变。
    /// visitor 不得在此阶段发布当前块的业务结果；可生成验证失败时能丢弃的临时结果，
    /// 并在框架验证通过后由 commit_block 发布。允许提前结束读取；只有框架已对
    /// 同一份保持稳定的块字节完成完整性验证时，才可跳过读取余量与重复校验；否则
    /// 必须读完余量并验证通过后才可提交。读取失败或在途读取被取消仍禁止提交，
    /// 即使该块已经预检通过。回调失败中止恢复，不提交当前块。
    fn decode_block<'a, R>(
        &'a mut self,
        context: BlockVisitContext<'a>,
        reader: &'a mut R,
    ) -> impl Future<Output = pi_result::Result<Self::Pending>> + Send + 'a
    where
        R: StreamingBlockReader + 'a;

    /// # 用途
    ///
    /// 消耗已通过块验证的 pending，允许发布业务结果。
    /// 返回 true 表示在块间停止后续交付，false 表示继续。
    /// 错误或取消可能已发布部分结果；恢复不返回 storage，也不回滚任何已发布结果。
    fn commit_block(
        &mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = pi_result::Result<bool>> + Send + '_;

    /// # 用途
    ///
    /// 通知恢复后的活动段没有完整块；structure_key 仅在本次回调期间借用。
    /// 关闭段不通知。默认继续；返回 true 停止后续交付，错误中止恢复。
    fn visit_empty_active<'a>(
        &'a mut self,
        _structure_key: &'a str,
    ) -> impl Future<Output = pi_result::Result<bool>> + Send + 'a {
        storage_inner::continue_empty_active()
    }
}

/// 支持异步流式恢复的一次性 Builder，独立于连续切片恢复接口。
/// 后端按其支持或配置的日志格式处理 envelope；不要求实现 AppendLogBuilder。
pub trait StreamingAppendLogBuilder: Send {
    /// 恢复成功后可继续追加的存储实例类型。
    type Storage: AppendLog;

    /// # 用途
    ///
    /// 消耗 self 完成必要恢复，并按 order 串行驱动 visitor。
    /// order 决定段与块的顺序，块内业务字节始终正序；归档段不参与恢复。
    /// 后端不得依赖整段或整块大小的堆缓冲，也不得为倒序保存全量块位置。
    ///
    /// 预检、修复和交付基于同一份稳定数据；修复只允许移除已确认的坏尾。
    /// 倒序需要能逆向定位块，再按正序读取块内字节。无法满足请求的能力时返回 Unsupported，
    /// 不得静默改成正序或整段缓冲。不要求检测或处理违反独占约定的旁路替换。
    ///
    /// 每个开始读取的关闭段须在该段首个回调前整段校验；该段损坏时不得回调其中任何块。
    /// 活动段须先验证将保留的连续前缀，再执行必要修复及持久化，随后才允许回调。
    /// 只有格式判定为连续坏尾（如半写、垃圾或损坏末块）才可舍弃；I/O 失败、超出配置或
    /// 资源预算及保留前缀损坏均须报错，不得据此截断。
    /// 未发现任何未归档段时，须先初始化并持久化同一逻辑日志的空活动段；
    /// 其 key 采用该后端的稳定结构 key，后续追加接续该活动段。
    /// 新建为空、原先为空或修复后为空的活动段，均在其遍历位置调用一次
    /// `StreamingLogVisitor::visit_empty_active`；倒序时先于关闭段。
    /// 停止交付后跳过未读关闭段，但仍须恢复活动段，不再回调 visitor。
    ///
    /// 读取、格式校验或回调失败时返回错误；取消不返回 storage。
    /// 失败或取消不回滚已完成的修复或已发布的业务结果。
    /// 成功返回接续本次恢复日志的可追加 storage，以及所有已发现的未归档关闭段句柄，
    /// 包含被跳过的段。
    ///
    /// # Safety
    ///
    /// 调用方须从调用开始独占同一逻辑日志，排除其他 owner、进程、旁路句柄和路径别名
    /// 对恢复所依赖的底层对象的修改、截断或替换。visitor 也不得绕过后端修改这些对象。
    /// 失败或取消后须维持独占，直至所有底层操作、映射及其清理结束。调用方须通过
    /// 外部独占协议控制移交；丢弃 Future 不代表清理完成，也不授权移交。
    /// 成功返回后，使用 storage 期间仍须独占该逻辑日志，以保证追加一致性。
    /// 实现方可依赖这些前提使用只读映射，不得给泛型调用方增加未在此声明的安全前提。
    fn build_streaming<'a, V>(
        self,
        order: ReadOrder,
        visitor: &'a mut V,
    ) -> impl Future<Output = pi_result::Result<BuildResult<Self::Storage>>> + Send + 'a
    where
        Self: Sized + 'a,
        V: StreamingLogVisitor + 'a;
}
