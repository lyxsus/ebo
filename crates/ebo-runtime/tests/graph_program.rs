use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Report, Value};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("outer read attempted: {path}")
}
fn run(source: &str) -> ebo_modules::Result<Report> {
    let p = Program::link(Source::new("graph-program.ebo", source), deny)?;
    Engine::new(&p, &mut deny).run_checked(Some("result"))
}
fn yes(s: &str) {
    let report = run(s).unwrap();
    assert!(matches!(&report.values[0].1, Value::Bool(true)));
}
fn rejects(s: &str, contains: &str) {
    let e = run(s).err().expect("must refuse");
    assert!(e.message.contains(contains), "{:?}", e);
}
fn source_call(code: &str, export: &str, arguments: &str, contract: &str) -> String {
    format!(
        "...std::prelude. ...std::logic::prelude. g=reflect(parseProgram({})). result=invokeGraph(g,{},{},{}).",
        serde_json::to_string(code).unwrap(),
        serde_json::to_string(export).unwrap(),
        arguments,
        contract
    )
}
#[test]
fn same_process_full_program_revision_and_parity() {
    let code = "...std::prelude. ...std::collections. pub run(xs:List):List=map(x=>x+1,xs).";
    let pos = code.find("+1").unwrap() + 1;
    yes(&format!(
        r#"...std::prelude. ...std::logic::prelude.
        original=reflect(parseProgram({})).
        revised=reviseProgram(original,[(start:{pos},end:{end},text:"4")]).
        old=invokeGraph(original,"run",[[1,2,3]],(inputs:["List"],output:"List",fuel:1000)).
        new=invokeGraph(revised,"run",[[1,2,3]],(inputs:["List"],output:"List",fuel:1000)).
        prior=invokeGraph(original,"run",[[1,2,3]],(inputs:["List"],output:"List",fuel:1000)).
        result=old==[2,3,4]&new==[5,6,7]&prior==old&!isomorphic(original,revised).
    "#,
        serde_json::to_string(code).unwrap(),
        end = pos + 1
    ));
}
#[test]
fn native_graph_data_and_tensor_roundtrip() {
    let code = r#"...std::prelude. ...std::rdf::prelude. ...std::collections. ::=<urn:example:>. pub run(g:Graph):Graph=graph { ...g. c p d. }."#;
    yes(&format!(
        r#"...std::prelude. ...std::rdf::prelude. ...std::logic::prelude. ::=<urn:example:>.
        p=reflect(parseProgram({})).
        actual=invokeGraph(p,"run",[graph {{ a p b. }}],(inputs:["Graph"],output:"Graph",fuel:1000)).
        result=isomorphic(actual,graph {{ a p b. c p d. }}).
    "#,
        serde_json::to_string(code).unwrap()
    ));
    let code = "...std::prelude. ...std::nn::prelude. pub run(x:Tensor):Tensor=x+x.";
    yes(&format!(
        r#"...std::prelude. ...std::logic::prelude. ...std::nn::prelude.
        p=reflect(parseProgram({})).
        x=tensor("Float32",[2,2],[[1,2],[3,4]]).
        y=invokeGraph(p,"run",[x],(inputs:["Tensor"],output:"Tensor",fuel:1000)).
        result=shapeOf(y)==[2,2]&toList(y)==toList(tensor("Float32",[[2,4],[6,8]])).
    "#,
        serde_json::to_string(code).unwrap()
    ));
}
#[test]
fn refuse_untrusted_effects_and_imports() {
    let c = "(inputs:[],output:\"Graph\",fuel:1000)";
    rejects(
        &source_call(
            "...std::prelude. ...std::rdf::prelude. pub run():Graph=load(\"/etc/passwd\").",
            "run",
            "[]",
            c,
        ),
        "capability denied",
    );
    rejects(
        &source_call(
            "...std::prelude. {load}=std::rdf. do(f)=f(\"/etc/passwd\"). pub run():Graph=do(load).",
            "run",
            "[]",
            c,
        ),
        "capability denied",
    );
    rejects(
        &source_call(
            "...std::prelude. ...std::rdf::prelude. imported=src::\"/etc/passwd\". pub run():Graph=dataset(imported).",
            "run",
            "[]",
            c,
        ),
        "external imports denied",
    );
    rejects(
        &source_call(
            "...std::prelude. ...std::logic::prelude. pub run():Graph=invokeGraph(graph {},\"x\",[],(inputs:[],output:\"Graph\",fuel:10)).",
            "run",
            "[]",
            c,
        ),
        "capability denied",
    );
}
#[test]
fn refuse_bad_contract_fuel_and_nontransferable_values() {
    rejects(
        &source_call(
            "...std::prelude. pub run(x:Int):Int=x+1.",
            "run",
            "[1]",
            "(inputs:[\"String\"],output:\"Int\",fuel:1000)",
        ),
        "expected String",
    );
    rejects(
        &source_call(
            "...std::prelude. pub run(x:Int):Int=x+1.",
            "run",
            "[1]",
            "(inputs:[\"Int\"],output:\"String\",fuel:1000)",
        ),
        "expected String",
    );
    rejects(
        &source_call(
            "...std::prelude. pub run(x:Int):Int=x+1.",
            "run",
            "[1]",
            "(inputs:[\"Int\"],output:\"Int\",fuel:1)",
        ),
        "fuel exhausted",
    );
    rejects(
        &source_call(
            "...std::prelude. ...std::collections. pub run(x:Int):Int=if(x==0,0,run(x-1)).",
            "run",
            "[10000]",
            "(inputs:[\"Int\"],output:\"Int\",fuel:100)",
        ),
        "fuel exhausted",
    );
    rejects(
        &source_call(
            "...std::prelude. pub run()=[x=>x+1].",
            "run",
            "[]",
            "(inputs:[],output:\"List\",fuel:1000)",
        ),
        "cannot transfer function",
    );
    rejects(
        &source_call(
            "...std::prelude. pub run(xs:List):List=xs.",
            "run",
            "[[x=>x+1]]",
            "(inputs:[\"List\"],output:\"List\",fuel:1000)",
        ),
        "cannot transfer function",
    );
}
#[test]
fn refuse_malformed_and_stale_graphs() {
    let prefix = r#"...std::prelude. ...std::logic::prelude. ::=<urn:bad:>. original=reflect(parseProgram("...std::prelude. pub run():Int=1."))."#;
    rejects(
        &format!(
            r#"{prefix} result=invokeGraph(original | graph {{ a b c. }},"run",[],(inputs:[],output:"Int",fuel:1000))."#
        ),
        "malformed or stale",
    );
    rejects(
        &format!(
            r#"{prefix} result=reviseProgram(original,[(start:0,end:5,text:""),(start:1,end:2,text:"")])."#
        ),
        "overlapping",
    );
    rejects(
        &format!(
            r#"{prefix} result=invokeGraph(reflect(parseExpression("1+2")),"run",[],(inputs:[],output:"Int",fuel:1000))."#
        ),
        "expected '.'",
    );
}

