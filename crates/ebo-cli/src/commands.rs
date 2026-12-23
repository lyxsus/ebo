//! Every command, its arguments and its help. A few everyday commands stand
//! alone. The rest live in a group that says what they are for.
use std::fmt::Write;

pub struct Command {
    pub path: &'static str,
    /// One form per line.
    usage: &'static str,
    about: &'static str,
    options: &'static [(&'static str, &'static str)],
}

const fn cmd(path: &'static str, usage: &'static str, about: &'static str) -> Command {
    Command {
        path,
        usage,
        about,
        options: &[],
    }
}

const GROUPS: &[(&str, &str)] = &[
    ("db", "Keep a graph with its history, query it and edit it"),
    ("data", "Convert and check RDF files"),
    ("package", "Fetch, bundle and publish packages"),
    ("app", "Run services, sessions and long-lived processes"),
    ("model", "Run language models and work with tensors"),
    ("learn", "Discover programs and package skills"),
    ("proof", "Issue and check certificates"),
    ("inspect", "Look inside a program, debug it and time it"),
    ("device", "Run on a chosen device and compare devices"),
];
const SUBGROUPS: &[(&str, &str)] = &[
    ("db sparql", "Query and update with SPARQL"),
    ("data exchange", "Send expressions as RDF"),
    ("app process", "Run a durable process from a log"),
    ("app session", "Run a program that waits for replies"),
    ("app ui", "Inspect cards and replay interactions"),
    ("app cluster", "Run a query plan across local workers"),
    ("model tensor", "Export and inspect tensor files"),
    ("model neural", "Score frames and review proposals"),
    ("learn skill", "Package and verify a skill"),
    ("proof plan", "Audit and replay a query plan"),
];

const JSON: (&str, &str) = ("--json", "Print one JSON document for another program");
const LOCKED: (&str, &str) = (
    "--locked",
    "Fail if a dependency is missing from the lockfile",
);
const OFFLINE: (&str, &str) = ("--offline", "Use only local files and the package cache");
const START: (&str, &str) = ("--start KIND", "Read a program, a dataset or an expression");

