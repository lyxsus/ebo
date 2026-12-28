use ebo_runtime::program::identity::{Identity, IdentityError};

#[test]
fn expression_requires_verified_source_and_preserves_the_format() {
    let source = "3.";
    let wire = ebo_runtime::compiler::compile(source).unwrap();
    let expression =
        |format: &str, src: &str, bytes: &[u8]| Identity::semantic_expression(format, src, bytes);
    let id = expression("ebo-code/1", source, wire.as_bytes()).unwrap();
    assert_eq!(id.contract(), "ebo-code/1");
    assert_ne!(id, Identity::source(wire.as_bytes()));
    assert_eq!(
        expression("ebo-code/2", source, wire.as_bytes()),
        Err(IdentityError::UnsupportedRepresentation)
    );
    assert_eq!(
        expression("ebo-code/1", "4.", wire.as_bytes()),
        Err(IdentityError::InvalidRepresentation)
    );
    assert_eq!(
        expression("ebo-code/1", source, b"{}"),
        Err(IdentityError::InvalidRepresentation)
    );
    assert_ne!(
        id,
        expression("ebo-code/1", source, format!(" {wire}").as_bytes()).unwrap()
    );
}

#[test]
fn exact_representations_and_historical_manifest() {
    let manifest = include_bytes!("../../../integration/identity/package.ebo");
    let pin = "e8776833b86d765917a339f26c021d02728efe36b962ce732f0bc9acc9e436f1";
    assert!(include_str!("../../../integration/identity/package.lock.ebo").contains(pin));
    assert_ne!(Identity::artifact(manifest).hex(), pin);
    assert_eq!(ebo_binary::digest(manifest), pin);
    assert_ne!(Identity::source(b"x"), Identity::artifact(b"x"));
    assert_ne!(Identity::source(b"x"), Identity::source(b"x\n"));
    assert_ne!(Identity::artifact(b"x"), Identity::artifact(b"y"));
    assert_ne!(
        Identity::source(br#"{"a":1,"b":2}"#),
        Identity::source(br#"{"b":2,"a":1}"#)
    );
    assert_eq!(
        Identity::graph("graph/1", b"g"),
        Err(IdentityError::UnsupportedCanonicalization)
    );
}

#[test]
fn reviewed_content_and_field_boundaries_survive_composition() {
    let skill = Identity::skill("ab", "c", b"rules").unwrap();
    assert_eq!(skill, Identity::skill("ab", "c", b"rules").unwrap());
    assert_ne!(skill, Identity::skill("a", "bc", b"rules").unwrap());
    assert_ne!(skill, Identity::skill("ab", "cr", b"ules").unwrap());
    assert_eq!(
        Identity::skill("ab", "c", b""),
        Err(IdentityError::EmptyField)
    );
    let changed = Identity::skill("ab", "c", b"other").unwrap();
    assert_ne!(skill, changed);
    let artifact = Identity::skill_artifact(&skill, b"A").unwrap();
    let grant = Identity::grant("issuer", "run", "7", &artifact).unwrap();
    for other in [
        Identity::skill_artifact(&changed, b"A").unwrap(),
        Identity::skill_artifact(&skill, b"B").unwrap(),
    ] {
        assert_ne!(artifact, other);
        assert_ne!(
            grant,
            Identity::grant("issuer", "run", "7", &other).unwrap()
        );
    }
    for (issuer, scope, revision) in [
        ("other", "run", "7"),
        ("issuer", "read", "7"),
        ("issuer", "run", "8"),
        ("issuerr", "un", "7"),
    ] {
        assert_ne!(
            grant,
            Identity::grant(issuer, scope, revision, &artifact).unwrap()
        );
    }
}

#[test]
fn constructors_reject_role_substitution() {
    let artifact = Identity::artifact(b"x");
    let grant = Identity::grant("issuer", "run", "1", &artifact).unwrap();
    for wrong in [Identity::source(b"x"), Identity::receipt(b"x", &[]), grant] {
        assert_eq!(
            Identity::skill_artifact(&wrong, b"x"),
            Err(IdentityError::WrongRole)
        );
        assert_eq!(
            Identity::grant("issuer", "run", "1", &wrong),
            Err(IdentityError::WrongRole)
        );
    }
    assert_eq!(
        Identity::skill_artifact(&artifact, b"x"),
        Err(IdentityError::WrongRole)
    );
    let skill = Identity::skill("family", "1", b"rules").unwrap();
    assert_eq!(
        Identity::grant("issuer", "run", "1", &skill),
        Err(IdentityError::WrongRole)
    );
}

#[test]
fn fixed_vectors_and_ordered_dependencies() {
    let skill = Identity::skill("ab", "c", b"rules").unwrap();
    let artifact = Identity::skill_artifact(&skill, b"A").unwrap();
    let grant = Identity::grant("issuer", "run", "7", &artifact).unwrap();
    let mut deps = [artifact, grant];
    let receipt = Identity::receipt(b"invoke", &deps);
    assert_eq!(
        skill.hex(),
        "251ab67fea6258221b501479f1d762dd45481ad74264182a1b0bba0c5e20914b"
    );
    assert_eq!(
        deps[0].hex(),
        "2f464bd88d7b684dd31d593b8518d104541dbae9df36dcffcf64ec9f460e2fed"
    );
    assert_eq!(
        deps[1].hex(),
        "e8f89c454643c438b2b96b1e44e526e3128264cb43a2d7b2a60f63787d80a1dc"
    );
    assert_eq!(
        receipt.hex(),
        "37f53d9028099aed8835938f0baaeec740484fb2836146d13a08c4200e5f7e75"
    );
    assert_eq!(receipt.digest().len(), 32);
    assert_ne!(receipt, Identity::receipt(b"other", &deps));
    assert_ne!(receipt, Identity::receipt(b"invoke", &deps[..1]));
    deps.reverse();
    assert_ne!(receipt, Identity::receipt(b"invoke", &deps));
}
