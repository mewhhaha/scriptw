pub(super) fn parse_sha256(value: &str, field: &str) -> Result<[u8; 32], String> {
    let value = value.as_bytes();
    if value.len() != 64 || !value.iter().all(u8::is_ascii_hexdigit) {
        return Err(format!("{field} must be 64 hexadecimal digits"));
    }
    let mut digest = [0; 32];
    for (byte, pair) in digest.iter_mut().zip(value.chunks_exact(2)) {
        let pair = std::str::from_utf8(pair).expect("validated ASCII hexadecimal digits");
        *byte = u8::from_str_radix(pair, 16).expect("validated pair of hexadecimal digits");
    }
    Ok(digest)
}
