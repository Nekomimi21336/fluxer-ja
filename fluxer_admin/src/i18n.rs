// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    config::AdminConfig,
    session::{admin_cookie_path, cookie_name},
};
use axum::http::{HeaderMap, header};
use std::collections::HashMap;
use std::sync::LazyLock;

pub const LOCALE_COOKIE_NAME: &str = "admin_locale";
const LOCALE_COOKIE_MAX_AGE_SECONDS: u64 = 60 * 60 * 24 * 365;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    En,
    Ja,
}

impl Locale {
    pub const ALL: [Self; 2] = [Self::En, Self::Ja];

    pub fn from_code(code: &str) -> Option<Self> {
        let normalized = code.trim().replace('_', "-").to_ascii_lowercase();
        let primary = normalized.split('-').next().unwrap_or_default();
        match primary {
            "en" => Some(Self::En),
            "ja" => Some(Self::Ja),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ja => "ja",
        }
    }

    pub fn html_lang(self) -> &'static str {
        self.code()
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ja => "日本語",
        }
    }
}

tokio::task_local! {
    static CURRENT_LOCALE: Locale;
}

pub async fn scope_locale<F: Future>(locale: Locale, future: F) -> F::Output {
    CURRENT_LOCALE.scope(locale, future).await
}

pub fn current_locale() -> Locale {
    CURRENT_LOCALE.try_with(|locale| *locale).unwrap_or(Locale::En)
}

static JA_CATALOG: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    match serde_json::from_str(include_str!("i18n/catalog_ja.json")) {
        Ok(catalog) => catalog,
        Err(error) => {
            eprintln!("Failed to parse the admin Japanese translation catalog: {error}");
            HashMap::new()
        }
    }
});

fn lookup_ja(text: &str) -> Option<&'static str> {
    JA_CATALOG.get(text).map(String::as_str)
}

pub fn translate_for<'a>(locale: Locale, text: &'a str) -> &'a str {
    match locale {
        Locale::En => text,
        Locale::Ja => {
            if let Some(translated) = lookup_ja(text) {
                translated
            } else {
                text
            }
        }
    }
}

pub fn t(text: &str) -> &str {
    translate_for(current_locale(), text)
}

pub fn format_translated(key: &str, args: &[String]) -> String {
    let template = t(key);
    substitute_placeholders(template, args, &[])
}

pub fn format_translated_named(key: &str, args: &[(&str, String)]) -> String {
    let template = t(key);
    substitute_placeholders(template, &[], args)
}

fn substitute_placeholders(
    template: &str,
    positional: &[String],
    named: &[(&str, String)],
) -> String {
    let mut output = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    let mut next_positional = 0usize;
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    output.push('{');
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    name.push(inner);
                }
                if !closed {
                    output.push('{');
                    output.push_str(&name);
                    continue;
                }
                if name.is_empty() {
                    if let Some(value) = positional.get(next_positional) {
                        next_positional += 1;
                        output.push_str(value);
                    } else {
                        output.push_str("{}");
                    }
                } else if let Ok(index) = name.parse::<usize>() {
                    if let Some(value) = positional.get(index) {
                        output.push_str(value);
                    } else {
                        output.push('{');
                        output.push_str(&name);
                        output.push('}');
                    }
                } else if let Some((_, value)) = named.iter().find(|(key, _)| *key == name) {
                    output.push_str(value);
                } else {
                    output.push('{');
                    output.push_str(&name);
                    output.push('}');
                }
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                }
                output.push('}');
            }
            _ => output.push(ch),
        }
    }
    output
}

#[macro_export]
macro_rules! trf {
    ($key:literal $(,)?) => {
        $crate::i18n::t($key).to_owned()
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::format_translated_named(
            $key,
            &[$((stringify!($name), ($value).to_string())),+],
        )
    };
    ($key:literal, $($value:expr),+ $(,)?) => {
        $crate::i18n::format_translated(
            $key,
            &[$(($value).to_string()),+],
        )
    };
}

