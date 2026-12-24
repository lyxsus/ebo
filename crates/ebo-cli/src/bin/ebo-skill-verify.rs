// The parser this reaches is linked from the runtime.
use ebo_runtime as _;
use ebo_skill::{Bank, Input, Package, read};
use std::process::ExitCode;

fn verify() -> Result<serde_json::Value, String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if let [path, pin_flag, pin, mode, bank, proof, rest @ ..] = args.as_slice()
        && pin_flag == "--expect"
        && mode == "--plan"
    {
        let package = Package::verify(read(path)?, Some(pin))?;
        let bank = Bank::parse(read(bank)?.as_slice())?;
        let proof = ebo_skill::Plan::parse(read(proof)?.as_slice())?;
        let plan = ebo_skill::CheckedPlan::verify(&package, pin, &bank, &proof)?;
        let mut receipt = plan.receipt().clone();
        match rest {
            [] => (),
            [flag, input] if flag == "--simulate" => {
                let input = Input::parse(read(input)?.as_slice())?;
                receipt["steps"] = serde_json::json!(plan.run(&input)?);
            }
            _ => return Err("expected --simulate INPUT".into()),
        }
        return Ok(receipt);
    }
    let (path, pin, simulation) = match args.as_slice() {
        [path] => (path, None, None),
        [path, flag, pin] if flag == "--expect" => (path, Some(pin.as_str()), None),
        [path, flag, pin, mode, bank, input] if flag == "--expect" && mode == "--simulate" => {
            (path, Some(pin.as_str()), Some((bank, input)))
        }
        _ => {
            return Err(
                "usage: ebo-skill-verify FILE.ebob [--expect SHA256 [--simulate BANK INPUT | --plan BANK PLAN [--simulate INPUT]]]"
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
