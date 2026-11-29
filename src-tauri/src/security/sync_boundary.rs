//! Internal state is never sync payload, regardless of profile overrides.
//! Match components so nested repositories and worktree .git files are covered.
pub fn is_internal_sync_path(relative: &str) -> bool {
    relative.replace('\\', "/").split('/').any(|part| {
        let name = part.to_ascii_lowercase();
        matches!(name.as_str(), ".git" | ".hg" | ".svn" | ".v-cli")
            || name.starts_with(".vibegui-sync-")
            || name.starts_with(".vibegui-write-")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protects_nested_metadata_without_hiding_normal_dotfiles() {
        for path in [
            ".git",
            "nested/.GIT/config",
            "repo\\.git\\HEAD",
            ".v-cli/vv/backup.json",
            ".vibegui-sync-123/backup/file",
        ] {
            assert!(is_internal_sync_path(path), "{path}");
        }
        for path in [
            ".github/workflows/ci.yml",
            ".gitignore",
            ".v-cli-ignore",
            "src/git.rs",
        ] {
            assert!(!is_internal_sync_path(path), "{path}");
        }
    }
}
