//! Account, device pairing and service diagnostics. Opening a panel never contacts the server.

use crate::{
    app::{
        events::Ui::{self, Link as L},
        model::App,
        sharing::{Link::*, Operation, Tab as Page},
    },
    controls::{parts::*, styles::Kind},
};
use iced::widget::{column, image, row, rule, text};
use sillok::local::network::Connections;

/// Four short tabs fit the narrow settings sheet.
pub fn view(app: &App) -> View<'_> {
    let form = &app.share;
    let mut body = column![panel_title("Accounts and archives")].spacing(14);
    if app.connecting {
        return body
            .push(heading("Waiting for the helper…", 17))
            .push(small(
                "Your other views are still available. Stay here to receive any one-time code.",
            ))
            .into();
    }
    if let Some(op) = form.confirm {
        body = body
            .push(heading("Confirm change", 17))
            .push(text(op.warning()).size(15));
        if let Operation::Retire(scope) = op {
            if let Some(a) = app.archive(scope.archive) {
                body = body.push(heading(a.name.as_str(), 16));
            }
            for id in form.retired(scope.stream) {
                body = body.push(small(id.to_string()));
            }
        }
        if let Some(id) = form.selected
            && let Some(a) = app.archive(id)
            && matches!(
                op,
                Operation::Grant
                    | Operation::Publish
                    | Operation::Rotate
                    | Operation::Access { .. }
                    | Operation::Remove(_)
                    | Operation::DisableGit
            )
        {
            body = body.push(small(format!("{} · epoch {}", a.name, a.scope.epoch)));
            if matches!(op, Operation::Grant) {
                let access = if a.kind == "shared" {
                    format!("{:?} · {:?} history", form.role, form.history)
                } else {
                    "Owner · Full history".into()
                };
                body = body
                    .push(heading(access, 15))
                    .push(small(form.pair.as_str()));
            }
        }
        return body
            .push(
                row![
                    labelled("Cancel", L(Back), Kind::Outline),
                    labelled("Confirm", L(Confirm), Kind::Danger)
                ]
                .spacing(8),
            )
            .into();
    }
    let Some(c) = &form.info else {
        return body.push(small("Reading local settings…")).into();
    };
    let mut tabs = row![].spacing(6);
    for (id, label) in [
        (Page::Account, "Account"),
        (Page::Archives, "Archives"),
        (Page::Invitations, "Invitations"),
        (Page::Device, "Device"),
    ] {
        tabs = tabs.push(choice(label, form.tab == id, L(Tab(id))));
    }
    body = body
        .push(tabs.wrap().vertical_spacing(6))
        .push(rule::horizontal(1));
    if !form.approval.is_empty() {
        body=body.push(heading("Membership verification",16))
            .push(small("Send the code and archive name over a trusted channel. In the receiving browser, open Settings, then Invitations. Paste the code into Approval code."))
            .push(row![labelled("Copy verification code",L(CopyApproval),Kind::Primary),labelled("Dismiss",L(ClearCode),Kind::Quiet)].spacing(6).wrap());
    }
    body.push(match form.tab {
        Page::Account => account(app, c),
        Page::Archives => super::archives::view(app, c),
        Page::Invitations => super::invitations::view(app, c),
        Page::Device => device(app, c),
    })
    .into()
}

