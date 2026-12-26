//! 与具体存储介质无关的追加日志抽象。
//!
//! 当前 crate 定义追加日志 trait、格式和文件后端。
//! 恢复期间可通过 [`AppendLogVisitor`] 接收完整块与空活动段通知，并提前停止历史读取。
//! 文件后端可通过 [`file::FileAppendLog::active_path`] 获取活动段路径快照；
//! 并发轮转时路径可能已经变化。

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]
#![allow(async_fn_in_trait)]

pub mod format;

pub mod file;

pub mod storage;

/// 正反向借用扫描与有效尾边界。
pub mod scan;

pub use format::{
    BlockDecoder, BlockEncoder, CrcSkippableBlockDecoder, DEFAULT_BODY_FIXED_LEN,
    DEFAULT_ENCODED_FIXED_LEN, DEFAULT_MAGIC, DEFAULT_MAGIC_BYTES, DEFAULT_MAX_PAYLOAD_LEN,
    DEFAULT_VERSION, DecodedBlock, DefaultBlockCodec,
};

pub use storage::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, BlockVisitContext, BuildResult,
    ClosedStructure, Layout, ReadOrder, StreamingAppendLogBuilder, StreamingBlockReader,
    StreamingLogVisitor,
};
