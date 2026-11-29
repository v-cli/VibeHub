use blake3::Hasher;
use globset::{GlobBuilder, GlobMatcher};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::domain::sync::{
    DeletePolicy, DiffItem, DiffKind, DiffOptions, DiffStats, FileMetadataDto, FileTypeDto,
    ManifestEntry, RiskLevel, SyncManifest, SyncPlan,
};
use crate::error::{ApiWarning, ErrorCode};
use crate::security::sensitive::{
    ContentScanner, DefaultSensitiveScanner, SensitiveFinding, SensitiveRisk,
};

const HASH_BUFFER_SIZE: usize = 64 * 1024;
const IGNORE_FILE: &str = ".v-cli-ignore";

#[derive(Debug)]
pub struct DiffError {
    pub code: ErrorCode,
    pub message: String,
}

impl fmt::Display for DiffError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for DiffError {}

#[derive(Debug, Clone)]
struct ScannedEntry {
    absolute_path: PathBuf,
    metadata: Metadata,
    file_type: FileTypeDto,
    symlink_outside_root: bool,
}

#[derive(Debug)]
struct HashOutcome {
    hash: String,
    changed_while_reading: bool,
}

#[derive(Debug)]
struct IgnoreRule {
    original: String,
    negated: bool,
    matchers: Vec<GlobMatcher>,
}

#[derive(Debug, Default)]
struct IgnoreMatcher {
    rules: Vec<IgnoreRule>,
}

impl IgnoreMatcher {
    fn matched_rule(&self, path: &str) -> Option<String> {
        let mut matched = None;
        for rule in &self.rules {
            if rule.matchers.iter().any(|matcher| matcher.is_match(path)) {
                matched = (!rule.negated).then(|| rule.original.clone());
            }
        }
        matched
    }
}