/// Sign-in uses the OS browser and the configured Sillok service.
fn account<'a>(app: &'a App, c: &'a Connections) -> View<'a> {
    let form = &app.share;
    let status = if c.online {
        "Connected"
    } else if c.signed_in {
        "Disconnected"
    } else {
        "Local vault"
    };
    let mut body = column![heading(status, 18)].spacing(10);
    if let Some(error) = &c.error {
        let label = match error.as_str() {
            "waiting_for_browser" => "Waiting for the browser. Complete the sign-in there.",
            "sign_in" => "Session expired. Sign in again to resume.",
            "offline" => "Offline. Local edits are queued.",
            "verify_archive" => {
                "Archive verification failed. Check the other device before retrying."
            }
            "tls_policy" => "Cannot establish a trusted connection under this TLS policy.",
            "transport_unavailable" => "Transport unavailable. Check support on both ends.",
            _ => error,
        };
        body = body.push(small(label).color(app.ink().warning));
        if error == "waiting_for_browser" {
            body = body.push(labelled("Cancel sign-in", L(Cancel), Kind::Outline));
        }
    }
    if c.local_relay {
        body = body.push(small("This helper connects over a local Unix socket. Browser sign-in uses the HTTPS service address."));
    }
    if c.signed_in {
        body = body
            .push(small(form.origin.as_str()))
            .push(small(if c.strict {
                "Strict · hybrid TLS 1.3 required"
            } else {
                "Compatible · classical TLS 1.3 permitted"
            }))
            .push(
                row![
                    labelled("Sync now", L(Sync), Kind::Primary),
                    labelled("Verify again", L(Connect), Kind::Outline),
                    labelled("Sign out", L(Ask(Operation::SignOut)), Kind::Outline)
                ]
                .spacing(6)
                .wrap(),
            )
            .push(labelled(
                "Manage sign-in and recovery",
                L(ManageAccount),
                Kind::Outline,
            ))
            .push(rule::horizontal(1))
            .push(heading("Live updates", 16));
        if c.local_relay {
            body = body.push(small(if c.online {
                "Live on HTTP/2 over the Unix socket."
            } else {
                "Local socket only. Sync resumes when the relay is available."
            }));
        } else {
            body = body.push(row![choice("SSE · HTTP/2",!c.quic,L(Transport(false))),choice("WebTransport · QUIC",c.quic,L(Transport(true)))].spacing(6).wrap())
            .push(small(if !c.online {"Only change hints use this channel. QUIC falls back to HTTP/2 if UDP is unavailable."}
                else if c.active_quic {"Live on WebTransport over QUIC."} else if c.quic {"QUIC unavailable. Live on HTTP/2 with the same TLS policy."}
                else {"Live on HTTP/2. No idle polling."}));
        }
        body = body.push(small(
            "To connect a browser, choose Archives, then Add my other device for each archive. Verify again before sharing if you signed in over five minutes ago.",
        ));
    }
    if !c.signed_in || c.error.as_deref() == Some("sign_in") {
        body=body.push(small("Use a passkey or your account password and an authenticator code. Your vault password stays on this device."))
            .push(field("Service","https://sillok.example",&form.origin,|v|L(Origin(v))))
            .push(small("One-time code for a new account"))
            .push(input("Optional",&form.token,|v|L(Token(v))).secure(true))
            .push(switch("Require hybrid TLS",form.strict,L(ToggleStrict)))
            .push(labelled("Sign in with browser",L(Connect),Kind::Primary))
            .push(small("The first successful sign-in pins the service and security policy to this vault."));
    }
    body.into()
}

/// The QR code contains only the public address and fingerprint.
fn device<'a>(app: &'a App, c: &'a Connections) -> View<'a> {
    let mut body = column![heading("This device", 17)].spacing(10);
    if let Some(state) = &app.session {
        body = body
            .push(small(format!("Account · {}", state.account)))
            .push(small(format!("Device · {}", state.device)));
    }
    if let Some(handle) = &app.share.qr {
        body = body.push(image(handle.clone()).width(212).height(212));
    }
    body=body.push(small(c.fingerprint.as_str()))
        .push(labelled("Copy device code",Ui::Link(CopyDevice),Kind::Outline))
        .push(small("After sign-in, give this public code directly to an archive owner. Verify it together before sharing keys."));
    if c.signed_in {
        body=body.push(rule::horizontal(1)).push(heading("Account devices",17))
            .push(small("Revocation requires a recent sign-in. Check the device fingerprint on the device you want to keep."))
            .push(labelled("Refresh devices",L(Inventory),Kind::Outline));
        if let (Some(state), Some(inventory)) = (&app.session, &app.share.inventory) {
            for device in &inventory.devices {
                let when = match jiff::Timestamp::from_millisecond(device.created_ms) {
                    Ok(t) => crate::controls::time::history(app, t),
                    Err(_) => "Unknown date".into(),
                };
                let current = device.device == state.device;
                let what = if current { "This device" } else { "Device" };
                body = body
                    .push(rule::horizontal(1))
                    .push(heading(format!("{what} · {when}"), 15))
                    .push(small(device.device.to_string()))
                    .push(small(device.fingerprint.as_str()));
                if !current {
                    body = body.push(labelled(
                        "Revoke device",
                        L(Ask(Operation::Revoke(device.device))),
                        Kind::Danger,
                    ));
                }
            }
            for archive in &state.archives {
                let count = app.share.retired(archive.scope.stream).count();
                if count == 0 {
                    continue;
                }
                body = body
                    .push(rule::horizontal(1))
                    .push(heading(archive.name.as_str(), 16))
                    .push(small(format!(
                        "Uploads paused · {count} revoked. Other devices may still have copies."
                    )));
                if archive.role == sillok_core::policy::Role::Owner {
                    body = body.push(labelled(
                        "Review and rotate",
                        L(Ask(Operation::Retire(archive.scope))),
                        Kind::Primary,
                    ));
                } else {
                    body = body.push(small("An archive owner must rotate the key."));
                }
            }
        }
    }
    body.into()
}
