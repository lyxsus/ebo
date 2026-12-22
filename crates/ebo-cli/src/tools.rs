use crate::app::{Result, call, link};
use ebo_modules::{Program, Source};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
    time::Instant,
};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn create(path: &str) -> Result<bool> {
    let d = Path::new(path);
    let name = d
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| {
            n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or("expected a package name")?;
    fs::create_dir(d).map_err(err)?;
    fs::write(
        d.join("main.ebo"),
        include_str!("../../../integration/general/starter.ebo"),
    )
    .map_err(err)?;
    fs::write(d.join("package.ebo"),format!(":: = <ebo:project/>.\nproject: Package {{ name \"{name}\"; version \"0.1.0\"; edition \"2027\"; entry \"main.ebo\" }}.\n")).map_err(err)?;
    install_std(&d.join("stdlib"))?;
    println!("Created {}", d.display());
    Ok(true)
}
pub(super) fn suite(path: &str, coverage: bool) -> Result<bool> {
    let p = link(path)?;
    let hits = Hits::default();
    let mut passed = 0;
    let mut total = 0;
    'suite: for name in p
        .module(0)
        .locals
        .keys()
        .filter(|n| n.starts_with("test_") || n.starts_with("property_"))
    {
        total += 1;
        let property = name.starts_with("property_");
        for i in 0..if property { 65 } else { 1 } {
            let n = if i % 2 == 0 { -(i / 2) } else { (i + 1) / 2 };
            let list = name.starts_with("property_list_");
            let items: Vec<i32> = (0..i % 13).map(|j| (i * 31 + j * 17) % 65 - 32).collect();
            let args = if list {
                vec![json!(items)]
            } else if property {
                vec![json!(n)]
            } else {
                vec![]
            };
            let outcome = if coverage {
                let h = hits.clone();
                instrument(
                    &p,
                    name,
                    args,
                    Box::new(move |v| {
                        *h.borrow_mut()
                            .entry(format!("{}:{}", v["source"], v["line"]))
                            .or_default() += 1;
                        true
                    }),
                )
            } else {
                call(&p, name, args)
            };
            if !matches!(outcome, Ok(Value::Bool(true))) {
                let detail = if list && matches!(outcome, Ok(Value::Bool(false))) {
                    format!(
                        " shrunk {}",
                        json!(shrink(items, |xs| matches!(
                            call(&p, name, vec![json!(xs)]),
                            Ok(Value::Bool(false))
                        )))
                    )
                } else if property {
                    format!(" input {n}")
                } else {
                    String::new()
                };
                eprintln!(
                    "FAIL {name}{detail}: {}",
                    match outcome {
                        Ok(v) => v.to_string(),
                        Err(e) => e,
                    }
                );
                continue 'suite;
            }
        }
        passed += 1;
        println!("ok {name}");
    }
    if coverage {
        println!(
            "{}",
            json!({"lineHits":*hits.borrow(),"sources":p.modules().iter().map(|m|&m.source.location).collect::<Vec<_>>()})
        )
    }
    println!("{passed}/{total} passed");
    Ok(total > 0 && total == passed)
}
fn repl() -> Result<bool> {
    let mut defs = String::new();
    let mut lines = io::stdin().lock().lines();
    loop {
        if io::stdin().is_terminal() {
            print!("ebo> ");
            io::stdout().flush().map_err(err)?;
        }
        let Some(line) = lines.next() else { break };
        let line = line.map_err(err)?;
        let text = line.trim();
        match text {
            ":quit" => break,
            ":reset" => {
                defs.clear();
                continue;
            }
            "" => continue,
            _ => {}
        }
        let inspect = text == ":types";
        let decl = text.ends_with('.');
        let next = if inspect {
            String::new()
        } else if decl {
            text.to_owned()
        } else {
            format!("pub replAnswer() = {text}.")
        };
        let source = Source::new(
            "interactive.ebo",
            format!("...std::prelude.\n{defs}\n{next}"),
        );
        match Program::link(source, |_, _| Err("no interactive imports".into())) {
            Err(e) => eprintln!("{e}"),
            Ok(p) if inspect => {
                crate::modules::typecheck(&p, false)?;
            }
            Ok(_) if decl => {
                defs.push_str(text);
                defs.push('\n');
            }
            Ok(p) => match call(&p, "replAnswer", vec![]) {
                Ok(v) => println!("{v}"),
                Err(e) => eprintln!("{e}"),
            },
        }
    }
    Ok(true)
}
pub fn run(command: &str, args: Vec<String>) -> Result<bool> {
    match (command, args.as_slice()) {
        ("std", [path]) => install_std(Path::new(path)),
        ("new", [path]) => create(path),
        ("test", []) => crate::project::tests(Path::new(".")),
        ("test", [dir]) if Path::new(dir).is_dir() => crate::project::tests(Path::new(dir)),
        ("test", [path]) => suite(path, false),
        ("coverage", [path]) => suite(path, true),
        ("debug", [path, f, args]) => debug(path, f, args),
        ("repl", []) => repl(),
        ("bench", [path, f, input, count]) => {
            let p = link(path)?;
            let args: Vec<Value> = serde_json::from_str(input).map_err(err)?;
            let iterations = count
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=100000).contains(n))
                .ok_or("expected 1..100000 iterations")?;
            let expected = call(&p, f, args.clone())?;
            let start = Instant::now();
            for _ in 0..iterations {
                if call(&p, f, args.clone())? != expected {
                    return Err("unstable benchmark output".into());
                }
            }
            println!(
                "{}",
                json!({"iterations":iterations,"elapsedNs":start.elapsed().as_nanos(),"value":expected})
            );
            Ok(true)
        }
        _ => Err(
            "expected new DIR | test [FILE] | repl | bench FILE FUNCTION JSON_ARRAY COUNT".into(),
        ),
    }
}

