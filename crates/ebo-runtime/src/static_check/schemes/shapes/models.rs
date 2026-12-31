//! Shape-dependent numerical contracts. Packed storage and computation
//! precision are distinct. An unknown packed layout is never a dense tensor.
use super::{BTreeMap, Check, Dim, Id, Kind, Node, Program, Rc, Result, Scope, Types};
use crate::static_check::semantic::contracts;

struct Packing<'a> {
    site: &'a Node,
    contract: &'static contracts::Native,
    args: &'a [Node],
    opts: &'a BTreeMap<String, Node>,
    size: Option<Dim>,
}

impl Packing<'_> {
    fn compute_kind(&self) -> Result<&'static str> {
        self.contract
            .get("computeKind")
            .ok_or_else(|| "missing compute precision".into())
    }
}

impl Types {
    pub(in crate::static_check::schemes) fn unify_weights(
        &mut self,
        a: Id,
        b: Id,
        pairs: &mut Vec<(Id, Id)>,
    ) {
        match (self.shapes.weights.get(&a), self.shapes.weights.get(&b)) {
            (Some(&x), Some(&y)) => pairs.push((x, y)),
            _ => {
                self.shapes.weights.remove(&b);
            }
        }
    }

    pub(super) fn weight_layout(&self, id: Id) -> Id {
        self.shapes
            .weights
            .get(&self.root(id))
            .copied()
            .unwrap_or(id)
    }

    fn matrix_layout(&mut self, input: Id) -> Result<(Id, Dim, Dim)> {
        let id = self.weight_layout(input);
        let (elem, kind) = self.dtype(id).ok_or("unknown matrix dtype")?;
        if !matches!(kind, "Float32" | "Float64") {
            return Err("projection requires a floating matrix".into());
        }
        let shape = self.shape_of(id).ok_or("missing matrix shape")?;
        let [rows, cols] = shape.as_slice() else {
            return Err("expected matrix [out,in]".into());
        };
        for size in &shape {
            self.shapes
                .checks
                .push(Check::Bound(Dim::Known(0), size.clone()));
        }
        Ok((elem, rows.clone(), cols.clone()))
    }

    fn rank_limit(&mut self, rank: &Dim, out: &Dim, input: &Dim) {
        self.shapes
            .checks
            .push(Check::Bound(Dim::Known(0), rank.clone()));
        for axis in [out, input] {
            self.shapes
                .checks
                .push(Check::AtMost(rank.clone(), axis.clone()));
        }
    }

    // A matrix applied to the final axis always returns a tensor, even
    // when the batch prefix is unknown. Keep the width equality as a
    // separate value obligation and specialize again at concrete uses.
    fn project_features(
        &mut self,
        x: Id,
        node: &Node,
        dtype: Id,
        width: Dim,
        out: Dim,
    ) -> Result<Id> {
        if self.nodes[self.root(x)].is_none() {
            let domain = self.tensor_type(dtype, None);
            self.unify(x, domain)?;
        }
        if self.shape_of(x).is_some() {
            let wt = self.tensor_type(dtype, Some(vec![width, out]));
            return self.dense_product(x, wt);
        }
        let (elem, _) = self.dtype(x).ok_or("expected floating features")?;
        self.unify(elem, dtype)?;
        self.shapes.same(&[Dim::LastOf(node.clone())], &[width])?;
        Ok(self.tensor_type(dtype, None))
    }

    // Index(p,0) and Index(p,1) are rigid families. Record their required
    // types as obligations on p. Never equate an arbitrary selection with
    // whichever type a caller happens to need.
    fn factor(&mut self, value: Id, dtype: Id, dims: [Dim; 2], policy: &str) -> Result<Id> {
        let root = self.root(value);
        if self.nodes[root].is_none() {
            let expected = self.tensor_type(dtype, Some(dims.into()));
            self.unify(value, expected)?;
            return Ok(value);
        }
        let Some((kind, args)) = &self.nodes[root] else {
            unreachable!()
        };
        if !kind.starts_with("at:") {
            return Ok(value);
        }
        let receiver = self.root(args[0]);
        let prior = self
            .selection_requirements
            .iter()
            .find_map(|(&index, &ty)| {
                let (k, a) = self.nodes[self.root(index)].as_ref()?;
                (kind == k && self.root(a[0]) == receiver).then_some(ty)
            });
        let contract = contracts::native(policy).ok_or("missing factor domain")?;
        if let Some(check) = contract.get("valueCheck") {
            self.shapes.residuals.insert(check.into());
        }
        self.domains.checks.push((receiver, policy.into()));
        self.contracts.insert(policy.into());
        let expected = self.tensor_type(dtype, Some(dims.into()));
        if let Some(prior) = prior {
            self.unify_mode(prior, expected, true)?;
        }
        self.selection_requirements.insert(root, expected);
        Ok(expected)
    }

