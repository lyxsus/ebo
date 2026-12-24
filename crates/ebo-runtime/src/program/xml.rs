//! A bounded XML tree. Names retain lexical prefixes and child order is observable.
use super::Value::{self, List, Record, String as Text};
use quick_xml::{
    Reader, XmlVersion,
    escape::{escape, unescape},
    events::Event,
};
use std::collections::BTreeMap;
type Result<T> = std::result::Result<T, String>;
const LIMIT: usize = 1 << 20;

fn name(s: &str) -> Result<&str> {
    let mut chars = s.chars();
    if !chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        || !chars.all(|c| c.is_alphanumeric() || "_.:-".contains(c))
    {
        return Err("unsupported XML name".into());
    }
    Ok(s)
}
fn valid(s: &str) -> bool {
    s.chars().all(|c| {
        matches!(c, '\t' | '\r' | '\n') || c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}')
    })
}
#[derive(Default)]
struct Frame {
    tag: String,
    attrs: BTreeMap<String, Value>,
    children: Vec<Value>,
    /// Text after the last child, which the next event may extend.
    text: String,
}
impl Frame {
    fn text(&mut self, s: &str) -> Result<()> {
        if !valid(s) {
            return Err("invalid XML character".into());
        }
        if self.tag.is_empty() {
            if s.trim().is_empty() {
                return Ok(());
            }
            return Err("text outside XML root".into());
        }
        self.text.push_str(s);
        Ok(())
    }
    fn finish_text(&mut self) {
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.children.push(Text(text.into()));
        }
    }
}
pub(super) fn parse(s: &str) -> Result<Value> {
    if s.len() > LIMIT || !valid(s) {
        return Err("invalid or oversized XML input".into());
    }
    let mut reader = Reader::from_str(s);
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut stack = vec![Frame::default()];
    for i in 0..65536 {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(t) => {
                if stack.len() > 64 {
                    return Err("XML nesting limit".into());
                }
                let mut f = Frame {
                    tag: name(t.name().0)?.into(),
                    ..Default::default()
                };
                for a in t.attributes() {
                    let a = a.map_err(|e| e.to_string())?;
                    let v = a
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map_err(|e| e.to_string())?;
                    if !valid(&v) || a.value.contains('<') {
                        return Err("invalid XML attribute".into());
                    }
                    f.attrs
                        .insert(name(a.key.0)?.into(), Text(v.into_owned().into()));
                }
                stack.push(f)
            }
            Event::Text(t) => stack.last_mut().unwrap().text(&t.xml10_content())?,
            Event::CData(t) if stack.len() > 1 => {
                stack.last_mut().unwrap().text(&t.xml10_content())?
            }
            Event::GeneralRef(t) if stack.len() > 1 => stack
                .last_mut()
                .unwrap()
                .text(&unescape(&format!("&{};", t.as_ref())).map_err(|e| e.to_string())?)?,
            Event::End(_) if stack.len() > 1 => {
                let mut f = stack.pop().unwrap();
                f.finish_text();
                let parent = stack.last_mut().unwrap();
                parent.finish_text();
                parent.children.push(Record(
                    [
                        ("name".into(), Text(f.tag.into())),
                        ("attributes".into(), Record(f.attrs.into())),
                        ("children".into(), List(f.children.into())),
                    ]
                    .into(),
                ));
            }
            Event::Comment(_) => (),
            Event::Decl(_) if i == 0 => (),
            Event::Eof if stack.len() == 1 && stack[0].children.len() == 1 => {
                return Ok(stack[0].children.pop().unwrap());
            }
            _ => {
                return Err("expected one XML root without DTDs or processing instructions".into());
            }
        }
    }
    Err("XML event limit".into())
}
pub(super) fn serialize(v: &Value) -> Result<String> {
    fn emit(v: &Value, out: &mut String, depth: usize) -> Result<()> {
        if depth > 64 || out.len() > LIMIT {
            return Err("XML output limit".into());
        }
        let Record(r) = v else {
            return Err("expected XML element".into());
        };
        let (Some(Text(tag)), Some(Record(attrs)), Some(List(children))) =
            (r.get("name"), r.get("attributes"), r.get("children"))
        else {
            return Err("expected XML name, attributes and children".into());
        };
        if r.len() != 3 {
            return Err("unexpected XML fields".into());
        }
        out.push('<');
        out.push_str(name(tag)?);
        for (k, v) in attrs {
            let Text(s) = v else {
                return Err("expected XML attribute string".into());
            };
            if !valid(s) || s.len() + out.len() > LIMIT {
                return Err("invalid XML attribute".into());
            }
            out.push_str(&format!(
                " {}=\"{}\"",
                name(k)?,
                escape(s.as_str())
                    .replace('\t', "&#9;")
                    .replace('\n', "&#10;")
                    .replace('\r', "&#13;")
            ));
        }
        out.push('>');
        for child in children {
            if let Text(s) = child {
                if !valid(s) || s.len() + out.len() > LIMIT {
                    return Err("invalid XML text".into());
                }
                out.push_str(&escape(s.as_str()).replace('\r', "&#13;"))
            } else {
                emit(child, out, depth + 1)?
            }
        }
        out.push_str(&format!("</{tag}>"));
        Ok(())
    }
    let mut out = String::new();
    emit(v, &mut out, 1)?;
    if out.len() > LIMIT {
        return Err("XML output limit".into());
    }
    Ok(out)
}
#[test]
fn mixed_content() {
    let xml = "<x a=\"&amp;\">hi&lt;<b/>bye</x>";
    assert_eq!(
        serialize(&parse(xml).unwrap()).unwrap(),
        xml.replace("<b/>", "<b></b>")
    );
    for s in [
        "<a>",
        "<a/><b/>",
        "<!DOCTYPE a><a/>",
        "<a>&foo;</a>",
        "<a x='a' x='b'/>",
    ] {
        assert!(parse(s).is_err())
    }
}
