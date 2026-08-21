//! 追加日志默认块格式的公共常量、编解码接口和已解析数据块视图。

use std::io;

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

/// 默认 DefaultBlockCodec 使用的最大 Payload 字节数，即 4 MiB。
pub const DEFAULT_MAX_PAYLOAD_LEN: usize = 4 * 1024 * 1024;

/// 默认 V1 block codec 的配置。
///
/// 此类型只保存由调用方传入的最大 Payload 限制。默认值为 4 MiB；具体 codec 实现
/// 必须在编码、解码和尾部探测中一致执行该限制。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DefaultBlockCodec {
    /// 单个 Payload 允许的最大字节数。
    max_payload_len: usize,
}

impl DefaultBlockCodec {
    /// 使用调用方指定的最大 Payload 字节数创建默认 V1 codec 配置。
    ///
    /// 上限不得超过 V1 的 u32 BodyLen 可表示范围；具体 codec 实现必须在创建或编码
    /// 时拒绝无法表示的值。
    pub fn new(max_payload_len: usize) -> Self {
        Self { max_payload_len }
    }

    /// 返回调用方配置的最大 Payload 字节数。
    pub fn max_payload_len(&self) -> usize {
        self.max_payload_len
    }
}

impl Default for DefaultBlockCodec {
    /// 使用 4 MiB 的默认最大 Payload 限制创建 codec 配置。
    fn default() -> Self {
        Self::new(DEFAULT_MAX_PAYLOAD_LEN)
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
    fn encode(&self, block_seq: u64, flags: u16, payload: &[u8]) -> io::Result<Self::Block>;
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
    fn decode_forward<'a>(&self, input: &'a [u8]) -> io::Result<DecodedBlock<'a>>;

    /// 从输入末尾的候选结束位置严格反向解码一个完整 block。
    ///
    /// 输入可以在当前 block 前包含更多字节；返回的 DecodedBlock 借用其中位于末尾的
    /// 完整 block。结构、Magic、版本、Flags、序号或 CRC32 错误都必须直接返回错误。
    fn decode_backward<'a>(&self, input: &'a [u8]) -> io::Result<DecodedBlock<'a>>;

    /// 在可能带有半写或垃圾尾部的输入中寻找最近完整 block 的结束偏移。
    ///
    /// 此方法只用于活动结构的尾部恢复。它可以跳过文件尾部连续的半写或垃圾字节，
    /// 但不能把中间损坏静默视为正常数据。没有任何完整 block 时返回 Ok(None)。
    fn find_last_complete(&self, input: &[u8]) -> io::Result<Option<usize>>;
}

/// 借用输入字节的已严格验证 envelope block 视图。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodedBlock<'a> {
    /// 通过严格校验的完整 envelope block 字节。
    encoded: &'a [u8],
    /// 完整 envelope 中对应业务内容的 Payload 字节。
    payload: &'a [u8],
    /// 从 envelope 解码出的非零逻辑序号。
    block_seq: u64,
    /// 从 envelope 解码出的格式 Flags。
    flags: u16,
}

impl<'a> DecodedBlock<'a> {
    /// 返回包含 envelope、Payload、后置长度和 CRC32 的完整已编码 block。
    pub fn encoded(&self) -> &'a [u8] {
        self.encoded
    }

    /// 返回完整 block 中的原始 Payload 字节。
    pub fn payload(&self) -> &'a [u8] {
        self.payload
    }

    /// 返回当前 block 的非零逻辑序号。
    pub fn block_seq(&self) -> u64 {
        self.block_seq
    }

    /// 返回当前 block 的格式 Flags。
    pub fn flags(&self) -> u16 {
        self.flags
    }

    /// 返回完整已编码 block 的字节长度。
    pub fn encoded_len(&self) -> usize {
        self.encoded.len()
    }
}
