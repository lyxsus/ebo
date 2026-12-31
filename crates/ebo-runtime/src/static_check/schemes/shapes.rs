//! A finite dependent fragment. Extents are value terms, not type variables:
//! unifying two Ints never equates their values. Substitution is delayed until
//! all application stages and enclosing calls have supplied their arguments.
mod batches;
mod checks;
mod models;
mod reductions;
use super::{Id, Kind, Node, Program, Result, Scope, Signature, Target, Types, operator};
use checks::Check;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Dim {
    Known(usize),
    Parameter(Id, Node),
    Arithmetic(Kind, Node, Rc<(Dim, Dim)>),
    Keys(Node, Option<usize>),
    LastOf(Node),
    Opaque(Node),
    Unknown,
}
pub(super) type Shape = Vec<Dim>;

#[derive(Default)]
pub(super) struct Shapes {
    pub(super) by_type: BTreeMap<Id, Shape>,
    values: BTreeMap<Id, Dim>,
    substitutions: BTreeMap<Id, Dim>,
    vectors: BTreeMap<Id, Shape>,
    lengths: BTreeMap<Id, usize>,
    weights: BTreeMap<Id, Id>,
    checks: Vec<Check>,
    resolved: Vec<bool>,
    pub(super) residuals: BTreeSet<String>,
}

#[derive(Default)]
pub(in crate::static_check) struct Extent {
    pub size: Option<usize>,
    pub expression: Option<Node>,
    pub axis: Option<Node>,
    pub last_of: Option<Node>,
    pub parameters: Vec<Node>,
    pub partial: bool,
}

impl Shapes {
    fn resolve(&self, term: &Dim, budget: &mut usize) -> Extent {
        if *budget == 0 {
            return Extent {
                partial: true,
                ..Default::default()
            };
        }
        *budget -= 1;
        let mut result = Extent::default();
        match term {
            Dim::Known(v) => result.size = Some(*v),
            Dim::Keys(site, len) => {
                result.size = *len;
                result.axis = Some(site.clone());
                result.partial = len.is_none();
            }
            Dim::LastOf(site) => {
                result.last_of = Some(site.clone());
                result.partial = true;
            }
            Dim::Opaque(site) => {
                result.expression = Some(site.clone());
                result.partial = true;
            }
            Dim::Unknown => result.partial = true,
            Dim::Parameter(id, site) => {
                if let Some(actual) = self.substitutions.get(id) {
                    return self.resolve(actual, budget);
                }
                result.parameters.push(site.clone());
            }
            Dim::Arithmetic(op, site, args) => {
                let a = self.resolve(&args.0, budget);
                let b = self.resolve(&args.1, budget);
                result.expression = Some(site.clone());
                result.partial = a.partial || b.partial;
                result.parameters = a.parameters;
                for p in b.parameters {
                    if !result.parameters.contains(&p) {
                        result.parameters.push(p);
                    }
                }
                if let (Some(a), Some(b)) = (a.size, b.size) {
                    result.size = match op {
                        Kind::Plus => a.checked_add(b),
                        Kind::Minus => a.checked_sub(b),
                        Kind::Star => a.checked_mul(b),
                        Kind::Slash if b != 0 && a % b == 0 => Some(a / b),
                        _ => None,
                    };
                    result.partial = result.size.is_none();
                }
            }
        }
        result
    }
    fn size(&self, term: &Dim) -> Option<usize> {
        self.resolve(term, &mut 128)
            .size
            .or_else(|| self.closed_size(term))
    }
    pub(super) fn feature_axes(&mut self, desired: &Dim, actual: &Dim) -> Result<()> {
        self.align_keys(desired, actual)?;
        self.same(std::slice::from_ref(desired), std::slice::from_ref(actual))
    }
    pub(super) fn bind(&mut self, formal: Id, actual: Id) {
        if formal == actual {
            return;
        }
        if matches!(self.values.get(&formal), Some(Dim::Parameter(..))) {
            self.substitutions.insert(
                formal,
                self.values.get(&actual).cloned().unwrap_or(Dim::Unknown),
            );
        }
    }
    pub(super) fn parameter(&mut self, ty: Id, node: &Node) {
        self.values.insert(ty, Dim::Parameter(ty, node.clone()));
    }
    pub(super) fn alias(&mut self, id: Id, body: Id) {
        if let Some(v) = self.values.get(&body).cloned() {
            self.values.insert(id, v);
        }
        if let Some(shape) = self.vectors.get(&body).cloned() {
            self.vectors.insert(id, shape);
        }
    }
    pub(super) fn known_length(&self, id: Id) -> Option<usize> {
        self.lengths
            .get(&id)
            .copied()
            .or_else(|| self.vectors.get(&id).map(Vec::len))
    }
    pub(super) fn remember_length(&mut self, id: Id, len: usize) {
        self.lengths.insert(id, len);
    }
    pub(super) fn sequence_index(
        &mut self,
        key: Id,
        length: Option<usize>,
        position: Option<usize>,
    ) -> Result<()> {
        if length == Some(0) || position.zip(length).is_some_and(|(i, n)| i >= n) {
            return Err("sequence index out of bounds".into());
        }
        let index = position
            .map(Dim::Known)
            .or_else(|| self.values.get(&key).cloned());
        if let Some(len) = length {
            if position.is_none() {
                self.checks
                    .push(Check::Bound(index.unwrap_or(Dim::Unknown), Dim::Known(len)));
            }
        } else if let Some(value) = index {
            self.checks.push(Check::Bound(value, Dim::Unknown));
        }
        Ok(())
    }
    pub(super) fn index_value(&self, ty: Id, index: usize) -> Result<Option<Dim>> {
        self.vectors
            .get(&ty)
            .map(|v| {
                v.get(index)
                    .cloned()
                    .ok_or_else(|| "shape index out of bounds".into())
            })
            .transpose()
    }
    pub(super) fn index_constant(&self, id: Id) -> Option<usize> {
        self.size(self.values.get(&id)?)
    }
    pub(super) fn has_value(&self, id: Id) -> bool {
        self.values.contains_key(&id)
    }
    pub(super) fn set_value(&mut self, id: Id, dim: Dim) {
        self.values.insert(id, dim);
    }
}

