//! Recover an isolated, populated service with the exact operator commands and a local bare remote.
use crate::{
    Result,
    postgres::{Cluster, command, success},
    server::Lab,
};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use url::Url;
use zeroize::Zeroizing;

/// Keep the physical backup exercise available independently of the optional Git tool.
pub async fn fork(lab: &Lab, tool: Option<PathBuf>) -> Result<Cluster> {
    let Some(binary) = tool else {
        return lab.cluster.clone().backup().await;
    };
    let cluster = lab.cluster.clone();
    let key = lab.account_key.clone();
    match tokio::task::spawn_blocking(move || exercise(&cluster, &binary, key)).await {
        Ok(result) => result,
        Err(error) => Err(error.into()),
    }
}

fn private(path: &Path, key: &[u8]) -> Result<()> {
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(key))
    {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Generate distinct disposable hybrid identities, using only their public halves on the backup side.
fn keys(dir: &Path, name: &str) -> Result<()> {
    let mut generate = command("age-keygen");
    generate
        .current_dir(dir)
        .arg("-o")
        .arg(name)
        .stderr(Stdio::null());
    match success(generate) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let mut public = command("age-keygen");
    public
        .current_dir(dir)
        .args(["-y", "-o", &format!("{name}.pub"), name]);
    success(public)
}

struct Kit<'a> {
    bin: &'a Path,
    dir: &'a Path,
    url: Url,
}

