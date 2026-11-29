use crate::domain::workspace::{DiscoveredProject, ProjectKind, WorkspaceScanResult};
use crate::repositories::{
    ProjectIndexEntry, ProjectIndexStats, ProjectRepository, RepositoryResult,
};
use crate::services::workspace::ScanCancellationToken;
use std::path::Path;
use uuid::Uuid;

/// Converts a completed workspace scan into one atomic repository refresh.
/// A cancelled scan is never persisted, even if it contains partial results.
pub struct ProjectIndexService<R> {
    repository: R,
}

impl<R: ProjectRepository> ProjectIndexService<R> {
    pub fn new(repository: R) -> Self {
        Self { repository }
    }

    pub fn refresh(
        &self,
        workspace_root_id: &str,
        scan: &WorkspaceScanResult,
        indexed_at: &str,
        cancellation: &ScanCancellationToken,
    ) -> RepositoryResult<ProjectIndexStats> {
        let cancelled = || scan.cancelled || cancellation.is_cancelled();
        let entries = scan
            .projects
            .iter()
            .map(project_index_entry)
            .collect::<Vec<_>>();
        let mut stats = self.repository.apply_project_index(
            workspace_root_id,
            &entries,
            indexed_at,
            &cancelled,
        )?;
        stats.errors = scan
            .projects
            .iter()
            .filter(|project| !project.warnings.is_empty())
            .count() as u64;
        Ok(stats)
    }

    pub fn repository(&self) -> &R {
        &self.repository
    }
}

fn project_index_entry(project: &DiscoveredProject) -> ProjectIndexEntry {
    ProjectIndexEntry {
        id: project
            .id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        workspace_root_id: project.workspace_root_id.clone(),
        name: project.name.clone(),
        path: project.path.to_string_lossy().into_owned(),
        path_key: normalized_path_key(&project.path),
        kind: match project.kind {
            ProjectKind::Plain => "plain",
            ProjectKind::Git => "git",
            ProjectKind::Vv => "vv",
            ProjectKind::GitAndVv => "git_and_vv",
        }
        .to_owned(),
        last_modified_at: project.last_modified_at.map(unix_millis_to_rfc3339),
    }
}

pub fn normalized_path_key(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

// Dependency-free UTC conversion for filesystem modification timestamps.
fn unix_millis_to_rfc3339(millis: u64) -> String {
    let seconds = millis / 1000;
    let milliseconds = millis % 1000;
    let days = (seconds / 86_400) as i64;
    let day_seconds = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3600;
    let minute = (day_seconds % 3600) / 60;
    let second = day_seconds % 60;
    if milliseconds == 0 {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
    } else {
        format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milliseconds:03}Z"
        )
    }
}

// Howard Hinnant's civil-from-days algorithm; input is days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_epoch_and_fractional_millis() {
        assert_eq!(unix_millis_to_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            unix_millis_to_rfc3339(1_787_310_896_123),
            "2026-08-21T11:14:56.123Z"
        );
    }
}
