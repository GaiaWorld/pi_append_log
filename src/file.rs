//! 使用异步文件命名空间的追加日志实现和默认布局。

#[path = "file_inner.rs"]
mod file_inner;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use futures_core::Stream;
use pi_async_fs::{
    CreateTargetEvidence, FileAccessMode, FileFlushMode, FileIo, FileNamespace, LocalFileNamespace,
    ReadGrowthLimit,
};
use pi_result::ClassifyErrorKind;

use crate::format::BlockDecoder;
use crate::storage::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, BlockVisitContext, BuildResult, ClosedStructure,
    Layout, ReadOrder,
};

/// 固定八位十进制文件名的默认布局，合法结构 ID 为 1..=99_999_999。
/// 无 Result 的命名方法要求合法 ID；后端须先经 Layout::validate_structure_id 检查。
/// 自定义布局与稳定 key 不受此八位限制；身份域校验与归档修饰能力均已实现。
#[derive(Clone)]
pub struct DefaultFileLayout {
    /// 本 owner 独占的绝对根目录；生命周期内保持稳定。
    root: PathBuf,
}

impl DefaultFileLayout {
    /// 创建指定目录下的默认布局。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Layout for DefaultFileLayout {
    type StructureId = u64;
    type Name = PathBuf;

    /// structure_id 必须为 1..=99_999_999，否则返回 ResourceExhausted；无 I/O 副作用。
    fn validate_structure_id(&self, structure_id: &u64) -> pi_result::Result<()> {
        file_inner::validate_default_structure_id(structure_id)
    }

    /// structure_id 须为合法八位非零 ID；返回 root 下恰好八位的 segment 路径。
    fn segment_name(&self, structure_id: &Self::StructureId) -> Self::Name {
        file_inner::segment_name(self, structure_id)
    }

    /// structure_id 须为合法八位非零 ID；返回标准 .archive 路径。
    fn archive_name(&self, structure_id: &Self::StructureId) -> Self::Name {
        file_inner::archive_name(self, structure_id)
    }

    /// structure_id 须合法；prefix/suffix 的字面组合、缺省和非法名称规则见 Layout 同名方法。
    /// 返回 root 的直属目标；非法修饰返回 InvalidInput，无 I/O 副作用，允许与 segment 同名。
    fn archive_name_with_affixes(
        &self,
        structure_id: &u64,
        prefix: Option<&str>,
        suffix: Option<&str>,
    ) -> pi_result::Result<PathBuf> {
        file_inner::archive_name_with_affixes(self, structure_id, prefix, suffix)
    }

    /// name 必须是 root 的直属八位非零纯数字文件名，否则返回 None；无 I/O。
    fn parse_segment_name(&self, name: &Self::Name) -> Option<Self::StructureId> {
        file_inner::parse_segment_name(self, name)
    }

    /// 只解析自身标准八位非零 ID.archive 直属名称，不要求识别任意修饰名。
    fn parse_archive_name(&self, name: &Self::Name) -> Option<Self::StructureId> {
        file_inner::parse_archive_name(self, name)
    }
}

/// root/layout/id 为待使用的命名上下文；先检查后端与布局身份域，再生成并验证直属路径。
/// 超界返回 ResourceExhausted，路径非法返回 InvalidInput；失败不生成超界名称或执行 I/O。
fn validate_layout_paths_for_id<L>(root: &Path, layout: &L, id: u64) -> pi_result::Result<()>
where
    L: Layout<StructureId = u64, Name = PathBuf>,
{
    file_inner::validate_layout_paths_for_id_impl(root, layout, id)
}

/// structure_id 为文件身份；返回至少八位的稳定 key，宽 ID 不截断，无 I/O。
/// key 不包含路径、owner 或归档后缀；默认文件名的八位上限不限制此 key。
fn structure_key(structure_id: u64) -> String {
    file_inner::structure_key_impl(structure_id)
}

