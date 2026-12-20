//! One self-contained encrypted page per linear commit. Pin every parent and refuse rewritten history.

use super::process::Repo;
use crate::error::{Error, Result};
use sillok_wire::mirror::{GIT_LIMIT, valid_id};

fn object(id: String) -> Result<String> {
    if valid_id(&id) {
        Ok(id)
    } else {
        Err(Error::Integrity)
    }
}

impl Repo {
    /// Determine object format before first fetch. Missing an already acknowledged branch is a rollback.
    pub async fn fetch(
        &self,
        remote: &str,
        branch: &str,
        last: Option<&str>,
    ) -> Result<Option<String>> {
        let reference = format!("refs/heads/{branch}");
        let listing = match self
            .text(&["ls-remote", "--refs", "--", remote, &reference], &[])
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let head = if listing.is_empty() {
            if last.is_some() {
                return Err(Error::Integrity);
            }
            None
        } else {
            let Some((oid, name)) = listing.split_once('\t') else {
                return Err(Error::Integrity);
            };
            if !valid_id(oid) || name != reference {
                return Err(Error::Integrity);
            }
            Some(oid)
        };
        let format = if head.is_some_and(|v| v.len() == 64) {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        match self
            .run(
                &["init", "--bare", "--quiet", "--template=", format],
                &[],
                1024,
            )
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        if head.is_none() {
            return Ok(None);
        }
        let refspec = format!("+{reference}:refs/sillok/incoming");
        match self
            .run(
                &[
                    "fetch",
                    "--no-recurse-submodules",
                    "--no-tags",
                    "--no-write-fetch-head",
                    "--quiet",
                    "--",
                    remote,
                    &refspec,
                ],
                &[],
                1024,
            )
            .await
        {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        let top = match self
            .text(
                &["rev-parse", "--verify", "refs/sillok/incoming^{commit}"],
                &[],
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let top = match object(top) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(parent) = last {
            if !valid_id(parent) {
                return Err(Error::Integrity);
            }
            if self
                .run(&["merge-base", "--is-ancestor", parent, &top], &[], 0)
                .await
                .is_err()
            {
                return Err(Error::Integrity);
            }
        }
        Ok(Some(top))
    }

    /// Read the oldest missing 24 commits. The output cap is independent of total history size.
    pub async fn missing(&self, parent: Option<&str>, tip: &str) -> Result<Vec<String>> {
        if parent == Some(tip) {
            return Ok(Vec::new());
        }
        let range = match parent {
            Some(id) => format!("{id}..{tip}"),
            None => tip.to_owned(),
        };
        let count = match self
            .text(&["rev-list", "--count", "--first-parent", &range], &[])
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let count = match count.parse::<u64>() {
            Ok(value) if value > 0 => value,
            _ => return Err(Error::Integrity),
        };
        let skip = format!("--skip={}", count.saturating_sub(24));
        let entries = match self
            .text(
                &[
                    "rev-list",
                    "--reverse",
                    "--max-count=24",
                    &skip,
                    "--parents",
                    "--first-parent",
                    &range,
                ],
                &[],
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut previous = parent;
        let mut ids = Vec::new();
        for line in entries.lines() {
            let mut parts = line.split_ascii_whitespace();
            let id = match parts.next() {
                Some(value) if valid_id(value) => value,
                _ => return Err(Error::Integrity),
            };
            if parts.next() != previous || parts.next().is_some() {
                return Err(Error::Integrity);
            }
            ids.push(id.to_owned());
            previous = Some(id);
        }
        if ids.is_empty() || ids.len() as u64 != count.min(24) {
            return Err(Error::Integrity);
        }
        Ok(ids)
    }

    /// Read the single fixed-format tree entry. Git attributes, filters and hooks never run.
    pub async fn page(&self, commit: &str) -> Result<Vec<u8>> {
        if !valid_id(commit) {
            return Err(Error::Integrity);
        }
        let listing = match self.text(&["ls-tree", commit], &[]).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let hash = match listing
            .strip_prefix("100644 blob ")
            .and_then(|v| v.strip_suffix("\tpage"))
        {
            Some(value) if valid_id(value) => value,
            _ => return Err(Error::Integrity),
        };
        let size = match self.text(&["cat-file", "-s", hash], &[]).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if !matches!(size.parse::<usize>(), Ok(1..=GIT_LIMIT)) {
            return Err(Error::Integrity);
        }
        self.run(&["cat-file", "blob", hash], &[], GIT_LIMIT).await
    }

    /// Non-forced pushes act as a compare-and-swap. Never replace a competing device's commit.
    pub async fn append(
        &self,
        parent: Option<&str>,
        page: &[u8],
        branch: &str,
        remote: &str,
    ) -> Result<Option<String>> {
        let blob = match self.text(&["hash-object", "-w", "--stdin"], page).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let blob = match object(blob) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let entry = format!("100644 blob {blob}\tpage\n");
        let tree = match self.text(&["mktree"], entry.as_bytes()).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let tree = match object(tree) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut args = vec!["commit-tree", tree.as_str()];
        if let Some(value) = parent {
            if !valid_id(value) {
                return Err(Error::Integrity);
            }
            args.extend(["-p", value]);
        }
        let commit = match self.text(&args, b"Sillok encrypted page\n").await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let commit = match object(commit) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let target = format!("{commit}:refs/heads/{branch}");
        match self
            .run(
                &["push", "--quiet", "--no-verify", "--", remote, &target],
                &[],
                1024,
            )
            .await
        {
            Ok(_) => Ok(Some(commit)),
            Err(Error::Git("git_command")) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