/// Builds a read-only one-way plan from `source_root` (private workspace) to
/// `target_root` (Git workspace). This function never copies, overwrites, or
/// deletes a file.
pub fn plan_directory_diff(
    source_root: &Path,
    target_root: &Path,
    options: &DiffOptions,
) -> Result<SyncPlan, DiffError> {
    validate_root(source_root, "source")?;
    validate_root(target_root, "target")?;

    let mut warnings = Vec::new();
    if options.baseline.is_none() {
        warnings.push(warning(
            "baseline_missing",
            "No sync baseline was supplied; two-sided changes cannot be ruled out.",
            None,
        ));
    }

    let ignore = load_ignore_rules(source_root, &mut warnings);
    let include = compile_profile_rules(&options.include_rules, "include", &mut warnings);
    let exclude = compile_profile_rules(&options.exclude_rules, "exclude", &mut warnings);
    let sensitive = compile_profile_rules(&options.sensitive_rules, "sensitive", &mut warnings);
    let required = compile_profile_rules(&options.required_rules, "required", &mut warnings);
    let preserved = compile_profile_rules(&options.preserved_rules, "preserved", &mut warnings);
    let forbidden = compile_profile_rules(&options.forbidden_rules, "forbidden", &mut warnings);
    let mut source = BTreeMap::new();
    let mut target = BTreeMap::new();
    scan_root(source_root, source_root, &mut source, &mut warnings)?;
    scan_root(target_root, target_root, &mut target, &mut warnings)?;

    let case_conflicts = detect_case_conflicts(source.keys().chain(target.keys()));
    let sensitive_scanner = DefaultSensitiveScanner::default();
    let mut all_paths = BTreeSet::new();
    all_paths.extend(source.keys().cloned());
    all_paths.extend(target.keys().cloned());

    let mut items = Vec::new();
    let mut stats = DiffStats::default();
    let mut manifest = SyncManifest::default();

    for relative_path in all_paths {
        let source_entry = source.get(&relative_path);
        let target_entry = target.get(&relative_path);
        let mut source_hash = None;
        let mut target_hash = None;

        let (kind, reason, rule, risk) = if case_conflicts.contains(&relative_path) {
            (
                DiffKind::Conflict,
                Some("case_insensitive_path_collision".to_owned()),
                Some("case_folded_relative_path".to_owned()),
                RiskLevel::High,
            )
        } else if source_entry.is_some_and(|entry| entry.symlink_outside_root)
            || target_entry.is_some_and(|entry| entry.symlink_outside_root)
        {
            (
                DiffKind::Sensitive,
                Some("SECURITY_BLOCKED: symlink resolves outside workspace root".to_owned()),
                Some("symlink_outside_root".to_owned()),
                RiskLevel::Critical,
            )
        } else if let Some(rule) = forbidden.matched_rule(&relative_path) {
            (
                DiffKind::Sensitive,
                Some("forbidden_profile_rule_matched".to_owned()),
                Some(rule),
                RiskLevel::Critical,
            )
        } else if let Some(finding) = sensitive_scanner.scan_path(&relative_path) {
            sensitive_tuple(finding)
        } else if let Some(rule) = sensitive.matched_rule(&relative_path) {
            (
                DiffKind::Sensitive,
                Some("sensitive_profile_rule_matched".to_owned()),
                Some(rule),
                RiskLevel::High,
            )
        } else if source_entry.is_some_and(|entry| entry.file_type == FileTypeDto::Symlink)
            || target_entry.is_some_and(|entry| entry.file_type == FileTypeDto::Symlink)
        {
            (
                DiffKind::Ignored,
                Some("symlink_not_followed".to_owned()),
                Some("follow_symlinks=false".to_owned()),
                RiskLevel::Medium,
            )
        } else if source_entry.is_none() {
            if let Some(rule) = preserved.matched_rule(&relative_path) {
                (
                    DiffKind::Ignored,
                    Some("preserved_target_rule_matched".to_owned()),
                    Some(rule),
                    RiskLevel::Low,
                )
            } else if !include.rules.is_empty() && include.matched_rule(&relative_path).is_none() {
                (
                    DiffKind::Ignored,
                    Some("not_included_by_profile".to_owned()),
                    Some("include_rules".to_owned()),
                    RiskLevel::Low,
                )
            } else if let Some(rule) = exclude.matched_rule(&relative_path) {
                (
                    DiffKind::Ignored,
                    Some("exclude_profile_rule_matched".to_owned()),
                    Some(rule),
                    RiskLevel::Low,
                )
            } else if let Some(ignore_rule) = ignore.matched_rule(&relative_path) {
                (
                    DiffKind::Ignored,
                    Some("ignore_rule_matched".to_owned()),
                    Some(ignore_rule),
                    RiskLevel::Low,
                )
            } else {
                classify_regular_file(
                    &relative_path,
                    source_entry,
                    target_entry,
                    options,
                    &sensitive_scanner,
                    &mut source_hash,
                    &mut target_hash,
                    &mut warnings,
                )?
            }
        } else if !include.rules.is_empty() && include.matched_rule(&relative_path).is_none() {
            (
                DiffKind::Ignored,
                Some("not_included_by_profile".to_owned()),
                Some("include_rules".to_owned()),
                RiskLevel::Low,
            )
        } else if let Some(rule) = exclude.matched_rule(&relative_path) {
            (
                DiffKind::Ignored,
                Some("exclude_profile_rule_matched".to_owned()),
                Some(rule),
                RiskLevel::Low,
            )
        } else if let Some(ignore_rule) = ignore.matched_rule(&relative_path) {
            (
                DiffKind::Ignored,
                Some("ignore_rule_matched".to_owned()),
                Some(ignore_rule),
                RiskLevel::Low,
            )
        } else {
            classify_regular_file(
                &relative_path,
                source_entry,
                target_entry,
                options,
                &sensitive_scanner,
                &mut source_hash,
                &mut target_hash,
                &mut warnings,
            )?
        };

        let source_dto = metadata_dto(source_entry, source_hash.clone());
        let target_dto = metadata_dto(target_entry, target_hash.clone());
        stats.record(kind);

        let preferred = source_dto.as_ref().or(target_dto.as_ref());
        manifest.entries.insert(
            relative_path.clone(),
            ManifestEntry {
                relative_path: relative_path.clone(),
                size: preferred.map(|metadata| metadata.size),
                mtime_ms: preferred.and_then(|metadata| metadata.modified_at_ms),
                content_hash: if source_hash == target_hash {
                    source_hash.clone()
                } else {
                    None
                },
                source_hash,
                target_hash,
                last_synced_at: options
                    .baseline
                    .as_ref()
                    .and_then(|baseline| baseline.entries.get(&relative_path))
                    .and_then(|entry| entry.last_synced_at.clone()),
            },
        );

        if kind != DiffKind::Unchanged || options.include_unchanged {
            items.push(DiffItem {
                relative_path,
                kind,
                source: source_dto,
                target: target_dto,
                reason,
                rule,
                risk_level: risk,
                // Planning remains read-only. Safe rows may be selected by the UI,
                // while blocked categories can never become selectable.
                selected: false,
                selectable: matches!(kind, DiffKind::Added | DiffKind::Modified),
            });
        }
    }

    for rule in &required.rules {
        let present = source
            .keys()
            .any(|path| rule.matchers.iter().any(|matcher| matcher.is_match(path)));
        if !present {
            let relative_path = format!("<required:{}>", rule.original);
            stats.record(DiffKind::Conflict);
            items.push(DiffItem {
                relative_path,
                kind: DiffKind::Conflict,
                source: None,
                target: None,
                reason: Some("required_profile_rule_missing_from_source".to_owned()),
                rule: Some(rule.original.clone()),
                risk_level: RiskLevel::High,
                selected: false,
                selectable: false,
            });
        }
    }

    items.sort_by(|left, right| {
        item_priority(left.kind)
            .cmp(&item_priority(right.kind))
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });

    Ok(SyncPlan {
        delete_policy: DeletePolicy::Never,
        items,
        stats,
        warnings,
        manifest,
        binding: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn classify_regular_file(
    relative_path: &str,
    source: Option<&ScannedEntry>,
    target: Option<&ScannedEntry>,
    options: &DiffOptions,
    scanner: &DefaultSensitiveScanner,
    source_hash: &mut Option<String>,
    target_hash: &mut Option<String>,
    warnings: &mut Vec<ApiWarning>,
) -> Result<(DiffKind, Option<String>, Option<String>, RiskLevel), DiffError> {
    match (source, target) {
        (Some(source), None) => {
            if let Some(finding) = scan_content(relative_path, source, scanner, options, warnings) {
                return Ok(sensitive_tuple(finding));
            }
            let Some(hash) = try_hash_entry(relative_path, "source", source, warnings) else {
                return Ok(unreadable_tuple());
            };
            *source_hash = Some(hash);
            Ok((DiffKind::Added, None, None, RiskLevel::Low))
        }
        (None, Some(target)) => {
            let Some(hash) = try_hash_entry(relative_path, "target", target, warnings) else {
                return Ok(unreadable_tuple());
            };
            *target_hash = Some(hash);
            Ok((
                DiffKind::Deleted,
                Some("present_only_in_target; delete_policy=never".to_owned()),
                Some("delete_policy=never".to_owned()),
                RiskLevel::Medium,
            ))
        }
        (Some(source), Some(target)) => {
            // Scan before equality/conflict shortcuts: a content or metadata
            // match is not evidence that a file is safe to publish.
            if let Some(finding) = scan_content(relative_path, source, scanner, options, warnings) {
                return Ok(sensitive_tuple(finding));
            }
            // Size and mtime are not proof of equality (coarse timestamps and
            // same-length edits can coincide). Always hash before marking unchanged.
            let Some(source_outcome) =
                try_hash_entry_outcome(relative_path, "source", source, warnings)
            else {
                return Ok(unreadable_tuple());
            };
            let Some(target_outcome) =
                try_hash_entry_outcome(relative_path, "target", target, warnings)
            else {
                return Ok(unreadable_tuple());
            };
            *source_hash = Some(source_outcome.hash.clone());
            *target_hash = Some(target_outcome.hash.clone());

            if source_outcome.hash == target_outcome.hash {
                return Ok((DiffKind::Unchanged, None, None, RiskLevel::Low));
            }

            if is_two_sided_conflict(
                relative_path,
                &source_outcome.hash,
                &target_outcome.hash,
                options,
            ) {
                return Ok((
                    DiffKind::Conflict,
                    Some("source_and_target_changed_since_baseline".to_owned()),
                    Some("baseline_hash_comparison".to_owned()),
                    RiskLevel::High,
                ));
            }

            Ok((DiffKind::Modified, None, None, RiskLevel::Medium))
        }
        (None, None) => unreachable!("union path must exist on at least one side"),
    }
}

fn is_two_sided_conflict(
    relative_path: &str,
    source_hash: &str,
    target_hash: &str,
    options: &DiffOptions,
) -> bool {
    let Some(entry) = options
        .baseline
        .as_ref()
        .and_then(|baseline| baseline.entries.get(relative_path))
    else {
        return false;
    };

    let source_changed = entry
        .source_hash
        .as_deref()
        .or(entry.content_hash.as_deref())
        .is_some_and(|baseline_hash| baseline_hash != source_hash);
    let target_changed = entry
        .target_hash
        .as_deref()
        .or(entry.content_hash.as_deref())
        .is_some_and(|baseline_hash| baseline_hash != target_hash);
    source_changed && target_changed && source_hash != target_hash
}

fn scan_content(
    relative_path: &str,
    entry: &ScannedEntry,
    scanner: &dyn ContentScanner,
    options: &DiffOptions,
    warnings: &mut Vec<ApiWarning>,
) -> Option<SensitiveFinding> {
    let mut file = match File::open(&entry.absolute_path) {
        Ok(file) => BufReader::new(file),
        Err(_) => {
            warnings.push(path_warning(
                "content_scan_unavailable",
                "File content could not be opened for sensitive scanning.",
                relative_path,
            ));
            return None;
        }
    };

    match scanner.scan(&mut file, options.content_scan_limit_bytes) {
        Ok(result) => {
            if result.truncated {
                warnings.push(path_warning(
                    "content_scan_truncated",
                    "Sensitive content scan reached its configured byte limit.",
                    relative_path,
                ));
            }
            result.finding
        }
        Err(_) => {
            warnings.push(path_warning(
                "content_scan_failed",
                "Sensitive content scan failed; the plan remains read-only.",
                relative_path,
            ));
            None
        }
    }
}

fn try_hash_entry(
    relative_path: &str,
    side: &str,
    entry: &ScannedEntry,
    warnings: &mut Vec<ApiWarning>,
) -> Option<String> {
    try_hash_entry_outcome(relative_path, side, entry, warnings).map(|outcome| outcome.hash)
}

fn try_hash_entry_outcome(
    relative_path: &str,
    side: &str,
    entry: &ScannedEntry,
    warnings: &mut Vec<ApiWarning>,
) -> Option<HashOutcome> {
    let outcome = match hash_file_streaming(&entry.absolute_path) {
        Ok(outcome) => outcome,
        Err(_) => {
            warnings.push(warning(
                "hash_unavailable",
                "A file could not be read for hashing; it was blocked from selection.",
                Some((
                    "entry",
                    json!({ "relativePath": relative_path, "side": side }),
                )),
            ));
            return None;
        }
    };
    if outcome.changed_while_reading {
        warnings.push(path_warning(
            "file_changed_while_hashing",
            "File metadata changed while its content hash was being calculated.",
            relative_path,
        ));
    }
    Some(outcome)
}

fn hash_file_streaming(path: &Path) -> io::Result<HashOutcome> {
    hash_file_streaming_with_hook(path, |_| {})
}

fn hash_file_streaming_with_hook<F>(path: &Path, mut after_chunk: F) -> io::Result<HashOutcome>
where
    F: FnMut(usize),
{
    let before = fs::metadata(path)?;
    let mut reader = BufReader::with_capacity(HASH_BUFFER_SIZE, File::open(path)?);
    let mut hasher = Hasher::new();
    let mut buffer = [0_u8; HASH_BUFFER_SIZE];
    let mut chunks = 0;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        chunks += 1;
        after_chunk(chunks);
    }
    let after = fs::metadata(path)?;
    Ok(HashOutcome {
        hash: hasher.finalize().to_hex().to_string(),
        changed_while_reading: before.len() != after.len()
            || modified_ms(&before) != modified_ms(&after),
    })
}

fn scan_root(
    root: &Path,
    current: &Path,
    output: &mut BTreeMap<String, ScannedEntry>,
    warnings: &mut Vec<ApiWarning>,
) -> Result<(), DiffError> {
    let entries = fs::read_dir(current).map_err(|_| DiffError {
        code: ErrorCode::IoError,
        message: "Unable to read a workspace directory.".to_owned(),
    })?;

    for result in entries {
        let entry = match result {
            Ok(entry) => entry,
            Err(_) => {
                warnings.push(warning(
                    "directory_entry_unavailable",
                    "A directory entry could not be read and was skipped.",
                    None,
                ));
                continue;
            }
        };
        let path = entry.path();
        let relative = match logical_relative_path(root, &path) {
            Ok(path) => path,
            Err(()) => {
                warnings.push(warning(
                    "invalid_relative_path",
                    "An entry with an unsafe relative path was skipped.",
                    None,
                ));
                continue;
            }
        };
        // Prune before metadata access, traversal or hashing (also covers .git
        // files used by worktrees). Profiles cannot opt internal state back in.
        if crate::security::sync_boundary::is_internal_sync_path(&relative) {
            continue;
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => {
                warnings.push(path_warning(
                    "metadata_unavailable",
                    "Entry metadata could not be read and was skipped.",
                    &relative,
                ));
                continue;
            }
        };

        if is_link_like(&metadata) {
            let outside = symlink_resolves_outside(root, &path);
            output.insert(
                relative,
                ScannedEntry {
                    absolute_path: path,
                    metadata,
                    file_type: FileTypeDto::Symlink,
                    symlink_outside_root: outside,
                },
            );
        } else if metadata.is_dir() {
            if let Err(error) = scan_root(root, &path, output, warnings) {
                warnings.push(path_warning(
                    "directory_scan_failed",
                    &error.message,
                    &relative,
                ));
            }
        } else {
            let file_type = if metadata.is_file() {
                FileTypeDto::File
            } else {
                FileTypeDto::Other
            };
            output.insert(
                relative,
                ScannedEntry {
                    absolute_path: path,
                    metadata,
                    file_type,
                    symlink_outside_root: false,
                },
            );
        }
    }
    Ok(())
}

fn logical_relative_path(root: &Path, path: &Path) -> Result<String, ()> {
    let relative = path.strip_prefix(root).map_err(|_| ())?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            _ => return Err(()),
        }
    }
    if parts.is_empty() {
        return Err(());
    }
    Ok(parts.join("/"))
}

