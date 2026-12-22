mod common;
use common::*;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn manifest(dir: &Path, name: &str, version: &str, deps: &str, extra: &str) {
    put(
        dir,
        "package.ebo",
        &format!(
            r#"
:: = <ebo:project/>.
project: Package {{ name "{name}"; version "{version}"; edition "2027"; dependencies [{deps}] }}.
{extra}
"#
        ),
    );
}

#[test]
fn resolution_is_portable_repeatable_and_locked() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let registry = root.join("registry");
    manifest(
        &app,
        "app",
        "0.1.0",
        "nn2, nn3, helper",
        r#"
nn2: Dependency { source <pkg:neural>; version "^2" }.
nn3: Dependency { source <pkg:neural>; version "^3" }.
helper: Dependency { source "../helper" }."#,
    );
    let helper = root.join("helper");
    manifest(&helper, "helper", "1.0.0", "", "");
    put(&helper, "lib.ebo", "pub k = src::consts::n.");
    let constant = put(&helper, "consts.ebo", "pub n = 7.");
    for (version, number) in [
        ("2.3.4", 20),
        ("2.4.0", 24),
        ("3.0.0", 30),
        ("3.1.0-beta.1", 31),
    ] {
        let module = registry.join("neural").join(version);
        manifest(
            &module,
            "neural",
            version,
            "math",
            r#"math: Dependency { source <pkg:math>; version ">=1.0.0 <1.2.0" }."#,
        );
        put(
            &module,
            "lib.ebo",
            &format!("pub value = {number} + packages::math::delta."),
        );
    }
    let math = registry.join("math/1.1.1");
    manifest(&math, "math", "1.1.1", "", "");
    put(&math, "lib.ebo", "pub delta = 1.");
    // A newer release has no admissible transitive resolution.
    let broken = registry.join("neural/3.2.0");
    manifest(
        &broken,
        "neural",
        "3.2.0",
        "math",
        r#"math: Dependency { source <pkg:math>; version "^4" }."#,
    );
    put(&broken, "lib.ebo", "pub value = 0.");
    let source = r#"{ nn2, nn3 } = packages. u = packages::helper. result = nn2::value + nn3::value + u::k."#;
    let main = put(&app, "main.ebo", source);
    let run = |folder: &Path| {
        invoke(
            folder,
            &main,
            &[
                "run",
                "--locked",
                "--offline",
                "--select",
                "result",
                "--checked",
                "--json",
            ],
        )
    };
    failure(run(root), "missing package.lock.ebo");
    let fetch = || invoke(root, &main, &["package", "fetch", "--registry", "registry"]);
    success(fetch());
    let path = app.join("package.lock.ebo");
    let lock = fs::read_to_string(&path).unwrap();
    assert!(!lock.contains(root.to_str().unwrap()));
    for needle in [
        "2.4.0",
        "3.0.0",
        "1.1.1",
        "nn2",
        "nn3",
        "std",
        "helper",
        "consts.ebo",
    ] {
        assert!(lock.contains(needle), "{lock}")
    }
    assert!(!lock.contains("3.2.0"));
    success(invoke(root, &path, &["check", "--start", "dataset"]));
    success(fetch());
    assert_eq!(fs::read_to_string(&path).unwrap(), lock);
    // A clean machine can hydrate exactly the selected registry tree from
    // the configured root even after a better candidate appears.
    fs::rename(app.join(".ebo/cache"), root.join("warm-cache")).unwrap();
    let better = registry.join("neural/2.8.0");
    manifest(&better, "neural", "2.8.0", "", "");
    put(&better, "lib.ebo", "pub value = 200.");
    let rehydrate = || {
        invoke(
            root,
            &main,
            &[
                "package",
                "fetch",
                "--registry",
                "registry",
                "--offline",
                "--locked",
            ],
        )
    };
    put(&math, "lib.ebo", "pub delta = 999.");
    failure(rehydrate(), "SHA-256 mismatch");
    put(&math, "lib.ebo", "pub delta = 1.");
    success(rehydrate());
    assert_eq!(fs::read_to_string(&path).unwrap(), lock);
    fs::rename(&registry, root.join("registry-disabled")).unwrap();
    for dir in [&app, root] {
        let value: serde_json::Value = serde_json::from_str(&success(run(dir))).unwrap();
        assert_eq!(value["values"]["result"], 63);
    }
    success(invoke(
        root,
        &main,
        &["package", "fetch", "--offline", "--locked"],
    ));
    put(&app, "main.ebo", &source.replace("u::k.", "u::k + 1."));
    success(run(root));
    fs::write(&constant, "pub n = 9.").unwrap();
    failure(run(root), "SHA-256 mismatch");
    fs::write(&constant, "pub n = 7.").unwrap();
    put(&app, "main.ebo", "result = 0.");
    failure(run(root), "removed import");
    put(&app, "main.ebo", source);
    let cache = app.join(".ebo/cache");
    let file = fs::read_dir(&cache)
        .unwrap()
        .find_map(|e| {
            let f = e.unwrap().path();
            (fs::read_to_string(&f).unwrap() == "pub delta = 1.").then_some(f)
        })
        .unwrap();
    fs::write(&file, "pub delta = 2.").unwrap();
    failure(run(root), "SHA-256 mismatch");
    fs::rename(&file, app.join("unused")).unwrap();
    failure(run(root), "missing cache entry");
    manifest(&app, "app", "0.2.0", "", "");
    failure(run(root), "stale package.lock.ebo");
}

