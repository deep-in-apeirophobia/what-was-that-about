//! Finding and starting the agent program (design section 3, "Launching agents"): PATH and
//! well-known folders, Windows `.cmd` shims (npm shims run as `node script.js`, others
//! through `cmd /d /s /c` with an argument allow-list), `CREATE_NO_WINDOW`, a job object that
//! kills the process tree with the app on Windows, a process group on Unix.
//!
//! What makes sure no agent process outlives us:
//! - Windows: every agent runs in its own job object with `KILL_ON_JOB_CLOSE`. Dropping the
//!   [`ProcessTree`] closes the handle, and so does the OS when the app dies in any way.
//! - Unix: the agent leads its own process group; dropping the [`ProcessTree`] sends the
//!   group SIGTERM, then SIGKILL after 2 s. On Linux the agent also gets SIGTERM when the app
//!   dies (`PR_SET_PDEATHSIG`). Everywhere the agent's stdin closes with the app, and ACP
//!   agents exit on EOF.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::AcpError;

/// A program found on disk, and how to start it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// What to execute.
    pub path: PathBuf,
    /// Arguments that go before the configured ones (e.g. the script of an npm shim).
    pub prefix_args: Vec<String>,
}

/// Find `program`: an absolute path as is, else PATH (with PATHEXT on Windows), the
/// well-known install folders, and on Unix the login shell's PATH. On Windows an npm `.cmd`
/// shim resolves to `node <script>`, so no batch file is run for it. Can block for up to 2 s
/// the first time (reading the login shell's PATH), so call it off the async runtime.
pub fn resolve(program: &str) -> Result<Resolved, AcpError> {
    let path = find(program).ok_or_else(|| AcpError::Missing {
        hint: "the program was not found".into(),
    })?;
    #[cfg(windows)]
    if is_batch(&path) {
        if let Some(script) = std::fs::read(&path)
            .ok()
            .and_then(|b| parse_npm_shim(&String::from_utf8_lossy(&b)))
        {
            let dir = path.parent().unwrap_or(Path::new("."));
            let script = dir.join(script.trim_start_matches(['\\', '/']));
            let local_node = dir.join("node.exe");
            let node = if local_node.is_file() {
                local_node
            } else {
                find("node").ok_or_else(|| AcpError::Missing {
                    hint: super::presets::NODE_HINT.into(),
                })?
            };
            return Ok(Resolved {
                path: node,
                prefix_args: vec![script.to_string_lossy().into_owned()],
            });
        }
    }
    Ok(Resolved {
        path,
        prefix_args: vec![],
    })
}

/// The file `program` names, without the shim handling of [`resolve`] (Settings shows this
/// path). None when it isn't installed.
pub fn find(program: &str) -> Option<PathBuf> {
    let program = program.trim();
    if program.is_empty() {
        return None;
    }
    let exts = program_exts();
    let p = Path::new(program);
    if p.is_absolute() || program.contains('/') || (cfg!(windows) && program.contains('\\')) {
        let found = with_exts(p, &exts).into_iter().find(|c| runnable(c))?;
        return Some(std::path::absolute(&found).unwrap_or(found));
    }
    let mut dirs = env_path();
    dirs.extend(well_known_dirs());
    if let Some(found) = find_in(program, &dirs, &exts) {
        return Some(found);
    }
    #[cfg(unix)]
    {
        find_in(program, login_shell_path(), &exts)
    }
    #[cfg(not(unix))]
    None
}

/// `program` in the first of `dirs` that has it. With `exts` (Windows), only names with one
/// of those extensions count, tried in that order within each folder.
pub fn find_in(program: &str, dirs: &[PathBuf], exts: &[String]) -> Option<PathBuf> {
    dirs.iter()
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| with_exts(&d.join(program), exts))
        .find(|c| runnable(c))
}

