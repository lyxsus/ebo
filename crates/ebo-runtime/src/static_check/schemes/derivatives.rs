//! Structural pullbacks follow the input tree, pushforwards the output.
//! Scalar leaves are converted to floating values by the array runtime.
use super::{Id, Node, Program, Result, Scope, Types};

impl Types {
    // A homogeneous list may contain tensors of different rank. Keep the
    // ordinary element type and retain a refinement at each literal index.
    pub(super) fn tensor_list(&mut self, items: &[Id]) -> Option<Id> {
        let (element, dtype) = self.dtype(*items.first()?)?;
        let shape = self.shape_of(items[0]);
        if items.len() < 2
            || !items
                .iter()
                .all(|&id| self.dtype(id).is_some_and(|v| v.1 == dtype))
            || items.iter().all(|&id| self.shape_of(id) == shape)
        {
            return None;
        }
        let coarse = self.tensor_type(element, None);
        let list = self.make("List", vec![coarse]);
        self.positions.insert(list, items.to_vec());
        Some(list)
    }

    pub(super) fn derivative_tree(&mut self, ty: Id, depth: usize) -> Result<Id> {
        self.derivative_budget(depth)?;
        let (name, args) = self.nodes[self.root(ty)]
            .clone()
            .ok_or("unresolved derivative input")?;
        match name.as_str() {
            "Int" | "Rational" | "Decimal" | "Float" => Ok(self.make("Float", vec![])),
            "DenseTensor"
                if self
                    .dtype(ty)
                    .is_some_and(|(_, k)| matches!(k, "Float32" | "Float64")) =>
            {
                if self.shape_of(ty).is_some_and(|v| v.is_empty()) {
                    Ok(self.make("Float", vec![]))
                } else {
                    Ok(ty)
                }
            }
            "List" if args.len() == 1 => {
                if let Some(items) = self.positions.get(&self.root(ty)).cloned() {
                    for item in items {
                        self.derivative_tree(item, depth + 1)?;
                    }
                }
                let elem = self.derivative_tree(args[0], depth + 1)?;
                if self.root(elem) == self.root(args[0]) {
                    Ok(ty)
                } else {
                    Ok(self.make("List", vec![elem]))
                }
            }
            n if n.starts_with("record:") && !args.is_empty() => {
                let fields = args
                    .into_iter()
                    .map(|id| self.derivative_tree(id, depth + 1))
                    .collect::<Result<_>>()?;
                Ok(self.make(n, fields))
            }
            _ => Err(format!("unsupported derivative leaf {name}")),
        }
    }

    // Jacobians retain the output tree. Every output leaf contains an
    // input-shaped tree of blocks with output axes preceding input axes.
    fn jacobian(&mut self, input: Id, output: Id, depth: usize) -> Result<Id> {
        self.derivative_budget(depth)?;
        let (name, args) = self.nodes[self.root(output)]
            .clone()
            .ok_or("unknown Jacobian output")?;
        match name.as_str() {
            "Float" => Ok(input),
            "DenseTensor" => {
                let shape = self
                    .shape_of(output)
                    .ok_or("unknown Jacobian output rank")?;
                self.jacobian_block(input, &shape, depth + 1)
            }
            "List" => self.transform_list(output, args[0], |this, item| {
                this.jacobian(input, item, depth + 1)
            }),
            n if n.starts_with("record:") => {
                let fields = args
                    .into_iter()
                    .map(|v| self.jacobian(input, v, depth + 1))
                    .collect::<Result<_>>()?;
                Ok(self.make(n, fields))
            }
            _ => Err("unknown Jacobian output tree".into()),
        }
    }

    fn transform_list(
        &mut self,
        list: Id,
        elem: Id,
        mut transform: impl FnMut(&mut Self, Id) -> Result<Id>,
    ) -> Result<Id> {
        if let Some(items) = self.positions.get(&self.root(list)).cloned() {
            let blocks = items
                .iter()
                .map(|&v| transform(self, v))
                .collect::<Result<Vec<_>>>()?;
            if let Some(list) = self.tensor_list(&blocks) {
                return Ok(list);
            }
            // Heterogeneous blocks are still indexable at known positions.
            return Ok(self.make("FixedList", blocks));
        }
        let element = transform(self, elem)?;
        Ok(self.make("List", vec![element]))
    }

    fn jacobian_block(
        &mut self,
        input: Id,
        outer: &[super::shapes::Dim],
        depth: usize,
    ) -> Result<Id> {
        self.derivative_budget(depth)?;
        let (name, args) = self.nodes[self.root(input)]
            .clone()
            .ok_or("unknown Jacobian input")?;
        match name.as_str() {
            "Float" => {
                let elem = self.make("Float64", vec![]);
                Ok(self.tensor_type(elem, Some(outer.to_vec())))
            }
            "DenseTensor" => {
                let mut shape = outer.to_vec();
                shape.extend(self.shape_of(input).ok_or("unknown Jacobian input rank")?);
                Ok(self.tensor_type(args[0], Some(shape)))
            }
            "List" => self.transform_list(input, args[0], |this, item| {
                this.jacobian_block(item, outer, depth + 1)
            }),
            n if n.starts_with("record:") => {
                let fields = args
                    .into_iter()
                    .map(|v| self.jacobian_block(v, outer, depth + 1))
                    .collect::<Result<_>>()?;
                Ok(self.make(n, fields))
            }
            _ => Err("unknown Jacobian input tree".into()),
        }
    }

    fn derivative_budget(&self, depth: usize) -> Result<()> {
        if depth > 64 || self.nodes.len() > 16384 {
            return Err("derivative tree limit".into());
        }
        Ok(())
    }

