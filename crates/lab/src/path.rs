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
    pub async fn enter(&self) -> Result<bool> {
        if !cfg!(target_os = "linux") {
            return Err(anyhow::anyhow!(
                "Linux network namespaces are required for netem"
            ));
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
            // The child cannot inspect its parent's /proc namespace from a new
            // user namespace. Pass a read-only namespace descriptor over stdin.
            let original = match std::fs::File::open("/proc/self/ns/net") {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            let mut child = Command::new("unshare");
            child.stdin(original);
            child
                .args(["--user", "--map-current-user", "--keep-caps", "--net", "--"])
                .arg(exe)
                .args(std::env::args_os().skip(1))
                .arg("--parent-net")
                .arg(namespace);
            let exit = match child.kill_on_drop(true).status().await {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            if !exit.success() {
                return Err(anyhow::anyhow!("isolated path probe failed"));
            }
            return Ok(true);
        };
        let launcher = match tokio::fs::read_link("/proc/self/fd/0").await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if namespace == launcher || launcher.as_os_str() != std::ffi::OsStr::new(parent) {
            return Err(anyhow::anyhow!(
                "refusing traffic control outside an isolated namespace"
            ));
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
            return Err(anyhow::anyhow!("expected only a new loopback interface"));
        };
        if !links.status.success()
            || loopback["ifname"] != "lo"
            || !loopback["flags"]
                .as_array()
                .is_some_and(|flags| flags.iter().all(|f| f != "UP"))
        {
            return Err(anyhow::anyhow!("refusing to change an active network"));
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
            return Err(anyhow::anyhow!("cannot bring up isolated loopback"));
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
            return Err(anyhow::anyhow!("netem unavailable"));
        }
        Ok(false)
    }
}
