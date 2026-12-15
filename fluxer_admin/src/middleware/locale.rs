// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{i18n, state::AppState};
use axum::{
    extract::{Request, State},
    middleware::Next,
    response::Response,
};

pub async fn resolve_locale(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let locale = i18n::request_locale(request.headers(), state.config());
    i18n::scope_locale(locale, next.run(request)).await
}
