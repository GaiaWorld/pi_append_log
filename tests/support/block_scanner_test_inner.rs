//! @test: AL-02; @api:src/scan.rs; @impl:src/scan_inner.rs
//! @design-doc: design/append-log/design.md
use pi_append_log::scan::{BlockScanner, TailMode};
use pi_append_log::{BlockDecoder, BlockEncoder, DecodedBlock, DefaultBlockCodec, ReadOrder};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const ORDERS: [ReadOrder; 2] = [ReadOrder::Forward, ReadOrder::Backward];
const MODES: [TailMode; 2] = [TailMode::Strict, TailMode::RecoverActive];

pub fn traversal_uses_decoder_for_requested_direction() {
    let input = [block(1, b"a"), block(2, b"bb"), block(3, b"ccc")].concat();
    for order in ORDERS {
        for mode in MODES {
            let decoder = FaultDecoder::default();
            let mut scanner = BlockScanner::new(&decoder, &input, order, mode).unwrap();
            for seq in if order == ReadOrder::Forward {
                [1, 2, 3]
            } else {
                [3, 2, 1]
            } {
                // Exclude construction and earlier traversal calls. Only direction, not count,
                // is contractual; a decoder may receive a block or a larger remaining slice.
                decoder.forward_calls.store(0, Ordering::SeqCst);
                decoder.backward_calls.store(0, Ordering::SeqCst);
                let located = scanner.next_block().unwrap().expect("next block");
                assert_eq!(located.block.block_seq(), seq);
                let forward = decoder.forward_calls.load(Ordering::SeqCst);
                let backward = decoder.backward_calls.load(Ordering::SeqCst);
                match order {
                    ReadOrder::Forward => {
                        assert!(forward > 0, "Forward must use decode_forward");
                        assert_eq!(backward, 0, "Forward must not use decode_backward");
                    }
                    ReadOrder::Backward => {
                        assert!(backward > 0, "Backward must use decode_backward");
                        assert_eq!(forward, 0, "Backward must not use decode_forward");
                    }
                }
            }
            exhausted(&mut scanner);
        }
    }
}

pub fn non_v1_middle_corruption_fails_during_construction() {
    let decoder = TinyDecoder;
    for garbage in [false, true] {
        for order in ORDERS {
            for mode in MODES {
                let mut input = vec![
                    0xd3, 7, 0xaa, 0x7e, 0xd3, 5, 0xcc, 0x00, 0xd3, 3, 0xbb, 0x7e,
                ];
                if garbage {
                    input.extend_from_slice(&[0xfe, 0xed]);
                }
                // Assert at construction only: lazy validation at next_block is insufficient.
                assert!(
                    BlockScanner::new(&decoder, &input, order, mode).is_err(),
                    "non-V1 retained middle must be validated during construction: {order:?}, {mode:?}, garbage={garbage}"
                );
            }
        }
    }
}

// Test-only format: marker, nonzero sequence, one payload byte, trailer.
// No default codec participates in successful decoding or tail discovery.
struct TinyDecoder;
impl TinyDecoder {
    fn view<'a>(&self, encoded: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        if encoded.len() != 4 || encoded[0] != 0xd3 || encoded[1] == 0 || encoded[3] != 0x7e {
            return Err(pi_result::Report::new(pi_result::ErrorKind::InvalidInput));
        }
        DecodedBlock::new(encoded, &encoded[2..3], u64::from(encoded[1]), 0x8001)
    }
}
impl BlockDecoder for TinyDecoder {
    type Block = Vec<u8>;
    fn decode_forward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        self.view(&input[..input.len().min(4)])
    }
    fn decode_backward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        self.view(&input[input.len().saturating_sub(4)..])
    }
    fn find_last_complete(&self, input: &[u8]) -> pi_result::Result<Option<usize>> {
        for end in (4..=input.len()).rev() {
            let candidate = &input[end - 4..end];
            if candidate[0] == 0xd3 && candidate[1] != 0 && candidate[3] == 0x7e {
                // Propagate a constructor error instead of treating AL-01's stub as absent data.
                self.view(candidate)?;
                return Ok(Some(end));
            }
        }
        Ok(None)
    }
}

