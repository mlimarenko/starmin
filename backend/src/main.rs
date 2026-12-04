//! starmin — web admin panel for the Stalwart mail server.
//!
//!   starmin serve           run the server (settings: config/default.toml + STARMIN__* variables)
//!   starmin emit-openapi    print the API contract (YAML)
//!   starmin healthcheck     exit 0 when the local server answers and reaches its database
//!   starmin hash-password   read a password from stdin, print its argon2 hash for the
//!                           local administrator's hash file

mod app;
mod audit;
mod auth;
mod branding;
mod calendar;
mod config;
mod contacts;
mod dav;
mod directory;
mod error;
mod error_reporting;
mod html;
mod jmap;
mod list_admission;
mod mail;
mod metrics;
mod page;
mod preferences;
mod routes;
#[cfg(test)]
mod scratch;
mod server;
mod sieve;
mod spam;
mod stalwart;
mod table_query;

use std::io::Read as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        Some("serve") | None => serve().await,
        Some("emit-openapi") => {
            print!("{}", routes::openapi().to_yaml()?);
            Ok(())
        }
        Some("emit-user-openapi") => {
            print!("{}", routes::user_openapi().to_yaml()?);
            Ok(())
        }
        Some("healthcheck") => healthcheck().await,
        Some("hash-password") => {
            let mut password = String::new();
            std::io::stdin().read_to_string(&mut password)?;
            println!(
                "{}",
                auth::local::hash_password(password.trim_end_matches(['\r', '\n']))?
            );
            Ok(())
        }
        Some(other) => Err(format!("unknown command: {other}").into()),
    }
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config_dir = std::env::var_os("STARMIN_CONFIG_DIR")
        .map_or_else(|| PathBuf::from("config"), PathBuf::from);
    let settings = config::Settings::load(&config_dir)?;
    let admin_bind = settings.server.admin.bind;
    let user_bind = settings.server.user.bind;
    // Bind both before starting either server: a port conflict cannot leave one surface live.
    let admin_listener = tokio::net::TcpListener::bind(admin_bind).await?;
    let user_listener = tokio::net::TcpListener::bind(user_bind).await?;
    let user_settings = config::UserSettings {
        server: settings.server.user.clone(),
        upstream: settings.user.upstream.clone(),
        auth: settings.user.auth.clone(),
        rules: settings.rules.clone(),
    };
    let state = Arc::new(app::AdminState::new(settings).await?);
    let user_state = Arc::new(app::UserState::new(user_settings, state.db.clone())?);
    metrics::spawn_sampler(Arc::clone(&state));
    let reporter = error_reporting::Reporter::start(&state.settings.error_reporting);
    let admin_router = error_reporting::layer(app::router(state), reporter.as_ref());
    let user_router = error_reporting::layer(app::user_router(user_state), reporter.as_ref());
    drop(reporter);
    tracing::info!(%admin_bind, %user_bind, "starmin listeners ready");
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let mut user_stopped = stopped.clone();
    let mut admin_stopped = stopped;
    let mut admin = tokio::spawn(async move {
        axum::serve(
            admin_listener,
            admin_router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = admin_stopped.changed().await;
        })
        .await
    });
    let mut user = tokio::spawn(async move {
        axum::serve(
            user_listener,
            user_router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = user_stopped.changed().await;
        })
        .await
    });
    tokio::select! {
        result = &mut admin => { let _ = stop.send(true); user.await??; result??; }
        result = &mut user => { let _ = stop.send(true); admin.await??; result??; }
        () = shutdown() => { let _ = stop.send(true); admin.await??; user.await??; }
    }
    Ok(())
}

/// Container health check: the local server answers and reaches its database.
async fn healthcheck() -> Result<(), Box<dyn std::error::Error>> {
    let config_dir = std::env::var_os("STARMIN_CONFIG_DIR")
        .map_or_else(|| PathBuf::from("config"), PathBuf::from);
    let settings = config::Settings::load(&config_dir)?;
    let http = reqwest::Client::new();
    let admin_health = settings.server.admin_base_path.path("/api/v1/health");
    for (surface, path) in [
        (&settings.server.admin, admin_health.as_str()),
        (&settings.server.user, "/api/v1/health"),
    ] {
        let health: serde_json::Value = http
            .get(format!("http://127.0.0.1:{}{path}", surface.bind.port()))
            .header(reqwest::header::HOST, surface.public_origin.authority())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if health["database"] != true {
            return Err("database is not reachable on both listeners".into());
        }
    }
    Ok(())
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}
