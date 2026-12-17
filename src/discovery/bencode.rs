use anyhow::{bail, Result};

const MAX_DEPTH: usize = 32;

pub(crate) fn guard_bencode(payload: &[u8]) -> Result<()> {
    let mut cursor = 0;
    guard_value(payload, &mut cursor, 0)
}

fn guard_value(buf: &[u8], cursor: &mut usize, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        bail!("bencode nesting exceeds the depth limit");
    }
    let Some(byte) = buf.get(*cursor).copied() else {
        bail!("bencode value is truncated");
    };
    match byte {
        b'i' => {
            *cursor += 1;
            let negative = buf.get(*cursor) == Some(&b'-');
            if negative {
                *cursor += 1;
            }
            let start = *cursor;
            while matches!(buf.get(*cursor), Some(b'0'..=b'9')) {
                *cursor += 1;
            }
            if *cursor == start || buf.get(*cursor) != Some(&b'e') {
                bail!("bencode integer is malformed");
            }
            let mut value: i128 = 0;
            for digit in &buf[start..*cursor] {
                value = value
                    .checked_mul(10)
                    .and_then(|current| current.checked_add(i128::from(digit - b'0')))
                    .ok_or_else(|| anyhow::anyhow!("bencode integer is too large"))?;
            }
            if negative {
                value = -value;
            }
            if value < i128::from(i64::MIN) || value > i128::from(i64::MAX) {
                bail!("bencode integer is out of range");
            }
            *cursor += 1;
        }
        b'0'..=b'9' => {
            let start = *cursor;
            while matches!(buf.get(*cursor), Some(b'0'..=b'9')) {
                *cursor += 1;
            }
            if buf.get(*cursor) != Some(&b':') {
                bail!("bencode string length is malformed");
            }
            let mut length: usize = 0;
            for digit in &buf[start..*cursor] {
                length = length
                    .checked_mul(10)
                    .and_then(|current| current.checked_add(usize::from(digit - b'0')))
                    .ok_or_else(|| anyhow::anyhow!("bencode string length is too large"))?;
            }
            *cursor += 1;
            let end = cursor
                .checked_add(length)
                .ok_or_else(|| anyhow::anyhow!("bencode string is too large"))?;
            if end > buf.len() {
                bail!("bencode string is truncated");
            }
            *cursor = end;
        }
        b'l' => {
            *cursor += 1;
            loop {
                match buf.get(*cursor) {
                    Some(b'e') => {
                        *cursor += 1;
                        break;
                    }
                    Some(_) => guard_value(buf, cursor, depth + 1)?,
                    None => bail!("bencode list is truncated"),
                }
            }
        }
        b'd' => {
            *cursor += 1;
            loop {
                match buf.get(*cursor) {
                    Some(b'e') => {
                        *cursor += 1;
                        break;
                    }
                    Some(_) => {
                        guard_value(buf, cursor, depth + 1)?;
                        guard_value(buf, cursor, depth + 1)?;
                    }
                    None => bail!("bencode dictionary is truncated"),
                }
            }
        }
        _ => bail!("bencode value has an invalid type prefix"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_values_with_digits_inside_strings() {
        assert!(guard_bencode(b"d3:key20:11111111111111111111e").is_ok());
        assert!(guard_bencode(b"d3:keyi42ee").is_ok());
        assert!(guard_bencode(b"li1e5:hello1:xe").is_ok());
    }

    #[test]
    fn rejects_numeric_tokens_that_overflow() {
        assert!(guard_bencode(b"33333333333333333333@\x00").is_err());
        assert!(guard_bencode(b"i999999999999999999999e").is_err());
        assert!(guard_bencode(b"d1:xi-999999999999999999999ee").is_err());
    }
}
