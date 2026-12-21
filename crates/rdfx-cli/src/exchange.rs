mod compare;
use crate::{USAGE, host, results::json_value, write_stdout};
use rdfx_data::Dataset;
use rdfx_runtime::{
    exact::{Atom, Number},
    exchange::{Authority, Description},
    program::Value,
};
use serde_json::json;

pub fn run(mut args: Vec<String>) -> Result<bool, String> {
    let path = args.pop().ok_or(USAGE)?;
    let (cmd, options) = args.split_first().ok_or(USAGE)?;
    if cmd == "compare" {
        let [pin, transcript] = options else {
            return Err(USAGE.into());
        };
        return compare::run(pin, transcript, &path);
    }
    let d = if cmd == "emit" {
        let [name] = options else {
            return Err(USAGE.into());
        };
        match host::selected(&path, name)? {
            Value::Description(d) => d,
            Value::Graph(g) => Description::decode(&g.dataset)?.into(),
            _ => return Err("select a description or an encoded graph".into()),
        }
    } else {
        let src = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        let data = Dataset::parse(&src).map_err(|d| d.message)?;
        Description::decode(&data)?.into()
    };
    match cmd.as_str() {
        "emit" | "roundtrip" if cmd == "emit" || options.is_empty() => {
            let original = d.encode();
            let text = original.to_rdfx();
            let restored = Dataset::parse(&text).map_err(|d| d.message)?;
            if !d.alpha_equivalent(&Description::decode(&restored)?)
                || !original.is_isomorphic_to(&restored)
            {
                return Err("expression round trip changed its meaning or graph".into());
            }
            write_stdout(&text)
        }
        "inspect" if options.is_empty() => {
            write_stdout(&format!("{}\n", json_value(&Value::Description(d))))
        }
        "invoke" => {
            let args = options
                .iter()
                .map(|arg| {
                    arg.parse::<i64>()
                        .map(|i| Atom::Num(Number::from_integer(i.into())))
                        .map_err(|_| "expected integer argument")
                })
                .collect::<Result<Vec<_>, _>>()?;
            let trace = d.invoke(&Authority::exact(), &args)?;
            let steps = trace
                .steps
                .iter()
                .map(|s| json!({"operation":s.operation,"value":s.value,"inputs":s.inputs}))
                .collect::<Vec<_>>();
            write_stdout(&format!(
                "{}\n",
                json!({"result":trace.result.to_string(),"steps":steps})
            ))
        }
        _ => Err(USAGE.into()),
    }
}
