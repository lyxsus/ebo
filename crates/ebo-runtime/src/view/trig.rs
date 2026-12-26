//! OxTTL yields quads only. An empty graph needs one extra event to keep
//! its name, including when a later block contributes its first assertion.
use super::{BlankNode, Dataset, GraphName, HashMap, HashSet, Triple, scope};
use oxrdf::Quad;
use oxttl::TriGParser;

pub(super) fn load(bytes: &[u8]) -> Result<Dataset, String> {
    let mut blanks = HashMap::<BlankNode, BlankNode>::new();
    let scoped = |q: Quad| {
        let mut name = q.graph_name;
        if let GraphName::BlankNode(b) = &mut name {
            *b = blanks.entry(b.clone()).or_default().clone();
        }
        let mut t = Triple::new(q.subject, q.predicate, q.object);
        scope(&mut t, &mut blanks);
        t.in_graph(name)
    };
    let mut original = TriGParser::new().for_slice(bytes);
    let invalid = |e| format!("invalid TriG ({e})");
    let Some(first) = empty_block(bytes) else {
        let mut failed = None;
        let quads = original.map_while(|event| event.map_err(|e| failed = Some(e)).ok());
        let data = Dataset::from_quads([], quads.map(scoped));
        return failed.map_or(Ok(data), |e| Err(invalid(e)));
    };

    // The original bytes alone decide validity and diagnostic locations.
    original.try_for_each(|event| event.map(drop).map_err(invalid))?;

    with_headers(bytes, first, scoped)
}

fn with_headers(
    bytes: &[u8],
    first: usize,
    mut scoped: impl FnMut(Quad) -> Quad,
) -> Result<Dataset, String> {
    // Drain each source chunk up to the closing brace. In that isolated
    // parser phase the only possible quad is the probe, even if the source
    // itself asserts exactly the same triple. OxTTL resolves BASE, prefixes,
    // anonymous names and labelled blanks in one document-wide context.
    let mut parser = TriGParser::new().low_level();
    let mut remaining = bytes;
    let mut end = Some(first);
    let mut at_header = false;
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut failed = None;
    let quads = std::iter::from_fn(|| {
        loop {
            let (event, header) = if let Some(event) = parser.parse_next() {
                (event, false)
            } else if parser.is_end() {
                return None;
            } else if at_header {
                at_header = false;
                parser.extend_from_slice(b" <urn:ebo:header> a <urn:ebo:header> . ");
                let Some(event) = parser.parse_next() else {
                    failed = Some("invalid TriG (could not read graph header)".into());
                    return None;
                };
                (event, true)
            } else {
                if let Some(i) = end {
                    parser.extend_from_slice(&remaining[..i]);
                    remaining = &remaining[i..];
                    end = empty_block(remaining);
                    at_header = true;
                } else {
                    parser.extend_from_slice(remaining);
                    parser.end();
                }
                continue;
            };
            let q = match event {
                Ok(q) => scoped(q),
                Err(e) => {
                    failed = Some(format!("invalid TriG ({e})"));
                    return None;
                }
            };
            if !q.graph_name.is_default_graph() && !seen.contains(&q.graph_name) {
                seen.insert(q.graph_name.clone());
                names.push(q.graph_name.clone());
            }
            if !header {
                return Some(q);
            }
        }
    });
    let facts = Dataset::from_quads([], quads);
    if let Some(e) = failed {
        return Err(e);
    }
    // Preinstall the complete ordered catalogue. Merging into empty graphs
    // shares the already assembled rows.
    Ok(Dataset::from_quads(names, []).merge(&facts))
}

fn comment_end(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .position(|b| matches!(b, b'\n' | b'\r'))
        .unwrap_or(bytes.len())
}

// Only locate empty blocks. Skip strings, IRI references, comments and
// escaped punctuation in prefixed names. RDF 1.2 annotations start with {|.
fn empty_block(bytes: &[u8]) -> Option<usize> {
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'#' => i += comment_end(&bytes[i..]),
            b'\\' => i += 2,
            b'<' if bytes.get(i + 1) == Some(&b'<') => i += 2,
            b'<' => i += bytes[i..].iter().position(|&c| c == b'>')? + 1,
            b'"' | b'\'' => {
                let width = if bytes[i..].starts_with(&[b; 3]) {
                    3
                } else {
                    1
                };
                let delimiter = &bytes[i..i + width];
                i += width;
                while !bytes.get(i..)?.starts_with(delimiter) {
                    i += if *bytes.get(i)? == b'\\' { 2 } else { 1 };
                }
                i += width;
            }
            b'{' => {
                i += 1;
                loop {
                    match bytes.get(i)? {
                        b' ' | b'\t' | b'\n' | b'\r' => i += 1,
                        b'#' => i += comment_end(&bytes[i..]),
                        b'}' => return Some(i),
                        _ => break,
                    }
                }
            }
            _ => i += 1,
        }
    }
    None
}
