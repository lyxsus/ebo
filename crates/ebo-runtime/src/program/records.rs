//! Checked operations on Ebo records.
//!
//! This module is intentionally not registered with `program` yet. Its
//! caller must perform evaluator-level contract checks before publishing a
//! revised value.

use super::{Value, values::Fields};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

type Result<T> = std::result::Result<T, String>;

/// Apply a finite set of named updates while retaining every other field.
/// Updates to unknown fields and repeated names are rejected. Records that
/// look like refinement receipts are rejected because this operation has no
/// access to the law predicate needed to revalidate them.
pub(super) fn revise(
    current: &Fields,
    updates: impl IntoIterator<Item = (String, Value)>,
) -> Result<Fields> {
    if is_refinement_receipt(current) {
        return Err("refined records require explicit revalidation".into());
    }
    let mut next = current.clone();
    let mut seen = BTreeSet::new();
    for (name, value) in updates {
        if !seen.insert(name.clone()) {
            return Err(format!("repeated record update key {name:?}"));
        }
        let Some(slot) = next.get_mut(&name) else {
            return Err(format!("unknown record update key {name:?}"));
        };
        *slot = value;
    }
    if is_refinement_receipt(&next) {
        return Err("refined records require explicit revalidation".into());
    }
    Ok(next)
}

/// Inverse of collections::entries for records. As with a record literal,
/// a reconstructed receipt is data until checkRefinement runs its predicate.
pub(super) fn from_entries(rows: &[Value]) -> Result<Fields> {
    let mut fields = BTreeMap::new();
    for row in rows {
        let Value::Record(pair) = row else {
            return Err("fromEntries expects key/value records".into());
        };
        let (Some(Value::String(key)), Some(value), 2) =
            (pair.get("key"), pair.get("value"), pair.len())
        else {
            return Err("fromEntries expects exactly a string key and a value".into());
        };
        match fields.entry(key.to_string()) {
            Entry::Vacant(slot) => {
                slot.insert(value.clone());
            }
            Entry::Occupied(_) => return Err(format!("repeated record entry key {key:?}")),
        }
    }
    Ok(fields.into())
}

fn is_refinement_receipt(record: &Fields) -> bool {
    matches!(record.get("law"), Some(Value::Iri(_))) && record.contains_key("value")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Fields {
        Fields::few([("revision", Value::Integer(4)), ("value", Value::Null)])
    }

    #[test]
    fn revise_is_immutable_and_preserves_unspecified_fields_and_null() {
        let original = fields();
        let next = revise(&original, [("revision".into(), Value::Integer(5))]).unwrap();
        assert!(matches!(original.get("revision"), Some(Value::Integer(4))));
        assert!(matches!(next.get("revision"), Some(Value::Integer(5))));
        assert!(matches!(next.get("value"), Some(Value::Null)));
    }

    #[test]
    fn duplicate_and_unknown_updates_are_rejected() {
        assert!(
            revise(
                &fields(),
                [("value".into(), Value::Null), ("value".into(), Value::Null)]
            )
            .is_err()
        );
        assert!(revise(&fields(), [("missing".into(), Value::Null)]).is_err());
    }

    #[test]
    fn wide_reverse_order_keeps_every_binding() {
        let rows: Vec<_> = (0..4096)
            .rev()
            .map(|i| {
                Value::Record(Fields::few([
                    ("key", Value::String(format!("k{i:04}").into())),
                    ("value", Value::Integer(i)),
                ]))
            })
            .collect();
        let fields = from_entries(&rows).unwrap();
        assert_eq!(fields.len(), rows.len());
        for (i, (name, value)) in fields.iter().enumerate() {
            assert_eq!(name, &format!("k{i:04}"));
            assert!(matches!(value, Value::Integer(n) if *n == i as i64));
        }
    }
}