impl Signature {
    pub(in crate::static_check) fn compute_type(&self, id: Id) -> Option<Id> {
        self.types
            .shapes
            .weights
            .get(&id)
            .map(|&ty| self.types.root(ty))
    }
    pub(in crate::static_check) fn shape(&self, id: Id) -> Option<Vec<Extent>> {
        let shapes = &self.types.shapes;
        Some(
            shapes
                .by_type
                .get(&id)?
                .iter()
                .map(|v| shapes.extent(v))
                .collect(),
        )
    }
    pub(in crate::static_check) fn residuals(&self) -> impl Iterator<Item = &str> {
        self.types.shapes.residuals.iter().map(String::as_str)
    }
}

impl Types {
    fn dim(&self, p: &Program, m: usize, n: &Node, s: &Scope, depth: usize) -> Dim {
        if depth > 32 {
            return Dim::Unknown;
        }
        let opaque = || Dim::Opaque(n.clone());
        let child = |node: &Node| self.dim(p, m, node, s, depth + 1);
        match n.kind() {
            Kind::Literal => n
                .to_string()
                .parse()
                .map(Dim::Known)
                .unwrap_or_else(|_| opaque()),
            Kind::Unary if n.first_token().is_some_and(|v| v.kind() == Kind::Minus) => {
                Dim::Arithmetic(
                    Kind::Minus,
                    n.clone(),
                    Rc::new((Dim::Known(0), child(&n.first_child().unwrap()))),
                )
            }
            Kind::Unary if n.first_token().is_some_and(|v| v.kind() == Kind::Plus) => {
                child(&n.first_child().unwrap())
            }
            Kind::List => Dim::Keys(n.clone(), simple_list_len(n)),
            Kind::Group => child(&n.first_child().unwrap()),
            Kind::Binary
                if matches!(
                    operator(n).kind(),
                    Kind::Star | Kind::Plus | Kind::Minus | Kind::Slash
                ) =>
            {
                Dim::Arithmetic(
                    operator(n).kind(),
                    n.clone(),
                    Rc::new((
                        child(&n.first_child().unwrap()),
                        child(&n.last_child().unwrap()),
                    )),
                )
            }
            Kind::Call
                if n.first_child()
                    .and_then(|head| p.native(m, &head))
                    .and_then(|op| super::super::semantic::contracts::native(&op))
                    .is_some_and(|c| c.get("resultKind") == Some("Path")) =>
            {
                Dim::Keys(n.clone(), None)
            }
            Kind::Projection if self.plan.as_ref().is_some_and(|p| p.copies.contains(n)) => {
                Dim::Keys(
                    n.clone(),
                    self.plan
                        .as_ref()
                        .and_then(|p| p.fields.get(n))
                        .map(|v| v.len()),
                )
            }
            Kind::Reference => {
                let key = n.first_token().unwrap();
                if let Some(&id) = s.get(key.text()) {
                    if self
                        .plan
                        .as_ref()
                        .is_some_and(|plan| plan.sizes.contains_key(n))
                    {
                        return self.shapes.values.get(&id).cloned().unwrap_or_else(opaque);
                    }
                    return opaque();
                }
                if let Ok(Target::Projection(_, selected)) = p.resolve_expr(m, n) {
                    return Dim::Keys(n.clone(), Some(selected.len()));
                }
                if let Ok(Target::Declaration(id)) = p.resolve_expr(m, n) {
                    let b = p.binding(id);
                    if b.kind != ebo_modules::KindOfBinding::Function
                        && let Some(body) = b.body()
                    {
                        let scope = self.environments.get(&b.owner).cloned().unwrap_or_default();
                        return self.dim(p, b.owner, &body, &scope, depth + 1);
                    }
                }
                opaque()
            }
            _ => opaque(),
        }
    }
    pub(super) fn scalar_evidence(&mut self, p: &Program, m: usize, n: &Node, s: &Scope, ty: Id) {
        if self.sort(ty) == "Int" && matches!(n.kind(), Kind::Literal | Kind::Binary | Kind::Unary)
        {
            let term = self.dim(p, m, n, s, 0);
            self.shapes.values.insert(ty, term);
        }
    }

