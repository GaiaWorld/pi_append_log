//! 与存储介质无关的追加日志接口和共享公共类型。

use std::io;
use std::path::{Path, PathBuf};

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
    fn default() -> Self {
        Self { durable: true }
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
/// 历史读取仅允许发生在 `AppendLogBuilder::build` 中；运行期 `AppendLog` 不提供读取
/// 操作。
pub trait AppendLogVisitor<B>
where
    B: AsRef<[u8]> + Clone + Send + Sync + 'static,
{
    /// 访问一个已提交的历史数据块及其物理结构边界上下文。
    ///
    /// 当 `context.next_block_in_new_structure` 为 `false` 时，下一个访问的数据块仍属于当前物理结构；
    /// 为 `true` 时，下一个数据块（如果存在）属于新的物理结构，或者当前数据块已经是整个访问序列的最后一个数据块。
    ///
    /// 返回 `Ok(false)` 表示继续读取；返回 `Ok(true)` 表示提前停止初始历史读取，但
    /// Builder 仍须完成初始化并返回 storage；返回 `Err(_)` 表示中止 build 并将错误
    /// 返回给调用方。
    fn visit(&mut self, block: &B, context: BlockVisitContext) -> io::Result<bool>;
}

/// 描述历史数据块在物理结构边界上的访问上下文。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockVisitContext {
    /// 当前数据块之后的下一个访问数据块是否属于新的物理结构。
    ///
    /// 当前数据块已经是整个访问序列中的最后一个数据块时，该字段也为 `true`。
    /// 该字段始终按照当前读取顺序解释，描述访问序列中的下一个数据块，而不是固定
    /// 物理方向上的下一个数据块。
    pub next_block_in_new_structure: bool,
}

/// 文件追加日志的命名与发现策略。
///
/// 此 trait 只负责文件编号与活动文件、归档文件路径之间的映射，以及从目录项解析文件
/// 编号。它不负责创建文件、写入数据、轮转或决定归档时机，因此不同业务可以复用同一
/// 文件追加实现，同时提供各自的命名规则。
pub trait FileLayout: Send + Sync {
    /// 文件实现使用的逻辑文件编号类型。
    type FileId: Clone + Ord + Send + Sync + 'static;

    /// 返回指定编号的活动文件路径。
    fn active_path(&self, file_id: &Self::FileId) -> PathBuf;

    /// 返回指定编号的归档文件路径。
    fn archive_path(&self, file_id: &Self::FileId) -> PathBuf;

    /// 尝试从活动文件路径解析逻辑文件编号。
    ///
    /// 路径不属于当前布局，或文件名格式不合法时返回 None。
    fn parse_active_path(&self, path: &Path) -> Option<Self::FileId>;

    /// 尝试从归档文件路径解析逻辑文件编号。
    ///
    /// 路径不属于当前布局，或文件名格式不合法时返回 None。
    fn parse_archive_path(&self, path: &Path) -> Option<Self::FileId>;
}

/// 已完成初始化的只追加数据块日志。
///
/// 实现可以安全地在线程间移动或共享；追加、轮转和归档的并发协调由实现内部负责。
/// 调用方不需要额外使用外部互斥锁才能获得基本并发安全。历史读取仅在 Builder 初始化阶段可用。
pub trait AppendLog: Send + Sync {
    /// 此追加日志接受，并在初始化期间交给访问器的完整数据块类型。
    type Block: AsRef<[u8]> + Clone + Send + Sync + 'static;

    /// 已通过 `rotate` 封闭、可在业务条件满足后交给 `archive` 的结构句柄。
    ///
    /// 上层只保存并回传该句柄，不应依赖其内部表示、文件名、路径或对象标识。句柄将
    /// 哪一个结构可以归档与何时归档分离，便于协调多个追加日志实例。
    type Closed: Clone + Send + Sync + 'static;

    /// 追加一个完整数据块。
    ///
    /// 返回 `Ok(recommend_rotate)` 表示整个数据块已按照 `options` 成功接受。返回值为
    /// `true` 表示当前物理结构已达到实现建议的轮转阈值；追加操作本身绝不自动轮转，
    /// 是否以及何时调用 `rotate` 由上层决定。返回 `false` 表示当前不建议轮转。
    ///
    /// 返回 `Err(_)` 时，上层不可确认该数据块是否已经提交，必须把结果视为不确定，
    /// 不能据此盲目重试。成功调用的持久化边界由 `AppendOptions::durable` 定义。
    async fn append(&self, block: Self::Block, options: AppendOptions) -> io::Result<bool>;

    /// 结束当前活动物理追加目标，并创建或选择新的活动目标。
    ///
    /// 返回的 `Closed` 句柄精确指向刚刚封闭的结构。此操作不归档该结构；归档是独立
    /// 的显式步骤。返回错误时，调用方不能假定轮转一定已完成或一定未发生。
    async fn rotate(&self) -> io::Result<Self::Closed>;

    /// 归档指定的已封闭物理结构。
    ///
    /// 该结构必须由本实例的 `rotate` 返回，且不能是当前活动结构。归档时机由上层业务
    /// 决定，例如多个日志都完成索引落地、B+ 树根快照发布或 LSM manifest 提交之后。
    /// 返回错误时，调用方不能假定归档是否完成。
    async fn archive(&self, closed: Self::Closed) -> io::Result<()>;
}

/// 恢复历史并返回已初始化追加日志的一次性 Builder。
///
/// 消耗 `self` 可确保历史恢复只发生在初始化阶段。实现可直接使用原生异步 I/O，
/// 无需装箱 Future。
pub trait AppendLogBuilder: Send {
    /// 此 Builder 初始化后产生的追加日志存储类型。
    type Storage: AppendLog;

    /// 按照 `order` 读取已提交历史、调用 `visitor`，并完成存储初始化。
    ///
    /// Visitor 返回 `Ok(true)` 时停止继续交付历史，但不会取消剩余初始化；Visitor 或
    /// 存储返回错误时中止 build。成功返回的 storage 不暴露任何历史读取接口。
    async fn build<V>(self, order: ReadOrder, visitor: &mut V) -> io::Result<Self::Storage>
    where
        V: AppendLogVisitor<<Self::Storage as AppendLog>::Block> + Send;
}
