const BASE64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub const DEFAULT_PLAYGROUND_BASE: &str = "https://sagox.github.io/planpeek/";

pub fn encode_base64url(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as u32;
        let b1 = if i + 1 < data.len() {
            data[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < data.len() {
            data[i + 2] as u32
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64URL_ALPHABET[((triple >> 18) & 0x3F) as usize] as char);
        out.push(BASE64URL_ALPHABET[((triple >> 12) & 0x3F) as usize] as char);
        if i + 1 < data.len() {
            out.push(BASE64URL_ALPHABET[((triple >> 6) & 0x3F) as usize] as char);
        }
        if i + 2 < data.len() {
            out.push(BASE64URL_ALPHABET[(triple & 0x3F) as usize] as char);
        }
        i += 3;
    }
    out
}

pub fn decode_base64url(input: &str) -> Result<Vec<u8>, String> {
    let s = input.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity((s.len() * 3) / 4);
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let remaining = bytes.len() - i;
        if remaining == 1 {
            return Err("invalid base64url length".to_string());
        }
        let v0 = decode_char(bytes[i])?;
        let v1 = decode_char(bytes[i + 1])?;
        let v2 = if remaining > 2 {
            decode_char(bytes[i + 2])?
        } else {
            0
        };
        let v3 = if remaining > 3 {
            decode_char(bytes[i + 3])?
        } else {
            0
        };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xFF) as u8);
        if remaining > 2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if remaining > 3 {
            out.push((triple & 0xFF) as u8);
        }
        i += 4;
    }
    Ok(out)
}

fn decode_char(b: u8) -> Result<u32, String> {
    match b {
        b'A'..=b'Z' => Ok((b - b'A') as u32),
        b'a'..=b'z' => Ok((b - b'a' + 26) as u32),
        b'0'..=b'9' => Ok((b - b'0' + 52) as u32),
        b'-' | b'+' => Ok(62),
        b'_' | b'/' => Ok(63),
        _ => Err(format!("invalid base64url character '{}'", b as char)),
    }
}

pub fn build_share_url(base_url: &str, plan_text: &str) -> String {
    let base = base_url.trim_end_matches('#');
    let compact = match crate::json::parse_json(plan_text.trim()) {
        Ok(val) => crate::json::to_json_string(&val),
        Err(_) => plan_text.trim().to_string(),
    };
    let encoded = encode_base64url(compact.as_bytes());
    format!("{base}#plan={encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_roundtrip() {
        let sample = "{\"Plan\":{\"Node Type\":\"Seq Scan\",\"Actual Rows\":142000}}";
        let enc = encode_base64url(sample.as_bytes());
        assert!(!enc.contains('='));
        assert!(!enc.contains('+'));
        assert!(!enc.contains('/'));
        let dec = decode_base64url(&enc).unwrap();
        assert_eq!(String::from_utf8(dec).unwrap(), sample);
    }

    #[test]
    fn share_url_uses_fragment_only() {
        let url = build_share_url(DEFAULT_PLAYGROUND_BASE, "Seq Scan on orders");
        assert!(url.starts_with("https://sagox.github.io/planpeek/#plan="));
    }
}
