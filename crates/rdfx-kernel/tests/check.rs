use rdfx_kernel::{
    Atom, Error, MAX_STEPS, MAX_WIDTH, Rule, Step,
    Term::{self, Constant as C, Slot as V},
    Theory,
};

fn atom(relation: u32, terms: &[Term]) -> Atom {
    Atom {
        relation,
        terms: terms.to_vec(),
    }
}
fn apply(rule: u32, inputs: &[u32]) -> Step {
    Step::Apply {
        rule,
        inputs: inputs.to_vec(),
    }
}
fn compose() -> Rule {
    Rule {
        body: vec![atom(0, &[V(0), V(1)]), atom(1, &[V(1), V(2)])],
        head: atom(0, &[V(0), V(2)]),
    }
}

#[test]
fn rigid_slots_are_disjoint_from_names_and_rule_local_variables() {
    let rules = [compose()];
    let k = Theory::new(&rules).unwrap();
    let mut claim = Rule {
        body: vec![
            atom(0, &[V(2), V(0)]),
            atom(1, &[V(0), V(1)]),
            atom(1, &[V(1), V(3)]),
        ],
        head: atom(0, &[V(2), V(3)]),
    };
    let steps = [
        Step::Assume(0),
        Step::Assume(1),
        apply(0, &[0, 1]),
        Step::Assume(2),
        apply(0, &[2, 3]),
    ];
    assert_eq!(
        k.check_rule(&claim, &steps).unwrap()[2],
        atom(0, &[V(2), V(1)])
    );
    assert_eq!(
        k.check(&claim.body, &claim.head, &steps),
        Err(Error::NonGround)
    );
    for wrong in [C(1), V(0), V(4)] {
        claim.body[2].terms[0] = wrong;
        assert_eq!(k.check_rule(&claim, &steps), Err(Error::Mismatch(4)));
    }
}

#[test]
fn exhaustive_composition_accepts_exactly_the_matching_chains() {
    let rules = [compose()];
    let k = Theory::new(&rules).unwrap();
    for mask in 0..256 {
        let b = |i: usize| C((mask >> i) & 1u32);
        let facts = [
            atom(0, &[b(0), b(1)]),
            atom(1, &[b(2), b(3)]),
            atom(1, &[b(4), b(5)]),
        ];
        let steps = [
            Step::Assume(0),
            Step::Assume(1),
            apply(0, &[0, 1]),
            Step::Assume(2),
            apply(0, &[2, 3]),
        ];
        assert_eq!(
            k.check(&facts, &atom(0, &[b(6), b(7)]), &steps).is_ok(),
            b(1) == b(2) && b(3) == b(4) && b(0) == b(6) && b(5) == b(7)
        );
    }
}

#[test]
fn checks_sharing_premise_arity_cycles_and_resource_bounds() {
    let r = Rule {
        body: vec![atom(1, &[V(0)]); 2],
        head: atom(2, &[]),
    };
    let rules = [r];
    let k = Theory::new(&rules).unwrap();
    let f = [atom(1, &[C(0)])];
    let check = |steps: &[Step]| k.check(&f, &atom(2, &[]), steps);
    let a = Step::Assume(0);
    assert!(check(&[a.clone(), apply(0, &[0, 0])]).is_ok());
    assert_eq!(check(&[]), Err(Error::Empty));
    assert_eq!(check(&[Step::Assume(u32::MAX)]), Err(Error::Assumption(0)));
    assert_eq!(check(&[apply(1, &[])]), Err(Error::UnknownRule(0)));
    assert_eq!(check(&[a.clone(), apply(0, &[0])]), Err(Error::Mismatch(1)));
    for n in [1, 2, u32::MAX] {
        assert_eq!(
            check(&[a.clone(), apply(0, &[0, n])]),
            Err(Error::Reference(1))
        );
    }
    assert_eq!(
        check(&[a.clone(), a.clone(), apply(0, &[1, 1])]),
        Err(Error::Unused(0))
    );
    assert_eq!(check(&vec![a; MAX_STEPS + 1]), Err(Error::Limit));
    let bad = Rule {
        body: vec![],
        head: atom(2, &[V(0)]),
    };
    assert!(matches!(Theory::new(&[bad]), Err(Error::FreeVariable)));
    let huge = Rule {
        body: vec![],
        head: atom(0, &[C(1); MAX_WIDTH + 1]),
    };
    assert!(matches!(Theory::new(&[huge]), Err(Error::Limit)));
    let deep = [atom(1, &[C(0); MAX_WIDTH])];
    assert_eq!(
        k.check(&deep, &deep[0], &vec![Step::Assume(0); MAX_STEPS]),
        Err(Error::Limit)
    );
}