fn is_link_like(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        return metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    }
    #[cfg(not(windows))]
    false
}

fn symlink_resolves_outside(root: &Path, path: &Path) -> bool {
    let Ok(root) = fs::canonicalize(root) else {
        return true;
    };
    let Ok(destination) = fs::canonicalize(path) else {
        return true;
    };
    !destination.starts_with(root)
}

fn load_ignore_rules(root: &Path, warnings: &mut Vec<ApiWarning>) -> IgnoreMatcher {
    let path = root.join(IGNORE_FILE);
    if !path.is_file() {
        return IgnoreMatcher::default();
    }

    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(_) => {
            warnings.push(warning(
                "ignore_file_unavailable",
                "The selected ignore file could not be read.",
                None,
            ));
            return IgnoreMatcher::default();
        }
    };

    let mut matcher = IgnoreMatcher::default();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let negated = trimmed.starts_with('!');
        let pattern = trimmed.trim_start_matches('!').trim_start_matches('/');
        if pattern.is_empty() {
            continue;
        }
        let normalized = pattern.replace('\\', "/");
        let expanded = expand_ignore_pattern(&normalized);
        let matchers = expanded
            .iter()
            .filter_map(|pattern| {
                GlobBuilder::new(pattern)
                    .literal_separator(true)
                    .backslash_escape(false)
                    .build()
                    .ok()
                    .map(|glob| glob.compile_matcher())
            })
            .collect::<Vec<_>>();
        if matchers.is_empty() {
            warnings.push(warning(
                "invalid_ignore_rule",
                "An invalid ignore rule was skipped.",
                Some(("rule", json!(trimmed))),
            ));
            continue;
        }
        matcher.rules.push(IgnoreRule {
            original: trimmed.to_owned(),
            negated,
            matchers,
        });
    }
    matcher
}