/// 已封闭文件的归档句柄。
///
/// 句柄由产生它的 owner 归档；同一 owner 的 `Arc<FileAppendLog<_>>` 克隆仍属该 owner。
/// 稳定 key 是至少八位的十进制结构 ID，不含 root、owner 或归档后缀；自定义 Layout
/// 的资源命名不影响此规范，宽于八位的 ID 保留完整数字。owner 重建和归档不改变 key，
/// 但不同 root 或删除重建可能重复，外部应使用 `(log_identity, key)`。key 不能构造
/// `FileClosed` 或授权归档；旧 owner 的句柄即使 key 相同仍会被新 owner 拒绝。
pub struct FileClosed {
    /// 进程内归档授权身份；重建后更换，不影响稳定 key。
    owner: Arc<OwnerToken>,
    /// 已封闭结构的非零物理身份。
    structure_id: u64,
    /// 至少八位十进制稳定 key，不含路径或归档修饰。
    structure_key: String,
}

impl Clone for FileClosed {
    fn clone(&self) -> Self {
        Self {
            owner: Arc::clone(&self.owner),
            structure_id: self.structure_id,
            structure_key: self.structure_key.clone(),
        }
    }
}

impl std::fmt::Debug for FileClosed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FileClosed")
            .field("structure_id", &self.structure_id)
            .finish()
    }
}

impl PartialEq for FileClosed {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner) && self.structure_id == other.structure_id
    }
}

impl Eq for FileClosed {}

impl ClosedStructure for FileClosed {
    fn structure_key(&self) -> &str {
        &self.structure_key
    }
}

struct OwnerToken;

/// 文件追加日志的初始化 Builder。
///
/// root 必须是绝对路径，并在 build 到 storage 的整个生命周期保持稳定。Builder 不检测
/// 或拒绝重复 build；调用方必须排除同一物理 root 的其它 owner、其它进程、旁路 I/O 以及
/// symlink、junction、大小写或其它 locator 别名的并发访问。
pub struct FileAppendLogBuilder<L> {
    /// 本 owner 独占的绝对根目录；生命周期内保持稳定。
    root: PathBuf,
    /// 物理结构身份与资源名称的映射策略。
    layout: L,
    /// 本地文件资源范围与 I/O 语境，不提供跨 owner 协调。
    namespace: LocalFileNamespace,
}

impl<L> FileAppendLogBuilder<L> {
    /// 创建文件追加日志 Builder。
    pub fn new(root: impl Into<PathBuf>, layout: L) -> Self {
        let root = root.into();
        Self {
            root,
            layout,
            namespace: LocalFileNamespace::new(),
        }
    }

    /// 使用只读映射恢复文件日志，不把整段复制到堆，也不保存逐块位置数组。
    /// decoder 校验日志块，order 决定读取与交付方向；visitor 提前停止只终止交付，
    /// 活动段仍会恢复。活动段先校验、解除映射、截断并刷新，再交付保留的块。
    /// 恢复错误直接返回，不会回退到整段缓冲读取；返回的日志不持有映射。
    ///
    /// # Safety
    ///
    /// 从调用开始到所有映射和取消后的底层清理结束，调用方必须独占日志及底层文件。
    /// 除本次恢复外，任何进程、句柄、路径别名以及 decoder 和 visitor 都不得修改、
    /// 截断、替换或以其他方式破坏映射文件的身份和内容。仅丢弃 Future 不保证后台
    /// 清理完成；取消后也必须继续保证独占，直到能确认清理已经完成。
    #[allow(unsafe_code)]
    pub async unsafe fn build_mmap<D, V>(
        self,
        decoder: &D,
        order: ReadOrder,
        visitor: &mut V,
    ) -> pi_result::Result<BuildResult<FileAppendLog<L>>>
    where
        L: Layout<StructureId = u64, Name = PathBuf> + Clone,
        D: BlockDecoder,
        V: AppendLogVisitor + Send,
    {
        // SAFETY: The caller of this entry point guarantees the mapping lifetime contract.
        let access = unsafe { file_inner::ExclusiveMmap::new() };
        file_inner::build(self, decoder, order, visitor, Some(access)).await
    }
}

