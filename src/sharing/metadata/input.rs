use anyhow::{anyhow, bail, Result};
use percent_encoding::percent_decode_str;

const INFO_HASH_BYTES: usize = 20;
const HEX_LEN: usize = INFO_HASH_BYTES * 2;
const BASE32_LEN: usize = INFO_HASH_BYTES * 8 / 5;

pub fn parse_info_hash(input: &str) -> Result<[u8; 20]> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("an info hash or magnet URI is required");
    }
    if is_magnet(trimmed) {
        return parse_magnet(trimmed);
    }
    if trimmed.len() != HEX_LEN {
        bail!("an info hash must be {HEX_LEN} hexadecimal characters");
    }
    decode_hex(trimmed)
}

fn is_magnet(input: &str) -> bool {
    input
        .get(..7)
        .map(|prefix| prefix.eq_ignore_ascii_case("magnet:"))
        .unwrap_or(false)
}

fn parse_magnet(input: &str) -> Result<[u8; 20]> {
    let rest = &input[7..];
    let query = match rest.split_once('?') {
        Some((_, query)) => query,
        None => bail!("magnet URI has no xt parameter"),
    };
    let mut found: Option<[u8; 20]> = None;
    let mut saw_xt = false;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let Some((raw_key, raw_value)) = pair.split_once('=') else {
            continue;
        };
        let key = decode_component(raw_key)?;
        if !key.eq_ignore_ascii_case("xt") {
            continue;
        }
        saw_xt = true;
        let value = decode_component(raw_value)?;
        let decoded = parse_xt(&value)?;
        match found {
            Some(existing) if existing == decoded => {
                bail!("magnet URI has duplicate xt values for the same info hash");
            }
            Some(_) => bail!("magnet URI has conflicting xt values"),
            None => found = Some(decoded),
        }
    }
    if !saw_xt {
        bail!("magnet URI has no xt parameter");
    }
    found.ok_or_else(|| anyhow!("magnet URI has no supported xt parameter"))
}

fn decode_component(raw: &str) -> Result<String> {
    let plus_decoded = raw.replace('+', " ");
    percent_decode_str(&plus_decoded)
        .decode_utf8()
        .map(|value| value.into_owned())
        .map_err(|_| anyhow!("magnet parameter is not valid UTF-8"))
}

fn parse_xt(value: &str) -> Result<[u8; 20]> {
    let lower = value.to_ascii_lowercase();
    let Some(digest) = lower.strip_prefix("urn:btih:") else {
        if lower.starts_with("urn:btmh:") {
            bail!("BitTorrent v2 multihash xt values are not supported");
        }
        bail!("unsupported magnet xt scheme");
    };
    match digest.len() {
        HEX_LEN => decode_hex(digest),
        BASE32_LEN => decode_base32(digest),
        _ => bail!("btih value must be {HEX_LEN} hex or {BASE32_LEN} base32 characters"),
    }
}

fn decode_hex(value: &str) -> Result<[u8; 20]> {
    let bytes = hex::decode(value).map_err(|_| anyhow!("info hash is not valid hexadecimal"))?;
    bytes
        .try_into()
        .map_err(|_| anyhow!("info hash must be {INFO_HASH_BYTES} bytes"))
}

