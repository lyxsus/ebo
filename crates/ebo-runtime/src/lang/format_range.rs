//! Format one complete top-level declaration in a lossless source tree.

use super::format;
use ebo_syntax::{Diagnostic, Entry, Kind, TextRange, parse};

#[derive(Debug, PartialEq, Eq)]
pub struct FormatEdit {
    pub range: TextRange,
    pub replacement: String,
}

/// Accepts the exact half-open UTF-8 byte span from the first declaration
/// token through the terminating dot. Inline comments within that span go
/// through the formatter. Leading and trailing comments stay in the document
/// with their original bytes. Invalid spans, expression entries and unchanged
/// declarations yield no edit. Malformed documents yield their first diagnostic.
pub fn format_declaration(
    source: &str,
    entry: Entry,
    range: TextRange,
) -> Result<Option<FormatEdit>, Diagnostic> {
    let parsed = parse(source, entry);
    if let Some(error) = parsed.diagnostics.first() {
        return Err(error.clone());
    }
    let Some(original) = source.get(usize::from(range.start())..usize::from(range.end())) else {
        return Ok(None);
    };
    if entry == Entry::Expression || range.is_empty() {
        return Ok(None);
    }

    let root = parsed.root();
    let mut start = None;
    let mut complete = false;
    for item in root.children_with_tokens() {
        match item.kind() {
            Kind::Space | Kind::Comment => continue,
            Kind::Dot if item.as_token().is_some() => {
                if start.take() == Some(range.start()) && item.text_range().end() == range.end() {
                    complete = true;
                    break;
                }
            }
            _ => {
                start.get_or_insert(item.text_range().start());
            }
        }
    }
    if !complete {
        return Ok(None);
    }

    // A single-line declaration still needs the surrounding document's
    // newline convention when the formatter introduces line breaks.
    let crlf = root
        .descendants_with_tokens()
        .filter_map(|item| item.into_token())
        .any(|token| token.kind() == Kind::Space && token.text().contains("\r\n"));
    let newline = if crlf { "\r\n" } else { "\n" };
    let isolated = parse(&format!("{original}{newline}"), entry);
    let formatted = format(&isolated).map_err(|mut error| {
        error.range = range;
        error
    })?;
    let replacement = formatted.strip_suffix(newline).unwrap_or(&formatted);
    Ok((replacement != original).then(|| FormatEdit {
        range,
        replacement: replacement.to_owned(),
    }))
}