pub fn scans_non_v1_decoder_without_format_assumptions() {
    let decoder = TinyDecoder;
    for order in ORDERS {
        for (mode, tail) in [
            (TailMode::Strict, false),
            (TailMode::RecoverActive, false),
            (TailMode::RecoverActive, true),
        ] {
            let mut backing = vec![0x55; 5];
            backing.extend_from_slice(&[0xd3, 7, 0xaa, 0x7e, 0xd3, 3, 0xbb, 0x7e]);
            if tail {
                backing.extend_from_slice(&[0xfe, 0xed]);
            }
            let original = backing.clone();
            let input = &backing[5..];
            let mut scanner = BlockScanner::new(&decoder, input, order, mode)
                .expect("public scanner accepts non-V1 format");
            boundary(&scanner, if tail { 10 } else { 8 }, 8);
            for index in if order == ReadOrder::Forward {
                [0, 1]
            } else {
                [1, 0]
            } {
                let located = scanner.next_block().unwrap().unwrap();
                let offset = index * 4;
                assert_eq!(located.offset, offset);
                assert_eq!(located.block.block_seq(), [7, 3][index]);
                assert_eq!(located.block.flags(), 0x8001);
                assert_eq!(located.block.encoded(), &input[offset..offset + 4]);
                assert_eq!(located.block.encoded().as_ptr(), input[offset..].as_ptr());
                assert_eq!(located.block.payload(), &input[offset + 2..offset + 3]);
                assert_eq!(
                    located.block.payload().as_ptr(),
                    input[offset + 2..].as_ptr()
                );
            }
            exhausted(&mut scanner);
            boundary(&scanner, input.len(), 8);
            assert_eq!(backing, original);
        }
    }
}

pub fn active_preserves_multiblock_prefix_in_both_orders() {
    let codec = DefaultBlockCodec::default();
    let blocks = [block(9, b"ab"), block(2, b""), block(9, b"xyz")];
    for tail in invalid_tails() {
        for order in ORDERS {
            let mut backing = vec![0x55; 5];
            backing.extend_from_slice(&blocks.concat());
            backing.extend_from_slice(&tail);
            let original = backing.clone();
            let input = &backing[5..];
            let mut scanner = BlockScanner::new(&codec, input, order, TailMode::RecoverActive)
                .expect("recover only invalid tail after multiple blocks");
            boundary(&scanner, input.len(), 89);
            for index in if order == ReadOrder::Forward {
                [0, 1, 2]
            } else {
                [2, 1, 0]
            } {
                let located = scanner.next_block().unwrap().unwrap();
                let offset = [0, 30, 58][index];
                assert_eq!(located.offset, offset);
                assert_eq!(located.block.block_seq(), [9, 2, 9][index]);
                assert_eq!(located.block.encoded(), blocks[index]);
                assert_eq!(located.block.encoded().as_ptr(), input[offset..].as_ptr());
                assert_eq!(
                    located.block.payload(),
                    [b"ab".as_slice(), b"".as_slice(), b"xyz".as_slice()][index]
                );
                assert_eq!(
                    located.block.payload().as_ptr(),
                    input[offset + 20..].as_ptr()
                );
            }
            exhausted(&mut scanner);
            boundary(&scanner, input.len(), 89);
            assert_eq!(backing, original);
        }
    }
}
fn block(seq: u64, payload: &[u8]) -> Vec<u8> {
    DefaultBlockCodec::default()
        .encode(seq, 0, payload)
        .expect("valid fixture")
}
fn invalid_tails() -> Vec<Vec<u8>> {
    let good = block(2, b"xyz");
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    let mut tails = vec![bad.clone(), vec![0xde, 0xad, 0xbe, 0xef]];
    tails.extend((1..good.len()).map(|end| good[..end].to_vec()));
    bad.extend_from_slice(&good[..13]);
    bad.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    tails.push(bad);
    tails
}
fn boundary<D: BlockDecoder>(s: &BlockScanner<'_, D>, input_len: usize, valid_end: usize) {
    assert_eq!(s.boundary().input_len, input_len);
    assert_eq!(s.boundary().valid_end, valid_end);
}
fn exhausted<D: BlockDecoder>(s: &mut BlockScanner<'_, D>) {
    for _ in 0..3 {
        assert!(s.next_block().expect("exhaustion is not error").is_none());
    }
}

