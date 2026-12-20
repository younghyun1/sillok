//! Bounded Diesel pool and separately authorized migration process.

use crate::error::{Error, Result};
use diesel::{
    ConnectionResult,
    prelude::declare_sql_function,
    result::ConnectionError,
    sql_types::{BigInt, Bool},
};
use diesel_async::{
    AsyncPgConnection as Pg,
    async_connection_wrapper::AsyncConnectionWrapper,
    pooled_connection::{AsyncDieselConnectionManager, ManagerConfig, bb8},
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use sillok_link::tls::{self, Mode};
use std::{sync::Arc, time::Duration};
use tokio_postgres::{Config, config::SslMode};
use tokio_postgres_rustls::MakeRustlsConnect;
use zeroize::Zeroizing;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations");
pub type Pool = bb8::Pool<Pg>;
pub type Connection<'a> = bb8::PooledConnection<'a, Pg>;

/// A Unix socket is the only unencrypted database transport and requires explicit selection.
#[derive(Clone)]
pub enum Channel {
    Network(Mode, Option<Arc<[u8]>>),
    #[cfg(unix)]
    Unix,
}

/// Passwords remain in mounted secret files and the driver's connection configuration.
pub struct Database {
    pub dsn: Zeroizing<String>,
    pub channel: Channel,
}

/// Install guardrails before the first pooled query. No connection can inherit a request identity.
async fn connect(dsn: &str, channel: Channel, migration: bool) -> ConnectionResult<Pg> {
    let mut config: Config = match dsn.parse() {
        Ok(value) => value,
        Err(_) => return Err(invalid()),
    };
    let timeout = if migration { "120s" } else { "12s" };
    config.application_name("sillok-relay").connect_timeout(Duration::from_secs(6))
        .options(format!("-c timezone=UTC -c search_path=public -c statement_timeout={timeout} -c lock_timeout=3s -c idle_in_transaction_session_timeout=20s"));
    match channel {
        Channel::Network(mode, ca) => {
            config.ssl_mode(SslMode::Require);
            let tls = match tls::client(mode, ca.as_deref()) {
                Ok(value) => value,
                Err(_) => return Err(invalid()),
            };
            let (client, stream) = match config.connect(MakeRustlsConnect::new(tls)).await {
                Ok(value) => value,
                Err(_) => return Err(invalid()),
            };
            Pg::try_from_client_and_connection(client, stream).await
        }
        #[cfg(unix)]
        Channel::Unix => {
            if config.get_hosts().is_empty()
                || !config.get_hostaddrs().is_empty()
                || config
                    .get_hosts()
                    .iter()
                    .any(|host| !matches!(host, tokio_postgres::config::Host::Unix(_)))
            {
                return Err(invalid());
            }
            config.ssl_mode(SslMode::Disable);
            let (client, stream) = match config.connect(tokio_postgres::NoTls).await {
                Ok(value) => value,
                Err(_) => return Err(invalid()),
            };
            Pg::try_from_client_and_connection(client, stream).await
        }
    }
}

/// Avoid leaking connection strings in error chains.
fn invalid() -> ConnectionError {
    ConnectionError::BadConnection("PostgreSQL connection failed".into())
}

#[declare_sql_function]
extern "SQL" {
    fn pg_try_advisory_lock(key: BigInt) -> Bool;
}

impl Database {
    /// Fence the migration process and the single active in-memory event publisher.
    pub async fn exclusive(&self, migrate: bool) -> Result<Pg> {
        use diesel_async::RunQueryDsl;
        let mut cx = match connect(&self.dsn, self.channel.clone(), migrate).await {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let locked: bool = match diesel::select(pg_try_advisory_lock(0x53494c4c4f4b_i64))
            .get_result(&mut cx)
            .await
        {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        if !locked {
            return Err(Error::Busy);
        }
        Ok(cx)
    }

    /// One pool per service instance. Drop secret storage when all pool clones are released.
    pub async fn pool(self) -> Result<Pool> {
        let mut config = ManagerConfig::default();
        let db = Arc::new(self);
        config.custom_setup = Box::new(move |_| {
            let db = Arc::clone(&db);
            Box::pin(async move { connect(&db.dsn, db.channel.clone(), false).await })
        });
        let manager = AsyncDieselConnectionManager::new_with_config("sillok", config);
        let pool = match Pool::builder()
            .max_size(8)
            .min_idle(Some(1))
            .connection_timeout(Duration::from_secs(4))
            .test_on_check_out(true)
            .build(manager)
            .await
        {
            Ok(value) => value,
            Err(_) => return Err(Error::Pool),
        };
        let mut cx = match acquire(&pool).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        match super::scope::check_runtime(&mut cx).await {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        drop(cx);
        Ok(pool)
    }

    /// Migrations use a dedicated role and connection. Only the migration command can run them.
    pub async fn migrate(self) -> Result<usize> {
        let conn = match self.exclusive(true).await {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let runner = tokio::task::spawn_blocking(move || {
            let mut connection = AsyncConnectionWrapper::<Pg>::from(conn);
            match connection.run_pending_migrations(MIGRATIONS) {
                Ok(versions) => Ok(versions.len()),
                Err(_) => Err(Error::Migration),
            }
        });
        match runner.await {
            Ok(value) => value,
            Err(_) => Err(Error::Migration),
        }
    }
}

/// Acquire late and release before serialization, crypto or external requests.
pub async fn acquire(pool: &Pool) -> Result<Connection<'_>> {
    match pool.get().await {
        Ok(cx) => Ok(cx),
        Err(_) => Err(Error::Pool),
    }
}
