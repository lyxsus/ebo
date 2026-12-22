//! Optional thread-local, inclusive timings for the decoder benchmark.
use std::{cell::RefCell, collections::BTreeMap, time::Instant};
type Totals = BTreeMap<&'static str, (u64, u64, usize)>;
thread_local! {static DATA:RefCell<Totals>=const{RefCell::new(BTreeMap::new())};}
pub fn take() -> Totals {
    DATA.take()
}
pub(crate) struct Span(&'static str, Instant, usize);
pub(crate) fn span(key: &'static str, bytes: usize) -> Span {
    Span(key, Instant::now(), bytes)
}
impl Drop for Span {
    fn drop(&mut self) {
        let elapsed = self.1.elapsed().as_nanos() as u64;
        DATA.with_borrow_mut(|d| {
            let v = d.entry(self.0).or_default();
            v.0 += 1;
            v.1 += elapsed;
            v.2 += self.2;
        })
    }
}
