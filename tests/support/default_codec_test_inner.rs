use pi_append_log::format::{
    BlockDecoder, BlockEncoder, DEFAULT_MAGIC_BYTES, DEFAULT_MAX_PAYLOAD_LEN, DEFAULT_VERSION,
    DefaultBlockCodec,
};
use pi_result::{ClassifyErrorKind, ErrorKind};

pub fn v1_skip_ignores_crc_but_still_validates_structure() {
    let codec = DefaultBlockCodec::new(3);
    let mut changed = codec.encode(7, 0, b"abc").unwrap();
    changed[20] = b'x';
    assert!(codec.decode_forward(&changed).is_err());
    assert!(codec.decode_backward(&changed).is_err());
    assert_eq!(codec.find_last_complete(&changed).unwrap(), None);
    let capability = codec.as_crc_skippable().expect("V1 exposes CRC skipping");
    let forward = capability.decode_forward_without_crc(&changed).unwrap();
    let backward = capability.decode_backward_without_crc(&changed).unwrap();
    assert_eq!(forward.payload(), b"xbc");
    assert_eq!(backward.payload(), b"xbc");
    let boundary = capability.find_last_complete_without_crc(&changed).unwrap();
    assert_eq!(boundary, Some(changed.len()));

    for (offset, value) in [(0, 0), (4, 0), (8, 0), (10, 1), (12, 0), (23, 0)] {
        let mut invalid = changed.clone();
        invalid[offset] = value;
        assert!(capability.decode_forward_without_crc(&invalid).is_err());
        assert!(capability.decode_backward_without_crc(&invalid).is_err());
        let boundary = capability.find_last_complete_without_crc(&invalid).unwrap();
        assert_eq!(boundary, None);
    }
    let truncated = &changed[..changed.len() - 1];
    assert!(capability.decode_forward_without_crc(truncated).is_err());
    assert!(capability.decode_backward_without_crc(truncated).is_err());
    let boundary = capability
        .find_last_complete_without_crc(truncated)
        .unwrap();
    assert_eq!(boundary, None);

    let capped_codec = DefaultBlockCodec::new(2);
    let capped = capped_codec.as_crc_skippable().unwrap();
    assert!(capped.decode_forward_without_crc(&changed).is_err());
    assert!(capped.decode_backward_without_crc(&changed).is_err());
    let boundary = capped.find_last_complete_without_crc(&changed).unwrap();
    assert_eq!(boundary, Some(changed.len()));
}

pub fn skip_tail_ignores_v1_block_inside_payload() {
    let codec = DefaultBlockCodec::default();
    let nested = codec.encode(3, 0, b"nested").unwrap();
    let mut outer = codec.encode(2, 0, &nested).unwrap();
    *outer.last_mut().unwrap() ^= 1;
    let stream = [codec.encode(1, 0, b"first").unwrap(), outer].concat();
    let mut with_tail = stream.clone();
    with_tail.extend_from_slice(&codec.encode(4, 0, b"torn").unwrap()[..24]);

    let capped = DefaultBlockCodec::new(1);
    let skip = capped.as_crc_skippable().unwrap();
    for input in [&stream, &with_tail] {
        assert_eq!(
            skip.find_last_complete_without_crc(input).unwrap(),
            Some(stream.len())
        );
    }

    let mut invalid = codec.encode(5, 0, b"broken").unwrap();
    invalid[4] = 0;
    let mut later = codec.encode(6, 0, &nested).unwrap();
    *later.last_mut().unwrap() ^= 1;
    let mut with_gap = [stream, invalid, later].concat();
    let expected_end = with_gap.len();
    with_gap.extend_from_slice(b"torn tail");
    assert_eq!(
        skip.find_last_complete_without_crc(&with_gap).unwrap(),
        Some(expected_end)
    );
}

