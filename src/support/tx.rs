//! Transactions (the PHP twin's `TagTransaction`): every write runs in one, retried on deadlock,
//! and knows whether the caller already had one open (`nested`), which decides how much it locks.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::db;

use crate::error::{TagsError, framework};

/// How many times a write runs when the database cancels it for a deadlock.
pub(crate) const ATTEMPTS: u32 = 3;

/// Runs `work` in a transaction, retried on deadlock. `work` receives whether the caller already
/// had a transaction open (the PHP `Taggings::nested()`).
///
/// When the commit succeeded but a held listener failed after it (`AfterCommitError`), the write
/// is stored: the failure is reported and the committed value returned, so a caller never retries
/// a write that already happened.
pub(crate) async fn run<T, F, Fut>(work: F) -> Result<T, TagsError>
where
    F: Fn(bool) -> Fut + Clone + Send,
    Fut: Future<Output = Result<T, TagsError>> + Send,
    T: Clone + Send + 'static,
{
    let slot: Arc<Mutex<Option<T>>> = Arc::default();
    let kept = Arc::clone(&slot);
    // Boxed: a write's state (drafts, locked rows) would otherwise sit inline in every caller's
    // future.
    let outcome = Box::pin(db::transaction_with_attempts(ATTEMPTS, async move |tx| {
        let nested = tx.level() > 1;
        let value = Box::pin(work(nested)).await.map_err(framework)?;
        *kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(value.clone());
        Ok(value)
    }))
    .await;
    match outcome {
        Ok(value) => Ok(value),
        Err(error) if error.is::<db::AfterCommitError>() => {
            match slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                Some(value) => {
                    laravel::report(error);
                    Ok(value)
                }
                None => Err(TagsError::lift(error)),
            }
        }
        Err(error) => Err(TagsError::lift(error)),
    }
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
