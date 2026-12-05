//! Transactions (the PHP twin's `TagTransaction`): every write runs in one, retried on deadlock,
//! and knows whether the caller already had one open (`nested`), which decides how much it locks.

use std::future::Future;

use laravel::db;

use crate::error::{TagsError, framework};

/// How many times a write runs when the database cancels it for a deadlock.
pub(crate) const ATTEMPTS: u32 = 3;

/// Runs `work` in a transaction, retried on deadlock. `work` receives whether the caller already
/// had a transaction open (the PHP `Taggings::nested()`).
pub(crate) async fn run<T, F, Fut>(work: F) -> Result<T, TagsError>
where
    F: Fn(bool) -> Fut + Clone + Send,
    Fut: Future<Output = Result<T, TagsError>> + Send,
    T: Send,
{
    // Boxed: a write's state (drafts, locked rows) would otherwise sit inline in every caller's
    // future.
    Box::pin(db::transaction_with_attempts(ATTEMPTS, async move |tx| {
        let nested = tx.level() > 1;
        Box::pin(work(nested)).await.map_err(framework)
    }))
    .await
    .map_err(TagsError::lift)
}

/// Runs `work` in a savepoint, so a failed insert leaves the outer transaction usable.
pub(crate) async fn savepoint<T, Fut>(work: Fut) -> Result<T, TagsError>
where
    Fut: Future<Output = Result<T, TagsError>> + Send,
    T: Send,
{
    Box::pin(db::transaction(async move |_| Box::pin(work).await.map_err(framework)))
        .await
        .map_err(TagsError::lift)
}

/// Whether `error` is a unique-index violation.
pub(crate) fn is_unique_violation(error: &TagsError) -> bool {
    matches!(error, TagsError::Framework(inner) if db::is_unique_violation(inner))
}
