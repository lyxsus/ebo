// Optional loopback-only LocalChat adapter. The operator owns prompting and admission.
use super::*;
pub fn configured() -> bool {
    std::env::var("EBO_LOCAL_READING").is_ok_and(|v| !v.is_empty())
}
pub fn request(facts: &Json, number: u64) -> Result<Json> {
    let page = facts["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|v| v["number"] == number))
        .ok_or("Unknown page")?;
    let source = page["text"]
        .as_str()
        .ok_or("Page has no text")?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let excerpt: String = source.chars().take(3000).collect();
    if excerpt.is_empty() {
        return Err("Empty page".into());
    }
    let p = app::link(&std::env::var("EBO_LOCAL_READING").map_err(err)?)?;
    let x = json!({"id":artifacts::token()?,"text":excerpt});
    let plan = app::call(&p, "prepare", vec![x.clone()])?;
    let w = &plan["transport"];
    if plan["tag"] != "Ready"
        || plan["adapter"] != "local"
        || w["kind"] != "LocalChat"
        || plan["model"] != "qwen3.5:4b"
        || w["maxOutputTokens"] != 600
    {
        return Err("Unsupported local plan".into());
    }
    let schema = json!({"type":"object","required":["facts"],"additionalProperties":false,"properties":{"facts":{"type":"array","maxItems":6,"items":{
        "type":"object","required":["subject","predicate","value","quote","question"],"additionalProperties":false,
        "properties":{"subject":{"type":"string"},"predicate":{"type":"string"},"value":{"type":"string"},"quote":{"type":"string"},"question":{"type":"string"}}
    }}}});
    let body = json!({"model":plan["model"],"stream":false,"think":false,"keep_alive":"2m","format":schema,
        "messages":[{"role":"system","content":w["system"]},{"role":"user","content":w["user"]}],
        "options":{"temperature":0,"num_ctx":4096,"num_predict":600,"num_thread":4}});
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(150))
        .build();
    let response = agent
        .post("http://127.0.0.1:51763/api/chat")
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(|_| "Local model unavailable")?;
    let raw: Json = serde_json::from_reader(response.into_reader().take(65536)).map_err(err)?;
    if raw["model"] != plan["model"] || raw["done_reason"] != "stop" || raw["done"] != true {
        return Err("Incomplete local response".into());
    }
    let receipt = json!({"id":artifacts::token()?,"grant":artifacts::token()?,"status":"completed","inputTokens":raw["prompt_eval_count"],
       "outputTokens":raw["eval_count"],"body":raw["message"]["content"]});
    let mut result =
        app::call(&p, "accept", vec![x, receipt]).map_err(|_| "Invalid response shape")?;
    if result["ok"] != true {
        return Err("No grounded proposals".into());
    }
    result["page"] = json!(number);
    result["partial"] = json!(excerpt.len() < source.len());
    Ok(result)
}
