//! A daemon keeps answering while a mount never does. The mount is a FUSE filesystem whose
//! requests nobody reads, which is what a dead NFS server looks like to a caller.
//! Skips, with a message, where FUSE cannot be mounted.
#![cfg(target_os = "linux")]

mod common;

use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{IsolatedEnv, KillOnDrop, run_with_deadline, skip, wait_until};

struct DeadMount {
    path: PathBuf,
    /// Closing it aborts the connection: everything blocked on the mount gets an error.
    device: Option<OwnedFd>,
}

impl DeadMount {
    fn new(path: PathBuf) -> Result<Self, String> {
        if !Path::new("/dev/fuse").exists() {
            return Err("/dev/fuse is missing".to_string());
        }
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        let (ours, theirs) = UnixStream::pair().map_err(|e| e.to_string())?;
        let fd = theirs.as_raw_fd();
        let mut cmd = Command::new("fusermount3");
        cmd.args(["-o", "fsname=bilterm-test,subtype=hang", "--"])
            .arg(&path)
            .env("_FUSE_COMMFD", fd.to_string())
            .stdin(Stdio::null());
        // SAFETY: `fcntl` is async-signal-safe and `fd` outlives the spawn.
        unsafe {
            cmd.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        let out = cmd.output().map_err(|e| format!("fusermount3: {e}"))?;
        drop(theirs);
        if !out.status.success() {
            return Err(format!(
                "fusermount3: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let mut byte = [0u8; 1];
        let (_, mut fds) = bilterm::pty::fdpass::recv_fds(ours.as_raw_fd(), &mut byte)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            path,
            device: Some(fds.pop().ok_or("no FUSE descriptor")?),
        })
    }
}

impl Drop for DeadMount {
    fn drop(&mut self) {
        self.device = None;
        let _ = Command::new("fusermount3")
            .args(["-u", "-z", "--"])
            .arg(&self.path)
            .status();
    }
}

/// `ctl method params`, which must answer within a few seconds.
fn ctl(env: &IsolatedEnv, method: &str, params: &str) -> String {
    let start = Instant::now();
    let out = run_with_deadline(
        env.bilterm(&["ctl", "--daemon-name", "hung", method, params]),
        Duration::from_secs(5),
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{method} took {:?}: {text}",
        start.elapsed()
    );
    text
}

#[test]
fn the_daemon_keeps_answering_while_a_mount_does_not() {
    let env = IsolatedEnv::new();
    let mount = match DeadMount::new(env.dir("nas")) {
        Ok(m) => m,
        Err(why) => return skip(&why),
    };
    let dead = mount.path.display().to_string();
    let log = std::fs::File::create(env.dir("daemon.log")).unwrap();
    let mut daemon = env.bilterm(&["--daemon", "--name", "hung", "--host-ptys"]);
    daemon
        .env("SHELL", "/bin/sh")
        .stdout(Stdio::null())
        .stderr(log);
    let _daemon = KillOnDrop(daemon.spawn().unwrap());
    assert!(
        wait_until(Duration::from_secs(20), || env
            .run(&["ctl", "--daemon-name", "hung", "workspace.status"])
            .status
            .success()),
        "daemon did not start"
    );

    let spawned = ctl(
        &env,
        "pane.spawn",
        &format!(r#"{{"job_id":"j1","direction":"split-h","cwd":"{dead}"}}"#),
    );
    assert!(spawned.contains("\"result\""), "{spawned}");
    assert!(ctl(&env, "workspace.status", "{}").contains("\"result\""));

    let browsed = ctl(
        &env,
        "wm.command",
        &format!(r#"{{"command":"theme browse {dead}/"}}"#),
    );
    assert!(browsed.contains("is not responding"), "{browsed}");
    assert!(ctl(&env, "workspace.status", "{}").contains("\"result\""));
}
