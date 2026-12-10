//! 与文件 I/O 无关的公开日志扫描壳；可直接借用 mmap 的稳定字节前缀。
//! 扫描只验证日志 envelope，不替代业务 payload 解析，也不修改输入文件。
//! 公共接口测试已覆盖正反顺序/偏移、借用地址、空输入、损坏末块/半写或垃圾尾部、
//! 中间损坏、非单调序号和稳定耗尽；自定义 decoder 故障注入已验证失败不推进游标。

use crate::{BlockDecoder, DecodedBlock, ReadOrder};

#[path = "scan_inner.rs"]
mod scan_inner;

/// 扫描输入的尾部约束；闭合和归档结构必须 Strict。
#[derive(Clone, Copy, Debug)]
pub enum TailMode {
    /// 整个输入必须由连续完整有效块组成，不允许忽略垃圾尾部。
    Strict,
    /// 允许丢弃活动结构损坏末块、连续半写或垃圾尾部，不修改或截断输入。
    /// 保留前缀仍须完整校验，中间损坏不得跳过。
    RecoverActive,
}

/// 一个解析块的位置与借用视图，不分配或复制 payload。
pub struct LocatedBlock<'a> {
    /// 相对扫描输入起点的完整 envelope 字节偏移。
    pub offset: usize,
    /// 已校验完整 envelope 和 payload 的借用视图；长度由 encoded_len 取得。
    pub block: DecodedBlock<'a>,
}

/// 扫描范围的完整性证据，不声明已执行文件修复。
#[derive(Clone, Copy, Debug)]
pub struct ScanBoundary {
    /// 输入总长度，单位字节。
    pub input_len: usize,
    /// 已验证的完整连续块前缀结束位置，不含被舍弃的活动尾部。
    pub valid_end: usize,
}

/// 顺序或逆序的零拷贝日志扫描器；不持有文件路径或写入 owner。
/// 输入字节必须在借用期内稳定；读映射的所有权与可读长度由调用方保护。
/// 设计已确认：构造全量校验连续前缀，不检查跨块序号单调性；空间开销不随块数增长。
pub struct BlockScanner<'a, D: BlockDecoder> {
    /// 调用方拥有的严格解码器，不复制 codec 或持有业务状态。
    decoder: &'a D,
    /// 调用方保护的连续输入字节，不修改原始数据。
    input: &'a [u8],
    /// 遍历方向；逆序不建立全量位置数组后反转。
    order: ReadOrder,
    /// 当前剩余待遍历范围，不含允许忽略的活动尾部。
    remaining: std::ops::Range<usize>,
    /// 经验证的输入边界，只有完整校验后才可提供完整性保证。
    boundary: ScanBoundary,
}

impl<'a, D: BlockDecoder> BlockScanner<'a, D> {
    /// # 用途
    ///
    /// 按 decoder/order 扫描单段稳定 input；tail 为活动恢复时可丢弃损坏末块/半写/垃圾。
    /// 返回借用扫描器；损坏返回错误、不改写输入、不执行 I/O。
    /// 构造先严格验证有效前缀；RecoverActive 无完整块时有效长度为 0。
    /// Strict 的非空垃圾或任何非完整前缀报错；空输入合法。
    /// 不检查跨块序号单调性，不修改输入，不建立全量块位置数组。
    pub fn new(
        decoder: &'a D,
        input: &'a [u8],
        order: ReadOrder,
        tail: TailMode,
    ) -> pi_result::Result<Self> {
        // 设计已确认：严格模式使用整个输入；活动模式复用
        // find_last_complete 找候选尾界，再严格验证连续前缀，不能掩盖中间损坏；
        // 固定有效范围，不截断文件；遍历不分配全量块位置数组。
        Self::new_inner(decoder, input, order, tail)
    }

    /// # 用途
    ///
    /// 返回下一完整块及其输入相对位置；耗尽返回 None，损坏返回错误。
    /// Forward 复用 decode_forward，Backward 复用 decode_backward，不复制 payload。
    /// 首次错误不推进游标，不探测新边界或跳过坏块；耗尽后重复返回 None。
    /// 构造已完成整段验证；若自定义 decoder 之后报错，仍保持本次调用前的游标。
    pub fn next_block(&mut self) -> pi_result::Result<Option<LocatedBlock<'a>>> {
        // 设计已确认：按方向解码剩余范围首/尾块 → 计算原输入相对偏移；
        // 仅在成功后推进剩余边界；不以再次探测尾部的方式跳过中间损坏。
        self.next_block_inner()
    }

    /// # 用途
    ///
    /// 返回扫描有效边界；只描述字节前缀，不意味着磁盘已截断或持久化。
    pub fn boundary(&self) -> ScanBoundary {
        self.boundary
    }
}
