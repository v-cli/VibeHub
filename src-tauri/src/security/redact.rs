//! Stable, conservative redaction for logs, command previews, and environments.
//!
//! This module deliberately does not expose match lengths or secret prefixes.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

pub const REDACTED: &str = "[REDACTED]";

const SENSITIVE_KEYS: &[&str] = &[
    "access_token",
    "api_key",
    "apikey",
    "auth_token",
    "client_secret",
    "credential",
    "password",
    "passwd",
    "private_key",
    "secret",
    "token",
];

const TOKEN_PREFIXES: &[&str] = &[
    "github_pat_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "glpat-",
    "glcbt-",
    "gldt-",
    "glft-",
    "glimt-",
    "glptt-",
    "glrt-",
    "grp_",
];

/// Redacts secrets from arbitrary diagnostic text.
pub fn redact(input: &str) -> String {
    let mut value = redact_pem_blocks(input);
    value = redact_url_userinfo(&value);
    value = redact_authorization(&value);
    value = redact_prefixed_tokens(&value);
    redact_key_values(&value)
}

/// Builds a display-only command preview. It must never be used for execution.
pub fn redact_command(executable: &Path, args: &[OsString]) -> String {
    let mut rendered = vec![quote_preview(&redact(&executable.to_string_lossy()))];
    let mut redact_next = false;

    for arg in args {
        let raw = arg.to_string_lossy();
        if redact_next {
            rendered.push(REDACTED.to_owned());
            redact_next = false;
            continue;
        }

        let lower = raw.to_ascii_lowercase();
        let sensitive = ["--token", "--password", "--header"];
        if sensitive.contains(&lower.as_str()) {
            rendered.push(raw.into_owned());
            redact_next = true;
            continue;
        }

        if let Some((name, _)) = raw.split_once('=') {
            if sensitive.contains(&name.to_ascii_lowercase().as_str()) {
                rendered.push(format!("{name}={REDACTED}"));
                continue;
            }
        }

        rendered.push(quote_preview(&redact(&raw)));
    }

    rendered.join(" ")
}

/// Returns a copy safe for diagnostics. Sensitive variable values are replaced
/// based on the variable name; non-sensitive values still pass through the
/// general text redactor.
pub fn redact_environment(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .map(|(name, value)| {
            let safe = if is_sensitive_env_name(name) {
                REDACTED.to_owned()
            } else {
                redact(value)
            };
            (name.clone(), safe)
        })
        .collect()
}

pub fn is_sensitive_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "PRIVATE_KEY",
        "API_KEY",
    ]
    .iter()
    .any(|part| upper.contains(part))
        || upper == "KEY"
        || upper.ends_with("_KEY")
}

fn quote_preview(value: &str) -> String {
    if value.is_empty()
        || value
            .chars()
            .any(|character| character.is_whitespace() || "\"';&|$()<>".contains(character))
    {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_owned()
    }
}

fn redact_pem_blocks(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    const BEGIN: &str = "-----BEGIN ";

    while let Some(start) = rest.find(BEGIN) {
        output.push_str(&rest[..start]);
        let candidate = &rest[start..];
        let Some(relative_header_end) = candidate[BEGIN.len()..].find("-----") else {
            output.push_str(candidate);
            return output;
        };
        let header_end = BEGIN.len() + relative_header_end;
        let header = &candidate[..header_end + 5];
        if !header.to_ascii_uppercase().contains("PRIVATE KEY-----") {
            output.push_str(&candidate[..BEGIN.len()]);
            rest = &candidate[BEGIN.len()..];
            continue;
        }

        let label = header
            .strip_prefix("-----BEGIN ")
            .and_then(|value| value.strip_suffix("-----"))
            .unwrap_or("PRIVATE KEY");
        let end_marker = format!("-----END {label}-----");
        if let Some(end) = candidate.find(&end_marker) {
            output.push_str(REDACTED);
            rest = &candidate[end + end_marker.len()..];
        } else {
            output.push_str(REDACTED);
            return output;
        }
    }
    output.push_str(rest);
    output
}

