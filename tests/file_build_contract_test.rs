//! AL-03；契约：design/append-log/{concepts,design}.md 与冻结公共符号。
//! 项目适配：不要求额外索引、D6、API/REQ 编号；配对测试仅经公共 API。

#[path = "support/file_build_contract_test_inner.rs"]
mod file_build_contract_test_inner;

/// 契约：CRC-02 / 正反向恢复时仅关闭段可忽略 CRC。
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
#[tokio::test]
async fn closed_segment_crc_across_recovery_entry_points() {
    file_build_contract_test_inner::closed_segment_crc_across_recovery_entry_points().await;
}

/// 契约：CRC-02 / Skip 在三个入口恢复内嵌 V1 块，普通 Verify 保留原有尾界检查。
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
#[tokio::test]
async fn closed_segment_with_nested_v1_block_recovers_across_entry_points() {
    file_build_contract_test_inner::closed_segment_with_nested_v1_block_recovers_across_entry_points()
        .await;
}

/// 契约：CRC-02 / 使用自定义 decoder 声明的能力，或在 I/O 前拒绝。
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
#[tokio::test]
async fn custom_crc_capability_controls_closed_recovery() {
    file_build_contract_test_inner::custom_crc_capability_controls_closed_recovery().await;
}

#[tokio::test]
async fn recovery_does_not_truncate_valid_tail_above_configured_limit() {
    file_build_contract_test_inner::recovery_does_not_truncate_valid_tail_above_configured_limit()
        .await;
}

#[tokio::test]
async fn mmap_recovers_large_blocks_and_repairs_tail_before_delivery() {
    file_build_contract_test_inner::mmap_recovers_large_blocks_and_repairs_tail_before_delivery()
        .await;
}

#[tokio::test]
async fn mmap_checks_corruption_and_repairs_active_after_visitor_stop() {
    file_build_contract_test_inner::mmap_checks_corruption_and_repairs_active_after_visitor_stop()
        .await;
}

#[tokio::test]
async fn streaming_empty_build_notifies_once_and_appends() {
    file_build_contract_test_inner::streaming_empty_build_notifies_once_and_appends().await;
}

#[tokio::test]
async fn streaming_delivers_segments_and_blocks_in_order() {
    file_build_contract_test_inner::streaming_delivers_segments_and_blocks_in_order().await;
}

#[tokio::test]
async fn streaming_closed_corruption_delivers_no_block_of_that_segment() {
    file_build_contract_test_inner::streaming_closed_corruption_delivers_no_block_of_that_segment()
        .await;
}

#[tokio::test]
async fn streaming_repairs_active_tail_before_delivery() {
    file_build_contract_test_inner::streaming_repairs_active_tail_before_delivery().await;
}

#[tokio::test]
async fn streaming_stop_skips_unread_closed_but_recovers_active() {
    file_build_contract_test_inner::streaming_stop_skips_unread_closed_but_recovers_active().await;
}

#[tokio::test]
async fn streaming_callback_failures_do_not_commit_failed_block() {
    file_build_contract_test_inner::streaming_callback_failures_do_not_commit_failed_block().await;
}

#[tokio::test]
async fn streaming_matches_build_mmap_orders_for_same_input() {
    file_build_contract_test_inner::streaming_matches_build_mmap_orders_for_same_input().await;
}

#[tokio::test]
async fn mmap_delivery_decode_failure_keeps_prior_callbacks() {
    file_build_contract_test_inner::mmap_delivery_decode_failure_keeps_prior_callbacks().await;
}

