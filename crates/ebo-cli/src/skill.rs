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
        [
            op,
            path,
            flag,
            pin,
            bank_flag,
            bank_path,
            input_flag,
            input_path,
        ] if op == "run"
            && flag == "--expect"
            && bank_flag == "--bank"
            && input_flag == "--input" =>
        {
            let package = Package::verify(read(path)?, Some(pin))?;
            let bank = Bank::parse(read(bank_path)?.as_slice())?;
            let input = Input::parse(read(input_path)?.as_slice())?;
            json!(skill::replay(&package, pin, &bank, &input)?)
        }
        _ => return Err(crate::USAGE.into()),
    };
    crate::write_stdout(&format!("{result}\n"))
}