#[test]
fn add_is_data_only_and_reports_conflict_chain() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let add = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(root)
            .arg("add")
            .args(args)
            .output()
            .unwrap()
    };
    success(add(&["engine", "--source", "pkg:nn", "--version", "^1"]));
    success(add(&["extra", "--source", "pkg:nn", "--version", "*"]));
    failure(add(&["extra"]), "already exists");
    let dir = root.join("registry/nn/1.0.0");
    manifest(
        &dir,
        "nn",
        "1.0.0",
        "inner",
        r#"inner: Dependency { source <pkg:kernel>; version "~3.1" }."#,
    );
    put(&dir, "lib.ebo", "pub noop = 1.");
    fs::create_dir_all(root.join("registry/kernel/2.0.0")).unwrap();
    let main = put(root, "main.ebo", "a = packages::engine.");
    let err = failure(
        invoke(root, &main, &["package", "fetch", "--registry", "registry"]),
        "engine",
    );
    for expected in ["inner", "~3.1", "kernel", "2.0.0"] {
        assert!(err.contains(expected), "{err}")
    }
    assert!(!root.join("package.lock.ebo").exists());
    put(root, "package.ebo", "malicious = run().");
    failure(invoke(root, &main, &["package", "fetch"]), "data-only");
}
#[test]
fn local_git_uses_a_commit_and_never_executes_or_checks_out_a_tree() {
    use std::{io::Write, process::Stdio};
    let tmp = tempdir().unwrap();
    let app = tmp.path().join("app");
    let repo = tmp.path().join("linear.git");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str], input: &str| {
        let mut child = Command::new("git")
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        success(child.wait_with_output().unwrap()).trim().to_owned()
    };
    git(&["init", "--quiet", "--bare"], "");
    let meta = git(
        &["hash-object", "-w", "--stdin"],
        r#":: = <ebo:project/>.
    project: Package { name "linear"; version "1.4.0"; edition "2027" }."#,
    );
    let make = |number: i32| {
        let code = git(
            &["hash-object", "-w", "--stdin"],
            &format!("pub n = {number}. privateTrap = 1 / 0."),
        );
        let tree = git(
            &["mktree"],
            &format!("100644 blob {code}\tlib.ebo\n100644 blob {meta}\tpackage.ebo\n"),
        );
        let commit = git(&["commit-tree", &tree, "-m", "fixture"], "");
        git(&["update-ref", "refs/tags/v1.4.0", &commit], "");
        commit
    };
    let original = make(12);
    manifest(
        &app,
        "app",
        "1.0.0",
        "linear",
        r#"linear: Dependency { source "../linear.git"; revision "v1.4.0"; version "~1.4.0" }."#,
    );
    let main = put(&app, "main.ebo", "result = packages::linear::n.");
    success(invoke(&app, &main, &["package", "fetch"]));
    let lock = fs::read_to_string(app.join("package.lock.ebo")).unwrap();
    assert!(lock.contains(&original));
    let updated = make(88);
    assert_ne!(original, updated);
    let value = || {
        report(
            &app,
            &main,
            &[
                "run",
                "--json",
                "--locked",
                "--offline",
                "--select",
                "result",
            ],
        )["values"]["result"]
            .clone()
    };
    assert_eq!(value(), 12);
    fs::rename(app.join(".ebo/cache"), tmp.path().join("old-cache")).unwrap();
    success(invoke(
        &app,
        &main,
        &["package", "fetch", "--locked", "--offline"],
    ));
    assert_eq!(
        value(),
        12,
        "the moved tag must not affect a cold locked fetch"
    );
    assert_eq!(
        fs::read_to_string(app.join("package.lock.ebo")).unwrap(),
        lock
    );
    success(invoke(&app, &main, &["package", "fetch"]));
    assert_eq!(value(), 88);
    fs::rename(repo, tmp.path().join("unavailable")).unwrap();
    assert_eq!(value(), 88);
}

