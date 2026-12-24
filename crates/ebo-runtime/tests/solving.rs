use ebo_modules::{Problem, Program, Source};
use ebo_runtime::{
    exact::{Atom, Domain, Failure, Family, Number, RowOp, Solution, Status, Verdict},
    program::{Engine, Report, Value},
};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected read of {path}")
}
fn entry(src: &str) -> Program {
    Program::link(Source::new("math.ebo", src.to_owned()), deny).unwrap()
}
fn run(src: &str) -> Report {
    Engine::new(&entry(src), &mut deny).run(None).unwrap()
}
fn failure(src: &str) -> Problem {
    Engine::new(&entry(src), &mut deny)
        .run(None)
        .err()
        .expect("expected a diagnostic")
}
fn get<'a>(r: &'a Report, name: &str) -> &'a Value {
    &r.values
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .1
}
fn solution<'a>(r: &'a Report, name: &str) -> &'a Solution {
    let Value::Solution(s) = get(r, name) else {
        panic!("expected a solution for {name}")
    };
    for a in &s.answers {
        assert!(s.verify(a).unwrap());
    }
    s
}
fn num(i: i64) -> Number {
    Number::from_integer(i.into())
}
fn vals(s: &Solution, slot: &str) -> Vec<String> {
    s.answers.iter().map(|a| a[slot].to_string()).collect()
}

#[test]
fn sharing_is_observation_local_and_survives_partial_application() {
    let p = entry(
        r#"
        score(x)=x*x.
        total=score(?x)+score(?x)+?y.
        partial=reduce(total,x:3).
        answer=reduce(partial,y:4).
        other=reduce(total,x:5,y:0).
    "#,
    );
    let mut read = deny;
    let mut e = Engine::new(&p, &mut read);
    let r = e.run_checked(Some("answer")).unwrap();
    assert!(matches!(get(&r, "answer"), Value::Integer(22)));
    assert_eq!(r.reductions.len(), 2);
    let a = &r.reductions[0];
    assert_eq!(a.result.to_string(), "18 + ?y");
    let products: Vec<_> = a.steps.iter().filter(|s| s.operation == "*").collect();
    assert_eq!(products.len(), 1);
    assert_eq!(products[0].reused, 1);
    assert_eq!(products[0].value, "9");
    assert!(products[0].site.starts_with("math.ebo:2:"));
    assert!(r.reductions[1].steps.iter().all(|s| s.operation != "*"));
    for reduction in &r.reductions {
        assert_eq!(
            reduction.steps[reduction.root].value,
            reduction.result.to_string()
        );
        for step in &reduction.steps {
            assert!(step.inputs.iter().all(|id| *id < step.id));
        }
    }
    let other = e.run(Some("other")).unwrap();
    assert_eq!(other.reductions.len(), 1);
    assert!(matches!(get(&other, "other"), Value::Integer(50)));
    // An unrelated selection neither loses nor contaminates cached evidence.
    assert_eq!(e.run(Some("answer")).unwrap().reductions.len(), 2);
}

#[test]
fn equal_inputs_do_not_alias_independent_logical_slots() {
    let r = run("a=reduce(?x*?x+?y*?y,x:3,y:3). b=reduce(2*3+4).");
    assert_eq!(
        r.reductions[0]
            .steps
            .iter()
            .filter(|s| s.operation == "*")
            .count(),
        2
    );
    assert_eq!(r.reductions[1].input.to_string(), "2 * 3 + 4");
    assert!(matches!(get(&r, "b"), Value::Integer(10)));
    assert_eq!(failure("reduce(?x,z:1).").code, "K001");
    assert_eq!(failure("reduce(?x,x:2,x:3).").code, "R003");
}