fn compile_profile_rules(
    rules: &[String],
    rule_kind: &str,
    warnings: &mut Vec<ApiWarning>,
) -> IgnoreMatcher {
    let mut matcher = IgnoreMatcher::default();
    for original in rules {
        let trimmed = original.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = trimmed.trim_start_matches('/').replace('\\', "/");
        let matchers = expand_ignore_pattern(&normalized)
            .iter()
            .filter_map(|pattern| {
                GlobBuilder::new(pattern)
                    .literal_separator(true)
                    .backslash_escape(false)
                    .build()
                    .ok()
                    .map(|glob| glob.compile_matcher())
            })
            .collect::<Vec<_>>();
        if matchers.is_empty() {
            warnings.push(warning(
                "invalid_profile_rule",
                "An invalid sync profile rule was skipped.",
                Some(("rule", json!({"kind": rule_kind, "value": trimmed}))),
            ));
            continue;
        }
        matcher.rules.push(IgnoreRule {
            original: trimmed.to_owned(),
            negated: false,
            matchers,
        });
    }
    matcher
}

fn expand_ignore_pattern(pattern: &str) -> Vec<String> {
    let pattern = pattern.trim_end_matches('/');
    let directory = format!("{pattern}/**");
    if pattern.contains('/') {
        vec![pattern.to_owned(), directory]
    } else {
        vec![
            pattern.to_owned(),
            format!("**/{pattern}"),
            directory,
            format!("**/{pattern}/**"),
        ]
    }
}

