//! @test: AL-01；@design-doc: design/append-log/design.md
//! 设计索引缺失，契约锚点使用票据 AL-01 与 src/format.rs::DecodedBlock::new，不虚构 API 编号。

#[path = "support/decoded_block_test_inner.rs"]
mod decoded_block_test_inner;

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @critical
/// Scenario Outline: preserves_borrowed_bytes_and_metadata
/// Given 编码字节 [10,20,30,40]，Payload 为整个块、首字节、内部两字节或末字节，序号为 1 或 u64::MAX
/// When 使用 Flags 0、1、0x8000 或 0xffff 构造视图
/// Then 完整块与 Payload 的地址和长度均不变，序号与 Flags 原样返回，不要求 V1 或 CRC
#[test]
fn preserves_borrowed_bytes_and_metadata() {
    decoded_block_test_inner::preserves_borrowed_bytes_and_metadata();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario Outline: accepts_empty_payload_at_every_boundary
/// Given 编码字节 [10,20,30,40]，空 Payload 起点为偏移 0、1、2、3、4
/// When 以序号 7 和 Flags 0xffff 构造视图
/// Then 成功且空 Payload 地址仍等于指定边界，含完整块结束位置
#[test]
fn accepts_empty_payload_at_every_boundary() {
    decoded_block_test_inner::accepts_empty_payload_at_every_boundary();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @negative
/// Scenario: rejects_empty_encoded
/// Given encoded 与 Payload 均为同一缓冲偏移 1 的空切片，序号 7
/// When 构造视图
/// Then 返回 InvalidInput
#[test]
fn rejects_empty_encoded() {
    decoded_block_test_inner::rejects_empty_encoded();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @negative
/// Scenario: rejects_zero_sequence
/// Given 非空编码 [10,20,30] 及其内部 Payload [20]
/// When 使用序号 0 构造视图
/// Then 返回 InvalidInput
#[test]
fn rejects_zero_sequence() {
    decoded_block_test_inner::rejects_zero_sequence();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @negative
/// Scenario: rejects_equal_content_from_another_buffer
/// Given 两个同时存活且地址不同的堆缓冲均为 [10,20,30]
/// When 以第一个缓冲为 encoded、第二个缓冲为 Payload 构造视图
/// Then 返回 InvalidInput
#[test]
fn rejects_equal_content_from_another_buffer() {
    decoded_block_test_inner::rejects_equal_content_from_another_buffer();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: rejects_payload_outside_encoded_range
/// Given 父缓冲 [0,1,2,3,4,5,6,7]，encoded 为偏移 2..6
/// When Payload 为 1..3、5..7、1..7、0..1 或 7..8 时构造视图
/// Then 每种情况均返回 InvalidInput，即使两个切片属于同一父缓冲
#[test]
fn rejects_payload_outside_encoded_range() {
    decoded_block_test_inner::rejects_payload_outside_encoded_range();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @negative
/// @edgecase
/// Scenario Outline: rejects_empty_payload_outside_encoded_range
/// Given 父缓冲 [0,1,2,3,4,5,6,7]，encoded 为偏移 2..6
/// When 空 Payload 位于偏移 1 或 7，或另一个独立缓冲的起点
/// Then 每种情况均返回 InvalidInput
#[test]
fn rejects_empty_payload_outside_encoded_range() {
    decoded_block_test_inner::rejects_empty_payload_outside_encoded_range();
}

/// 契约：AL-01 / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @edgecase
/// Scenario Outline: accepts_single_byte_encoded_with_full_or_empty_payload
/// Given 单字节 encoded [42]，Payload 分别为完整 0..1、起点空切片 0..0、终点空切片 1..1
/// When 以序号 u64::MAX、Flags 0xffff 构造视图
/// Then 成功且完整块长度为 1，完整块与 Payload 的内容、长度及地址不变，序号与 Flags 原样保留
#[test]
fn accepts_single_byte_encoded_with_full_or_empty_payload() {
    decoded_block_test_inner::accepts_single_byte_encoded_with_full_or_empty_payload();
}

/// 契约：AL-01 / BlockDecoder / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @critical
/// Scenario: external_decoder_returns_non_v1_borrowed_views
/// Given 外部五字节格式块 [0xa7,9,0x80,42,校验字节]，前后各附加另一个合法块
/// When 经 BlockDecoder 正向或反向解码序号 9 的块
/// Then 返回长度 5 的原地址块、原地址 Payload [42]、序号 9、Flags 0x80
#[test]
fn external_decoder_returns_non_v1_borrowed_views() {
    decoded_block_test_inner::external_decoder_returns_non_v1_borrowed_views();
}

/// 契约：AL-01 / BlockDecoder / DecodedBlock::new
/// @api:src/format.rs
/// @impl:src/format_inner.rs
/// @kind: contract
/// @negative
/// Scenario Outline: external_decoder_validates_its_own_format
/// Given 五字节格式块的 Magic 或校验字节被破坏
/// When 由外部 decoder 正向或反向解码
/// Then 返回 pi_result::ErrorKind::Corrupted；此分类是 fixture 的格式策略，不是构造器强加的规则
#[test]
fn external_decoder_validates_its_own_format() {
    decoded_block_test_inner::external_decoder_validates_its_own_format();
}
