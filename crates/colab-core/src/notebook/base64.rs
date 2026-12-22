// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Zero-dependency RFC 4648 base64 decoder tailored for Jupyter MIME payloads
//! (such as `image/png` and `image/jpeg` outputs that may contain line breaks).

use crate::error::CoreError;

/// Decodes a standard RFC 4648 base64 string while ignoring ASCII whitespace.
///
/// Returns [`CoreError::InvalidBase64`] if the input contains invalid alphabet
/// characters or a malformed trailing quantum.
pub fn decode_base64(input: &str) -> Result<Vec<u8>, CoreError> {
    let mut cleaned = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        cleaned.push(byte);
    }

    if cleaned.is_empty() {
        return Ok(Vec::new());
    }

    if cleaned.len() % 4 != 0 {
        return Err(CoreError::InvalidBase64 {
            reason: format!(
                "base64 payload length ({}) is not a multiple of 4",
                cleaned.len()
            ),
        });
    }

    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for (chunk_idx, chunk) in cleaned.chunks_exact(4).enumerate() {
        let is_last = (chunk_idx + 1) * 4 == cleaned.len();
        let a = decode_sextet(chunk[0])?;
        let b = decode_sextet(chunk[1])?;

        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err(CoreError::InvalidBase64 {
                    reason: "unexpected '=' padding in base64 stream".to_owned(),
                });
            }
            out.push((a << 2) | (b >> 4));
            break;
        }

        let c = decode_sextet(chunk[2])?;
        if chunk[3] == b'=' {
            if !is_last {
                return Err(CoreError::InvalidBase64 {
                    reason: "unexpected '=' padding before end of base64 stream".to_owned(),
                });
            }
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            break;
        }

        let d = decode_sextet(chunk[3])?;
        out.push((a << 2) | (b >> 4));
        out.push((b << 4) | (c >> 2));
        out.push((c << 6) | d);
    }

    Ok(out)
}

fn decode_sextet(byte: u8) -> Result<u8, CoreError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' | b'-' => Ok(62),
        b'/' | b'_' => Ok(63),
        other => Err(CoreError::InvalidBase64 {
            reason: format!("invalid base64 byte 0x{other:02x}"),
        }),
    }
}
