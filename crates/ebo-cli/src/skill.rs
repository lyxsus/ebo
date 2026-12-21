use crate::{binary::save, host::Host};
use ebo_modules::Program;
use ebo_runtime::skill;
use ebo_skill::{Bank, Input, Package, pack, read};
use serde_json::json;
use std::{fs, io::Write, path::Path};

fn pack_local(path: &str) -> Result<ebo_binary::Bytes, String> {
    let path = Path::new(path);
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("expected a manifest name")?;
    let root = path.parent().ok_or("expected a manifest file")?;
    pack(name, |name| {
        let mut p = root.to_path_buf();
        for piece in name.split('/') {
            p.push(piece);
            if fs::symlink_metadata(&p)
                .map_err(|e| format!("{name}: {e}"))?
                .is_symlink()
            {
                return Err(format!("symbolic link in package input {name}"));
            }
        }
        read(&p).map_err(|e| format!("{name}: {e}"))
    })
}
fn unpack(package: &Package, dir: &str) -> Result<(), String> {
    let root = Path::new(dir);
    fs::create_dir(root).map_err(|e| format!("expected a new output directory: {e}"))?;
    for (name, bytes) in package.files() {
        let mut path = root.to_path_buf();
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() {
                match fs::create_dir(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                        return Err(e.to_string());
                    }
                    Err(_)
                        if !fs::symlink_metadata(&path)
                            .map_err(|e| e.to_string())?
                            .is_dir() =>
                    {
                        return Err("output path conflict".into());
                    }
                    _ => (),
                }
            }
        }
        let mut f = fs::File::create_new(path).map_err(|e| e.to_string())?;
        f.write_all(bytes.as_slice()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<bool, String> {
    let result = match args.as_slice() {
        [op, path, output] if op == "pack" => {
            let bytes = pack_local(path)?;
            let package = Package::verify(bytes.clone(), None)?;
            save(output, bytes.as_slice())?;
            package.receipt()
        }
        [op, path] if op == "witness" => {
            let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
            let (host, entry) = Host::open(path, &text, false)?;
            let program = Program::link(entry, |from, req| host.import(from, req))
                .map_err(|e| e.to_string())?;
            json!(skill::witness(&program)?)
        }
        [op, path, probes @ ..] if op == "contract" && probes.len() <= 1 => {
            let bank = Bank::parse(read(path)?.as_slice())?;
            let challenges = probes
                .first()
                .map(|p| serde_json::from_slice(read(p)?.as_slice()).map_err(|e| e.to_string()))
                .transpose()?;
            json!(bank.contract(challenges)?)
        }
        [op, path] if op == "inspect" => {
            let package = Package::verify(read(path)?, None)?;
            json!({"receipt":package.receipt(),"spec":package.spec()})
        }
        [op, path, flags @ ..] if op == "verify" => {
            let pin = match flags {
                [] => None,
                [flag, pin] if flag == "--expect" => Some(pin.as_str()),
                _ => return Err(crate::USAGE.into()),
            };
            let package = Package::verify(read(path)?, pin)?;
            package.receipt()
        }
        [op, path, dir] if op == "unpack" => {
            let package = Package::verify(read(path)?, None)?;
            unpack(&package, dir)?;
            package.receipt()
        }
        [op, path, flags @ ..] if matches!(op.as_str(), "run" | "discover" | "verify-plan") => {
            execute(op, path, flags)?
        }
        _ => return Err(crate::USAGE.into()),
    };
    crate::write_stdout(&format!("{result}\n"))
}

fn execute(op: &str, path: &str, flags: &[String]) -> Result<serde_json::Value, String> {
    use ebo_skill::{CheckedPlan, Plan};
    use std::collections::BTreeMap;
    let mut options = BTreeMap::new();
    for chunk in flags.chunks(2) {
        let [name, value] = chunk else {
            return Err(crate::USAGE.into());
        };
        if options.insert(name.as_str(), value.as_str()).is_some() {
            return Err(format!("duplicate option {name}"));
        }
    }
    let pin = options
        .remove("--expect")
        .ok_or("expected an external --expect SHA256 pin")?;
    let bank_path = options.remove("--bank").ok_or("expected --bank BANK")?;
    let package = Package::verify(read(path)?, Some(pin))?;
    let bank = Bank::parse(read(bank_path)?.as_slice())?;
    if op == "discover" {
        let uses = options
            .remove("--uses")
            .unwrap_or("1")
            .parse::<u32>()
            .map_err(|_| "expected integer --uses")?;
        let budget = options
            .remove("--bytes")
            .unwrap_or("16777216")
            .parse::<usize>()
            .map_err(|_| "expected integer --bytes")?;
        let output = options.remove("--output");
        if !options.is_empty() {
            return Err(crate::USAGE.into());
        }
        let proposal =
            ebo_runtime::representation::routes::discover(&package, pin, &bank, uses, budget)?;
        if let Some(path) = output {
            save(path, &proposal.plan.encode()?)?;
        }
        return Ok(proposal.report);
    }
    let plan = options
        .remove("--plan")
        .map(|path| {
            let proof = Plan::parse(read(path)?.as_slice())?;
            CheckedPlan::verify(&package, pin, &bank, &proof)
        })
        .transpose()?;
    if op == "verify-plan" && options.is_empty() {
        return Ok(plan.ok_or("expected --plan FILE")?.receipt().clone());
    }
    let path = options.remove("--input").ok_or("expected --input INPUT")?;
    if op != "run" || !options.is_empty() {
        return Err(crate::USAGE.into());
    }
    let input = Input::parse(read(path)?.as_slice())?;
    let reference = skill::replay(&package, pin, &bank, &input)?;
    let mut report = json!(reference);
    if let Some(plan) = plan {
        let steps = plan.run(&input)?;
        if steps != reference.steps {
            return Err("optimized execution differs from source replay".into());
        }
        report["plan"] = plan.receipt().clone();
        report["steps"] = json!(steps);
    }
    Ok(report)
}
