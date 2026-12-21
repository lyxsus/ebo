use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

fn main() -> ExitCode {
    match rdfx_code::command::run(&env::args().skip(1).collect::<Vec<_>>())
        .and_then(|receipt| writeln!(io::stdout().lock(), "{receipt}").map_err(|e| e.to_string()))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rdfx-verify: {error}");
            ExitCode::from(2)
        }
    }
}
