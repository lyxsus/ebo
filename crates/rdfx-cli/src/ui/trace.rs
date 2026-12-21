//! Scripted transport over a private, temporary journal. The script is input.
//! Permissions come only from separate host arguments.
use super::{Json, Result, explain};
use crate::{host, neural::read};
use oxrdf::NamedNode;
use rdfx_runtime::{
    interactive::{
        Screen,
        actions::{Grant, Intent, Policy},
    },
    program::Value,
    reason::Regime,
    store::{Document, Edit, Store},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    scope: String,
    predicate: String,
    complete: Vec<String>,
    steps: Vec<Command>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    Select {
        subject: String,
    },
    Focus {
        subject: String,
    },
    Preview {
        id: String,
        subject: String,
    },
    Cancel {
        id: String,
    },
    Dispatch {
        id: String,
        attempt: String,
    },
    Deliver {
        attempt: String,
    },
    Respond {
        attempt: String,
    },
    Edit {
        remove: Option<String>,
        add: Option<String>,
    },
}
struct Attempt {
    id: String,
    response: Option<Json>,
}

pub(super) fn run(
    data: &str,
    program: &str,
    binding: &str,
    path: &str,
    opts: &[&str],
) -> Result<Json> {
    let mut permits = BTreeSet::new();
    for pair in opts.chunks(2) {
        let ["--permit", id] = pair else {
            return Err("expected --permit ID".into());
        };
        permits.insert(*id);
    }
    let script: Script = serde_json::from_str(&read(path, 1 << 20)?).map_err(explain)?;
    if script.steps.len() > 256 {
        return Err("trace exceeds 256 commands".into());
    }
    let Value::Pattern(eligible) = host::selected(program, binding)? else {
        return Err("expected a host policy pattern".into());
    };
    let policy = Policy {
        scope: script.scope,
        predicate: script.predicate,
        eligible,
        profile: Regime::Subclass,
        complete: script
            .complete
            .into_iter()
            .map(|iri| NamedNode::new(iri).map(Arc::new).map_err(explain))
            .collect::<Result<_>>()?,
    };
    let dir = tempfile::tempdir().map_err(explain)?;
    let store = Store::at(dir.path());
    let label = Path::new(data)
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or("invalid data path")?;
    let initial = store
        .initialize(Document::new(label, read(data, 16 << 20)?))
        .map_err(explain)?;
    let mut screen = Screen::default();
    screen
        .update(policy.render(&initial).map_err(explain)?)
        .map_err(explain)?;
    let start = screen.describe();
    let mut proposals = BTreeMap::<String, Intent>::new();
    let mut attempts = BTreeMap::<String, Attempt>::new();
    let mut cancelled = BTreeSet::new();
    let mut completed = BTreeSet::new();
    let mut events = vec![];
    let key = |s| vec![policy.scope.clone(), s];
    for step in script.steps {
        let head = store.head().map_err(explain)?;
        let event = match step {
            Command::Select { subject } => {
                screen.select(key(subject)).map_err(explain)?;
                json!({"status":"selected"})
            }
            Command::Focus { subject } => {
                screen.focus(key(subject)).map_err(explain)?;
                json!({"status":"focused"})
            }
            Command::Preview { id, subject } => {
                if proposals.contains_key(&id) {
                    return Err("duplicate logical ID".into());
                }
                match policy.preview(&head, &id, &key(subject)) {
                    Ok(intent) => {
                        let event =
                            json!({"status":"preview","intent":intent,"digest":intent.digest()});
                        screen.pending.insert(id.clone(), intent.key.to_vec());
                        proposals.insert(id, intent);
                        event
                    }
                    Err(e) => json!({"status":"refused","reason":e.to_string()}),
                }
            }
            Command::Cancel { id } => {
                if !proposals.contains_key(&id) {
                    return Err("unknown intent".into());
                }
                cancelled.insert(id.clone());
                let status = if completed.contains(&id) {
                    "alreadyCommitted"
                } else if attempts.values().any(|a| a.id == id) {
                    "cancellationRequested"
                } else {
                    screen.pending.remove(&id);
                    "cancelled"
                };
                json!({"status":status,"id":id})
            }
            Command::Dispatch { id, attempt } => {
                if !proposals.contains_key(&id)
                    || attempt.is_empty()
                    || attempts.contains_key(&attempt)
                {
                    return Err("unknown intent or invalid attempt ID".into());
                }
                if cancelled.contains(&id) {
                    json!({"status":"refused","reason":"cancelled","id":id})
                } else {
                    attempts.insert(
                        attempt.clone(),
                        Attempt {
                            id: id.clone(),
                            response: None,
                        },
                    );
                    json!({"status":"dispatched","id":id,"attempt":attempt})
                }
            }
            Command::Deliver { attempt } => {
                let a = attempts.get_mut(&attempt).ok_or("unknown attempt")?;
                let proposal = &proposals[&a.id];
                let grant = permits
                    .contains(a.id.as_str())
                    .then(|| Grant::approve(proposal));
                // Reopen on every delivery. Even a lost response must not
                // require a live process cache for deduplication.
                let result = policy.deliver(&Store::at(dir.path()), proposal, grant.as_ref());
                let response = match result {
                    Ok(r) => json!({"status":"committed","receipt":r}),
                    Err(e) if e.code == "U001" => {
                        json!({"status":"refused","reason":e.to_string()})
                    }
                    Err(e) => return Err(e.to_string()),
                };
                a.response = Some(response.clone());
                json!({"status":"delivered","attempt":attempt,"id":a.id,"result":response})
            }
            Command::Respond { attempt } => {
                let a = attempts.get(&attempt).ok_or("unknown attempt")?;
                let result = a.response.as_ref().ok_or("undelivered attempt")?;
                if result["status"] == "committed" {
                    completed.insert(a.id.clone());
                }
                if completed.contains(&a.id)
                    || !attempts
                        .values()
                        .any(|b| b.id == a.id && b.response.is_none())
                {
                    screen.pending.remove(&a.id);
                }
                json!({"status":"responded","attempt":attempt,"id":a.id,"result":result})
            }
            Command::Edit { remove, add } => {
                let doc = |s| Document::new("change.rdfx", s);
                store
                    .apply(
                        &head.id,
                        "external edit",
                        Edit {
                            remove: remove.map(doc),
                            add: add.map(doc),
                            graph: None,
                        },
                    )
                    .map_err(explain)?;
                json!({"status":"edited"})
            }
        };
        let current = store.head().map_err(explain)?;
        let delta = screen
            .update(policy.render(&current).map_err(explain)?)
            .map_err(explain)?;
        let fresh = policy
            .render(&Store::at(dir.path()).head().map_err(explain)?)
            .map_err(explain)?;
        if screen.render() != Some(&fresh) {
            return Err("inconsistent trace render".into());
        }
        events.push(json!({"event":event,"sequence":current.sequence,"changes":delta,"display":screen.describe(),"verified":true}));
    }
    let head = store.head().map_err(explain)?;
    Ok(
        json!({"initial":start,"steps":events,"sequence":head.sequence,"head":head.id,"assertions":head.data.dataset.to_rdfx()}),
    )
}
