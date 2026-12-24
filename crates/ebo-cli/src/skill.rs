//! What `ebo learn skill` needs from the host: packages, banks, plans and their
//! runs. The program is `lang/skill.ebo`.
use crate::{
    binary::save,
    host::Host as Loader,
    system::{
        System,
        values::{field, list, size, text, word},
    },
};
use ebo_modules::Program;
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value,
    skill,
};
use ebo_skill::{Bank, CheckedPlan, Input, Package, Plan, pack, read};
use serde_json::json;
use std::{fs, io::Write, path::Path};

type Result<T> = std::result::Result<T, String>;

fn pack_local(path: &str) -> Result<ebo_binary::Bytes> {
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

fn unpack(package: &Package, dir: &str) -> Result<()> {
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

/// What the program has opened so far.
#[derive(Default)]
struct Skills {
    package: Option<Package>,
    pin: String,
    bank: Option<Bank>,
    plan: Option<CheckedPlan>,
    system: System,
}

impl Skills {
    fn package(&self) -> Result<&Package> {
        self.package.as_ref().ok_or_else(|| "no package".into())
    }

    fn bank(&self) -> Result<&Bank> {
        self.bank.as_ref().ok_or_else(|| "no bank".into())
    }

    fn perform_skill(&mut self, primitive: &str, value: &Value) -> Result<Option<Value>> {
        let report = match primitive {
            "pack" => {
                let bytes = pack_local(word(field(value, "file")?)?)?;
                let package = Package::verify(bytes.clone(), None)?;
                save(word(field(value, "output")?)?, bytes.as_slice())?;
                package.receipt()
            }
            "witness" => {
                let path = word(value)?;
                let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
                let (host, entry) = Loader::open(path, &source, false)?;
                let program = Program::link(entry, |from, req| host.import(from, req))
                    .map_err(|e| e.to_string())?;
                json!(skill::witness(&program)?)
            }
            "contract" => {
                let bank = Bank::parse(read(word(field(value, "bank")?)?)?.as_slice())?;
                let challenges = match field(value, "probes")? {
                    Value::Null => None,
                    path => Some(
                        serde_json::from_slice(read(word(path)?)?.as_slice())
                            .map_err(|e| e.to_string())?,
                    ),
                };
                json!(bank.contract(challenges)?)
            }
            "load" => {
                let pin = match field(value, "pin")? {
                    Value::Null => None,
                    pin => Some(word(pin)?),
                };
                let package = Package::verify(read(word(field(value, "file")?)?)?, pin)?;
                self.pin = pin.unwrap_or_default().to_owned();
                self.package = Some(package);
                return Ok(Some(Value::Null));
            }
            "receipt" => self.package()?.receipt(),
            "spec" => json!(self.package()?.spec()),
            "unpack" => {
                unpack(self.package()?, word(value)?)?;
                return Ok(Some(Value::Null));
            }
            "bank" => {
                self.bank = Some(Bank::parse(read(word(value)?)?.as_slice())?);
                return Ok(Some(Value::Null));
            }
            "discover" => {
                let proposal = ebo_runtime::representation::routes::discover(
                    self.package()?,
                    &self.pin,
                    self.bank()?,
                    size(field(value, "uses")?)? as u32,
                    size(field(value, "bytes")?)?,
                )?;
                let output = field(value, "output")?;
                if !matches!(output, Value::Null) {
                    save(word(output)?, &proposal.plan.encode()?)?;
                }
                proposal.report
            }
            "plan" => {
                let proof = Plan::parse(read(word(value)?)?.as_slice())?;
                self.plan = Some(CheckedPlan::verify(
                    self.package()?,
                    &self.pin,
                    self.bank()?,
                    &proof,
                )?);
                return Ok(Some(Value::Null));
            }
            "planReceipt" => self.plan.as_ref().ok_or("no plan")?.receipt().clone(),
            "run" => {
                let input = Input::parse(read(word(value)?)?.as_slice())?;
                let reference = skill::replay(self.package()?, &self.pin, self.bank()?, &input)?;
                let mut report = json!(reference);
                if let Some(plan) = &self.plan {
                    let steps = plan.run(&input)?;
                    if steps != reference.steps {
                        return Err("optimized execution differs from source replay".into());
                    }
                    report["plan"] = plan.receipt().clone();
                    report["steps"] = json!(steps);
                }
                report
            }
            _ => return Ok(None),
        };
        Ok(Some(text(report.to_string())))
    }
}

impl Host for Skills {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match self.perform_skill(primitive, &value)? {
            Some(answer) => Ok(answer),
            None => self.system.perform(primitive, value),
        }
    }
}

pub fn run(args: Vec<String>) -> Result<bool> {
    let args = list(args.iter().map(|a| text(a.as_str())));
    Tool::named("skill").run("start", vec![args], &mut Skills::default())?;
    Ok(true)
}