fn redact_url_userinfo(input: &str) -> String {
    let mut output = input.to_owned();
    let mut search_from = 0;
    loop {
        let tail = &output[search_from..];
        let Some(relative_scheme) = find_ascii_case_insensitive(tail, "://") else {
            break;
        };
        let authority_start = search_from + relative_scheme + 3;
        let authority_end = output[authority_start..]
            .find(|character: char| {
                character == '/'
                    || character == '?'
                    || character == '#'
                    || character.is_whitespace()
            })
            .map(|offset| authority_start + offset)
            .unwrap_or(output.len());
        let authority = &output[authority_start..authority_end];
        if let Some(at) = authority.rfind('@') {
            output.replace_range(authority_start..authority_start + at, REDACTED);
            search_from = authority_start + REDACTED.len() + 1;
        } else {
            search_from = authority_end;
        }
    }
    output
}

fn redact_authorization(input: &str) -> String {
    let mut output = input.to_owned();
    let mut cursor = 0;
    while cursor < output.len() {
        let Some(relative) = find_ascii_case_insensitive(&output[cursor..], "authorization") else {
            break;
        };
        let start = cursor + relative;
        let mut index = start + "authorization".len();
        index = skip_ascii_space_and_delimiters(&output, index);
        let scheme_end = next_ascii_whitespace(&output, index);
        let scheme = output[index..scheme_end].to_ascii_lowercase();
        if scheme == "bearer" || scheme == "basic" {
            let secret_start = skip_ascii_whitespace(&output, scheme_end);
            if output[secret_start..].starts_with(REDACTED) {
                cursor = secret_start + REDACTED.len();
                continue;
            }
            let secret_end = secret_end(&output, secret_start);
            if secret_end > secret_start {
                output.replace_range(secret_start..secret_end, REDACTED);
                cursor = secret_start + REDACTED.len();
                continue;
            }
        }
        cursor = start + "authorization".len();
    }
    output
}

fn redact_prefixed_tokens(input: &str) -> String {
    let mut output = input.to_owned();
    for prefix in TOKEN_PREFIXES {
        let mut cursor = 0;
        while cursor < output.len() {
            let Some(relative) = output[cursor..].find(prefix) else {
                break;
            };
            let start = cursor + relative;
            let end = output[start..]
                .char_indices()
                .take_while(|(_, character)| {
                    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
                })
                .last()
                .map(|(offset, character)| start + offset + character.len_utf8())
                .unwrap_or(start + prefix.len());
            output.replace_range(start..end, REDACTED);
            cursor = start + REDACTED.len();
        }
    }
    output
}

fn redact_key_values(input: &str) -> String {
    let mut output = input.to_owned();
    let mut cursor = 0;
    while cursor < output.len() {
        let Some((key_start, key_end)) = next_sensitive_key(&output, cursor) else {
            break;
        };
        let mut value_start = skip_ascii_whitespace(&output, key_end);
        if output[value_start..].starts_with('"') || output[value_start..].starts_with('\'') {
            value_start += 1;
        }
        value_start = skip_ascii_whitespace(&output, value_start);
        if !output[value_start..].starts_with('=') && !output[value_start..].starts_with(':') {
            cursor = key_end;
            continue;
        }
        value_start += 1;
        value_start = skip_ascii_whitespace(&output, value_start);
        if value_start >= output.len() {
            break;
        }

        let quote = output[value_start..]
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'');
        if quote.is_some() {
            value_start += 1;
        }
        if output[value_start..].starts_with(REDACTED) {
            cursor = value_start + REDACTED.len();
            continue;
        }
        let value_end = if let Some(quote) = quote {
            output[value_start..]
                .find(quote)
                .map(|offset| value_start + offset)
                .unwrap_or(output.len())
        } else {
            secret_end(&output, value_start)
        };
        if value_end > value_start {
            output.replace_range(value_start..value_end, REDACTED);
            cursor = value_start + REDACTED.len();
        } else {
            cursor = key_start + 1;
        }
    }
    output
}