    // Counts are value evidence. Equal element types do not imply equal
    // lengths. Follow the supplied value, without borrowing evidence from
    // another list or integer that merely unified with its type.
    pub(super) fn count_evidence(&mut self, id: Id, result: Id) -> Result<()> {
        let root = self.root(id);
        let (kind, items) = self.nodes[root].as_ref().ok_or("missing count input")?;
        let source = *self.origins.get(&id).unwrap_or(&id);
        let extent = match kind.as_str() {
            "List" => self
                .shapes
                .lengths
                .get(&source)
                .copied()
                .or_else(|| self.shapes.vectors.get(&source).map(Vec::len))
                .or_else(|| self.positions.get(&source).map(Vec::len))
                .map(Dim::Known),
            "FixedList" => Some(Dim::Known(items.len())),
            "DenseTensor" => match self.shape_of(id) {
                Some(axes) if axes.is_empty() => return Err("scalar tensor has no count".into()),
                Some(axes) => axes.first().cloned(),
                None => {
                    self.shapes
                        .residuals
                        .insert("count requires a leading axis".into());
                    None
                }
            },
            _ => None,
        };
        if let Some(v) = extent {
            self.shapes.set_value(result, v);
        }
        Ok(())
    }

    pub(super) fn shape_of(&self, id: Id) -> Option<Shape> {
        self.shapes.by_type.get(&self.root(id)).cloned()
    }
    pub(super) fn tensor_type(&mut self, element: Id, shape: Option<Shape>) -> Id {
        let ty = self.make("DenseTensor", vec![element]);
        if let Some(shape) = shape {
            self.shapes.by_type.insert(ty, shape);
        }
        ty
    }
    pub(super) fn dtype(&self, id: Id) -> Option<(Id, &str)> {
        let (kind, args) = self.nodes[self.root(id)].as_ref()?;
        let [elem] = args.as_slice() else { return None };
        if kind != "DenseTensor" {
            return None;
        }
        let root = self.root(*elem);
        if let Some((name, _)) = &self.nodes[root] {
            Some((*elem, name))
        } else if self.dtype_vars.contains(&root) {
            Some((*elem, "?"))
        } else {
            None
        }
    }
    pub(super) fn annotated_shape(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        ty: Id,
    ) -> Result<()> {
        let dims = n
            .children()
            .skip(1)
            .map(|axis| self.extent_expression(p, m, &axis, s, self.active.len() + 1))
            .collect::<Result<_>>()?;
        self.shapes.by_type.insert(ty, dims);
        Ok(())
    }

    pub(super) fn literal_contract(
        &mut self,
        dtype: &str,
        ann: &Node,
        body: &Node,
        ty: Id,
    ) -> Result<()> {
        if let Some(checked) = crate::program::binary::static_tensor(
            dtype.parse().map_err(|_| "missing dtype")?,
            ann,
            body,
        ) {
            checked?;
        } else if let Some(dims) = literal_shape(body, 0)?
            && let Some(mut shape) = self.shape_of(ty)
        {
            if dims.last() == Some(&Dim::Known(0)) {
                shape.truncate(dims.len());
            }
            self.shapes.same(&shape, &dims)?;
        }
        Ok(())
    }
    pub(super) fn align_shapes(&mut self, a: Id, b: Id, required: bool) -> Result<()> {
        if self.shapes.by_type.is_empty() {
            return Ok(());
        }
        let x = self.shape_of(a);
        let y = self.shape_of(b);
        if required {
            match (x, y) {
                (Some(x), Some(y)) => self.shapes.same(&x, &y)?,
                (Some(x), None) => {
                    self.shapes.by_type.insert(b, x);
                }
                _ => (),
            }
        } else if x != y {
            // A list or choice unifies *types*, not the sizes of every value.
            self.shapes.by_type.remove(&b);
        }
        Ok(())
    }

    // In a value position the bracket contents are data, not a list of
    // dimensions. A dynamic element can itself be nested, so do not guess rank.
    pub(super) fn dense_literal(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
    ) -> Option<Result<Id>> {
        let dtype = self.dense_head(p, m, n, s)?;
        let element = self.make(&dtype, vec![]);
        Some(children_shape(n.children().skip(1), 0).map(|shape| self.tensor_type(element, shape)))
    }