/// 契约：AL-03 / FileAppendLogBuilder::build / Layout::validate_structure_id
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// @critical
/// @negative
/// Scenario Outline: discovered_id_rejects_illegal_paths_after_layout_validation
/// Given 绝对 root 内 seg-2 完整，seg-7 含完整块与半写尾；ID 1 的名称合法，仅 ID 7 的 segment 或 archive 名称非法
/// Examples: 相对路径、root 本身、子目录、越界路径、NUL；Windows 另测冒号、星号、设备名、尾随点和空格；Forward/Backward
/// When build 发现 ID 7 并校验其布局路径
/// Then 返回 InvalidInput，ID 7 命名前已调用 Layout 校验，root 与外部哨兵的目录条目和所有原文件字节不变（包括半写尾）
#[tokio::test]
async fn discovered_id_rejects_illegal_paths_after_layout_validation() {
    file_build_contract_test_inner::discovered_id_rejects_illegal_paths_after_layout_validation()
        .await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: default_layout_accepts_exact_eight_digit_domain
/// Given 默认布局与 ID 1、42、99_999_999
/// When 校验并生成 segment/archive 名称
/// Then 成功并生成 00000001、00000042、99999999 及对应 .archive 直属名称
#[test]
fn default_layout_accepts_exact_eight_digit_domain() {
    file_build_contract_test_inner::default_layout_accepts_exact_eight_digit_domain();
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: default_layout_rejects_out_of_domain_ids
/// Given ID 0、100000000、i64::MAX、u64::MAX
/// When validate_structure_id
/// Then 均返回 ResourceExhausted，不创建 root
#[test]
fn default_layout_rejects_out_of_domain_ids() {
    file_build_contract_test_inner::default_layout_rejects_out_of_domain_ids();
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: layout_rejection_precedes_names_and_io
/// Given 不存在的绝对 root，布局拒绝 ID 1
/// When build
/// Then 返回 ResourceExhausted，未调用任何命名，root 不创建
#[tokio::test]
async fn layout_rejection_precedes_names_and_io() {
    file_build_contract_test_inner::layout_rejection_precedes_names_and_io().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: backend_rejects_discovered_invalid_ids_before_naming
/// Given seed 解析为 0、i64::MAX+1 或 u64::MAX
/// When build
/// Then 返回 ResourceExhausted，非法 ID 未交给布局校验或命名，seed 与目录条目不变
#[tokio::test]
async fn backend_rejects_discovered_invalid_ids_before_naming() {
    file_build_contract_test_inner::backend_rejects_discovered_invalid_ids_before_naming().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: discovered_layout_rejection_precedes_names
/// Given seed 解析为 7，布局允许 1 但拒绝 7
/// When build
/// Then 返回 ResourceExhausted，7 已校验但从未命名，seed 不变
#[tokio::test]
async fn discovered_layout_rejection_precedes_names() {
    file_build_contract_test_inner::discovered_layout_rejection_precedes_names().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: build_rejects_non_direct_or_illegal_layout_paths
/// Given segment 或 archive 返回相对路径、root、子目录、越界、NUL；Windows 另测冒号、星号、设备名、尾随点/空格
/// When 在不存在 root 上 build
/// Then 每种组合返回 InvalidInput，root 不创建
#[tokio::test]
async fn build_rejects_non_direct_or_illegal_layout_paths() {
    file_build_contract_test_inner::build_rejects_non_direct_or_illegal_layout_paths().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: build_rejects_relative_root
/// Given 不存在的相对 root
/// When build
/// Then 返回 InvalidInput，root 不创建
#[tokio::test]
async fn build_rejects_relative_root() {
    file_build_contract_test_inner::build_rejects_relative_root().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: empty_build_creates_appendable_first_segment
/// Given 不存在的绝对 root，无历史
/// When build
/// Then 无历史与 closed，创建空 00000001，storage 可追加完整块至该文件
#[tokio::test]
async fn empty_build_creates_appendable_first_segment() {
    file_build_contract_test_inner::empty_build_creates_appendable_first_segment().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: default_max_id_build_remains_appendable
/// Given 默认布局空 segment 99999999
/// When build 后追加块
/// Then 写入 99999999，不创建其他结构或九位文件
#[tokio::test]
async fn default_max_id_build_remains_appendable() {
    file_build_contract_test_inner::default_max_id_build_remains_appendable().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: custom_wide_ids_and_positive_i64_limit_are_preserved
/// Given 自定义布局两个缺号 ID 为 100000001/100000003 或 i64::MAX-2/i64::MAX
/// When build 后追加
/// Then 先校验再命名；最大 ID 为 active，key 完整十进制且不含修饰，新增字节写入 active
#[tokio::test]
async fn custom_wide_ids_and_positive_i64_limit_are_preserved() {
    file_build_contract_test_inner::custom_wide_ids_and_positive_i64_limit_are_preserved().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: recovery_orders_blocks_and_ignores_archives
/// Given segment 1 含 A/B，segment 3 含 C/D，99999999.archive 含坏字节
/// When Forward/Backward build 后追加 E
/// Then 交付 A/B/C/D 或 D/C/B/A，物理首尾标志不变，仅 closed 1；E 写入 3，archive 不变且不创建 2
#[tokio::test]
async fn recovery_orders_blocks_and_ignores_archives() {
    file_build_contract_test_inner::recovery_orders_blocks_and_ignores_archives().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: active_tail_recovery_preserves_exact_valid_prefix
/// Given active 为 A+B，尾部为损坏 CRC 末块、半写或垃圾
/// When Forward/Backward build
/// Then 只交付 A/B 或 B/A，截为 A+B，随后追加 E 得 A+B+E
#[tokio::test]
async fn active_tail_recovery_preserves_exact_valid_prefix() {
    file_build_contract_test_inner::active_tail_recovery_preserves_exact_valid_prefix().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: active_without_complete_blocks_recovers_to_empty
/// Given active 为垃圾、半块或 CRC 损坏唯一块
/// When Forward/Backward build
/// Then 无交付，文件截为零，storage 可追加完整块
#[tokio::test]
async fn active_without_complete_blocks_recovers_to_empty() {
    file_build_contract_test_inner::active_without_complete_blocks_recovers_to_empty().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: closed_corruption_fails_without_repair
/// Given closed 1 为 CRC 损坏、半写或垃圾尾部，active 3 完整
/// When Forward/Backward build
/// Then 返回 Corrupted，closed 不改写或截断
#[tokio::test]
async fn closed_corruption_fails_without_repair() {
    file_build_contract_test_inner::closed_corruption_fails_without_repair().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: active_retained_prefix_corruption_fails
/// Given active 为坏块+完整块或完整块+坏块+完整块
/// When Forward/Backward build
/// Then 返回 Corrupted，不将保留前缀损坏视为可丢弃尾部
#[tokio::test]
async fn active_retained_prefix_corruption_fails() {
    file_build_contract_test_inner::active_retained_prefix_corruption_fails().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: visitor_stop_still_repairs_unvisited_active_tail
/// Given closed 1 完整，active 3 含完整块及半写尾，visitor 首次停止
/// When Forward build
/// Then 只交付一块，仍截尾并返回 closed 1 与可追加 storage
#[tokio::test]
async fn visitor_stop_still_repairs_unvisited_active_tail() {
    file_build_contract_test_inner::visitor_stop_still_repairs_unvisited_active_tail().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: visitor_stop_does_not_hide_active_corruption
/// Given Forward 的 active 中间损坏，visitor 在 closed 首次停止
/// When build
/// Then 返回 Corrupted，停止历史读取不跳过 active 校验
#[tokio::test]
async fn visitor_stop_does_not_hide_active_corruption() {
    file_build_contract_test_inner::visitor_stop_does_not_hide_active_corruption().await;
}

/// 契约：AL-03 / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: visitor_stop_skips_unread_closed_segments
/// Given 有损坏的关闭段排在停止点之后，活动段可用或为空
/// When visitor 首次成功停止
/// Then 跳过未读关闭段，返回已发现句柄及可追加的 owner
#[tokio::test]
async fn visitor_stop_skips_unread_closed_segments() {
    file_build_contract_test_inner::visitor_stop_skips_unread_closed_segments().await;
}

/// 契约：AL-03 / AppendLogVisitor::visit_empty_active / FileAppendLogBuilder::build
/// Given 空活动段或可截断到空的活动段，以及含数据和空的关闭段
/// When 按正序或倒序 build，或 visitor 在空活动段通知时停止或报错
/// Then 只按顺序通知活动段为空，且尊重停止或错误返回
#[tokio::test]
async fn visit_empty_active() {
    file_build_contract_test_inner::visit_empty_active().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: visitor_error_aborts_build_with_original_kind
/// Given active 两完整块，visitor 首次返回 PermissionDenied
/// When Forward/Backward build
/// Then 返回 PermissionDenied，visitor 仅一次，不返回 storage
#[tokio::test]
async fn visitor_error_aborts_build_with_original_kind() {
    file_build_contract_test_inner::visitor_error_aborts_build_with_original_kind().await;
}

/// 契约：AL-03 / Layout::validate_structure_id / FileAppendLogBuilder::build
/// @api:src/file.rs（共享 trait：src/storage.rs）
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario Outline: rebuild_renews_owner_but_preserves_closed_key
/// Given closed 1 与 active 3 完整，首次 build 的 storage 已丢弃但保留句柄
/// When 再次 build
/// Then 新旧 closed 不相等但 key 均为 00000001，新 storage 可向 3 追加
#[tokio::test]
async fn rebuild_renews_owner_but_preserves_closed_key() {
    file_build_contract_test_inner::rebuild_renews_owner_but_preserves_closed_key().await;
}