pub fn skip_tail_prefers_later_end_of_overlapping_candidate() {
    let codec = DefaultBlockCodec::default();
    let skip = codec.as_crc_skippable().unwrap();
    let mut broken = codec.encode(1, 0, b"broken").unwrap();
    broken[4] = 0;

    // 假候选只有自己的头；它借用真实块 payload 的前八字节作为尾部。
    let mut fake_header = codec.encode(2, 0, &[0; 20]).unwrap();
    fake_header.truncate(20);
    let mut payload = 36_u32.to_le_bytes().to_vec();
    payload.extend_from_slice(&[0; 4]);
    payload.extend_from_slice(b"real payload");
    let real = codec.encode(3, 0, &payload).unwrap();
    let real_start = broken.len() + fake_header.len();
    let fake_start = broken.len();
    let input = [broken, fake_header, real].concat();

    let fake = skip
        .decode_forward_without_crc(&input[fake_start..])
        .unwrap();
    assert_eq!(fake_start + fake.encoded_len(), real_start + 28);
    let decoded = codec.decode_forward(&input[real_start..]).unwrap();
    assert_eq!(decoded.payload(), payload);

    let expected_end = input.len();
    let mut with_tail = input.clone();
    with_tail.extend_from_slice(b"torn tail");
    for bytes in [&input, &with_tail] {
        assert_eq!(
            skip.find_last_complete_without_crc(bytes).unwrap(),
            Some(expected_end)
        );
    }
}

// 使用独立实现计算 CRC32，用于验证生产 codec 的覆盖范围和结果，而不是复用被测代码。
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

pub fn default_codec_accepts_payload_above_previous_limit() {
    assert_eq!(DEFAULT_MAX_PAYLOAD_LEN, usize::MAX);
    assert_eq!(
        DefaultBlockCodec::default().max_payload_len(),
        DEFAULT_MAX_PAYLOAD_LEN
    );
    assert_eq!(DefaultBlockCodec::new(1234).max_payload_len(), 1234);
    let codec = DefaultBlockCodec::default();
    let payload = vec![42; 64 * 1024 * 1024 + 1];
    let encoded = codec.encode(1, 0, &payload).unwrap();
    drop(payload);
    assert_eq!(
        codec.decode_forward(&encoded).unwrap().payload().len(),
        64 * 1024 * 1024 + 1
    );
    assert_eq!(codec.decode_backward(&encoded).unwrap().encoded(), encoded);
    assert_eq!(
        codec.find_last_complete(&encoded).unwrap(),
        Some(encoded.len())
    );
}

// 验证 V1 envelope 的每个字段、字段顺序、长度计算、Magic、Version、Payload 和 CRC32。
pub fn codec_encodes_the_frozen_v1_layout() {
    let codec = DefaultBlockCodec::new(1024);
    let encoded = codec.encode(1, 0, b"abc").expect("encode must exist");

    assert_eq!(u32::from_le_bytes(encoded[0..4].try_into().unwrap()), 19);
    assert_eq!(&encoded[4..8], &DEFAULT_MAGIC_BYTES);
    assert_eq!(
        u16::from_le_bytes(encoded[8..10].try_into().unwrap()),
        DEFAULT_VERSION
    );
    assert_eq!(u16::from_le_bytes(encoded[10..12].try_into().unwrap()), 0);
    assert_eq!(u64::from_le_bytes(encoded[12..20].try_into().unwrap()), 1);
    assert_eq!(&encoded[20..23], b"abc");
    assert_eq!(u32::from_le_bytes(encoded[23..27].try_into().unwrap()), 19);
    assert_eq!(
        u32::from_le_bytes(encoded[27..31].try_into().unwrap()),
        crc32(&encoded[..27])
    );
}

