//! AL-06：契约采用两份设计文档和冻结公共符号，不依赖额外设计索引。

#[path = "support/append_stream_test_inner.rs"]
mod append_stream_test_inner;

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: append_stream_combines_chunks_into_one_recoverable_block_and_returns_active_size
/// Given 序号 1 的块分为 3 个 chunk
/// When 追加流后释放 owner 并重建
/// Then 返回块长度且恢复唯一完整原块
#[tokio::test]
async fn append_stream_combines_chunks_into_one_recoverable_block_and_returns_active_size() {
    append_stream_test_inner::append_stream_combines_chunks_into_one_recoverable_block_and_returns_active_size().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: ordinary_append_cannot_interleave_between_stream_chunks
/// Given 同一 Arc owner 的流暂停在两个 chunk 间
/// When 并发提交普通追加后释放流
/// Then 普通追加等待，恢复顺序为完整流块再普通块
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ordinary_append_cannot_interleave_between_stream_chunks() {
    append_stream_test_inner::ordinary_append_cannot_interleave_between_stream_chunks().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: rotate_cannot_interleave_between_stream_chunks
/// Given 同一 Arc owner 的流暂停在两个 chunk 间
/// When 并发提交轮转后释放流
/// Then 轮转等待，旧段含完整块，新段为空
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rotate_cannot_interleave_between_stream_chunks() {
    append_stream_test_inner::rotate_cannot_interleave_between_stream_chunks().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: empty_stream_is_invalid_input_and_leaves_active_unchanged
/// Given 空活动文件和空流
/// When 追加空流
/// Then 返回 InvalidInput 且文件大小不变
#[tokio::test]
async fn empty_stream_is_invalid_input_and_leaves_active_unchanged() {
    append_stream_test_inner::empty_stream_is_invalid_input_and_leaves_active_unchanged().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: all_empty_chunks_are_invalid_input_and_leave_active_unchanged
/// Given 空活动文件和两个空 chunk
/// When 追加该流
/// Then 返回 InvalidInput 且文件大小不变
#[tokio::test]
async fn all_empty_chunks_are_invalid_input_and_leave_active_unchanged() {
    append_stream_test_inner::all_empty_chunks_are_invalid_input_and_leave_active_unchanged().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: stream_error_after_prefix_preserves_prefix_and_returns_dependency_error
/// Given 流先交付半块再返回 Dependency
/// When 追加该流
/// Then 返回 Dependency，文件精确保留半块前缀
#[tokio::test]
async fn stream_error_after_prefix_preserves_prefix_and_returns_dependency_error() {
    append_stream_test_inner::stream_error_after_prefix_preserves_prefix_and_returns_dependency_error().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: stream_error_after_prefix_invalidates_instance
/// Given 同一 owner 已写半块且流失败
/// When 向该 owner 追加完整块
/// Then 返回 InvalidState，文件前缀不变
#[tokio::test]
async fn stream_error_after_prefix_invalidates_instance() {
    append_stream_test_inner::stream_error_after_prefix_invalidates_instance().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: stream_cancellation_after_prefix_invalidates_instance
/// Given 同一 Arc owner 已写半块并等待下一 chunk
/// When 取消流任务后向同一 owner 追加完整块
/// Then 确认任务取消，追加返回 InvalidState，文件前缀不变
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stream_cancellation_after_prefix_invalidates_instance() {
    append_stream_test_inner::stream_cancellation_after_prefix_invalidates_instance().await;
}

/// 契约：AL-06 / design/append-log/design.md / AppendLog::append_stream
/// @api:src/storage.rs
/// @impl:src/file_inner.rs
/// @kind: contract
/// Scenario: stream_cancellation_before_first_chunk_keeps_same_owner_available
/// Given 只 build 一次的 Arc owner，流已被轮询但未交付首 chunk，文件大小为 0
/// When 取消流任务后向同一 owner 追加序号 1 的完整块
/// Then 确认任务取消，追加成功，返回长度及文件大小均为块长度，文件字节精确等于完整块
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stream_cancellation_before_first_chunk_keeps_same_owner_available() {
    append_stream_test_inner::stream_cancellation_before_first_chunk_keeps_same_owner_available()
        .await;
}
