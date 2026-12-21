//! Run actual Linux desktop controls against an empty private bus and a disposable SQLCipher profile.
use crate::{
    Result,
    access_bus::{Client, Listener},
    local,
    notification_bus::Bus,
    process::{Programs, Running},
};
use anyhow::Context;
use std::{path::PathBuf, time::Duration};

/// Keep the helper and renderer under guards even on protocol errors or timeout.
struct Fixture {
    _window: Running,
    _helper: Running,
    _home: tempfile::TempDir,
}

/// All filesystem work and child process setup run outside the async executor.
fn launch(address: String) -> Result<Fixture> {
    let home = match crate::isolated::workspace()
        .prefix("sillok-access-")
        .tempdir()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let exe = match std::env::current_exe() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let programs = Programs {
        home: home.path(),
        exe,
        profile: home.path().join("tasks.db"),
        previous: PathBuf::new(),
    };
    match local::populate(&programs.profile, "UTC", None) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let command = |name| {
        let mut cmd = programs.command(&programs.sibling(name), &programs.profile);
        // Use the same civil clock as the generated schedule on every host.
        cmd.env("TZ", "UTC")
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
            .env("AT_SPI_BUS_ADDRESS", &address)
            .env("GSETTINGS_BACKEND", "memory")
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env_remove("NO_AT_BRIDGE");
        cmd
    };
    let mut helper = command("sillok-helper");
    helper.env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY");
    let (helper, _) = match programs.launch(helper) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let window = match command("sillok-desktop").spawn() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    Ok(Fixture {
        _window: Running(window),
        _helper: helper,
        _home: home,
    })
}

/// A lock must discard labels and interactive targets before exposing the password form.
async fn exercise(client: Client) -> Result<()> {
    let task = "Complete Share the new cover sketches";
    let initial = match client
        .wait("Select for bulk edit Share the new cover sketches")
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if !initial.iter().any(|node| {
        node.actionable()
            && node.label.starts_with("Done Drink a glass of water · ")
            && node.label.ends_with(" 08:00")
    }) {
        return Err(anyhow::anyhow!(
            "missing planned time in the accessible reminder control"
        ));
    }
    drop(initial);
    let before = match client.screen().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match client.click(task).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let closed = match client.wait("Done today · 1").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if closed.iter().any(|node| node.label == task) {
        return Err(anyhow::anyhow!("stale completion action"));
    }
    drop(closed);
    match client.click("Undo").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.wait(task).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.click("History").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.selected("By day").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let journal = match client
        .wait("Showing current titles. Open an item to review its changes.")
        .await
    {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for caption in [
        "Completed · Share the new cover sketches",
        "Reopened · Share the new cover sketches",
    ] {
        if !journal
            .iter()
            .any(|node| node.actionable() && node.label.contains(caption))
        {
            return Err(anyhow::anyhow!("missing activity entry: {caption}"));
        }
    }
    drop(journal);
    match client.click("All items").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.selected("All items").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.wait(task).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.click("Settings").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.click("200%").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.selected("200%").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.click("Close  Esc").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.wait("Navigation").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let after = match client.screen().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if before != after || before.2 <= 0 || before.3 <= 0 {
        return Err(anyhow::anyhow!(
            "AT-SPI screen bounds changed with zoom: {before:?} to {after:?}"
        ));
    }
    match client.click("Navigation").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.click("Lock vault").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.wait("Cancel").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match client.click("Lock vault").await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let locked = match client.wait("Vault password").await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let leaked = locked.iter().any(|n| {
        n.label.contains("cover sketches") || n.label.contains("water") || n.label == "Personal"
    });
    let masked = locked
        .iter()
        .any(|n| n.role == 40 && n.label == "Vault password");
    if leaked || !masked {
        return Err(anyhow::anyhow!(
            "AT-SPI lock screen retained data or a plain input"
        ));
    }
    println!(
        "{}",
        serde_json::json!({"screen":before,"check_and_undo":true,"journal":true,"timed_name":true,"zoom_percent":200,"locked":true,"masked":true})
    );
    Ok(())
}

/// The caller provides a display. No events are injected into other windows or the user's bus.
pub(super) async fn run() -> Result<()> {
    let bus = match Bus::start().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let listener = match Listener::attach(&bus.address).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let address = bus.address.clone();
    let fixture = match tokio::task::spawn_blocking(move || launch(address)).await {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let fixture = match fixture {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let work = async {
        let client = match listener.client().await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        exercise(client).await
    };
    let result = tokio::time::timeout(Duration::from_secs(45), work).await;
    match tokio::task::spawn_blocking(move || drop(fixture)).await {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    drop(bus);
    match result.context("accessibility deadline") {
        Ok(value) => value,
        Err(error) => Err(error),
    }
}
