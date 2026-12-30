//! Observe only work the compact interpreter actually enters. Keep the
//! unobserved path free of extra journals, stack frames and value copies.
use super::{At, Body, Frame, Rc, Run, Step};
use crate::program::execution::{Kind, Phase, Task, cancelled};

// Keep the event off the recursive stack. It may include a large detail.
pub(super) struct Active {
    task: Task,
    parent: usize,
}

impl Run<'_, '_> {
    #[inline(never)]
    pub(super) fn observe_call(&mut self, at: &At) -> Option<Box<Active>> {
        let host = self.host.as_mut()?;
        let mut task = host.execution_task(Kind::Call, at.0, &at.1)?;
        let context = host.execution.as_mut()?;
        task.start_backend("compact");
        let parent = std::mem::replace(&mut context.parent, task.id());
        Some(Box::new(Active { task, parent }))
    }

    #[inline(never)]
    pub(super) fn finish_call(&mut self, active: Box<Active>, result: Option<Phase>) {
        let Active { task, parent } = *active;
        if let Some(context) = self.host.as_mut().and_then(|h| h.execution.as_mut()) {
            context.parent = parent;
        }
        let phase = result.unwrap_or_else(|| {
            if self.problem.as_ref().is_some_and(cancelled) {
                Phase::Cancelled
            } else if self.problem.is_some() {
                Phase::Failed
            } else {
                Phase::Fallback
            }
        });
        task.end(phase);
    }

    /// A tail transfer exits this body. Only the enclosing evaluator
    /// knows whether the replacement and its result checks succeeded.
    #[inline(never)]
    pub(super) fn observed_act(
        &mut self,
        body: &Rc<Body>,
        frame: &Rc<Frame>,
        at: &At,
    ) -> Option<Option<Step>> {
        let span = self.observe_call(at);
        let result = self.act(body, frame);
        if let Some(span) = span {
            let phase = match &result {
                Some(Some(Step::Done(_))) => Some(Phase::Completed),
                Some(Some(Step::Jump(..))) => Some(Phase::Transferred),
                _ => None,
            };
            self.finish_call(span, phase);
        }
        result
    }
}