/// 文件追加日志的运行期实现。
///
/// 一个物理 root 在一个 owner 生命周期内只能对应一个通过 `build` 获得的实例；调用方
/// 负责遵守该合同。多任务应共享同一个 `Arc<FileAppendLog<L>>`，而不是重复 build。单 owner
/// 内 append、append_stream、rotate 和 archive 使用同一个 operation 串行化。
/// `LocalFileNamespace` 仅表示文件资源范围和 I/O 语境，不承担跨实例协调。
pub struct FileAppendLog<L> {
    /// 本 owner 独占的绝对根目录；生命周期内保持稳定。
    root: PathBuf,
    /// 物理结构身份与资源名称的映射策略。
    layout: L,
    /// 正数为当前活动结构 ID；负数表示本 owner 已失效。
    active_id: AtomicI64,
    /// 进程内归档授权身份；重建后更换，不影响稳定 key。
    owner: Arc<OwnerToken>,
    /// 同 owner 操作串行锁；Arc 允许后台 I/O 继续持有租约。
    operation: Arc<async_lock::Mutex<()>>,
    /// 本地文件资源范围与 I/O 语境，不提供跨 owner 协调。
    namespace: LocalFileNamespace,
}

impl<L> FileAppendLog<L>
where
    L: Layout<StructureId = u64, Name = PathBuf>,
{
    /// 返回当前已发布活动段的路径快照。
    ///
    /// 不获取操作锁，不执行文件 I/O，也不检查文件是否存在。并发轮转时可能返回
    /// 旧路径；返回的路径不保证继续指向活动段，也不提供读取或写入授权。
    ///
    /// # Errors
    ///
    /// owner 已失效时返回 InvalidState；布局校验错误原样返回，非法路径返回 InvalidInput。
    pub fn active_path(&self) -> pi_result::Result<PathBuf> {
        self.active_path_impl()
    }
}

impl<L> AppendLogBuilder for FileAppendLogBuilder<L>
where
    L: Layout<StructureId = u64, Name = PathBuf> + Clone + Send + Sync,
{
    type Storage = FileAppendLog<L>;

    /// 消耗 self 完成独占恢复；decoder 严格校验已读取的段，order 决定读取及交付方向。
    /// 活动段恢复后为空且 visitor 尚未停止时，调用一次 `AppendLogVisitor::visit_empty_active`。
    /// visitor 成功停止后，跳过尚未读取的关闭段；仍完成活动段恢复，不再回调 visitor。
    /// root 必须绝对且全生命周期独占；成功返回新 owner 与 recovered_closed。
    /// I/O、布局、解码或 visitor 错误直接传播；失败可能已创建或截断文件，不返回 storage。
    async fn build<D, V>(
        self,
        decoder: &D,
        order: ReadOrder,
        visitor: &mut V,
    ) -> pi_result::Result<BuildResult<Self::Storage>>
    where
        D: BlockDecoder + Send + Sync,
        V: AppendLogVisitor + Send,
    {
        // 设计已确认（不表示实现已验证）：经后端/Layout 身份域能力校验后才命名，校验直属路径 → 创建目录并发现 segment；
        // 无 active 时创建并刷新；按 order 恢复各结构（仅 active 可截尾）；
        // visitor 停止后跳过未读关闭段，仍完成活动段恢复；之后构造 owner 与可写实例。
        file_inner::build(self, decoder, order, visitor, None).await
    }
}

