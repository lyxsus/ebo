//! Scripted transport over a private, temporary journal. The script is input.
//! Permissions come only from separate host arguments.
use super::{Json, Result, explain};
use crate::{host, neural::read};
use ebo_runtime::{
    Ground,
    incremental::Watch,
    interactive::{
        Cards, LiveRanker, Ranker, Render, Screen,
        actions::{Grant, Intent, Policy},
    },
    program::Value,
    reason::Regime,
    store::{Document, Edit, Revision, Store},
    view::View,
};
use oxrdf::NamedNode;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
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

struct Scoring {
    model: LiveRanker,
    columns: Vec<Ground>,
    features: Rc<Watch>,
}
struct Board {
    eligible: Rc<Watch>,
    scoring: Option<Scoring>,
}

impl Board {
    fn new(
        policy: &Policy,
        head: &Revision,
        program: &str,
        model: Option<&str>,
        features: Option<&str>,
    ) -> Result<Self> {
        let view = Rc::new(
            View::tracked(
                head.data.clone(),
                policy.profile,
                oxrdf::GraphName::DefaultGraph,
                policy.complete.clone(),
            )
            .map_err(explain)?,
        );
        let eligible =
            Rc::new(Watch::new(view.clone(), policy.eligible.clone(), &[]).map_err(explain)?);
        let scoring = match (model, features) {
            (None, None) => None,
            (Some(path), Some(name)) => {
                let Value::Pattern(plan) = host::selected(program, name)? else {
                    return Err("expected a feature pattern".into());
                };
                let template = crate::neural::model(path)?;
                let columns = template.expected.axes[1]
                    .iter()
                    .map(|s| {
                        NamedNode::new(s.as_str())
                            .map(|n| Ground::Iri(Arc::new(n)))
                            .map_err(explain)
                    })
                    .collect::<Result<_>>()?;
                Some(Scoring {
                    model: LiveRanker::new(template).map_err(explain)?,
                    columns,
                    features: Rc::new(Watch::new(view, *plan, &[]).map_err(explain)?),
                })
            }
            _ => {
                return Err(
                    "trace ranking requires --live-ranker MODEL and --features PATTERN".into(),
                );
            }
        };
        Ok(Self { eligible, scoring })
    }

    fn advance(&mut self, revision: &Revision) -> Result<()> {
        let view = Rc::new(
            self.eligible
                .view()
                .revise(revision.data.clone())
                .map_err(explain)?,
        );
        self.eligible = Rc::new(self.eligible.advance(view.clone()).map_err(explain)?);
        if let Some(s) = &mut self.scoring {
            s.features = Rc::new(s.features.advance(view).map_err(explain)?);
        }
        Ok(())
    }

    fn render(&self, policy: &Policy, head: &Revision, html: bool) -> Result<(Render, Json)> {
        let rows = self.eligible.current();
        // Writes refer to the journal head. The ranker sees a separate
        // snapshot of the visible facts and can only reorder existing rows.
        let mut render = Render::from_rows(&head.id, std::slice::from_ref(&policy.scope), &rows)
            .map_err(explain)?;
        if render != policy.render(head).map_err(explain)? {
            return Err("watch differs from a fresh journal render".into());
        }
        let ranked = if let Some(s) = &self.scoring {
            let ranker = Some(Ranker::Live(&s.model));
            let cards = Cards::from_watch(self.eligible.clone(), policy.scope.clone())
                .map_err(explain)?
                .rank_watch(ranker, s.features.clone(), s.columns.clone())
                .map_err(explain)?;
            if *cards.render() != cards.rebuild_with(ranker).map_err(explain)? {
                return Err("ranking differs from fresh evaluation".into());
            }
            let order: BTreeMap<_, _> = cards
                .render()
                .items
                .iter()
                .map(|row| (&row.key, row))
                .collect();
            for item in &mut render.items {
                let scored = order
                    .get(&item.key)
                    .ok_or("ranking omitted a journal key")?;
                item.score = scored.score;
                item.rank = scored.rank;
            }
            render.items.sort_by_key(|row| row.rank);
            render.ranking.clone_from(&cards.render().ranking);
            Some(cards)
        } else {
            self.eligible.verify().map_err(explain)?;
            None
        };
        let mut info = super::details(
            &rows,
            Some(&policy.scope),
            Some(&self.eligible),
            ranked.as_ref(),
            html,
        );
        info["revision"] = json!(head.id);
        Ok((render, info))
    }
}

pub(super) fn run(
    data: &str,
    program: &str,
    binding: &str,
    path: &str,
    opts: &[&str],
    html: bool,
) -> Result<Json> {
    let mut permits = BTreeSet::new();
    let (mut model, mut features) = (None, None);
    for pair in opts.chunks(2) {
        match pair {
            ["--permit", id] => {
                permits.insert(*id);
            }
            ["--live-ranker", path] if model.is_none() => model = Some(*path),
            ["--features", name] if features.is_none() => features = Some(*name),
            _ => {
                return Err(
                    "expected --permit ID or --live-ranker MODEL --features PATTERN".into(),
                );
            }
        }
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
        eligible: *eligible,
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
    // The display follows the journal incrementally. The authority check in
    // Policy::deliver still evaluates the actual head independently.
    let mut board = Board::new(&policy, &initial, program, model, features)?;
    let (mut render, info) = board.render(&policy, &initial, html)?;
    let mut revisions = vec![info];
    let mut screen = Screen::default();
    screen.update(render.clone()).map_err(explain)?;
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
                let doc = |s| Document::new("change.ebo", s);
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
        let maintenance = if current.id != render.base {
            board.advance(&current)?;
            let fresh = Store::at(dir.path()).head().map_err(explain)?;
            if fresh.id != current.id || fresh.sequence as usize != revisions.len() {
                return Err("journal replay did not reproduce the next revision".into());
            }
            let (next, info) = board.render(&policy, &fresh, html)?;
            render = next;
            revisions.push(info);
            Some(crate::results::maintenance(&board.eligible))
        } else {
            None
        };
        let delta = screen.update(render.clone()).map_err(explain)?;
        if screen.render() != Some(&render) {
            return Err("inconsistent trace render".into());
        }
        events.push(json!({"event":event,"sequence":current.sequence,"maintenance":maintenance,"changes":delta,"display":screen.describe(),"verified":true}));
    }
    let head = store.head().map_err(explain)?;
    Ok(
        json!({"initial":start,"revisions":revisions,"steps":events,"sequence":head.sequence,"head":head.id,"assertions":head.data.dataset.to_ebo()}),
    )
}
