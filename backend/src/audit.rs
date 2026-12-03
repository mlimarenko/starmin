//! Every state change and every read of someone else's mail records its outcome here.

use std::future::Future;

use serde_json::Value;
use sqlx::PgPool;

use crate::auth::Operator;
use crate::error::{AppError, AppResult};

/// A real authenticated actor, independently of administrative role grants.
pub(crate) trait AuditActor {
    fn login(&self) -> &str;
    fn name(&self) -> &str;
    fn ip(&self) -> Option<&str>;
    fn api_token_id(&self) -> Option<i64>;
}

impl AuditActor for Operator {
    fn login(&self) -> &str {
        &self.login
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn ip(&self) -> Option<&str> {
        self.ip.as_deref()
    }
    fn api_token_id(&self) -> Option<i64> {
        self.delegation.as_ref().map(|token| token.token_id)
    }
}

/// Run an action and record its outcome in the audit log.
pub(crate) async fn run<T, F>(
    db: &PgPool,
    op: &(impl AuditActor + Sync),
    action: &str,
    target: &str,
    mut details: Value,
    work: F,
) -> AppResult<T>
where
    F: Future<Output = AppResult<T>>,
{
    if let Some(token_id) = op.api_token_id() {
        details["api_token_id"] = serde_json::json!(token_id);
    }
    let result = work.await;
    let (outcome, error) = match &result {
        Ok(_) => ("ok", None),
        Err(e) => ("error", Some(e.to_string())),
    };
    let written = sqlx::query(
        "INSERT INTO audit_log (actor, actor_name, action, target, details, outcome, error, client_ip) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(op.login())
    .bind(op.name())
    .bind(action)
    .bind(target)
    .bind(details)
    .bind(outcome)
    .bind(error)
    .bind(op.ip())
    .execute(db)
    .await;
    if let Err(e) = written {
        // The action already ran; losing its audit record is an error that must not be hidden.
        tracing::error!(error = %e, action, target, "audit record not saved");
        return Err(AppError::internal(e));
    }
    result
}
