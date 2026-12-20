//! Key admission requires trusted, external verification in both directions.

use crate::{
    app::{
        events::Ui::Link as L,
        model::App,
        sharing::{Link::*, Operation},
    },
    controls::{parts::*, styles::Kind as Style, time},
};
use iced::widget::{column, row, rule, text};
use jiff::Timestamp;
use sillok::local::network::{Connections, Kind as Slot};
use sillok_core::policy::{History as Access, Role as Level};

/// Explain the history boundary before a key ever leaves the device.
pub fn grant(app: &App, shared: bool) -> View<'_> {
    let form = &app.share;
    let mut body=column![heading(if shared{"Invite a device"}else{"Add my other device"},17),
        small("Ask for the device code over a trusted channel. Compare it with the service before sharing."),
        field("Recipient","sillok2/device/…",&form.pair,|v|L(Pair(v))),
        labelled("Check fingerprint",L(Check),Style::Outline)].spacing(9);
    if !form.verified {
        return body.into();
    }
    body = body.push(small("Full fingerprint verified.").color(app.ink().accent));
    if shared {
        let mut levels = row![].spacing(5);
        for (label, role) in [
            ("View", Level::Viewer),
            ("Participate", Level::Participant),
            ("Edit", Level::Editor),
            ("Own", Level::Owner),
        ] {
            levels = levels.push(choice(label, role == form.role, L(Role(role))));
        }
        body = body
            .push(levels.wrap().vertical_spacing(5))
            .push(small(match form.role {
                Level::Viewer => "Read only.",
                Level::Participant => "Check in, snooze and skip assigned chores.",
                Level::Editor => "Edit tasks, schedules and categories.",
                Level::Owner => "Manage archive keys, invitations and membership.",
            }));
        let mut history = row![].spacing(5);
        for (label, policy) in [
            ("Current items", Access::Current),
            ("Full history", Access::Full),
            ("New items only", Access::New),
        ] {
            history = history.push(choice(label, policy == form.history, L(History(policy))));
        }
        body=body.push(history.wrap().vertical_spacing(5)).push(small(match form.history{
            Access::Current=>"Share visible tasks, notes and schedules now, plus future changes. Excludes old activity.",
            Access::Full=>"Include prior versions, deletions, private notes in this archive and earlier check-ins.",
            Access::New=>"Create a separate empty archive for you and the recipient. Existing items stay in the original archive.",
        }));
    } else {
        body=body.push(small("Only another device on your account may join. This grants owner access and the entire archive history."));
    }
    if shared && form.role == Level::Owner && form.history == Access::Current {
        return body
            .push(small(
                "Owners need full history. Choose Full history or create a new empty list.",
            ))
            .into();
    }
    body.push(labelled(
        "Review invitation",
        L(Ask(Operation::Grant)),
        Style::Primary,
    ))
    .into()
}

/// Display only locally verified offers. Never use the relay's own pin as user input.
pub fn view<'a>(app: &'a App, c: &'a Connections) -> View<'a> {
    let form = &app.share;
    let mut body = column![heading("Pending invitations", 17)].spacing(10);
    if c.invitations.is_empty() {
        body = body.push(small(
            "No invitations. Give the owner your device code after signing in.",
        ));
    } else {
        for offer in &c.invitations {
            body = body.push(small(format!(
                "From {} · {:?} · {:?} history",
                offer.issuer.account, offer.role, offer.history
            )));
            if let Ok(expires) = Timestamp::from_millisecond(offer.expires_ms) {
                body = body.push(small(format!("Expires {}", time::history(app, expires))));
            }
        }
        body = body.push(field(
            "Owner’s verification code",
            "sillok2/grant/…",
            &form.proof,
            |v| L(Proof(v)),
        ));
        if let Some(proof) = form.offer() {
            body = body
                .push(heading("Signature and admission code match", 15))
                .push(small(proof.issuer))
                .push(field("Local archive name", "Household", &form.name, |v| {
                    L(Name(v))
                }));
            let mut slots = row![].spacing(5);
            for kind in [Slot::Shared, Slot::Work, Slot::Personal, Slot::Private] {
                slots = slots.push(choice(kind.label(), kind == form.kind, L(Kind(kind))));
            }
            body=body.push(slots.wrap().vertical_spacing(5))
                .push(small("Work and Personal require an empty local archive and a full invitation from your own account."))
                .push(labelled("Accept invitation",L(Accept),Style::Primary));
        } else if !form.proof.is_empty() {
            body = body.push(
                small("This code does not match any pending invitation.").color(app.ink().warning),
            );
        }
    }
    if c.signed_in {
        body=body.push(rule::horizontal(1)).push(heading("Invite a new account",17))
            .push(small("Service managers can issue a single-use enrollment code. No archive access is granted."))
            .push(field("Provider subject","Optional identity restriction",&form.subject,|v|L(Subject(v))))
            .push(labelled("Create account code",L(Ask(Operation::Enroll)),Style::Outline));
        if !form.enrollment.is_empty() {
            body = body
                .push(small(
                    "One-time code. Closing this panel removes it from view.",
                ))
                .push(text(form.enrollment.as_str()).size(16))
                .push(labelled("Hide code", L(ClearCode), Style::Quiet));
        }
    }
    body.into()
}
