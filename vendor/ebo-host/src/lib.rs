//! Small host operations shared across independently pinned Ebo runtimes.

/// The SplitMix64 finalizer. Callers supply their own seed or previous state.
pub fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

/// Own a worker until scope exit, including early errors and unwinding.
#[cfg(not(target_family = "wasm"))]
pub struct ChildGuard(pub std::process::Child);

#[cfg(not(target_family = "wasm"))]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Bind to the consumer's Value ABI without a circular runtime dependency.
/// The error type must accept owned strings and static error messages.
#[macro_export]
macro_rules! value_helpers {
    ($value:ident, $error:ty) => {
        pub fn text(value: impl Into<String>) -> $value {
            $value::String(value.into().into())
        }
        pub fn list(items: impl Iterator<Item = $value>) -> $value {
            $value::List(items.collect::<Vec<_>>().into())
        }
        pub fn record<'a>(fields: impl IntoIterator<Item = (&'a str, $value)>) -> $value {
            $value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
        }
        pub fn field<'a>(value: &'a $value, name: &str) -> std::result::Result<&'a $value, $error> {
            match value {
                $value::Record(fields) => fields.get(name),
                _ => None,
            }
            .ok_or_else(|| format!("missing {name}").into())
        }
        pub fn word(value: &$value) -> std::result::Result<&str, $error> {
            match value {
                $value::String(text) => Ok(text.as_str()),
                _ => Err("expected a text".into()),
            }
        }
        pub fn flag(value: &$value, name: &str) -> std::result::Result<bool, $error> {
            Ok(matches!(field(value, name)?, $value::Bool(true)))
        }
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn stable_mixing() {
        assert_eq!(super::mix(0), 0);
        assert_eq!(super::mix(1), 0x5692161d100b05e5);
        assert_eq!(super::mix(u64::MAX), 0xb4d055fcf2cbbd7b);
    }

    #[cfg(unix)]
    #[test]
    fn worker_is_reaped_on_drop() {
        let child = std::process::Command::new("sleep")
            .arg("20")
            .spawn()
            .unwrap();
        let pid = child.id();
        drop(super::ChildGuard(child));
        assert!(
            !std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
}
