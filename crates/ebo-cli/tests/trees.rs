//! Syntax trees kept on disk change how long a program takes and nothing else.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn ebo(args: &[&str], cache: &Path) -> (Option<i32>, String, String) {
    let ran = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .env("EBO_CACHE", cache)
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

/// The trees of the only version there is.
fn trees(cache: &Path) -> Vec<PathBuf> {
    let files = |folder: &Path| {
        let entries = fs::read_dir(folder).into_iter().flatten();
        entries.map(|e| e.unwrap().path()).collect::<Vec<_>>()
    };
    files(&cache.join("trees"))
        .iter()
        .flat_map(|version| files(version))
        .filter(|file| file.extension().is_some_and(|kind| kind == "tree"))
        .collect()
}

#[test]
fn a_kept_tree_gives_the_same_answers() {
    let folder = tempfile::tempdir().unwrap();
    let cache = folder.path().join("cache");
    let off = Path::new("off");
    fs::write(folder.path().join("other.ebo"), "pub y = 5. # five\n").unwrap();
    let main = folder.path().join("main.ebo");
    let file = main.to_str().unwrap();
    for text in [
        "# A comment stays.\n{ y } = src::other.\nx  = [y, \"é\"].\nx.\n",
        "x = 1.\nx + nothing.\n",
        "x = = 1.\n",
        "x = 1 / 0.\nx.\n",
        "",
    ] {
        fs::write(&main, text).unwrap();
        for command in ["run", "check", "fmt"] {
            let args = [command, file];
            let plain = ebo(&args, off);
            assert_eq!(ebo(&args, &cache), plain, "{command} {text}");
            assert_eq!(ebo(&args, &cache), plain, "{command} again {text}");
        }
    }
    // Sources with mistakes are parsed each time, for their messages. The
    // formatter keeps the tree of its result.
    assert_eq!(trees(&cache).len(), 5);
}

#[test]
fn a_damaged_tree_is_parsed_again() {
    let folder = tempfile::tempdir().unwrap();
    let cache = folder.path().join("cache");
    let main = folder.path().join("main.ebo");
    fs::write(&main, "x = 40.\nx + 2.\n").unwrap();
    let args = ["run", main.to_str().unwrap()];
    let right = ebo(&args, &cache);
    let [tree] = &trees(&cache)[..] else {
        panic!("one source has one tree");
    };
    let whole = fs::read(tree).unwrap();
    let mut changed = whole.clone();
    let four = whole.iter().rposition(|b| *b == b'4').unwrap();
    changed[four] = b'5';
    for bad in [&whole[..whole.len() - 3], &whole[..10], &[], &changed] {
        fs::write(tree, bad).unwrap();
        assert_eq!(ebo(&args, &cache), right);
        assert_eq!(fs::read(tree).unwrap(), whole, "the tree is right again");
    }
    // A place that cannot hold files changes nothing either.
    assert_eq!(ebo(&args, &main), right);
}