impl<L> AppendLog for FileAppendLog<L>
where
    L: Layout<StructureId = u64, Name = PathBuf> + Clone + Send + Sync,
{
    type Closed = FileClosed;

    /// block 为完整非空编码块；options.durable 控制数据和文件元数据刷新。
    /// self 必须有效；同 owner 串行执行，不自动轮转，返回本次完成时文件字节数。
    /// 空块返回 InvalidInput；底层写入开始后错误或取消保留前缀并使当前 owner 失效，须重建。
    /// 结果不确定时不能盲目重试；后台脱离缓冲仍持锁直到真正结束。
    async fn append<'a, B>(
        &'a self,
        block: B,
        options: crate::AppendOptions,
    ) -> pi_result::Result<u64>
    where
        B: pi_async_fs::DetachableWriteBuffer + Send + 'a,
        B::Detached: Send,
        B::Recovery: Send + 'a,
    {
        // 设计已确认（不表示实现已验证）：拒绝空块 → 获取可随后台 I/O 存活的锁租约；
        // 检查 active 并打开 → 布置取消失效 guard → 追加 → 按需刷新 → 查询大小；
        // 仅全部成功才解除 guard；错误和取消不回滚已写前缀。
        file_inner::append(self, block, options).await
    }

    /// stream 的非空 chunk 连续组成一个逻辑块；options 与 append 相同。
    /// 持有同 owner 操作锁消费整个流；空流/全空流返回 InvalidInput。
    /// 首次写入前流错误/取消不修改文件；之后失败保留前缀并使 owner 失效。
    /// 成功返回完成时文件字节数；持久化、后台持锁和重建要求见 Self::append。
    async fn append_stream<'a, S, B>(
        &'a self,
        stream: S,
        options: crate::AppendOptions,
    ) -> pi_result::Result<u64>
    where
        S: Stream<Item = pi_result::Result<B>> + Send + 'a,
        B: pi_async_fs::DetachableWriteBuffer + Send + 'a,
        B::Detached: Send,
        B::Recovery: Send + 'a,
    {
        // 设计已确认（不表示实现已验证）：复用 Self::append 的提交保护流程；
        // 差异为先在锁内取首个非空 chunk，再打开文件并布置 guard；
        // 顺序追加余下非空 chunk；整个流结束后才统一刷新、查询大小和解除 guard。
        file_inner::append_stream(self, stream, options).await
    }

    /// self 必须有效；串行刷新当前 segment，非空时创建并刷新下一 ID 后切换 active。
    /// 返回精确旧结构句柄；空结构优先返回 None，不检查下一 ID，不归档。
    /// 非空时下一 ID 超出后端正 i64 或 Layout 身份域返回 ResourceExhausted，owner 仍可用，
    /// 不调用超界命名或创建九位默认文件。创建/刷新错误可能使 owner 失效。
    /// 设计已确认：不增加取消保护，不保证取消后 owner 自动失效；保留当前取消行为。
    async fn rotate(&self) -> pi_result::Result<Option<Self::Closed>> {
        // 设计已确认（不表示实现已验证）：检查有效状态 → 刷新当前结构；
        // 空则返回 None；非空才检查下一 ID 的后端/Layout 身份域，耗尽保持 owner 可用；
        // 校验并独占创建下一结构，刷新 → 同步发布 active ID → 返回旧句柄；不加取消保护。
        file_inner::rotate(self).await
    }

    /// closed 必须绑定本 owner 且不是 active；prefix 自带分隔符，suffix 自带扩展名，均按字面组合。
    /// None/None 使用标准归档名，Some 空串覆盖缺省；非法文件名返回 InvalidInput。
    /// 同路径源存在则无操作成功，不存在返回 NotFound；不改名，重启仍作为 segment 恢复。
    /// 不同路径两者并存返回 Conflict，都不存在返回 NotFound，仅目标存在即成功，否则 rename。
    /// 单 owner 且无旁路修改前提下仅保证同组参数重试，不搜索其他修饰目标，不比较内容或新增身份元数据。
    /// 不改变结构 key；布局/I/O 错误传播，结果可能不确定。
    async fn archive(
        &self,
        closed: Self::Closed,
        prefix: Option<&str>,
        suffix: Option<&str>,
    ) -> pi_result::Result<()> {
        // 设计已确认（不表示实现已验证）：串行检查 owner/active → 校验身份域并经 Layout 生成目标、校验直属路径；
        // 同路径只检查源存在性，存在即无操作成功；不同路径两者存在报冲突，两者缺失报未找到，仅 archive 存在即成功；
        // 仅 segment 存在则 rename，提交证据确认已重命名也视为成功。
        file_inner::archive(self, closed, prefix, suffix).await
    }
}
