//! Rational systems with an independently replayable sequence of elementary
//! row operations. The augmented column never participates in pivot selection.
mod integer;
use super::solve::{Family, Solution, Status};
use super::{
    Atom, Budget, Expr, Number, One, Op, Result, Zero, checked, exhausted, invalid, undefined,
    unsupported,
};
use crate::Ground;

pub type Table = Vec<Vec<Number>>;

#[derive(Clone, Debug)]
pub enum RowOp {
    Swap(usize, usize),
    Scale(usize, Number),
    Add {
        target: usize,
        source: usize,
        factor: Number,
    },
}

#[derive(Clone, Debug)]
pub struct Elimination {
    pub variables: Vec<String>,
    pub vector: Option<String>,
    pub rows: Vec<Ground>,
    pub columns: Vec<Ground>,
    pub original: Table,
    pub reduced: Table,
    pub operations: Vec<RowOp>,
    pub pivots: Vec<usize>,
    pub contradiction: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct LinearFamily {
    pub origin: Vec<Number>,
    pub basis: Vec<Vec<Number>>,
    pub free: Vec<usize>,
    pub integral: bool,
}

impl RowOp {
    fn apply(&self, table: &mut [Vec<Number>]) -> Result<()> {
        match self {
            Self::Swap(i, j) if *i < table.len() && *j < table.len() => table.swap(*i, *j),
            Self::Scale(i, k) if *i < table.len() && !k.is_zero() => {
                for a in &mut table[*i] {
                    *a = checked(&*a * k)?
                }
            }
            Self::Add {
                target,
                source,
                factor,
            } if target != source && *source < table.len() && *target < table.len() => {
                for j in 0..table[*source].len() {
                    table[*target][j] = checked(&table[*target][j] + &table[*source][j] * factor)?;
                }
            }
            _ => return Err(invalid("invalid row operation")),
        }
        Ok(())
    }
}

impl Elimination {
    fn new(variables: Vec<String>, vector: Option<String>, original: Table) -> Result<Self> {
        let n = variables.len();
        if n > 128 || original.len() > 256 {
            return Err(exhausted("linear system exceeds 256 rows or 128 unknowns"));
        }
        if original.iter().any(|r| r.len() != n + 1) {
            return Err(invalid("inconsistent augmented row dimensions"));
        }
        Ok(Self {
            variables,
            vector,
            rows: vec![],
            columns: vec![],
            reduced: original.clone(),
            original,
            operations: vec![],
            pivots: vec![],
            contradiction: None,
        })
    }
    fn perform(&mut self, op: RowOp, budget: &mut Budget) -> Result<()> {
        budget.spend(1)?;
        op.apply(&mut self.reduced)?;
        self.operations.push(op);
        Ok(())
    }
    fn eliminate(&mut self, budget: &mut Budget) -> Result<()> {
        let n = self.variables.len();
        for c in 0..n {
            budget.spend(1)?;
            let r = self.pivots.len();
            let Some(i) = (r..self.reduced.len()).find(|i| !self.reduced[*i][c].is_zero()) else {
                continue;
            };
            if i != r {
                self.perform(RowOp::Swap(r, i), budget)?
            }
            let p = &self.reduced[r][c];
            if !p.is_one() {
                self.perform(RowOp::Scale(r, p.recip()), budget)?
            }
            for i in 0..self.reduced.len() {
                if i != r && !self.reduced[i][c].is_zero() {
                    self.perform(
                        RowOp::Add {
                            target: i,
                            source: r,
                            factor: -&self.reduced[i][c],
                        },
                        budget,
                    )?;
                }
            }
            self.pivots.push(c);
        }
        self.contradiction = self
            .reduced
            .iter()
            .position(|r| r[..n].iter().all(Zero::is_zero) && !r[n].is_zero());
        Ok(())
    }

