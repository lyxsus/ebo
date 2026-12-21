//! Browser host for one pinned teaching fixture. Only the starting state,
//! payload, events and plan cost assumptions come from the editor.
use ebo_skill::{Bank, CheckedPlan, Input, Package, pack};
use serde_json::{Value, json};

const PIN: &str = "448a1e93c6439a40762c633486543c8474150dd543cbf2fce1412111ce0fd14e";

macro_rules! fixture {
    ($file:literal) => {
        include_bytes!(concat!("../crates/ebo-cli/tests/fixtures/e183/", $file))
    };
}

fn package() -> Result<(Package, usize), String> {
    let bytes = pack("skill.json", |path| {
        let data: &[u8] = match path {
            "skill.json" => fixture!("skill.json"),
            "skill.ebo" => fixture!("skill.ebo"),
            "main.ebo" => fixture!("main.ebo"),
            "kernel.json" => fixture!("kernel.json"),
            "controller/tables.ebo" => fixture!("controller/tables.ebo"),
            "controller/weights.safetensors" => fixture!("controller/weights.safetensors"),
            _ => return Err(format!("Unknown teaching resource {path}")),
        };
        Ok(data.to_vec().into())
    })?;
    let size = bytes.len();
    Ok((Package::verify(bytes, Some(PIN))?, size))
}

pub fn run(source: &str) -> Result<Value, String> {
    let mut settings: Value = serde_json::from_str(source).map_err(|e| e.to_string())?;
    let fields = settings.as_object_mut().ok_or("Expected a JSON object")?;
    let mut number = |field: &str| -> Result<u32, String> {
        fields
            .remove(field)
            .and_then(|n| n.as_u64())
            .and_then(|n| n.try_into().ok())
            .ok_or_else(|| format!("Expected an unsigned 32-bit integer in {field}"))
    };
    let uses = number("uses")?;
    let bytes = number("bytes")? as usize;
    let input = Input::parse(settings.to_string().as_bytes())?;
    let (package, package_bytes) = package()?;
    input.validate(package.spec())?;
    let bank = Bank::parse(fixture!("bank.json"))?;
    let proposal =
        ebo_runtime::representation::routes::discover(&package, PIN, &bank, uses, bytes)?;
    let checked = CheckedPlan::verify(&package, PIN, &bank, &proposal.plan)?;
    let reference = ebo_runtime::skill::replay(&package, PIN, &bank, &input)?;
    let steps = checked.run(&input)?;
    if steps != reference.steps {
        return Err("Planned execution differs from source replay".into());
    }
    let receipt = checked.receipt();
    let mut output = format!(
        "Final state {:?}\nFinal payload {:?}\n\n{} transitions checked\n{} route coordinates checked\n{} bytes in the package\n{} bytes of controller records\n{} bytes of routes\n\n",
        reference.final_state,
        reference.final_payload,
        receipt["recordsChecked"],
        receipt["coordinatesChecked"],
        package_bytes,
        receipt["recordBytes"],
        receipt["routeBytes"]
    );
    for (i, (event, (state, payload))) in input.events.iter().zip(&steps).enumerate() {
        output.push_str(&format!(
            "{}. event {} → {:?}  {:?}\n",
            i + 1,
            event,
            state,
            payload
        ));
    }
    Ok(json!({
        "summary":"Replay verified",
        "detail":format!("{} events · {} dispatch · {} payload bytes",steps.len(),
                   receipt["dispatch"].as_str().unwrap_or_default(),receipt["payloadBytes"]),
        "output":output,
        "json":{"package":package.receipt(),"plan":receipt,"search":proposal.report,"reference":reference}
    }))
}