const COMMANDS: &[Command] = &[
    cmd("new", "DIR", "Create a project"),
    Command {
        path: "run",
        usage: "[OPTIONS] [FILE]",
        about: "Run a program and print its results",
        options: &[
            JSON,
            ("--select NAME", "Evaluate one name and what it needs"),
            ("--checked", "Stop at an unmet promise"),
            LOCKED,
            OFFLINE,
            ("--allow-network", "Allow supported network dependencies"),
            (
                "--device cpu|auto|metal",
                "Choose where arrays are computed",
            ),
            ("--model FILE", "Supply a scorer"),
            ("--live-ranker FILE", "Rank eligible cards with a model"),
            (
                "--allow-backward ROUTE",
                "Allow gradients for one route, with --model",
            ),
            (
                "--reference",
                "Use direct evaluation instead of selected plans",
            ),
            ("--explicit | --legacy", "Choose how names are imported"),
        ],
    },
    Command {
        path: "check",
        usage: "[OPTIONS] [FILE|-]",
        about: "Find syntax errors, type errors and likely mistakes",
        options: &[
            JSON,
            ("--types", "Also print the type of every name"),
            ("--syntax", "Check syntax only"),
            START,
            LOCKED,
            OFFLINE,
            ("--explicit | --legacy", "Choose how names are imported"),
            (
                "--self-hosted",
                "Use the checker written in Ebo, for scalar programs",
            ),
        ],
    },
    cmd("test", "[FILE|DIR]", "Run test_ and property_ functions"),
    Command {
        path: "fmt",
        usage: "[OPTIONS] [FILE|-]",
        about: "Print the formatted source",
        options: &[
            ("--check", "Report whether formatting would change it"),
            START,
        ],
    },
    cmd("repl", "", "Try expressions one at a time"),
    Command {
        path: "doc",
        usage: "[OPTIONS] [FILE]",
        about: "Print a module's documentation",
        options: &[
            JSON,
            ("--rdf", "Print the public interface as a dataset"),
            LOCKED,
            OFFLINE,
            ("--explicit | --legacy", "Choose how names are imported"),
        ],
    },
    cmd(
        "apply",
        "FILE FUNCTION JSON_ARRAY|@FILE [--steps N]",
        "Call one function",
    ),
    cmd(
        "save",
        "PROGRAM NAME OUTPUT.trig",
        "Save a result with its facts and proofs",
    ),
    cmd(
        "chat",
        "CHECKPOINT [--program FILE] [--device cpu|metal] [--system TEXT] [--think] [--choices JSON|@FILE | --record JSON|@FILE] [--max-tokens N] [--context N] [--temperature T] [--top-k K] [--top-p P] [--seed S] [--stats]",
        "Talk to a local model",
    ),
    cmd(
        "add",
        "ALIAS [--source SOURCE] [--version RANGE] [--revision REF]",
        "Add a dependency",
    ),
    cmd("lsp", "", "Start the language server for an editor"),
    // db
    cmd(
        "db commit",
        "[--journal] PATH BASE DATA",
        "Save a whole dataset. Base 0 creates the database, or a journal directory",
    ),
    cmd("db head", "PATH", "Describe the latest revision"),
    cmd("db show", "PATH [REVISION]", "Print a revision as Ebo data"),
    cmd(
        "db find",
        "PATH s|p|o|g TERM [REVISION]",
        "Find quads by one term",
    ),
    cmd(
        "db patch",
        "PATH BASE DELETE|- INSERT|- [--name NAME] [--graph IRI]",
        "Delete and insert facts. A journal can name the edit and its graph",
    ),
    cmd(
        "db restore",
        "PATH BASE REVISION",
        "Make an earlier revision current",
    ),
    cmd(
        "db watch",
        "PATH START END FILE FUNCTION WORKERS\nJOURNAL PROGRAM PATTERN [--graph IRI] [--infer PROFILE] [--by COLUMN] [--complete IRI ...] [--shapes FILE] [--verify]",
        "Follow a function or a pattern through the history",
    ),
    cmd(
        "db read",
        "PATH REVISION FILE FUNCTION JSON",
        "Call a function on a revision",
    ),
    cmd(
        "db write",
        "PATH REVISION FILE FUNCTION JSON",
        "Commit the edit a function returns",
    ),
    cmd(
        "db slice",
        "PATH REVISION AXIS TERM FILE FUNCTION JSON",
        "Call a function on the quads with one term",
    ),
    cmd(
        "db decide",
        "PATH REVISION AXIS TERM FILE FUNCTION JSON",
        "Commit an edit to the quads with one term",
    ),
    cmd(
        "db follow",
        "PATH START LIMIT IDLE_MS FILE FUNCTION JSON_STATE",
        "Fold new revisions into a state",
    ),
    cmd(
        "db replay",
        "PATH START END FILE FUNCTION",
        "Fold a range of revisions",
    ),
    cmd(
        "db session",
        "PATH FILE checked|vm",
        "Answer queries from standard input",
    ),
    cmd(
        "db serve",
        "PATH FILE PORT ACCESS_FILE",
        "Serve queries and edits over HTTP",
    ),
    cmd("db sparql import", "PATH BASE RDF", "Commit an RDF file"),
    cmd(
        "db sparql query",
        "PATH REVISION FILE [SERVICE_URL ...]",
        "Query a revision",
    ),
    cmd("db sparql update", "PATH BASE FILE", "Commit an update"),
    cmd("db sparql translate", "FILE", "Print a pattern as SPARQL"),
    cmd("db sparql client", "URL FILE", "Query a remote endpoint"),
    cmd(
        "db sparql serve",
        "PATH REVISION PORT [--updates TOKEN_FILE]",
        "Serve a SPARQL endpoint",
    ),
    // data
    cmd(
        "data export",
        "[--profile ebo-data/0.2] [--format ebo|trig|nquads|turtle|ntriples] [--rdf-version 1.1|1.2] FILE|-",
        "Convert a data file to another notation",
    ),
    cmd(
        "data extract",
        "[--format ebo|trig|nquads|turtle|ntriples] [--rdf-version 1.1|1.2] FILE",
        "Export the plain facts in a program",
    ),
    cmd(
        "data roundtrip",
        "[--check] [--profile ebo-data/0.2] FILE|-",
        "Check that a data file survives rewriting",
    ),
    cmd(
        "data exchange inspect",
        "FILE",
        "Describe an encoded expression",
    ),
    cmd(
        "data exchange roundtrip",
        "FILE",
        "Decode and encode an expression",
    ),
    cmd(
        "data exchange emit",
        "NAME FILE",
        "Encode a named expression",
    ),
    cmd(
        "data exchange invoke",
        "[INTEGER ...] FILE",
        "Call an encoded expression",
    ),
    cmd(
        "data exchange compare",
        "PIN TRANSCRIPT PROGRAM",
        "Compare a program with a recorded transcript",
    ),
    // package
    cmd(
        "package fetch",
        "[--update] [--registry DIR] [--allow-network] [--locked] [--offline] FILE",
        "Fetch dependencies and write the lockfile",
    ),
    cmd(
        "package link",
        "[--explicit|--legacy] [--locked] [--offline] [--json] [FILE]",
        "Show every module and where its names come from",
    ),
    cmd(
        "package build",
        "FILE OUTPUT [--executable]",
        "Bundle a program and its sources, alone or with the runtime",
    ),
    cmd(
        "package invoke",
        "BUNDLE FUNCTION JSON_ARRAY",
        "Call a function in a bundle",
    ),
    cmd(
        "package release",
        "DIR OUTPUT",
        "Test a project and build a release",
    ),
    cmd(
        "package publish",
        "DIR REGISTRY",
        "Test a project and add it to a registry",
    ),
    cmd("package std", "DIR", "Write the editable standard modules"),
    // app
    cmd(
        "app serve",
        "FILE DIR PORT [--users FILE]",
        "Serve an application over HTTP",
    ),
    cmd(
        "app state",
        "FILE DIR [JSON]",
        "Start or update stored state",
    ),
    cmd(
        "app transaction",
        "FILE DIR [JSON]",
        "Update stored state in one transaction",
    ),
    cmd(
        "app subscribe",
        "DIR FROM [--follow]",
        "Print state changes",
    ),
    cmd(
        "app stream",
        "FILE FUNCTION JOBS [--replies FILE] [--handlers FILE] [--history record|replay] [--contract FILE] [--read KEY=FILE] [--timeout-ms N] [--cancel-file FILE]",
        "Run jobs that ask for outside values",
    ),
    cmd(
        "app actors",
        "FILE HANDLER WORKERS BATCH",
        "Run message handlers in parallel",
    ),
    cmd(
        "app io",
        "FILE JSON [--grant KIND KEY TARGET ...] [--record LOG | --replay LOG]",
        "Run a program with granted files, URLs or commands",
    ),
    cmd("app process start", "FILE LOG JSON", "Start a process"),
    cmd(
        "app process resident",
        "FILE LOG",
        "Keep a process in memory",
    ),
    cmd(
        "app process schedule",
        "FILE ROUNDS LOG ...",
        "Take turns between processes",
    ),
    cmd("app process inspect", "FILE LOG", "Show the current state"),
    cmd(
        "app process reply",
        "FILE LOG BASE KEY JSON",
        "Answer a request",
    ),
    cmd(
        "app process fulfill",
        "FILE LOG BASE --grant KIND KEY TARGET",
        "Answer a request from a grant",
    ),
    cmd("app process cancel", "FILE LOG BASE", "Cancel a process"),
    cmd(
        "app process branch",
        "FILE LOG REVISION DEST",
        "Copy a process from a revision",
    ),
    cmd(
        "app session start",
        "[--locked] [--offline] PROGRAM TARGET SESSION OUT",
        "Run until the first request",
    ),
    cmd("app session inspect", "IN", "Show a checkpoint"),
    cmd(
        "app session resume",
        "[--locked] [--offline] PROGRAM IN REPLY OUT --permit CHANNEL",
        "Continue with a reply",
    ),
    cmd(
        "app session replay",
        "[--locked] [--offline] PROGRAM IN",
        "Recompute a checkpoint",
    ),
    cmd(
        "app session serve",
        "[--locked] [--offline] PROGRAM TARGET [--permit CHANNEL ...] [--capacity N] [--model-cache-mib N] [--device cpu|auto|metal]",
        "Keep sessions in memory",
    ),
    cmd(
        "app ui play",
        "[--locked] [--offline] FILE HISTORY [--permit ID ...]",
        "Try an interface in the terminal",
    ),
    cmd(
        "app ui replay",
        "[--html] [--locked] [--offline] FILE HISTORY [--model MODEL | --live-ranker MODEL [--device cpu|auto|metal]] [KEY_IRI ...]",
        "Replay a history of edits",
    ),
    cmd(
        "app ui inspect",
        "[--html] FILE [GRAPH_IRI ...]",
        "Show the cards in a program",
    ),
    cmd(
        "app ui trace",
        "[--html] DATA PROGRAM POLICY SCRIPT [--permit ID ...] [--live-ranker MODEL --features PATTERN]",
        "Replay actions and their approvals",
    ),
    cmd(
        "app cluster run",
        "FILE DEPLOYMENT VIEW GRANT DIR [--reverse] [--drop SITE] [--pause-after N] [--verify]",
        "Run a plan on local workers",
    ),
    cmd(
        "app cluster resume",
        "FILE DEPLOYMENT VIEW GRANT DIR [--reverse] [--drop SITE] [--pause-after N] [--verify]",
        "Continue a paused run",
    ),
    cmd(
        "app cluster audit",
        "FILE DEPLOYMENT",
        "Check where facts are placed",
    ),
    cmd(
        "app cluster worker",
        "",
        "Serve one worker. Runs start these themselves",
    ),
    // model
    cmd(
        "model generate",
        "PROGRAM CHECKPOINT JSON_IDS|--prompt TEXT --steps N [--choices JSON|@FILE | --record JSON|@FILE] [--device cpu|metal] [--kv-cache [--prefill-chunk N]] [--plan] [--no-fusion] [--temperature T] [--top-k K] [--top-p P] [--seed S] [--logits FILE | --trace FILE]",
        "Generate text from a local checkpoint",
    ),
    cmd(
        "model tokenize",
        "MODEL TEXT [--chat]",
        "Show the tokens in a text",
    ),
    cmd(
        "model quantize",
        "INPUT.safetensors OUTPUT.safetensors",
        "Write a smaller checkpoint",
    ),
    cmd(
        "model export",
        "[--locked] [--offline] PROGRAM BINDING",
        "Write trained parameters",
    ),
    cmd(
        "model inspect",
        "[--locked] [--offline] PROGRAM BINDING",
        "Describe trained parameters",
    ),
    cmd(
        "model branch",
        "PROGRAM STEPS.json",
        "Try several continuations",
    ),
    cmd("model document", "FILE", "Extract the text of a document"),
    cmd(
        "model investigate",
        "POLICY MODEL FILE QUESTION [--metal]",
        "Find passages that answer a question",
    ),
    cmd(
        "model tensor export",
        "PROGRAM OUTPUT NAME ...",
        "Write tensors to a file",
    ),
    cmd("model tensor inspect", "FILE", "List the tensors in a file"),
    cmd(
        "model tensor inline",
        "FILE NAME",
        "Print a tensor as Ebo source",
    ),
    cmd(
        "model tensor roundtrip",
        "FILE OUTPUT",
        "Copy a file through the reader",
    ),
    cmd(
        "model neural run",
        "MODEL FRAME [--compact] [--allow-backward ROUTE --incoming GRADIENTS]",
        "Score a frame in this process",
    ),
    cmd(
        "model neural exchange",
        "MODEL FRAME [--compact] [--allow-backward ROUTE --incoming GRADIENTS]",
        "Score a frame in another process",
    ),
    cmd(
        "model neural serve",
        "MODEL [--compact] [--allow-backward ROUTE]",
        "Answer one frame from standard input",
    ),
    cmd("model neural pack", "FRAME [--compact]", "Encode a frame"),
    cmd(
        "model neural inspect",
        "",
        "Describe a packet from standard input",
    ),
    cmd("model neural attention", "POOL", "Merge attention pools"),
    cmd(
        "model neural propose",
        "MODEL FRAME SUBJECT PREDICATE OBJECT [--json]",
        "Propose a fact with its score",
    ),
    cmd(
        "model neural accept",
        "JOURNAL MODEL FRAME SUBJECT PREDICATE OBJECT --approve ID",
        "Add an approved proposal to a journal",
    ),
    // learn
    cmd(
        "learn discover",
        "FILE DEVICE [--edits | --rounds N | --policy N]",
        "Find a smaller state for a function",
    ),
    cmd(
        "learn synthesize",
        "FILE DEVICE [--learn BOUND] [JSON_ACTION_IRIS|--rdf]",
        "Build a controller from examples",
    ),
    cmd("learn skill pack", "SPEC OUTPUT", "Build a skill package"),
    cmd("learn skill inspect", "FILE", "Describe a package"),
    cmd(
        "learn skill verify",
        "FILE [--expect SHA256]",
        "Check a package",
    ),
    cmd("learn skill unpack", "FILE DIR", "Extract a package"),
    cmd(
        "learn skill witness",
        "SOURCE",
        "Describe the reference program",
    ),
    cmd(
        "learn skill contract",
        "BANK [PROBES]",
        "Describe an operation bank",
    ),
    cmd(
        "learn skill run",
        "FILE --expect SHA256 --bank BANK --input INPUT [--plan PLAN]",
        "Run a skill",
    ),
    cmd(
        "learn skill discover",
        "FILE --expect SHA256 --bank BANK [--uses N] [--bytes N] [--output PLAN]",
        "Look for a cheaper layout",
    ),
    cmd(
        "learn skill verify-plan",
        "FILE --expect SHA256 --bank BANK --plan PLAN",
        "Check a layout",
    ),
    // proof
    cmd(
        "proof issue",
        "PROGRAM [NAME]",
        "Write a certificate for one why or evidenceFor result",
    ),
    cmd(
        "proof verify",
        "PROGRAM CERTIFICATE|- [NAME]",
        "Check a certificate",
    ),
    cmd(
        "proof export",
        "PROGRAM CERTIFICATE|- [NAME]",
        "Write a certificate's kernel steps for the Lean check",
    ),
    cmd(
        "proof compile",
        "SOURCE",
        "Compile a scalar program with its proof",
    ),
    cmd(
        "proof verify-code",
        "SOURCE ARTIFACT|- [--run]",
        "Check compiled code against its source",
    ),
    cmd("proof plan audit", "FILE PLAN VIEW", "Check a query plan"),
    cmd(
        "proof plan replay",
        "FILE PLAN VIEW SCRIPT [--readable MASK] [--allow-reference]",
        "Replay a plan's reads",
    ),
    // inspect
    cmd(
        "inspect tree",
        "[--start program|dataset|expression] FILE|-",
        "Print the syntax tree",
    ),
    cmd(
        "inspect symbols",
        "[--start program|dataset|expression] [FILE|-]",
        "List definitions and positions",
    ),
    cmd(
        "inspect effects",
        "FILE FUNCTION [--prove-reader]",
        "Show what a function reads and writes",
    ),
    cmd(
        "inspect infer",
        "FILE NAME",
        "Infer the contract of a definition",
    ),
    cmd("inspect coverage", "FILE", "Run the tests and count lines"),
    cmd(
        "inspect debug",
        "FILE FUNCTION JSON_ARRAY",
        "Step through a call",
    ),
    cmd(
        "inspect vm",
        "FILE FUNCTION JSON_ARRAY [--trace | --jit]",
        "Call a function on the virtual machine",
    ),
    cmd(
        "inspect profile",
        "FILE FUNCTION JSON_ROWS",
        "Time the compiled forms of a function",
    ),
    cmd(
        "inspect bench",
        "FILE FUNCTION JSON_ARRAY COUNT",
        "Time repeated calls",
    ),
    cmd(
        "inspect limit",
        "MS FILE FUNCTION JSON_ARRAY",
        "Call a function with a time limit",
    ),
    cmd(
        "inspect maintain",
        "FILE NAME [--verify]",
        "Show how a view is kept up to date",
    ),
    // device
    cmd(
        "device compute",
        "FILE FUNCTION JSON_ARGS|- DEVICE",
        "Run a function on a device",
    ),
    cmd(
        "device accelerate",
        "FILE FUNCTION --device auto|cpu|metal|cuda|tpu|xla-cpu|webgpu [--stablehlo OUTPUT]",
        "Compile a function for a device",
    ),
    cmd(
        "device native",
        "FILE DEST [FUNCTION]",
        "Compile a scalar file or one numeric function to a native program",
    ),
    cmd(
        "device jit",
        "FILE FUNCTION [--check]",
        "Answer rows of inputs from standard input with machine code",
    ),
    cmd(
        "device gpu",
        "FILE FUNCTION [--check]",
        "Answer all rows from standard input with one Metal kernel",
    ),
    cmd(
        "device coverage",
        "PATH [PATH...]",
        "Report how many functions compile to machine code, and why others do not",
    ),
    cmd(
        "device compare",
        "FILE FUNCTION DEVICES COUNT",
        "Compare results across devices",
    ),
];