pub fn traverses_in_both_orders_with_original_offsets() {
    let blocks = [block(9, b"ab"), block(2, b""), block(9, b"xyz")];
    let codec = DefaultBlockCodec::default();
    let mut backing = vec![0xa5; 5];
    for b in &blocks {
        backing.extend_from_slice(b);
    }
    backing.extend_from_slice(&[0xff; 3]);
    let original = backing.clone();
    let input = &backing[5..94];
    let offsets = [0, 30, 58];
    for order in ORDERS {
        for mode in MODES {
            let mut scanner =
                BlockScanner::new(&codec, input, order, mode).expect("valid nonmonotonic blocks");
            boundary(&scanner, 89, 89);
            let indices = if order == ReadOrder::Forward {
                [0, 1, 2]
            } else {
                [2, 1, 0]
            };
            for index in indices {
                let located = scanner.next_block().unwrap().expect("expected block");
                assert_eq!(located.offset, offsets[index]);
                assert_eq!(located.block.encoded(), blocks[index]);
                assert_eq!(located.block.encoded_len(), blocks[index].len());
                assert_eq!(located.block.block_seq(), [9, 2, 9][index]);
                assert_eq!(located.block.flags(), 0);
                assert_eq!(
                    located.block.encoded().as_ptr(),
                    input[offsets[index]..].as_ptr()
                );
                assert_eq!(
                    located.block.payload(),
                    [b"ab".as_slice(), b"".as_slice(), b"xyz".as_slice()][index]
                );
                assert_eq!(
                    located.block.payload().as_ptr(),
                    input[offsets[index] + 20..].as_ptr()
                );
            }
            exhausted(&mut scanner);
            boundary(&scanner, 89, 89);
        }
    }
    assert_eq!(backing, original);
}
pub fn accepts_empty_input_and_stable_exhaustion() {
    let codec = DefaultBlockCodec::default();
    for order in ORDERS {
        for mode in MODES {
            let mut scanner = BlockScanner::new(&codec, &[], order, mode).expect("empty is valid");
            boundary(&scanner, 0, 0);
            exhausted(&mut scanner);
        }
    }
}
pub fn exhaustion_after_blocks_is_stable() {
    let input = block(4, b"xy");
    let codec = DefaultBlockCodec::default();
    for order in ORDERS {
        for mode in MODES {
            let mut scanner = BlockScanner::new(&codec, &input, order, mode).unwrap();
            assert_eq!(scanner.next_block().unwrap().unwrap().block.block_seq(), 4);
            exhausted(&mut scanner);
            boundary(&scanner, 30, 30);
        }
    }
}
pub fn strict_rejects_every_incomplete_tail_at_construction() {
    let codec = DefaultBlockCodec::default();
    for tail in invalid_tails() {
        for order in ORDERS {
            let mut input = block(1, b"ab");
            input.extend_from_slice(&tail);
            assert!(
                BlockScanner::new(&codec, &input, order, TailMode::Strict).is_err(),
                "tail length {}",
                tail.len()
            );
        }
    }
}
pub fn active_discards_only_invalid_tail() {
    let codec = DefaultBlockCodec::default();
    for tail in invalid_tails() {
        for order in ORDERS {
            let mut input = block(1, b"ab");
            input.extend_from_slice(&tail);
            let original = input.clone();
            let mut scanner = BlockScanner::new(&codec, &input, order, TailMode::RecoverActive)
                .expect("recover tail");
            boundary(&scanner, input.len(), 30);
            let located = scanner.next_block().unwrap().unwrap();
            assert_eq!(located.offset, 0);
            assert_eq!(located.block.encoded(), &input[..30]);
            assert_eq!(located.block.block_seq(), 1);
            exhausted(&mut scanner);
            assert_eq!(input, original);
        }
    }
}
pub fn active_without_complete_block_has_zero_valid_end() {
    let codec = DefaultBlockCodec::default();
    for input in invalid_tails() {
        for order in ORDERS {
            let mut scanner = BlockScanner::new(&codec, &input, order, TailMode::RecoverActive)
                .expect("no complete block is allowed");
            boundary(&scanner, input.len(), 0);
            exhausted(&mut scanner);
        }
    }
}
pub fn strict_rejects_nonempty_input_without_complete_block() {
    let codec = DefaultBlockCodec::default();
    for input in invalid_tails() {
        for order in ORDERS {
            assert!(BlockScanner::new(&codec, &input, order, TailMode::Strict).is_err());
        }
    }
}
pub fn construction_rejects_corruption_inside_retained_prefix() {
    let codec = DefaultBlockCodec::default();
    let mut middle = block(2, b"middle");
    *middle.last_mut().unwrap() ^= 1;
    for garbage in [false, true] {
        for order in ORDERS {
            for mode in MODES {
                let mut input = block(1, b"first");
                input.extend_from_slice(&middle);
                input.extend_from_slice(&block(3, b"last"));
                if garbage {
                    input.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
                }
                assert!(
                    BlockScanner::new(&codec, &input, order, mode).is_err(),
                    "must validate retained middle during construction"
                );
            }
        }
    }
}

