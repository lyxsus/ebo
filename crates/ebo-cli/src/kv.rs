//! Host selection and optional, owner-scoped prefix persistence for model commands.
use crate::app::Result;
use ebo_runtime::program::{KvBudget, KvCache};
use std::env;

#[cfg(unix)]
pub(crate) mod prefix;

pub(crate) fn bytes(name: &str, default: usize) -> Result<usize> {
    match env::var(name) {
        Ok(x) => x
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{name} must be a positive number of bytes")),
        Err(env::VarError::NotPresent) => Ok(default),
        _ => Err(format!("invalid {name}")),
    }
}

// The default follows the CPU family exercised by the release CLI panel.
// Other CPUs can request the portable ordered implementation explicitly.
fn qualified_cpu() -> bool {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("avx2")
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        false
    }
}

pub(crate) struct Policy {
    pub budget: Option<KvBudget>,
    pub hit: bool,
    pub saved: bool,
}
impl Policy {
    pub fn model(cpu: bool, config: &serde_json::Value) -> Result<Self> {
        // Single-owner MHA did not demonstrate stable end-to-end tail latency.
        // Only select automatically for a declared grouped-query layout.
        let grouped = matches!(
            (config["num_attention_heads"].as_u64(),config["num_key_value_heads"].as_u64()),
            (Some(q),Some(k)) if k>0 && q>k && q%k==0
        );
        Self::select(
            cpu,
            (qualified_cpu() && grouped) || env::var_os("EBO_KV_PREFIX_DIR").is_some(),
        )
    }

    pub fn branch(tokens: usize) -> Result<Self> {
        // Tiny trees spend more on partial pages than they save in copies.
        // Count the input once, before starting the tree, across all steps.
        Self::select(true, qualified_cpu() && tokens >= 128)
    }

    fn select(cpu: bool, automatic: bool) -> Result<Self> {
        let available = cpu && KvBudget::exact_cpu();
        let explicit = env::var_os("EBO_KV_BACKEND");
        let enabled = match explicit
            .as_deref()
            .unwrap_or_else(|| std::ffi::OsStr::new("auto"))
            .to_str()
        {
            Some("contiguous") => false,
            Some("auto") => available && (automatic || env::var_os("EBO_KV_BYTES").is_some()),
            Some("paged") if available => true,
            Some("paged") => return Err("paged KV requires exact CPU attention".into()),
            _ => return Err("EBO_KV_BACKEND expects auto, paged or contiguous".into()),
        };
        let budget = if enabled {
            let inherited = ebo_runtime::memory::size(&ebo_runtime::memory::inherited())?;
            Some(KvBudget::new(bytes("EBO_KV_BYTES", inherited)?))
        } else {
            None
        };
        Ok(Self {
            budget,
            hit: false,
            saved: false,
        })
    }
    pub fn root(&self) -> KvCache {
        self.budget
            .as_ref()
            .map(KvBudget::cache)
            .unwrap_or_default()
    }
}
impl Drop for Policy {
    fn drop(&mut self) {
        if env::var_os("EBO_KV_STATS").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return;
        }
        let d = match &self.budget {
            None => serde_json::json!({"backend":"contiguous"}),
            Some(b) => {
                serde_json::json!({"backend":"paged","layers":b.layer_calls(),"peakBytes":b.peak_bytes(),
                "copiedBytes":b.copied_bytes(),"liveBytes":b.live_bytes(),"restored":self.hit,"saved":self.saved})
            }
        };
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), "ebo_kv {d}");
    }
}
