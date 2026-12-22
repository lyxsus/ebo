//! Check statically visible contracts without running a loss, building
//! arrays, or forcing a checkpoint field. Runtime validation remains final.
use super::{Checker, HashSet, Kind, KindOfBinding, ModuleId, Node, Params, ungroup};

impl Checker<'_> {
    pub(super) fn numerical_plan(
        &mut self,
        m: ModuleId,
        n: &Node,
        name: &str,
        pos: &[Node],
        args: &Params,
        labels: &HashSet<String>,
    ) {
        let number = |label: &str| {
            n.children()
                .find(|a| {
                    a.kind() == Kind::NamedArgument && a.first_token().unwrap().text() == label
                })
                .and_then(|a| a.first_child())
                .and_then(|x| ungroup(x).text().to_string().parse::<i64>().ok())
        };
        if name == "batchMean" {
            if !labels.contains("chunkSize") {
                self.diagnostic(m, n, "N003", "batchMean requires chunkSize".into());
            } else if number("chunkSize").is_some_and(|v| v <= 0) {
                self.diagnostic(m, n, "N003", "batchMean requires positive chunkSize".into());
            }
            let f = ungroup(pos[0].clone());
            let bound = f
                .first_token()
                .is_some_and(|t| args.contains_key(t.text()) || self.captured(&f, t.text()));
            if !bound && let Some(id) = self.callee(m, &f) {
                let b = self.program.binding(id);
                if b.kind == KindOfBinding::Function
                    && (b.parameters().len() != 2
                        || b.statement
                            .children()
                            .filter(|n| n.kind() == Kind::Parameters)
                            .count()
                            != 1
                        || self.program.module(b.owner).parent.is_some())
                {
                    self.diagnostic(
                        m,
                        &f,
                        "N003",
                        "batchMean requires a module-level binary loss(params, rows)".into(),
                    );
                }
            }
            return;
        }
        let group = labels.contains("groupSize");
        if number("groupSize").is_some_and(|v| !matches!(v, 32 | 64)) {
            self.diagnostic(
                m,
                n,
                "N005",
                "affine Int4 requires groupSize: 32 or 64".into(),
            );
        }
        if name == "quantizedWeight" {
            let (offsets, biases) = (labels.contains("offsets"), labels.contains("biases"));
            if group != (offsets || biases) || offsets && biases {
                self.diagnostic(
                    m,
                    n,
                    "N005",
                    "affine reconstruction requires groupSize: 32 or 64 and one offsets or biases tensor"
                        .into(),
                );
            }
            return;
        }
        if labels.contains("rounding") && !group {
            self.diagnostic(m, n, "N005", "rounding requires groupSize: 32 or 64".into());
        }
        let ty = ungroup(pos[1].clone());
        let token = ty.first_token().unwrap();
        if args.contains_key(token.text()) || self.captured(&ty, token.text()) {
            return;
        }
        if let Some(dtype) = self.program.native(m, &ty) {
            if group
                && dtype != "Int4"
                && dtype != "UInt4"
                && dtype.parse::<ebo_binary::DType>().is_ok()
            {
                self.diagnostic(
                    m,
                    &ty,
                    "N005",
                    "groupSize requires four-bit Int4 or UInt4".into(),
                );
            }
        } else if self.program.module(m).explicit()
            && ty.kind() == Kind::Reference
            && token.kind() == Kind::Name
            && token.text().parse::<ebo_binary::DType>().is_ok()
            && self
                .program
                .lexical(m, token.text(), &ty)
                .is_ok_and(|v| v.is_none())
        {
            self.diagnostic(
                m,
                &ty,
                "M003",
                format!(
                    "unbound type {} in explicit mode. Select it from std::types",
                    token.text()
                ),
            );
        }
    }
}
