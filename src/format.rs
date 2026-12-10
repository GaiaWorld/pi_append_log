//! 追加日志默认块格式的公共常量、编解码接口和已解析数据块视图。
//!
//! # 默认 V1 字节契约
//!
//! 字段按以下顺序连续排列，所有多字节整数字段均为小端序：
//!
//! `BodyLen:u32（4 字节） → Magic:原始 ASCII pial（4 字节） → Version:u16（2 字节）
//! → Flags:u16（2 字节） → BlockSeq:u64（8 字节） → Payload（payload_len 字节）
//! → BodyLen:u32（4 字节） → CRC32:u32（4 字节）`。
//!
//! 两份 BodyLen 必须相等，均为 `16 + payload_len`；完整块长度
//! `encoded_len = BodyLen + 12 = payload_len + 28`，所有长度单位均为字节。
//! Version 为 1，Flags 为 0，BlockSeq 必须非零。
//!
//! CRC32 使用 `crc32fast::Hasher` 计算，精确覆盖完整块字节范围
//! `encoded[0..encoded_len - 4]`：从前置 BodyLen 首字节开始，到后置 BodyLen
//! 末字节结束，包含两份 BodyLen、Magic、Version、Flags、BlockSeq 和全部 Payload，
//! 不包含末尾 CRC32 字段本身；计算结果以小端 u32 写入末尾。
//! 编码、严格正反解码与尾部候选校验共享本节契约。

#[path = "format_inner.rs"]
mod format_inner;

use std::io;

use crc32fast::Hasher;
use pi_result::InteropResultExt;

/// 默认 V1 envelope 的 ASCII Magic 字节序列。
pub const DEFAULT_MAGIC_BYTES: [u8; 4] = *b"pial";

/// 默认 V1 envelope 按小端序解释后的 Magic 整数值。
pub const DEFAULT_MAGIC: u32 = u32::from_le_bytes(DEFAULT_MAGIC_BYTES);

/// 默认 V1 envelope 的格式版本号。
pub const DEFAULT_VERSION: u16 = 1;

/// 默认 V1 envelope 在 Payload 之前、从 Magic 到 BlockSeq 结束的固定字节数。
pub const DEFAULT_BODY_FIXED_LEN: usize = 16;

/// 默认 V1 envelope 除 Payload 外的总固定字节数。
///
/// 该值包含前置 BodyLen、固定 Body、后置 BodyLen 和 CRC32。
pub const DEFAULT_ENCODED_FIXED_LEN: usize = 28;

/// 默认 codec 的配置上限；不额外限制 V1 格式能表示的 Payload。
pub const DEFAULT_MAX_PAYLOAD_LEN: usize = usize::MAX;

/// 默认 V1 block codec 的配置。
///
/// 调用方可配置最大 Payload；限制用于编码和严格解码，不用于尾界探测。
/// 默认不额外限长，仍受 V1 格式与平台可表示范围约束。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DefaultBlockCodec {
    /// 单个 Payload 允许的最大字节数。
    max_payload_len: usize,
}

impl DefaultBlockCodec {
    /// # 用途
    ///
    /// 使用调用方指定的最大 Payload 字节数创建默认 V1 codec 配置。
    ///
    /// max_payload_len 允许任意 usize；构造不校验或分配 Payload。
    /// 实际 Payload 同时受配置上限与 V1 的 u32 BodyLen 可表示范围约束。
    pub fn new(max_payload_len: usize) -> Self {
        Self::new_inner(max_payload_len)
    }

    /// # 用途
    ///
    /// 返回调用方配置的最大 Payload 字节数。
    pub fn max_payload_len(&self) -> usize {
        self.max_payload_len
    }
}

impl Default for DefaultBlockCodec {
    /// # 用途
    ///
    /// 创建不额外限制 Payload 大小的 V1 codec。
    fn default() -> Self {
        Self::new(DEFAULT_MAX_PAYLOAD_LEN)
    }
}

impl BlockEncoder for DefaultBlockCodec {
    type Block = Vec<u8>;

    /// # 用途
    ///
    /// block_seq 必须非零，flags 必须为零，payload 不超过配置与 V1 u32 上限。
    /// 返回包含双长度和 CRC32 的完整拥有型块；非法参数返回 InvalidInput，无外部副作用。
    /// 无法为完整块预留缓冲区时返回 ResourceExhausted。
    /// 字段布局、长度公式和 CRC 覆盖范围见本模块“默认 V1 字节契约”。
    fn encode(&self, block_seq: u64, flags: u16, payload: &[u8]) -> pi_result::Result<Self::Block> {
        // 设计已确认（不表示实现已验证）：校验序号/Flags/长度 → 计算可表示长度；
        // 按 V1 小端字段顺序写入双长度与 payload → 计算末尾 CRC32 → 返回完整块。
        self.encode_inner(block_seq, flags, payload)
    }
}

