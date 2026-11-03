//! @test: AL-01；@api:src/format.rs；@impl:src/format_inner.rs
//! @design-doc: design/append-log/design.md

use pi_append_log::format::{BlockDecoder, DecodedBlock};
use pi_result::{ErrorKind, Result};

fn assert_invalid_input(result: Result<DecodedBlock<'_>>) {
    let error = result.expect_err("contract requires InvalidInput");
    assert_eq!(error.current_context(), &ErrorKind::InvalidInput);
}

pub fn preserves_borrowed_bytes_and_metadata() {
    let bytes = [10, 20, 30, 40];
    for range in [0..4, 0..1, 1..3, 3..4] {
        let payload = &bytes[range];
        for seq in [1, u64::MAX] {
            for flags in [0, 1, 0x8000, 0xffff] {
                let view = DecodedBlock::new(&bytes, payload, seq, flags)
                    .expect("non-V1 bytes and decoder-owned flags must be accepted");
                assert_eq!(view.encoded(), bytes);
                assert_eq!(view.encoded().as_ptr(), bytes.as_ptr());
                assert_eq!(view.encoded_len(), bytes.len());
                assert_eq!(view.payload(), payload);
                assert_eq!(view.payload().as_ptr(), payload.as_ptr());
                assert_eq!(view.block_seq(), seq);
                assert_eq!(view.flags(), flags);
            }
        }
    }
}

pub fn accepts_empty_payload_at_every_boundary() {
    let bytes = [10, 20, 30, 40];
    for offset in 0..=bytes.len() {
        let payload = &bytes[offset..offset];
        let view = DecodedBlock::new(&bytes, payload, 7, 0xffff)
            .expect("empty payload at an inclusive boundary must be accepted");
        assert!(view.payload().is_empty());
        assert_eq!(view.payload().as_ptr(), payload.as_ptr());
        assert_eq!(view.encoded().as_ptr(), bytes.as_ptr());
    }
}

pub fn accepts_single_byte_encoded_with_full_or_empty_payload() {
    let bytes = [42];
    for range in [0..1, 0..0, 1..1] {
        let payload = &bytes[range];
        let view = DecodedBlock::new(&bytes, payload, u64::MAX, 0xffff)
            .expect("a single-byte encoded block must accept full or boundary-empty payloads");
        assert_eq!(view.encoded(), &bytes);
        assert_eq!(view.encoded_len(), 1);
        assert_eq!(view.encoded().as_ptr(), bytes.as_ptr());
        assert_eq!(view.payload(), payload);
        assert_eq!(view.payload().len(), payload.len());
        assert_eq!(view.payload().as_ptr(), payload.as_ptr());
        assert_eq!(view.block_seq(), u64::MAX);
        assert_eq!(view.flags(), 0xffff);
    }
}

pub fn rejects_empty_encoded() {
    let bytes = [10, 20, 30];
    assert_invalid_input(DecodedBlock::new(&bytes[1..1], &bytes[1..1], 7, 0));
}

pub fn rejects_zero_sequence() {
    let bytes = [10, 20, 30];
    assert_invalid_input(DecodedBlock::new(&bytes, &bytes[1..2], 0, 0));
}

pub fn rejects_equal_content_from_another_buffer() {
    let encoded = vec![10, 20, 30];
    let payload = encoded.clone();
    assert_eq!(encoded, payload);
    assert_ne!(encoded.as_ptr(), payload.as_ptr());
    assert_invalid_input(DecodedBlock::new(&encoded, &payload, 7, 0));
}

pub fn rejects_payload_outside_encoded_range() {
    let bytes = [0, 1, 2, 3, 4, 5, 6, 7];
    let encoded = &bytes[2..6];
    for range in [1..3, 5..7, 1..7, 0..1, 7..8] {
        assert_invalid_input(DecodedBlock::new(encoded, &bytes[range], 7, 0));
    }
}