fn install_std(path: &Path) -> Result<bool> {
    fs::create_dir(path).map_err(err)?;
    for (name, src) in [
        (
            "collections.ebo",
            include_str!("../../../integration/general/stdlib/collections.ebo"),
        ),
        (
            "result.ebo",
            include_str!("../../../integration/general/result.ebo"),
        ),
        (
            "stats.ebo",
            include_str!("../../../integration/general/stdlib/stats.ebo"),
        ),
        (
            "groups.ebo",
            include_str!("../../../integration/general/stdlib/groups.ebo"),
        ),
        (
            "relations.ebo",
            include_str!("../../../integration/general/stdlib/relations.ebo"),
        ),
        (
            "numerics.ebo",
            include_str!("../../../integration/general/stdlib/numerics.ebo"),
        ),
        (
            "prelude.ebo",
            "pub ...std::prelude.\npub collections = src::collections.\npub groups = src::groups.\npub relations = src::relations.\npub numerics = src::numerics.\npub stats = src::stats.\npub result = src::result.\n",
        ),
    ] {
        fs::write(path.join(name), src).map_err(err)?;
    }
    Ok(true)
}

type Hits = std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<String, usize>>>;
fn instrument(
    p: &Program,
    name: &str,
    args: Vec<Value>,
    observer: ebo_runtime::program::vm::Observer,
) -> Result<Value> {
    let values = args
        .into_iter()
        .map(crate::app::decode)
        .collect::<Result<_>>()?;
    let (v, _) =
        ebo_runtime::program::vm::observe(p, name, values, false, Some(observer)).map_err(err)?;
    crate::app::encode(v)
}
fn shrink(mut xs: Vec<i32>, mut fails: impl FnMut(&[i32]) -> bool) -> Vec<i32> {
    'next: loop {
        for i in 0..xs.len() {
            let mut trial = xs.clone();
            trial.remove(i);
            if fails(&trial) {
                xs = trial;
                continue 'next;
            }
            for n in 0..xs[i].abs() {
                let mut trial = xs.clone();
                trial[i] = n * xs[i].signum();
                if fails(&trial) {
                    xs = trial;
                    continue 'next;
                }
            }
        }
        return xs;
    }
}
fn debug(path: &str, f: &str, args: &str) -> Result<bool> {
    let p = link(path)?;
    let mut step = true;
    let mut stop = None;
    let mut last = None;
    let hook = move |v: &Value| {
        let here = (v["source"].as_u64().unwrap(), v["line"].as_u64().unwrap());
        let pause = step || (stop == Some(here) && last != Some(here));
        last = Some(here);
        if !pause {
            return true;
        }
        println!("{v}");
        loop {
            let mut line = String::new();
            if !matches!(io::stdin().read_line(&mut line),Ok(n) if n>0) {
                return false;
            }
            match line.split_whitespace().collect::<Vec<_>>().as_slice() {
                ["step"] => {
                    step = true;
                    return true;
                }
                ["continue"] => {
                    step = false;
                    return true;
                }
                ["quit"] => return false,
                ["stack"] => println!("{}", v["stack"]),
                ["clear"] => stop = None,
                ["break", n] => match n.parse() {
                    Ok(n) => stop = Some((here.0, n)),
                    Err(_) => eprintln!("expected line"),
                },
                _ => eprintln!("step | break LINE | clear | stack | continue | quit"),
            }
        }
    };
    let result = instrument(
        &p,
        f,
        serde_json::from_str(args).map_err(err)?,
        Box::new(hook),
    )?;
    println!("{result}");
    Ok(true)
}
