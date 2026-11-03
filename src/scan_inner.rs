use super::*;
use pi_result::InteropResultExt;

pub(super) fn new<'a, D: BlockDecoder>(
    decoder: &'a D,
    input: &'a [u8],
    order: ReadOrder,
    tail: TailMode,
) -> pi_result::Result<BlockScanner<'a, D>> {
    let valid_end = match tail {
        TailMode::Strict => input.len(),
        TailMode::RecoverActive => decoder.find_last_complete(input)?.unwrap_or(0),
    };
    if valid_end > input.len() {
        return Err(invalid_data(
            "decoder returned a tail boundary outside input",
        ));
    }

    // 尾部探测只给出候选结束位置，不能证明此前连续有效。
    // 始终从头严格验证整个保留前缀，避免完整尾块掩盖中间损坏；只保存一个偏移。
    let mut offset = 0;
    while offset < valid_end {
        let remaining = &input[offset..valid_end];
        let block = decoder.decode_forward(remaining)?;
        validate_block(remaining, &block, ReadOrder::Forward)?;
        offset += block.encoded_len();
    }

    Ok(BlockScanner {
        decoder,
        input,
        order,
        remaining: 0..valid_end,
        boundary: ScanBoundary {
            input_len: input.len(),
            valid_end,
        },
    })
}

pub(super) fn next_block<'a, D: BlockDecoder>(
    scanner: &mut BlockScanner<'a, D>,
) -> pi_result::Result<Option<LocatedBlock<'a>>> {
    if scanner.remaining.is_empty() {
        return Ok(None);
    }

    let remaining = &scanner.input[scanner.remaining.clone()];
    let block = match scanner.order {
        ReadOrder::Forward => scanner.decoder.decode_forward(remaining)?,
        ReadOrder::Backward => scanner.decoder.decode_backward(remaining)?,
    };
    validate_block(remaining, &block, scanner.order)?;

    // 解码与边界检查全部成功后再提交游标；任何错误均保留原范围供调用方重试。
    let offset = match scanner.order {
        ReadOrder::Forward => {
            let offset = scanner.remaining.start;
            scanner.remaining.start += block.encoded_len();
            offset
        }
        ReadOrder::Backward => {
            scanner.remaining.end -= block.encoded_len();
            scanner.remaining.end
        }
    };
    Ok(Some(LocatedBlock { offset, block }))
}

pub(super) fn boundary<D: BlockDecoder>(scanner: &BlockScanner<'_, D>) -> ScanBoundary {
    scanner.boundary
}

// 不解释格式，仅检查 decoder 返回了当前范围首/尾的非空借用块。
// 防止不合规 decoder 造成零进展、越界或返回与输入相对偏移不符的视图。
fn validate_block(
    input: &[u8],
    block: &DecodedBlock<'_>,
    order: ReadOrder,
) -> pi_result::Result<()> {
    let len = block.encoded_len();
    if len == 0 || len > input.len() {
        return Err(invalid_data("decoder returned an invalid block length"));
    }
    let start = match order {
        ReadOrder::Forward => 0,
        ReadOrder::Backward => input.len() - len,
    };
    if block.encoded().as_ptr() != input[start..].as_ptr() {
        return Err(invalid_data(
            "decoder block does not borrow the requested input boundary",
        ));
    }
    Ok(())
}

fn invalid_data(message: &str) -> pi_result::Error {
    // 此处构造的必为 Err，分类转换不会产生成功值。
    Err::<(), _>(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        message,
    ))
    .into_classified_error()
    .expect_err("invalid data conversion must fail")
}
