//! Revisioned host premises. The verifier never links generated cells or reads pages.
use super::*;

#[derive(Clone)]
struct Node {
    name: String,
    keys: Vec<String>,
    source: Value,
    value: Option<Value>,
    receipt: usize,
}

impl Node {
    fn input(&self, premise: &Value) -> Result<Value> {
        let Value::Record(fields) = premise else {
            return Err("derived inputs require a record".into());
        };
        let mut inputs = Fields::default();
        for key in &self.keys {
            inputs.insert(key.as_str().into(), field(fields, key)?.clone());
        }
        Ok(Value::Record(inputs))
    }
}

pub(super) struct Revision {
    verifier: Value,
    isolated: ExecutionContext,
    premise: Value,
    revision: usize,
    proposed: bool,
    changes: Vec<(String, usize, Json)>,
    nodes: Vec<Node>,
    dispatch: usize,
}

impl Revision {
    pub(super) fn open(spec: &Value, context: &mut ExecutionContext) -> Result<Self> {
        let Value::Record(args) = spec else {
            return Err("expected revision contract".into());
        };
        known(args, &["premise", "verifier", "nodes"])?;
        let verifier = Value::String(source(field(args, "verifier")?, 16_384)?.into());
        let premise = transfer(field(args, "premise")?, &mut context.remaining, 0)?;
        let mut nodes = Vec::new();
        let mut names = BTreeSet::new();
        if let Some(specs) = args.get("nodes") {
            for spec in list(specs)? {
                let Value::Record(fields) = spec else {
                    return Err("invalid node".into());
                };
                known(fields, &["name", "keys", "source"])?;
                let name = text(field(fields, "name")?)?.to_owned();
                let keys = list(field(fields, "keys")?)?
                    .iter()
                    .map(|v| text(v).map(str::to_owned))
                    .collect::<Result<Vec<_>>>()?;
                if name.is_empty()
                    || name.len() > 64
                    || !names.insert(name.clone())
                    || nodes.len() >= 16
                    || keys.len() > 32
                {
                    return Err("invalid or duplicate node".into());
                }
                let source = Value::String(source(field(fields, "source")?, 8192)?.into());
                let node = Node {
                    name,
                    keys,
                    source,
                    value: None,
                    receipt: 0,
                };
                node.input(&premise)?;
                nodes.push(node);
            }
        }
        let contract = Self {
            nodes,
            dispatch: 0,
            verifier,
            isolated: context.clone(),
            premise,
            revision: 0,
            proposed: false,
            changes: vec![],
        };
        contract.bind(context);
        Ok(contract)
    }

    fn bind(&self, context: &mut ExecutionContext) {
        if !self.nodes.is_empty() {
            let items = self
                .nodes
                .iter()
                .map(|n| {
                    record([
                        ("name", Value::String(n.name.as_str().into())),
                        (
                            "keys",
                            Value::List(
                                n.keys
                                    .iter()
                                    .map(|s| Value::String(s.as_str().into()))
                                    .collect::<Vec<_>>()
                                    .into(),
                            ),
                        ),
                        ("current", Value::Bool(n.value.is_some())),
                        ("receipt", Value::Integer(n.receipt as _)),
                        ("value", n.value.clone().unwrap_or(Value::Null)),
                    ])
                })
                .collect::<Vec<_>>();
            context
                .bindings
                .insert("derived".into(), Value::List(items.into()));
        }
        context.bindings.insert(
            "premise".into(),
            record([
                ("revision", Value::Integer(self.revision as _)),
                ("value", self.premise.clone()),
            ]),
        );
    }

