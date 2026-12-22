//! Read blobs directly from a pinned commit. No checkout, submodule
//! initialization, smudge filters or executable hooks.
use super::{Result, paths};
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

#[derive(Debug)]
pub struct Tree {
    repo: PathBuf,
    pub revision: String,
    _temporary: Option<TempDir>,
}
fn git(path: &Path, args: &[&str]) -> Result<Output> {
    let output = Command::new("git")
        .current_dir(path)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "https")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args([
            "--no-pager",
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "http.followRedirects=false",
        ])
        .args(args)
        .output()
        .map_err(|e| format!("cannot run Git ({e})"))?;
    if !output.status.success() {
        return Err(format!(
            "Git failed ({})",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output)
}
fn line(path: &Path, args: &[&str]) -> Result<String> {
    String::from_utf8(git(path, args)?.stdout)
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}
impl Tree {
    pub fn open(local: Option<&Path>, url: &str, rev: &str, network: bool) -> Result<Self> {
        if rev.is_empty()
            || rev.starts_with('-')
            || rev.contains("..")
            || !rev
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        {
            return Err("expected a Git commit, tag or branch".into());
        }
        let (repo, temporary, refname) = if let Some(repo) = local {
            if !repo.join(".git").exists() && !repo.join("HEAD").is_file() {
                return Err("expected a Git repository".into());
            }
            (repo.to_path_buf(), None, rev)
        } else {
            crate::host::remote(None, url)?;
            if !network {
                return Err(format!(
                    "offline: Git dependency {url} requires ebo package fetch --allow-network"
                ));
            }
            let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
            git(tmp.path(), &["init", "--bare", "--quiet"])?;
            git(
                tmp.path(),
                &[
                    "fetch",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--depth=1",
                    "--",
                    url,
                    rev,
                ],
            )?;
            (tmp.path().to_path_buf(), Some(tmp), "FETCH_HEAD")
        };
        let revision = line(
            &repo,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{refname}^{{commit}}"),
            ],
        )?;
        if !matches!(revision.len(), 40 | 64) || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid Git commit".into());
        }
        Ok(Self {
            repo,
            revision,
            _temporary: temporary,
        })
    }
    pub fn exists(&self, path: &str) -> Result<bool> {
        let name = paths::normalize("", path)?;
        let mode = line(&self.repo, &["ls-tree", &self.revision, "--", &name])?;
        if mode.is_empty() {
            return Ok(false);
        }
        if !mode.starts_with("100644 blob ") && !mode.starts_with("100755 blob ") {
            return Err(format!("only regular Git files may be imported ({name})"));
        }
        Ok(true)
    }
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        if !self.exists(path)? {
            return Err(format!("missing Git file {path}"));
        }
        let object = format!("{}:{path}", self.revision);
        let size = line(&self.repo, &["cat-file", "-s", &object])?
            .parse::<u64>()
            .map_err(|e| e.to_string())?;
        if !path.ends_with(".safetensors") && size > crate::host::MAX_MODULE_BYTES {
            return Err("Git module larger than 8 MiB".into());
        }
        Ok(git(&self.repo, &["cat-file", "blob", &object])?.stdout)
    }
}