    fn adapter_projection(&mut self, args: &[Id], sites: &[Node], policy: &str) -> Result<Id> {
        let (data, base, a, b, scale) = match *args {
            [x, w, a, b, c] => (Some(x), w, a, b, c),
            [w, a, b, c] => (None, w, a, b, c),
            _ => return Err("incorrect adapter arity".into()),
        };
        let (dtype, out, input) = self.matrix_layout(base)?;
        let rank = self
            .shape_of(a)
            .and_then(|v| v.get(1).cloned())
            .or_else(|| self.shape_of(b).and_then(|v| v.first().cloned()))
            .unwrap_or_else(|| Dim::LastOf(sites[sites.len() - 3].clone()));
        let a = self.factor(a, dtype, [input.clone(), rank.clone()], policy)?;
        let b = self.factor(b, dtype, [rank, out.clone()], policy)?;
        let (left, k, rank) = self.matrix_layout(a)?;
        let (right, r, n) = self.matrix_layout(b)?;
        self.unify(dtype, left)?;
        self.unify(dtype, right)?;
        self.rank_limit(&rank, &out, &input);
        self.shapes.align_keys(&input, &k)?;
        self.shapes.align_keys(&out, &n)?;
        self.shapes
            .same(&[input.clone(), rank, out.clone()], &[k, r, n])?;
        if !matches!(self.sort(scale), "Int" | "Decimal" | "Rational" | "Float")
            && !self.shape_of(scale).is_some_and(|v| v.is_empty())
        {
            return Err("expected a scalar adapter scale".into());
        }
        if let Some(x) = data {
            self.project_features(x, &sites[0], dtype, input, out)
        } else {
            Ok(self.weight_layout(base))
        }
    }

    fn initial_adapter(&mut self, weight: Id, rank: Dim, rng: Id) -> Result<Id> {
        let stream = self.make("Stream", vec![]);
        self.unify(rng, stream)?;
        let (elem, out, width) = self.matrix_layout(weight)?;
        self.rank_limit(&rank, &out, &width);
        let a = self.tensor_type(elem, Some(vec![width, rank.clone()]));
        let b = self.tensor_type(elem, Some(vec![rank, out]));
        let general = self.tensor_type(elem, None);
        let list = self.make("List", vec![general]);
        self.positions.insert(list, vec![a, b]);
        Ok(list)
    }

    fn restore_weight(
        &mut self,
        p: &Program,
        m: usize,
        s: &Scope,
        d: usize,
        input: Option<Id>,
        spec: &Packing<'_>,
    ) -> Result<Option<Id>> {
        let n = spec.site;
        let opts = spec.opts;
        let offsets = match (opts.get("offsets"), opts.get("biases"), spec.size.as_ref()) {
            (None, None, None) => None,
            (Some(o), None, Some(g)) | (None, Some(o), Some(g)) => Some((o, g)),
            _ => return Err("incomplete affine weight options".into()),
        };
        let (elem, dims) = if let Some(codes) = input {
            let shape = self
                .shape_of(codes)
                .ok_or("unknown packed weight dimensions")?;
            let [out, words] = shape.as_slice() else {
                return Err("expected a matrix of codes".into());
            };
            let scales = self.expr(p, m, &spec.args[1], s, d + 1)?;
            let scales_shape = self.shape_of(scales).ok_or("unknown scales shape")?;
            if let Some((offsets, group)) = offsets {
                if !matches!(self.dtype(codes), Some((_, "UInt32")))
                    || !matches!(
                        self.dtype(scales),
                        Some((_, "Float32" | "Float16" | "BFloat16"))
                    )
                {
                    return Err("invalid affine storage dtype".into());
                }
                let off = self.expr(p, m, offsets, s, d + 1)?;
                self.unify_mode(scales, off, true)?;
                let factor = spec
                    .contract
                    .get("packFactor")
                    .and_then(|v| v.parse().ok())
                    .ok_or("unknown packing factor")?;
                let width = Dim::Arithmetic(
                    Kind::Star,
                    n.clone(),
                    Rc::new((words.clone(), Dim::Known(factor))),
                );
                let groups = Dim::Arithmetic(
                    Kind::Slash,
                    n.clone(),
                    Rc::new((width.clone(), group.clone())),
                );
                self.shapes.same(&[out.clone(), groups], &scales_shape)?;
                (
                    self.make(spec.compute_kind()?, vec![]),
                    vec![out.clone(), width],
                )
            } else {
                if !matches!(self.dtype(codes), Some((_, "Int4" | "Int8"))) {
                    return Err("invalid packed storage dtype".into());
                }
                self.shapes.same(std::slice::from_ref(out), &scales_shape)?;
                (self.dtype(scales).ok_or("unknown scales dtype")?.0, shape)
            }
        } else if offsets.is_some() {
            (
                self.make(spec.compute_kind()?, vec![]),
                vec![Dim::Unknown; 2],
            )
        } else {
            return Ok(None);
        };
        if opts.contains_key("axes") {
            self.shapes
                .residuals
                .insert("packed axis keys require alignment".into());
        }
        Ok(Some(self.tensor_type(elem, Some(dims))))
    }

