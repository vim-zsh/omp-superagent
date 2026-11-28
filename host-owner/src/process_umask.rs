//! Process file creation mask normalization, shared by OMP-owned binaries
//! through `#[path]` includes like `rpc_chunk.rs`.
//!
//! Linux systemd user instances often run under umask 002, leaving session
//! files group-writable; worker enrollment then refuses them as not
//! owner-only. Normalizing at process startup propagates the mask to every
//! child process the binary spawns, including remote worker transports.

use rustix::fs::{Mode, RawMode};
use rustix::process::umask;

const PRIVATE_BITS: u32 = 0o022;

/// Combine the current mask with the owner-only bits. OR-ing instead of
/// replacing keeps a stricter administrator mask such as 077 intact while
/// clearing any group/other writability inherited from the service manager.
/// Call once at process startup, before threads and file creation.
pub(crate) fn normalize() {
    // The only way to read the mask is to set it; startup is single-threaded,
    // so the momentary clear cannot race other file creation.
    let current = umask(Mode::empty());
    // RawMode is u32 on Linux but u16 on macOS; the private bits fit either.
    umask(current | Mode::from_raw_mode(PRIVATE_BITS as RawMode));
}

#[cfg(test)]
mod tests {
    use std::{
        env,
        fs::{self, File},
        os::unix::fs::MetadataExt,
        process::{self, Command},
    };

    use rustix::fs::Mode;
    use rustix::process::umask;

    use super::normalize;

    const CHILD_ENV: &str = "OMP_PROCESS_UMASK_TEST_CHILD";

    fn created_mode(mask: u32) -> u32 {
        umask(Mode::from_raw_mode(mask as rustix::fs::RawMode));
        normalize();
        let path = env::temp_dir().join(format!("omp-umask-test-{}", process::id()));
        File::create(&path).expect("create probe file");
        let mode = fs::metadata(&path).expect("stat probe file").mode() & 0o777;
        fs::remove_file(&path).expect("remove probe file");
        mode
    }

    // The mask is process-global, so the checks run in a child process rather
    // than disturbing the test host's other threads.
    #[test]
    fn normalizes_group_writable_mask() {
        if env::var_os(CHILD_ENV).is_some() {
            // systemd user instance default: 002 must become owner-only.
            assert_eq!(created_mode(0o002), 0o644);
            // A stricter administrator mask is preserved, not weakened.
            assert_eq!(created_mode(0o077), 0o600);
            // The macOS default is already owner-only: normalization is a no-op.
            assert_eq!(created_mode(0o022), 0o644);
            process::exit(0);
        }
        let status = Command::new(env::current_exe().expect("test binary path"))
            .args(["normalizes_group_writable_mask", "--test-threads=1"])
            .env(CHILD_ENV, "1")
            .status()
            .expect("spawn umask test child");
        assert!(status.success());
    }
}