// 验证正向和反向解析都返回借用输入的完整 block，并正确暴露 Payload、序号、Flags 和长度。
pub fn forward_and_backward_decoding_returns_a_borrowed_complete_block() {
    let codec = DefaultBlockCodec::default();
    let encoded = codec.encode(7, 0, b"payload").expect("encode must exist");

    let forward = codec
        .decode_forward(&encoded)
        .expect("forward decode must exist");
    assert_eq!(forward.encoded(), encoded.as_slice());
    assert_eq!(forward.payload(), b"payload");
    assert_eq!(forward.block_seq(), 7);
    assert_eq!(forward.flags(), 0);
    assert_eq!(forward.encoded_len(), encoded.len());

    let backward = codec
        .decode_backward(&encoded)
        .expect("backward decode must exist");
    assert_eq!(backward.encoded(), encoded.as_slice());
    assert_eq!(backward.payload(), b"payload");
    assert_eq!(backward.block_seq(), 7);
    assert_eq!(backward.flags(), 0);
    assert_eq!(backward.encoded_len(), encoded.len());

    // 内容相等不足以证明零拷贝；两个方向都必须借用输入的实际子切片。
    for decoded in [forward, backward] {
        assert_eq!(decoded.encoded().as_ptr(), encoded.as_ptr());
        assert_eq!(decoded.payload().as_ptr(), encoded[20..27].as_ptr());
        assert_eq!(decoded.payload().len(), encoded[20..27].len());
    }
}

// 验证严格解析拒绝 CRC 损坏、零序号、未知 Flags 和超过配置上限的 Payload。
pub fn strict_decoding_rejects_invalid_fields_and_crc() {
    let codec = DefaultBlockCodec::default();
    let encoded = codec.encode(1, 0, b"payload").expect("encode must exist");

    let mut invalid_crc = encoded.clone();
    invalid_crc[20] ^= 1;
    for result in [
        codec.decode_forward(&invalid_crc),
        codec.decode_backward(&invalid_crc),
    ] {
        let error = result.expect_err("CRC corruption must fail strict decoding");
        // 公共壳的 InvalidData 是 std::io 分类；pi_result 将其映射为 Corrupted。
        assert_eq!(error.classify_error_kind(), ErrorKind::Corrupted);
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .expect("decoding error must retain its InvalidData source")
                .kind(),
            std::io::ErrorKind::InvalidData
        );
    }

    for result in [
        codec.encode(0, 0, b"payload"),
        codec.encode(1, 1, b"payload"),
        DefaultBlockCodec::new(6).encode(1, 0, b"payload"),
    ] {
        let error = result.expect_err("invalid encoding input must be rejected");
        assert_eq!(error.classify_error_kind(), ErrorKind::InvalidInput);
    }
    let capped = DefaultBlockCodec::new(6);
    assert!(capped.decode_forward(&encoded).is_err());
    assert!(capped.decode_backward(&encoded).is_err());
    assert_eq!(
        capped.find_last_complete(&encoded).unwrap(),
        Some(encoded.len())
    );
}

// 验证尾部恢复可以跳过半写 block 和垃圾，并返回最后一个完整 block 的结束偏移；空输入返回 None。
pub fn tail_recovery_returns_the_last_complete_block_boundary() {
    let codec = DefaultBlockCodec::default();
    let first = codec.encode(1, 0, b"first").expect("encode must exist");
    let second = codec.encode(2, 0, b"second").expect("encode must exist");
    let mut stream = first.clone();
    stream.extend_from_slice(&second);
    let complete_len = stream.len();
    stream.extend_from_slice(&second[..second.len() - 3]);
    stream.extend_from_slice(b"garbage");

    assert_eq!(
        codec.find_last_complete(&stream).unwrap(),
        Some(complete_len)
    );
    assert_eq!(codec.find_last_complete(&[]).unwrap(), None);
}

// 验证 Payload 内出现与 Magic 相同的字节时，尾部探测仍会回到真正的 block 起点并完成严格校验。
pub fn tail_recovery_does_not_treat_payload_magic_as_a_block_start() {
    let codec = DefaultBlockCodec::default();
    let block = codec
        .encode(1, 0, b"prefix-pial-suffix")
        .expect("encode must exist");
    let mut input = block.clone();
    input.extend_from_slice(b"torn-tail");

    assert_eq!(codec.find_last_complete(&input).unwrap(), Some(block.len()));
}