    pub(super) fn derive(&mut self, names: &Value, next: &mut ExecutionContext) -> Result<Json> {
        let requested = list(names)?;
        if requested.is_empty() || requested.len() > self.nodes.len() {
            return Err("invalid dispatch list".into());
        }
        let mut ids = vec![];
        for name in requested {
            let name = text(name)?;
            let id = self
                .nodes
                .iter()
                .position(|n| n.name == name)
                .ok_or("unknown node")?;
            if ids.contains(&id) {
                return Err("duplicate dispatch".into());
            }
            ids.push(id);
        }
        let mut nodes = self.nodes.clone();
        let mut receipts = vec![];
        for id in ids {
            let n = &mut nodes[id];
            let input = n.input(&self.premise)?;
            let (_, out) = self
                .isolated
                .advance(&n.source, Some(&input))
                .map_err(|_| "derived evaluation failed")?;
            if !matches!(field(&out,"info")?,Value::Record(info) if info.is_empty()) {
                return Err("derived evaluation cannot issue controls".into());
            }
            n.value = Some(transfer(field(&out, "value")?, &mut next.remaining, 0)?);
            n.receipt = self.dispatch + receipts.len() + 1;
            receipts.push(
                json!({"name":n.name,"receipt":n.receipt,"revision":self.revision,
                "fuel":integer(field(&out,"fuel")?)?}),
            );
        }
        self.dispatch += receipts.len();
        self.nodes = nodes;
        self.bind(next);
        Ok(json!(receipts))
    }

    pub(super) fn correct(
        &mut self,
        req: &Fields,
        owner: usize,
        context: &mut ExecutionContext,
        generation: &mut usize,
    ) -> Result<Json> {
        known(req, &["op", "id", "key", "base", "generation", "value"])?;
        let key = text(field(req, "key")?)?;
        if key.is_empty() || key.len() > 80 {
            return Err("invalid correction key".into());
        }
        let base = integer(field(req, "base")?)?;
        let candidate = field(req, "value")?;
        let payload = preview(candidate, 0)?;
        if let Some((i, (_, old, prior))) =
            self.changes.iter().enumerate().find(|(_, x)| x.0 == key)
        {
            if *old != base || *prior != payload {
                return Err("conflicting correction retry".into());
            }
            return Ok(json!({"duplicate":i+1}));
        }
        if self.revision >= 32
            || base != self.revision
            || integer(field(req, "generation")?)? != *generation
        {
            return Err("stale or over-budget correction".into());
        }
        let mut remaining = context.remaining.clone();
        let premise = transfer(candidate, &mut remaining, 0)?;
        let mut invalidated = vec![];
        for (i, n) in self.nodes.iter().enumerate() {
            if preview(&n.input(&premise)?, 0)? != preview(&n.input(&self.premise)?, 0)? {
                invalidated.push(i);
            }
        }
        for i in invalidated {
            self.nodes[i].value = None;
        }
        self.changes.push((key.into(), base, payload));
        self.premise = premise;
        context.remaining = remaining;
        self.revision += 1;
        *generation += 1;
        self.bind(context);
        Ok(json!({"corrected":self.revision,"base":base,"key":key,"owner":owner}))
    }

    pub(super) fn verify(&self, value: &Value, commit: bool) -> Result<Json> {
        if self.nodes.iter().any(|n| n.value.is_none()) {
            return Err("derived values missing or stale".into());
        }
        if commit && !self.proposed {
            return Err("verified proposal required before commit".into());
        }
        let input = record([
            ("premise", self.premise.clone()),
            ("candidate", value.clone()),
        ]);
        let (_, out) = self
            .isolated
            .advance(&self.verifier, Some(&input))
            .map_err(|_| "independent verification failed")?;
        if !matches!(field(&out, "value")?, Value::Bool(true))
            || !matches!(field(&out,"info")?,Value::Record(info) if info.is_empty())
        {
            return Err("candidate rejected for current premise".into());
        }
        Ok(json!({"revision":self.revision,"commit":commit,"fuel":integer(field(&out,"fuel")?)?}))
    }

    pub(super) fn propose(&mut self, value: &Value) -> Result<Json> {
        let receipt = self.verify(value, false)?;
        self.proposed = true;
        Ok(receipt)
    }
}