impl BlockDecoder for DefaultBlockCodec {
    type Block = Vec<u8>;

    /// # 用途
    ///
    /// 返回当前 V1 codec 的跳过 CRC 能力，保留本实例的配置上限。
    fn as_crc_skippable(&self) -> Option<&dyn CrcSkippableBlockDecoder<Block = Self::Block>> {
        Some(self)
    }

    /// # 用途
    ///
    /// input 可包含多个块；严格解析起点的一个块，返回借用 input 的视图。
    /// 短输入、非法长度或字段/CRC 错误返回 InvalidData，不跳过损坏。
    /// 按本模块“默认 V1 字节契约”校验字段、双长度和 CRC 覆盖范围。
    fn decode_forward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        // 设计已确认（不表示实现已验证）：从前置长度确定候选范围 → 严格校验完整 envelope。
        self.decode_forward_inner(input)
    }

    /// # 用途
    ///
    /// input 必须以完整候选块结尾，可包含更早字节；返回借用 input 尾块的视图。
    /// 短输入、非法长度或字段/CRC 错误返回 InvalidData；校验主体同 decode_forward，
    /// 字段布局、长度公式与 CRC 范围统一见本模块“默认 V1 字节契约”。
    fn decode_backward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        self.decode_backward_inner(input)
    }

    /// # 用途
    ///
    /// input 可有半写或垃圾尾部；返回最近通过完整校验候选的结束字节偏移，没有候选返回 None。
    /// 只探测候选，不证明之前连续块链有效；调用方仍须严格校验保留前缀。不修改 input。
    /// 候选完整性按本模块“默认 V1 字节契约”严格校验。
    fn find_last_complete(&self, input: &[u8]) -> pi_result::Result<Option<usize>> {
        // 设计已确认（不表示实现已验证）：从后向前寻找 Magic；
        // 对可表示且位于输入内的候选执行完整严格解码，返回首个成功候选尾界；
        // 失败候选继续向前搜索，不能以该结果替代中间损坏检查。
        Self::find_last_complete_inner(input)
    }
}

/// 编码完整 envelope block 的接口。
pub trait BlockEncoder: Send + Sync {
    /// 编码后可交给 AppendLog 追加的完整 block 类型。
    type Block: AsRef<[u8]> + Clone + Send + Sync + 'static;

    /// 使用指定序号、Flags 和 Payload 编码一个完整 block。
    ///
    /// block_seq 必须大于零。具体 encoder 必须拒绝不支持的 Flags、超出最大长度的
    /// Payload 以及不能用目标格式表示的字段。
    fn encode(&self, block_seq: u64, flags: u16, payload: &[u8]) -> pi_result::Result<Self::Block>;
}

/// 严格解码和尾部恢复探测完整 envelope block 的接口。
pub trait BlockDecoder: Send + Sync {
    /// 此 decoder 对应的完整编码 block 类型。
    type Block: AsRef<[u8]> + Clone + Send + Sync + 'static;

    /// 从输入起始位置严格解码一个完整 block。
    ///
    /// 输入可以在当前 block 后附带更多字节；调用方通过 DecodedBlock::encoded_len
    /// 确定下一个 block 的起始位置。结构、Magic、版本、Flags、序号或 CRC32 错误都
    /// 必须直接返回错误，不能静默跳过。
    fn decode_forward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>>;

    /// 从输入末尾的候选结束位置严格反向解码一个完整 block。
    ///
    /// 输入可以在当前 block 前包含更多字节；返回的 DecodedBlock 借用其中位于末尾的
    /// 完整 block。结构、Magic、版本、Flags、序号或 CRC32 错误都必须直接返回错误。
    fn decode_backward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>>;

    /// 在可能带有半写或垃圾尾部的输入中寻找最近完整 block 的结束偏移。
    ///
    /// 尾界探测也可用于关闭段，例如普通文件 build 会要求候选尾界与非空关闭段长度一致。
    /// 只有活动段可舍弃尾界之后连续的半写或垃圾字节；调用方仍须严格校验保留前缀，
    /// 不能把中间损坏视为正常数据。没有任何完整 block 时返回 Ok(None)。
    /// 不得因调用方配置的大小上限跳过格式有效的块；保留前缀由调用方严格解码。
    fn find_last_complete(&self, input: &[u8]) -> pi_result::Result<Option<usize>>;

    /// # 用途
    ///
    /// 返回本 decoder 的跳过 CRC 能力视图；默认 None 表示不支持。
    /// 实现 CrcSkippableBlockDecoder 的类型应覆写为 `Some(self)`，使能力视图指向自身。
    /// 文件后端只在关闭段策略为 ClosedSegmentCrc::Skip 时请求该能力；返回 None 时在
    /// 文件 I/O 和回调之前报 Unsupported。
    fn as_crc_skippable(&self) -> Option<&dyn CrcSkippableBlockDecoder<Block = Self::Block>> {
        None
    }
}

