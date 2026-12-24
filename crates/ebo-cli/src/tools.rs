//! What the commands of `lang/tools.ebo` need from the host, and the debugger
//! and the timing of calls, which run inside the machine.
use crate::{
    app::{Result, call, link},
    system::values::{field, record, text, word},
};
use ebo_modules::{Program, Source};
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value as Held,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
    time::Instant,
};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

const STARTER: &str = include_str!("../../../integration/general/starter.ebo");
const FILES: [(&str, &str); 6] = [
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
];

#[derive(Default)]
struct Programs {
    /// The program whose tests run, and how often each line was reached.
    tests: Option<Program>,
    hits: Hits,
    system: crate::system::System,
}

impl Programs {
    fn test(&mut self, value: &Held) -> Result<Held> {
        let p = self.tests.as_ref().ok_or("no program is linked")?;
        let name = word(field(value, "function")?)?;
        let args: Vec<Value> = serde_json::from_str(word(field(value, "args")?)?).map_err(err)?;
        let outcome = if matches!(field(value, "coverage")?, Held::Bool(true)) {
            let h = self.hits.clone();
            instrument(
                p,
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
            call(p, name, args)
        };
        let pass = matches!(outcome, Ok(Value::Bool(true)));
        let no = matches!(outcome, Ok(Value::Bool(false)));
        let said = match outcome {
            Ok(v) => v.to_string(),
            Err(e) => e,
        };
        Ok(record([
            ("pass", Held::Bool(pass)),
            ("no", Held::Bool(no)),
            ("text", text(said)),
        ]))
    }

    /// Link what the interactive loop has typed, and print what it asks for.
    /// The answer says whether it linked.
    fn repl(&mut self, value: &Held) -> Result<Held> {
        let source = Source::new("interactive.ebo", word(field(value, "source")?)?.to_owned());
        let flag = |name| Ok::<_, String>(matches!(field(value, name)?, Held::Bool(true)));
        let (types, declaration) = (flag("types")?, flag("declaration")?);
        let linked = match Program::link(source, |_, _| Err("no interactive imports".into())) {
            Err(e) => {
                eprintln!("{e}");
                false
            }
            Ok(p) => {
                if types {
                    crate::modules::typecheck(&p, false)?;
                } else if !declaration {
                    match call(&p, "replAnswer", vec![]) {
                        Ok(v) => println!("{v}"),
                        Err(e) => eprintln!("{e}"),
                    }
                }
                true
            }
        };
        Ok(Held::Bool(linked))
    }
}

impl Host for Programs {
    fn perform(&mut self, primitive: &str, value: Held) -> Result<Held> {
        Ok(match primitive {
            "createFolder" => {
                fs::create_dir(word(&value)?).map_err(err)?;
                Held::Null
            }
            "writeFile" => {
                let path = word(field(&value, "path")?)?;
                fs::write(path, word(field(&value, "text")?)?).map_err(err)?;
                Held::Null
            }
            "builtinText" => {
                let name = word(&value)?;
                let found = FILES.iter().find(|(known, _)| *known == name);
                text(found.map_or(STARTER, |(_, source)| *source))
            }
            "isFolder" => Held::Bool(Path::new(word(&value)?).is_dir()),
            "projectTests" => Held::Bool(crate::project::tests(Path::new(word(&value)?))?),
            "linkTests" => {
                let p = link(word(&value)?)?;
                let names = p.module(0).locals.keys().map(|n| text(n.to_string()));
                let names = Held::List(names.collect::<Vec<_>>().into());
                self.tests = Some(p);
                names
            }
            "testCall" => self.test(&value)?,
            "lineHits" => {
                let p = self.tests.as_ref().ok_or("no program is linked")?;
                let sources = p.modules().iter().map(|m| &m.source.location);
                text(
                    json!({"lineHits": *self.hits.borrow(),
                        "sources": sources.collect::<Vec<_>>()})
                    .to_string(),
                )
            }
            "replPrompt" => {
                if io::stdin().is_terminal() {
                    print!("ebo> ");
                    io::stdout().flush().map_err(err)?;
                }
                Held::Null
            }
            "replRun" => self.repl(&value)?,
            _ => return ebo_runtime::lang::Host::perform(&mut self.system, primitive, value),
        })
    }
}

fn tool(command: &str, args: &[String]) -> Result<bool> {
    let args = args.iter().map(|a| text(a.as_str())).collect::<Vec<_>>();
    let arguments = vec![text(command), Held::List(args.into())];
    let answer = Tool::named("tools").run("start", arguments, &mut Programs::default())?;
    Ok(!matches!(answer, Held::Bool(false)))
}

/// Run the tests of one file.
pub(super) fn suite(path: &str) -> Result<bool> {
    tool("test", &[path.to_owned()])
}

pub fn run(command: &str, args: Vec<String>) -> Result<bool> {
    match (command, args.as_slice()) {
        ("debug", [path, f, args]) => debug(path, f, args),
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
        _ => tool(command, &args),
    }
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
