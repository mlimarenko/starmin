//! A scratch PostgreSQL for the tests that genuinely need one.
//!
//! Database-backed tests must run, not vanish: `DATABASE_URL` is read first, and when it is
//! absent `DATABASE_URL_FILE` names a file holding the URL (the deployment keeps secrets in
//! files). Set `STARMIN_TEST_REQUIRE_DB=1` to turn a missing database into a failure, so a gate
//! that is supposed to cover the SQL path can never pass by skipping it.

use sqlx::PgPool;

/// Why a database-backed test could not run.
#[derive(Debug)]
pub(crate) enum Skip {
    /// No `DATABASE_URL` and no readable `DATABASE_URL_FILE`.
    NoDatabase,
    /// The caller set `STARMIN_TEST_REQUIRE_DB`, so skipping is not allowed.
    Required,
}

impl Skip {
    /// Exit a test early; panics when the run demanded a database.
    pub(crate) fn skip(self, what: &str) {
        match self {
            Self::NoDatabase => eprintln!("skipping {what}: set DATABASE_URL to run it"),
            Self::Required => {
                panic!("{what} requires a database: set DATABASE_URL or DATABASE_URL_FILE")
            }
        }
    }
}

/// Resolve the scratch database URL from the environment.
fn database_url() -> Option<String> {
    if let Ok(url) = std::env::var("DATABASE_URL") {
        return Some(url);
    }
    let path = std::env::var("DATABASE_URL_FILE").ok()?;
    let url = std::fs::read_to_string(path).ok()?;
    let url = url.trim().to_owned();
    (!url.is_empty()).then_some(url)
}

fn required() -> bool {
    std::env::var("STARMIN_TEST_REQUIRE_DB").is_ok_and(|v| v == "1")
}

/// A pool over a migrated scratch database, or the reason the test must not run.
pub(crate) async fn pool() -> Result<PgPool, Skip> {
    let Some(url) = database_url() else {
        return Err(if required() {
            Skip::Required
        } else {
            Skip::NoDatabase
        });
    };
    let pool = PgPool::connect(&url)
        .await
        .expect("connect to the scratch database");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    Ok(pool)
}

/// Make each test's rows distinguishable so parallel tests do not interfere.
pub(crate) fn scope(label: &str) -> String {
    format!("test.{label}.{}", std::process::id())
}

/// Serialize tests that mutate a process-wide singleton row — the branding document. Each
/// holder keeps this transaction-scoped advisory lock for its whole run, so a concurrent
/// test's write cannot land between two compared reads. The lock is released with the
/// transaction, including on panic.
pub(crate) async fn branding_lock(db: &PgPool) -> sqlx::Transaction<'_, sqlx::Postgres> {
    let mut guard = db.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(704132119)")
        .execute(&mut *guard)
        .await
        .unwrap();
    guard
}
