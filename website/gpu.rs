//! The playground's GPU mode. The page owns the device, so a run has two
//! calls: the first returns a WebGPU shader and its input words, and the
//! second reads the words that the shader wrote.
use super::project;
use ebo_modules::{Program, Source};
use ebo_runtime::program::{
    native::{self, Function, Input, Type, gpu},
    vm::Prepared,
};
use serde_json::{Value, json};

/// Rows generated for a program without a file of them.
const ROWS: usize = 4096;
/// Rows that a file may hold, and answers that the page lists.
const MOST: usize = 20_000;
const SHOWN: usize = 20;

pub fn run(args: &Value, source: &str) -> Result<Value, String> {
    let files = &args["files"];
    let entry = args["path"].as_str().unwrap_or("scratch.ebo");
    let program = Program::link(
        project::configure(files, Source::new(entry, source))?,
        |from, path| project::module(files, from, path),
    )
    .map_err(|e| e.to_string())?;
    let (f, shader) = choose(&program, args["select"].as_str().unwrap_or(""))?;
    let file = format!("{}.rows", entry.trim_end_matches(".ebo"));
    let (rows, origin) = match files[&file].as_str() {
        Some(text) => (read(&f, text).map_err(|e| format!("{file}: {e}"))?, file),
        None => (generate(&f), "generated".into()),
    };
    let Some(answers) = args.get("answers") else {
        return Ok(json!({
            "shader": shader,
            "input": gpu::shader_input(&rows),
            "rows": rows.len(),
        }));
    };
    let answers: Vec<u32> = serde_json::from_value(answers.clone()).map_err(|e| e.to_string())?;
    let found = gpu::shader_answers(f.result, &answers);
    if found.len() != rows.len() {
        return Err("The GPU did not answer every row".into());
    }
    let mut vm = Prepared::new(&program);
    let (mut same, mut left) = (0, 0);
    let mut lines = vec![];
    for (row, found) in rows.iter().zip(found) {
        let expected = native::reference(&mut vm, &f.name, row);
        let inputs = row.iter().map(Input::to_string).collect::<Vec<_>>();
        let inputs = inputs.join(" ");
        match (&found, &expected) {
            (None, _) => left += 1,
            (Some(x), Ok(y)) if x.to_string() == *y => same += 1,
            (Some(x), _) => {
                return Err(format!(
                    "The GPU differs from the virtual machine for {inputs}: {x}, not {}",
                    expected.unwrap_or_else(|e| e)
                ));
            }
        }
        if lines.len() < SHOWN {
            let answer = expected.unwrap_or_else(|e| format!("error {e}"));
            let by = if found.is_some() {
                "GPU"
            } else {
                "virtual machine"
            };
            lines.push(format!("{inputs}  →  {answer}   ({by})"));
        }
    }
    if rows.len() > SHOWN {
        lines.push(format!("… {} more rows", rows.len() - SHOWN));
    }
    let names = f
        .parameters
        .iter()
        .map(|(name, ty)| format!("{name}: {}", ty.name()))
        .collect::<Vec<_>>();
    Ok(json!({
        "summary": format!("{} rows of {}", rows.len(), f.name),
        "detail": format!(
            "{same} from the GPU, equal to the virtual machine · {left} left to the virtual machine · rows: {origin}"
        ),
        "output": format!("{}({})\n{}", f.name, names.join(", "), lines.join("\n")),
    }))
}

/// The named function, or else the last one that has a shader.
fn choose(program: &Program, name: &str) -> Result<(Function, String), String> {
    let lower = |name: &str| {
        let f = native::lower(program, name).map_err(|e| e.message)?;
        if f.parameters.is_empty() {
            return Err(format!("{name} takes no inputs, so it has no rows"));
        }
        let shader = f.wgsl()?;
        Ok((f, shader))
    };
    if !name.is_empty() {
        return lower(name);
    }
    let entry = program.module(0);
    let mut names = entry.locals.iter().collect::<Vec<_>>();
    names.sort_by_key(|(_, id)| program.binding(**id).statement.text_range().start());
    names
        .iter()
        .rev()
        .find_map(|(name, _)| lower(name).ok())
        .ok_or_else(|| {
            "No function here can run on a GPU. It needs Float32, Int or Bool parameters, such as rank in math/rank.ebo".into()
        })
}

fn read(f: &Function, text: &str) -> Result<Vec<Vec<Input>>, String> {
    let rows = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let words = line.split_whitespace().collect::<Vec<_>>();
            if words.len() != f.parameters.len() {
                return Err(format!("{} takes {} inputs", f.name, f.parameters.len()));
            }
            f.parameters
                .iter()
                .zip(words)
                .map(|((name, ty), word)| {
                    Input::parse(*ty, word)
                        .ok_or_else(|| format!("{name} must be {}, got {word}", ty.name()))
                })
                .collect()
        })
        .collect::<Result<Vec<_>, String>>()?;
    if rows.len() > MOST {
        return Err(format!("The playground takes at most {MOST} rows"));
    }
    Ok(rows)
}

/// The same small rows on every run.
fn generate(f: &Function) -> Vec<Vec<Input>> {
    let mut state = 0_u64;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z ^ (z >> 31)
    };
    (0..ROWS)
        .map(|_| {
            f.parameters
                .iter()
                .map(|(_, ty)| {
                    let bits = next();
                    match ty {
                        Type::Bool => Input::Bool(bits & 1 == 1),
                        Type::Int => Input::Int((bits % 201) as i64 - 100),
                        _ => Input::Float32((bits >> 40) as f32 / (1 << 24) as f32),
                    }
                })
                .collect()
        })
        .collect()
}
