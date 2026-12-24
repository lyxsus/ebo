use super::*;
use crate::host::Fetch;
use ebo_modules::content_id;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use url::Url;

static CALLS: AtomicUsize = AtomicUsize::new(0);

/// `ebo package fetch` with these downloads. The answer is the new lock.
fn fetch(root: &Path, entry: &Path, web: Option<Fetch>, update: bool) -> Result<String> {
    let place = place(root, Value::Null, web.is_some())?;
    let arguments = vec![place, text(entry.to_str().unwrap()), Value::Bool(update)];
    run("fetch", arguments, &mut Files::new(web.unwrap_or(denied)))?;
    Ok(lock(root))
}

fn denied(url: &Url) -> Result<Vec<u8>> {
    panic!("unexpected download of {url}")
}

fn lock(root: &Path) -> String {
    fs::read_to_string(root.join(LOCK)).unwrap()
}

/// `ebo package fetch --locked` for an entry with this text.
fn recover(root: &Path, entry: &Path, source: &str, web: Option<Fetch>) -> Result<Value> {
    let project = Project::open(root)?;
    let source = record([
        ("location", text(entry.to_str().unwrap())),
        ("kind", text("text")),
        (
            "bytes",
            Value::Bytes(std::rc::Rc::new(source.as_bytes().to_vec().into())),
        ),
        ("shards", list([].into_iter())),
        ("profile", profile_name(project.profile())),
        ("components", Value::Null),
        ("iri", Value::Null),
    ]);
    let place = place(root, Value::Null, web.is_some())?;
    let mut files = Files::new(web.unwrap_or(denied));
    run("recover", vec![place, project.state, source], &mut files)
}

/// Check a project against its lock, as `--locked` does.
fn validate(root: &Path, entry: &Path) -> Result<Project> {
    let mut project = Project::open(root)?;
    let mut entry = Source::new(entry.to_str().unwrap(), "").with_profile(project.profile());
    project.configure(&mut entry, Profile::Auto, true)?;
    Ok(project)
}

/// The digest that a lock has for a location.
fn pin(lock: &str, location: &str) -> Option<String> {
    let row = lock
        .lines()
        .find(|l| l.contains(&format!("location \"{location}\"")))?;
    Some(row.split("sha256 \"").nth(1)?.split('"').next()?.into())
}

fn blob(root: &Path, pin: &str) -> PathBuf {
    root.join(".ebo/cache").join(format!("{pin}.blob"))
}

fn modules_of_app(url: &Url) -> Result<Vec<u8>> {
    CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(match url.as_str() {
        "https://modules.invalid/api/main.ebo" => {
            br#"pub result = src::"../shared.ebo"::number. explode = 1 / 0."#.to_vec()
        }
        "https://modules.invalid/shared.ebo" => b"pub number = 12.".to_vec(),
        "https://modules.invalid/other.ebo" => b"pub another = 3.".to_vec(),
        _ => return Err(format!("unexpected network request {url}")),
    })
}

#[test]
fn nested_urls_require_acquisition_and_replay_without_network_or_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let root = &tmp.path().canonicalize().unwrap();
    let path = root.join("script.ebo");
    let src = r#"a = src::<https://modules.invalid/api/main.ebo>. b = src::("https://modules.invalid/api/main.ebo"). result = a::result + b::result."#;
    fs::write(&path, src).unwrap();
    let refused = fetch(root, &path, None, false).unwrap_err();
    assert!(refused.contains("offline"), "{refused}");
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    let first = fetch(root, &path, Some(modules_of_app), false).unwrap();
    assert_eq!(CALLS.load(Ordering::Relaxed), 2);
    assert_eq!(first.matches(": Resource {").count(), 2);
    let mut project = Project::open(root).unwrap();
    let mut entry = Source::new(path.to_str().unwrap(), src);
    project.configure(&mut entry, Profile::Auto, true).unwrap();
    let graph = Program::link(entry, |from, req| project.import(from, req).unwrap()).unwrap();
    project.verify_link(&graph).unwrap();
    assert_eq!(graph.modules().len(), 3);
    let mut deny = |_: &str, _: &str| -> Result<Source> { panic!("no host reads expected") };
    let mut engine = ebo_runtime::program::Engine::new(&graph, &mut deny);
    let report = engine.run_checked(Some("result")).unwrap();
    assert!(matches!(report.values[0].1, Value::Integer(24)));
    let changed: Fetch = |url| {
        if url.path() == "/shared.ebo" {
            Ok(b"pub number = 123.".to_vec())
        } else {
            modules_of_app(url)
        }
    };
    let refused = fetch(root, &path, Some(changed), false).unwrap_err();
    assert!(refused.contains("SHA-256 mismatch"), "{refused}");
    assert_eq!(lock(root), first);
    let cache = blob(
        root,
        &pin(&first, "https://modules.invalid/shared.ebo").unwrap(),
    );
    fs::rename(&cache, root.join("old")).unwrap();
    let refused = recover(root, &path, src, Some(changed)).map(|_| ());
    assert!(refused.unwrap_err().contains("mismatch"));
    assert!(!cache.exists());
    // A stale URL in an old lock can never initiate I/O by itself.
    let unasked: Fetch = |_| panic!("unreferenced URL fetched");
    assert!(recover(root, &path, "result = 1.", Some(unasked)).is_err());
    assert!(!cache.exists());
    recover(root, &path, src, Some(modules_of_app)).unwrap();
    validate(root, &path).unwrap();
    assert_ne!(fetch(root, &path, Some(changed), true).unwrap(), first);
}

