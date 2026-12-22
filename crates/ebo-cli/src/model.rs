//! Inference export emits inert bytes in a single public Ebo binding.
//! No saved code or permissions are loaded from the opaque payload.
use crate::{USAGE, host, write_stdout};
use ebo_runtime::program::{Value, training::artifact};

pub fn run(args: Vec<String>) -> Result<bool, String> {
    let mut args = args.iter().map(String::as_str);
    let command = args.next().ok_or(USAGE)?;
    let mut locked = false;
    let mut positional = vec![];
    for arg in args {
        match arg {
            "--locked" => locked = true,
            "--offline" => (),
            s if !s.starts_with('-') => positional.push(s),
            _ => return Err(USAGE.into()),
        }
    }
    let [path, binding] = positional.as_slice() else {
        return Err(USAGE.into());
    };
    if !matches!(command, "inspect" | "export") {
        return Err(USAGE.into());
    }
    let Value::Bytes(blob) = host::selected_options(path, binding, None, locked, false)? else {
        return Err("expected a modelBundle value".into());
    };
    let header = artifact::inspect(&blob)?;
    if command == "inspect" {
        write_stdout(&format!("{header}\n"))
    } else {
        let text = format!("pub artifact = base64\"{}\".\n", blob.base64());
        if text.len() > 8 << 20 {
            return Err("bundle exceeds the 8 MiB inline module budget".into());
        }
        write_stdout(&text)
    }
}
