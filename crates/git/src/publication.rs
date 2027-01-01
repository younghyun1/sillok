//! The selected branch is a directory of independent signed histories. Each publication links its
//! signed commit as a parent so old pins stay reachable without secondary refs.
use crate::{
    error::{Error, Result},
    process::Repo,
};
use sillok_wire::mirror::valid_id;

const DIRECTORY: &str = "encrypted";
const MAX_LISTING: usize = 1024 * 1024;

struct Index {
    base: Option<String>,
    root: Option<String>,
    directory: Option<String>,
    tip: Option<String>,
}

/// Accept only literal tree components supplied by the two wire formats.
fn validate(name: &str) -> Result<()> {
    if name.starts_with("sillok-")
        && name.len() <= 80
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        Ok(())
    } else {
        Err(Error::Integrity)
    }
}

impl Repo {
    async fn oid(&self, args: &[&str], input: &[u8]) -> Result<String> {
        match self.text(args, input).await {
            Ok(value) if valid_id(&value) => Ok(value),
            Ok(_) => Err(Error::Integrity),
            Err(error) => Err(error),
        }
    }

    /// A missing entry and a malformed entry have different rollback implications.
    async fn subtree(&self, parent: &str, name: &str) -> Result<Option<String>> {
        let line = match self.text(&["ls-tree", parent, "--", name], &[]).await {
            Ok(line) if line.is_empty() => return Ok(None),
            Ok(line) => line,
            Err(error) => return Err(error),
        };
        match line
            .strip_prefix("040000 tree ")
            .and_then(|s| s.split_once('\t'))
        {
            Some((id, entry)) if entry == name && valid_id(id) => Ok(Some(id.to_owned())),
            _ => Err(Error::Integrity),
        }
    }

    /// Each directory contains exactly one tree named for its signed commit.
    async fn pointer(&self, directory: &str, name: &str) -> Result<Option<String>> {
        let tree = match self.subtree(directory, name).await {
            Ok(Some(tree)) => tree,
            other => return other,
        };
        let listing = match self.text(&["ls-tree", &tree], &[]).await {
            Ok(line) => line,
            Err(error) => return Err(error),
        };
        match listing
            .strip_prefix("040000 tree ")
            .and_then(|s| s.split_once('\t'))
        {
            Some((id, pin)) if valid_id(id) && valid_id(pin) && pin.len() == id.len() => {
                Ok(Some(pin.to_owned()))
            }
            _ => Err(Error::Integrity),
        }
    }

    /// Fetch only the current directory metadata. Signed content is fetched and
    /// authenticated independently of this untrusted routing information.
    async fn index(&self, remote: &str, name: &str) -> Result<Index> {
        if let Err(error) = validate(name) {
            return Err(error);
        }
        let listing = match self
            .text(
                &["ls-remote", "--refs", "--", remote, self.reference()],
                &[],
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let base = match listing.split_once('\t') {
            Some((id, reference)) if reference == self.reference() && valid_id(id) => {
                Some(id.to_owned())
            }
            None if listing.is_empty() => None,
            _ => return Err(Error::Integrity),
        };
        let format = if base.as_ref().is_some_and(|id| id.len() == 64) {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        if let Err(error) = self
            .run(
                &["init", "--bare", "--quiet", "--template=", format],
                &[],
                1024,
            )
            .await
        {
            return Err(error);
        }
        let mut index = Index {
            base,
            root: None,
            directory: None,
            tip: None,
        };
        let Some(head) = &index.base else {
            return Ok(index);
        };
        if let Err(error) = self
            .run(
                &[
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--no-write-fetch-head",
                    "--depth=1",
                    "--filter=blob:none",
                    "--",
                    remote,
                    head,
                ],
                &[],
                2048,
            )
            .await
        {
            return Err(error);
        }
        let root = match self
            .oid(&["rev-parse", "--verify", &format!("{head}^{{tree}}")], &[])
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        index.directory = match self.subtree(&root, DIRECTORY).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        index.root = Some(root);
        if let Some(directory) = &index.directory {
            index.tip = match self.pointer(directory, name).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
        }
        Ok(index)
    }

    /// Resolve an independently pinned publication. Older pins name the signed object directly.
    pub async fn pin_at(&self, revision: &str, name: &str) -> Result<Option<String>> {
        if !valid_id(revision) || validate(name).is_err() {
            return Err(Error::Integrity);
        }
        match self.subtree(revision, DIRECTORY).await {
            Ok(Some(tree)) => self.pointer(&tree, name).await,
            other => other,
        }
    }

    /// Return the signed stream tip, never the outer coordination commit.
    pub async fn published(&self, remote: &str, name: &str) -> Result<Option<String>> {
        match self.index(remote, name).await {
            Ok(index) => Ok(index.tip),
            Err(error) => Err(error),
        }
    }

    /// Preserve unrelated names as raw bytes, including non-UTF8 Git paths.
    async fn replace_tree(&self, parent: Option<&str>, name: &str, child: &str) -> Result<String> {
        let mut entries = Vec::new();
        if let Some(tree) = parent {
            let listing = match self.run(&["ls-tree", "-z", tree], &[], MAX_LISTING).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            for entry in listing.split(|b| *b == 0).filter(|s| !s.is_empty()) {
                if entry.splitn(2, |b| *b == b'\t').nth(1) != Some(name.as_bytes()) {
                    entries.extend_from_slice(entry);
                    entries.push(0);
                }
            }
        }
        entries.extend_from_slice(format!("040000 tree {child}\t{name}\0").as_bytes());
        self.oid(&["mktree", "--missing", "-z"], &entries).await
    }

    /// Rebase only the outer directory when a different archive publishes concurrently.
    /// A same-stream race must go through the caller's receipt or reconciliation checks.
    pub async fn publish(
        &self,
        remote: &str,
        name: &str,
        expected: Option<&str>,
        commit: &str,
    ) -> Result<bool> {
        if !valid_id(commit) {
            return Err(Error::Integrity);
        }
        let tree = match self
            .oid(
                &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
                &[],
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let slot = match self.replace_tree(None, commit, &tree).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for _ in 0..3 {
            let index = match self.index(remote, name).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if index.tip.as_deref() != expected {
                return Ok(false);
            }
            let directory = match self
                .replace_tree(index.directory.as_deref(), name, &slot)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let root = match self
                .replace_tree(index.root.as_deref(), DIRECTORY, &directory)
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut args = vec!["commit-tree", &root];
            if let Some(base) = &index.base {
                args.extend(["-p", base]);
            }
            args.extend(["-p", commit]);
            let head = match self
                .oid(&args, b"sync: publish encrypted Sillok data\n")
                .await
            {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let base = match index.base.as_deref() {
                Some(value) => value,
                None => "",
            };
            let reference = self.reference();
            let lease = format!("--force-with-lease={reference}:{base}");
            let target = format!("{head}:{reference}");
            match self
                .run(
                    &[
                        "push",
                        "--quiet",
                        "--no-verify",
                        &lease,
                        "--",
                        remote,
                        &target,
                    ],
                    &[],
                    1024,
                )
                .await
            {
                Ok(_) => return Ok(true),
                Err(Error::Git("git_command")) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(Error::Git("git_command"))
    }
}
