//! Per-archive publication, receipt status and private Git fallback.

use crate::{
    app::{
        catalog::CatalogEdit,
        events::Ui::{self, Link as L},
        model::App,
        sharing::{Link::*, Operation},
    },
    controls::{parts::*, styles::Kind, time},
};
use iced::widget::{column, row, rule};
use jiff::Timestamp;
use sillok::local::network::{Connections, Destination};
use sillok_core::policy::Role;
use sillok_forms::edit::Field;

/// Private and shared scopes have distinct choices, even when viewed together.
pub fn view<'a>(app: &'a App, c: &'a Connections) -> View<'a> {
    let mut body = column![small(
        "Together combines accessible archives. Each keeps separate keys, history and membership."
    )]
    .spacing(11);
    let Some(state) = &app.session else {
        return body.into();
    };
    let form = &app.share;
    let mut tabs = row![].spacing(5);
    for a in &state.archives {
        let id = a.scope.archive;
        tabs = tabs.push(choice(
            a.name.as_str(),
            form.selected == Some(id),
            L(Choose(id)),
        ));
    }
    body = body.push(tabs.wrap().vertical_spacing(6));
    if let Some(a) = form.selected.and_then(|id| app.archive(id)) {
        let shared = a.kind == "shared";
        let owner = a.role == Role::Owner;
        let dest = form.destination();
        body = body
            .push(heading(a.name.as_str(), 18))
            .push(small(format!(
                "{} · {:?}{} · epoch {}",
                a.kind,
                a.role,
                if a.partial { " · partial history" } else { "" },
                a.scope.epoch
            )))
            .push(labelled(
                "Open archive",
                Ui::Scope(Some(a.scope.archive)),
                Kind::Outline,
            ));
        if let Some(d) = dest.filter(|d| d.service.is_some()) {
            body = body.push(receipts(app, d));
            if form.approval.is_empty() && form.current_approval().is_some() {
                body = body
                    .push(small("For the latest invitation to this archive, paste this code into Invitations on the receiving device."))
                    .push(labelled("Copy verification code", L(CopyCurrent), Kind::Outline));
            }
            for (index, p) in form.peers.iter().enumerate() {
                let mine = p.address.device == state.device;
                let label = if mine {
                    "This device"
                } else if p.address.account == state.account {
                    "My other device"
                } else {
                    "Member"
                };
                body = body
                    .push(small(format!(
                        "{} · {:?} · from epoch {} after position {}",
                        label, p.role, p.since, p.after
                    )))
                    .push(small(format!("{}", p.address.device)))
                    .push(small(p.fingerprint.as_str()));
                if !mine && c.signed_in {
                    let mut actions = row![].spacing(6);
                    if owner {
                        actions = actions.push(labelled(
                            "Remove and rekey",
                            L(Ask(Operation::Remove(p.address))),
                            Kind::Danger,
                        ));
                    }
                    if p.address.account == state.account {
                        actions = actions.push(labelled(
                            "Revoke device",
                            L(Ask(Operation::Revoke(p.address.device))),
                            Kind::Danger,
                        ));
                    }
                    body = body.push(actions.wrap());
                    let account = p.address.account;
                    if owner
                        && shared
                        && account != state.account
                        && !form.peers[..index]
                            .iter()
                            .any(|entry| entry.address.account == account)
                    {
                        let full = form
                            .peers
                            .iter()
                            .filter(|entry| entry.address.account == account)
                            .all(|entry| entry.since == 1);
                        body = body.push(small(format!("Account {account} · all devices")));
                        let mut levels = row![].spacing(5);
                        for (label, role, transfer) in [
                            ("View", Role::Viewer, false),
                            ("Check in", Role::Participant, false),
                            ("Edit", Role::Editor, false),
                            ("Owner", Role::Owner, false),
                            ("Transfer ownership", Role::Owner, true),
                        ] {
                            if role == Role::Owner && !full || role == p.role && !transfer {
                                continue;
                            }
                            levels = levels.push(labelled(
                                label,
                                L(Ask(Operation::Access {
                                    account,
                                    epoch: a.scope.epoch,
                                    role,
                                    transfer,
                                })),
                                Kind::Outline,
                            ));
                        }
                        body = body.push(levels.wrap().vertical_spacing(6));
                    }
                }
            }
            if owner && c.signed_in {
                body = body
                    .push(labelled(
                        "Rotate keys",
                        L(Ask(Operation::Rotate)),
                        Kind::Outline,
                    ))
                    .push(rule::horizontal(1))
                    .push(super::invitations::grant(app, shared));
            }
        } else if c.signed_in && owner {
            body = body
                .push(small("This archive has not been published to the service."))
                .push(labelled(
                    "Publish encrypted archive",
                    L(Ask(Operation::Publish)),
                    Kind::Primary,
                ));
        } else {
            body = body.push(small("Sign in to publish this archive."));
        }
        if owner && !shared {
            body = body.push(rule::horizontal(1)).push(mirror(app, dest));
        }
    }
    body.push(rule::horizontal(1))
        .push(heading("Create an archive", 17))
        .push(field(
            "Name",
            "Household",
            &app.organizer.archive_name,
            |v| Ui::Field(Field::ArchiveName, v),
        ))
        .push(
            row![
                labelled(
                    "Private",
                    Ui::Organize(CatalogEdit::CreateArchive(false)),
                    Kind::Outline
                ),
                labelled(
                    "Shared list",
                    Ui::Organize(CatalogEdit::CreateArchive(true)),
                    Kind::Primary
                )
            ]
            .spacing(8)
            .wrap(),
        )
        .push(small(
            "A new list starts here. You choose when to publish and who to invite.",
        ))
        .into()
}