/// Names whose new home cannot be found by looking for the same word.
const MOVED: &[(&str, &str)] = &[
    ("lint", "check"),
    ("typecheck", "check"),
    ("store", "db"),
    ("dataset", "db"),
    ("verify", "proof verify-code"),
    ("serve", "app serve"),
    ("session", "app session"),
];

pub enum Request {
    Help(String),
    Run(&'static Command, Vec<String>),
}

fn is_help(s: &str) -> bool {
    matches!(s, "--help" | "-h")
}

/// Split the command from its arguments, or answer a request for help.
pub fn parse(mut args: Vec<String>) -> Result<Request, String> {
    let help = args.first().is_none_or(|a| a == "help" || is_help(a));
    if help && !args.is_empty() {
        args.remove(0);
    }
    if args.is_empty() {
        return Ok(Request::Help(overview()));
    }
    for n in (1..=args.len().min(3)).rev() {
        let path = args[..n].join(" ");
        if let Some(c) = COMMANDS.iter().find(|c| c.path == path) {
            let rest = args.split_off(n);
            if help || rest.iter().any(|a| is_help(a)) {
                return Ok(Request::Help(c.help()));
            }
            return Ok(Request::Run(c, rest));
        }
        if let Some((_, about)) = GROUPS.iter().chain(SUBGROUPS).find(|(g, _)| *g == path) {
            let listing = group(&path, about);
            return match args.get(n) {
                None => Ok(Request::Help(listing)),
                Some(a) if is_help(a) => Ok(Request::Help(listing)),
                Some(a) => Err(format!(
                    "unknown command {a:?} in ebo {path}{}\n\n{listing}",
                    suggestion(&args[..n + 1])
                )),
            };
        }
    }
    Err(format!(
        "unknown command {:?}{}\nRun ebo help to see the commands.",
        args[0],
        suggestion(&args[..1])
    ))
}

fn suggestion(typed: &[String]) -> String {
    let word = typed.last().map_or("", String::as_str);
    let moved = MOVED
        .iter()
        .find(|(old, _)| typed.len() == 1 && *old == word);
    let all = || {
        let groups = GROUPS.iter().chain(SUBGROUPS).map(|(g, _)| *g);
        COMMANDS.iter().map(|c| c.path).chain(groups)
    };
    let mut found: Vec<&str> = match moved {
        Some((_, new)) => vec![new],
        None => all()
            .filter(|p| p.rsplit(' ').next() == Some(word))
            .collect(),
    };
    if found.is_empty() {
        let typed = typed.join(" ");
        found = nearest(&typed, all()).into_iter().collect();
    }
    // The shortest path is the most likely meaning of a shared word.
    found.sort_by_key(|p| p.split(' ').count());
    match found.first() {
        Some(p) => format!(". Did you mean ebo {p}?"),
        None => String::new(),
    }
}

fn nearest<'a>(word: &str, choices: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    choices
        .map(|c| (distance(word, c), c))
        .min_by_key(|(d, _)| *d)
        .filter(|(d, _)| *d <= 1 + word.len() / 5)
        .map(|(_, c)| c)
}

