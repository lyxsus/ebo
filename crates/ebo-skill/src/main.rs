use ebo_skill::{Bank, Input, Package, read};
use std::process::ExitCode;

fn verify() -> Result<serde_json::Value, String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let (path, pin, simulation) = match args.as_slice() {
        [path] => (path, None, None),
        [path, flag, pin] if flag == "--expect" => (path, Some(pin.as_str()), None),
        [path, flag, pin, mode, bank, input] if flag == "--expect" && mode == "--simulate" => {
            (path, Some(pin.as_str()), Some((bank, input)))
        }
        _ => {
            return Err(
                "usage: ebo-skill-verify FILE.ebob [--expect SHA256 [--simulate BANK INPUT]]"
                    .into(),
            );
        }
    };
    let package = Package::verify(read(path)?, pin)?;
    let mut receipt = package.receipt();
    if let Some((bank, input)) = simulation {
        let trace = package.simulate(
            &Bank::parse(read(bank)?.as_slice())?,
            &Input::parse(read(input)?.as_slice())?,
        )?;
        receipt["tableSteps"] = serde_json::json!(trace);
    }
    Ok(receipt)
}
fn main() -> ExitCode {
    match verify() {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("ebo-skill-verify: {message}");
            ExitCode::from(2)
        }
    }
}
