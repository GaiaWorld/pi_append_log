//! AL-04：两文档 + 冻结公共符号为契约；无需额外设计索引或 API/REQ 编号。
//! 声明面只作同名委托；实现面位于 support，不单独收集。
//!
/// 契约：AL-04 / FileAppendLog::rotate；保留独占创建错误语义
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @negative
/// Scenario: conflicting_next_file_is_not_overwritten_by_failed_rotate
/// Given build 后 00000001 含完整块 A，在下一目标 00000002 放置不同的哨兵字节；调用前保存两文件精确字节
/// When rotate 尝试独占创建已存在的 00000002
/// Then 返回错误，立即读取的两文件字节均与调用前一致，目录仍仅有这两文件
#[tokio::test]
async fn conflicting_next_file_is_not_overwritten_by_failed_rotate() {
    file_rotate_contract_test_inner::conflicting_next_file_is_not_overwritten_by_failed_rotate()
        .await;
}
#[path = "support/file_rotate_contract_test_inner.rs"]
mod file_rotate_contract_test_inner;

/// A path snapshot does not change when the owner publishes the next active segment.
#[tokio::test]
async fn active_path_snapshots_follow_published_rotation() {
    file_rotate_contract_test_inner::active_path_snapshots_follow_published_rotation().await;
}

/// 契约：AL-04 / src/file.rs::FileAppendLog::rotate / src/storage.rs::AppendLog
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario Outline: empty_rotate_precedes_next_identity_checks
/// Given 空 active 为默认 99999999、自定义 7（拒绝 8）或 i64::MAX
/// When 连续两次 rotate
/// Then 均为 None，不校验或命名下一 ID、不新增文件，同 owner 仍可追加到原文件
#[tokio::test]
async fn empty_rotate_precedes_next_identity_checks() {
    file_rotate_contract_test_inner::empty_rotate_precedes_next_identity_checks().await;
}

/// 契约：AL-04 / FileAppendLog::rotate
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @negative
/// Scenario: default_exhaustion_keeps_owner_appendable
/// Given 99999999 含完整块 A
/// When rotate
/// Then 返回 ResourceExhausted，不创建 100000000；同 owner 可追加 B，原文件恰为 A+B
#[tokio::test]
async fn default_exhaustion_keeps_owner_appendable() {
    file_rotate_contract_test_inner::default_exhaustion_keeps_owner_appendable().await;
}

/// 契约：AL-04 / FileAppendLog::rotate / Layout::validate_structure_id
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @negative
/// Scenario: layout_exhaustion_precedes_naming_and_keeps_owner
/// Given seg-7 含 A，Layout 拒绝 8
/// When rotate
/// Then 返回 ResourceExhausted，8 被校验但从未命名，无新文件，owner 可追加 B 得 A+B
#[tokio::test]
async fn layout_exhaustion_precedes_naming_and_keeps_owner() {
    file_rotate_contract_test_inner::layout_exhaustion_precedes_naming_and_keeps_owner().await;
}

/// 契约：AL-04 / FileAppendLog::rotate
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario: backend_exhaustion_precedes_layout_and_keeps_owner
/// Given 自定义 active i64::MAX 含 A
/// When rotate
/// Then 返回 ResourceExhausted，不向布局传入 i64::MAX+1，无新文件，owner 可追加 B 得 A+B
#[tokio::test]
async fn backend_exhaustion_precedes_layout_and_keeps_owner() {
    file_rotate_contract_test_inner::backend_exhaustion_precedes_layout_and_keeps_owner().await;
}

/// 契约：AL-04 / FileAppendLog::rotate / FileClosed / ClosedStructure::structure_key
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: successful_rotate_preserves_exact_closed_identity
/// Given 默认 active 1 或自定义宽 ID 100000001，含 A
/// When rotate 后向新 active 追加 B，再 rotate
/// Then 旧句柄 key 精确为原 ID，第二句柄为下一 ID 且不同；A/B 分别保留在原/下一 segment，新 active 空，无归档
/// And 丢弃 storage 再 build，恢复两旧结构；key 相同而新 owner 句柄不等于旧句柄
#[tokio::test]
async fn successful_rotate_preserves_exact_closed_identity() {
    file_rotate_contract_test_inner::successful_rotate_preserves_exact_closed_identity().await;
}

/// 契约：AL-04 / FileAppendLog::rotate / Layout::validate_structure_id
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @critical
/// Scenario: legal_next_identity_is_validated_before_naming
/// Given seg-7 含 A，布局允许 8 并记录公共能力调用
/// When rotate
/// Then 返回 key 00000007，所有 ID 8 命名之前发生校验；seg-8 为空且后续追加只写入 8
#[tokio::test]
async fn legal_next_identity_is_validated_before_naming() {
    file_rotate_contract_test_inner::legal_next_identity_is_validated_before_naming().await;
}

/// 契约：AL-04 / FileAppendLog::rotate；单 owner Arc 串行合同
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @critical
/// Scenario: shared_owner_rotations_close_nonempty_structure_once
/// Given 同一 Arc owner 的 00000001 含 A
/// When 两个任务并发 rotate
/// Then 恰一 Some(key 00000001) 与一 None，仅有含 A 的 1 和空 2；owner 可继续向 2 追加
#[tokio::test]
async fn shared_owner_rotations_close_nonempty_structure_once() {
    file_rotate_contract_test_inner::shared_owner_rotations_close_nonempty_structure_once().await;
}