#[test]
fn alias_swaps_cannot_substitute_identical_local_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = &tmp.path().canonicalize().unwrap();
    fs::write(
        root.join(MANIFEST),
        r#":: = <ebo:project/>.
        project: Package { name "app"; version "1.0.0"; edition "2027"; dependencies [east, west] }.
        east: Dependency { source "./east" }. west: Dependency { source "./west" }."#,
    )
    .unwrap();
    for name in ["east", "west"] {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join(MANIFEST),
            r#":: = <ebo:project/>.
            project: Package { name "same"; version "1.0.0"; edition "2027" }."#,
        )
        .unwrap();
        fs::write(dir.join("lib.ebo"), "pub v = 9.").unwrap();
    }
    let main = root.join("main.ebo");
    fs::write(&main, "x = packages::west::v. y = packages::east::v.").unwrap();
    let first = fetch(root, &main, None, false).unwrap();
    validate(root, &main).unwrap();
    let target = |alias: &str| {
        let row = first
            .lines()
            .find(|l| l.contains(&format!("alias \"{alias}\"")));
        let target = row.unwrap().split("target ").nth(1).unwrap();
        target.split(' ').next().unwrap().to_owned()
    };
    let (east, west) = (target("east"), target("west"));
    assert_ne!(east, west);
    let swapped = first
        .replace(&format!("target {east}"), "target ?")
        .replace(&format!("target {west}"), &format!("target {east}"))
        .replace("target ?", &format!("target {west}"));
    fs::write(root.join(LOCK), swapped).unwrap();
    let refused = validate(root, &main).map(|_| ()).unwrap_err();
    assert!(refused.contains("locked source mismatch"), "{refused}");
}

#[test]
fn remote_module_has_no_local_privileges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = &tmp.path().canonicalize().unwrap();
    let app = root.join("app.ebo");
    for path in [
        "file:///private.ebo",
        "project::secrets",
        "packages::local",
        "http://example.invalid",
    ] {
        fs::write(&app, r#"x = src::"https://example.invalid/app.ebo"::x."#).unwrap();
        thread_local! {
            static PATH: std::cell::RefCell<String> = Default::default();
        }
        PATH.set(format!("pub x = src::{path:?}."));
        let web: Fetch = |url| {
            assert_eq!(url.path(), "/app.ebo");
            Ok(PATH.with_borrow(|p| p.clone().into_bytes()))
        };
        assert!(fetch(root, &app, Some(web), false).is_err());
    }
    let main = root.join("main.ebo");
    let src = "out = packages::api::result.";
    fs::write(&main, src).unwrap();
    fs::write(
        root.join(MANIFEST),
        r#":: = <ebo:project/>.
        project: Package { name "user"; edition "2027"; version "1.0.0"; dependencies [api] }.
        api: Dependency { source <https://api.invalid/v3/package.ebo>; version "^3" }."#,
    )
    .unwrap();
    let web: Fetch = |url| {
        assert_eq!(url.host_str(), Some("api.invalid"));
        let bytes: &[u8] = match url.path() {
            "/v3/package.ebo" => br#":: = <ebo:project/>.
                project: Package { name "demo"; version "3.4.0"; edition "2027"; dependencies [base] }.
                base: Dependency { source "./support/package.ebo"; version "~1.2" }."#,
            "/v3/lib.ebo" => br#"pub result = src::"./tools.ebo"::value + packages::base::n."#,
            "/v3/tools.ebo" => b"pub value = 7.",
            "/v3/support/package.ebo" => br#":: = <ebo:project/>.
                project: Package { name "support"; version "1.2.0"; edition "2027" }."#,
            "/v3/support/lib.ebo" => b"pub n = 2.",
            _ => panic!("unexpected read {url}"),
        };
        Ok(bytes.to_vec())
    };
    let first = fetch(root, &main, Some(web), false).unwrap();
    assert_eq!(first.matches(": Resource {").count(), 3);
    assert_eq!(first.matches("source \"https://api.invalid/v3/").count(), 2);
    // A direct URL to a file of a package has to have the same digest.
    for agrees in [true, false] {
        let name = "tools.ebo";
        let row = first
            .lines()
            .find(|l| l.contains(&format!("/{name}\"; sha256")));
        let own = row.unwrap().split("sha256 \"").nth(1).unwrap()[..64].to_owned();
        let digest = if agrees { own } else { content_id(b"changed") };
        let count = first.matches(": Resource {").count();
        let url = format!("https://api.invalid/v3/{name}");
        // Locations are in order, and URLs come before package names.
        let mut rows: Vec<_> = first.lines().map(str::to_owned).collect();
        let at = rows
            .iter()
            .position(|l| l.starts_with("resource0:"))
            .unwrap();
        for i in (0..count).rev() {
            rows[at + i] =
                rows[at + i].replace(&format!("resource{i}:"), &format!("resource{}:", i + 1));
        }
        rows.insert(
            at,
            format!("resource0: Resource {{ location \"{url}\"; sha256 \"{digest}\" }}."),
        );
        fs::write(root.join(LOCK), rows.join("\n") + "\n").unwrap();
        match agrees {
            true => drop(Project::open(root).unwrap()),
            false => assert_eq!(
                Project::open(root).map(|_| ()).unwrap_err(),
                format!("{LOCK}: conflicting pins at {url}")
            ),
        }
    }
    fs::write(root.join(LOCK), &first).unwrap();
    fs::rename(root.join(".ebo/cache"), root.join("warm")).unwrap();
    assert!(recover(root, &main, src, None).is_err());
    recover(root, &main, src, Some(web)).unwrap();
    let project = validate(root, &main).unwrap();
    assert_eq!(lock(root), first);
    let entry = Source::new(main.to_str().unwrap(), src).with_profile(project.profile());
    Program::link(entry, |from, req| project.import(from, req).unwrap()).unwrap();
}