fn detect_case_conflicts<'a>(paths: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
    let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in paths {
        grouped
            .entry(path.to_lowercase())
            .or_default()
            .insert(path.clone());
    }
    grouped
        .into_values()
        .filter(|paths| paths.len() > 1)
        .flatten()
        .collect()
}

fn metadata_dto(entry: Option<&ScannedEntry>, hash: Option<String>) -> Option<FileMetadataDto> {
    entry.map(|entry| FileMetadataDto {
        size: entry.metadata.len(),
        modified_at_ms: modified_ms(&entry.metadata),
        content_hash: hash,
        file_type: entry.file_type,
    })
}

fn modified_ms(metadata: &Metadata) -> Option<u64> {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
}

fn validate_root(root: &Path, label: &str) -> Result<(), DiffError> {
    if !root.is_absolute() || !root.is_dir() {
        return Err(DiffError {
            code: ErrorCode::InvalidArgument,
            message: format!("The {label} workspace root must be an existing absolute directory."),
        });
    }
    fs::canonicalize(root).map_err(|_| DiffError {
        code: ErrorCode::SecurityBlocked,
        message: format!("The {label} workspace root could not be canonicalized safely."),
    })?;
    Ok(())
}

fn unreadable_tuple() -> (DiffKind, Option<String>, Option<String>, RiskLevel) {
    (
        DiffKind::Conflict,
        Some("file_content_unavailable".to_owned()),
        Some("hash_required_but_unavailable".to_owned()),
        RiskLevel::High,
    )
}

