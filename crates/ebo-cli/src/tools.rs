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
fn suite(path: &str) -> Result<bool> {
    let p = link(path)?;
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
            let args = if property { vec![json!(n)] } else { vec![] };
            let outcome = call(&p, name, args);
            if !matches!(outcome, Ok(Value::Bool(true))) {
                let detail = if property {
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
        ("test", []) => suite("main.ebo"),
        ("test", [path]) => suite(path),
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
            "prelude.ebo",
            "pub ...std::prelude.\npub collections = src::collections.\npub stats = src::stats.\npub result = src::result.\n",
        ),
    ] {
        fs::write(path.join(name), src).map_err(err)?;
    }
    Ok(true)
}
