//! Child processes live no longer than Kynex, however it ends (closed, killed,
//! crashed, or replaced by a hot-patch rebuild). Otherwise a `claude` mid-turn
//! keeps working with nobody watching, and a restarted Kynex resumes the same
//! session beside it.
//!
//! - Windows: Kynex puts itself in a job object that kills every process in it
//!   when its last handle closes, which the OS does when Kynex exits. Children
//!   join the job by default; apps Kynex merely opens (VS Code, Explorer, a
//!   terminal window) break away from it with [`detach`].
//! - Linux: each child asks for SIGKILL when Kynex dies ([`dies_with_parent`]).
//! - macOS has no such hook; a child there notices when its stdin closes.

use std::process::{Child, Command};
use std::sync::Mutex;

/// Ties every child process Kynex starts from now on to Kynex's own lifetime
/// (on Windows; elsewhere see [`dies_with_parent`]). Call once, at startup.
pub fn tie_children_to_kynex() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::kill_on_exit()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Makes `cmd`'s process die with Kynex. On Windows the job object already does
/// this; on Linux it asks the kernel for SIGKILL when Kynex's thread that
/// spawned it ends (spawn from a long-lived thread); on macOS it's a no-op.
pub fn dies_with_parent(cmd: &mut Command) -> &mut Command {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: prctl is async-signal-safe and touches no memory of ours.
        unsafe {
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    cmd
}

/// A process and every process it starts, ended together when dropped: for
/// launchers like `npx`, whose real work runs in a process of its own. On Unix
/// they share a process group; on Windows a job object of their own, which
/// also ends the ones whose parents are already gone (a killed `npx`).
pub struct Tree {
    child: Mutex<Child>,
    #[cfg(windows)]
    _job: Option<windows::Job>,
}

impl Tree {
    /// Starts `cmd` as the tree's head, tied to Kynex as [`dies_with_parent`].
    pub fn spawn(cmd: &mut Command) -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let child = dies_with_parent(cmd).spawn()?;
        Ok(Self {
            // Without a job of its own, `taskkill /T` still ends what it can find.
            #[cfg(windows)]
            _job: windows::Job::holding(&child),
            child: Mutex::new(child),
        })
    }

    /// The head process is still running.
    pub fn alive(&self) -> bool {
        self.child.lock().is_ok_and(|mut c| matches!(c.try_wait(), Ok(None)))
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if let Ok(child) = self.child.get_mut() {
            kill_tree(child);
        }
        // Then the job's handle closes, ending whatever is left in it.
    }
}

/// Ends `child` and every process it started, then reaps it. On Unix it heads
/// a process group; on Windows `taskkill /T` follows the parent links.
pub(crate) fn kill_tree(child: &mut Child) {
    // Gone already: its id may belong to someone else by now.
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    let pid = child.id().to_string();
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid, "/T", "/F"]).creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("kill");
        c.args(["-KILL", "--", &format!("-{pid}")]);
        c
    };
    let quiet = cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    if !quiet.is_ok_and(|s| s.success()) {
        let _ = child.kill();
    }
    let _ = child.wait();
}

/// Ends a PTY's child process (and anything it spawned) when dropped or killed.
///
/// On Windows, the child is assigned to a per-terminal job object (`KILL_ON_JOB_CLOSE`) so
/// closing it terminates the whole process tree immediately — preventing `ClosePseudoConsole`
/// from leaving behind CLIs/MCP servers or blocking on buffered output. On Unix, the PTY child
/// heads its own session/process group, which receives `SIGHUP` + `SIGKILL`.
pub struct PtyChild {
    #[cfg(windows)]
    job: Option<windows::Job>,
    pid: Option<u32>,
}

impl PtyChild {
    /// Attaches to a newly spawned Windows PTY child handle before the PTY is moved into its
    /// event loop. Does not take ownership of `raw_handle`.
    ///
    /// # Safety
    /// `raw_handle` must be a valid open Windows process handle for the duration of this call.
    #[cfg(windows)]
    pub unsafe fn from_raw_handle(raw_handle: *mut std::ffi::c_void, pid: Option<u32>) -> Self {
        let job = unsafe { windows::Job::holding_raw(raw_handle) };
        Self { job, pid }
    }

    /// Tracks a newly spawned Unix PTY child (process-group leader) by PID.
    #[cfg(unix)]
    pub fn from_pid(pid: u32) -> Self {
        Self { pid: (pid > 1).then_some(pid) }
    }