/// `path` itself when it already has one of `exts` (or there are none), else `path` with
/// each extension appended.
fn with_exts(path: &Path, exts: &[String]) -> Vec<PathBuf> {
    if exts.is_empty() {
        return vec![path.to_path_buf()];
    }
    let name = path.to_string_lossy().to_ascii_lowercase();
    if exts.iter().any(|e| name.ends_with(e.as_str())) {
        return vec![path.to_path_buf()];
    }
    exts.iter()
        .map(|e| {
            let mut s = path.as_os_str().to_os_string();
            s.push(e);
            PathBuf::from(s)
        })
        .collect()
}

#[cfg(unix)]
fn runnable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(p: &Path) -> bool {
    p.is_file()
}

fn program_exts() -> Vec<String> {
    if cfg!(windows) {
        windows_exts(std::env::var("PATHEXT").ok().as_deref())
    } else {
        vec![]
    }
}

/// The extensions to try on Windows, lowercase: those of `pathext` we can start (`.exe`,
/// `.com`, `.cmd`, `.bat`), `.exe` first, then in PATHEXT order. npm also installs an
/// extensionless shell script next to its `.cmd`; it is never picked.
pub fn windows_exts(pathext: Option<&str>) -> Vec<String> {
    const RUNNABLE: [&str; 4] = [".exe", ".com", ".cmd", ".bat"];
    let mut exts: Vec<String> = pathext
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| RUNNABLE.contains(&e.as_str()))
        .collect();
    exts.dedup();
    if exts.is_empty() {
        exts = vec![".exe".into(), ".cmd".into(), ".bat".into(), ".com".into()];
    }
    if let Some(i) = exts.iter().position(|e| e == ".exe") {
        let exe = exts.remove(i);
        exts.insert(0, exe);
    }
    exts
}

fn env_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default()
}

/// Where agents and Node get installed when the app's PATH doesn't say (GUI apps, Volta,
/// nvm-windows, Homebrew…).
fn well_known_dirs() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(windows) {
        if let Some(d) = env("APPDATA") {
            dirs.push(d.join("npm"));
        }
        if let Some(d) = env("LOCALAPPDATA") {
            dirs.push(d.join("Programs"));
            dirs.push(d.join("Volta").join("bin"));
            dirs.push(d.join("pnpm"));
        }
        if let Some(d) = env("USERPROFILE") {
            dirs.push(d.join(".local").join("bin"));
            dirs.push(d.join(".bun").join("bin"));
            dirs.push(d.join(".volta").join("bin"));
        }
        // nvm-windows' current version, and the Node installer's folder
        if let Some(d) = env("NVM_SYMLINK") {
            dirs.push(d);
        }
        if let Some(d) = env("ProgramFiles") {
            dirs.push(d.join("nodejs"));
        }
        if let Some(d) = env("APPDATA") {
            dirs.push(d.join("fnm").join("aliases").join("default"));
        }
    } else {
        if let Some(h) = env("HOME") {
            for sub in [".local/bin", ".npm-global/bin", ".bun/bin", ".volta/bin"] {
                dirs.push(h.join(sub));
            }
        }
        dirs.push("/opt/homebrew/bin".into());
        dirs.push("/usr/local/bin".into());
    }
    dirs
}

/// The login shell's PATH: GUI apps (notably on macOS) don't inherit the one users set up in
/// their shell profile. Read once per run with a 2 s limit; empty when that fails.
#[cfg(unix)]
fn login_shell_path() -> &'static [PathBuf] {
    use std::sync::OnceLock;
    static PATH: OnceLock<Vec<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
        read_login_path(Path::new(&shell)).unwrap_or_default()
    })
}

