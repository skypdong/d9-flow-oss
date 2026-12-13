//! Owned process trees: Windows assigns a kill-on-close job as part of process creation.

use std::{
    io::{self, Read},
    path::Path,
};

/**
 * A uniquely owned reader drained on a background thread.
 */
type OutputPipe = Box<dyn Read + Send>;

/**
 * Groups the newly contained process with both output stream owners.
 */
type SpawnedProcess<P> = (P, OutputPipe, OutputPipe);

/**
 * Owns the process tree and its independently drained output streams.
 */
pub(crate) struct Worker {
    inner: platform::Process,
    pub stdout: Option<OutputPipe>,
    pub stderr: Option<OutputPipe>,
}

impl Worker {
    /**
     * Starts only a trusted executable with individually supplied arguments in the owned attempt.
     */
    pub fn spawn(executable: &Path, args: &[String], cwd: &Path) -> io::Result<Self> {
        let (inner, stdout, stderr) = platform::Process::spawn(executable, args, cwd)?;
        Ok(Self {
            inner,
            stdout: Some(stdout),
            stderr: Some(stderr),
        })
    }
    /**
     * Observes completion through the live owned process handle.
     */
    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        self.inner.try_wait()
    }
    /**
     * Terminates descendants as well as the initial process, including after root completion.
     */
    pub fn terminate(&mut self) -> io::Result<()> {
        self.inner.terminate()
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        ffi::OsStr,
        fs::File,
        mem::{size_of, size_of_val},
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{
            HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::SECURITY_ATTRIBUTES,
        System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
    };

    /**
     * The non-inheritable job handle contains all descendants and kills them when ownership ends.
     */
    pub struct Process {
        process: OwnedHandle,
        job: OwnedHandle,
    }
    const CLEANUP_POLLS: usize = 100;
    const CLEANUP_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

    /**
     * Converts one successful Win32 handle allocation into exactly one Rust owner.
     */
    unsafe fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: each successful allocation is passed once and ownership transfers here.
            Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
        }
    }

    /**
     * Creates inherited child pipes and removes inheritance from the server's read endpoint.
     */
    fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
        let mut read = ptr::null_mut();
        let mut write = ptr::null_mut();
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: 1,
        };
        // SAFETY: output pointers and the security structure remain valid for the synchronous calls.
        unsafe {
            if CreatePipe(&mut read, &mut write, &security, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let read = owned(read)?;
            let write = owned(write)?;
            if SetHandleInformation(read.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok((read, write))
        }
    }

    /**
     * Quotes one argument according to Windows CRT parsing, preserving literal quotes and backslashes.
     */
    fn quote(value: &OsStr) -> Vec<u16> {
        let mut result = vec![b'"' as u16];
        let mut slashes = 0;
        for unit in value.encode_wide() {
            if unit == b'\\' as u16 {
                slashes += 1;
                continue;
            }
            if unit == b'"' as u16 {
                result.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
            } else {
                result.extend(std::iter::repeat_n(b'\\' as u16, slashes));
            }
            slashes = 0;
            result.push(unit);
        }
        result.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
        result.push(b'"' as u16);
        result
    }

    /**
     * Uses ordinary Win32 drive/UNC cwd spelling while preserving every original UTF-16 code unit.
     * Only lpCurrentDirectory is normalized; canonical filesystem and argument paths stay unchanged.
     * Guarded integration tests reproduced startup stalls with verbatim cwd and immediate startup
     * with ordinary spelling while keeping the same job, inherited handles, and environment.
     */
    fn current_directory(path: &Path) -> Vec<u16> {
        let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
        const VERBATIM: &[u16] = &[92, 92, 63, 92];
        if units.starts_with(VERBATIM) {
            if units.len() >= 8
                && matches!(units[4], 85 | 117)
                && matches!(units[5], 78 | 110)
                && matches!(units[6], 67 | 99)
                && units[7] == 92
            {
                units.splice(0..8, [92, 92]);
            } else if units.len() >= 7 && units[5] == 58 && units[6] == 92 {
                units.drain(0..4);
            }
        }
        units.push(0);
        units
    }

    /**
     * Deletes the initialized attribute list while retaining its correctly aligned backing memory.
     */
    struct Attributes {
        memory: Vec<usize>,
    }
    impl Drop for Attributes {
        fn drop(&mut self) {
            // SAFETY: the list was successfully initialized and remains allocated until this drop returns.
            unsafe {
                DeleteProcThreadAttributeList(self.memory.as_mut_ptr().cast());
            }
        }
    }

    impl Process {
        /**
         * Creates a job-contained process atomically while limiting inheritance to its three standard pipes.
         */
        pub fn spawn(
            executable: &Path,
            args: &[String],
            cwd: &Path,
        ) -> io::Result<SpawnedProcess<Self>> {
            let mut command = quote(executable.as_os_str());
            let executable: Vec<u16> = executable
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect();
            let cwd = current_directory(cwd);
            for arg in args {
                command.push(b' ' as u16);
                command.extend(quote(OsStr::new(arg)));
            }
            command.push(0);
            let (stdout, stdout_write) = pipe()?;
            let (stderr, stderr_write) = pipe()?;
            let (stdin_read, stdin_write) = pipe()?;
            drop(stdin_write);
            // SAFETY: all pointers target live, initialized storage. The job-list creation attribute
            // assigns containment during CreateProcessW. Every acquired handle has one owner.
            unsafe {
                if SetHandleInformation(
                    stdin_read.as_raw_handle(),
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let job = owned(CreateJobObjectW(ptr::null(), ptr::null()))?;
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of_val(&limits) as u32,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let handles = [
                    stdin_read.as_raw_handle(),
                    stdout_write.as_raw_handle(),
                    stderr_write.as_raw_handle(),
                ];
                let jobs = [job.as_raw_handle()];
                let mut bytes = 0;
                InitializeProcThreadAttributeList(ptr::null_mut(), 2, 0, &mut bytes);
                let mut memory = vec![0usize; bytes.div_ceil(size_of::<usize>())];
                if InitializeProcThreadAttributeList(memory.as_mut_ptr().cast(), 2, 0, &mut bytes)
                    == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let mut attributes = Attributes { memory };
                let attribute_list = attributes.memory.as_mut_ptr().cast();
                if UpdateProcThreadAttribute(
                    attribute_list,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    size_of_val(&handles),
                    ptr::null_mut(),
                    ptr::null(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                // Windows 10+/Server 2016+: the documented job-list attribute assigns the job
                // during process creation, avoiding an assign-after-execution race entirely.
                if UpdateProcThreadAttribute(
                    attribute_list,
                    0,
                    PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                    jobs.as_ptr().cast(),
                    size_of_val(&jobs),
                    ptr::null_mut(),
                    ptr::null(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let mut startup = STARTUPINFOEXW::default();
                startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                startup.StartupInfo.hStdInput = stdin_read.as_raw_handle();
                startup.StartupInfo.hStdOutput = stdout_write.as_raw_handle();
                startup.StartupInfo.hStdError = stderr_write.as_raw_handle();
                startup.lpAttributeList = attribute_list;
                let mut info = PROCESS_INFORMATION::default();
                if CreateProcessW(
                    executable.as_ptr(),
                    command.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    1,
                    CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                    ptr::null(),
                    cwd.as_ptr(),
                    &startup.StartupInfo,
                    &mut info,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let process = owned(info.hProcess)?;
                let _thread = owned(info.hThread)?;
                Ok((
                    Self { process, job },
                    Box::new(File::from(stdout)),
                    Box::new(File::from(stderr)),
                ))
            }
        }
        /**
         * Uses the owned handle rather than a PID and distinguishes waiting from a real exit code.
         */
        pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
            // SAFETY: process remains owned by this value and output points to valid initialized storage.
            unsafe {
                match WaitForSingleObject(self.process.as_raw_handle(), 0) {
                    WAIT_TIMEOUT => Ok(None),
                    WAIT_OBJECT_0 => {
                        let mut code = 0;
                        if GetExitCodeProcess(self.process.as_raw_handle(), &mut code) == 0 {
                            Err(io::Error::last_os_error())
                        } else {
                            Ok(Some(code as i32))
                        }
                    }
                    _ => Err(io::Error::last_os_error()),
                }
            }
        }
        /**
         * Terminates the entire owned job; no unrelated saved PID is ever opened or killed.
         */
        pub fn terminate(&mut self) -> io::Result<()> {
            // SAFETY: the job remains owned throughout termination and accounting queries; each
            // query writes only to a correctly sized live structure. Zero active processes proves
            // every contained descendant has exited before terminal state is published.
            unsafe {
                if TerminateJobObject(self.job.as_raw_handle(), 1) == 0 {
                    return Err(io::Error::last_os_error());
                }
                for _ in 0..CLEANUP_POLLS {
                    let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                    if QueryInformationJobObject(
                        self.job.as_raw_handle(),
                        JobObjectBasicAccountingInformation,
                        (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                        size_of_val(&accounting) as u32,
                        ptr::null_mut(),
                    ) == 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    if accounting.ActiveProcesses == 0
                        && WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_OBJECT_0
                    {
                        return Ok(());
                    }
                    std::thread::sleep(CLEANUP_INTERVAL);
                }
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The owned simulation job did not empty within the cleanup deadline",
                ))
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    use std::process::{Child, Command, Stdio};

    /**
     * Fixture-only Unix process group; production simulation remains unavailable on this platform.
     */
    pub struct Process {
        child: Child,
        group: u32,
    }
    impl Process {
        /**
         * Runs only an explicitly constructed trusted test fixture in its own Unix process group.
         */
        pub fn spawn(
            executable: &Path,
            args: &[String],
            cwd: &Path,
        ) -> io::Result<SpawnedProcess<Self>> {
            #[cfg(unix)]
            use std::os::unix::process::CommandExt;
            let mut command = Command::new(executable);
            command
                .args(args)
                .current_dir(cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(unix)]
            command.process_group(0);
            let mut child = command.spawn()?;
            let stdout = Box::new(
                child
                    .stdout
                    .take()
                    .ok_or_else(|| io::Error::other("Missing stdout pipe"))?,
            );
            let stderr = Box::new(
                child
                    .stderr
                    .take()
                    .ok_or_else(|| io::Error::other("Missing stderr pipe"))?,
            );
            let group = child.id();
            Ok((Self { child, group }, stdout, stderr))
        }
        /**
         * Observes the fixture process while retaining exclusive child ownership.
         */
        pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
            self.child
                .try_wait()
                .map(|status| status.map(|value| value.code().unwrap_or(1)))
        }
        /**
         * Cleans the trusted fixture's complete process group with fixed, non-shell arguments.
         */
        pub fn terminate(&mut self) -> io::Result<()> {
            #[cfg(unix)]
            {
                let status = Command::new("/bin/kill")
                    .args(["-KILL", "--", &format!("-{}", self.group)])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
                if !status.success() && self.child.try_wait()?.is_none() {
                    return Err(io::Error::other(
                        "Fixture process group could not be terminated",
                    ));
                }
            }
            #[cfg(not(unix))]
            self.child.kill()?;
            self.child.wait()?;
            Ok(())
        }
    }
    impl Drop for Process {
        fn drop(&mut self) {
            let _ = self.terminate();
        }
    }
}
