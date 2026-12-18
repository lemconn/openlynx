use serde_json::Value;

/// Parse JSON or JSONC (supporting `//` line comments, `/* ... */` block comments, and trailing commas).
pub(crate) fn parse_jsonc(input: &str) -> Result<Value, String> {
    let stripped = strip_comments_and_trailing_commas(input);
    serde_json::from_str(&stripped).map_err(|err| err.to_string())
}

fn strip_comments_and_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;

    // First pass: strip comments while preserving string literals byte-for-byte.
    while i < bytes.len() {
        if in_string {
            let b = bytes[i];
            out.push(b);
            if b == b'\\' && i + 1 < bytes.len() {
                out.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if bytes[i] == b'"' {
            in_string = true;
            out.push(b'"');
            i += 1;
            continue;
        }

        if bytes[i] == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    if bytes[i] == b'\n' {
                        out.push(b'\n');
                    }
                    i += 1;
                }
                if i + 1 < bytes.len() {
                    i += 2;
                } else {
                    i = bytes.len();
                }
                continue;
            }
        }

        out.push(bytes[i]);
        i += 1;
    }

    // Second pass: remove trailing commas before `]` or `}` outside strings.
    let mut final_out = Vec::with_capacity(out.len());
    let mut j = 0;
    in_string = false;
    while j < out.len() {
        if in_string {
            let b = out[j];
            final_out.push(b);
            if b == b'\\' && j + 1 < out.len() {
                final_out.push(out[j + 1]);
                j += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }

        if out[j] == b'"' {
            in_string = true;
            final_out.push(b'"');
            j += 1;
            continue;
        }

        if out[j] == b',' {
            let mut k = j + 1;
            while k < out.len() && out[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < out.len() && matches!(out[k], b'}' | b']') {
                j += 1;
                continue;
            }
        }

        final_out.push(out[j]);
        j += 1;
    }

    String::from_utf8_lossy(&final_out).into_owned()
}