#[test]
fn linked_resource_graph_executes_real_mixed_program() {
    let fixture = "...std::prelude. ...std::rdf::prelude. ...std::nn::prelude. ...std::collections. ::=<urn:mixed:>. bump(x:Int):Int=x+1. pub run(g:Graph,x:Tensor,xs:List)=(data:graph { ...g. c p d. },tensor:x+x,values:map(bump,xs)).";
    let outer = r#"...std::prelude. ...std::rdf::prelude. ...std::logic::prelude. ...std::nn::prelude. ::=<urn:mixed:>.
        fixture=src::"./fixture.ebo".
        g=graph { a p b. }.
        x=tensor("Float32",[2],[1,2]).
        direct=fixture::run(g,x,[1,2]).
        tree=reflect(syntax(fixture)).
        copy=invokeGraph(tree,"run",[g,x,[1,2]],(inputs:["Graph","Tensor","List"],output:"Record",fuel:1000)).
        result=isomorphic(direct::data,copy::data)&direct::values==copy::values&toList(direct::tensor)==toList(copy::tensor)&copy::values==[2,3]&toList(copy::tensor)==toList(tensor("Float32",[2,4])).
    "#;
    let p = Program::link(Source::new("outer.ebo", outer), |_, path| {
        assert_eq!(path, "./fixture.ebo");
        Ok(Source::new("fixture.ebo", fixture))
    })
    .unwrap();
    let report = Engine::new(&p, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    assert!(matches!(&report.values[0].1, Value::Bool(true)));
}
#[test]
fn cumulative_transfer_and_generator_limits() {
    let code = "...std::prelude. ...std::nn::prelude. pub run(xs:List):List=xs.";
    rejects(
        &format!(
            r#"...std::prelude. ...std::logic::prelude. ...std::nn::prelude. g=reflect(parseProgram({})). t=tensor("Float32",arange(40000)). result=invokeGraph(g,"run",[[t,t]],(inputs:["List"],output:"List",fuel:1000))."#,
            serde_json::to_string(code).unwrap()
        ),
        "cumulative transfer budget",
    );
    rejects(
        &source_call(
            "...std::prelude. ...std::nn::prelude. pub run():List=[x+y for x in arange(200) for y in arange(200)].",
            "run",
            "[]",
            "(inputs:[],output:\"List\",fuel:100000)",
        ),
        "generator budget",
    );
}

#[test]
fn named_graph_and_preallocation_range() {
    let code = "...std::prelude. ...std::rdf::prelude. pub run(g:Graph):Graph=g.";
    yes(&format!(
        r#"...std::prelude. ...std::rdf::prelude. ...std::logic::prelude. ::=<urn:named:>.
        resource={{ a p b. graph named {{ c p d. }}. }}.
        original=dataset(resource).
        program=reflect(parseProgram({})).
        copy=invokeGraph(program,"run",[original],(inputs:["Graph"],output:"Graph",fuel:1000)).
        result=isomorphic(selectGraph(copy),selectGraph(original)) & isomorphic(selectGraph(copy,::named),selectGraph(original,::named)).
    "#,
        serde_json::to_string(code).unwrap()
    ));
    rejects(
        &source_call(
            "...std::prelude. ...std::nn::prelude. pub run():List=arange(1000000).",
            "run",
            "[]",
            "(inputs:[],output:\"List\",fuel:100000)",
        ),
        "range budget",
    );
}

#[test]
fn forced_initializer_host_alias_and_unused_import_are_closed() {
    let c = "(inputs:[],output:\"Graph\",fuel:1000)";
    rejects(
        &source_call(
            "...std::prelude. ...std::rdf::prelude. hidden=load(\"/etc/passwd\"). pub run():Graph=hidden.",
            "run",
            "[]",
            c,
        ),
        "capability denied",
    );
    rejects(
        &source_call(
            "...std::prelude. runHost=host::load. pub run():Graph=runHost(\"/etc/passwd\").",
            "run",
            "[]",
            c,
        ),
        "capability denied",
    );
    rejects(
        &source_call(
            "...std::prelude. ignored=src::\"/etc/passwd\". pub run():Graph=graph {}.",
            "run",
            "[]",
            c,
        ),
        "external imports denied",
    );
}

#[test]
fn fresh_child_blank_nodes_do_not_alias_between_calls() {
    let code = "...std::prelude. ...std::rdf::prelude. ::=<urn:blank:>. pub run():Graph=graph { _:x p b. }.";
    yes(&format!(
        r#"...std::prelude. ...std::rdf::prelude. ...std::logic::prelude. ...std::collections. ::=<urn:blank:>.
        program=reflect(parseProgram({})).
        c=(inputs:[],output:"Graph",fuel:1000).
        a1=invokeGraph(program,"run",[],c).
        a2=invokeGraph(program,"run",[],c).
        merged=dataset(a1,a2).
        rows=match(snapshot(merged),pattern(?s) {{ ?s p b. }}).
        result=isomorphic(a1,a2)&count(rows)==2.
    "#,
        serde_json::to_string(code).unwrap()
    ));
}

#[test]
fn child_can_query_and_construct_graph_from_actual_data() {
    let code = "...std::prelude. ...std::rdf::prelude. ...std::collections. ::=<urn:query:>. pub run(g:Graph):Int=count(rowRecords(match(snapshot(g),pattern(?s){?s p b.}))).";
    yes(&format!(
        r#"...std::prelude. ...std::rdf::prelude. ...std::logic::prelude. ::=<urn:query:>.
        program=reflect(parseProgram({})).
        result=invokeGraph(program,"run",[graph {{ a p b. c p b. d p e. }}],(inputs:["Graph"],output:"Int",fuel:1000))==2.
    "#,
        serde_json::to_string(code).unwrap()
    ));
}

#[test]
fn fuel_and_size_limits_hold_in_the_compact_engine() {
    let number = "(inputs:[],output:\"Int\",fuel:2000)";
    for (code, expected) in [
        (
            "...std::prelude. loop(n:Int):Int=loop(n+1). pub run():Int=loop(0).",
            "fuel exhausted",
        ),
        (
            "...std::prelude. down(n:Int):Int=if(n==0,0,1+down(n-1)). pub run():Int=down(1000).",
            "recursion limit",
        ),
        (
            "...std::prelude. ...std::collections. double(s:String, i:Int):String=concat(s,s). pub run():Int=if(iterate(\"xxxxxxxx\",1000,double)==\"\",0,1).",
            "budget",
        ),
        (
            "...std::prelude. add(a:Int, i:Int):Int=a+i*i+i. pub run():Int=iterate(0,1000000,add).",
            "limits iterate",
        ),
    ] {
        rejects(&source_call(code, "run", "[]", number), expected);
    }
    let pairs = "...std::prelude. ...std::nn::prelude. ...std::collections. xs=arange(1000). pub run():Int=count([a+b for a in xs for b in xs]).";
    let ample = "(inputs:[],output:\"Int\",fuel:100000)";
    rejects(&source_call(pairs, "run", "[]", ample), "budget");
}