fn decode_base32(value: &str) -> Result<[u8; 20]> {
    if value.len() != BASE32_LEN {
        bail!("btih base32 value must be {BASE32_LEN} characters");
    }
    let mut bytes = Vec::with_capacity(INFO_HASH_BYTES);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in value.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => bail!("btih value contains a non-base32 character"),
        } as u32;
        buffer = (buffer << 5) | digit;
        bits += 5;
        while bits >= 8 {
            bits -= 8;
            bytes.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    if bits != 0 && buffer & ((1 << bits) - 1) != 0 {
        bail!("btih base32 value has non-zero padding bits");
    }
    bytes
        .try_into()
        .map_err(|_| anyhow!("btih base32 value does not decode to {INFO_HASH_BYTES} bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX_LOWER: &str = "0123456789abcdef0123456789abcdef01234567";

    fn hash_bytes() -> [u8; 20] {
        let mut bytes = [0u8; 20];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = (index as u8).wrapping_mul(7).wrapping_add(3);
        }
        bytes
    }

    fn base32_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let mut out = String::new();
        let mut buffer: u32 = 0;
        let mut bits: u32 = 0;
        for byte in bytes {
            buffer = (buffer << 8) | *byte as u32;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
            }
        }
        if bits != 0 {
            out.push(ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
        }
        out
    }

    #[test]
    fn accepts_lower_and_upper_hex() {
        let expected = hex::decode(HEX_LOWER).unwrap();
        let lower = parse_info_hash(HEX_LOWER).unwrap();
        let upper = parse_info_hash(&HEX_LOWER.to_ascii_uppercase()).unwrap();
        let padded = parse_info_hash(&format!("  {}  ", HEX_LOWER)).unwrap();
        assert_eq!(lower.to_vec(), expected);
        assert_eq!(upper, lower);
        assert_eq!(padded, lower);
    }

    #[test]
    fn accepts_magnets_with_extra_parameters() {
        let expected = parse_info_hash(HEX_LOWER).unwrap();
        let upper = format!(
            "magnet:?dn=item&xt=urn:btih:{}&tr=udp://x",
            HEX_LOWER.to_ascii_uppercase()
        );
        assert_eq!(parse_info_hash(&upper).unwrap(), expected);
        let encoded = format!("magnet:?xt=urn%3Abtih%3A{}&dn=hello+world", HEX_LOWER);
        assert_eq!(parse_info_hash(&encoded).unwrap(), expected);
    }

    #[test]
    fn accepts_base32_btih_values() {
        let bytes = hash_bytes();
        let encoded = base32_encode(&bytes);
        assert_eq!(encoded.len(), BASE32_LEN);
        let magnet = format!("magnet:?xt=urn:btih:{encoded}");
        assert_eq!(parse_info_hash(&magnet).unwrap(), bytes);
        let lower = format!("magnet:?xt=urn:btih:{}", encoded.to_ascii_lowercase());
        assert_eq!(parse_info_hash(&lower).unwrap(), bytes);
    }

    #[test]
    fn decodes_all_zero_and_all_one_base32_vectors() {
        assert_eq!(
            parse_info_hash(&format!("magnet:?xt=urn:btih:{}", "A".repeat(32))).unwrap(),
            [0u8; 20]
        );
        assert_eq!(
            parse_info_hash(&format!("magnet:?xt=urn:btih:{}", "7".repeat(32))).unwrap(),
            [0xffu8; 20]
        );
    }

    #[test]
    fn rejects_conflicting_and_duplicate_xt_values() {
        let one = format!(
            "magnet:?xt=urn:btih:{HEX_LOWER}&xt=urn:btih:{}",
            "f".repeat(40)
        );
        assert!(parse_info_hash(&one).is_err());
        let duplicate = format!("magnet:?xt=urn:btih:{HEX_LOWER}&xt=urn:btih:{HEX_LOWER}");
        assert!(parse_info_hash(&duplicate).is_err());
    }

    #[test]
    fn rejects_unsupported_xt_schemes() {
        assert!(parse_info_hash("magnet:?xt=urn:btmh:1220deadbeef").is_err());
        assert!(
            parse_info_hash("magnet:?xt=urn:sha1:0123456789abcdef0123456789abcdef01234567")
                .is_err()
        );
        assert!(parse_info_hash("magnet:?xt=foo").is_err());
    }

    #[test]
    fn rejects_malformed_inputs() {
        assert!(parse_info_hash("").is_err());
        assert!(parse_info_hash("   ").is_err());
        assert!(parse_info_hash("magnet:?dn=item").is_err());
        assert!(parse_info_hash("magnet:?xt=urn:btih:").is_err());
        assert!(parse_info_hash(&"a".repeat(39)).is_err());
        assert!(parse_info_hash(&"g".repeat(40)).is_err());
        assert!(parse_info_hash(&"z".repeat(32)).is_err());
        assert!(parse_info_hash(&format!("magnet:?xt=urn:btih:{}", "A".repeat(31))).is_err());
        assert!(parse_info_hash(&format!("magnet:?xt=urn:btih:{}", "A".repeat(33))).is_err());
    }
}