fn next_sensitive_key(input: &str, from: usize) -> Option<(usize, usize)> {
    let lower = input[from..].to_ascii_lowercase();
    SENSITIVE_KEYS
        .iter()
        .filter_map(|key| {
            let mut search = 0;
            while let Some(relative) = lower[search..].find(key) {
                let start = from + search + relative;
                let end = start + key.len();
                let before_ok = start == 0
                    || !input[..start]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                let after_ok = end == input.len()
                    || !input[end..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                if before_ok && after_ok {
                    return Some((start, end));
                }
                search += relative + key.len();
            }
            None
        })
        .min_by_key(|(start, _)| *start)
}

fn skip_ascii_space_and_delimiters(input: &str, mut index: usize) -> usize {
    while index < input.len() {
        let character = input[index..].chars().next().unwrap();
        if character.is_ascii_whitespace() || matches!(character, ':' | '=' | '"' | '\'') {
            index += character.len_utf8();
        } else {
            break;
        }
    }
    index
}

fn skip_ascii_whitespace(input: &str, mut index: usize) -> usize {
    while index < input.len() {
        let character = input[index..].chars().next().unwrap();
        if character.is_ascii_whitespace() {
            index += character.len_utf8();
        } else {
            break;
        }
    }
    index
}

fn next_ascii_whitespace(input: &str, start: usize) -> usize {
    input[start..]
        .find(|character: char| character.is_ascii_whitespace())
        .map(|offset| start + offset)
        .unwrap_or(input.len())
}

fn secret_end(input: &str, start: usize) -> usize {
    input[start..]
        .find(|character: char| {
            character.is_ascii_whitespace()
                || matches!(character, '"' | '\'' | ',' | ';' | '&' | ']' | '}')
        })
        .map(|offset| start + offset)
        .unwrap_or(input.len())
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::Path;

    #[test]
    fn redacts_all_required_secret_classes() {
        let fixtures = [
            ("https://alice:hunter2@example.com/repo.git", "hunter2"),
            ("Authorization: Bearer bearer-secret", "bearer-secret"),
            ("authorization=Basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
            ("token=my-token-value", "my-token-value"),
            ("password: 'correct-horse'", "correct-horse"),
            (
                "github github_pat_1234567890abcdef",
                "github_pat_1234567890abcdef",
            ),
            ("gitlab glpat-1234567890abcdef", "glpat-1234567890abcdef"),
            (
                "-----BEGIN PRIVATE KEY-----\nabc123\n-----END PRIVATE KEY-----",
                "abc123",
            ),
        ];
        for (input, secret) in fixtures {
            let safe = redact(input);
            assert!(safe.contains(REDACTED), "did not redact: {input}");
            assert!(!safe.contains(secret), "secret leaked: {safe}");
        }
    }

    #[test]
    fn does_not_over_redact_hashes_emails_or_normal_keys() {
        let input = "commit 0123456789abcdef0123456789abcdef01234567 sha256=abcdef123456 user@example.com keyboard=value";
        assert_eq!(redact(input), input);
    }

    #[test]
    fn command_preview_redacts_separate_and_inline_sensitive_args() {
        let args = vec![
            OsString::from("clone"),
            OsString::from("--token"),
            OsString::from("top-secret"),
            OsString::from("--password=another-secret"),
            OsString::from("--header"),
            OsString::from("Authorization: Bearer header-secret"),
        ];
        let safe = redact_command(Path::new("/usr/bin/vv"), &args);
        for secret in ["top-secret", "another-secret", "header-secret"] {
            assert!(!safe.contains(secret));
        }
        assert_eq!(safe.matches(REDACTED).count(), 3);
    }

    #[test]
    fn sensitive_environment_values_are_replaced_whole() {
        let env = BTreeMap::from([
            ("GITHUB_TOKEN".to_owned(), "secret-one".to_owned()),
            ("CLIENT_SECRET".to_owned(), "secret-two".to_owned()),
            ("MONKEY".to_owned(), "banana".to_owned()),
        ]);
        let safe = redact_environment(&env);
        assert_eq!(safe["GITHUB_TOKEN"], REDACTED);
        assert_eq!(safe["CLIENT_SECRET"], REDACTED);
        assert_eq!(safe["MONKEY"], "banana");
    }

    #[test]
    fn redaction_is_idempotent() {
        let once = redact("token=secret Authorization: Bearer other");
        assert_eq!(redact(&once), once);
    }
}