#[test]
fn only_selected_branches_demand_guards_and_host_reads() {
    let r = run(r#"
        a=if(false, load("forbidden.ttl"), 7).
        b=if(?p,1/?x,?y).
        half=reduce(b,x:0,y:5).
        c=reduce(half,p:false).
        d=reduce(if(?p,load("forbidden.ttl"),4),p:false).
        e=reduce(?p & (1/0==0),p:false).
        f=reduce(?p | (1/0==0),p:true).
        g=reduce(?p implies (1/0==0),p:false).
    "#);
    for (key, expected) in [("a", 7), ("c", 5), ("d", 4)] {
        assert!(matches!(get(&r,key),Value::Integer(n) if *n==expected));
    }
    let Value::Residual(b) = get(&r, "half") else {
        panic!()
    };
    assert_eq!(b.variables().into_iter().collect::<Vec<_>>(), ["?p"]);
    assert_eq!(b.obligations(), ["(?p) implies 0 != 0"]);
    assert!(matches!(get(&r, "e"), Value::Bool(false)));
    for key in ["f", "g"] {
        assert!(matches!(get(&r, key), Value::Bool(true)));
    }
    assert_eq!(failure("reduce(if(?p,1/0,4),p:true).").code, "K002");
    assert_eq!(
        failure(r#"reduce(if(?p,load("forbidden.ttl"),4),p:true)."#).code,
        "K003"
    );
}

#[test]
fn annotations_guard_delayed_arguments_even_when_unused_or_conditional() {
    for body in ["2", "if(p,x,2)"] {
        let src = format!("f(x:Int,p)={body}. t=f(?x,?p).");
        let r = run(&src);
        let Value::Residual(t) = get(&r, "t") else {
            panic!()
        };
        assert!(t.obligations().contains(&"?x in Int".to_string()));
        let source = if body == "2" {
            "reduce(t,x:1/2)."
        } else {
            "reduce(t,x:1/2,p:false)."
        };
        assert_eq!(failure(&format!("{src}{source}")).code, "K005");
    }
    let r = run("square(x:Int):Int=x*x. roots=solve(square(?x)==9).");
    let s = solution(&r, "roots");
    assert_eq!(s.status, Status::Finite);
    assert_eq!(vals(s, "?x"), ["-3", "3"]);
    assert!(s.steps.iter().any(|line| line.contains("?x in Int")));
    assert!(
        s.verify(&[("?x".into(), Atom::Num(num(4)))].into())
            .is_ok_and(|v| !v)
    );
    assert!(!s.verify(&Default::default()).unwrap());
}

#[test]
fn arbitrary_precision_and_signed_observations_are_distinct() {
    let r = run(
        "large=2^80/3. exact=(1/3+2/3==1). same=(-0.0==0.0). opposite=signbit(-0.0)!=signbit(0.0).",
    );
    let Value::Exact(a) = get(&r, "large") else {
        panic!()
    };
    assert_eq!(a.to_string(), "1208925819614629174706176/3");
    for k in ["exact", "same", "opposite"] {
        assert!(matches!(get(&r, k), Value::Bool(true)));
    }
    for (src, code) in [
        ("x=1/0.", "K002"),
        ("x=0^0.", "K002"),
        ("x=2^16384.", "K004"),
        ("x=2^(1/2).", "K003"),
    ] {
        assert_eq!(failure(src).code, code, "{src}");
    }
}

#[test]
fn only_checked_nonvacuous_claims_can_authorize_a_directed_rewrite() {
    let src = r#"
        ratio(x)=x/x.
        guarded=forall(Rational,x=>(x!=0) implies (ratio(x)==1)).
        unsafe=forall(Rational,x=>ratio(x)==1).
        vacuous=forall(Int,x=>(x>1 & x<2) implies (x+2==x)).
        different=forall(Int,x=>x*x==x).
        safe=orient(prove(guarded),forward).
        t=simplify(?n/?n,safe).
        ok=reduce(t,n:5).
    "#;
    let r = run(src);
    for (name, verdict) in [
        ("guarded", Verdict::Proven),
        ("unsafe", Verdict::Refuted),
        ("vacuous", Verdict::Inconsistent),
        ("different", Verdict::Refuted),
    ] {
        let Value::Claim(c) = get(&r, name) else {
            panic!()
        };
        assert_eq!(c.verdict, verdict);
        if name == "unsafe" {
            assert_eq!(c.counterexample, Some(num(0)));
            // Diagnostic fields are not a proof token.
            let mut forged = (**c).clone();
            forged.verdict = Verdict::Proven;
            assert_eq!(forged.prove().unwrap_err().failure, Failure::Obligation);
        }
    }
    let Value::Residual(t) = get(&r, "t") else {
        panic!()
    };
    assert_eq!(t.obligations(), ["?n != 0", "?n in Rational"]);
    assert!(matches!(get(&r, "ok"), Value::Integer(1)));
    for extra in [
        "prove(unsafe).",
        "prove(vacuous).",
        "orient(prove(guarded),backward).",
        "simplify(?n/?k,safe).",
        "reduce(t,n:0).",
        "reduce(t,n:true).",
    ] {
        assert_eq!(failure(&format!("{src}{extra}")).code, "K005", "{extra}");
    }
    assert_eq!(
        failure(":: = <urn:x:>. claim: Law { status proved }. prove(claim).").code,
        "K005"
    );
    assert_eq!(failure("x=forall([0,1],i=>i*i==i). prove(x).").code, "K005");
}

#[test]
fn checked_division_retains_all_cancelled_denominators() {
    let r = run(r#"
        a=forall(Rational,x=>(x!=1) implies ((x*x-1)/(x-1)==x+1)).
        b=forall(Rational,x=>((x*x-1)/(x-1)==x+1)).
        c=forall(Rational,x=>(x!=0) implies ((1/x)/(1/x)==1)).
        d=forall(Rational,x=>((1/x)/(1/x)==1)).
        e=solve((?x in Rational)&(?x!=0)&(?x/?x==1)).
        f=solve((?x/?x==1)&(?x!=0)).
    "#);
    for (k, wanted) in [
        ("a", None),
        ("b", Some(num(1))),
        ("c", None),
        ("d", Some(num(0))),
    ] {
        let Value::Claim(c) = get(&r, k) else {
            panic!()
        };
        assert_eq!(
            c.verdict,
            if wanted.is_some() {
                Verdict::Refuted
            } else {
                Verdict::Proven
            },
            "{k}: {:?}",
            c.steps
        );
        assert_eq!(c.counterexample, wanted);
    }
    let Some(Family::Interval { interval, .. }) = &solution(&r, "e").family else {
        panic!()
    };
    assert!(interval.excluded.contains(&num(0)));
    assert_eq!(solution(&r, "f").status, Status::Unsupported);
}

#[test]
fn directed_rules_are_single_steps_and_do_not_escape_their_numeric_domain() {
    let rule = "law=forall(Int,x=>x+0==x). fwd=orient(prove(law),forward). rev=orient(prove(law),backward).";
    let r = run(&format!("{rule} a=simplify(6+0,fwd). b=simplify(?n,rev)."));
    assert!(matches!(get(&r, "a"), Value::Integer(6)));
    let Value::Residual(b) = get(&r, "b") else {
        panic!()
    };
    assert_eq!(b.to_string(), "?n + 0");
    assert_eq!(b.obligations(), ["?n in Int"]);
    assert_eq!(
        failure(&format!("{rule} simplify(-0.0+0,fwd).")).code,
        "K005"
    );
}

#[test]
fn complete_search_and_first_witness_make_different_promises() {
    let r = run(r#"
        g=(?x in [1,2,2,3])&(?y in 1..3)&(?x*?y==6).
        all=solve(g).
        one=witness(g).
        early=witness(g,budget:2).
        small=solve(g,budget:8).
        retry=solve(small,budget:9).
        flags=solve((?p in Bool)&(?q in Bool)&(?p!=?q)).
        impossible=solve((?x in 3..1)&(?x==1)).
        none=solve(false).
        unit=solve(true).
    "#);
    let all = solution(&r, "all");
    assert_eq!(all.status, Status::Finite);
    assert_eq!(all.spent, 9);
    assert_eq!(vals(all, "?x"), ["2", "3"]);
    assert_eq!(vals(all, "?y"), ["3", "2"]);
    assert_eq!(solution(&r, "retry").answers, all.answers);
    let one = solution(&r, "one");
    assert_eq!(one.status, Status::Witness);
    assert!(!one.status.complete());
    assert_eq!(one.answers, all.answers[..1]);
    for name in ["early", "small"] {
        let s = solution(&r, name);
        assert_eq!(s.status, Status::Exhausted);
        assert!(s.answers.is_empty());
        assert!(s.obstruction().is_some());
    }
    assert_eq!(solution(&r, "flags").answers.len(), 2);
    for name in ["impossible", "none"] {
        assert_eq!(solution(&r, name).status, Status::Empty);
    }
    assert_eq!(solution(&r, "unit").answers, [Default::default()]);
}

#[test]
fn incomplete_or_undefined_search_is_never_evidence_of_emptiness() {
    let p = entry(
        r#"
        cube=solve((?x in Int)&(?x^3==8)).
        rational=solve((?x in Rational)&(?x^2==2)).
        algebraic=solve((?x in Real)&(?x^2==2)).
        bad=solve((?x in -1..1)&(1/?x==-1)).
        guarded=solve((?x in -1..1)&(?x!=0)&(1/?x==-1)).
        zero=solve((?x in Int)&(?x>=0),budget:0).
        mixed=solve((?x in 1..2)&(?x==?y)).
        short=solve((?x in Int)&(?x>=0)&(?x<4)&(?x^3==8)).
        resumed=reduce(cube,x:2).
    "#,
    );
    let mut read = deny;
    let mut engine = Engine::new(&p, &mut read);
    let r = engine.run(None).unwrap();
    for (k, status, code) in [
        ("cube", Status::Unsupported, "K003"),
        ("algebraic", Status::Unsupported, "K003"),
        ("bad", Status::Undefined, "K002"),
        ("zero", Status::Exhausted, "K004"),
        ("mixed", Status::Unsupported, "K003"),
    ] {
        let s = solution(&r, k);
        assert_eq!(s.status, status);
        assert!(s.answers.is_empty() && s.family.is_none());
        assert!(!s.goal.variables().is_empty());
        assert_eq!(s.obstruction().unwrap().code(), code);
        assert_eq!(engine.run_checked(Some(k)).err().unwrap().code, code);
    }
    assert_eq!(solution(&r, "rational").status, Status::Empty);
    assert_eq!(vals(solution(&r, "guarded"), "?x"), ["-1"]);
    assert_eq!(vals(solution(&r, "short"), "?x"), ["2"]);
    assert!(matches!(get(&r, "resumed"), Value::Bool(true)));
    assert!(engine.run_checked(Some("short")).is_ok());
}

#[test]
fn open_integer_and_rational_bounds_have_different_endpoints() {
    let r = run(r#"
        ints=solve((?x in Int)&(-2*?x<5)&(?x!= -2)&(?x<3/2)&(?x!=0)).
        rats=solve((?x in Rational)&(-2*?x<=5)&(?x!= -5/2)&(?x<=3/2)&(?x!=0)).
        never=solve((?x in Int)&(?x>0)&(?x<1)).
        any=witness((?x in Rational)&(?x>0)&(?x<1)&(?x!=1/2)).
        all=solve((?n in Int)&(?n>=3)).
        sole=solve((?n in Int)&(?n>=3)&(?n<5)&(?n!=3)).
    "#);
    let Some(Family::Interval { interval: i, .. }) = &solution(&r, "ints").family else {
        panic!()
    };
    assert_eq!(i.domain, Domain::Int);
    assert_eq!(i.lower, Some((num(-1), true)));
    assert_eq!(i.upper, Some((num(1), true)));
    assert_eq!(i.excluded, [num(0)].into());
    let Some(Family::Interval { interval: q, .. }) = &solution(&r, "rats").family else {
        panic!()
    };
    assert_eq!(q.domain, Domain::Rational);
    assert_eq!(q.lower, Some((num(-5) / num(2), false)));
    assert_eq!(q.upper, Some((num(3) / num(2), true)));
    assert_eq!(q.excluded, [num(0)].into());
    assert_eq!(solution(&r, "never").status, Status::Empty);
    assert_eq!(solution(&r, "any").status, Status::Witness);
    let Some(Family::Interval { interval: i, .. }) = &solution(&r, "all").family else {
        panic!()
    };
    assert_eq!(i.upper, None);
    assert_eq!(vals(solution(&r, "sole"), "?n"), ["4"]);
}

#[test]
fn every_coordinate_and_certificate_is_replayed_on_the_original_matrix() {
    let r = run(r#"
        a=matrix([[0,2],[3,1],[3,1]]).
        unique=solve((a @ ?w)==vec([4,5,5])).
        family=solve(vec([5,5])==(dropRows(a,1) @ ?w)).
        impossible=solve((a @ ?w)==vec([4,5,6])).
        example=witness(vec([5,5])==(dropRows(a,1) @ ?w)).
    "#);
    let s = solution(&r, "unique");
    assert_eq!(vals(s, "?w"), ["vec([1, 2])"]);
    let cert = s.linear.as_ref().unwrap();
    assert!(cert.verify(&cert.original));
    assert!(
        cert.operations
            .iter()
            .any(|op| matches!(op, RowOp::Swap(..)))
    );
    let mut bad = cert.clone();
    bad.operations.push(RowOp::Scale(0, num(0)));
    assert!(!bad.verify(&cert.original));
    let mut bad = cert.clone();
    bad.pivots.clear();
    assert!(!bad.verify(&cert.original));
    let mut bad = cert.original.clone();
    bad[0][0] = num(1);
    assert!(!cert.verify(&bad));
    let fs = solution(&r, "family");
    let Some(Family::Linear(f)) = &fs.family else {
        panic!()
    };
    assert_eq!(f.free, [1]);
    for t in -5..=5 {
        let point = f
            .origin
            .iter()
            .zip(&f.basis[0])
            .map(|(x, d)| x + d * num(t))
            .collect();
        assert!(
            fs.verify(&[("?w".into(), Atom::Vector(point))].into())
                .unwrap()
        );
    }
    let empty = solution(&r, "impossible");
    assert_eq!(empty.status, Status::Empty);
    let proof = empty.linear.as_ref().unwrap();
    assert!(proof.verify(&proof.original));
    assert_eq!(proof.contradiction, Some(2));
    assert_eq!(solution(&r, "example").status, Status::Witness);
}

#[test]
fn integer_parameters_cover_all_and_only_the_lattice() {
    let r = run(r#"
        impossible=solve((?x in Int)&(?y in Int)&(2*?x+2*?y==1)).
        lattice=solve((?x in Int)&(?y in Int)&(?z in Int)&(2*?x+3*?y+5*?z==11)&(3*?y+5*?z==1)).
        half=solve((?x in Int)&(?y in Int)&(?x/2+?y/3==1/6)).
        grid=solve((?x in Int)&(?y in Int)&(?x>0)&(?x<=3)&(?y>=0)&(?y<4)&(?x*?y==6)).
    "#);
    let none = solution(&r, "impossible");
    assert_eq!(none.status, Status::Empty);
    assert!(none.steps.iter().any(|s| s.contains("remainder 1")));
    for (key, step) in [("lattice", vec![0, 5, 3]), ("half", vec![2, 3])] {
        let s = solution(&r, key);
        let Some(Family::Linear(f)) = &s.family else {
            panic!("{:?}", s.steps)
        };
        assert!(f.integral);
        assert_eq!(f.basis.len(), 1);
        let m = s.linear.as_ref().unwrap();
        for (expected, delta) in step.into_iter().zip(&f.basis[0]) {
            assert!(*delta == num(expected) || *delta == num(-expected));
        }
        for t in -7..=7 {
            let assignment = m
                .variables
                .iter()
                .enumerate()
                .map(|(j, name)| {
                    (
                        name.clone(),
                        Atom::Num(&f.origin[j] + num(t) * &f.basis[0][j]),
                    )
                })
                .collect();
            assert!(s.verify(&assignment).unwrap());
        }
    }
    assert_eq!(vals(solution(&r, "grid"), "?x"), ["2", "3"]);
}

#[test]
fn domain_is_part_of_the_solver_request_and_answer_replay() {
    let r = run(r#"
        half(t)=solve((?x in t)&(2*?x==1)).
        i=half(Int).
        q=half(Rational).
        f=half(GF(5)).
        square(t)=solve((?z in t)&(?z^2== -1)).
        real=square(Real).
        complex=square(Complex).
        incompatible=solve((?x in GF(3))&(?y in GF(5))&(?x==?y)).
    "#);
    assert_eq!(solution(&r, "i").status, Status::Empty);
    assert_eq!(vals(solution(&r, "q"), "?x"), ["1/2"]);
    assert_eq!(vals(solution(&r, "f"), "?x"), ["3"]);
    assert_eq!(solution(&r, "real").status, Status::Empty);
    assert_eq!(vals(solution(&r, "complex"), "?z"), ["-i", "i"]);
    assert_eq!(solution(&r, "incompatible").status, Status::Unsupported);
    assert_eq!(failure("f=GF(6).").code, "K001");
}

#[test]
fn positive_pattern_closure_has_seeded_proofs_and_a_fixed_point_can_be_larger() {
    let r = run(r#"
        :: = <urn:r:>.
        g = graph { a road b. b road c. c road b. d road d. a rail d. }.
        edges=pattern(?from,?to) { ?from road ?to. }.
        step(nodes)=union(singleton(a),successors(g,nodes,edges)).
        leastSet=fixpoint(step).
        also=fixpoint(n=>union(singleton(a),successors(g,n,road))).
        fixed=solve(step(?s)==?s).
    "#);
    let Value::Fixed(f) = get(&r, "leastSet") else {
        panic!()
    };
    let Value::Fixed(also) = get(&r, "also") else {
        panic!()
    };
    assert_eq!(f.values, also.values);
    assert_eq!(
        f.values.iter().map(|t| t.text()).collect::<Vec<_>>(),
        ["urn:r:a", "urn:r:b", "urn:r:c"]
    );
    assert_eq!(f.rounds.len(), 3);
    for (i, round) in f.rounds.iter().enumerate() {
        assert_eq!(round.added.len(), 1);
        let path = round.supports.values().next().unwrap();
        if i == 0 {
            assert!(path.is_empty());
            continue;
        }
        assert_eq!(path.len(), 1);
        assert!(f.rounds[i - 1].added.contains(&path[0].from));
        assert!(round.added.contains(&path[0].to));
        assert!(!path[0].evidence.is_empty());
    }
    let all = solution(&r, "fixed");
    assert_eq!(all.answers.len(), 2);
    assert_eq!(all.answers[0]["?s"], Atom::Set(f.values.clone()));
    assert!(matches!(&all.answers[1]["?s"],Atom::Set(s) if s.len()==4));
}

#[test]
fn feedback_requires_a_positive_body_and_stabilization() {
    let head =
        ":: = <urn:r:>. g=graph { a next b. }. step(n)=union(singleton(a),successors(g,n,next)). ";
    assert_eq!(
        failure(&format!("{head} fixpoint(step,budget:2).")).code,
        "K004"
    );
    assert_eq!(
        failure(&format!(
            "{head} fixpoint(s=>if(s==singleton(a),singleton(b),singleton(a)))."
        ))
        .code,
        "K003"
    );
    let r = run(&format!("{head} open=solve(?s==union(?s,singleton(a)))."));
    assert_eq!(solution(&r, "open").status, Status::Unsupported);
}

#[test]
fn constraint_ports_specialize_both_ways_and_substitution_is_simultaneous() {
    let r = run(r#"
        Square=pattern(?x:Int,?y:Int) { ?y==?x*?x. }.
        forward=solve(Square & (?x==3)).
        backward=solve(Square & (?y==9)).
        filtered=solve(Square & (?y==9) & (?x>0)).
        inverse=solve(reduce(Square,y:9)).
        swap=substitute(?x-?y,x:?y,y:?x).
        difference=reduce(swap,x:2,y:5).
        shifted=substitute(?y==?x*?x,x:?t+1,y:9).
        roots=solve(shifted).
        section=solve((?x==2)&(?y>=?x)).
        example=witness((?x==2)&(?y>=?x)).
        open=solve(Square).
    "#);
    let f = solution(&r, "forward");
    assert_eq!(vals(f, "?x"), ["3"]);
    assert_eq!(vals(f, "?y"), ["9"]);
    let b = solution(&r, "backward");
    assert_eq!(vals(b, "?x"), ["-3", "3"]);
    assert_eq!(vals(b, "?y"), ["9", "9"]);
    assert_eq!(vals(solution(&r, "inverse"), "?x"), vals(b, "?x"));
    assert_eq!(solution(&r, "filtered").answers, f.answers);
    assert!(matches!(get(&r, "difference"), Value::Integer(3)));
    assert_eq!(vals(solution(&r, "roots"), "?t"), ["-4", "2"]);
    assert_eq!(solution(&r, "section").fixed["?x"], Atom::Num(num(2)));
    assert_eq!(solution(&r, "example").status, Status::Witness);
    assert_eq!(solution(&r, "open").status, Status::Unsupported);
    assert_eq!(failure("c=pattern(?x){?x==?y.}.").code, "K003");
    assert_eq!(failure("c=pattern(?x,?y){?x==1.}.").code, "R005");
    assert_eq!(failure("c=substitute(?x,y:3).").code, "K001");
}

#[test]
fn declared_false_assumptions_and_numeric_zero_preserve_obligations() {
    let r = run(r#"
        c=forall(Int,x=>false implies (x==0)).
        z=solve(1/0==1).
        d=0.1+0.2==0.3.
        negative=signbit(-0.0*3).
        positive=signbit(-0.0+0).
        why(3*3+2).
    "#);
    let Value::Claim(c) = get(&r, "c") else {
        panic!()
    };
    assert_eq!(c.verdict, Verdict::Inconsistent);
    assert!(c.prove().is_err());
    assert_eq!(solution(&r, "z").status, Status::Undefined);
    assert!(matches!(get(&r, "d"), Value::Bool(true)));
    assert!(matches!(get(&r, "negative"), Value::Bool(true)));
    assert!(matches!(get(&r, "positive"), Value::Bool(false)));
    let Value::Calculation {
        subject,
        reductions,
    } = &r.observations[0]
    else {
        panic!()
    };
    assert!(matches!(**subject, Value::Integer(11)));
    assert_eq!(reductions.len(), 1);
    assert_eq!(reductions[0].steps[1].value, "9");
}

#[test]
fn nested_reductions_never_run_before_selection() {
    let r = run(r#"
        a=reduce(if(?p,reduce(1/0),9),p:false).
        b=reduce(if(?p,reduce(2*3),4),p:false).
        c=reduce(if(?p,reduce(?x*2,x:3),0),p:true).
        d=reduce(if(?p,solve(?x in 1..4,budget:2),7),p:false).
    "#);
    assert_eq!(r.reductions.len(), 4);
    for (i, (key, value)) in [("a", 9), ("b", 4), ("c", 6), ("d", 7)]
        .into_iter()
        .enumerate()
    {
        assert!(matches!(get(&r,key),Value::Integer(n) if *n==value));
        let work = r.reductions[i]
            .steps
            .iter()
            .filter(|s| s.operation == "*" || s.operation == "/")
            .count();
        assert_eq!(work, usize::from(key == "c"));
    }
    assert_eq!(failure("reduce(if(?p,reduce(1/0),9),p:true).").code, "K002");
}

#[test]
fn partial_lists_and_affine_vector_coordinates_share_the_exact_solver() {
    let r = run(r#"
        M=matrix([[1,2],[3,4]]).
        y=M @ vec([?x,?y/2]).
        p=reduce(y,y:4).
        answer=reduce(p,x:1).
        back=solve(p==vec([5,11])).
        both=solve(y==vec([5,11])).
        shared=solve((M @ vec([?v,?v+1]))==vec([5,11])).
        list=reduce([?x+?y,if(?p,?x,?y)],x:4).
        closed=reduce(list,y:2,p:true).
        picked=reduce(at([?a,?b],?i),a:3,b:4,i:1).
    "#);
    assert!(
        matches!(get(&r,"answer"),Value::Exact(atom) if matches!(&**atom, Atom::Vector(v) if *v==[num(5),num(11)]))
    );
    assert!(
        matches!(get(&r,"closed"),Value::List(v) if matches!(&v[..],[Value::Integer(6),Value::Integer(4)]))
    );
    assert!(matches!(get(&r, "picked"), Value::Integer(4)));
    assert_eq!(vals(solution(&r, "back"), "?x"), ["1"]);
    assert_eq!(vals(solution(&r, "both"), "?x"), ["1"]);
    assert_eq!(vals(solution(&r, "both"), "?y"), ["4"]);
    assert_eq!(vals(solution(&r, "shared"), "?v"), ["1"]);
}
