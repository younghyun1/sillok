//! Startup paths are intentionally separate for the database owner, bootstrap operator and runtime.

use super::{
    config,
    context::{Service, State, Wake},
};
use crate::{
    database::{
        accounts,
        connect::{self, Database},
    },
    error::{Error, Result},
    repository::auth::Logins,
    routes::router,
};
use axum_server::{
    Handle,
    accept::NoDelayAcceptor,
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use diesel_async::AsyncPgConnection;
use futures_util::StreamExt;
use std::{net::SocketAddr, sync::atomic::Ordering, time::Duration};

/// A tiny invalidation may follow a TLS record or a control frame. Send it
/// immediately even while the peer is waiting to acknowledge the previous write.
pub fn no_delay(acceptor: RustlsAcceptor) -> RustlsAcceptor<NoDelayAcceptor> {
    acceptor.acceptor(NoDelayAcceptor::new())
}

/// The server cannot start with a database owner credential. Migrations cannot read account secrets.
pub async fn command(action: &str) -> Result<()> {
    let migrate = action == "migrate";
    let db = match tokio::task::spawn_blocking(move || config::database(migrate)).await {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Config),
    };
    match action {
        "serve" => serve(db).await,
        "migrate" => {
            let count = match db.migrate().await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            tracing::info!(count, "Applied migrations");
            Ok(())
        }
        "bootstrap" => {
            let pool = match db.pool().await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let mut cx = match connect::acquire(&pool).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            let token = match accounts::issue(&mut cx, true, None).await {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            drop(cx);
            use std::io::Write;
            match writeln!(std::io::stdout().lock(), "{token}") {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            Ok(())
        }
        _ => Err(Error::Config),
    }
}

/// One dedicated connection fences the in-process fanout until distributed dispatch is enabled.
async fn serve(db: Database) -> Result<()> {
    let settings = match tokio::task::spawn_blocking(config::load).await {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err(Error::Config),
    };
    let mut lease = match db.exclusive(false).await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let pool = match db.pool().await {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match crate::database::binding::confirm(&pool, &settings.gate.keys).await {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let app = Service::with_cache(
        pool,
        settings.origin,
        settings.gate,
        settings.push,
        settings.cache,
    );
    let api = router::build(app.clone(), settings.assets);
    let handle = Handle::new();
    #[cfg(feature = "quic")]
    let alternate = crate::routes::quic::serve(app.clone(), settings.address, settings.tls.clone());
    #[cfg(not(feature = "quic"))]
    let alternate = std::future::pending::<Result<()>>();
    let server =
        axum_server::bind_rustls(settings.address, RustlsConfig::from_config(settings.tls))
            .map(no_delay)
            .handle(handle.clone())
            .first_request_timeout(Duration::from_secs(10))
            .serve(api.into_make_service_with_connect_info::<SocketAddr>());
    let mut server = std::pin::pin!(server);
    tracing::info!(listen=%settings.address,"Starting encrypted relay");
    let (result, finished) = tokio::select! {
        value = server.as_mut() => {
            let status = match value {
                Ok(()) => Ok(()),
                Err(error) => Err(error.into()),
            };
            (status, true)
        },
        value = shutdown() => (value, false),
        value = alternate => (value, false),
        value = supervise(&app, &mut lease) => (value, false),
    };
    app.ready.store(false, Ordering::Release);
    app.signal(Wake::All);
    let stopped = if finished {
        result
    } else {
        handle.graceful_shutdown(Some(Duration::from_secs(8)));
        match server.await {
            Ok(_) => result,
            Err(error) => Err(error.into()),
        }
    };
    match app.publications.drain().await {
        Ok(()) => stopped,
        Err(error) => {
            tracing::warn!("Database writes still active at shutdown");
            Err(error)
        }
    }
}

/// React to a dropped database connection without repeatedly querying the stream tables.
async fn supervise(app: &State, lease: &mut AsyncPgConnection) -> Result<()> {
    let mut lost = std::pin::pin!(lease.notifications_stream());
    let mut previous = crate::cache::policy::Counts::default();
    let mut housekeeping = tokio::time::interval(Duration::from_secs(300));
    housekeeping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _=lost.next()=>return Err(Error::Unavailable),
            _=housekeeping.tick()=>{
                // Reuse the maintenance wakeup. Empty intervals generate no telemetry.
                let counts=app.cache.counts();
                if counts!=previous {
                    tracing::info!(mode=app.cache.name(),memory_hits=counts.memory_hits,
                        valkey_hits=counts.valkey_hits, valkey_writes=counts.valkey_writes,
                        loads=counts.loads,bypasses=counts.bypasses,failures=counts.failures,
                        "Cumulative page repository counters");
                    previous=counts;
                }
                app.gate.tickets.prune().await;
                if let Err(error)=app.store.prune().await{
                    tracing::warn!(code=error.response().1,"Credential cleanup unavailable");
                }
            }
        }
    }
}

/// A service manager stop and an interactive interrupt both drain outstanding requests.
async fn shutdown() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        tokio::select! {
            _=terminate.recv()=>Ok(()),
            result=tokio::signal::ctrl_c()=>match result{Ok(())=>Ok(()),Err(error)=>Err(error.into())}
        }
    }
    #[cfg(not(unix))]
    {
        match tokio::signal::ctrl_c().await {
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}
