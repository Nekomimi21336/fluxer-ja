// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    config::AdminConfig, i18n, i18n::Locale, session::append_cookie, state::AppState,
};
use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};

pub fn router() -> Router<AppState> {
    Router::new().route("/locale/{locale_code}", get(set_locale))
}

async fn set_locale(
    State(state): State<AppState>,
    Path(locale_code): Path<String>,
    headers: HeaderMap,
) -> Response {
    let config = state.config();
    let Some(locale) = Locale::from_code(&locale_code) else {
        return Redirect::to(&format!("{}/", config.base_path)).into_response();
    };
    let mut response = Redirect::to(&redirect_target(&headers, config)).into_response();
    append_cookie(
        &mut response,
        &i18n::locale_cookie_header(config, locale),
    );
    response
}

fn redirect_target(headers: &HeaderMap, config: &AdminConfig) -> String {
    let fallback = format!("{}/", config.base_path);
    let Some(referer) = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
    else {
        return fallback;
    };
    let Ok(uri) = referer.parse::<Uri>() else {
        return fallback;
    };
    let Some(path_and_query) = uri.path_and_query() else {
        return fallback;
    };
    let target = path_and_query.as_str();
    if is_safe_locale_target(target, config) {
        target.to_owned()
    } else {
        fallback
    }
}

fn is_safe_locale_target(target: &str, config: &AdminConfig) -> bool {
    if !target.starts_with('/')
        || !target.bytes().all(|byte| byte.is_ascii_graphic())
        || target.contains("//")
        || target.contains('\\')
    {
        return false;
    }
    let Some(rest) = target.strip_prefix(config.base_path.as_str()) else {
        return false;
    };
    if !rest.is_empty() && !rest.starts_with('/') {
        return false;
    }
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    if path == "/locale" || path.starts_with("/locale/") {
        return false;
    }
    !path.split('/').any(|segment| {
        let normalized = segment.to_ascii_lowercase().replace("%2e", ".");
        normalized == "." || normalized == ".."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(base_path: &str) -> AdminConfig {
        AdminConfig {
            host: String::new(),
            port: 0,
            secret_key_base: String::new(),
            session_ttl_seconds: 0,
            base_path: base_path.to_owned(),
            api_endpoint: String::new(),
            api_public_endpoint: String::new(),
            media_endpoint: String::new(),
            static_cdn_endpoint: String::new(),
            reports_bucket_origins: Vec::new(),
            admin_endpoint: String::new(),
            web_app_endpoint: String::new(),
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            oauth_redirect_uri: String::new(),
            build_version: String::new(),
            self_hosted: false,
            update_state_path: None,
            proxy: crate::config::ProxyConfig {
                trust_client_ip_header: false,
                client_ip_header_name: String::new(),
            },
            sso: None,
        }
    }

    #[test]
    fn accepts_safe_targets() {
        let config = config("/admin");
        assert!(is_safe_locale_target("/admin/users", &config));
        assert!(is_safe_locale_target("/admin/users?q=abc", &config));
        assert!(is_safe_locale_target("/admin/login", &config));
    }

    #[test]
    fn rejects_unsafe_targets() {
        let config = config("/admin");
        assert!(!is_safe_locale_target("/admin//evil", &config));
        assert!(!is_safe_locale_target("/other", &config));
        assert!(!is_safe_locale_target("/admin/../other", &config));
        assert!(!is_safe_locale_target("/admin/locale/ja", &config));
    }

    #[test]
    fn resolves_root_base_path() {
        let config = config("");
        assert!(is_safe_locale_target("/users", &config));
        assert!(is_safe_locale_target("/", &config));
    }
}
