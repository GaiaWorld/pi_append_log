//! AL-05：两文档与冻结公共符号为锚点，不要求额外索引；沿用 AL-01/02 测试配对。
#[path = "support/file_archive_contract_test_inner.rs"]
mod file_archive_contract_test_inner;

/// 契约：AL-05 / src/storage.rs::Layout::archive_name_with_affixes / FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: archive_propagates_custom_layout_unsupported_without_changes
/// Given 未覆写修饰方法的自定义布局，seg-1 含完整块 A、seg-2 含 B，build 返回本 owner 的 closed 1
/// When archive 使用显式 prefix 或 suffix（包括空串）；Examples: 空前缀、空后缀、双空串、checkpoint- 前缀、.bak 后缀
/// Then 每组均精确返回 Unsupported，目录所有路径和字节与调用前完全一致，不创建归档或元数据
#[tokio::test]
async fn archive_propagates_custom_layout_unsupported_without_changes() {
    file_archive_contract_test_inner::archive_propagates_custom_layout_unsupported_without_changes(
    )
    .await;
}

/// 契约：AL-05 / design/append-log/design.md / FileAppendLog::archive 同组参数重试边界
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: archive_does_not_search_other_affix_targets
/// Given 串行状态夹具：本 owner 的 closed 1 源已移至其他修饰目标，该目标保留原块 A；本组目标不存在，active 2 含 B
/// When 两次使用本组参数 archive；Examples: 标准目标缺失而 checkpoint- 目标存在，checkpoint- 目标缺失而标准目标存在
/// Then 均精确返回 NotFound，不以其他目标存在认定成功；其他目标、active 及目录全部路径和字节保持不变
#[tokio::test]
async fn archive_does_not_search_other_affix_targets() {
    file_archive_contract_test_inner::archive_does_not_search_other_affix_targets().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: default_affixes_are_literal
/// Given ID 1 与 None、空串、checkpoint-、raw/bak 修饰组合
/// When 调用默认布局修饰命名
/// Then 精确产生 00000001.archive、checkpoint-00000001.archive、00000001、raw00000001bak，不自动补字符
#[test]
fn default_affixes_are_literal() {
    file_archive_contract_test_inner::default_affixes_are_literal();
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: invalid_affixes_are_rejected
/// Given ID 1，修饰含 /、反斜杠、../、盘符、NUL；Windows 另含非法字符及尾随点空格
/// When 分别作为 prefix 或 suffix 命名
/// Then InvalidInput 且无文件副作用
#[test]
fn invalid_affixes_are_rejected() {
    file_archive_contract_test_inner::invalid_affixes_are_rejected();
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: standard_parser_does_not_accept_modified_names
/// Given 标准和修饰归档名
/// When 调用 parse_archive_name
/// Then 仅 00000001.archive 为 Some(1)，checkpoint-00000001.archive、00000001.bak 和 00000001 为 None
#[test]
fn standard_parser_does_not_accept_modified_names() {
    file_archive_contract_test_inner::standard_parser_does_not_accept_modified_names();
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: custom_layout_default_affixes_remain_compatible
/// Given 未覆写修饰方法的自定义宽 ID 布局
/// When 使用 None/None 或显式修饰含空串命名
/// Then None/None 等于标准 archive_name；任一显式修饰返回 Unsupported
#[test]
fn custom_layout_default_affixes_remain_compatible() {
    file_archive_contract_test_inner::custom_layout_default_affixes_remain_compatible();
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: source_only_is_renamed_and_same_parameters_retry
/// Given 本 owner 的 closed 1 含 A，active 2 含 B，目标不存在；标准、checkpoint-、raw/bak 参数各自独立
/// When archive 后同组参数重试
/// Then 均成功，仅目标含 A，源消失，active 不变，key 00000001 不变
#[tokio::test]
async fn source_only_is_renamed_and_same_parameters_retry() {
    file_archive_contract_test_inner::source_only_is_renamed_and_same_parameters_retry().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: coexisting_source_and_target_are_conflict
/// Given 故障夹具：closed 1 含 A，目标为不同哨兵，两者存在
/// When 两次同组参数 archive
/// Then 均 Conflict，两文件及 active 精确字节不变
#[tokio::test]
async fn coexisting_source_and_target_are_conflict() {
    file_archive_contract_test_inner::coexisting_source_and_target_are_conflict().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: missing_source_and_target_are_not_found
/// Given 故障夹具：取得 closed 1 后删除源，目标不存在
/// When 两次同组参数 archive
/// Then 均 NotFound，目录仅有不变的 active 2
#[tokio::test]
async fn missing_source_and_target_are_not_found() {
    file_archive_contract_test_inner::missing_source_and_target_are_not_found().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: target_only_succeeds_without_content_comparison
/// Given 故障夹具：取得 closed 1 后删除源，目标为与 A 不同的哨兵
/// When 两次同组参数 archive
/// Then 均成功，目标和 active 不变，不重建源或创建元数据
#[tokio::test]
async fn target_only_succeeds_without_content_comparison() {
    file_archive_contract_test_inner::target_only_succeeds_without_content_comparison().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: same_path_is_noop_and_recovers_as_segment
/// Given closed 1 含 A、active 2 含 B，prefix/suffix 均显式空串
/// When 两次 archive，丢弃 owner 再 build
/// Then 成功但仍为 segment；恢复 A/B 与 closed 1，新 owner 句柄不同，key 不变，无 archive 文件
#[tokio::test]
async fn same_path_is_noop_and_recovers_as_segment() {
    file_archive_contract_test_inner::same_path_is_noop_and_recovers_as_segment().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: same_path_missing_source_is_not_found
/// Given 故障夹具：取得 closed 1 后删除源，prefix/suffix 均空串
/// When 两次 archive
/// Then 均 NotFound，目录仅有不变 active 2
#[tokio::test]
async fn same_path_missing_source_is_not_found() {
    file_archive_contract_test_inner::same_path_missing_source_is_not_found().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: recovered_handle_archives_with_new_owner
/// Given 旧 owner 已丢弃，新 build 恢复 closed 1 含 A
/// When 以新句柄 checkpoint-/None 归档、同组重试后再次重启
/// Then 归档成功，key 不变；重启不交付 A、无 closed 1，目标精确含 A
#[tokio::test]
async fn recovered_handle_archives_with_new_owner() {
    file_archive_contract_test_inner::recovered_handle_archives_with_new_owner().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: old_owner_handle_is_rejected_before_naming
/// Given 旧句柄保留但旧 owner 已丢弃，新 owner 已恢复同 key；布局记录调用
/// When 新 owner 归档旧句柄
/// Then 返回错误，不调用布局命名，文件不变，新 owner 仍可追加
#[tokio::test]
async fn old_owner_handle_is_rejected_before_naming() {
    file_archive_contract_test_inner::old_owner_handle_is_rejected_before_naming().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: archive_identity_is_validated_before_any_naming
/// Given 自定义宽 ID 100000001 的 recovered_closed，记录公共校验与命名
/// When 标准参数 archive
/// Then 所有命名前校验 ID，目标含 A，key 100000001 不截断
#[tokio::test]
async fn archive_identity_is_validated_before_any_naming() {
    file_archive_contract_test_inner::archive_identity_is_validated_before_any_naming().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: archive_revalidates_identity_and_propagates_rejection
/// Given 自定义布局 build 后拒绝 closed 1 身份并清空事件
/// When archive
/// Then ResourceExhausted，校验但不命名，文件不变
#[tokio::test]
async fn archive_revalidates_identity_and_propagates_rejection() {
    file_archive_contract_test_inner::archive_revalidates_identity_and_propagates_rejection().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: custom_affix_target_must_be_direct_child
/// Given 标准路径合法，显式修饰目标分别为相对路径、root、子目录、越界
/// When archive recovered_closed 1
/// Then InvalidInput，源及 active 不变，无额外文件
#[tokio::test]
async fn custom_affix_target_must_be_direct_child() {
    file_archive_contract_test_inner::custom_affix_target_must_be_direct_child().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: invalid_archive_affixes_preserve_owner_and_files
/// Given 本 owner closed 1 含 A、active 2 含 B
/// When 含 / 或反斜杠的 prefix/suffix archive
/// Then InvalidInput，文件不变，同 owner 后续可追加
#[tokio::test]
async fn invalid_archive_affixes_preserve_owner_and_files() {
    file_archive_contract_test_inner::invalid_archive_affixes_preserve_owner_and_files().await;
}

/// 契约：AL-05 / design/append-log/design.md / Layout 与 FileAppendLog::archive
/// @api:src/file.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: shared_arc_owner_accepts_closed_handle
/// Given 同一 Arc owner 两克隆共享 closed 1 含 A
/// When 并发以 checkpoint-/None 归档同一 closed
/// Then 均成功，仅一份目标 A，源消失，active 不变
#[tokio::test]
async fn shared_arc_owner_accepts_closed_handle() {
    file_archive_contract_test_inner::shared_arc_owner_accepts_closed_handle().await;
}
