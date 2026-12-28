use super::*;
use crate::surface::{artifacts, illustration};
pub(super) fn upload(
    mut req: Request,
    vault: artifacts::Vault,
    owner: String,
    active: Arc<AtomicUsize>,
) {
    if active.fetch_add(1, Ordering::SeqCst) >= 2 {
        active.fetch_sub(1, Ordering::SeqCst);
        return send(
            req,
            429,
            "text/plain",
            b"Two files are being decoded. Try again shortly.".to_vec(),
        );
    }
    thread::spawn(move || {
        let filename = header(&req, "X-Filename").unwrap_or("").to_owned();
        let result = artifacts::ingest(req.as_reader(), &filename, owner, &vault);
        active.fetch_sub(1, Ordering::SeqCst);
        match result {
            Ok(id) => send(req, 200, "text/plain", id.into_bytes()),
            Err(e) => send(req, 400, "text/plain", e.into_bytes()),
        }
    });
}
pub(super) fn illustrate(
    req: Request,
    vault: artifacts::Vault,
    owner: String,
    calls: Arc<AtomicUsize>,
) {
    let id = header(&req, "X-Artifact").unwrap_or("").to_owned();
    let facts = vault
        .lock()
        .unwrap()
        .get(&id)
        .filter(|b| b.owner == owner && !b.shared)
        .map(|b| b.facts.clone());
    let Some(facts) = facts else {
        return send(req, 404, "text/plain", vec![]);
    };
    thread::spawn(move || match illustration::request(&facts, &calls) {
        Ok(result) if result["ok"] == true => {
            if let Some(b) = vault.lock().unwrap().get_mut(&id) {
                b.illustration = Some(result)
            }
            send(req, 200, "text/plain", id.into_bytes())
        }
        _ => send(
            req,
            422,
            "text/plain",
            b"No verified illustration returned. Local view retained.".to_vec(),
        ),
    });
}

pub(super) fn read_local(req: Request, vault: artifacts::Vault, owner: String) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let id = header(&req, "X-Artifact").unwrap_or("").to_owned();
    let page = header(&req, "X-Page")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let facts = vault
        .lock()
        .unwrap()
        .get(&id)
        .filter(|b| b.owner == owner && !b.shared && reading::configured())
        .map(|b| b.facts.clone());
    let Some(facts) = facts else {
        return send(req, 404, "text/plain", vec![]);
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        return send(
            req,
            429,
            "text/plain",
            b"Local reader busy. Try again shortly.".to_vec(),
        );
    }
    thread::spawn(move || {
        let proposal = reading::request(&facts, page);
        BUSY.store(false, Ordering::SeqCst);
        match proposal {
            Ok(value) => {
                let mut store = vault.lock().unwrap();
                if let Some(b) = store.get_mut(&id).filter(|b| b.owner == owner && !b.shared) {
                    b.reading = Some(value);
                    drop(store);
                    send(req, 200, "text/plain", id.into_bytes())
                } else {
                    send(req, 409, "text/plain", b"This file has changed.".to_vec())
                }
            }
            Err(reason) => send(
                req,
                422,
                "text/plain",
                match reason.as_str() {
                    "Local model unavailable"
                    | "Incomplete local response"
                    | "No grounded proposals" => {
                        format!("{reason}. Review the source or add a fact.").into_bytes()
                    }
                    _ => b"Could not validate the local response. Review the source or add a fact."
                        .to_vec(),
                },
            ),
        }
    });
}
