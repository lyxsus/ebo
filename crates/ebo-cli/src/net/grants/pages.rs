//! A page grant does not confer a wildcard URL. Derive the next scalar from
//! the last successful response. Compare all other query bytes in order.
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageInfo {
    current: Vec<Value>,
    size: Vec<Value>,
    total: Vec<Value>,
    #[serde(skip)]
    first: Option<(u64, u64)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Continuation {
    kind: String,
    parameter: String,
    rows: Vec<Value>,
    next: Option<Vec<Value>>,
    more: Option<Vec<Value>>,
    page_info: Option<PageInfo>,
    max_pages: usize,
    max_rows: usize,
    #[serde(skip)]
    expected: Option<String>,
    #[serde(skip)]
    seen: HashSet<String>,
}

fn component(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn at<'a>(mut value: &'a Value, path: &[Value]) -> Option<&'a Value> {
    for key in path {
        value = if let Some(key) = key.as_str() {
            value.get(key)?
        } else {
            value.get(usize::try_from(key.as_u64()?).ok()?)?
        };
    }
    Some(value)
}

struct Target<'a> {
    base: &'a str,
    fixed: Vec<&'a str>,
    varying: Option<&'a str>,
}

impl Continuation {
    fn target<'a>(&self, url: &'a str) -> Option<Target<'a>> {
        let (base, query) = url.split_once('?').unwrap_or((url, ""));
        let parameter = component(&self.parameter);
        let mut fixed = Vec::new();
        let mut varying = None;
        for pair in query.split('&').filter(|_| !query.is_empty()) {
            let (name, value) = pair.split_once('=')?;
            if name == parameter {
                if varying.replace(value).is_some() {
                    return None;
                }
            } else {
                fixed.push(pair);
            }
        }
        Some(Target {
            base,
            fixed,
            varying,
        })
    }

    pub(super) fn valid(&self, url: &str) -> bool {
        !self.parameter.is_empty()
            && (1..=1000).contains(&self.max_pages)
            && (1..=1_000_000).contains(&self.max_rows)
            && self.page_info.as_ref().is_none_or(|info| {
                self.kind == "page"
                    && self.more.is_none()
                    && [&info.current, &info.size, &info.total]
                        .into_iter()
                        .flatten()
                        .all(|v| v.is_string() || v.is_u64())
            })
            && self
                .next
                .iter()
                .chain(&self.more)
                .chain([&self.rows])
                .flatten()
                .all(|part| part.is_string() || part.is_u64())
            && self
                .target(url)
                .is_some_and(|start| match self.kind.as_str() {
                    "cursor" => self.next.is_some() && self.more.is_none(),
                    "page" | "offset" => {
                        self.next.is_none()
                            && start.varying.is_some_and(|v| {
                                v.parse::<u64>()
                                    .is_ok_and(|n| self.page_info.is_none() || n > 0)
                            })
                    }
                    _ => false,
                })
    }

    pub(super) fn matches(&self, initial: &str, requested: &str) -> bool {
        let (Some(base), Some(actual)) = (self.target(initial), self.target(requested)) else {
            return false;
        };
        self.expected.is_some()
            && base.base == actual.base
            && base.fixed == actual.fixed
            && self.expected.as_deref() == actual.varying
    }

    pub(super) fn started(&self) -> bool {
        self.expected.is_some()
    }

    pub(super) fn advance(&mut self, current: &str, body: &[u8]) -> Option<()> {
        self.max_pages = self.max_pages.checked_sub(1)?;
        if self.max_pages == 0 {
            return None;
        }
        let value: Value = serde_json::from_slice(body).ok()?;
        let count = at(&value, &self.rows)?.as_array()?.len();
        self.max_rows = self.max_rows.checked_sub(count)?;
        if self.max_rows == 0 {
            return None;
        }
        let previous = self.target(current)?.varying;
        if let Some(prev) = previous {
            self.seen.insert(prev.to_string());
        }
        let next = if let Some(path) = &self.next {
            let cursor = at(&value, path)?;
            if let Some(s) = cursor.as_str() {
                component(s)
            } else {
                cursor.as_u64()?.to_string()
            }
        } else if let Some(info) = &mut self.page_info {
            let current = at(&value, &info.current)?.as_u64()?;
            let size = at(&value, &info.size)?.as_u64()?;
            let total = at(&value, &info.total)?.as_u64()?;
            if previous?.parse::<u64>().ok()? != current
                || size == 0
                || count as u64 > size
                || *info.first.get_or_insert((size, total)) != (size, total)
                || current.checked_mul(size)? >= total
            {
                return None;
            }
            current.checked_add(1)?.to_string()
        } else {
            if count == 0
                || self
                    .more
                    .as_ref()
                    .is_some_and(|p| at(&value, p) != Some(&Value::Bool(true)))
            {
                return None;
            }
            let step = if self.kind == "page" { 1 } else { count as u64 };
            previous?
                .parse::<u64>()
                .ok()?
                .checked_add(step)?
                .to_string()
        };
        if self.seen.contains(&next) {
            return None;
        }
        self.expected = Some(next);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cursor_can_only_change_its_own_parameter_once() {
        let mut pages: Continuation = serde_json::from_value(json!({
            "kind":"cursor", "parameter":"after", "rows":["data"], "next":["cursor"],
            "maxPages":4, "maxRows":10
        }))
        .unwrap();
        let first = "https://a.test/list?size=2";
        assert!(pages.valid(first));
        assert!(!pages.matches(first, first));
        pages
            .advance(first, br#"{"data":[1,2],"cursor":"a&x=1"}"#)
            .unwrap();
        let next = "https://a.test/list?after=a%26x%3D1&size=2";
        assert!(pages.matches(first, next));
        for changed in [
            "https://b.test/list?after=a%26x%3D1&size=2",
            "https://a.test/other?after=a%26x%3D1&size=2",
            "https://a.test/list?after=a%26x%3D1&size=3",
            "https://a.test/list?after=a&x=1&size=2",
            "https://a.test/list?after=a%26x%3D1&after=b&size=2",
            "https://a.test/list?after=wrong&size=2",
        ] {
            assert!(!pages.matches(first, changed), "{changed}");
        }
        assert!(
            pages
                .advance(next, br#"{"data":[],"cursor":"a&x=1"}"#)
                .is_none()
        );
    }

    #[test]
    fn counted_pages_allow_projection_gaps_but_never_a_changed_window() {
        let mut pages: Continuation = serde_json::from_value(json!({
            "kind":"page", "parameter":"page", "rows":["data"], "maxPages":5,"maxRows":10,
            "pageInfo":{"current":["page"],"size":["perPage"],"total":["total"]}
        }))
        .unwrap();
        let first = "https://a.test/?page=1";
        let next = "https://a.test/?page=2";
        assert!(pages.valid(first));
        pages
            .advance(first, br#"{"data":[],"page":1,"perPage":2,"total":6}"#)
            .unwrap();
        assert!(pages.matches(first, next));
        assert!(
            pages
                .advance(next, br#"{"data":[1],"page":2,"perPage":2,"total":7}"#)
                .is_none()
        );
    }
}