pub fn rejects_empty_payload_outside_encoded_range() {
    let bytes = [0, 1, 2, 3, 4, 5, 6, 7];
    let encoded = &bytes[2..6];
    for offset in [1, 7] {
        assert_invalid_input(DecodedBlock::new(encoded, &bytes[offset..offset], 7, 0));
    }
    let unrelated = vec![42];
    assert_invalid_input(DecodedBlock::new(encoded, &unrelated[0..0], 7, 0));
}

// fixture 的格式策略将非法格式/校验失败分类为 Corrupted；这不是构造器的校验职责。
// 此分类与 pi_result 对 std::io::ErrorKind::InvalidData 的映射一致。
// 独立测试格式：Magic / 非零 u8 序号 / u8 Flags / 单字节 Payload / XOR 校验。
// 仅使用公开构造器；不读取或复用 V1 或芯内实现。
struct ExternalDecoder;

fn external_block(seq: u8, flags: u8, payload: u8) -> [u8; 5] {
    [0xa7, seq, flags, payload, 0xa7 ^ seq ^ flags ^ payload]
}

impl ExternalDecoder {
    fn decode<'a>(&self, encoded: &'a [u8]) -> Result<DecodedBlock<'a>> {
        if encoded.len() != 5
            || encoded[0] != 0xa7
            || encoded[1] == 0
            || encoded[4] != encoded[..4].iter().fold(0, |sum, byte| sum ^ byte)
        {
            return Err(ErrorKind::Corrupted.into());
        }
        DecodedBlock::new(
            encoded,
            &encoded[3..4],
            u64::from(encoded[1]),
            u16::from(encoded[2]),
        )
    }
}

impl BlockDecoder for ExternalDecoder {
    type Block = Vec<u8>;

    fn decode_forward<'a>(&self, input: &'a [u8]) -> Result<DecodedBlock<'a>> {
        self.decode(input.get(..5).ok_or(ErrorKind::Corrupted)?)
    }

    fn decode_backward<'a>(&self, input: &'a [u8]) -> Result<DecodedBlock<'a>> {
        let start = input.len().checked_sub(5).ok_or(ErrorKind::Corrupted)?;
        self.decode(&input[start..])
    }

    fn find_last_complete(&self, input: &[u8]) -> Result<Option<usize>> {
        for end in (5..=input.len()).rev() {
            if self.decode(&input[end - 5..end]).is_ok() {
                return Ok(Some(end));
            }
        }
        Ok(None)
    }
}

pub fn external_decoder_returns_non_v1_borrowed_views() {
    let decoder = ExternalDecoder;
    let block = external_block(9, 0x80, 42);
    let other = external_block(3, 1, 17);
    let forward_input = [block, other].concat();
    let backward_input = [other, block].concat();
    let forward = BlockDecoder::decode_forward(&decoder, &forward_input)
        .expect("external forward decoder must be able to construct a view");
    let backward = BlockDecoder::decode_backward(&decoder, &backward_input)
        .expect("external backward decoder must be able to construct a view");
    for (view, encoded) in [
        (forward, &forward_input[..5]),
        (backward, &backward_input[5..]),
    ] {
        assert_eq!(view.encoded(), block);
        assert_eq!(view.encoded_len(), 5);
        assert_eq!(view.encoded().as_ptr(), encoded.as_ptr());
        assert_eq!(view.payload(), &[42]);
        assert_eq!(view.payload().as_ptr(), encoded[3..4].as_ptr());
        assert_eq!(view.block_seq(), 9);
        assert_eq!(view.flags(), 0x80);
    }
}

pub fn external_decoder_validates_its_own_format() {
    let decoder = ExternalDecoder;
    for index in [0, 4] {
        let mut block = external_block(9, 0x80, 42);
        block[index] ^= 1;
        for result in [
            decoder.decode_forward(&block),
            decoder.decode_backward(&block),
        ] {
            let error = result.expect_err("external decoder must reject its invalid envelope");
            assert_eq!(error.current_context(), &ErrorKind::Corrupted);
        }
    }
}