impl Kit<'_> {
    fn init(&self) -> Result<()> {
        let d = self.dir;
        let mut cmd = Command::new(self.bin);
        cmd.arg("init")
            .arg("--config")
            .arg(d.join("config"))
            .arg("--account-key")
            .arg(d.join("account.key"))
            .arg("--recipient")
            .arg(d.join("database.pub"))
            .arg("--escrow-recipient")
            .arg(d.join("escrow.pub"))
            .arg("--postgres-socket")
            .arg(d)
            .arg("--remote")
            .arg(self.url.as_str());
        success(cmd)
    }

    /// A successful process and a durable, unambiguous receipt are both required.
    fn snapshot(&self, resume: Option<&str>) -> Result<String> {
        let mut cmd = Command::new(self.bin);
        match resume {
            Some(id) => {
                cmd.args(["resume", "--commit", id, "--verifier"])
                    .arg(self.dir.join("prior/backup.pub"));
            }
            None => {
                cmd.arg("run");
            }
        }
        cmd.arg("--config")
            .arg(self.dir.join("config"))
            .arg("--state")
            .arg(self.dir.join("state"));
        match success(cmd) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let bytes = match fs::read(self.dir.join("state/receipt")) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let receipt: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        match receipt["acknowledged"].as_str() {
            Some(id) if sillok_wire::mirror::valid_id(id) && receipt["pending"].is_null() => {
                Ok(id.to_owned())
            }
            _ => Err(anyhow::anyhow!("missing publication receipt")),
        }
    }

    /// Verify remotely by digest first, then export through the separate decryption path.
    fn recover(&self, id: &str) -> Result<()> {
        for action in ["verify", "export"] {
            let mut cmd = Command::new(self.bin);
            cmd.arg(action)
                .arg("--remote")
                .arg(self.url.as_str())
                .arg("--commit")
                .arg(id)
                .arg("--verifier")
                .arg(self.dir.join("config/backup.pub"));
            if action == "export" {
                cmd.arg("--identity")
                    .arg(self.dir.join("database"))
                    .arg("--escrow-identity")
                    .arg(self.dir.join("escrow"))
                    .arg("--output")
                    .arg(self.dir.join("recovered"));
            }
            match success(cmd) {
                Ok(()) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// Check no-op suppression, a changed dump, old revision retrieval and a full restore into a new cluster.
fn exercise(source: &Cluster, binary: &Path, key: Zeroizing<String>) -> Result<Cluster> {
    let dir = source.path();
    match source.exec(
        "sillok_bootstrap",
        "sillok",
        concat!(
            include_str!("../../../deployment/postgresql/backup.sql"),
            "ALTER ROLE sillok_backup LOGIN;"
        ),
    ) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let remote = dir.join("archive.git");
    let mut git = command("git");
    git.env_clear()
        .args(["init", "--bare", "--quiet", "--template="])
        .arg(&remote);
    match success(git) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let url = match Url::from_directory_path(&remote) {
        Ok(value) => value,
        Err(()) => return Err(anyhow::anyhow!("invalid temporary URL")),
    };
    for name in ["database", "escrow"] {
        match keys(dir, name) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
    }
    match private(&dir.join("account.key"), key.as_bytes()) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let kit = Kit {
        bin: binary,
        dir,
        url,
    };
    match kit.init() {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let first = match kit.snapshot(None) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match kit.snapshot(None) {
        Ok(id) if id == first => {}
        Ok(_) => return Err(anyhow::anyhow!("unchanged state was republished")),
        Err(error) => return Err(error),
    }
    match source.exec(
        "sillok_migrator",
        "sillok",
        "CREATE TABLE backup_probe AS SELECT uuidv4() AS marker FROM generate_series(1,125000);",
    ) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    let second = match kit.snapshot(None) {
        Ok(id) if id != first => id,
        Ok(_) => return Err(anyhow::anyhow!("missed database change")),
        Err(error) => return Err(error),
    };
    match kit.recover(&first) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    // Simulate losing both the signing secret and the writer's receipt. Only the public pin is supplied.
    if let Err(e) = fs::rename(dir.join("config"), dir.join("prior"))
        .and_then(|()| fs::rename(dir.join("state"), dir.join("abandoned")))
    {
        return Err(e.into());
    }
    let rotated = match kit.init().and_then(|()| kit.snapshot(Some(&second))) {
        Ok(id) if id != second => id,
        Ok(_) => return Err(anyhow::anyhow!("missing key rotation")),
        Err(error) => return Err(error),
    };
    match kit.snapshot(None) {
        Ok(id) if id == rotated => {}
        Ok(_) => return Err(anyhow::anyhow!("unnecessary upload after rotation")),
        Err(error) => return Err(error),
    }
    let restored = dir.join("recovered/verified");
    let recovered = match fs::read(restored.join("account.key")) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) => return Err(error.into()),
    };
    if recovered.as_slice() != key.as_bytes() {
        return Err(anyhow::anyhow!("wrong account key in recovered inventory"));
    }
    drop(recovered);
    drop(key);
    let copy = match Cluster::start() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let mut apply = command("pg_restore");
    apply
        .args(["-w", "-h"])
        .arg(copy.path())
        .args([
            "-U",
            "sillok_migrator",
            "-d",
            "sillok",
            "--exit-on-error",
            "--single-transaction",
            "--no-owner",
            "--no-privileges",
        ])
        .arg(restored.join("database.dump"));
    match success(apply) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match copy.exec(
        "sillok_migrator",
        "sillok",
        include_str!("../../../deployment/postgresql/grants.sql"),
    ) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    match copy.exec("sillok_bootstrap","sillok",concat!(
        include_str!("../../../deployment/postgresql/recovery.sql"),
        "ALTER ROLE sillok_recovery LOGIN;",
        "DO $check$ BEGIN IF NOT EXISTS (SELECT FROM backup_code) OR (SELECT count(*) FROM member) < 2 ",
        "OR to_regclass('public.backup_probe') IS NOT NULL THEN RAISE EXCEPTION 'incomplete recovery'; END IF; END $check$;",
    )) {
        Ok(()) => {}
        Err(error) => return Err(error),
    }
    println!(
        "{}",
        serde_json::json!({"verified_snapshot":first,"changed_snapshot":second,"rotated_snapshot":rotated,"escrow_recovered":true})
    );
    Ok(copy)
}