fn extract_cookie_value<'a>(headers: &'a HeaderMap, config: &AdminConfig) -> Option<&'a str> {
    let header_value = headers.get(header::COOKIE)?.to_str().ok()?;
    let prefix = format!(
        "{}=",
        cookie_name(LOCALE_COOKIE_NAME, config.secure_cookies())
    );
    header_value
        .split(';')
        .filter_map(|pair| pair.trim().strip_prefix(prefix.as_str()))
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub fn request_locale(headers: &HeaderMap, config: &AdminConfig) -> Locale {
    if let Some(value) = extract_cookie_value(headers, config)
        && let Some(locale) = Locale::from_code(value)
    {
        return locale;
    }
    accept_language_locale(headers).unwrap_or(Locale::En)
}

fn accept_language_locale(headers: &HeaderMap) -> Option<Locale> {
    let header_value = headers.get(header::ACCEPT_LANGUAGE)?.to_str().ok()?;
    let mut best: Option<(Locale, f32)> = None;
    for part in header_value.split(',') {
        let mut segments = part.trim().split(';');
        let tag = segments.next().unwrap_or_default().trim();
        if tag.is_empty() {
            continue;
        }
        let mut quality = 1.0_f32;
        for param in segments {
            let param = param.trim();
            if let Some(q) = param.strip_prefix("q=")
                && let Ok(value) = q.parse::<f32>()
            {
                quality = value;
            }
        }
        if quality <= 0.0 {
            continue;
        }
        let Some(locale) = Locale::from_code(tag) else {
            continue;
        };
        if best.is_none_or(|(_, best_quality)| quality > best_quality) {
            best = Some((locale, quality));
        }
    }
    best.map(|(locale, _)| locale)
}

pub fn locale_cookie_header(config: &AdminConfig, locale: Locale) -> String {
    let secure = config.secure_cookies();
    let secure_flag = if secure { "; Secure" } else { "" };
    format!(
        "{}={}; Path={}; SameSite=Lax; Max-Age={LOCALE_COOKIE_MAX_AGE_SECONDS}; HttpOnly{secure_flag}",
        cookie_name(LOCALE_COOKIE_NAME, secure),
        locale.code(),
        admin_cookie_path(config),
    )
}

const JS_MESSAGE_KEYS: &[&str] = &[
    "Action failed.",
    "Done.",
    "Working...",
    "Session expired. Sign in again.",
    "Copied",
    "Copied!",
    "Loading...",
    "Failed to load drawer content.",
    "Jump to anchor ",
    "Loading older messages...",
    "Loading newer messages...",
    "Could not load older messages. Retrying shortly...",
    "Could not load newer messages. Retrying shortly...",
    "Computing SHA-256...",
    "SHA-256",
    "SHA: ",
    "Error computing SHA-256",
    " of ",
    " characters",
    ". Shorten it to save.",
    "Custom CSS can be up to ",
    " characters.",
    "Failed to remove the image",
    "Failed to read the image",
    "This image is too large to upload",
    "Failed to upload the image",
    "Preview messages",
    "No file chosen",
    "Deleting...",
    "Please select a CSV file to continue.",
    "Checking...",
    "Failed to preview the messages.",
    "Delete 1 message",
    "Delete ",
    " messages",
    "Failed to read the CSV file. Please try again.",
];

