//! 与具体存储介质无关的追加日志抽象。
//!
//! 当前 crate 仅定义公共 trait 和类型，尚未提供格式编解码器或任何具体存储实现。

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![allow(async_fn_in_trait)]

pub mod storage;

pub use storage::{
    AppendLog, AppendLogBuilder, AppendLogVisitor, AppendOptions, BlockVisitContext, FileLayout,
    ReadOrder,
};
