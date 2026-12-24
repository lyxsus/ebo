//! The chat template and tokenizer of a checkpoint.
use super::*;
use tokenizers::Tokenizer;

/// The checkpoint's own Jinja chat template with its special tokens.
pub(crate) struct Template {
    source: String,
    config: Json,
}
impl Template {
    pub(crate) fn open(root: &Path) -> Result<Self> {
        let config = json_file(&root.join("tokenizer_config.json"))?;
        let source = config["chat_template"]
            .as_str()
            .ok_or("missing chat_template")?
            .to_owned();
        Ok(Self { source, config })
    }
    /// Render the conversation so far and open the next assistant turn.
    pub(crate) fn render(&self, messages: &[Json], think: bool) -> Result<String> {
        let mut env = minijinja::Environment::new();
        env.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
        env.render_str(
            &self.source,
            minijinja::context! {
                messages, add_generation_prompt => true, enable_thinking => think,
                bos_token => self.config["bos_token"], eos_token => self.config["eos_token"]
            },
        )
        .map_err(|e| e.to_string())
    }
}
pub(crate) fn encode(tok: &Tokenizer, s: &str) -> Result<Vec<i64>> {
    Ok(tok
        .encode(s, false)
        .map_err(|e| e.to_string())?
        .get_ids()
        .iter()
        .map(|&v| v.into())
        .collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn local_chat_template() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("tokenizer_config.json"),r#"{"chat_template":"{% if messages[0].content.startswith('x') and add_generation_prompt and not enable_thinking %}answer{% endif %}"}"#).unwrap();
        assert_eq!(
            Template::open(d.path())
                .unwrap()
                .render(&[json!({"role":"user","content":"xyz"})], false)
                .unwrap(),
            "answer"
        );
    }
}