    /// Replay against the caller's original augmented matrix. Verify pivot
    /// positions as well as rank, consistency and every transformed entry.
    pub fn verify(&self, original: &[Vec<Number>]) -> bool {
        let n = self.variables.len();
        if self.original != original || original.iter().any(|r| r.len() != n + 1) {
            return false;
        }
        let mut rows = original.to_vec();
        if self
            .operations
            .iter()
            .any(|op| op.apply(&mut rows).is_err())
            || rows != self.reduced
        {
            return false;
        }
        let mut pivots = vec![];
        let mut contradiction = None;
        for (i, row) in rows.iter().enumerate() {
            if let Some(c) = row[..n].iter().position(|v| !v.is_zero()) {
                if i != pivots.len()
                    || pivots.last().is_some_and(|last| *last >= c)
                    || !row[c].is_one()
                    || rows
                        .iter()
                        .enumerate()
                        .any(|(j, r)| j != i && !r[c].is_zero())
                {
                    return false;
                }
                pivots.push(c);
            } else if !row[n].is_zero() {
                contradiction.get_or_insert(i);
            }
        }
        pivots == self.pivots && contradiction == self.contradiction
    }
    fn family(&self, integral: bool) -> LinearFamily {
        let n = self.variables.len();
        let mut origin = vec![Number::zero(); n];
        for (i, &p) in self.pivots.iter().enumerate() {
            origin[p] = self.reduced[i][n].clone()
        }
        let free: Vec<_> = (0..n).filter(|c| !self.pivots.contains(c)).collect();
        let basis = free
            .iter()
            .map(|&col| {
                let mut direction = vec![Number::zero(); n];
                direction[col] = Number::one();
                for (i, &p) in self.pivots.iter().enumerate() {
                    direction[p] = -&self.reduced[i][col]
                }
                direction
            })
            .collect();
        LinearFamily {
            origin,
            basis,
            free,
            integral,
        }
    }
    fn finish(
        mut self,
        solution: &mut Solution,
        budget: &mut Budget,
        integral: bool,
    ) -> Result<()> {
        self.eliminate(budget)?;
        if !self.verify(&self.original) {
            return Err(invalid("row certificate failed replay"));
        }
        let n = self.variables.len();
        solution.steps.push(format!(
            "{} equation{}, {n} unknown{}, rank {}. Replayed {} row operation{}",
            self.original.len(),
            if self.original.len() == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" },
            self.pivots.len(),
            self.operations.len(),
            if self.operations.len() == 1 { "" } else { "s" }
        ));
        if let Some(row) = self.contradiction {
            solution.status = Status::Empty;
            solution.steps.push(format!(
                "row {} proves 0 = {}",
                row + 1,
                self.reduced[row][n]
            ));
        } else {
            let mut f = self.family(integral);
            if f.free.is_empty() {
                if integral && f.origin.iter().any(|v| !v.is_integer()) {
                    solution.status = Status::Empty;
                    solution
                        .steps
                        .push("the only rational answer violates the integer domain".into());
                } else {
                    let answer = if let Some(name) = &self.vector {
                        [(name.clone(), Atom::Vector(f.origin))].into()
                    } else {
                        self.variables
                            .iter()
                            .cloned()
                            .zip(f.origin.into_iter().map(Atom::Num))
                            .collect()
                    };
                    solution.status = Status::Unique;
                    solution.answers.push(answer);
                    solution.steps.push("each column has a pivot".into());
                }
            } else {
                if integral
                    && f.origin
                        .iter()
                        .chain(f.basis.iter().flatten())
                        .any(|v| !v.is_integer())
                {
                    solution.method = "integer lattice";
                    let Some(lattice) = self.lattice(budget, &mut solution.steps)? else {
                        solution.steps.push(
                            "no integer assignment satisfies the divisibility condition".into(),
                        );
                        solution.status = Status::Empty;
                        solution.linear = Some(self);
                        return Ok(());
                    };
                    f = lattice;
                }
                solution.status = Status::Family;
                solution.steps.push(format!(
                    "{} free {} every solution",
                    f.free.len(),
                    if f.free.len() == 1 {
                        "parameter describes"
                    } else {
                        "parameters describe"
                    }
                ));
                solution.family = Some(Family::Linear(f));
            }
        }
        solution.linear = Some(self);
        Ok(())
    }
}

pub(super) fn matrix(goal: &Expr, out: &mut Solution, budget: &mut Budget) -> Result<bool> {
    if goal.op() != &Op::Eq {
        return Ok(false);
    }
    for (left, right) in [(0, 1), (1, 0)] {
        let product = &goal.args()[left];
        if product.op() != &Op::Dot {
            continue;
        }
        let map = product.args()[0].value();
        if matches!(map, Some(Atom::ComplexMatrix(_)))
            || (matches!(map, Some(Atom::Matrix(_)))
                && matches!(goal.args()[right].value(), Some(Atom::ComplexVector(_))))
        {
            let m = super::ComplexMatrix::read(map.unwrap())?;
            let var = product.args()[1]
                .var()
                .ok_or_else(|| unsupported("complex solving expects M @ ?x"))?;
            let target = goal.args()[right]
                .value()
                .ok_or_else(|| unsupported("expected a closed vector"))?;
            let rhs = super::complex::as_vector(target)?;
            if rhs.len() != m.entries().len() {
                return Err(invalid("complex target length mismatch"));
            }
            let mut rows = m.block()?;
            for (i, v) in rhs.iter().enumerate() {
                rows[i].push(v.re.clone());
                rows[i + rhs.len()].push(v.im.clone());
            }
            let n = m.entries()[0].len();
            let variables = ["re", "im"]
                .into_iter()
                .flat_map(|part| (0..n).map(move |i| format!("{part}({var}[{i}])")))
                .collect();
            let system = Elimination::new(variables, Some(var.into()), rows)?;
            out.steps
                .push("embed complex system as [Re -Im; Im Re] with real coordinates first".into());
            system.finish(out, budget, false)?;
            for answer in &mut out.answers {
                let Some(Atom::Vector(v)) = answer.get(var) else {
                    return Err(invalid("invalid complex certificate"));
                };
                let packed = super::complex::vector(
                    (0..n)
                        .map(|i| super::Complex {
                            re: v[i].clone(),
                            im: v[n + i].clone(),
                        })
                        .collect(),
                );
                answer.insert(var.into(), packed);
            }
            return Ok(true);
        }
        let (Some(Atom::Matrix(m)), Some(Atom::Vector(rhs))) =
            (product.args()[0].value(), goal.args()[right].value())
        else {
            return Err(unsupported(
                "matrix solving requires a closed matrix and target vector",
            ));
        };
        if rhs.len() != m.rows.len() {
            return Err(invalid("right-hand side length does not match the matrix"));
        }
        let input = &product.args()[1];
        let mut system = if let Some(var) = input.var() {
            let rows = m
                .rows
                .iter()
                .zip(rhs)
                .map(|(r, v)| r.iter().chain([v]).cloned().collect())
                .collect();
            let names = (0..m.columns).map(|i| format!("{var}[{i}]")).collect();
            let mut system = Elimination::new(names, Some(var.into()), rows)?;
            system.columns = m.column_keys.clone();
            system
        } else if matches!(input.op(), Op::Vector) && matches!(input.args()[0].op(), Op::List) {
            let coords = input.args()[0].args();
            if coords.len() != m.columns {
                return Err(invalid("input vector length does not match the matrix"));
            }
            // Compose the affine map in the input coordinates with M.
            // One repeated slot contributes to one column, even when it
            // occurs in several entries of the input vector.
            let names = input.variables().into_iter().collect::<Vec<_>>();
            let width = names.len();
            let transform = coords
                .iter()
                .map(|x| affine(x, &names))
                .collect::<Result<Vec<_>>>()?;
            let mut rows = vec![];
            for (row, y) in m.rows.iter().zip(rhs) {
                budget.spend(row.len())?;
                let mut reduced = vec![Number::zero(); width + 1];
                for (scale, coord) in row.iter().zip(&transform) {
                    for (x, k) in reduced.iter_mut().zip(coord) {
                        *x = checked(&*x + scale * k)?;
                    }
                }
                reduced[width] = checked(y - &reduced[width])?;
                rows.push(reduced);
            }
            out.steps.push(format!(
                "expand {input} over [{}] before elimination",
                names.join(", ")
            ));
            Elimination::new(names, None, rows)?
        } else {
            return Err(unsupported(
                "linear solving expects M @ ?w or M @ vec([...])",
            ));
        };
        system.rows = m.row_keys.clone();
        system.finish(out, budget, false)?;
        return Ok(true);
    }
    Ok(false)
}

// Coefficients followed by the constant term. The last coordinate is kept
// throughout lowering, so moving terms across a comparison is exact.
pub(super) fn affine(e: &Expr, variables: &[String]) -> Result<Vec<Number>> {
    let n = variables.len();
    let mut r = vec![Number::zero(); n + 1];
    let left = || affine(&e.args()[0], variables);
    let right = || affine(&e.args()[1], variables);
    let scale = |mut a: Vec<Number>, k: Number| -> Result<_> {
        for x in &mut a {
            *x = checked(&*x * &k)?
        }
        Ok(a)
    };
    match e.op() {
        Op::Value(Atom::Num(x) | Atom::Decimal(x, _)) => r[n] = x.clone(),
        Op::Var(s) => {
            let i = variables
                .iter()
                .position(|x| x == s)
                .ok_or_else(|| unsupported("unexpected variable"))?;
            r[i] = Number::one()
        }
        Op::Neg => return scale(left()?, -Number::one()),
        Op::Pos => return left(),
        Op::Add | Op::Sub => {
            let add = e.op() == &Op::Add;
            for (i, (a, b)) in left()?.into_iter().zip(right()?).enumerate() {
                r[i] = checked(if add { a + b } else { a - b })?
            }
        }
        Op::Mul | Op::Div => {
            let (a, b) = (left()?, right()?);
            if b[..n].iter().all(Zero::is_zero) {
                let k = b[n].clone();
                if e.op() == &Op::Div && k.is_zero() {
                    return Err(undefined("zero denominator in linear constraint"));
                }
                return scale(a, if e.op() == &Op::Mul { k } else { k.recip() });
            }
            if e.op() == &Op::Mul && a[..n].iter().all(Zero::is_zero) {
                return scale(b, a[n].clone());
            }
            return Err(unsupported("nonlinear product or variable denominator"));
        }
        _ => return Err(unsupported("expression is outside the affine fragment")),
    }
    Ok(r)
}

pub(super) fn difference(term: &Expr, vars: &[String]) -> Result<Vec<Number>> {
    affine(
        &Expr::new(Op::Sub, term.args().to_vec(), term.site())?,
        vars,
    )
}

pub(super) fn system(
    vars: Vec<String>,
    terms: &[&Expr],
    out: &mut Solution,
    budget: &mut Budget,
    integral: bool,
) -> Result<()> {
    if vars.len() > 128 || terms.len() > 256 {
        return Err(exhausted("linear system exceeds 256 rows or 128 unknowns"));
    }
    let mut rows = vec![];
    for term in terms {
        if term.op() != &Op::Eq {
            return Err(unsupported(
                "unbounded multivariable inequalities require another solver",
            ));
        }
        let mut row = difference(term, &vars)?;
        row[vars.len()] = -&row[vars.len()];
        rows.push(row);
    }
    Elimination::new(vars, None, rows)?.finish(out, budget, integral)
}

impl std::fmt::Display for LinearFamily {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use std::fmt::Write;
        let f = self;
        let terms = f
            .origin
            .iter()
            .enumerate()
            .map(|(i, base)| {
                let mut s = if base.to_string() == "0" {
                    String::new()
                } else {
                    base.to_string()
                };
                for (j, basis) in f.basis.iter().enumerate() {
                    let coefficient = basis[i].to_string();
                    if coefficient == "0" {
                        continue;
                    }
                    let sign = if coefficient.starts_with('-') {
                        if s.is_empty() { "-" } else { " - " }
                    } else if s.is_empty() {
                        ""
                    } else {
                        " + "
                    };
                    let size = coefficient.trim_start_matches('-');
                    s.push_str(sign);
                    if size != "1" {
                        write!(s, "{size}*").unwrap()
                    }
                    if f.basis.len() == 1 {
                        s.push('t')
                    } else {
                        write!(s, "t{}", j + 1).unwrap()
                    }
                }
                if s.is_empty() {
                    s.push('0')
                }
                s
            })
            .collect::<Vec<_>>();
        write!(out, "[{}]", terms.join(", "))
    }
}

/// Reduce [A | 0], replay its certificate and apply the same elementary
/// operations to I. The caller separately checks both matrix products.
pub(super) fn inverse(a: &[Vec<Number>]) -> Result<Table> {
    let n = a.len();
    if n == 0 || n > 128 {
        return Err(exhausted("inverse requires 1 to 128 rational coordinates"));
    }
    let mut rows = a.to_vec();
    for row in &mut rows {
        row.push(Number::zero());
    }
    let mut e = Elimination::new((0..n).map(|i| i.to_string()).collect(), None, rows)?;
    e.eliminate(&mut Budget {
        left: super::DEFAULT_BUDGET,
    })?;
    if e.pivots.len() != n {
        return Err(undefined("singular matrix has no inverse"));
    }
    if !e.verify(&e.original) {
        return Err(invalid("inverse certificate failed replay"));
    }
    let mut out = vec![vec![Number::zero(); n]; n];
    for (i, row) in out.iter_mut().enumerate() {
        row[i] = Number::one();
    }
    for op in e.operations {
        op.apply(&mut out)?;
    }
    Ok(out)
}