fn sensitive_tuple(
    finding: SensitiveFinding,
) -> (DiffKind, Option<String>, Option<String>, RiskLevel) {
    let risk = match finding.risk {
        SensitiveRisk::High => RiskLevel::High,
        SensitiveRisk::Critical => RiskLevel::Critical,
    };
    (
        DiffKind::Sensitive,
        Some(finding.reason),
        Some(finding.rule),
        risk,
    )
}

fn item_priority(kind: DiffKind) -> u8 {
    match kind {
        DiffKind::Sensitive => 0,
        DiffKind::Conflict => 1,
        DiffKind::Added => 2,
        DiffKind::Modified => 3,
        DiffKind::Deleted => 4,
        DiffKind::Ignored => 5,
        DiffKind::Unchanged => 6,
    }
}

fn warning(code: &str, message: &str, detail: Option<(&str, serde_json::Value)>) -> ApiWarning {
    let details = detail.map(|(key, value)| BTreeMap::from([(key.to_owned(), value)]));
    ApiWarning {
        code: code.to_owned(),
        message: message.to_owned(),
        details,
    }
}

fn path_warning(code: &str, message: &str, relative_path: &str) -> ApiWarning {
    warning(code, message, Some(("relativePath", json!(relative_path))))
}

#[cfg(test)]
mod tests {
    use super::{hash_file_streaming_with_hook, plan_directory_diff};
    use crate::domain::sync::{DiffKind, DiffOptions, ManifestEntry, SyncManifest};
    use std::collections::BTreeMap;
    use std::fs;
    use tempfile::TempDir;