#[test]
fn path_spellings_share_an_instance_and_explicit_mappings_disambiguate() {
    let tmp = tempdir().unwrap();
    let app = tmp.path().join("app");
    manifest(&app, "app", "1.0.0", "", "");
    put(&app, "layers/model.ebo", "pub n = 3.");
    let entry = put(
        &app,
        "layers/main.ebo",
        r#"
        a = src::model.
        b = src::"./model.ebo".
        c = src::("../layers/model.ebo").
        d = project::layers::model.
        e = project::"layers/model.ebo".
        f = import("./model.ebo").
        result = a::n + b::n + c::n + d::n + e::n + f::n + project::layers::model::n.
    "#,
    );
    let value = || {
        report(
            tmp.path(),
            &entry,
            &["run", "--checked", "--json", "--select", "result"],
        )
    };
    assert_eq!(value()["values"]["result"], 21);
    let links = report(tmp.path(), &entry, &["package", "link", "--json"]);
    assert_eq!(links["modules"].as_array().unwrap().len(), 2);
    put(&app, "layers/model.safetensors", "not readable");
    failure(invoke(&app, &entry, &["package", "link"]), "ambiguous");
    manifest(
        &app,
        "app",
        "1.0.0",
        "",
        r#"project mappings [model]. model: Mapping { source "layers/model.ebo" }."#,
    );
    let entry = put(
        &app,
        "mapped.ebo",
        r#"result = src::model::n + project::model::n + src::"layers/model.ebo"::n."#,
    );
    assert_eq!(
        report(&app, &entry, &["run", "--json", "--select", "result"])["values"]["result"],
        9
    );
    put(tmp.path(), "other.ebo", "pub n = 2.");
    for req in ["../other.ebo", "/etc/passwd"] {
        put(&app, "mapped.ebo", &format!(r#"result = src::"{req}"."#));
        failure(invoke(&app, &entry, &["package", "link"]), "cannot link");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(tmp.path().join("other.ebo"), app.join("escape.ebo")).unwrap();
        put(&app, "mapped.ebo", "result = src::escape::n.");
        failure(
            invoke(&app, &entry, &["package", "link"]),
            "inside the project root",
        );
    }
}
#[test]
fn example_project_is_data_and_runs_from_elsewhere() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    success(invoke(
        dir,
        &example("scopes/package.ebo"),
        &["data", "roundtrip", "--check"],
    ));
    let values = report(
        dir,
        &example("scopes/main.ebo"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(values["values"]["result"], 14);
    assert_eq!(values["values"]["same"], 14);
}
#[test]
fn literal_paths_and_logical_names_do_not_overwrite_one_another() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    manifest(root, "demo", "1.0.0", "", "");
    put(root, "people.ebo", "pub logical = 1.");
    put(root, "people", "pub exact = 2.");
    for (a, b) in [
        ("a = src::people.", r#"b = src::"people"."#),
        (r#"b = src::"people"."#, "a = src::people."),
    ] {
        let entry = put(
            root,
            "main.ebo",
            &format!(
                r#"
            {a} {b}
            key = "people".
            sub = src::{{people}}.
            result = [a::logical, b::exact, src::(key)::exact, src::("people")::exact,
                project::"people"::exact, project::people::logical, sub::(key)::logical].
        "#
            ),
        );
        success(invoke(root, &entry, &["package", "fetch", "--offline"]));
        let value = report(
            root,
            &entry,
            &[
                "run",
                "--checked",
                "--locked",
                "--offline",
                "--json",
                "--select",
                "result",
            ],
        );
        assert_eq!(
            value["values"]["result"],
            serde_json::json!([1, 2, 2, 2, 2, 1, 1])
        );
    }
}