pub fn js_runtime_script() -> String {
    let locale = current_locale();
    let mut messages = serde_json::Map::new();
    for key in JS_MESSAGE_KEYS {
        let translated = translate_for(locale, key);
        if translated != *key {
            messages.insert(
                (*key).to_owned(),
                serde_json::Value::String(translated.to_owned()),
            );
        }
    }
    let json = serde_json::Value::Object(messages)
        .to_string()
        .replace("</", "<\\/");
    format!(
        "window.__fluxerAdminMessages={json};window.__fluxerAdminT=function(s){{var m=window.__fluxerAdminMessages;return Object.prototype.hasOwnProperty.call(m,s)?m[s]:s;}};"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(template: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut chars = template.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '{' {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    name.push(inner);
                }
                if closed {
                    found.push(name);
                }
            } else if ch == '}' && chars.peek() == Some(&'}') {
                chars.next();
            }
        }
        found
    }

    #[test]
    fn parses_locale_codes() {
        assert_eq!(Locale::from_code("ja"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("ja-JP"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("en-US"), Some(Locale::En));
        assert_eq!(Locale::from_code("fr"), None);
        assert_eq!(Locale::from_code(""), None);
    }

    #[test]
    fn catalog_parses_and_placeholders_match() {
        let catalog = &*JA_CATALOG;
        assert!(!catalog.is_empty(), "Japanese catalog must not be empty");
        for (english, japanese) in catalog.iter() {
            assert!(!japanese.is_empty(), "empty translation for {english:?}");
            let english_placeholders = placeholders(english);
            let japanese_placeholders = placeholders(japanese);
            let all_positional = english_placeholders.iter().all(String::is_empty);
            if all_positional {
                let expected = english_placeholders.len();
                let mut referenced = 0usize;
                for placeholder in &japanese_placeholders {
                    if placeholder.is_empty() {
                        referenced += 1;
                    } else if let Ok(index) = placeholder.parse::<usize>() {
                        assert!(
                            index < expected,
                            "placeholder index out of range for {english:?}"
                        );
                        referenced += 1;
                    } else {
                        panic!("unexpected named placeholder for {english:?}");
                    }
                }
                assert_eq!(
                    referenced, expected,
                    "placeholder count mismatch for {english:?}"
                );
            } else {
                assert_eq!(
                    english_placeholders, japanese_placeholders,
                    "placeholder mismatch for {english:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn translates_catalog_entries_inside_locale_scope() {
        assert_eq!(translate_for(Locale::Ja, "Users"), "ユーザー");
        assert_eq!(t("Users"), "Users");
        let translated = scope_locale(Locale::Ja, async { t("Users").to_owned() }).await;
        assert_eq!(translated, "ユーザー");
        let formatted = scope_locale(Locale::Ja, async {
            format_translated(
                "{} of {} requested users found ({} missing).",
                &["3".to_owned(), "5".to_owned(), "2".to_owned()],
            )
        })
        .await;
        assert_eq!(formatted, "要求された5人中3人が見つかりました（2人欠落）。");
        let script = scope_locale(Locale::Ja, async { js_runtime_script() }).await;
        assert!(script.contains("操作に失敗しました。"));
        assert!(script.contains("__fluxerAdminT"));
    }

    #[tokio::test]
    async fn renders_translated_admin_markup() {
        let (header, switcher, badge_markup) = scope_locale(Locale::Ja, async {
            (
                crate::templates::components::page_container::page_header(
                    "Users",
                    Some("Every account is listed, oldest first. Type to narrow the list."),
                )
                .into_string(),
                crate::templates::layout_header::locale_switcher("/admin").into_string(),
                crate::templates::components::badge::badge(
                    "Approved",
                    crate::templates::components::badge::BadgeVariant::Success,
                )
                .into_string(),
            )
        })
        .await;
        assert!(header.contains("ユーザー"));
        assert!(header.contains("すべてのアカウントが古い順に表示されます。入力して絞り込めます。"));
        assert!(switcher.contains("/admin/locale/ja"));
        assert!(switcher.contains("日本語"));
        assert!(switcher.contains("English"));
        assert!(badge_markup.contains("承認済み"));
        let japanese = scope_locale(Locale::Ja, async { t("Users").to_owned() }).await;
        let english = scope_locale(Locale::En, async { t("Users").to_owned() }).await;
        assert_eq!(japanese, "ユーザー");
        assert_eq!(english, "Users");
    }

    #[test]
    fn translate_falls_back_to_english() {
        assert_eq!(translate_for(Locale::En, "Users"), "Users");
        assert_eq!(
            translate_for(Locale::Ja, "a string that is not in the catalog"),
            "a string that is not in the catalog"
        );
    }

    #[test]
    fn substitutes_positional_placeholders() {
        let result = substitute_placeholders(
            "{} of {} requested users found",
            &["1".to_owned(), "2".to_owned()],
            &[],
        );
        assert_eq!(result, "1 of 2 requested users found");
    }

    #[test]
    fn substitutes_named_placeholders_and_escaped_braces() {
        let result = substitute_placeholders(
            "{{literal}} {count} items for {name}",
            &[],
            &[
                ("count", "3".to_owned()),
                ("name", "Alice".to_owned()),
            ],
        );
        assert_eq!(result, "{literal} 3 items for Alice");
    }
}
