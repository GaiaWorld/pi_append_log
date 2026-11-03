//! @test: AL-02；@design-doc: design/append-log/design.md
//! 索引与 D6 缺失，以 AL-02 / 公开方法作锚点，不虚构 API 编号。

#[path = "support/block_scanner_test_inner.rs"]
mod block_scanner_test_inner;

/// 契约：AL-02 / BlockScanner::next_block
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: traversal_uses_decoder_for_requested_direction
/// Given 三个完整V1块 (1,a)、(2,bb)、(3,ccc)，记录正反调用的公开decoder；方向与尾模式取全部组合
/// When 构造完成后清除构造期记录，逐次调用 next_block 取得三个块
/// Then 每次成功返回按方向的块，Forward调用decode_forward且不调用decode_backward，Backward反之；不限制解码次数或传入切片范围
#[test]
fn traversal_uses_decoder_for_requested_direction() {
    block_scanner_test_inner::traversal_uses_decoder_for_requested_direction();
}

/// 契约：AL-02 / BlockScanner::new
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: non_v1_middle_corruption_fails_during_construction
/// Given 非V1四字节格式[d3,序号,Payload,7e]，首块[d3,7,aa,7e]、损坏中块[d3,5,cc,00]、完整尾块[d3,3,bb,7e]；有或无垃圾尾fe ed
/// When 按两方向及Strict或RecoverActive构造，不调用next_block
/// Then 构造即返回错误，不跳过中间损坏，完整尾块候选不能代替全量前缀校验
#[test]
fn non_v1_middle_corruption_fails_during_construction() {
    block_scanner_test_inner::non_v1_middle_corruption_fails_during_construction();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: scans_non_v1_decoder_without_format_assumptions
/// Given 外部 decoder 的四字节格式 [d3,序号,Payload字节,7e]，两块 [d3,7,aa,7e] 与 [d3,3,bb,7e]，Flags 为8001
/// When 完整输入按两方向和两尾模式扫描，或输入后加 fe ed 按两方向 RecoverActive 扫描
/// Then 有效边界为8，input_len 为8或10，按方向返回偏移0,4及序号7,3，Flags保留，完整块与Payload均直接借用原输入，稳定耗尽
#[test]
fn scans_non_v1_decoder_without_format_assumptions() {
    block_scanner_test_inner::scans_non_v1_decoder_without_format_assumptions();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: active_preserves_multiblock_prefix_in_both_orders
/// Given 完整块 (9,ab)、(2,空)、(9,xyz)，后接CRC损坏末块、全部半写长度1..30、垃圾或损坏块加半写及垃圾
/// When 使用 RecoverActive 按两个方向构造并遍历
/// Then valid_end为89，input_len为原长，按方向返回偏移0,30,58及对应序号和内容，完整块与Payload地址借用原输入，尾部不交付，输入不变且稳定耗尽
#[test]
fn active_preserves_multiblock_prefix_in_both_orders() {
    block_scanner_test_inner::active_preserves_multiblock_prefix_in_both_orders();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: traverses_in_both_orders_with_original_offsets
/// Given V1 块 (9,ab)、(2,空)、(9,xyz)，长度30、28、31；扫描输入从外部缓冲偏移5开始
/// When 方向与尾模式取全部组合并遍历
/// Then 按方向返回偏移0,30,58及对应块，完整字节和 Payload 地址借用原输入，boundary 为89/89，输入不变
#[test]
fn traverses_in_both_orders_with_original_offsets() {
    block_scanner_test_inner::traverses_in_both_orders_with_original_offsets();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario Outline: accepts_empty_input_and_stable_exhaustion
/// Given 空输入；方向与尾模式取全部组合
/// When 构造后连续调用 next_block 三次
/// Then boundary 为0/0，三次均返回 None
#[test]
fn accepts_empty_input_and_stable_exhaustion() {
    block_scanner_test_inner::accepts_empty_input_and_stable_exhaustion();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario Outline: exhaustion_after_blocks_is_stable
/// Given 块 (4,xy)；方向与尾模式取全部组合
/// When 读出唯一块后连续调用 next_block 三次
/// Then 均返回 None，boundary 始终为30/30
#[test]
fn exhaustion_after_blocks_is_stable() {
    block_scanner_test_inner::exhaustion_after_blocks_is_stable();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: strict_rejects_every_incomplete_tail_at_construction
/// Given 完整块 (1,ab) 后追加CRC损坏末块、末块全部非空截断长度1..30、垃圾 de ad be ef 或损坏块加半写及垃圾；两个方向
/// When Strict 构造而不开始遍历
/// Then 所有组合构造即报错
#[test]
fn strict_rejects_every_incomplete_tail_at_construction() {
    block_scanner_test_inner::strict_rejects_every_incomplete_tail_at_construction();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: active_discards_only_invalid_tail
/// Given 完整块 (1,ab) 后追加CRC损坏末块、末块全部非空截断长度1..30、垃圾 de ad be ef 或损坏块加半写及垃圾；两个方向
/// When RecoverActive 构造并遍历
/// Then valid_end 为30，input_len 为原长，仅返回偏移0首块，输入不被截断或改写
#[test]
fn active_discards_only_invalid_tail() {
    block_scanner_test_inner::active_discards_only_invalid_tail();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario Outline: active_without_complete_block_has_zero_valid_end
/// Given 无完整块：垃圾、CRC损坏块、有效块全部非空截断长度1..30；两个方向
/// When RecoverActive 构造并遍历
/// Then valid_end 为0，input_len 为原长，next_block 稳定返回 None
#[test]
fn active_without_complete_block_has_zero_valid_end() {
    block_scanner_test_inner::active_without_complete_block_has_zero_valid_end();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: strict_rejects_nonempty_input_without_complete_block
/// Given 垃圾、CRC损坏块及有效块全部非空截断长度1..30；两个方向
/// When Strict 构造
/// Then 全部报错
#[test]
fn strict_rejects_nonempty_input_without_complete_block() {
    block_scanner_test_inner::strict_rejects_nonempty_input_without_complete_block();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: construction_rejects_corruption_inside_retained_prefix
/// Given 三块序号1,2,3，第二块CRC损坏且第三块完整，再带或不带垃圾尾；方向与尾模式取全部组合
/// When 构造而不开始遍历
/// Then 全部报错，不跳过中间损坏
#[test]
fn construction_rejects_corruption_inside_retained_prefix() {
    block_scanner_test_inner::construction_rejects_corruption_inside_retained_prefix();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: decoder_failure_retries_same_block_without_tail_probe
/// Given 三个完整块及可注入错误的 decoder，构造并读出首个方向块后使下一次方向解码失败；方向与尾模式取全部组合
/// When next_block 失败后关闭故障并重试
/// Then 传递原错误且边界不变，重试仍返回偏移29的第二块及原输入借用，随后返回最后待处理块并稳定耗尽，不重新探测尾界
#[test]
fn decoder_failure_retries_same_block_without_tail_probe() {
    block_scanner_test_inner::decoder_failure_retries_same_block_without_tail_probe();
}

/// 契约：AL-02 / BlockScanner::new / BlockScanner::next_block / BlockScanner::boundary
/// @api:src/scan.rs
/// @impl:src/scan_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: active_uses_candidate_probe_and_propagates_its_error
/// Given 完整块及 find_last_complete 固定报解码错误的 decoder；两个方向
/// When 分别以 RecoverActive 和 Strict 构造
/// Then RecoverActive 传递该错误且恰探测一次；Strict 成功且不探测尾界
#[test]
fn active_uses_candidate_probe_and_propagates_its_error() {
    block_scanner_test_inner::active_uses_candidate_probe_and_propagates_its_error();
}
