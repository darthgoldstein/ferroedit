//! The escaping of literal text (`escapeString` and its kin).

fn units(s: &str) -> impl Iterator<Item = u16> + '_ {
    s.encode_utf16()
}

fn encode(c: u16, out: &mut Vec<u16>) {
    out.extend(units(&format!("\\u{c:04X}")));
}

/// `escapeString` for a literal quoted with `quote`.
pub fn escape_string(text: &[u16], quote: u16) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let template = quote == u16::from(b'`');
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        let replaced: Option<&str> = match c {
            92 => Some("\\\\"),
            34 if quote == 34 => Some("\\\""),
            39 if quote == 39 => Some("\\'"),
            96 if template => Some("\\`"),
            13 if template && text.get(i + 1) == Some(&10) => {
                i += 1;
                Some("\\r\\n")
            }
            10 if template => None,
            9 => Some("\\t"),
            11 => Some("\\v"),
            12 => Some("\\f"),
            8 => Some("\\b"),
            13 => Some("\\r"),
            10 => Some("\\n"),
            0x2028 => Some("\\u2028"),
            0x2029 => Some("\\u2029"),
            0x85 => Some("\\u0085"),
            0 => Some(if text.get(i + 1).is_some_and(|&n| (48..=57).contains(&n)) { "\\x00" } else { "\\0" }),
            1..=31 => {
                encode(c, &mut out);
                i += 1;
                continue;
            }
            _ => None,
        };
        match replaced {
            Some(r) => out.extend(units(r)),
            None => out.push(c),
        }
        i += 1;
    }
    out
}

/// `escapeNonAsciiString`
pub fn escape_non_ascii_string(text: &[u16], quote: u16) -> Vec<u16> {
    let escaped = escape_string(text, quote);
    if escaped.iter().all(|&c| c <= 127) {
        return escaped;
    }
    let mut out = Vec::with_capacity(escaped.len());
    for c in escaped {
        if c > 127 {
            encode(c, &mut out);
        } else {
            out.push(c);
        }
    }
    out
}

/// `escapeJsxAttributeString`
pub fn escape_jsx_attribute_string(text: &[u16], quote: u16) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        match c {
            34 if quote == 34 => out.extend(units("&quot;")),
            39 if quote == 39 => out.extend(units("&apos;")),
            0 => out.extend(units("&#0;")),
            1..=31 | 0x2028 | 0x2029 | 0x85 => out.extend(units(&format!("&#x{c:X};"))),
            _ => out.push(c),
        }
    }
    out
}