    fn pack_weight(
        &mut self,
        p: &Program,
        m: usize,
        x: Id,
        spec: &Packing<'_>,
        fake: bool,
    ) -> Result<Id> {
        let n = spec.site;
        let (elem, kind) = self.dtype(x).ok_or("unresolved weight precision")?;
        let dtype = ebo_modules::string(&spec.args[1])
            .or_else(|| p.native(m, &spec.args[1]))
            .ok_or("unknown packing dtype")?;
        let dims = self.shape_of(x).ok_or("unknown weight dimensions")?;
        let [_, width] = dims.as_slice() else {
            return Err("packing requires a matrix".into());
        };
        let elem = if let Some(group) = spec.size.clone() {
            if !matches!(kind, "Float32" | "Float16" | "BFloat16")
                || !matches!(dtype.as_str(), "Int4" | "UInt4")
            {
                return Err("invalid affine packing dtype".into());
            }
            let groups = Dim::Arithmetic(Kind::Slash, n.clone(), Rc::new((width.clone(), group)));
            self.shapes
                .checks
                .push(Check::AtMost(Dim::Known(1), groups));
            self.make(spec.compute_kind()?, vec![])
        } else {
            if !matches!(kind, "Float32" | "Float64") || !matches!(dtype.as_str(), "Int4" | "Int8")
            {
                return Err("invalid symmetric packing dtype".into());
            }
            elem
        };
        if fake
            && !spec
                .opts
                .get("backward")
                .and_then(ebo_modules::string)
                .is_some_and(|v| matches!(v.as_str(), "straightThrough" | "zero"))
        {
            return Err("missing fake quantization backward policy".into());
        }
        Ok(self.tensor_type(elem, Some(dims)))
    }

