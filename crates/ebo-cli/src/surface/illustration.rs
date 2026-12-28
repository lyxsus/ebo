// Explicit opt-in. Only bounded shape metadata can cross the network boundary.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
pub fn configured() -> bool {
    ["EBO_ILLUSTRATOR", "EBO_ILLUSTRATOR_MODEL", "OPENAI_API_KEY"]
        .iter()
        .all(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()))
}
pub fn request(facts: &Json, calls: &AtomicUsize) -> Result<Json> {
    if !configured() {
        return Err("Illustrator is offline".into());
    }
    let p = app::link(&std::env::var("EBO_ILLUSTRATOR").map_err(err)?)?;
    let model = std::env::var("EBO_ILLUSTRATOR_MODEL").map_err(err)?;
    let x = json!({"id":format!("art-{}",artifacts::token()?),"model":model,
        "kind":facts["kind"],"rows":facts["rows"].as_array().map_or(0,Vec::len),
        "columns":facts["columns"].as_array().map_or(0,Vec::len)});
    let plan = app::call(&p, "prepare", vec![x.clone()])?;
    let wire = &plan["transport"];
    const URL: &str = "https://api.openai.com/v1/responses";
    let body = wire["body"].as_str().ok_or("No prepared request")?;
    if plan["tag"] != "Ready"
        || wire["url"] != URL
        || wire["authRef"] != "illustrator"
        || wire["method"] != "POST"
        || plan["model"] != model
        || body.len() > 16384
    {
        return Err("Unapproved route".into());
    }
    calls
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < 8).then_some(n + 1)
        })
        .map_err(|_| "Request budget exhausted")?;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(65))
        .build();
    let resp = agent
        .post(URL)
        .set(
            "Authorization",
            &format!("Bearer {}", std::env::var("OPENAI_API_KEY").map_err(err)?),
        )
        .set("Content-Type", "application/json")
        .send_string(body)
        .map_err(|_| "Model transport failed")?;
    let mime = resp.header("content-type").unwrap_or("").to_owned();
    let status = resp.status();
    let mut raw = String::new();
    resp.into_reader()
        .take(131073)
        .read_to_string(&mut raw)
        .map_err(err)?;
    if raw.len() > 131072 {
        return Err("Oversize reply".into());
    }
    let result: Json = serde_json::from_str(&raw).map_err(err)?;
    app::call(
        &p,
        "accept",
        vec![
            x,
            json!({"id":result["id"],"mime":mime,"status":status,"body":raw,"grant":artifacts::token()?}),
        ],
    )
}