    /// The child's OS process ID, while still tracked.
    #[cfg(test)]
    pub(crate) fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Terminates the PTY child process tree immediately. Idempotent.
    /// Pass `already_exited = true` when the child is already known to have exited so a
    /// fallback PID kill never signals a recycled PID.
    pub fn kill(&mut self, already_exited: bool) {
        #[cfg(windows)]
        {
            let had_job = self.job.take().is_some();
            let pid = self.pid.take();
            if !had_job
                && !already_exited
                && let Some(pid) = pid
            {
                windows::terminate_pid(pid);
            }
        }
        #[cfg(unix)]
        {
            let Some(pid) = self.pid.take() else { return };
            if already_exited || pid <= 1 {
                return;
            }
            if let Ok(pgid) = libc::pid_t::try_from(pid) {
                // SAFETY: `pgid > 1`, so `-pgid` targets only the PTY child's process group.
                unsafe {
                    libc::kill(-pgid, libc::SIGHUP);
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (already_exited, self.pid.take());
        }
    }
}

impl Drop for PtyChild {
    fn drop(&mut self) {
        self.kill(false);
    }
}

/// Starts `cmd` as an app of its own that outlives Kynex (an editor, a file
/// manager): out of Kynex's job on Windows, plain `spawn` elsewhere.
pub fn detach(cmd: &mut Command) -> std::io::Result<Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // Breaking away fails if a job Kynex was started in forbids it; then the
        // app stays tied to that job, which is still better than not opening.
        match cmd.creation_flags(CREATE_BREAKAWAY_FROM_JOB).spawn() {
            Ok(child) => Ok(child),
            Err(_) => cmd.creation_flags(0).spawn(),
        }
    }
    #[cfg(not(windows))]
    {
        cmd.spawn()
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_TERMINATE, TerminateProcess};

    pub fn kill_on_exit() -> Result<(), String> {
        let err = |what: &str| format!("Couldn't {what}: {}", std::io::Error::last_os_error());
        // SAFETY: plain Win32 calls on a handle we own. The job handle is never
        // closed: the OS closes it when Kynex exits, which is what kills the job.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(err("create a job object"));
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                return Err(err("set up the job object"));
            }
            if AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
                return Err(err("join the job object"));
            }
        }
        Ok(())
    }

    /// A job that ends its processes when its handle closes, which is when
    /// this drops.
    pub struct Job(isize);

    impl Job {
        /// A job holding `child`, and so whatever it starts from now on: jobs
        /// nest inside Kynex's own. `None` if Windows refuses.
        pub fn holding(child: &std::process::Child) -> Option<Self> {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: `child`'s handle is open while it's borrowed.
            unsafe { Self::holding_raw(child.as_raw_handle()) }
        }

        /// Same as [`Self::holding`] for a raw process handle we don't own.
        ///
        /// # Safety
        /// `handle` must be a valid open Windows process handle for the duration of this call.
        pub unsafe fn holding_raw(handle: *mut std::ffi::c_void) -> Option<Self> {
            // SAFETY: plain Win32 calls; `handle` is valid per caller contract.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let job = Self(job as isize);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    job.0 as _,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                (set != 0 && AssignProcessToJobObject(job.0 as _, handle) != 0).then_some(job)
            }
        }
    }

    pub fn terminate_pid(pid: u32) {
        // SAFETY: plain Win32 calls on a local handle we open and immediately close.
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !handle.is_null() {
                let _ = TerminateProcess(handle, 1);
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is ours and closed once.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Setup succeeds and children still start. That a tied child dies with its
    /// parent and a detached one doesn't was checked by hand, running the test
    /// binary outside cargo: cargo runs tests in its own job, which forbids
    /// breaking away.
    #[test]
    fn children_still_start_once_tied() {
        tie_children_to_kynex().unwrap();
        let (program, args): (&str, &[&str]) =
            if cfg!(windows) { ("cmd", &["/c", "exit", "0"]) } else { ("sh", &["-c", "exit 0"]) };
        let status = dies_with_parent(Command::new(program).args(args)).status().unwrap();
        assert!(status.success());
        let mut opened = detach(Command::new(program).args(args)).unwrap();
        assert!(opened.wait().unwrap().success());
    }

    #[test]
    fn a_tree_dies_with_its_head() {
        // A shell that starts a long sleep of its own, as `npx` starts `node`.
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("cmd", &["/c", "ping -n 30 127.0.0.1 >nul"])
        } else {
            ("sh", &["-c", "sleep 30; true"])
        };
        let tree = Tree::spawn(Command::new(program).args(args)).unwrap();
        assert!(tree.alive());
        let start = std::time::Instant::now();
        drop(tree);
        assert!(start.elapsed().as_secs() < 10);
    }
}