#[cfg(unix)]
fn read_login_path(shell: &Path) -> Option<Vec<PathBuf>> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::sync::{mpsc, Arc, Mutex};
    const MARK: &str = "__WWTA_PATH__";
    let mut child = std::process::Command::new(shell)
        .args(["-lc", &format!("printf '\\n{MARK}%s' \"$PATH\"")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    // Read on a thread of its own: a profile may start a background process that keeps the
    // pipe open after the shell exits (reading to the end would then never return), or print
    // more than the pipe holds (the shell would block until someone reads).
    let out = Arc::new(Mutex::new(Vec::new()));
    let (done, eof) = mpsc::channel::<()>();
    if let Some(mut stdout) = child.stdout.take() {
        let out = out.clone();
        let _ = std::thread::Builder::new()
            .name("wwta-login-path".into())
            .spawn(move || {
                // A PATH is short: keep only the last 64 KB, and read on to the end (closing
                // the pipe early would kill a shell whose profile prints a lot first).
                const MAX: usize = 64 * 1024;
                let mut buf = [0u8; 4096];
                while let Ok(n @ 1..) = stdout.read(&mut buf) {
                    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
                    out.extend_from_slice(&buf[..n]);
                    if out.len() > MAX {
                        let cut = out.len() - MAX;
                        out.drain(..cut);
                    }
                }
                let _ = done.send(());
            });
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                kill_group(child.id() as i32, SIGKILL);
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    // The shell is gone, so what it printed is in the pipe: wait a moment for the reader.
    let wait = deadline
        .saturating_duration_since(std::time::Instant::now())
        .max(Duration::from_millis(200));
    let _ = eof.recv_timeout(wait);
    let out = String::from_utf8_lossy(&out.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
    let path = out.rsplit_once(MARK)?.1;
    // only the line after the mark (a background process may print more)
    let path = path.lines().next().unwrap_or("").trim();
    Some(std::env::split_paths(path).collect())
}

/// The relative script path an npm (or pnpm) `.cmd` shim runs with Node, e.g.
/// `node_modules\@agentclientprotocol\claude-agent-acp\dist\index.js`. Looks at the shim's
/// last line that passes the arguments on (`%*`), with `SET "NAME=…"` variables filled in
/// (`npx.cmd` names its script through one). None for batch files that are not Node shims.
pub fn parse_npm_shim(text: &str) -> Option<String> {
    if !text.to_ascii_lowercase().contains("node") {
        return None;
    }
    let mut vars: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches('@');
        let Some(rest) = l.get(..4).filter(|s| s.eq_ignore_ascii_case("set ")) else {
            continue;
        };
        let rest = l[rest.len()..].trim();
        let rest = rest
            .strip_prefix('"')
            .and_then(|r| r.strip_suffix('"'))
            .unwrap_or(rest);
        if let Some((k, v)) = rest.split_once('=') {
            // the first definition is the unconditional one in npm's shims
            vars.entry(k.trim().to_ascii_uppercase())
                .or_insert_with(|| v.trim().to_string());
        }
    }
    let exec = text.lines().rev().find(|l| l.contains("%*"))?;
    let var = regex::Regex::new(r"%([A-Za-z_][A-Za-z0-9_]*)%").expect("valid regex");
    let exec = var.replace_all(exec, |c: &regex::Captures| {
        vars.get(&c[1].to_ascii_uppercase())
            .cloned()
            .unwrap_or_else(|| c[0].to_string())
    });
    exec.split('"').skip(1).step_by(2).find_map(|tok| {
        let t = tok.trim();
        let rest = t
            .strip_prefix("%~dp0")
            .or_else(|| t.strip_prefix("%dp0%"))?;
        let rel = rest.trim_start_matches(['\\', '/']);
        let lower = rel.to_ascii_lowercase();
        [".js", ".mjs", ".cjs"]
            .iter()
            .any(|e| lower.ends_with(e))
            .then(|| rel.to_string())
    })
}

/// An argument that can go through `cmd.exe /c` unchanged: letters, digits and
/// `_ @ + = : , . / \ -`. Anything else (spaces, quotes, `% ^ & | < > ( ) !`) could be
/// re-parsed by cmd.exe. (The design also allowed `%`; it is left out because cmd expands
/// `%NAME%` before parsing.)
pub fn cmd_safe(arg: &str) -> bool {
    !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@+=:,./\\-".contains(c))
}

/// The raw command line after `cmd.exe` that runs batch file `path` with `args`:
/// `/d /s /c ""<path>" <args>"`. Err with the reason when it can't be passed safely.
pub fn cmd_line(path: &str, args: &[String]) -> Result<String, String> {
    if path.is_empty() || path.contains(['"', '%', '\r', '\n']) {
        return Err("this agent's path contains characters that can't be passed safely on Windows; move it or use an .exe".into());
    }
    if !args.iter().all(|a| cmd_safe(a)) {
        return Err("this agent's arguments contain characters that can't be passed safely on Windows; use an .exe or a script without them".into());
    }
    let mut line = format!("/d /s /c \"\"{path}\"");
    for a in args {
        line.push(' ');
        line.push_str(a);
    }
    line.push('"');
    Ok(line)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn is_batch(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Start the agent with piped stdin/stdout/stderr, in its own process group (Unix) or job
/// object (Windows), without a console window, killed on drop. The tree guard lives for the
/// rest of the run (on Windows the job still dies with the app); use [`spawn_tree`] to kill
/// the whole tree earlier.
pub fn spawn(
    resolved: &Resolved,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
) -> std::io::Result<tokio::process::Child> {
    let tree = spawn_tree(resolved, args, env, cwd)?;
    Ok(tree.leak())
}

/// A running agent and everything it started. Dropping it kills them all (see the module
/// docs); [`ProcessTree::shutdown`] first gives the agent time to exit by itself.
pub struct ProcessTree {
    pub child: tokio::process::Child,
    guard: TreeGuard,
}

/// Kills the rest of the tree when dropped (the child itself has `kill_on_drop`).
#[derive(Default)]
struct TreeGuard {
    #[cfg(windows)]
    job: Option<job::Job>,
    #[cfg(unix)]
    pgid: Option<i32>,
}

/// Like [`spawn`], keeping the handle that kills the whole tree.
pub fn spawn_tree(
    resolved: &Resolved,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
) -> std::io::Result<ProcessTree> {
    let all_args: Vec<String> = resolved.prefix_args.iter().chain(args).cloned().collect();
    let mut cmd = command_for(&resolved.path, &all_args)?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(cwd)
        .kill_on_drop(true);
    if !env.iter().any(|(k, _)| k.eq_ignore_ascii_case("PATH")) {
        cmd.env("PATH", child_path(&resolved.path));
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(target_os = "linux")]
    {
        let parent = std::process::id() as i32;
        // SAFETY: the closure runs in the forked child before exec and only makes two
        // async-signal-safe system calls.
        unsafe {
            cmd.pre_exec(move || {
                extern "C" {
                    fn prctl(option: i32, ...) -> i32;
                    fn getppid() -> i32;
                }
                const PR_SET_PDEATHSIG: i32 = 1;
                if prctl(PR_SET_PDEATHSIG, SIGTERM as std::ffi::c_ulong) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // the app died between fork and prctl
                if getppid() != parent {
                    return Err(std::io::Error::other("the app exited"));
                }
                Ok(())
            });
        }
    }
    let child = spawn_command(cmd)?;
    #[cfg(windows)]
    {
        // Assign right away: the agent hasn't had time to start anything yet.
        let job = job::Job::new().and_then(|j| {
            let handle = child
                .raw_handle()
                .ok_or_else(|| std::io::Error::other("the agent exited at once"))?;
            j.assign(handle)?;
            Ok(j)
        });
        let job = match job {
            Ok(j) => Some(j),
            Err(e) => {
                log::warn!("agent: no job object ({e}); only the agent itself is stopped");
                None
            }
        };
        Ok(ProcessTree {
            child,
            guard: TreeGuard { job },
        })
    }
    #[cfg(unix)]
    {
        let pgid = child.id().map(|p| p as i32);
        Ok(ProcessTree {
            child,
            guard: TreeGuard { pgid },
        })
    }
    #[cfg(not(any(unix, windows)))]
    Ok(ProcessTree {
        child,
        guard: TreeGuard::default(),
    })
}

#[cfg(windows)]
fn command_for(path: &Path, args: &[String]) -> std::io::Result<tokio::process::Command> {
    if is_batch(path) {
        let line = cmd_line(&path.to_string_lossy(), args)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let comspec = std::env::var_os("ComSpec")
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".into());
        let mut c = tokio::process::Command::new(comspec);
        c.raw_arg(line);
        return Ok(c);
    }
    let mut c = tokio::process::Command::new(path);
    c.args(args);
    Ok(c)
}

#[cfg(not(windows))]
fn command_for(path: &Path, args: &[String]) -> std::io::Result<tokio::process::Command> {
    let mut c = tokio::process::Command::new(path);
    c.args(args);
    Ok(c)
}

/// PATH for the agent: its own folder first (an adapter's `#!/usr/bin/env node` finds the
/// Node next to it), then the app's PATH, then the folders [`find`] searches.
fn child_path(program: &Path) -> OsString {
    let mut dirs: Vec<PathBuf> = program
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    dirs.extend(env_path());
    #[cfg(unix)]
    dirs.extend(login_shell_path().iter().cloned());
    dirs.extend(well_known_dirs());
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// Spawn on a thread that lives as long as the app. On Linux the agent's parent-death signal
/// fires when the thread that started it ends, so it must not be a short-lived (blocking
/// pool) thread.
#[cfg(target_os = "linux")]
fn spawn_command(mut cmd: tokio::process::Command) -> std::io::Result<tokio::process::Child> {
    use std::sync::mpsc;
    use std::sync::{Mutex, OnceLock};
    type Job = (
        tokio::process::Command,
        tokio::runtime::Handle,
        mpsc::Sender<std::io::Result<tokio::process::Child>>,
    );
    static SPAWNER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        return cmd.spawn();
    };
    let spawner = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("wwta-agent-spawner".into())
            .spawn(move || {
                for (mut cmd, rt, reply) in rx {
                    let _guard = rt.enter();
                    let _ = reply.send(cmd.spawn());
                }
            })
            .expect("spawn the agent spawner thread");
        Mutex::new(tx)
    });
    let (reply, result) = mpsc::channel();
    let sent = spawner
        .lock()
        .map_err(|_| std::io::Error::other("agent spawner poisoned"))?
        .send((cmd, rt, reply));
    if sent.is_err() {
        return Err(std::io::Error::other("agent spawner stopped"));
    }
    result
        .recv()
        .map_err(|_| std::io::Error::other("agent spawner stopped"))?
}

#[cfg(not(target_os = "linux"))]
fn spawn_command(mut cmd: tokio::process::Command) -> std::io::Result<tokio::process::Child> {
    cmd.spawn()
}

impl ProcessTree {
    /// Kill everything now (Unix: SIGTERM to the group, SIGKILL 2 s later).
    pub fn kill(&mut self) {
        self.guard.kill();
        let _ = self.child.start_kill();
    }

    /// Give the agent `grace` to exit by itself (close its stdin first), then stop what is
    /// left: Unix SIGTERM to the group and SIGKILL after another `grace`; Windows ends the
    /// job. Takes at most 2 × `grace` + 0.2 s; if the future is dropped earlier, the drop
    /// still kills the tree.
    pub async fn shutdown(mut self, grace: Duration) {
        let _ = tokio::time::timeout(grace, self.child.wait()).await;
        // The guard keeps the group until the end: if this future is dropped while it waits,
        // dropping the guard still sends SIGTERM and then SIGKILL.
        #[cfg(unix)]
        if let Some(pgid) = self.guard.pgid {
            if group_alive(pgid) {
                kill_group(pgid, SIGTERM);
                let until = tokio::time::Instant::now() + grace;
                while group_alive(pgid) && tokio::time::Instant::now() < until {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                if group_alive(pgid) {
                    kill_group(pgid, SIGKILL);
                }
            }
            self.guard.pgid = None;
        }
        self.kill();
        let _ = tokio::time::timeout(Duration::from_millis(200), self.child.wait()).await;
    }

    /// The child alone; the tree guard is kept until the app exits.
    fn leak(self) -> tokio::process::Child {
        std::mem::forget(self.guard);
        self.child
    }
}

impl TreeGuard {
    fn kill(&mut self) {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.terminate();
        }
        #[cfg(unix)]
        if let Some(pgid) = self.pgid.take() {
            kill_group(pgid, SIGTERM);
            let _ = std::thread::Builder::new()
                .name("wwta-agent-reaper".into())
                .spawn(move || {
                    std::thread::sleep(Duration::from_secs(2));
                    if group_alive(pgid) {
                        kill_group(pgid, SIGKILL);
                    }
                });
        }
    }
}

impl Drop for TreeGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(unix)]
const SIGTERM: i32 = 15;
#[cfg(unix)]
const SIGKILL: i32 = 9;

#[cfg(unix)]
fn kill_group(pgid: i32, sig: i32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    if pgid > 1 {
        // SAFETY: plain system call; a negative pid addresses the process group.
        unsafe {
            kill(-pgid, sig);
        }
    }
}

#[cfg(unix)]
fn group_alive(pgid: i32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SAFETY: signal 0 only checks that the group exists.
    pgid > 1 && unsafe { kill(-pgid, 0) } == 0
}

#[cfg(windows)]
mod job {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// A job object that kills its processes when its last handle closes.
    pub struct Job(HANDLE);

    // SAFETY: a job handle can be used and closed from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new() -> std::io::Result<Self> {
            // SAFETY: plain Win32 calls on a handle we own; `info` outlives the call.
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                let job = Job(h);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub fn assign(&self, process: std::os::windows::io::RawHandle) -> std::io::Result<()> {
            // SAFETY: both handles are valid for the duration of the call.
            if unsafe { AssignProcessToJobObject(self.0, process as HANDLE) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }

        /// End every process in the job, then close it.
        pub fn terminate(self) {
            // SAFETY: valid handle; closing happens in Drop.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: we own the handle; with KILL_ON_JOB_CLOSE this also ends the processes.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_programs_on_a_given_path() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let make = |dir: &Path, name: &str, exec: bool| {
            let p = dir.join(name);
            std::fs::write(&p, "#!/bin/sh\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if exec { 0o755 } else { 0o644 };
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            let _ = exec;
            p
        };
        let dirs = vec![a.path().to_path_buf(), b.path().to_path_buf()];
        assert_eq!(find_in("agent", &dirs, &[]), None);
        let in_b = make(b.path(), "agent", true);
        assert_eq!(find_in("agent", &dirs, &[]), Some(in_b.clone()));
        // the first folder wins
        let in_a = make(a.path(), "agent", true);
        assert_eq!(find_in("agent", &dirs, &[]), Some(in_a));
        #[cfg(unix)]
        {
            // not executable: skipped
            make(a.path(), "other", false);
            let in_b = make(b.path(), "other", true);
            assert_eq!(find_in("other", &dirs, &[]), Some(in_b));
        }
    }

    #[cfg(unix)]
    #[test]
    fn login_path_survives_a_profile_that_leaves_a_process_on_stdout() {
        let d = tempfile::tempdir().unwrap();
        // a "shell" whose profile starts a background process that keeps stdout open
        let shell = d.path().join("fake-shell");
        // Written by a process of its own: while this one has the file open for writing, a
        // process another test starts can inherit it, and running the script then fails with
        // "Text file busy".
        let written = std::process::Command::new("sh")
            .args(["-c", "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\""])
            .arg(&shell)
            .arg("#!/bin/sh\nsleep 5 &\nprintf '\\n__WWTA_PATH__/opt/a:/opt/b'\n")
            .status()
            .unwrap();
        assert!(written.success());
        let t = std::time::Instant::now();
        let path = read_login_path(&shell).unwrap();
        // returns long before the background `sleep` (which ends by itself) closes the pipe
        assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
        assert_eq!(path, [PathBuf::from("/opt/a"), PathBuf::from("/opt/b")]);
    }

    #[test]
    fn windows_style_extensions() {
        // Run on every OS: the lookup only checks that the files exist.
        let d = tempfile::tempdir().unwrap();
        let dirs = vec![d.path().to_path_buf()];
        let exts = windows_exts(Some(".COM;.EXE;.BAT;.CMD;.VBS;.JS"));
        assert_eq!(exts, [".exe", ".com", ".bat", ".cmd"]);
        // npm writes an extensionless shell script, a .cmd and a .ps1
        for f in [
            "claude-agent-acp",
            "claude-agent-acp.cmd",
            "claude-agent-acp.ps1",
        ] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        #[cfg(unix)]
        for f in [
            "claude-agent-acp",
            "claude-agent-acp.cmd",
            "claude-agent-acp.ps1",
        ] {
            use std::os::unix::fs::PermissionsExt;
            let p = d.path().join(f);
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let found = find_in("claude-agent-acp", &dirs, &exts).unwrap();
        assert!(found.ends_with("claude-agent-acp.cmd"));
        // .exe beats .cmd in the same folder
        let exe = d.path().join("claude-agent-acp.exe");
        std::fs::write(&exe, "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(find_in("claude-agent-acp", &dirs, &exts), Some(exe));
        // a name with its extension is taken as is
        let cmd = find_in("claude-agent-acp.CMD", &dirs, &exts);
        assert!(cmd.is_none() || cmd.unwrap().ends_with("claude-agent-acp.CMD"));
        assert_eq!(windows_exts(None), [".exe", ".com", ".bat", ".cmd"]);
        assert_eq!(windows_exts(Some(".VBS")), [".exe", ".cmd", ".bat", ".com"]);
    }

    #[test]
    fn parses_npm_shims() {
        // npm ≥ 7 (cmd-shim)
        let npm = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\n\
                   SETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  \
                   SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  \
                   SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || \
                   title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@agentclientprotocol\\claude-agent-acp\\dist\\index.js\" %*\r\n";
        assert_eq!(
            parse_npm_shim(npm).as_deref(),
            Some(r"node_modules\@agentclientprotocol\claude-agent-acp\dist\index.js")
        );
        // older npm
        let old = "@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\node_modules\\codex-acp\\bin\\cli.mjs\" %*\r\n) ELSE (\r\n  @SETLOCAL\r\n  @SET PATHEXT=%PATHEXT:;.JS;=;%\r\n  node  \"%~dp0\\node_modules\\codex-acp\\bin\\cli.mjs\" %*\r\n)";
        assert_eq!(
            parse_npm_shim(old).as_deref(),
            Some(r"node_modules\codex-acp\bin\cli.mjs")
        );
        // pnpm
        let pnpm = "@SETLOCAL\r\n@IF NOT DEFINED NODE_PATH (\r\n  @SET \"NODE_PATH=%~dp0\\..\\.pnpm\\node_modules\"\r\n)\r\n@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\..\\@google\\gemini-cli\\dist\\index.js\" %*\r\n) ELSE (\r\n  @SET PATHEXT=%PATHEXT:;.JS;=;%\r\n  node  \"%~dp0\\..\\@google\\gemini-cli\\dist\\index.js\" %*\r\n)\r\n";
        assert_eq!(
            parse_npm_shim(pnpm).as_deref(),
            Some(r"..\@google\gemini-cli\dist\index.js")
        );
        // npx.cmd from the Node installer names its script through a variable
        let npx = ":: Created by npm, please don't edit manually.\r\n@ECHO OFF\r\nSETLOCAL\r\n\
                   SET \"NODE_EXE=%~dp0\\node.exe\"\r\nIF NOT EXIST \"%NODE_EXE%\" (\r\n  SET \"NODE_EXE=node\"\r\n)\r\n\
                   SET \"NPM_PREFIX_JS=%~dp0\\node_modules\\npm\\bin\\npm-prefix.js\"\r\n\
                   SET \"NPX_CLI_JS=%~dp0\\node_modules\\npm\\bin\\npx-cli.js\"\r\n\
                   FOR /F \"delims=\" %%F IN ('CALL \"%NODE_EXE%\" \"%NPM_PREFIX_JS%\"') DO (\r\n  \
                   SET \"NPM_PREFIX_NPX_CLI_JS=%%F\\node_modules\\npm\\bin\\npx-cli.js\"\r\n)\r\n\
                   IF EXIST \"%NPM_PREFIX_NPX_CLI_JS%\" (\r\n  SET \"NPX_CLI_JS=%NPM_PREFIX_NPX_CLI_JS%\"\r\n)\r\n\r\n\
                   \"%NODE_EXE%\" \"%NPX_CLI_JS%\" %*\r\n";
        assert_eq!(
            parse_npm_shim(npx).as_deref(),
            Some(r"node_modules\npm\bin\npx-cli.js")
        );
        // not a Node shim
        assert_eq!(
            parse_npm_shim("@echo off\r\n\"C:\\x\\agent.exe\" %*\r\n"),
            None
        );
        assert_eq!(parse_npm_shim("@echo off\r\nnode --version\r\n"), None);
    }

    #[test]
    fn cmd_arguments_allow_list() {
        for ok in [
            "acp",
            "--acp",
            "-y",
            "@agentclientprotocol/claude-agent-acp",
            "C:\\x\\y.js",
            "a=b,c:d+e",
        ] {
            assert!(cmd_safe(ok), "{ok}");
        }
        for bad in [
            "", "a b", "a&b", "\"x\"", "%PATH%", "a|b", "a^b", "(x)", "<x>", "!x!",
        ] {
            assert!(!cmd_safe(bad), "{bad}");
        }
        assert_eq!(
            cmd_line(
                r"C:\Program Files\x\fake.cmd",
                &["--acp".into(), "-y".into()]
            )
            .unwrap(),
            r#"/d /s /c ""C:\Program Files\x\fake.cmd" --acp -y""#
        );
        assert_eq!(
            cmd_line(r"C:\x\fake.cmd", &[]).unwrap(),
            r#"/d /s /c ""C:\x\fake.cmd"""#
        );
        assert!(cmd_line(r"C:\x\fake.cmd", &["a b".into()]).is_err());
        assert!(cmd_line(r"C:\100%\fake.cmd", &[]).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_the_tree_kills_the_whole_group() {
        let sh = Resolved {
            path: "/bin/sh".into(),
            prefix_args: vec!["-c".into()],
        };
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        // a grandchild that would outlive the shell
        let script = format!("sleep 60 & echo $! > {}; wait", pidfile.display());
        let tree = spawn_tree(&sh, &[script], &[], dir.path()).unwrap();
        let mut grandchild = None;
        for _ in 0..100 {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
            {
                grandchild = Some(pid);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let grandchild = grandchild.expect("grandchild started");
        let alive = |pid: i32| {
            extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            // SAFETY: signal 0 only checks that the process exists.
            unsafe { kill(pid, 0) == 0 }
        };
        assert!(alive(grandchild));
        drop(tree);
        let mut gone = false;
        for _ in 0..150 {
            // zombies of an exited grandchild are reaped by init; check /proc state too
            let zombie = std::fs::read_to_string(format!("/proc/{grandchild}/stat"))
                .map(|s| s.contains(") Z "))
                .unwrap_or(false);
            if !alive(grandchild) || zombie {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(gone, "grandchild survived");
    }

    #[cfg(unix)]
    fn alive(pid: i32) -> bool {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let zombie = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| s.contains(") Z "))
            .unwrap_or(false);
        // SAFETY: signal 0 only checks that the process exists.
        !zombie && unsafe { kill(pid, 0) == 0 }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_ends_a_tree_that_ignores_sigterm() {
        let sh = Resolved {
            path: "/bin/sh".into(),
            prefix_args: vec!["-c".into()],
        };
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        let script = format!(
            "trap '' TERM; sleep 60 & echo $! > {}; wait",
            pidfile.display()
        );
        let tree = spawn_tree(&sh, &[script], &[], dir.path()).unwrap();
        let mut pid = None;
        for _ in 0..100 {
            pid = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok());
            if pid.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = pid.expect("grandchild started");
        let started = std::time::Instant::now();
        tree.shutdown(Duration::from_secs(1)).await;
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        for _ in 0..50 {
            if !alive(pid) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("grandchild survived the shutdown");
    }
}
