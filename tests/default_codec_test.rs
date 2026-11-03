//! AL-06：契约来自两份设计文档与冻结公共符号。

#[path = "support/default_codec_test_inner.rs"]
mod default_codec_test_inner;

/// 契约：AL-06 / design/append-log/design.md / DefaultBlockCodec
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// Scenario: default_codec_exposes_sixty_four_mebibyte_limit_and_external_limit
/// Given 默认 codec 和自定义上限 1234 的 codec
/// When 读取 Payload 上限
/// Then 默认常量与实例均为 64 * 1024 * 1024，自定义实例为 1234
#[test]
fn default_codec_exposes_sixty_four_mebibyte_limit_and_external_limit() {
    default_codec_test_inner::default_codec_exposes_sixty_four_mebibyte_limit_and_external_limit();
}

/// 契约：AL-06 / design/append-log/design.md / DefaultBlockCodec
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// Scenario: codec_encodes_the_frozen_v1_layout
/// Given 上限 1024，序号 1，Flags 0，Payload abc
/// When 编码 V1 块
/// Then 双 BodyLen 为 19，全部字段及独立 CRC32 匹配冻结布局
#[test]
fn codec_encodes_the_frozen_v1_layout() {
    default_codec_test_inner::codec_encodes_the_frozen_v1_layout();
}

/// 契约：AL-06 / design/append-log/design.md / DefaultBlockCodec
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// Scenario: forward_and_backward_decoding_returns_a_borrowed_complete_block
/// Given 序号 7，Flags 0，Payload payload 的块
/// When 正向及反向解码
/// Then 返回原完整块与 Payload，序号 7，Flags 0，长度不变
#[test]
fn forward_and_backward_decoding_returns_a_borrowed_complete_block() {
    default_codec_test_inner::forward_and_backward_decoding_returns_a_borrowed_complete_block();
}

/// 契约：AL-06 / design/append-log/design.md / DefaultBlockCodec
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// Scenario: strict_decoding_rejects_invalid_fields_and_crc
/// Given CRC 损坏块、零序号、Flags 1 或超默认上限 Payload
/// When 解码损坏块或编码非法输入
/// Then 每种非法输入均失败
#[test]
fn strict_decoding_rejects_invalid_fields_and_crc() {
    default_codec_test_inner::strict_decoding_rejects_invalid_fields_and_crc();
}

/// 契约：AL-06 / design/append-log/design.md / DefaultBlockCodec
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// Scenario: tail_recovery_returns_the_last_complete_block_boundary
/// Given 两个完整块后附加半写块和 garbage，另有空输入
/// When 查找最后完整块边界
/// Then 返回第二完整块末尾，空输入返回 None
#[test]
fn tail_recovery_returns_the_last_complete_block_boundary() {
    default_codec_test_inner::tail_recovery_returns_the_last_complete_block_boundary();
}

/// 契约：AL-06 / design/append-log/design.md / DefaultBlockCodec
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// Scenario: tail_recovery_does_not_treat_payload_magic_as_a_block_start
/// Given Payload 为 prefix-pial-suffix 的块后附加 torn-tail
/// When 查找最后完整块边界
/// Then 返回原块末尾，不误认 Payload 内 Magic
#[test]
fn tail_recovery_does_not_treat_payload_magic_as_a_block_start() {
    default_codec_test_inner::tail_recovery_does_not_treat_payload_magic_as_a_block_start();
}
