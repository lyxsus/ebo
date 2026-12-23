//! Closed rule table. Variables are local to a rule. Heads contain only
//! constants or variables bound in its body. A missing head means a clash.
use super::{Graph, Regime};
use crate::graph::Id;
use oxrdf::{NamedNode, vocab::rdfs};
use std::sync::Arc;

#[derive(Copy, Clone, Debug)]
pub(crate) enum Slot {
    Var(usize),
    Fixed(Id),
}
pub(crate) type Atom = [Slot; 3];

pub(crate) struct Rule {
    pub name: &'static str,
    pub body: Vec<Atom>,
    pub head: Option<Atom>,
}

pub const OWL: &str = "http://www.w3.org/2002/07/owl#";

pub(crate) fn table(g: &mut Graph, profile: Regime) -> Vec<Rule> {
    use Slot::{Fixed as k, Var as v};
    let [x, y, z, p, q, c] = [v(0), v(1), v(2), v(3), v(4), v(5)];
    let ty = k(g.rdf_type);
    let sub = k(g.subclass);
    let mut rules = Vec::new();
    macro_rules! rule {
        ($name:literal, $($body:expr),+ => $head:expr) => {
            rules.push(Rule{name:$name,body:vec![$($body),+],head:Some($head)})
        }
    }
    macro_rules! clash {
        ($name:literal, $($body:expr),+) => {
            rules.push(Rule{name:$name,body:vec![$($body),+],head:None})
        }
    }
    rule!("rdfs9",[x,ty,y],[y,sub,z] => [x,ty,z]);
    if profile == Regime::Subclass {
        return rules;
    }
    let terms = Arc::make_mut(&mut g.terms);
    let dom = k(terms.intern(rdfs::DOMAIN.into_owned()));
    let range = k(terms.intern(rdfs::RANGE.into_owned()));
    let sp = k(terms.intern(rdfs::SUB_PROPERTY_OF.into_owned()));
    rule!("rdfs2",[p,dom,c],[x,p,y] => [x,ty,c]);
    rule!("rdfs3",[p,range,c],[x,p,y] => [y,ty,c]);
    rule!("rdfs5",[x,sp,y],[y,sp,z] => [x,sp,z]);
    rule!("rdfs7",[p,sp,q],[x,p,y] => [x,q,y]);
    rule!("rdfs11",[x,sub,y],[y,sub,z] => [x,sub,z]);
    if profile == Regime::Rdfs {
        return rules;
    }

    let mut owl = |local: &str| k(terms.intern(NamedNode::new_unchecked(format!("{OWL}{local}"))));
    let eq = owl("sameAs");
    let ec = owl("equivalentClass");
    let ep = owl("equivalentProperty");
    let inv = owl("inverseOf");
    let on = owl("onProperty");
    let some = owl("someValuesFrom");
    let has = owl("hasValue");
    let thing = owl("Thing");
    rule!("eq-ref",[x,p,y] => [x,eq,x]);
    rule!("eq-ref",[x,p,y] => [p,eq,p]);
    rule!("eq-ref",[x,p,y] => [y,eq,y]);
    rule!("eq-sym",[x,eq,y] => [y,eq,x]);
    rule!("eq-trans",[x,eq,y],[y,eq,z] => [x,eq,z]);
    rule!("eq-rep-s",[x,eq,z],[x,p,y] => [z,p,y]);
    rule!("eq-rep-p",[p,eq,q],[x,p,y] => [x,q,y]);
    rule!("eq-rep-o",[y,eq,z],[x,p,y] => [x,p,z]);
    rule!("scm-eqc1",[x,ec,y] => [x,sub,y]);
    rule!("scm-eqc1",[x,ec,y] => [y,sub,x]);
    rule!("scm-eqc2",[x,sub,y],[y,sub,x] => [x,ec,y]);
    rule!("scm-eqp1",[x,ep,y] => [x,sp,y]);
    rule!("scm-eqp1",[x,ep,y] => [y,sp,x]);
    rule!("scm-eqp2",[x,sp,y],[y,sp,x] => [x,ep,y]);
    rule!("scm-dom1",[p,dom,x],[x,sub,y] => [p,dom,y]);
    rule!("scm-dom2",[p,sp,q],[q,dom,c] => [p,dom,c]);
    rule!("scm-rng1",[p,range,x],[x,sub,y] => [p,range,y]);
    rule!("scm-rng2",[p,sp,q],[q,range,c] => [p,range,c]);
    rule!("prp-inv1",[p,inv,q],[x,p,y] => [y,q,x]);
    rule!("prp-inv2",[p,inv,q],[x,q,y] => [y,p,x]);
    rule!("prp-symp",[p,ty,owl("SymmetricProperty")],[x,p,y] => [y,p,x]);
    rule!("prp-trp",[p,ty,owl("TransitiveProperty")],[x,p,y],[y,p,z] => [x,p,z]);
    rule!("prp-fp",[p,ty,owl("FunctionalProperty")],[x,p,y],[x,p,z] => [y,eq,z]);
    rule!("prp-ifp",[p,ty,owl("InverseFunctionalProperty")],[x,p,y],[z,p,y] => [x,eq,z]);
    // Existing edges can establish existential membership. Membership
    // alone never authorizes creating a witness or picking a named object.
    rule!("cls-svf1",[c,on,p],[c,some,z],[x,p,y],[y,ty,z] => [x,ty,c]);
    rule!("cls-svf2",[c,on,p],[c,some,thing],[x,p,y] => [x,ty,c]);
    rule!("cls-avf",[c,on,p],[c,owl("allValuesFrom"),z],[x,ty,c],[x,p,y] => [y,ty,z]);
    rule!("cls-hv1",[c,on,p],[c,has,y],[x,ty,c] => [x,p,y]);
    rule!("cls-hv2",[c,on,p],[c,has,y],[x,p,y] => [x,ty,c]);
    clash!("eq-diff1", [x, owl("differentFrom"), y], [x, eq, y]);
    clash!(
        "cax-dw",
        [y, owl("disjointWith"), z],
        [x, ty, y],
        [x, ty, z]
    );
    clash!(
        "cls-com",
        [y, owl("complementOf"), z],
        [x, ty, y],
        [x, ty, z]
    );
    clash!("cls-nothing2", [x, ty, owl("Nothing")]);
    clash!("prp-irp", [p, ty, owl("IrreflexiveProperty")], [x, p, x]);
    clash!(
        "prp-asyp",
        [p, ty, owl("AsymmetricProperty")],
        [x, p, y],
        [y, p, x]
    );
    clash!(
        "prp-pdw",
        [p, owl("propertyDisjointWith"), q],
        [x, p, y],
        [x, q, y]
    );
    rules
}
