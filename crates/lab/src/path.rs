//! Linux-only traffic shaping inside a new unprivileged network namespace.
//! Parent and host interfaces must remain untouched. A failed isolation check stops the probe.
use crate::Result;
use serde::Serialize;
use tokio::process::Command;

#[derive(clap::Args, Serialize)]
pub struct Profile {
    /// Extra round trip delay on the isolated loopback link. Zero leaves normal loopback unchanged.
    #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u16).range(0..=500))]
    rtt_ms: u16,
    /// Random drop probability per direction, in tenths of a percent.
    #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u8).range(0..=50))]
    loss_per_mille: u8,
    /// Stable netem initialization for repeatable paired runs.
    #[arg(long, default_value_t = 1709)]
    seed: u32,
    #[arg(long, hide = true)]
    #[serde(skip)]
    parent_net: Option<String>,
}

impl Profile {
    /// Normal loopback runs use no traffic control tools.
    pub fn simulated(&self) -> bool {
        self.rtt_ms != 0 || self.loss_per_mille != 0
    }

    /// Return true to the original launcher after the isolated copy has completely finished.
    pub async fn enter(&self, samples: u8, idle: u16, reverse: bool) -> Result<bool> {
        if !cfg!(target_os = "linux") {
            return Err("Linux network namespaces are required for netem".into());
        }
        let namespace = match tokio::fs::read_link("/proc/self/ns/net").await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(parent) = self.parent_net.as_ref() else {
            let exe = match std::env::current_exe() {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let mut child = Command::new("unshare");
            child
                .args(["--user", "--map-current-user", "--keep-caps", "--net", "--"])
                .arg(exe)
                .arg("measure")
                .arg("--samples")
                .arg(samples.to_string())
                .arg("--idle")
                .arg(idle.to_string())
                .arg("--rtt-ms")
                .arg(self.rtt_ms.to_string())
                .arg("--loss-per-mille")
                .arg(self.loss_per_mille.to_string())
                .arg("--seed")
                .arg(self.seed.to_string())
                .arg("--parent-net")
                .arg(namespace);
            if reverse {
                child.arg("--reverse");
            }
            let exit = match child.kill_on_drop(true).status().await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if !exit.success() {
                return Err("isolated path probe failed".into());
            }
            return Ok(true);
        };
        let status = match tokio::fs::read_to_string("/proc/self/status").await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let Some(pid) = status
            .lines()
            .find_map(|line| line.strip_prefix("PPid:"))
            .map(str::trim)
        else {
            return Err("unknown netem launcher".into());
        };
        let launcher = match tokio::fs::read_link(format!("/proc/{pid}/ns/net")).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if namespace == launcher || launcher.as_os_str() != std::ffi::OsStr::new(parent) {
            return Err("refusing traffic control outside an isolated namespace".into());
        }
        let links = match Command::new("ip")
            .args(["-j", "link", "show"])
            .output()
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let rows = match serde_json::from_slice::<Vec<serde_json::Value>>(&links.stdout) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let [loopback] = rows.as_slice() else {
            return Err("expected only a new loopback interface".into());
        };
        if !links.status.success()
            || loopback["ifname"] != "lo"
            || !loopback["flags"]
                .as_array()
                .is_some_and(|flags| flags.iter().all(|f| f != "UP"))
        {
            return Err("refusing to change an active network".into());
        }
        let status = match Command::new("ip")
            .args(["link", "set", "lo", "mtu", "1500", "up"])
            .status()
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !status.success() {
            return Err("cannot bring up isolated loopback".into());
        }
        let mut args = Command::new("tc");
        args.args([
            "qdisc", "add", "dev", "lo", "root", "netem", "limit", "1000",
        ]);
        if self.rtt_ms > 0 {
            args.arg("delay")
                .arg(format!("{}us", u32::from(self.rtt_ms) * 500));
        }
        if self.loss_per_mille > 0 {
            args.args(["loss", "random"])
                .arg(format!("{:.1}%", f64::from(self.loss_per_mille) / 10.0))
                .arg("seed")
                .arg(self.seed.to_string());
        }
        let status = match args.status().await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !status.success() {
            return Err("netem unavailable".into());
        }
        Ok(false)
    }
}
