const REDACTED: &str = "[REDACTED]";
use serde_json::Value;

const REDACTED_PRIVATE_KEY: &str = "[REDACTED PRIVATE KEY]";

/// Removes credential-bearing URLs, bearer tokens, and PEM private-key blocks.
/// This is a persistence boundary defense; callers should still redact earlier.
pub fn redact_for_storage(input: &str) -> String {
    let without_keys = redact_private_keys(input);
    let without_headers = redact_bearer_headers(&without_keys);
    redact_url_userinfo(&without_headers)
}

fn redact_private_keys(input: &str) -> String {
    let mut output = String::new();
    let mut in_private_key = false;

    for line in input.split_inclusive('\n') {
        let upper = line.to_ascii_uppercase();
        if !in_private_key && upper.contains("-----BEGIN") && upper.contains("PRIVATE KEY-----") {
            output.push_str(REDACTED_PRIVATE_KEY);
            if line.ends_with('\n') {
                output.push('\n');
            }
            in_private_key = true;
        } else if in_private_key {
            if upper.contains("-----END") && upper.contains("PRIVATE KEY-----") {
                in_private_key = false;
            }
        } else {
            output.push_str(line);
        }
    }

    output
}

/// Recursively redacts every string in a JSON value before persistence.
pub fn redact_json_for_storage(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_for_storage(text)),
        Value::Array(items) => Value::Array(items.iter().map(redact_json_for_storage).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (redact_for_storage(key), redact_json_for_storage(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn redact_bearer_headers(input: &str) -> String {
    input
        .split_inclusive('\n')
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if let Some(auth) = lower.find("authorization:") {
                if let Some(relative_bearer) = lower[auth..].find("bearer ") {
                    let bearer = auth + relative_bearer;
                    let value_start = bearer + "bearer ".len();
                    let value_end = line[value_start..]
                        .find(|character: char| character.is_whitespace())
                        .map_or(line.len(), |offset| value_start + offset);
                    let mut redacted = String::with_capacity(line.len());
                    redacted.push_str(&line[..value_start]);
                    redacted.push_str(REDACTED);
                    redacted.push_str(&line[value_end..]);
                    return redacted;
                }
            }
            line.to_owned()
        })
        .collect()
}

fn redact_url_userinfo(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut remaining = input;

    while let Some(scheme_end) = remaining.find("://") {
        let authority_start = scheme_end + 3;
        output.push_str(&remaining[..authority_start]);
        let authority_end = remaining[authority_start..]
            .find(|character: char| character == '/' || character.is_whitespace())
            .map_or(remaining.len(), |offset| authority_start + offset);
        let authority = &remaining[authority_start..authority_end];
        if let Some(at) = authority.rfind('@') {
            output.push_str(REDACTED);
            output.push('@');
            output.push_str(&authority[at + 1..]);
        } else {
            output.push_str(authority);
        }
        remaining = &remaining[authority_end..];
    }
    output.push_str(remaining);
    output
}

#[cfg(test)]
mod tests {
    use super::{redact_for_storage, REDACTED_PRIVATE_KEY};

    #[test]
    fn redacts_all_forbidden_secret_shapes() {
        let value = "https://user:token@example.com/repo.git\nAuthorization: Bearer secret\n-----BEGIN PRIVATE KEY-----\nsecret body\n-----END PRIVATE KEY-----";
        let redacted = redact_for_storage(value);

        assert!(!redacted.contains("user:token"));
        assert!(!redacted.contains("Bearer secret"));
        assert!(!redacted.contains("secret body"));
        assert!(redacted.contains("https://[REDACTED]@example.com/repo.git"));
        assert!(redacted.contains("Authorization: Bearer [REDACTED]"));
        assert!(redacted.contains(REDACTED_PRIVATE_KEY));
    }
}
