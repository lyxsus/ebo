//! Append data to a 64-bit Mach-O executable so that macOS can still sign it.
//! A signature has to be the last thing in the file, and every byte before it
//! has to belong to a segment. The data therefore joins the string table at
//! the end of `__LINKEDIT`.
use std::io::{Read, Seek, SeekFrom};

const MAGIC: u32 = 0xfeed_facf;
const HEADER: usize = 32;
const SYMTAB: u32 = 0x2;
const SEGMENT: u32 = 0x19;
const SIGNATURE: u32 = 0x1d;
/// Segment sizes in memory are whole pages. Apple silicon has the larger page.
const PAGE: u64 = 0x4000;

#[derive(Default)]
struct Layout {
    linkedit: Option<usize>,
    symtab: Option<usize>,
    signature: Option<u64>,
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn long(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

pub fn is_macho(bytes: &[u8]) -> bool {
    word(bytes, 0) == Some(MAGIC)
}

/// Read the load commands, which follow the header.
fn layout(bytes: &[u8]) -> Option<Layout> {
    if !is_macho(bytes) {
        return None;
    }
    let mut found = Layout::default();
    let mut at = HEADER;
    for _ in 0..word(bytes, 16)? {
        let (command, size) = (word(bytes, at)?, word(bytes, at + 4)? as usize);
        match command {
            SEGMENT if bytes.get(at + 8..at + 19)? == b"__LINKEDIT\0" => {
                found.linkedit = Some(at);
            }
            SYMTAB => found.symtab = Some(at),
            SIGNATURE => found.signature = Some(word(bytes, at + 8)?.into()),
            _ => (),
        }
        at = at.checked_add(size.max(8))?;
    }
    Some(found)
}

/// Where the signature of this executable begins, if it is a signed Mach-O.
pub fn signature(file: &mut (impl Read + Seek)) -> std::io::Result<Option<u64>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = vec![];
    file.by_ref().take(HEADER as u64).read_to_end(&mut bytes)?;
    if !is_macho(&bytes) {
        return Ok(None);
    }
    let commands = word(&bytes, 20).unwrap_or(0).min(1 << 20);
    file.by_ref()
        .take(commands.into())
        .read_to_end(&mut bytes)?;
    Ok(layout(&bytes).and_then(|l| l.signature))
}

/// Append `data` to an unsigned executable. The data ends on a multiple of 16
/// bytes, where the signature will start.
pub fn append(image: &mut Vec<u8>, data: &[u8]) -> Result<(), &'static str> {
    let unsupported = "this executable has a layout that cannot take a program";
    let found = layout(image).ok_or(unsupported)?;
    if found.signature.is_some() {
        return Err("remove the signature before appending a program");
    }
    let (Some(segment), Some(symtab)) = (found.linkedit, found.symtab) else {
        return Err(unsupported);
    };
    let start = long(image, segment + 40).ok_or(unsupported)?;
    let size = long(image, segment + 48).ok_or(unsupported)?;
    let strings = u64::from(word(image, symtab + 16).ok_or(unsupported)?);
    if start.checked_add(size) != Some(image.len() as u64) || strings < start {
        return Err(unsupported);
    }
    let end = (image.len() + data.len()).next_multiple_of(16);
    image.resize(end - data.len(), 0);
    image.extend_from_slice(data);
    let end = end as u64;
    let strsize = u32::try_from(end - strings).map_err(|_| unsupported)?;
    image[symtab + 20..symtab + 24].copy_from_slice(&strsize.to_le_bytes());
    image[segment + 32..segment + 40]
        .copy_from_slice(&(end - start).next_multiple_of(PAGE).to_le_bytes());
    image[segment + 48..segment + 56].copy_from_slice(&(end - start).to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header, `__LINKEDIT` and a symbol table, then ten bytes of strings.
    fn image(signature: Option<u32>) -> Vec<u8> {
        let mut commands = vec![];
        let mut segment = [0; 72];
        segment[..4].copy_from_slice(&SEGMENT.to_le_bytes());
        segment[4..8].copy_from_slice(&72_u32.to_le_bytes());
        segment[8..18].copy_from_slice(b"__LINKEDIT");
        commands.extend(segment);
        let mut symtab = [SYMTAB, 24, 0, 0, 0, 10];
        let count = 2 + u32::from(signature.is_some());
        let size = 96 + signature.map_or(0, |_| 16);
        let start = (HEADER + size) as u32;
        symtab[4] = start;
        commands.extend(symtab.iter().flat_map(|x| x.to_le_bytes()));
        if let Some(at) = signature {
            commands.extend([SIGNATURE, 16, at, 0].iter().flat_map(|x| x.to_le_bytes()));
        }
        commands[40..48].copy_from_slice(&u64::from(start).to_le_bytes());
        commands[48..56].copy_from_slice(&10_u64.to_le_bytes());
        let header = [MAGIC, 0, 0, 2, count, size as u32, 0, 0];
        let mut image = header
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        image.extend(commands);
        image.extend([1; 10]);
        image
    }

    #[test]
    fn appended_data_joins_the_link_edit_segment() {
        let mut bytes = image(None);
        append(&mut bytes, b"program").unwrap();
        assert_eq!(bytes.len() % 16, 0);
        assert!(bytes.ends_with(b"program"));
        let found = layout(&bytes).unwrap();
        let (segment, symtab) = (found.linkedit.unwrap(), found.symtab.unwrap());
        let start = long(&bytes, segment + 40).unwrap();
        let size = long(&bytes, segment + 48).unwrap();
        assert_eq!(start + size, bytes.len() as u64);
        assert_eq!(long(&bytes, segment + 32).unwrap(), PAGE);
        let strings = word(&bytes, symtab + 16).unwrap() + word(&bytes, symtab + 20).unwrap();
        assert_eq!(strings as usize, bytes.len());
    }

    #[test]
    fn a_signature_is_found_and_protected() {
        let mut bytes = image(Some(4096));
        let mut file = std::io::Cursor::new(&bytes);
        assert_eq!(signature(&mut file).unwrap(), Some(4096));
        assert!(append(&mut bytes, b"program").is_err());
        let mut other = std::io::Cursor::new(b"\x7fELF and more");
        assert_eq!(signature(&mut other).unwrap(), None);
    }
}
