//! Expose only the AT-SPI entry points needed for one private desktop registration.
//! The adapter and its cache, component extents, actions and events run unmodified.

use crate::Result;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::mpsc;
use zbus::{Connection, OwnedObjectPath, connection::Builder};

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const CACHE: &str = "/org/a11y/atspi/cache";

struct Enabled;

#[zbus::interface(name = "org.a11y.Status")]
impl Enabled {
    /// Activate accessibility inside the test session only.
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        true
    }
}

#[derive(Serialize, Deserialize, zbus::Type)]
struct Address {
    name: String,
    path: OwnedObjectPath,
}

struct Registry(mpsc::Sender<String>);

#[zbus::interface(name = "org.a11y.atspi.Socket")]
impl Registry {
    /// Accept exactly one root on this short-lived bus.
    fn embed(
        &self,
        app: Address,
        #[zbus(connection)] connection: &Connection,
    ) -> zbus::fdo::Result<Address> {
        let Some(name) = connection.unique_name() else {
            return Err(zbus::fdo::Error::Failed("no registry address".into()));
        };
        if app.path.as_str() != ROOT
            || !app.name.starts_with(':')
            || self.0.try_send(app.name).is_err()
        {
            return Err(zbus::fdo::Error::Failed("unexpected application".into()));
        }
        Ok(Address {
            name: name.to_string(),
            path: app.path,
        })
    }
}

/// Cache items use the standard two-word state mask and parent plus application references.
#[derive(Deserialize, zbus::Type)]
pub(super) struct Node {
    address: Address,
    _application: Address,
    _parent: Address,
    _index: i32,
    _children: i32,
    interfaces: Vec<String>,
    pub label: String,
    pub role: u32,
    _description: String,
    states: Vec<u32>,
}

impl Node {
    /// AT_SPI_STATE_CHECKED is bit 4 in the low state word.
    fn checked(&self) -> bool {
        self.states.first().is_some_and(|word| word & (1 << 4) != 0)
    }

    /// A text label and its adjacent button can legitimately share a name.
    pub fn actionable(&self) -> bool {
        self.interfaces.iter().any(|v| v == "org.a11y.atspi.Action")
    }
}

pub(super) struct Listener {
    connection: Connection,
    clients: mpsc::Receiver<String>,
}

impl Listener {
    /// A dedicated connection implements the status and registry names on the private bus.
    pub async fn attach(address: &str) -> Result<Self> {
        let (tx, clients) = mpsc::channel(1);
        let connection = match Builder::address(address)
            .name("org.a11y.Bus")
            .name("org.a11y.atspi.Registry")
            .serve_at("/org/a11y/bus", Enabled)
            .serve_at(ROOT, Registry(tx))
            .build()
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            connection,
            clients,
        })
    }

    /// Registration precedes publication of the initial tree.
    pub async fn client(mut self) -> Result<Client> {
        let peer = match tokio::time::timeout(Duration::from_secs(12), self.clients.recv())
            .await
            .context("no AT-SPI registration from desktop")
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(peer) = peer else {
            return Err(anyhow::anyhow!("accessibility bus stopped"));
        };
        Ok(Client {
            connection: self.connection,
            peer,
        })
    }
}

pub(super) struct Client {
    connection: Connection,
    peer: String,
}

impl Client {
    /// Inspect the cache exported to external assistive software, without private renderer state.
    async fn snapshot(&self) -> Result<Vec<Node>> {
        let reply = match self
            .connection
            .call_method(
                Some(self.peer.as_str()),
                CACHE,
                Some("org.a11y.atspi.Cache"),
                "GetItems",
                &(),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let nodes = match reply.body().deserialize::<Vec<Node>>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(nodes)
    }

    /// Probe only during transitions. Never retain old window trees or trigger an action twice.
    pub async fn wait(&self, label: &str) -> Result<Vec<Node>> {
        self.until(label, |_| true).await
    }

    /// Acknowledge the new tree before interacting with reflowed controls.
    pub async fn selected(&self, label: &str) -> Result<()> {
        match self.until(label, Node::checked).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Preserve the most recent transport failure if the application never became available.
    async fn until(&self, label: &str, ready: impl Fn(&Node) -> bool) -> Result<Vec<Node>> {
        let mut fault = None;
        for _ in 0..100 {
            match self.snapshot().await {
                Ok(nodes) if nodes.iter().any(|n| n.label == label && ready(n)) => {
                    return Ok(nodes);
                }
                Ok(_) => fault = None,
                Err(error) => fault = Some(error),
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        match fault {
            Some(error) => Err(error.context("reading the AT-SPI cache")),
            None => Err(anyhow::anyhow!("missing accessible control {label}")),
        }
    }

    /// Resolve the uniquely named button in a fresh tree before each activation.
    pub async fn click(&self, label: &str) -> Result<()> {
        let nodes = match self.wait(label).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let mut hits = nodes.iter().filter(|n| n.label == label && n.actionable());
        let Some(node) = hits.next() else {
            return Err(anyhow::anyhow!("not actionable: {label}"));
        };
        if hits.next().is_some() {
            return Err(anyhow::anyhow!("ambiguous action: {label}"));
        }
        let reply = match self
            .connection
            .call_method(
                Some(self.peer.as_str()),
                node.address.path.as_str(),
                Some("org.a11y.atspi.Action"),
                "DoAction",
                &0_i32,
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let accepted = match reply.body().deserialize::<bool>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !accepted {
            return Err(anyhow::anyhow!("desktop refused {label}"));
        }
        Ok(())
    }

    /// Screen coordinates must include display scaling and exclude application zoom on the origin.
    pub async fn screen(&self) -> Result<(i32, i32, i32, i32)> {
        let nodes = match self.wait("Sillok").await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let Some(node) = nodes
            .iter()
            .find(|node| node.label == "Sillok" && node.role == 23)
        else {
            return Err(anyhow::anyhow!("missing application window"));
        };
        let reply = match self
            .connection
            .call_method(
                Some(self.peer.as_str()),
                node.address.path.as_str(),
                Some("org.a11y.atspi.Component"),
                "GetExtents",
                &0_u32,
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let bounds = match reply.body().deserialize::<(i32, i32, i32, i32)>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        Ok(bounds)
    }
}
