//! Security policies and platform primitives used by the process runner.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
};

/// Canonicalizes an executable and requires it to resolve to an absolute file.
pub fn canonical_executable(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable must be an absolute path",
        ));
    }

    let resolved = path.canonicalize()?;
    if !resolved.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable must resolve to a file",
        ));
    }
    Ok(resolved)
}

/// Canonicalizes a working directory. Allowed-root checks intentionally remain
/// the responsibility of the workspace trust policy above this module.
pub fn canonical_cwd(path: Option<&Path>) -> io::Result<Option<PathBuf>> {
    path.map(|value| {
        let resolved = value.canonicalize()?;
        if !resolved.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "working directory must resolve to a directory",
            ));
        }
        Ok(resolved)
    })
    .transpose()
}

/// Returns only explicitly supplied, non-secret environment variables.
///
/// The child environment is cleared before this map is applied. Keys that look
/// credential-bearing are dropped even when a caller accidentally supplies
/// them. Values are never included in an error message.
pub fn sanitized_environment(
    environment: &BTreeMap<OsString, OsString>,
) -> BTreeMap<OsString, OsString> {
    environment
        .iter()
        .filter(|(key, _)| is_allowed_env_key(key) && !is_sensitive_env_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn is_allowed_env_key(key: &OsStr) -> bool {
    matches!(
        key.to_string_lossy().to_ascii_uppercase().as_str(),
        "ACF_DATA_HOME"
            | "ACF_CACHE_HOME"
            | "XDG_DATA_HOME"
            | "XDG_CACHE_HOME"
            | "XDG_CONFIG_HOME"
            | "VV_ARCHIVE_ROOT"
            | "APPDATA"
            | "GH_CONFIG_DIR"
            | "GH_PROMPT_DISABLED"
            | "GH_NO_UPDATE_NOTIFIER"
            | "GH_NO_EXTENSION_UPDATE_NOTIFIER"
            | "BROWSER"
            | "GH_BROWSER"
            | "GIT_CONFIG_GLOBAL"
            | "GIT_CONFIG_NOSYSTEM"
            | "GIT_SSH_COMMAND"
            | "GIT_TERMINAL_PROMPT"
            | "GCM_INTERACTIVE"
            | "HOME"
            | "LANG"
            | "LC_ALL"
            | "NO_COLOR"
            | "PATH"
            | "SSH_AUTH_SOCK"
            | "SYSTEMROOT"
            | "TEMP"
            | "TMP"
            | "TMPDIR"
            | "USERPROFILE"
    )
}

fn is_sensitive_env_key(key: &OsStr) -> bool {
    let normalized = key.to_string_lossy().to_ascii_uppercase();
    let compact = normalized
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "PRIVATEKEY",
        "APIKEY",
    ]
    .iter()
    .any(|marker| compact.contains(marker))
}

#[cfg(unix)]
pub(crate) fn configure_process_group(command: &mut tokio::process::Command) {
    // SAFETY: setpgid is async-signal-safe and this closure performs no heap
    // allocation or access to shared state after fork.
    unsafe {
        command.pre_exec(|| {
            if setpgid(0, 0) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
}

#[cfg(windows)]
pub(crate) fn configure_process_group(command: &mut tokio::process::Command) {
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
}

/// Owns the platform process-tree containment primitive.
pub(crate) struct ProcessTree {
    #[cfg(unix)]
    process_group: i32,
    #[cfg(windows)]
    job: windows_job::Job,
}

impl ProcessTree {
    #[cfg(unix)]
    pub(crate) fn attach(child: &tokio::process::Child) -> io::Result<Self> {
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("spawned process has no pid"))?;
        let process_group = i32::try_from(pid)
            .map_err(|_| io::Error::other("process id does not fit platform pid type"))?;
        Ok(Self { process_group })
    }

    #[cfg(windows)]
    pub(crate) fn attach(child: &tokio::process::Child) -> io::Result<Self> {
        Ok(Self {
            job: windows_job::Job::attach(child)?,
        })
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn attach(_child: &tokio::process::Child) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "process-tree containment is unavailable on this platform",
        ))
    }

    #[cfg(unix)]
    pub(crate) fn kill(&self) -> io::Result<()> {
        // A negative pid addresses the complete process group.
        let result = unsafe { kill(-self.process_group, SIGKILL) };
        if result == 0 {
            Ok(())
        } else {
            let error = io::Error::last_os_error();
            // ESRCH means the process tree already exited.
            if error.raw_os_error() == Some(ESRCH) {
                Ok(())
            } else {
                Err(error)
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn kill(&self) -> io::Result<()> {
        self.job.terminate()
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn kill(&self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "process-tree termination is unavailable on this platform",
        ))
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

#[cfg(unix)]
const SIGKILL: i32 = 9;
#[cfg(unix)]
const ESRCH: i32 = 3;

#[cfg(unix)]
extern "C" {
    fn setpgid(pid: i32, pgid: i32) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
}

#[cfg(windows)]
mod windows_job {
    use std::{ffi::c_void, io, mem::size_of, ptr};

    type Handle = *mut c_void;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimitInformation {
        basic_limit_information: BasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    pub(super) struct Job(Handle);

    // A Job handle may be moved between runtime worker threads.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub(super) fn attach(child: &tokio::process::Child) -> io::Result<Self> {
            let handle = unsafe { CreateJobObjectW(ptr::null_mut(), ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(handle);

            let mut limits = ExtendedLimitInformation::default();
            limits.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let configured = unsafe {
                SetInformationJobObject(
                    job.0,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&mut limits as *mut ExtendedLimitInformation).cast(),
                    size_of::<ExtendedLimitInformation>() as u32,
                )
            };
            if configured == 0 {
                return Err(io::Error::last_os_error());
            }

            let process_handle = child
                .raw_handle()
                .ok_or_else(|| io::Error::other("spawned process has no handle"))?
                as Handle;
            if unsafe { AssignProcessToJobObject(job.0, process_handle) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }

        pub(super) fn terminate(&self) -> io::Result<()> {
            if unsafe { TerminateJobObject(self.0, 1) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(
            job: Handle,
            information_class: i32,
            information: *mut c_void,
            information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_and_unregistered_environment_keys_are_removed() {
        let environment = BTreeMap::from([
            (OsString::from("PATH"), OsString::from("safe")),
            (
                OsString::from("SSH_AUTH_SOCK"),
                OsString::from("/tmp/agent.sock"),
            ),
            (
                OsString::from("GH_BROWSER"),
                OsString::from("/usr/bin/open"),
            ),
            (OsString::from("BROWSER"), OsString::from("/usr/bin/open")),
            (
                OsString::from("GITHUB_TOKEN"),
                OsString::from("do-not-leak"),
            ),
            (OsString::from("DB_PASSWORD"), OsString::from("do-not-leak")),
            (
                OsString::from("UNREGISTERED_FLAG"),
                OsString::from("unsafe"),
            ),
        ]);

        let sanitized = sanitized_environment(&environment);
        assert_eq!(
            sanitized.get(OsStr::new("PATH")),
            Some(&OsString::from("safe"))
        );
        assert_eq!(
            sanitized.get(OsStr::new("SSH_AUTH_SOCK")),
            Some(&OsString::from("/tmp/agent.sock"))
        );
        assert_eq!(
            sanitized.get(OsStr::new("GH_BROWSER")),
            Some(&OsString::from("/usr/bin/open"))
        );
        assert_eq!(
            sanitized.get(OsStr::new("BROWSER")),
            Some(&OsString::from("/usr/bin/open"))
        );
        assert!(!sanitized.contains_key(OsStr::new("GITHUB_TOKEN")));
        assert!(!sanitized.contains_key(OsStr::new("DB_PASSWORD")));
        assert!(!sanitized.contains_key(OsStr::new("UNREGISTERED_FLAG")));
    }
}