    fn roots() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        (temp, source, target)
    }

    fn write(path: &std::path::Path, content: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn classifies_added_modified_deleted_and_unchanged_without_delete_actions() {
        let (_temp, source, target) = roots();
        write(&source.join("added.rs"), b"new");
        write(&source.join("modified.rs"), b"source changed");
        write(&target.join("modified.rs"), b"old");
        write(&target.join("deleted.rs"), b"target only");
        write(&source.join("same.rs"), b"same");
        write(&target.join("same.rs"), b"same");

        let options = DiffOptions {
            include_unchanged: true,
            ..DiffOptions::default()
        };
        let plan = plan_directory_diff(&source, &target, &options).unwrap();
        let kinds = plan
            .items
            .iter()
            .map(|item| (item.relative_path.as_str(), item.kind))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(kinds["added.rs"], DiffKind::Added);
        assert_eq!(kinds["modified.rs"], DiffKind::Modified);
        assert_eq!(kinds["deleted.rs"], DiffKind::Deleted);
        assert_eq!(kinds["same.rs"], DiffKind::Unchanged);
        assert!(plan.items.iter().all(|item| !item.selected));
        assert_eq!(
            serde_json::to_value(&plan).unwrap()["deletePolicy"],
            "never"
        );
        assert!(plan
            .warnings
            .iter()
            .any(|warning| warning.code == "baseline_missing"));
    }

    #[test]
    fn ignore_and_sensitive_rules_have_stable_precedence() {
        let (_temp, source, target) = roots();
        write(&source.join(".v-cli-ignore"), b"ignored/**\n.env\n");
        write(&source.join("retired-ignore-file"), b"other/**\n");
        write(&source.join("ignored/cache.bin"), b"cache");
        write(&source.join("other/kept.bin"), b"kept");
        write(&source.join(".env"), b"PASSWORD=test-only\n");

        let plan = plan_directory_diff(&source, &target, &DiffOptions::default()).unwrap();
        let env = plan
            .items
            .iter()
            .find(|item| item.relative_path == ".env")
            .unwrap();
        assert_eq!(env.kind, DiffKind::Sensitive);
        assert!(!env.selected);
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "ignored/cache.bin")
                .unwrap()
                .kind,
            DiffKind::Ignored
        );
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "other/kept.bin")
                .unwrap()
                .kind,
            DiffKind::Added
        );
        assert!(!plan
            .warnings
            .iter()
            .any(|warning| warning.code == "multiple_ignore_files"));
    }

    #[test]
    fn profile_rules_control_selection_and_repository_boundaries() {
        let (_temp, source, target) = roots();
        write(&source.join("src/main.rs"), b"main");
        write(&source.join("src/secret.txt"), b"not actually a token");
        write(&source.join("README.md"), b"readme");
        write(&source.join("forbidden/debug.log"), b"debug");
        write(&target.join("generated/cache.json"), b"target-owned");
        let options = DiffOptions {
            include_rules: vec!["src/**".into(), "README.md".into(), "forbidden/**".into()],
            exclude_rules: vec!["src/secret.txt".into()],
            sensitive_rules: vec!["src/secret.txt".into()],
            required_rules: vec!["LICENSE".into()],
            preserved_rules: vec!["generated/**".into()],
            forbidden_rules: vec!["forbidden/**".into()],
            ..DiffOptions::default()
        };
        let plan = plan_directory_diff(&source, &target, &options).unwrap();
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "src/main.rs")
                .unwrap()
                .kind,
            DiffKind::Added
        );
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "src/secret.txt")
                .unwrap()
                .kind,
            DiffKind::Sensitive
        );
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "forbidden/debug.log")
                .unwrap()
                .kind,
            DiffKind::Sensitive
        );
        assert_eq!(
            plan.items
                .iter()
                .find(|item| item.relative_path == "generated/cache.json")
                .unwrap()
                .kind,
            DiffKind::Ignored
        );
        assert!(plan.items.iter().any(|item| {
            item.relative_path == "<required:LICENSE>" && item.kind == DiffKind::Conflict
        }));
    }

    #[test]
    fn content_private_key_is_sensitive() {
        let (_temp, source, target) = roots();
        write(
            &source.join("notes.txt"),
            b"-----BEGIN PRIVATE KEY-----\nFAKE TEST FIXTURE",
        );
        let plan = plan_directory_diff(&source, &target, &DiffOptions::default()).unwrap();
        let item = plan
            .items
            .iter()
            .find(|item| item.relative_path == "notes.txt")
            .unwrap();
        assert_eq!(item.kind, DiffKind::Sensitive);
        assert_eq!(item.rule.as_deref(), Some("private_key_header"));
    }

    #[test]
    fn baseline_detects_two_sided_conflict() {
        let (_temp, source, target) = roots();
        write(&source.join("both.txt"), b"source now");
        write(&target.join("both.txt"), b"target now");
        let old_hash = blake3::hash(b"baseline").to_hex().to_string();
        let baseline = SyncManifest {
            entries: BTreeMap::from([(
                "both.txt".to_owned(),
                ManifestEntry {
                    relative_path: "both.txt".to_owned(),
                    size: Some(8),
                    mtime_ms: None,
                    content_hash: Some(old_hash.clone()),
                    source_hash: Some(old_hash.clone()),
                    target_hash: Some(old_hash),
                    last_synced_at: Some("2026-08-15T00:00:00Z".to_owned()),
                },
            )]),
        };
        let options = DiffOptions {
            baseline: Some(baseline),
            ..DiffOptions::default()
        };
        let plan = plan_directory_diff(&source, &target, &options).unwrap();
        assert_eq!(plan.items[0].kind, DiffKind::Conflict);
        assert!(!plan.items[0].selected);
    }

    #[test]
    fn equal_metadata_does_not_hide_different_contents() {
        let (_temp, source, target) = roots();
        let source_file = source.join("same-size.txt");
        let target_file = target.join("same-size.txt");
        write(&source_file, b"private");
        write(&target_file, b"git old");
        let modified = source_file.metadata().unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&target_file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(
            source_file.metadata().unwrap().len(),
            target_file.metadata().unwrap().len()
        );
        assert_eq!(
            source_file.metadata().unwrap().modified().unwrap(),
            target_file.metadata().unwrap().modified().unwrap()
        );
        let plan = plan_directory_diff(&source, &target, &DiffOptions::default()).unwrap();
        let item = plan
            .items
            .iter()
            .find(|item| item.relative_path == "same-size.txt")
            .unwrap();
        assert_eq!(item.kind, DiffKind::Modified);
        assert_ne!(
            item.source.as_ref().unwrap().content_hash,
            item.target.as_ref().unwrap().content_hash
        );
    }

    #[test]
    fn detects_case_collisions() {
        let (_temp, source, target) = roots();
        write(&source.join("Readme.md"), b"one");
        write(&target.join("README.md"), b"two");
        let plan = plan_directory_diff(&source, &target, &DiffOptions::default()).unwrap();
        assert_eq!(plan.stats.conflict, 2);
    }

    #[test]
    fn repository_fixture_meets_public_and_sensitive_acceptance_case() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/diff");
        let (_temp, source, destination) = roots();
        for (directory, root, name) in [
            ("source", &source, "public-added.rs"),
            ("source", &source, "public-modified.txt"),
            ("destination", &destination, "public-modified.txt"),
            ("destination", &destination, "target-only.txt"),
        ] {
            fs::copy(fixture.join(directory).join(name), root.join(name)).unwrap();
        }
        // Protected and ignored inputs intentionally never come from the Git checkout.
        write(
            &source.join(".env"),
            b"FIXTURE_ONLY_TOKEN=not-a-real-secret\n",
        );
        write(&source.join(".v-cli-ignore"), b"ignored/**\n");
        write(&source.join("ignored/cache.txt"), b"fixture cache");
        let plan = plan_directory_diff(&source, &destination, &DiffOptions::default()).unwrap();
        let kinds = plan
            .items
            .iter()
            .map(|item| (item.relative_path.as_str(), item.kind))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(kinds["public-added.rs"], DiffKind::Added);
        assert_eq!(kinds["public-modified.txt"], DiffKind::Modified);
        assert_eq!(kinds[".env"], DiffKind::Sensitive);
        assert_eq!(kinds["target-only.txt"], DiffKind::Deleted);
        assert_eq!(kinds["ignored/cache.txt"], DiffKind::Ignored);
    }

    #[test]
    fn unicode_logical_paths_are_preserved_without_absolute_path_leaks() {
        let (_temp, source, target) = roots();
        write(&source.join("unicode-🚀/emoji-😀.txt"), b"safe");
        let plan = plan_directory_diff(&source, &target, &DiffOptions::default()).unwrap();
        assert_eq!(plan.items[0].relative_path, "unicode-🚀/emoji-😀.txt");
        let json = serde_json::to_string(&plan).unwrap();
        assert!(!json.contains(source.to_string_lossy().as_ref()));
    }

    #[test]
    fn streaming_hash_handles_large_files_and_detects_mutation() {
        let (_temp, source, _target) = roots();
        let path = source.join("large.bin");
        write(&path, &vec![7_u8; 3 * 1024 * 1024]);
        let mut mutated = false;
        let outcome = hash_file_streaming_with_hook(&path, |chunk| {
            if chunk == 2 && !mutated {
                let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
                file.set_len(4 * 1024 * 1024).unwrap();
                mutated = true;
            }
        })
        .unwrap();
        assert!(outcome.changed_while_reading);
        assert_eq!(outcome.hash.len(), 64);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_outside_root_is_security_blocked() {
        use std::os::unix::fs::symlink;
        let (temp, source, target) = roots();
        let outside = temp.path().join("outside.txt");
        write(&outside, b"outside");
        symlink(&outside, source.join("escape")).unwrap();
        let plan = plan_directory_diff(&source, &target, &DiffOptions::default()).unwrap();
        let item = plan
            .items
            .iter()
            .find(|item| item.relative_path == "escape")
            .unwrap();
        assert_eq!(item.kind, DiffKind::Sensitive);
        assert!(item.reason.as_deref().unwrap().contains("SECURITY_BLOCKED"));
    }
}