    fn differentiate(
        &mut self,
        p: &Program,
        m: usize,
        call: &Node,
        s: &Scope,
        d: usize,
        args: &[Id],
    ) -> Result<Id> {
        self.derivative_budget(d)?;
        let plan = self.plan.clone().ok_or("missing linked constraints")?;
        let rule = plan
            .transfers
            .get(call)
            .ok_or("no derivative contract")?
            .as_str();
        let op = p
            .native(m, &call.first_child().ok_or("missing derivative operator")?)
            .ok_or("unlinked derivative")?;
        let pos = super::super::semantic::contracts::native(&op)
            .and_then(|c| c.callback())
            .ok_or("unlinked callback")?;
        let f = call
            .children()
            .nth(pos + 1)
            .ok_or("missing derivative function")?;
        let [x, rest @ ..] = args else {
            return Err("deferred derivative needs an input tree".into());
        };
        let input = self.derivative_tree(*x, 0)?;
        let result = self.callback(p, m, &f, s, d + 1, &[input])?;
        self.resolve_arithmetic()?;
        let output = self.derivative_tree(result, 0)?;
        if matches!(rule, "gradient" | "valueGradient" | "hessian" | "hvp")
            && self.sort(output) != "Float"
        {
            return Err("gradient requires scalar output".into());
        }
        match (rule, rest) {
            ("hvp" | "forward" | "backward", [seed]) => {
                let tangent = self.derivative_tree(*seed, 0)?;
                let expected = if rule == "backward" { output } else { input };
                self.check_seed(expected, tangent, 0)?;
            }
            ("gradient" | "valueGradient" | "hessian" | "jacobian", []) => (),
            _ => return Err("incorrect derivative arity".into()),
        }
        self.contracts.insert(op);
        Ok(match rule {
            "jacobian" => self.jacobian(input, output, 0)?,
            "hessian" => self.jacobian(input, input, 0)?,
            "forward" => output,
            "valueGradient" => self.make("FixedList", vec![output, input]),
            _ => input,
        })
    }

    pub(super) fn check_seed(&mut self, expected: Id, actual: Id, depth: usize) -> Result<()> {
        self.derivative_budget(depth)?;
        let (x, y) = (self.root(expected), self.root(actual));
        let a = self.positions.get(&x).cloned();
        let b = self.positions.get(&y).cloned();
        if let (Some((k, xs)), Some((l, ys))) = (self.nodes[x].clone(), self.nodes[y].clone())
            && k == l
            && xs.len() == ys.len()
        {
            if k == "List" && (a.is_some() || b.is_some()) {
                if let (Some(a), Some(b)) = (&a, &b)
                    && a.len() != b.len()
                {
                    return Err("derivative list lengths differ".into());
                }
                for i in 0..a.as_ref().or(b.as_ref()).unwrap().len() {
                    let x = a.as_ref().map_or(xs[0], |v| v[i]);
                    let y = b.as_ref().map_or(ys[0], |v| v[i]);
                    self.check_seed(x, y, depth + 1)?;
                }
                return Ok(());
            }
            if k.starts_with("record:") {
                for (x, y) in xs.into_iter().zip(ys) {
                    self.check_seed(x, y, depth + 1)?;
                }
                return Ok(());
            }
        }
        self.unify_mode(expected, actual, true)
    }

    // "gradient(f)" alone has no input tree. Delay the rule until an
    // application or higher-order consumer supplies one. Lexical references
    // take precedence over declarations with the same spelling.
    pub(super) fn deferred_derivative(
        &self,
        p: &Program,
        m: usize,
        head: &Node,
        s: &Scope,
    ) -> Option<(usize, Node, Scope)> {
        use super::{Kind, Target};
        let (module, call, here) = match head.kind() {
            Kind::Call => (m, head.clone(), true),
            Kind::Reference
                if !s.contains_key(ebo_syntax::first_part(head.first_token()?.text())) =>
            {
                let Target::Declaration(id) = p.resolve_expr(m, head).ok()? else {
                    return None;
                };
                let b = p.binding(id);
                if b.kind == ebo_modules::KindOfBinding::Function {
                    return None;
                }
                (b.owner, b.body()?, false)
            }
            _ => return None,
        };
        let rule = self.plan.as_ref()?.transfers.get(&call)?;
        if !matches!(rule.as_str(), "gradient" | "hessian" | "jacobian")
            || call.children().count() != 2
        {
            return None;
        }
        let op = p.native(module, &call.first_child()?)?;
        if super::super::semantic::contracts::native(&op)?.get("deferUnary")? != "true" {
            return None;
        }
        let env = if here {
            s.clone()
        } else {
            self.environments.get(&module).cloned().unwrap_or_default()
        };
        Some((module, call, env))
    }
    pub(super) fn apply_derivative(
        &mut self,
        p: &Program,
        closure: (usize, Node, Scope),
        d: usize,
        args: &[Id],
    ) -> Result<Id> {
        let (module, call, scope) = closure;
        self.differentiate(p, module, &call, &scope, d, args)
    }

    pub(super) fn derivative(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let rule = self.plan.as_ref()?.transfers.get(n)?.as_str();
        if !matches!(
            rule,
            "gradient" | "hvp" | "hessian" | "jacobian" | "valueGradient" | "forward" | "backward"
        ) {
            return None;
        }
        let args = parts
            .iter()
            .skip(1)
            .map(|arg| self.expr(p, m, arg, s, d + 1))
            .collect::<Result<Vec<_>>>();
        Some(args.and_then(|v| self.differentiate(p, m, n, s, d, &v)))
    }
}
