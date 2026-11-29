use globset::{GlobBuilder, GlobMatcher};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::sync::OnceLock;

const SCAN_CHUNK_BYTES: usize = 64 * 1024;
const SCAN_OVERLAP_BYTES: usize = 32 * 1024;
// Bound regex context, not total file size. Very long whitespace or token runs
// are explicitly unscannable rather than silently falling outside the window.
const MAX_SCAN_RUN_BYTES: usize = 4096;

const DEFAULT_PATH_RULES: &[&str] = &[
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "id_rsa*",
    "id_ed25519*",
    "**/secrets/**",
    "**/.ssh/**",
    "**/.aws/credentials",
    "**/.config/gh/hosts.yml",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitiveRisk {
    High,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveFinding {
    pub rule: String,
    pub reason: String,
    pub risk: SensitiveRisk,
}

#[derive(Debug)]
pub struct ContentScanResult {
    pub finding: Option<SensitiveFinding>,
    pub truncated: bool,
}

pub trait ContentScanner: Send + Sync {
    fn scan(&self, reader: &mut dyn Read, limit: u64) -> io::Result<ContentScanResult>;
}

pub struct DefaultSensitiveScanner {
    path_rules: Vec<(String, GlobMatcher)>,
}

impl Default for DefaultSensitiveScanner {
    fn default() -> Self {
        let mut path_rules = Vec::new();
        for rule in DEFAULT_PATH_RULES {
            for expanded in expand_root_and_nested(rule) {
                if let Ok(glob) = GlobBuilder::new(&expanded)
                    .literal_separator(true)
                    .backslash_escape(false)
                    .build()
                {
                    path_rules.push(((*rule).to_owned(), glob.compile_matcher()));
                }
            }
        }
        Self { path_rules }
    }
}

impl DefaultSensitiveScanner {
    pub fn scan_path(&self, relative_path: &str) -> Option<SensitiveFinding> {
        let normalized = relative_path.replace('\\', "/");
        self.path_rules.iter().find_map(|(rule, matcher)| {
            matcher.is_match(&normalized).then(|| SensitiveFinding {
                rule: rule.clone(),
                reason: "sensitive_path_rule".to_owned(),
                risk: SensitiveRisk::Critical,
            })
        })
    }
}

impl ContentScanner for DefaultSensitiveScanner {
    fn scan(&self, reader: &mut dyn Read, limit: u64) -> io::Result<ContentScanResult> {
        let mut buffer = [0u8; SCAN_CHUNK_BYTES];
        let mut window = Vec::with_capacity(SCAN_CHUNK_BYTES + SCAN_OVERLAP_BYTES);
        let mut remaining = limit;
        let mut run = 0usize;
        let mut previous_class = None;
        loop {
            if remaining == 0 {
                let mut probe = [0];
                let truncated = reader.read(&mut probe)? != 0;
                return Ok(ContentScanResult {
                    finding: None,
                    truncated,
                });
            }
            let length = remaining.min(buffer.len() as u64) as usize;
            let count = match reader.read(&mut buffer[..length]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            if count == 0 {
                return Ok(ContentScanResult {
                    finding: None,
                    truncated: false,
                });
            }
            remaining -= count as u64;
            // Unicode sequences stay in the same conservative class as ASCII
            // whitespace, so long mixed Unicode/ASCII whitespace cannot evade
            // the regex context bound. Rejecting ambiguity is intentional.
            let mut ambiguous = false;
            for byte in &buffer[..count] {
                let class = byte.is_ascii_whitespace() || !byte.is_ascii();
                run = if previous_class == Some(class) {
                    run + 1
                } else {
                    1
                };
                previous_class = Some(class);
                ambiguous |= run > MAX_SCAN_RUN_BYTES;
            }
            window.extend_from_slice(&buffer[..count]);
            // Lossy UTF-8 never skips binary payload. Overlap retains split
            // UTF-8 and ASCII credential context for the next chunk.
            if let Some(finding) = detect_content(&String::from_utf8_lossy(&window)) {
                return Ok(ContentScanResult {
                    finding: Some(finding),
                    truncated: false,
                });
            }
            if ambiguous {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Sensitive scan context exceeds safe streaming bounds",
                ));
            }
            if window.len() > SCAN_OVERLAP_BYTES {
                window.drain(..window.len() - SCAN_OVERLAP_BYTES);
            }
        }
    }
}

fn detect_content(text: &str) -> Option<SensitiveFinding> {
    if text.contains("-----BEGIN PRIVATE KEY-----")
        || text.contains("-----BEGIN RSA PRIVATE KEY-----")
        || text.contains("-----BEGIN OPENSSH PRIVATE KEY-----")
        || text.contains("-----BEGIN EC PRIVATE KEY-----")
    {
        return Some(SensitiveFinding {
            rule: "private_key_header".to_owned(),
            reason: "private_key_material_detected".to_owned(),
            risk: SensitiveRisk::Critical,
        });
    }

    let token = token_regex();
    if token.is_match(text) {
        return Some(SensitiveFinding {
            rule: "token_or_authorization".to_owned(),
            reason: "credential_token_detected".to_owned(),
            risk: SensitiveRisk::High,
        });
    }

    if credential_url_regex().is_match(text) {
        return Some(SensitiveFinding {
            rule: "credential_url".to_owned(),
            reason: "credential_url_detected".to_owned(),
            risk: SensitiveRisk::Critical,
        });
    }

    None
}

fn token_regex() -> &'static Regex {
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    TOKEN.get_or_init(|| {
        Regex::new(
            r#"(?im)(?:authorization\s*:\s*(?:bearer|basic)\s+[A-Za-z0-9._~+/=-]{12,}|(?:api[_-]?key|access[_-]?token|secret[_-]?key)\s*[:=]\s*['"]?[A-Za-z0-9._~+/=-]{16,})"#,
        )
        .expect("built-in token regex must compile")
    })
}