/// A server receipt and verified peer application are different guarantees.
fn receipts<'a>(app: &'a App, d: &'a Destination) -> View<'a> {
    let position = match d.service {
        Some(cursor) => cursor.position,
        None => 0,
    };
    let mut body = column![
        small(format!(
            "{} queued · position {} · {} acknowledged",
            d.queued, position, d.acknowledged
        )),
        small(format!("{} of {} devices applied", d.applied, d.devices)),
        small(format!("Membership · {}", d.pin)),
    ]
    .spacing(5);
    if let Some(at) = d.last_ms
        && let Ok(t) = Timestamp::from_millisecond(at)
    {
        body = body.push(small(format!("Last exchange · {}", time::history(app, t))));
    }
    if d.isolated > 0 {
        body = body.push(
            small(format!(
                "{} edits isolated after access changed",
                d.isolated
            ))
            .color(app.ink().warning),
        );
    }
    if let Some(error) = &d.error {
        body = body.push(small(error.as_str()).color(app.ink().warning));
    }
    body.into()
}

/// Git is a separate, independently acknowledged private destination.
fn mirror<'a>(app: &'a App, dest: Option<&'a Destination>) -> View<'a> {
    let mut body=column![heading("Encrypted Git mirror",16),small("Private archives only. Automatic fallback starts after a sustained outage. Configure credentials outside the URL.")].spacing(8);
    if let Some(d) = dest
        && let Some(url) = &d.git
    {
        body = body
            .push(small(url.as_str()))
            .push(small(format!("{} queued for Git", d.git_pending)));
        if let Some(at) = d.git_last_ms
            && let Ok(t) = Timestamp::from_millisecond(at)
        {
            body = body.push(small(format!(
                "Last Git exchange · {}",
                time::history(app, t)
            )));
        }
        if let Some(code) = &d.git_error {
            body = body.push(small(code.as_str()).color(app.ink().warning));
        }
        body = body.push(
            row![
                labelled("Sync Git", L(SyncGit), Kind::Outline),
                labelled("Disconnect", L(Ask(Operation::DisableGit)), Kind::Danger)
            ]
            .spacing(8),
        );
    } else {
        body = body
            .push(field(
                "Remote",
                "ssh://git@example.org/me/tasks.git",
                &app.share.remote,
                |v| L(Git(v)),
            ))
            .push(labelled("Connect Git", L(SaveGit), Kind::Outline));
    }
    body.into()
}