/// Count the inserted, dropped, replaced and swapped letters between two words.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<_>, Vec<_>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let above = &rows[i - 1];
            let mut best = (above[j - 1] + usize::from(a[i - 1] != b[j - 1]))
                .min(above[j].min(row[j - 1]) + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

fn columns(out: &mut String, rows: &[(&str, &str)]) {
    let width = rows.iter().map(|(a, _)| a.len()).max().unwrap_or(0);
    for (name, about) in rows {
        writeln!(out, "  {name:width$}  {about}").unwrap();
    }
}

fn overview() -> String {
    let mut out = "Usage: ebo COMMAND [ARGUMENTS]\n\nEveryday commands\n".to_owned();
    let daily: Vec<_> = COMMANDS
        .iter()
        .filter(|c| !c.path.contains(' '))
        .map(|c| (c.path, c.about))
        .collect();
    columns(&mut out, &daily);
    out.push_str("\nMore commands, by purpose\n");
    columns(&mut out, GROUPS);
    out.push_str(
        "\nRun ebo GROUP to list its commands, or add --help to any command.\n\
         Put --memory-limit SIZE|none before a command to change the memory limit.\n",
    );
    out
}

fn group(path: &str, about: &str) -> String {
    let mut out = format!("{about}\n\nUsage: ebo {path} COMMAND [ARGUMENTS]\n\n");
    let mut rows: Vec<(&str, &str)> = vec![];
    for (p, about) in COMMANDS
        .iter()
        .map(|c| (c.path, c.about))
        .chain(SUBGROUPS.iter().copied())
    {
        if let Some(name) = p.strip_prefix(path).and_then(|p| p.strip_prefix(' '))
            && !name.contains(' ')
        {
            rows.push((name, about));
        }
    }
    columns(&mut out, &rows);
    out
}

impl Command {
    fn usage(&self) -> String {
        let mut out = String::new();
        for (i, form) in self.usage.split('\n').enumerate() {
            let lead = if i == 0 { "Usage:" } else { "      " };
            writeln!(
                out,
                "{}",
                format!("{lead} ebo {} {form}", self.path).trim_end()
            )
            .unwrap();
        }
        out
    }
    fn help(&self) -> String {
        let mut out = format!("{}\n\n{}", self.about, self.usage());
        if !self.options.is_empty() {
            out.push('\n');
            columns(&mut out, self.options);
        }
        out
    }
    fn flags(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.usage)
            .chain(self.options.iter().map(|(o, _)| *o))
            .flat_map(|s| s.split([' ', '[', ']', '|', '\n']))
            .filter(|s| s.starts_with("--"))
    }
    /// Explain arguments that fit none of this command's forms.
    pub fn mistake(&self, args: &[String]) -> String {
        let unknown = args
            .iter()
            .find(|a| a.starts_with("--") && !self.flags().any(|f| f == *a));
        let problem = match unknown {
            Some(flag) => {
                let near = nearest(flag, self.flags())
                    .map(|f| format!(". Did you mean {f}?"))
                    .unwrap_or_default();
                format!("unknown option {flag}{near}")
            }
            None if args.is_empty() => "missing arguments".into(),
            None => "these arguments don't fit".into(),
        };
        format!(
            "{problem}\n{}Run ebo {} --help for details.",
            self.usage(),
            self.path
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }
    fn error(s: &str) -> String {
        parse(words(s)).err().unwrap()
    }

    #[test]
    fn every_command_is_unique_and_listed_once() {
        for (i, c) in COMMANDS.iter().enumerate() {
            assert!(!c.about.is_empty() && !c.about.ends_with('.'), "{}", c.path);
            assert!(COMMANDS[..i].iter().all(|d| d.path != c.path), "{}", c.path);
            if let Some((parent, _)) = c.path.rsplit_once(' ') {
                assert!(
                    GROUPS.iter().chain(SUBGROUPS).any(|(g, _)| *g == parent),
                    "{} has no group",
                    c.path
                );
            }
        }
        // Everyday use stays short enough to read at a glance.
        assert!(COMMANDS.iter().filter(|c| !c.path.contains(' ')).count() <= 13);
    }

    #[test]
    fn commands_split_from_arguments_at_every_depth() {
        for (line, path, rest) in [
            ("run a.ebo", "run", 1),
            ("db show a.db 2", "db show", 2),
            ("app process start a b {}", "app process start", 3),
        ] {
            let Ok(Request::Run(c, args)) = parse(words(line)) else {
                panic!("{line}");
            };
            assert_eq!((c.path, args.len()), (path, rest));
        }
        for line in [
            "",
            "help",
            "--help",
            "db",
            "help db",
            "run --help",
            "db show -h",
            "app ui",
        ] {
            assert!(matches!(parse(words(line)), Ok(Request::Help(_))), "{line}");
        }
    }

    #[test]
    fn mistakes_name_the_closest_command_or_option() {
        assert!(error("rnu a.ebo").contains("Did you mean ebo run?"));
        assert!(error("generate a").contains("Did you mean ebo model generate?"));
        assert!(error("typecheck a").contains("Did you mean ebo check?"));
        assert!(error("db shwo a").contains("Did you mean ebo db show?"));
        assert!(!error("zzzzzz").contains("Did you mean"));
        let run = COMMANDS.iter().find(|c| c.path == "run").unwrap();
        let text = run.mistake(&words("--jsn a.ebo"));
        assert!(text.contains("unknown option --jsn. Did you mean --json?"));
        assert!(text.lines().count() <= 4, "{text}");
    }
}