    // Reuse the linked transfer for count, shapeOf and literal list
    // indexing. Only a resolved integer can close a dimension. Do not
    // assume a traversal has settled to satisfy a reshape.
    fn extent_expression(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Result<Dim> {
        if d > 96 {
            return Err("size expression budget exceeded".into());
        }
        match n.kind() {
            Kind::Group => {
                return self.extent_expression(p, m, &n.first_child().unwrap(), s, d + 1);
            }
            Kind::Binary
                if matches!(
                    operator(n).kind(),
                    Kind::Star | Kind::Plus | Kind::Minus | Kind::Slash
                ) =>
            {
                let a = self.extent_expression(p, m, &n.first_child().unwrap(), s, d + 1)?;
                let b = self.extent_expression(p, m, &n.last_child().unwrap(), s, d + 1)?;
                return Ok(Dim::Arithmetic(
                    operator(n).kind(),
                    n.clone(),
                    Rc::new((a, b)),
                ));
            }
            Kind::Reference if !s.contains_key(n.first_token().unwrap().text()) => {
                if let Ok(Target::Declaration(id)) = p.resolve_expr(m, n) {
                    let b = p.binding(id);
                    if b.kind == ebo_modules::KindOfBinding::Value
                        && let Some(body) = b.body()
                    {
                        let scope = self.environments.get(&b.owner).cloned().unwrap_or_default();
                        return self.extent_expression(p, b.owner, &body, &scope, d + 1);
                    }
                }
                return Ok(self.dim(p, m, n, s, 0));
            }
            Kind::Call
                if self.plan.as_ref().is_some_and(|plan| {
                    plan.transfers.get(n).is_some_and(|rule| {
                        matches!(rule.as_str(), "count" | "maximum" | "minimum")
                    })
                }) => {}
            Kind::Index => (),
            _ => return Ok(self.dim(p, m, n, s, 0)),
        }
        let ty = self.expr(p, m, n, s, d + 1)?;
        let input = self.numeric_input(ty);
        let int = self.make("Int", vec![]);
        self.unify(input, int)?;
        Ok(self
            .shapes
            .values
            .get(&input)
            .cloned()
            .unwrap_or_else(|| Dim::Opaque(n.clone())))
    }

    fn shape_vector(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Result<Option<Shape>> {
        if d > 96 {
            return Err("size vector budget exceeded".into());
        }
        if n.kind() == Kind::List && simple_list_len(n).is_some() {
            let mut dims = vec![];
            for term in n.children() {
                for arg in term.descendants().filter(|t| t.kind() == Kind::Reference) {
                    if let Some(param) = self.plan.as_ref().and_then(|v| v.sizes.get(&arg)).cloned()
                        && let Some(&id) = s.get(arg.first_token().unwrap().text())
                    {
                        let int = self.make("Int", vec![]);
                        self.unify(id, int)?;
                        if !self.shapes.values.contains_key(&id) {
                            self.shapes.parameter(id, &param);
                        }
                    }
                }
                if term.kind() == Kind::List
                    || term.kind() == Kind::Literal && term.to_string().parse::<usize>().is_err()
                {
                    return Err("expected an integer extent".into());
                }
                dims.push(self.extent_expression(p, m, &term, s, d + 1)?);
            }
            return Ok(Some(dims));
        }
        if n.kind() == Kind::Reference
            && let Ok(Target::Declaration(id)) = p.resolve_expr(m, n)
            && let Some(body) = p.binding(id).body()
            && body.kind() == Kind::List
        {
            let owner = p.binding(id).owner;
            return self.shape_vector(
                p,
                owner,
                &body,
                &self.environments.get(&owner).cloned().unwrap_or_default(),
                d + 1,
            );
        }
        let ty = self.expr(p, m, n, s, d + 1)?;
        self.index_vector(ty)?;
        Ok(self.shapes.vectors.get(&ty).cloned())
    }

    fn route_bounds(&mut self, route: Id, axis: &Dim) {
        let source = self.origins.get(&route).copied().unwrap_or(route);
        if let Some(values) = self.elements.get(&source) {
            for i in values {
                let index = self.shapes.values.get(i).cloned().unwrap_or(Dim::Unknown);
                self.shapes.checks.push(Check::Bound(index, axis.clone()));
            }
        } else {
            self.shapes
                .residuals
                .insert("index vector bounds require runtime values".into());
        }
    }

    fn index_vector(&mut self, ty: Id) -> Result<()> {
        if let Some((name, items)) = self.nodes[self.root(ty)].clone()
            && name == "List"
            && items.len() == 1
        {
            let int = self.make("Int", vec![]);
            return self.unify(items[0], int);
        }
        if self
            .dtype(ty)
            .is_some_and(|(_, dt)| scalar_kind(dt) == "Int")
            && self.shape_of(ty).is_none_or(|s| s.len() == 1)
        {
            return Ok(());
        }
        Err("expected an integer index vector".into())
    }

    pub(super) fn transfer(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let rule = plan.transfers.get(n)?.as_str();
        let name = p.native(m, &n.first_child()?)?;
        let op = name.as_str();
        // State contracts with unresolved arguments fall back to the
        // nominal native result, subject to the free-parameter check.
        if matches!(
            rule,
            "optimizer"
                | "restoreState"
                | "iterate"
                | "view"
                | "unique"
                | "count"
                | "pathExists"
                | "otherwise"
        ) {
            return None;
        }
        if let Some(answer) = self.model_result(p, m, n, s, d, parts) {
            if answer.is_ok() {
                self.contracts.insert(name);
            }
            return Some(answer);
        }
        if parts
            .iter()
            .any(|v| matches!(v.kind(), Kind::NamedArgument | Kind::Spread))
        {
            return None;
        }
        let input = parts.first()?;
        let mut infer = || -> Result<Id> {
            let fused = plan.masked_scores.contains(n);
            if fused || rule == "causalMask" {
                let (mask, values) = if fused {
                    let name = p
                        .native(m, &input.first_child().ok_or("missing mask")?)
                        .ok_or("unknown mask")?;
                    self.contracts.insert(name.clone());
                    (name, input.children().skip(1).collect::<Vec<_>>())
                } else {
                    (op.to_owned(), parts.to_vec())
                };
                let [scores] = values.as_slice() else {
                    return Err("expected one score tensor".into());
                };
                let ty = self.expr(p, m, scores, s, d + 1)?;
                let c = super::super::semantic::contracts::native(&mask)
                    .ok_or("missing mask policy")?;
                let (elem, kind) = self.dtype(ty).ok_or("missing score dtype")?;
                if !c.accepted.iter().any(|v| v == kind) {
                    return Err("expected floating scores".into());
                }
                let keep = fused && c.preserves.iter().any(|v| v == kind);
                let shape = self.shape_of(ty);
                if let Some(dims) = &shape {
                    let [.., rows, cols] = dims.as_slice() else {
                        return Err("missing score matrix".into());
                    };
                    self.shapes
                        .same(std::slice::from_ref(rows), std::slice::from_ref(cols))?;
                    self.shapes.align_keys(rows, cols)?;
                    self.shapes
                        .checks
                        .push(Check::Bound(Dim::Known(0), cols.clone()));
                } else {
                    self.shapes
                        .residuals
                        .insert("causal scores require a square final matrix".into());
                }
                let output = if keep {
                    elem
                } else {
                    self.make(c.get("elementKind").ok_or("missing mask dtype")?, vec![])
                };
                return Ok(self.tensor_type(output, shape));
            }
            if matches!(rule, "maximum" | "minimum") {
                let policy = super::super::semantic::contracts::native(op)
                    .ok_or("missing extremum policy")?;
                let first = self.expr(p, m, input, s, d + 1)?;
                let (a, b) = match parts {
                    [_] => {
                        let Some((kind, items)) = &self.nodes[self.root(first)] else {
                            return Err("unresolved extremum input".into());
                        };
                        if kind != "List" || items.len() != 1 {
                            return Err("extremum expects a numerical list".into());
                        }
                        self.shapes
                            .residuals
                            .insert("extremum requires a nonempty list".into());
                        (items[0], items[0])
                    }
                    [_, other] => (first, self.expr(p, m, other, s, d + 1)?),
                    _ => return Err("incorrect extremum arity".into()),
                };
                let (left, right) = (self.numeric_input(a), self.numeric_input(b));
                let (x, y) = (self.sort(left), self.sort(right));
                if self.nodes[self.root(left)].is_none() || self.nodes[self.root(right)].is_none() {
                    for id in [left, right] {
                        self.domains.checks.push((id, op.to_owned()));
                    }
                    // The same numeric promotion table also applies when
                    // the operand types are learned from the loop result.
                    return self.operation(Kind::Plus, left, right);
                }
                if ![x, y]
                    .iter()
                    .all(|k| policy.accepted.iter().any(|s| s == k))
                {
                    return Err("unresolved scalar extremum".into());
                }
                let result = self.make(super::arithmetic(Kind::Plus, x, y), vec![]);
                if parts.len() == 2
                    && let (Some(i), Some(j)) = (
                        self.shapes.index_constant(left),
                        self.shapes.index_constant(right),
                    )
                {
                    self.shapes.set_value(
                        result,
                        Dim::Known(if rule == "maximum" {
                            i.max(j)
                        } else {
                            i.min(j)
                        }),
                    );
                }
                return Ok(result);
            }
            if rule == "construct" {
                let dtype_pos = super::super::semantic::contracts::native(op)
                    .and_then(|v| v.get("dtypePosition"))
                    .and_then(|v| v.parse::<usize>().ok())
                    .ok_or("missing tensor dtype position")?;
                let name = parts
                    .get(dtype_pos)
                    .and_then(ebo_modules::string)
                    .ok_or("unresolved tensor dtype")?;
                let dtype = name
                    .parse::<ebo_binary::DType>()
                    .map_err(|_| "invalid tensor dtype")?;
                let elem = self.make(&dtype.to_string(), vec![]);
                let (shape, data) = match parts {
                    [_, data] => (None, data),
                    [_, shape, data] => (self.shape_vector(p, m, shape, s, d)?, data),
                    _ => return Err("invalid tensor arity".into()),
                };
                let inferred = literal_shape(data, 0)?;
                if let (Some(shape), Some(actual)) = (&shape, &inferred) {
                    let mut expected = shape.clone();
                    if actual.last() == Some(&Dim::Known(0)) {
                        expected.truncate(actual.len());
                    }
                    self.shapes.same(&expected, actual)?;
                }
                if s.iter().any(|(name, id)| {
                    self.nodes[self.root(*id)].is_none()
                        && data.descendants().any(|r| {
                            r.kind() == Kind::Reference
                                && r.first_token()
                                    .is_some_and(|t| ebo_syntax::first_part(t.text()) == name)
                        })
                }) {
                    return Err("unresolved tensor data".into());
                }
                return Ok(self.tensor_type(elem, shape.or(inferred)));
            }
            let ty = self.expr(p, m, input, s, d + 1)?;
            if rule == "classification" {
                let [_, targets] = parts else {
                    return Err("invalid classification arity".into());
                };
                let labels = self.expr(p, m, targets, s, d + 1)?;
                return self.classification(op, ty, labels, targets);
            }
            if self.nodes[self.root(ty)].is_none()
                && super::super::semantic::contracts::native(op)
                    .and_then(|v| v.get("denseInputArity"))
                    .and_then(|v| v.parse::<usize>().ok())
                    == Some(parts.len())
            {
                let elem = self.var();
                self.dtype_vars.insert(elem);
                let domain = self.tensor_type(elem, None);
                self.unify(ty, domain)?;
            }
            let ty = if rule == "gather"
                && let Some(&layout) = self.shapes.weights.get(&self.root(ty))
            {
                if let Some(axis) = parts.get(2) {
                    let axis = self.dim(p, m, axis, s, 0);
                    self.shapes.same(&[axis], &[Dim::Known(0)])?;
                }
                layout
            } else {
                ty
            };
            let (name, args) = self.nodes[self.root(ty)]
                .clone()
                .ok_or_else(|| format!("unresolved input to {op}"))?;
            if parts.len() == 1
                && let Some(scalar) = self.scalar_call(op, ty)
            {
                return Ok(scalar);
            }
            if name == "Bytes" && rule == "toList" {
                let elem = self.make("Int", vec![]);
                return Ok(self.make("List", vec![elem]));
            }
            if rule == "reduce"
                && matches!(name.as_str(), "List" | "Mapped" | "FixedList")
                && parts.len() == 1
            {
                return self.collection_total(op, input, ty, &name, &args);
            }
            if rule == "dimensions" && matches!(name.as_str(), "DenseTensor" | "FeatureCells") {
                let elem = self.make("Int", vec![]);
                let list = self.make("List", vec![elem]);
                if let Some(shape) = self.shape_of(ty) {
                    self.shapes.vectors.insert(list, shape);
                }
                return Ok(list);
            }
            if parts.len() == 1 && name == "Float" && rule == "elementwise" {
                return Ok(self.make(&name, vec![]));
            }
            if let ("addProduct", [_, x, y]) = (rule, parts) {
                let a = self.expr(p, m, x, s, d + 1)?;
                let b = self.expr(p, m, y, s, d + 1)?;
                let product = self.dense_product(a, b)?;
                return self.operation(Kind::Plus, ty, product);
            }
            let Some((elem, dtype)) = self.dtype(ty) else {
                if super::super::semantic::contracts::native(op)
                    .is_some_and(|c| c.preserves.contains(&name))
                    && name != "DenseTensor"
                {
                    return Ok(ty);
                }
                return Err(format!("unsupported input {name} to {op}"));
            };
            let scalar = scalar_kind(dtype);
            if dtype == "?"
                && !matches!(
                    rule,
                    "reshape" | "transpose" | "slice" | "gather" | "repeat" | "sameShape"
                )
            {
                return Err(format!("unresolved dtype for {op}"));
            }
            let mut shape = self.shape_of(ty);
            let dim = |this: &Self, node: &Node| this.dim(p, m, node, s, 0);
            let integer = |this: &Self, node: &Node| this.shapes.size(&dim(this, node));
            let indices = match rule {
                "transpose" | "slice" | "repeat" => &parts[1..],
                "gather" => parts.get(2..).unwrap_or_default(),
                _ => &[],
            };
            for arg in indices {
                let value = self.expr(p, m, arg, s, d + 1)?;
                let integer = self.make("Int", vec![]);
                self.unify(value, integer)?;
                let index = dim(self, arg);
                self.shapes.checks.push(Check::AtMost(Dim::Known(0), index));
            }
            match (rule, parts) {
                ("square", [_])
                    if scalar == "Float" && shape.as_ref().is_some_and(Vec::is_empty) =>
                {
                    return Ok(self.make("Float", vec![]));
                }
                ("elementwise" | "square", [_]) if scalar == "Float" => (),
                ("normalize", [_, args @ ..])
                    if scalar == "Float" && args.len() == if op == "layerNorm" { 3 } else { 2 } =>
                {
                    for arg in args {
                        let actual = self.expr(p, m, arg, s, d + 1)?;
                        if !matches!(
                            self.sort(actual),
                            "DenseTensor" | "Float" | "Int" | "Decimal" | "Rational"
                        ) {
                            return Err("unresolved normalization argument".into());
                        }
                    }
                }
                ("last", [_]) if scalar == "Float" => {
                    if let Some(dims) = &mut shape {
                        *dims.last_mut().ok_or("expected a feature axis")? = Dim::Known(1);
                    }
                }
                ("concatenate", [_, rhs]) if scalar == "Float" => {
                    let b = self.expr(p, m, rhs, s, d + 1)?;
                    if !self
                        .dtype(b)
                        .is_some_and(|v| self.dtype(ty).is_some_and(|w| w.1 == v.1))
                    {
                        return Err("incompatible concatenation dtypes".into());
                    }
                    shape = if let (Some(mut a), Some(mut b)) = (shape, self.shape_of(b)) {
                        let x = a.pop().ok_or("expected feature axis")?;
                        let y = b.pop().ok_or("expected feature axis")?;
                        self.shapes.same(&a, &b)?;
                        a.push(Dim::Arithmetic(Kind::Plus, n.clone(), Rc::new((x, y))));
                        Some(a)
                    } else {
                        None
                    };
                }
                ("reduce", [_]) if scalar == "Float" || (scalar == "Int" && op == "sum") => {
                    if op == "mean"
                        && let Some(dims) = &shape
                    {
                        for axis in dims {
                            self.shapes
                                .checks
                                .push(Check::Bound(Dim::Known(0), axis.clone()));
                        }
                    }
                    return Ok(self.make(scalar, vec![]));
                }
                ("toList", [_]) => {
                    let dims = shape.ok_or("unknown tensor rank")?;
                    if dims.iter().any(|v| matches!(v, Dim::Keys(..))) {
                        return Err("labeled tensor listing".into());
                    }
                    let mut value = self.make(scalar, vec![]);
                    for _ in dims {
                        value = self.make("List", vec![value]);
                    }
                    return Ok(value);
                }
                ("product", [_, other]) => {
                    let b = self.expr(p, m, other, s, d + 1)?;
                    return self.dense_product(ty, b);
                }
                ("sameShape", [_]) => (),
                ("reshape", [_, dims]) => {
                    let target = self.shape_vector(p, m, dims, s, d)?;
                    if let (Some(before), Some(after)) = (shape, &target) {
                        self.shapes.checks.push(Check::Cells(before, after.clone()));
                    }
                    shape = target;
                }
                ("transpose", [_]) | ("transpose", [_, _, _]) => {
                    if let Some(dims) = &mut shape {
                        let axes = if let [_, a, b] = parts {
                            integer(self, a).zip(integer(self, b))
                        } else {
                            let n = dims.len();
                            if n < 2 {
                                return Err("transpose requires at least two dimensions".into());
                            }
                            Some((n - 2, n - 1))
                        };
                        if let Some((a, b)) = axes {
                            if a >= dims.len() || b >= dims.len() {
                                return Err("transpose axis out of bounds".into());
                            }
                            dims.swap(a, b)
                        } else {
                            dims.fill(Dim::Unknown);
                        }
                    }
                }
                ("gather", [_, route] | [_, route, _]) | ("repeat", [_, route, _]) => {
                    let mut route_type = None;
                    let mut route_length = Dim::Unknown;
                    if rule == "gather" {
                        let rt = self.expr(p, m, route, s, d + 1)?;
                        self.index_vector(rt)?;
                        route_type = Some(rt);
                        route_length = simple_list_len(route)
                            .map(Dim::Known)
                            .or_else(|| self.shape_of(rt)?.first().cloned())
                            .unwrap_or(Dim::Unknown);
                    }
                    let axis = if let Some(pos) = parts.get(2) {
                        integer(self, pos)
                    } else {
                        Some(0)
                    };
                    if let Some(dims) = &mut shape {
                        if let Some(axis) = axis {
                            let axis = dims.get_mut(axis).ok_or("axis out of bounds")?;
                            if let Some(rt) = route_type {
                                self.route_bounds(rt, axis);
                            }
                            *axis = if rule == "repeat" {
                                Dim::Arithmetic(
                                    Kind::Star,
                                    n.clone(),
                                    Rc::new((axis.clone(), dim(self, route))),
                                )
                            } else {
                                route_length
                            };
                        } else {
                            dims.fill(Dim::Unknown)
                        }
                    }
                }
                ("slice", [_, ..]) => {
                    let (axis, start, end) = match parts {
                        [_, a, b] => (Some(0), a, b),
                        [_, axis, a, b] => (integer(self, axis), a, b),
                        _ => return Err("invalid slice arity".into()),
                    };
                    if let Some(dims) = &mut shape {
                        if let Some(axis) = axis {
                            let x = dims.get_mut(axis).ok_or("slice axis out of bounds")?;
                            if let (Some(a), Some(b)) = (integer(self, start), integer(self, end))
                                && (a > b || self.shapes.size(x).is_some_and(|len| b > len))
                            {
                                return Err("slice out of bounds".into());
                            }
                            self.shapes
                                .checks
                                .push(Check::AtMost(dim(self, start), dim(self, end)));
                            self.shapes
                                .checks
                                .push(Check::AtMost(dim(self, end), x.clone()));
                            *x = Dim::Arithmetic(
                                Kind::Minus,
                                n.clone(),
                                Rc::new((dim(self, end), dim(self, start))),
                            );
                        } else {
                            dims.fill(Dim::Unknown)
                        }
                    }
                }
                _ => return Err(format!("unsupported {op} signature")),
            }
            Ok(self.tensor_type(elem, shape))
        };
        let result = infer();
        if result.is_ok() {
            self.contracts.insert(op.to_owned());
        }
        Some(result)
    }

    pub(super) fn dense_index(&mut self, ty: Id, key: Id, node: &Node) -> Result<Id> {
        let (elem, dtype) = self.dtype(ty).ok_or("unknown tensor dtype")?;
        let scalar = scalar_kind(dtype);
        let mut dims = self.shape_of(ty).ok_or("unknown tensor rank")?;
        if dims.is_empty() {
            return Err("index on a scalar".into());
        }
        if matches!(self.sort(key), "List" | "DenseTensor") {
            self.index_vector(key)?;
            self.route_bounds(key, &dims[0]);
            dims[0] = simple_list_len(node)
                .map(Dim::Known)
                .or_else(|| self.shape_of(key)?.first().cloned())
                .unwrap_or(Dim::Unknown);
        } else {
            let axis = dims.remove(0);
            if !matches!(axis, Dim::Keys(..) | Dim::Opaque(..)) {
                let int = self.make("Int", vec![]);
                self.unify(key, int)?;
                let index = self
                    .shapes
                    .values
                    .get(&key)
                    .cloned()
                    .unwrap_or(Dim::Unknown);
                self.shapes.checks.push(Check::Bound(index, axis));
            }
        }
        if dims.is_empty() {
            if scalar == "?" {
                return Err("unresolved scalar dtype".into());
            }
            Ok(self.make(scalar, vec![]))
        } else {
            Ok(self.tensor_type(elem, Some(dims)))
        }
    }

    pub(super) fn dense_product(&mut self, a: Id, b: Id) -> Result<Id> {
        let (elem, kind) = self.dtype(a).ok_or("unknown product input dtype")?;
        if !matches!(kind, "Float32" | "Float64") || self.dtype(b).is_none_or(|v| v.1 != kind) {
            return Err("incompatible product dtypes".into());
        }
        let mut left = self.shape_of(a).ok_or("unknown product rank")?;
        let mut right = self.shape_of(b).ok_or("unknown product rank")?;
        let x = left.pop().ok_or("scalar product operand")?;
        let column = if right.len() > 1 { right.pop() } else { None };
        let y = right.pop().ok_or("scalar product operand")?;
        self.shapes.align_keys(&x, &y)?;
        self.shapes.same(&[x], &[y])?;
        let row = left.pop();
        let mut out = self.broadcast(left, right)?;
        out.extend(row);
        out.extend(column);
        if out.is_empty() {
            Ok(self.make("Float", vec![]))
        } else {
            Ok(self.tensor_type(elem, Some(out)))
        }
    }
    fn broadcast(&mut self, a: Shape, b: Shape) -> Result<Shape> {
        let mut dims = Vec::new();
        for i in 0..a.len().max(b.len()) {
            let x = a.iter().rev().nth(i).cloned().unwrap_or(Dim::Known(1));
            let y = b.iter().rev().nth(i).cloned().unwrap_or(Dim::Known(1));
            if i < a.len().min(b.len()) {
                self.shapes.align_keys(&x, &y)?;
            }
            let dim = if self.shapes.size(&x) == Some(1) {
                y
            } else if self.shapes.size(&y) == Some(1) || self.shapes.equivalent(&x, &y) {
                x
            } else if let (Some(l), Some(r)) = (self.shapes.size(&x), self.shapes.size(&y)) {
                if l != r {
                    return Err("incompatible broadcast dimensions".into());
                }
                x
            } else {
                self.shapes.checks.push(Check::Broadcast(x, y));
                Dim::Unknown
            };
            dims.push(dim);
        }
        dims.reverse();
        Ok(dims)
    }
    pub(super) fn dense_arithmetic(&mut self, op: Kind, a: Id, b: Id) -> Result<Id> {
        let (ty, other) = if self.sort(a) == "DenseTensor" {
            (a, b)
        } else {
            (b, a)
        };
        let (elem, kind) = self.dtype(ty).ok_or("unknown arithmetic dtype")?;
        if kind == "?" || scalar_kind(kind) == "Bool" {
            return Err("unresolved arithmetic dtype".into());
        }
        let integral = scalar_kind(kind) == "Int";
        let mut shape = self.shape_of(ty);
        if integral && !matches!(op, Kind::Plus | Kind::Minus | Kind::Star) {
            return Err("unsupported integer tensor operation".into());
        }
        if self.sort(other) == "DenseTensor" && a != b {
            if self.dtype(other).is_none_or(|v| v.1 != kind) {
                return Err("incompatible tensor dtypes".into());
            }
            shape = match (shape, self.shape_of(other)) {
                (Some(x), Some(y)) if integral => {
                    self.shapes.same(&x, &y)?;
                    Some(x)
                }
                (Some(x), Some(y)) => Some(self.broadcast(x, y)?),
                _ => None,
            }
        } else if a != b
            && (!matches!(self.sort(other), "Int" | "Decimal" | "Rational" | "Float")
                || integral && self.sort(other) != "Int")
        {
            return Err("unsupported tensor operand".into());
        }
        Ok(self.tensor_type(elem, shape))
    }
}

pub(super) fn scalar_kind(dtype: &str) -> &'static str {
    if dtype == "?" {
        "?"
    } else if dtype == "Bool" {
        "Bool"
    } else if dtype.contains("Float") {
        "Float"
    } else {
        "Int"
    }
}
fn simple_list_len(n: &Node) -> Option<usize> {
    (n.kind() == Kind::List
        && !n
            .children()
            .any(|v| matches!(v.kind(), Kind::Generator | Kind::Spread)))
    .then(|| n.children().count())
}
fn literal_shape(node: &Node, depth: usize) -> Result<Option<Shape>> {
    if depth > 64 {
        return Ok(None);
    }
    match node.kind() {
        Kind::List if simple_list_len(node).is_some() => children_shape(node.children(), depth + 1),
        Kind::Group => literal_shape(&node.first_child().unwrap(), depth + 1),
        Kind::Literal
            if matches!(
                node.first_token().unwrap().kind(),
                Kind::Number | Kind::Bool
            ) =>
        {
            Ok(Some(vec![]))
        }
        Kind::Unary
            if node
                .first_child()
                .is_some_and(|v| v.kind() == Kind::Literal) =>
        {
            Ok(Some(vec![]))
        }
        _ => Ok(None),
    }
}
fn children_shape(nodes: impl Iterator<Item = Node>, depth: usize) -> Result<Option<Shape>> {
    let mut inner = None;
    let mut len = 0;
    for item in nodes {
        let Some(dims) = literal_shape(&item, depth + 1)? else {
            return Ok(None);
        };
        if inner.as_ref().is_some_and(|v| v != &dims) {
            return Err("nonrectangular tensor data".into());
        }
        inner = Some(dims);
        len += 1;
    }
    let mut shape = vec![Dim::Known(len)];
    if let Some(dims) = inner {
        shape.extend(dims);
    }
    Ok(Some(shape))
}
