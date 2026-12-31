//! A batch loss sees a tree of row slices. Check each distinct slice
//! length, including the shorter final chunk, with fresh callback variables.
use super::{Check, Dim, Id, Node, Program, Result, Scope, Target, Types};

impl Types {
    fn batch_rows(
        &mut self,
        input: Id,
        count: &mut Option<Dim>,
        length: Option<&Dim>,
        depth: usize,
    ) -> Result<Id> {
        if depth > 64 || self.nodes.len() > 16384 {
            return Err("batch data inference budget exceeded".into());
        }
        let (kind, parts) = self.nodes[self.root(input)]
            .clone()
            .ok_or("unresolved batch data")?;
        if kind == "DenseTensor" {
            let mut dims = self.shape_of(input).ok_or("missing batch rank")?;
            let axis = dims.first_mut().ok_or("batch tensor has no row axis")?;
            if let Some(n) = count {
                self.shapes.align_keys(n, axis)?;
                self.shapes
                    .same(std::slice::from_ref(n), std::slice::from_ref(axis))?;
            } else {
                *count = Some(axis.clone());
            }
            if let Some(length) = length {
                *axis = length.clone();
                return Ok(self.tensor_type(parts[0], Some(dims)));
            }
            return Ok(input);
        }
        if !kind.starts_with("record:") && !matches!(kind.as_str(), "FixedList" | "List") {
            return Err("expected a record, list or tensor of batch data".into());
        }
        let slots = self.positions.get(&self.root(input)).cloned();
        let mut transformed = vec![];
        for &part in slots.as_ref().unwrap_or(&parts) {
            transformed.push(self.batch_rows(part, count, length, depth + 1)?);
        }
        if length.is_none() {
            return Ok(input);
        }
        if slots.is_some() {
            Ok(self
                .tensor_list(&transformed)
                .unwrap_or_else(|| self.make("FixedList", transformed)))
        } else {
            Ok(self.make(&kind, transformed))
        }
    }

    pub(super) fn batch_result(
        &mut self,
        p: &Program,
        m: usize,
        parts: &[Node],
        s: &Scope,
        d: usize,
        chunk: &Node,
    ) -> Result<Id> {
        let [loss, params, rows] = parts else {
            return Err("expected a batch callback, parameters and rows".into());
        };
        let Ok(Target::Declaration(id)) = p.resolve_expr(m, loss) else {
            return Err("batch loss must be a declared function".into());
        };
        let b = p.binding(id);
        if b.kind != ebo_modules::KindOfBinding::Function
            || p.module(b.owner).parent.is_some()
            || b.parameters().len() != 2
        {
            return Err("expected a top-level binary batch loss".into());
        }
        let size = self.expr(p, m, chunk, s, d + 1)?;
        let int = self.make("Int", vec![]);
        self.unify(size, int)?;
        let chunk = self.dim(p, m, chunk, s, 0);
        self.shapes
            .checks
            .push(Check::Bound(Dim::Known(0), chunk.clone()));
        let data = self.expr(p, m, rows, s, d + 1)?;
        let mut count = None;
        self.batch_rows(data, &mut count, None, 0)?;
        let rows = count.ok_or("batch data has no row axis")?;
        self.shapes
            .checks
            .push(Check::Bound(Dim::Known(0), rows.clone()));
        let sizes = match (self.shapes.size(&rows), self.shapes.size(&chunk)) {
            (Some(0), _) | (_, Some(0)) => return Err("empty batch or zero chunk size".into()),
            (Some(n), Some(k)) => {
                if n.div_ceil(k) > 65536 {
                    return Err("batch exceeds runtime chunk limit".into());
                }
                let mut v = vec![Dim::Known(k.min(n))];
                if n > k && n % k != 0 {
                    v.push(Dim::Known(n % k));
                }
                v
            }
            _ => {
                self.shapes
                    .residuals
                    .insert("batch chunk boundaries require a row count and chunk size".into());
                vec![Dim::Unknown]
            }
        };
        let supplied = self.expr(p, m, params, s, d + 1)?;
        let input = self.derivative_tree(supplied, 0)?;
        for size in sizes {
            let slice = self.batch_rows(data, &mut None, Some(&size), 0)?;
            let result = self.callback(p, m, loss, s, d + 1, &[input, slice])?;
            self.resolve_arithmetic()?;
            let scalar = self.derivative_tree(result, 0)?;
            if self.sort(scalar) != "Float" {
                return Err("batch loss must return a scalar mean".into());
            }
        }
        Ok(self.make("Float", vec![]))
    }
}
