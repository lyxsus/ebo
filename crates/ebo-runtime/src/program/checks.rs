//! Successful type checks, bounded by the program text instead of its running
//! time. A loop repeats the same check at the same place on every step.
use crate::types::{Check, Status};
use std::{collections::BTreeMap, rc::Rc};

/// Successful checks kept for one variable at one place in the source.
pub const CHECKS_PER_SITE: usize = 16;

/// More checks of this variable succeeded here than the report lists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Omitted {
    pub site: String,
    pub variable: String,
}

#[derive(Default)]
struct Slot {
    variable: String,
    kept: BTreeMap<usize, Rc<Check>>,
    // The earliest omission. Merging the same cached evidence twice, or
    // undoing a failed alternative, therefore leaves the right answer.
    omitted: Option<usize>,
}

#[derive(Default)]
pub(super) struct Checks {
    sites: BTreeMap<String, Vec<Slot>>,
    // Anything short of success stays in full.
    open: BTreeMap<usize, Rc<Check>>,
}

impl Slot {
    fn omit(&mut self, id: usize) {
        self.omitted = Some(self.omitted.map_or(id, |old| old.min(id)));
    }

    fn insert(&mut self, id: usize, check: &Rc<Check>) {
        self.kept.entry(id).or_insert_with(|| check.clone());
        if self.kept.len() > CHECKS_PER_SITE
            && let Some((last, _)) = self.kept.pop_last()
        {
            self.omit(last);
        }
    }
}

impl Checks {
    fn slot(&mut self, site: &str, variable: &str) -> &mut Slot {
        if !self.sites.contains_key(site) {
            self.sites.insert(site.to_owned(), Vec::new());
        }
        let slots = self.sites.get_mut(site).unwrap();
        let i = slots
            .iter()
            .position(|s| s.variable == variable)
            .unwrap_or_else(|| {
                slots.push(Slot {
                    variable: variable.to_owned(),
                    ..Slot::default()
                });
                slots.len() - 1
            });
        &mut slots[i]
    }

    /// Whether another success of this variable here would go unreported.
    pub fn full(&self, site: &str, variable: &str) -> bool {
        self.sites
            .get(site)
            .and_then(|slots| slots.iter().find(|s| s.variable == variable))
            .is_some_and(|s| s.omitted.is_some() && s.kept.len() == CHECKS_PER_SITE)
    }

    pub fn insert(&mut self, id: usize, check: Check) {
        let check = Rc::new(check);
        if check.status == Status::Established {
            self.slot(&check.site, &check.variable).insert(id, &check);
        } else {
            self.open.insert(id, check);
        }
    }

    pub fn include(&mut self, source: &Self) {
        for (site, slots) in &source.sites {
            for from in slots {
                let to = self.slot(site, &from.variable);
                for (&id, check) in &from.kept {
                    to.insert(id, check);
                }
                if let Some(id) = from.omitted {
                    to.omit(id);
                }
            }
        }
        for (&id, check) in &source.open {
            self.open.entry(id).or_insert_with(|| check.clone());
        }
    }

    /// Forget every check made from `mark` on.
    pub fn undo(&mut self, mark: usize) {
        self.sites.retain(|_, slots| {
            slots.retain_mut(|s| {
                s.kept.split_off(&mark);
                s.omitted = s.omitted.filter(|&id| id < mark);
                !s.kept.is_empty()
            });
            !slots.is_empty()
        });
        self.open.split_off(&mark);
    }

    /// The retained checks in evaluation order.
    pub fn report(&self) -> Vec<Check> {
        let mut all: BTreeMap<_, _> = self.open.iter().collect();
        all.extend(self.sites.values().flatten().flat_map(|s| &s.kept));
        all.into_values().map(|c| c.as_ref().clone()).collect()
    }

    pub fn omitted(&self) -> Vec<Omitted> {
        let mut all = BTreeMap::new();
        for (site, slots) in &self.sites {
            for s in slots {
                if let Some(id) = s.omitted {
                    let (site, variable) = (site.clone(), s.variable.clone());
                    all.insert(id, Omitted { site, variable });
                }
            }
        }
        all.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(site: &str, value: usize, status: Status) -> Check {
        Check {
            site: site.into(),
            variable: "n".into(),
            value: value.to_string(),
            expected: "Int".into(),
            snapshot: None,
            status,
            reason: String::new(),
            evidence: None,
        }
    }
    fn made(site: &str, ids: std::ops::Range<usize>) -> Checks {
        let mut checks = Checks::default();
        for id in ids {
            checks.insert(id, check(site, id, Status::Established));
        }
        checks
    }
    fn values(checks: &Checks) -> Vec<String> {
        checks.report().into_iter().map(|c| c.value).collect()
    }

    #[test]
    fn a_repeated_check_keeps_its_first_values_and_says_more_followed() {
        let checks = made("loop", 0..CHECKS_PER_SITE);
        assert!(checks.omitted().is_empty());
        let checks = made("loop", 0..5_000);
        let first: Vec<_> = (0..CHECKS_PER_SITE).map(|n| n.to_string()).collect();
        assert_eq!(values(&checks), first);
        let more = checks.omitted();
        assert_eq!((more.len(), more[0].site.as_str()), (1, "loop"));
    }

    #[test]
    fn unresolved_checks_are_never_dropped() {
        let mut checks = made("loop", 0..100);
        for id in 100..200 {
            checks.insert(id, check("loop", id, Status::Unknown));
        }
        assert_eq!(checks.report().len(), CHECKS_PER_SITE + 100);
    }

    #[test]
    fn merging_twice_changes_nothing_and_order_does_not_matter() {
        let (early, late) = (made("loop", 0..10), made("loop", 10..20));
        let mut one = Checks::default();
        let mut two = Checks::default();
        for part in [&early, &late, &early] {
            one.include(part);
        }
        for part in [&late, &early] {
            two.include(part);
        }
        assert_eq!(values(&one), values(&two));
        assert_eq!(one.report().len(), CHECKS_PER_SITE);
        assert_eq!((one.omitted().len(), one.omitted()), (1, two.omitted()));
        // The same values reached through two aliases were not omitted.
        let mut same = Checks::default();
        same.include(&made("loop", 0..CHECKS_PER_SITE));
        same.include(&made("loop", 0..CHECKS_PER_SITE));
        assert!(same.omitted().is_empty());
    }

    #[test]
    fn a_failed_alternative_takes_its_omissions_with_it() {
        let mut checks = made("loop", 0..CHECKS_PER_SITE + 4);
        checks.undo(CHECKS_PER_SITE);
        assert_eq!(checks.report().len(), CHECKS_PER_SITE);
        assert!(checks.omitted().is_empty());
        checks.undo(0);
        assert!(checks.report().is_empty());
    }
}