fn credential_url_regex() -> &'static Regex {
    static URL: OnceLock<Regex> = OnceLock::new();
    URL.get_or_init(|| {
        Regex::new(r"(?i)\b(?:https?|postgres(?:ql)?|mysql|mongodb(?:\+srv)?)://[^\s/:@]{2,}:[^\s/@]{6,}@[^\s]+")
            .expect("built-in credential URL regex must compile")
    })
}

fn expand_root_and_nested(rule: &str) -> Vec<String> {
    if rule.starts_with("**/") {
        vec![rule.to_owned(), rule.trim_start_matches("**/").to_owned()]
    } else if rule.contains('/') {
        vec![rule.to_owned()]
    } else {
        vec![rule.to_owned(), format!("**/{rule}")]
    }
}

#[cfg(test)]
mod tests {
    use super::{ContentScanner, DefaultSensitiveScanner};
    use std::io::Cursor;

    #[test]
    fn default_path_rules_match_root_and_nested_files() {
        let scanner = DefaultSensitiveScanner::default();
        assert!(scanner.scan_path(".env").is_some());
        assert!(scanner.scan_path("app/.env.local").is_some());
        assert!(scanner.scan_path("home/.aws/credentials").is_some());
        assert!(scanner.scan_path("src/main.rs").is_none());
    }

    #[test]
    fn streams_past_old_cap_and_detects_chunk_boundary_credentials() {
        let scanner = DefaultSensitiveScanner::default();
        let mut large = b"safe line\n".repeat(500_000);
        large.extend_from_slice(b"-----BEGIN PRIVATE KEY-----");
        assert!(scanner
            .scan(&mut Cursor::new(large), u64::MAX)
            .unwrap()
            .finding
            .is_some());
        for marker in [
            "-----BEGIN PRIVATE KEY-----",
            "Authorization: Bearer abcdefghijklmnopqrstuvwxyz",
            "https://user:secretpass@example.invalid",
        ] {
            for split in 1..marker.len() {
                let mut bytes: Vec<u8> = b"x\n"
                    .iter()
                    .copied()
                    .cycle()
                    .take(super::SCAN_CHUNK_BYTES - split)
                    .collect();
                bytes.push(b' ');
                bytes.extend_from_slice(marker.as_bytes());
                let result = scanner.scan(&mut Cursor::new(bytes), u64::MAX).unwrap();
                assert!(result.finding.is_some(), "split={split}");
            }
        }
    }

    #[test]
    fn ambiguous_long_context_is_not_reported_clean() {
        let scanner = DefaultSensitiveScanner::default();
        assert!(scanner
            .scan(&mut Cursor::new(vec![b'x'; 100_000]), u64::MAX)
            .is_err());
        let clean = b"ordinary text\n".repeat(400_000);
        let result = scanner.scan(&mut Cursor::new(clean), u64::MAX).unwrap();
        assert!(result.finding.is_none());
        assert!(!result.truncated);
    }

    #[test]
    fn binary_prefix_does_not_hide_credentials() {
        let scanner = DefaultSensitiveScanner::default();
        for payload in [
            b"-----BEGIN PRIVATE KEY-----".as_slice(),
            b"Authorization: Bearer abcdefghijklmnopqrstuvwxyz".as_slice(),
            b"https://user:secretpass@example.invalid".as_slice(),
        ] {
            let mut bytes = vec![0, 255, 254, 0, 1];
            bytes.extend_from_slice(payload);
            let result = scanner.scan(&mut Cursor::new(bytes), 1024).unwrap();
            assert!(result.finding.is_some());
            assert!(!result.truncated);
        }
    }

    #[test]
    fn binary_content_past_limit_remains_explicitly_incomplete() {
        let scanner = DefaultSensitiveScanner::default();
        let mut bytes = vec![0; 65];
        bytes.extend_from_slice(b"-----BEGIN PRIVATE KEY-----");
        let result = scanner.scan(&mut Cursor::new(bytes), 64).unwrap();
        assert!(result.truncated);
        assert!(result.finding.is_none());
    }

    #[test]
    fn content_scanner_detects_private_keys_and_tokens() {
        let scanner = DefaultSensitiveScanner::default();
        let mut key = Cursor::new(b"-----BEGIN PRIVATE KEY-----\nFAKE TEST DATA".to_vec());
        assert_eq!(
            scanner.scan(&mut key, 1024).unwrap().finding.unwrap().rule,
            "private_key_header"
        );

        let mut token = Cursor::new(b"Authorization: Bearer abcdefghijklmnopqrstuvwxyz".to_vec());
        assert_eq!(
            scanner
                .scan(&mut token, 1024)
                .unwrap()
                .finding
                .unwrap()
                .rule,
            "token_or_authorization"
        );
    }
}
