//! Compare two builds without trusting either candidate to check the other.
use ebo_code::{Artifact, Op};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    error::Error,
    fs::File,
    io::{self, Write},
    path::Path,
    process::{Command, Output, Stdio},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const SOURCE: &str = "examples/logic/scalar.ebo";

fn tamper(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut artifact: Artifact = serde_json::from_slice(bytes)?;
    let instruction = artifact
        .instructions
        .iter_mut()
        .find(|i| i.op == Op::LoadInt(7))
        .ok_or("Missing expected scalar fixture instruction")?;
    instruction.op = Op::LoadInt(8);
    Ok(serde_json::to_vec(&artifact)?)
}

fn replay(dir: &Path, bytes: &[u8]) -> Result<Output> {
    let mut child = Command::new(dir.join("ebo-verify"))
        .args([SOURCE, "-", "--run"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(bytes);
    let result = child.wait_with_output()?;
    written?;
    Ok(result)
}

fn receipt(bytes: &[u8]) -> Result<Value> {
    let result: Value = serde_json::from_slice(bytes)?;
    if result["verified"] != true || result["value"] != true {
        return Err(format!("Unexpected verification result: {result}").into());
    }
    Ok(result)
}

fn rejection(code: Option<i32>, stderr: &[u8]) -> Result<()> {
    let message = String::from_utf8_lossy(stderr);
    if code != Some(2) || !message.contains("proof rejected") {
        return Err(format!("Expected proof rejection, got {code:?}: {message}").into());
    }
    println!("{}", message.trim());
    Ok(())
}

fn check(dir: &Path) -> Result<Vec<u8>> {
    let output = Command::new(dir.join("ebo"))
        .args(["proof", "compile", SOURCE])
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "Proof compilation failed in {}: {}",
            dir.display(),
            output.status
        )
        .into());
    }
    let bytes = output.stdout;
    let accepted = replay(dir, &bytes)?;
    if !accepted.status.success() {
        return Err(format!("Verification failed in {}: {accepted:?}", dir.display()).into());
    }
    println!("{}", receipt(&accepted.stdout)?);
    let rejected = replay(dir, &tamper(&bytes)?)?;
    rejection(rejected.status.code(), &rejected.stderr)?;
    Ok(bytes)
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [first, second] = args.as_slice() else {
        return Err("Expected two release directories".into());
    };
    let first = Path::new(first).canonicalize()?;
    let second = Path::new(second).canonicalize()?;
    if first == second {
        return Err("Supply two separate release directories".into());
    }
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    if check(&first)? != check(&second)? {
        return Err("Compiled proof artifacts differ".into());
    }
    for name in ["ebo", "ebo-verify"] {
        let left = digest(&first.join(name))?;
        let right = digest(&second.join(name))?;
        println!("{name} {left} {right}");
        if left != right {
            return Err(format!("Release binaries differ: {name}").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_first_literal_changes() {
        let mut fixture = json!({
            "format":"ebo-code/1","source":"example","policy":"policy","result":0,
            "instructions":[{"sort":"Int","op":{"LoadInt":7}},{"sort":"Int","op":{"LoadInt":7}}],
            "proof":[{"claim":0,"rule":0,"inputs":[]}]
        });
        let altered = tamper(&serde_json::to_vec(&fixture).unwrap()).unwrap();
        fixture["instructions"][0]["op"]["LoadInt"] = json!(8);
        assert_eq!(serde_json::from_slice::<Value>(&altered).unwrap(), fixture);
        fixture["instructions"].as_array_mut().unwrap().pop();
        assert!(tamper(&serde_json::to_vec(&fixture).unwrap()).is_err());
    }

    #[test]
    fn requires_two_true_booleans() {
        assert!(receipt(br#"{"verified":true,"value":true}"#).is_ok());
        for bad in [
            json!({"verified":1,"value":true}),
            json!({"verified":true,"value":false}),
            json!({"value":true}),
        ] {
            assert!(receipt(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
    }

    #[test]
    fn rejection_must_be_specific() {
        assert!(rejection(Some(2), b"ebo-verify: proof rejected").is_ok());
        assert!(rejection(Some(2), b"invalid input").is_err());
        assert!(rejection(Some(0), b"proof rejected").is_err());
    }
}
