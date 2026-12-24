//! What `ebo app ui trace` needs from the host: the journal, the screen and the
//! views of them. The script is run by `lang/trace.ebo`.
use super::{Json, Result, explain};
use crate::{
    host,
    neural::read,
    system::{
        System,
        values::{field, list, record, text, word},
    },
};
use ebo_runtime::{
    Ground,
    incremental::Watch,
    interactive::{
        Cards, LiveRanker, Ranker, Render, Screen,
        actions::{Grant, Intent, Policy},
    },
    lang::{Host, Tool},
    program::Value as Held,
    reason::Regime,
    store::{Document, Edit, Revision, Store},
    view::View,
};
use oxrdf::NamedNode;
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, path::Path, rc::Rc, sync::Arc};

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
                let Held::Pattern(plan) = host::selected(program, name)? else {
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

impl Command {
    /// The operation and what it names.
    fn value(self) -> Held {
        let word = |name, value: String| (name, text(value));
        let step = |op, fields: Vec<(&str, Held)>| {
            let fields = [("op", text(op))].into_iter().chain(fields);
            Held::Record(fields.map(|(k, v)| (k.to_owned(), v)).collect())
        };
        match self {
            Self::Select { subject } => step("select", vec![word("subject", subject)]),
            Self::Focus { subject } => step("focus", vec![word("subject", subject)]),
            Self::Preview { id, subject } => {
                step("preview", vec![word("id", id), word("subject", subject)])
            }
            Self::Cancel { id } => step("cancel", vec![word("id", id)]),
            Self::Dispatch { id, attempt } => {
                step("dispatch", vec![word("id", id), word("attempt", attempt)])
            }
            Self::Deliver { attempt } => step("deliver", vec![word("attempt", attempt)]),
            Self::Respond { attempt } => step("respond", vec![word("attempt", attempt)]),
            Self::Edit { remove, add } => {
                let optional = |v: Option<String>| v.map_or(Held::Null, text);
                step(
                    "edit",
                    vec![("remove", optional(remove)), ("add", optional(add))],
                )
            }
        }
    }
}

/// The journal, its views and what has been shown.
struct World {
    policy: Policy,
    dir: tempfile::TempDir,
    store: Store,
    board: Board,
    render: Render,
    screen: Screen,
    start: Json,
    revisions: Vec<Json>,
    events: Vec<Json>,
    proposals: BTreeMap<String, Intent>,
}

#[derive(Default)]
struct Trace {
    html: bool,
    script: Option<(String, String, Vec<String>)>,
    world: Option<World>,
    result: Option<Json>,
    system: System,
}

impl Trace {
    fn open(&mut self, value: &Held) -> Result<()> {
        let data = word(field(value, "data")?)?;
        let program = word(field(value, "program")?)?;
        let optional = |name| {
            Ok::<_, String>(match field(value, name)? {
                Held::Null => None,
                v => Some(word(v)?),
            })
        };
        let (model, features) = (optional("model")?, optional("features")?);
        let (scope, predicate, complete) = self.script.take().ok_or("no script")?;
        let binding = word(field(value, "binding")?)?;
        let Held::Pattern(eligible) = host::selected(program, binding)? else {
            return Err("expected a host policy pattern".into());
        };
        let policy = Policy {
            scope,
            predicate,
            eligible: *eligible,
            profile: Regime::Subclass,
            complete: complete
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
        let board = Board::new(&policy, &initial, program, model, features)?;
        let (render, info) = board.render(&policy, &initial, self.html)?;
        let mut screen = Screen::default();
        screen.update(render.clone()).map_err(explain)?;
        let start = screen.describe();
        self.world = Some(World {
            policy,
            dir,
            store,
            board,
            render,
            screen,
            start: json!(start),
            revisions: vec![info],
            events: vec![],
            proposals: BTreeMap::new(),
        });
        Ok(())
    }

    fn world(&mut self) -> Result<&mut World> {
        self.world.as_mut().ok_or_else(|| "nothing is open".into())
    }

    fn perform_trace(&mut self, primitive: &str, value: &Held) -> Result<Option<Held>> {
        let html = self.html;
        Ok(Some(match primitive {
            "readScript" => {
                let script: Script =
                    serde_json::from_str(&read(word(value)?, 1 << 20)?).map_err(explain)?;
                if script.steps.len() > 256 {
                    return Err("trace exceeds 256 commands".into());
                }
                self.script = Some((script.scope, script.predicate, script.complete));
                list(script.steps.into_iter().map(Command::value))
            }
            "open" => {
                self.open(value)?;
                Held::Null
            }
            // The journal is read before each step.
            "head" => {
                self.world()?.store.head().map_err(explain)?;
                Held::Null
            }
            "screenSelect" | "screenFocus" => {
                let w = self.world()?;
                let key = vec![w.policy.scope.clone(), word(value)?.to_owned()];
                if primitive == "screenSelect" {
                    w.screen.select(key).map_err(explain)?;
                } else {
                    w.screen.focus(key).map_err(explain)?;
                }
                Held::Null
            }
            "pendingRemove" => {
                self.world()?.screen.pending.remove(word(value)?);
                Held::Null
            }
            // The answer is the event of the preview.
            "previewIntent" => {
                let w = self.world()?;
                let head = w.store.head().map_err(explain)?;
                let id = word(field(value, "id")?)?.to_owned();
                let subject = word(field(value, "subject")?)?.to_owned();
                let key = vec![w.policy.scope.clone(), subject];
                let intent = w.policy.preview(&head, &id, &key).map_err(explain)?;
                let event = json!({"status":"preview","intent":intent,"digest":intent.digest()});
                w.screen.pending.insert(id.clone(), intent.key.to_vec());
                w.proposals.insert(id, intent);
                text(event.to_string())
            }
            "deliverIntent" => {
                let w = self.world()?;
                let id = word(field(value, "id")?)?;
                let proposal = w.proposals.get(id).ok_or("unknown intent")?;
                let grant = matches!(field(value, "permitted")?, Held::Bool(true))
                    .then(|| Grant::approve(proposal));
                // Reopen on every delivery. Even a lost response must not
                // require a live process cache for deduplication.
                let store = Store::at(w.dir.path());
                let result = w.policy.deliver(&store, proposal, grant.as_ref());
                let (response, committed) = match result {
                    Ok(r) => (json!({"status":"committed","receipt":r}), true),
                    Err(e) if e.code == "U001" => {
                        (json!({"status":"refused","reason":e.to_string()}), false)
                    }
                    Err(e) => return Err(e.to_string()),
                };
                record([
                    ("response", text(response.to_string())),
                    ("committed", Held::Bool(committed)),
                ])
            }
            "edit" => {
                let w = self.world()?;
                let document = |name| {
                    Ok::<_, String>(match field(value, name)? {
                        Held::Null => None,
                        v => Some(Document::new("change.ebo", word(v)?.to_owned())),
                    })
                };
                let (remove, add) = (document("remove")?, document("add")?);
                let head = w.store.head().map_err(explain)?;
                let edit = Edit {
                    remove,
                    add,
                    graph: None,
                };
                w.store
                    .apply(&head.id, "external edit", edit)
                    .map_err(explain)?;
                Held::Null
            }
            // Follow the journal and check the screen after a step.
            "settle" => {
                let event: Json = serde_json::from_str(word(value)?).map_err(explain)?;
                let w = self.world()?;
                let current = w.store.head().map_err(explain)?;
                let maintenance = if current.id != w.render.base {
                    w.board.advance(&current)?;
                    let fresh = Store::at(w.dir.path()).head().map_err(explain)?;
                    if fresh.id != current.id || fresh.sequence as usize != w.revisions.len() {
                        return Err("journal replay did not reproduce the next revision".into());
                    }
                    let (next, info) = w.board.render(&w.policy, &fresh, html)?;
                    w.render = next;
                    w.revisions.push(info);
                    Some(crate::results::maintenance(&w.board.eligible))
                } else {
                    None
                };
                let delta = w.screen.update(w.render.clone()).map_err(explain)?;
                if w.screen.render() != Some(&w.render) {
                    return Err("inconsistent trace render".into());
                }
                w.events
                    .push(json!({"event":event,"sequence":current.sequence,
                    "maintenance":maintenance,"changes":delta,"display":w.screen.describe(),
                    "verified":true}));
                Held::Null
            }
            "finishTrace" => {
                let w = self.world.take().ok_or("nothing is open")?;
                let head = w.store.head().map_err(explain)?;
                self.result = Some(json!({"initial":w.start,"revisions":w.revisions,
                    "steps":w.events,"sequence":head.sequence,"head":head.id,
                    "assertions":head.data.dataset.to_ebo()}));
                Held::Null
            }
            _ => return Ok(None),
        }))
    }
}

impl Host for Trace {
    fn perform(&mut self, primitive: &str, value: Held) -> Result<Held> {
        match self.perform_trace(primitive, &value)? {
            Some(answer) => Ok(answer),
            None => self.system.perform(primitive, value),
        }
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
    let options = list(opts.iter().map(|a| text(*a)));
    let arguments = vec![
        text(data),
        text(program),
        text(binding),
        text(path),
        options,
    ];
    let mut host = Trace {
        html,
        ..Default::default()
    };
    Tool::named("trace").run("start", arguments, &mut host)?;
    host.result.ok_or_else(|| "the trace did not finish".into())
}