/// 可在关闭段跳过本格式 CRC 比较的 [`BlockDecoder`] 扩展能力。
///
/// 实现类型的严格解码入口保持原契约；本 trait 的三个入口只省略 CRC 比较，仍拒绝
/// 结构、Magic、版本、Flags、长度、序号和块边界错误。调用方通过
/// [`BlockDecoder::as_crc_skippable`] 取得本能力，并仅在显式选择
/// `ClosedSegmentCrc::Skip` 时使用。
///
/// 未实现本 trait 的 decoder 请求 Skip 时返回 Unsupported，不执行文件 I/O 或回调。
/// 本 trait 返回的 [`DecodedBlock`] 只保证结构校验，不保证 CRC 与内容一致；调用方
/// 须按 Skip 语义把 payload 视为可能损坏。
pub trait CrcSkippableBlockDecoder: BlockDecoder {
    /// # 用途
    ///
    /// 与 [`BlockDecoder::decode_forward`] 相同，但省略本格式的 CRC 比较。
    /// 返回视图的结构保证同严格解码；encoded 的内容与 CRC 字段可能不一致。
    fn decode_forward_without_crc<'a>(
        &self,
        input: &'a [u8],
    ) -> pi_result::Result<DecodedBlock<'a>>;

    /// # 用途
    ///
    /// 与 [`BlockDecoder::decode_backward`] 相同，但省略本格式的 CRC 比较。
    /// 返回视图的结构保证同严格反向解码；encoded 的内容与 CRC 字段可能不一致。
    fn decode_backward_without_crc<'a>(
        &self,
        input: &'a [u8],
    ) -> pi_result::Result<DecodedBlock<'a>>;

    /// # 用途
    ///
    /// 与 [`BlockDecoder::find_last_complete`] 相同，但省略本格式的 CRC 比较。
    /// 只在结构完整且块边界对齐时返回候选尾界；不证明此前连续块链有效，调用方仍须
    /// 严格校验保留前缀。
    fn find_last_complete_without_crc(&self, input: &[u8]) -> pi_result::Result<Option<usize>>;
}

/// 借用输入字节的解码 block 视图；具体格式与校验由产生它的 decoder 负责。
/// encoded 非空、payload 借用 encoded 内的子切片、block_seq 非零；不限定 V1 格式。
/// 完整性级别由产生它的解码入口决定：严格解码含 CRC 校验；跳过 CRC 能力入口只保证结构。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodedBlock<'a> {
    /// decoder 已按自身格式验证的完整非空 block 字节。
    encoded: &'a [u8],
    /// 完整 envelope 中对应业务内容的 Payload 字节。
    payload: &'a [u8],
    /// 从 envelope 解码出的非零逻辑序号。
    block_seq: u64,
    /// 从 envelope 解码出的格式 Flags。
    flags: u16,
}

impl<'a> DecodedBlock<'a> {
    /// # 用途
    ///
    /// 为外部 BlockDecoder 创建借用视图，不复制字节、不执行 I/O。
    /// encoded 是 decoder 已按自身入口完成校验的完整块；不得为空。完整性级别由调用方
    /// 的解码入口负责：严格解码须已验证 CRC，跳过 CRC 能力入口只保证结构。
    /// payload 必须是 encoded 的实际子切片，而非仅内容相等的其他缓冲；允许空子切片，
    /// 但其起点须位于 encoded 起点到结束位置（含结束位置）之间。
    /// block_seq 必须非零；flags 原样保留，其合法性由 decoder 按自身格式校验。
    /// 返回共享输入生命周期的视图；encoded 为空、payload 不属于 encoded 或序号为零
    /// 返回 InvalidInput，无副作用。本构造不解析格式、不计算 CRC，也不强加 V1 字段规则。
    pub fn new(
        encoded: &'a [u8],
        payload: &'a [u8],
        block_seq: u64,
        flags: u16,
    ) -> pi_result::Result<Self> {
        Self::new_inner(encoded, payload, block_seq, flags)
    }

    /// # 用途
    ///
    /// 返回 decoder 提供的完整已编码 block，不限定具体 envelope 格式。
    pub fn encoded(&self) -> &'a [u8] {
        self.encoded
    }

    /// # 用途
    ///
    /// 返回完整 block 中的原始 Payload 字节。
    pub fn payload(&self) -> &'a [u8] {
        self.payload
    }

    /// # 用途
    ///
    /// 返回当前 block 的非零逻辑序号。
    pub fn block_seq(&self) -> u64 {
        self.block_seq
    }

    /// # 用途
    ///
    /// 返回当前 block 的格式 Flags。
    pub fn flags(&self) -> u16 {
        self.flags
    }

    /// # 用途
    ///
    /// 返回完整已编码 block 的字节长度。
    pub fn encoded_len(&self) -> usize {
        self.encoded.len()
    }
}
