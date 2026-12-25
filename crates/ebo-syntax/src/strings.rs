/// Remove only physical string continuations: an unescaped backslash followed
/// by LF or CRLF and immediately following ASCII indentation. All other JSON
/// string escapes and spelling are kept intact for the existing decoder.
/// Call only for a quoted string token (including its optional suffix/prefix).
pub fn normalize_string_continuations(text: &str) -> std::borrow::Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut result = None;
    let mut copied = 0;
    let mut position = 0;
    while position < bytes.len() {
        if bytes[position] != b'\\' {
            position += 1;
            continue;
        }
        let line_end = match bytes.get(position + 1..) {
            Some(rest) if rest.starts_with(b"\r\n") => Some(position + 3),
            Some(rest) if rest.starts_with(b"\n") => Some(position + 2),
            _ => None,
        };
        if let Some(mut end) = line_end {
            while bytes
                .get(end)
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
            {
                end += 1;
            }
            result
                .get_or_insert_with(String::new)
                .push_str(&text[copied..position]);
            copied = end;
            position = end;
        } else {
            // The next byte is escaped, including another backslash.
            position += 2;
        }
    }
    if let Some(mut result) = result {
        result.push_str(&text[copied..]);
        std::borrow::Cow::Owned(result)
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}