// A decoder wrapper uses only public codec methods, avoiding the AL-01 constructor dependency.
// Only public results and absence of renewed tail probing are asserted.
#[derive(Default)]
struct FaultDecoder {
    codec: DefaultBlockCodec,
    forward_calls: AtomicUsize,
    backward_calls: AtomicUsize,
    fail: AtomicBool,
    probe_error: AtomicBool,
    probes: AtomicUsize,
}
impl BlockDecoder for FaultDecoder {
    type Block = Vec<u8>;
    fn decode_forward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        self.forward_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            self.codec.decode_forward(&[])
        } else {
            self.codec.decode_forward(input)
        }
    }
    fn decode_backward<'a>(&self, input: &'a [u8]) -> pi_result::Result<DecodedBlock<'a>> {
        self.backward_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            self.codec.decode_backward(&[])
        } else {
            self.codec.decode_backward(input)
        }
    }
    fn find_last_complete(&self, input: &[u8]) -> pi_result::Result<Option<usize>> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        if self.probe_error.load(Ordering::SeqCst) {
            self.codec.decode_forward(&[]).map(|_| None)
        } else {
            self.codec.find_last_complete(input)
        }
    }
}
pub fn decoder_failure_retries_same_block_without_tail_probe() {
    let blocks = [block(1, b"a"), block(2, b"bb"), block(3, b"ccc")];
    let input = blocks.concat();
    for order in ORDERS {
        for mode in MODES {
            let decoder = FaultDecoder::default();
            let mut scanner = BlockScanner::new(&decoder, &input, order, mode).unwrap();
            assert_eq!(
                decoder.probes.load(Ordering::SeqCst),
                if matches!(mode, TailMode::RecoverActive) {
                    1
                } else {
                    0
                }
            );
            let first = scanner.next_block().unwrap().unwrap();
            assert_eq!(
                first.block.block_seq(),
                if order == ReadOrder::Forward { 1 } else { 3 }
            );
            decoder.fail.store(true, Ordering::SeqCst);
            let expected = if order == ReadOrder::Forward {
                decoder.codec.decode_forward(&[]).unwrap_err()
            } else {
                decoder.codec.decode_backward(&[]).unwrap_err()
            };
            let error = match scanner.next_block() {
                Err(e) => e,
                Ok(_) => panic!("injected error must propagate"),
            };
            assert_eq!(error.current_context(), expected.current_context());
            assert_eq!(error.to_string(), expected.to_string());
            boundary(&scanner, 90, 90);
            decoder.fail.store(false, Ordering::SeqCst);
            let retry = scanner.next_block().unwrap().unwrap();
            assert_eq!(retry.offset, 29);
            assert_eq!(retry.block.block_seq(), 2);
            assert_eq!(retry.block.encoded(), blocks[1]);
            assert_eq!(retry.block.encoded().as_ptr(), input[29..].as_ptr());
            assert_eq!(retry.block.payload(), b"bb");
            let last = scanner.next_block().unwrap().unwrap();
            assert_eq!(
                last.block.block_seq(),
                if order == ReadOrder::Forward { 3 } else { 1 }
            );
            assert_eq!(
                last.offset,
                if order == ReadOrder::Forward { 59 } else { 0 }
            );
            exhausted(&mut scanner);
            assert_eq!(
                decoder.probes.load(Ordering::SeqCst),
                if matches!(mode, TailMode::RecoverActive) {
                    1
                } else {
                    0
                }
            );
        }
    }
}
pub fn active_uses_candidate_probe_and_propagates_its_error() {
    let input = block(1, b"ab");
    for order in ORDERS {
        let decoder = FaultDecoder::default();
        decoder.probe_error.store(true, Ordering::SeqCst);
        let expected = decoder.codec.decode_forward(&[]).unwrap_err();
        let error = match BlockScanner::new(&decoder, &input, order, TailMode::RecoverActive) {
            Err(e) => e,
            Ok(_) => panic!("probe error must propagate"),
        };
        assert_eq!(error.current_context(), expected.current_context());
        assert_eq!(error.to_string(), expected.to_string());
        assert_eq!(decoder.probes.load(Ordering::SeqCst), 1);
        decoder.probes.store(0, Ordering::SeqCst);
        assert!(BlockScanner::new(&decoder, &input, order, TailMode::Strict).is_ok());
        assert_eq!(decoder.probes.load(Ordering::SeqCst), 0);
    }
}