    pub(super) fn model_result(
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
        if !matches!(
            rule,
            "batchMean"
                | "linear"
                | "pack"
                | "unpack"
                | "restoreWeight"
                | "fakePack"
                | "freeze"
                | "adapter"
                | "adapt"
                | "mergeAdapter"
        ) {
            return None;
        }
        let op = p.native(m, &n.first_child()?)?;
        let contract = contracts::native(&op)?;
        Some((|| {
            let mut opts = BTreeMap::new();
            let end = parts
                .iter()
                .position(|v| v.kind() == Kind::NamedArgument)
                .unwrap_or(parts.len());
            let (args, named) = parts.split_at(end);
            if args.iter().any(|a| a.kind() == Kind::Spread) {
                return Err("unresolved numerical argument spread".into());
            }
            for arg in named {
                if arg.kind() != Kind::NamedArgument
                    || opts
                        .insert(
                            arg.first_token().unwrap().text().to_owned(),
                            arg.first_child().unwrap(),
                        )
                        .is_some()
                {
                    return Err("invalid numerical options".into());
                }
            }
            let option = contract.get("sizeOption").and_then(|key| opts.get(key));
            if rule == "batchMean" {
                return self.batch_result(p, m, args, s, d, option.ok_or("missing batch size")?);
            }
            let size = option.map(|value| self.dim(p, m, value, s, 0));
            if let Some(node) = option {
                let x = self.expr(p, m, node, s, d + 1)?;
                let int = self.make("Int", vec![]);
                self.unify(x, int)?;
            }
            if rule == "linear" {
                let [input, weight] = args else {
                    return Err("invalid linear arity".into());
                };
                if !opts.is_empty() {
                    return Err("unexpected projection options".into());
                }
                let x = self.expr(p, m, input, s, d + 1)?;
                let w = self.expr(p, m, weight, s, d + 1)?;
                let (dtype, out, width) = self.matrix_layout(w)?;
                return self.project_features(x, input, dtype, width, out);
            }
            if matches!(rule, "adapt" | "mergeAdapter") {
                if args.len() != if rule == "adapt" { 5 } else { 4 } {
                    return Err("incorrect adapter arity".into());
                }
                let values = args
                    .iter()
                    .map(|a| self.expr(p, m, a, s, d + 1))
                    .collect::<Result<Vec<_>>>()?;
                let policy = contract
                    .get("positionDomain")
                    .ok_or("no parameter index domain")?;
                return self.adapter_projection(&values, args, policy);
            }
            let base = args.first().ok_or("missing numerical input")?;
            // Named fields of a captured, uninstantiated module input are
            // also opaque. The affine overload fixes precision independently
            // of those fields, but cannot certify their actual dimensions.
            let external = rule == "restoreWeight"
                && (n.descendants().any(|v| plan.inputs.contains_key(&v))
                    || (base.kind() == Kind::Lookup
                        && plan.binders.contains_key(base)
                        && base
                            .first_token()
                            .is_some_and(|t| !s.contains_key(ebo_syntax::first_part(t.text())))));
            if external
                && n.descendants().any(|r| {
                    r.kind() == Kind::Reference
                        && r.first_token()
                            .and_then(|t| s.get(t.text()))
                            .is_some_and(|&i| self.nodes[self.root(i)].is_none())
                })
            {
                return Err("unresolved key for supplied weights".into());
            }
            let input = if external {
                self.shapes
                    .residuals
                    .insert("packed tensors and scales require supplied inputs".into());
                None
            } else {
                Some(self.expr(p, m, base, s, d + 1)?)
            };
            if let Some(x) = input
                && args.len() == 1
            {
                return match rule {
                    "freeze"
                        if matches!(self.sort(x), "Record" | "List" | "DenseTensor" | "Float")
                            || matches!(&self.nodes[self.root(x)],Some((n,_)) if n=="Quantized") =>
                    {
                        Ok(x)
                    }
                    "unpack" => self
                        .shapes
                        .weights
                        .get(&self.root(x))
                        .copied()
                        .ok_or_else(|| "unresolved packed layout".into()),
                    "adapter" => {
                        let rank = size.ok_or("missing adapter rank")?;
                        let rng = self.expr(
                            p,
                            m,
                            opts.get("rng").ok_or("missing adapter stream")?,
                            s,
                            d + 1,
                        )?;
                        self.initial_adapter(x, rank, rng)
                    }
                    _ => Err("unsupported numerical input".into()),
                };
            }
            if args.len() != 2 || !matches!(rule, "restoreWeight" | "pack" | "fakePack") {
                return Err("incorrect packed weight arity".into());
            }
            if let Some(ref group) = size {
                match self.shapes.size(group) {
                    Some(32 | 64) => (),
                    Some(_) => return Err("invalid affine group size".into()),
                    None => {
                        self.shapes
                            .residuals
                            .insert("affine group size must be 32 or 64".into());
                    }
                }
            }
            let spec = Packing {
                site: n,
                contract,
                args,
                opts: &opts,
                size,
            };
            let layout = if rule == "restoreWeight" {
                let Some(id) = self.restore_weight(p, m, s, d, input, &spec)? else {
                    return Ok(self.make("Quantized", vec![]));
                };
                id
            } else {
                self.pack_weight(
                    p,
                    m,
                    input.ok_or("missing weight input")?,
                    &spec,
                    rule == "fakePack",
                )?
            };
            self.matrix_layout(layout)?;
            if rule == "fakePack" {
                return Ok(layout);
            }
            let ty = self.make("Quantized", vec![]);
            self.shapes.weights.insert(ty, layout);
            Ok(ty)
        })())
    }
}
