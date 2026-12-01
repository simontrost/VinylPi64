use super::error::{ApiResult, ok};

#[derive(serde::Serialize)]
struct Health {
    ok: bool,
    version: &'static str,
    backend: &'static str,
}

pub(super) async fn health() -> ApiResult {
    ok(Health {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
        backend: "rust",
    })
}
