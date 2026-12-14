//! Bundled model suggestions exposed by the local console.

use axum::Json;
use openlynx_provider::catalog::Catalog;

pub(super) async fn current() -> Json<Catalog> {
    Json(Catalog::bundled())
}
