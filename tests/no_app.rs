//! Outside a running application the helper returns an error, never a panic.

use package_toolkit_for_rust_laravel::app::NoApplication;
use tags_for_rust_laravel::TagsError;

#[tokio::test]
async fn the_helper_errors_outside_an_application() {
    match tags_for_rust_laravel::tags().await {
        Err(TagsError::Framework(error)) => assert!(error.downcast_ref::<NoApplication>().is_some(), "{error}"),
        Err(other) => panic!("expected NoApplication, got {other:?}"),
        Ok(_) => panic!("resolved outside an application"),
    }
}
