use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read},
    mem::{size_of, size_of_val, ManuallyDrop},
    num::NonZeroU32,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::SECURITY_ATTRIBUTES,
    System::{
        JobObjects::*,
        Pipes::{CreatePipe, PeekNamedPipe},
        Threading::*,
    },
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
impl Handle {
    fn file(self) -> File {
        let owned = ManuallyDrop::new(self);
        unsafe { File::from_raw_handle(owned.0) }
    }
}
pub struct Running {
    process: Handle,
    job: Option<Handle>,
    isolation: Option<crate::isolation::Lease>,
}
impl Running {
    pub fn stop_checked(&mut self) -> bool {
        let Some(job) = self.job.take() else {
            return self.try_exit().ok().flatten().is_some() && self.clean_isolation();
        };
        unsafe {
            TerminateJobObject(job.0, 1);
        }
        let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let stopped = loop {
            let mut accounting: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION =
                unsafe { std::mem::zeroed() };
            let queried = unsafe {
                QueryInformationJobObject(
                    job.0,
                    JobObjectBasicAccountingInformation,
                    (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of_val(&accounting) as u32,
                    null_mut(),
                )
            } != 0;
            // Job accounting can reach zero just before the root process handle
            // becomes signaled. Require both observations within this deadline.
            if queried
                && accounting.ActiveProcesses == 0
                && unsafe { WaitForSingleObject(self.process.0, 0) } == WAIT_OBJECT_0
            {
                break true;
            }
            if std::time::Instant::now() >= end {
                break false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        drop(job); // Kill-on-close remains in force even if accounting failed.
        let cleanup = self.clean_isolation();
        stopped && self.try_exit().ok().flatten().is_some() && cleanup
    }
    fn clean_isolation(&mut self) -> bool {
        self.isolation
            .take()
            .is_none_or(|mut lease| lease.close().is_ok())
    }
    pub fn try_exit(&mut self) -> io::Result<Option<i32>> {
        unsafe {
            match WaitForSingleObject(self.process.0, 0) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    if GetExitCodeProcess(self.process.0, &mut code) == 0 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(Some(code as i32))
                    }
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
    pub fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            unsafe {
                TerminateJobObject(job.0, 1);
            };
            drop(job);
            unsafe {
                WaitForSingleObject(self.process.0, 200);
            };
        }
        self.clean_isolation();
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}
struct Attributes {
    storage: Vec<usize>,
    security: Option<Box<windows_sys::Win32::Security::SECURITY_CAPABILITIES>>,
    policy: Option<Box<u32>>,
}
impl Attributes {
    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
    }
    fn new(
        handles: &[HANDLE],
        isolation: Option<&mut crate::isolation::Lease>,
    ) -> Result<Self, String> {
        let count = if isolation.is_some() { 3 } else { 1 };
        let mut size = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
        };
        if size == 0 {
            return Err("Command handle isolation is unavailable.".into());
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let pointer = storage.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if unsafe { InitializeProcThreadAttributeList(pointer, count, 0, &mut size) } == 0 {
            return Err("Command handle isolation is unavailable.".into());
        }
        let mut list = Self {
            storage,
            security: None,
            policy: None,
        };
        if unsafe {
            UpdateProcThreadAttribute(
                list.pointer(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err("Command handle isolation is unavailable.".into());
        }
        if let Some(isolation) = isolation {
            list.security = Some(Box::new(isolation.security()));
            list.policy = Some(Box::new(1)); // ALL_APPLICATION_PACKAGES_OPT_OUT.
            let security = list.security.as_deref().unwrap()
                as *const windows_sys::Win32::Security::SECURITY_CAPABILITIES;
            let policy = list.policy.as_deref().unwrap() as *const u32;
            if unsafe {UpdateProcThreadAttribute(list.pointer(),0,PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,security.cast(),size_of::<windows_sys::Win32::Security::SECURITY_CAPABILITIES>(),null_mut(),null())}==0
                // WinBase.h: ProcThreadAttributeAllApplicationPackagesPolicy.
                || unsafe {UpdateProcThreadAttribute(list.pointer(),0,0x2000f,policy.cast(),size_of::<u32>(),null_mut(),null())}==0
            {
                return Err("LPAC process attributes are unavailable. Nothing was launched; no native fallback was used.".into());
            }
        }
        Ok(list)
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.pointer());
        }
    }
}
fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}
pub(super) fn child_path(root: &Path) -> OsString {
    let units: Vec<_> = root.as_os_str().encode_wide().collect();
    match root.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(_) => OsString::from_wide(&units[4..]),
            Prefix::VerbatimUNC(_, _) => {
                let mut ordinary = vec![b'\\' as u16, b'\\' as u16];
                ordinary.extend_from_slice(&units[8..]);
                OsString::from_wide(&ordinary)
            }
            _ => root.as_os_str().to_owned(),
        },
        _ => root.as_os_str().to_owned(),
    }
}
// Windows CRT argument quoting: every argument remains one literal value.
fn quote(value: &str) -> String {
    let mut result = String::from("\"");
    let mut slashes = 0;
    for character in value.chars() {
        if character == '\\' {
            slashes += 1;
            continue;
        }
        if character == '"' {
            result.push_str(&"\\".repeat(slashes * 2 + 1));
        } else {
            result.push_str(&"\\".repeat(slashes));
        }
        slashes = 0;
        result.push(character);
    }
    result.push_str(&"\\".repeat(slashes * 2));
    result.push('"');
    result
}
fn command_line(executable: &Path, args: &[String]) -> String {
    let executable = child_path(executable);
    let mut command = quote(&executable.to_string_lossy());
    let cmd = Path::new(&executable)
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe"));
    if cmd {
        if let Some(index) = args
            .iter()
            .position(|a| a.eq_ignore_ascii_case("/c") || a.eq_ignore_ascii_case("/k"))
        {
            for arg in &args[..=index] {
                command.push(' ');
                command.push_str(arg);
            }
            // CMD parses its remaining command string itself, not with CRT
            // backslash escaping. Preserve the explicitly supplied script.
            let tail = &args[index + 1..];
            let script = if tail.len() == 1 {
                tail[0].clone()
            } else {
                tail.iter()
                    .map(|s| {
                        if s.is_empty() || s.chars().any(char::is_whitespace) {
                            format!("\"{s}\"")
                        } else {
                            s.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            command.push_str(&format!(" \"{script}\""));
            return command;
        }
    }
    for arg in args {
        command.push(' ');
        command.push_str(&quote(arg));
    }
    command
}
fn pipe() -> Result<(Handle, Handle), String> {
    let mut read = null_mut();
    let mut write = null_mut();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    if unsafe { CreatePipe(&mut read, &mut write, &attributes, 4096) } == 0 {
        return Err("Command pipes are unavailable.".into());
    }
    Ok((Handle(read), Handle(write)))
}
pub fn spawn_stdio(
    executable: &Path,
    args: &[String],
    root: &Path,
    env: &[(String, String)],
) -> Result<(Running, File, File, File), String> {
    spawn_stdio_inner(executable, args, root, env, None, None, None)
}
pub fn spawn_capped_stdio(
    executable: &Path,
    args: &[String],
    root: &Path,
    env: &[(String, String)],
    cap: NonZeroU32,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(Running, File, File, File), String> {
    spawn_stdio_inner(executable, args, root, env, None, Some(cancel), Some(cap))
}
pub(crate) fn spawn_isolated(
    lease: crate::isolation::Lease,
    args: &[String],
    env: &[(String, String)],
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(Running, File, File, File), String> {
    let executable = lease.executable();
    let root = lease.workspace();
    spawn_stdio_inner(
        &executable,
        args,
        &root,
        env,
        Some(lease),
        Some(cancel),
        None,
    )
}
fn spawn_stdio_inner(
    executable: &Path,
    args: &[String],
    root: &Path,
    env: &[(String, String)],
    mut isolation: Option<crate::isolation::Lease>,
    cancel: Option<&tokio_util::sync::CancellationToken>,
    cap: Option<NonZeroU32>,
) -> Result<(Running, File, File, File), String> {
    let (stdout, out_write) = pipe()?;
    let (stderr, err_write) = pipe()?;
    let (stdin, in_write) = pipe()?;
    for handle in [&stdout, &stderr, &in_write] {
        if unsafe { SetHandleInformation(handle.0, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err("Command pipes are unavailable.".into());
        }
    }
    let handles = [stdin.0, out_write.0, err_write.0];
    let mut attributes = Attributes::new(&handles, isolation.as_mut())?;
    let job = Handle(unsafe { CreateJobObjectW(null(), null()) });
    if job.0.is_null() {
        return Err("Command process control is unavailable.".into());
    }
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if let Some(cap) = cap {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        limits.BasicLimitInformation.ActiveProcessLimit = cap.get();
    }
    if unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err("Command process control is unavailable.".into());
    }
    // Keep canonical identity for review/stale checks, but use conventional
    // process image spelling: .NET Framework fails initialization for \\?\ images.
    let executable_wide = wide(&child_path(executable));
    // Canonical folder capabilities use verbatim paths. Keep that identity for
    // checks, but give development runtimes a conventional process cwd: Node's
    // relative entrypoint resolution misreads a verbatim drive as "C:".
    let cwd = child_path(root);
    let directory = wide(&cwd);
    let command = command_line(executable, args);
    let mut command = wide(OsStr::new(&command));
    let mut environment = Vec::new();
    for (key, value) in env {
        environment.extend(format!("{key}={value}").encode_utf16());
        environment.push(0);
    }
    environment.push(0);
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = stdin.0;
    startup.StartupInfo.hStdOutput = out_write.0;
    startup.StartupInfo.hStdError = err_write.0;
    startup.lpAttributeList = attributes.pointer();
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe {
        CreateProcessW(
            executable_wide.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            directory.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        )
    } == 0
    {
        return Err("Command could not be started.".into());
    }
    let process = Handle(info.hProcess);
    let thread = Handle(info.hThread);
    if unsafe { AssignProcessToJobObject(job.0, process.0) } == 0 {
        unsafe {
            TerminateProcess(process.0, 1);
            WaitForSingleObject(process.0, 200);
        };
        return Err("Command process control is unavailable. Nothing was run.".into());
    }
    let mut running = Running {
        process,
        job: Some(job),
        isolation,
    };
    // The child is still suspended and already belongs to the kill-on-close
    // job. Cancellation here must revoke grants without running user code.
    if cancel.is_some_and(|c| c.is_cancelled()) {
        running.stop_checked();
        return Err(if cap.is_some() {
            "Process setup stopped. No child was launched."
        } else {
            "Isolation setup stopped. No child was launched."
        }
        .into());
    }
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        running.stop();
        return Err("Command could not be started.".into());
    }
    drop((thread, stdin, out_write, err_write, attributes));
    Ok((running, in_write.file(), stdout.file(), stderr.file()))
}
pub fn read_available(pipe: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut available = 0;
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut available,
            null_mut(),
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
            return Ok(0);
        }
        return Err(error);
    }
    if available == 0 {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let count = buffer.len().min(available as usize);
    pipe.read(&mut buffer[..count])
}
pub(super) fn cancel_input(worker: &std::thread::JoinHandle<()>) {
    // Best effort: the caller still observes actual worker completion. An I/O
    // cancellation request alone is never treated as a completed write/cleanup.
    unsafe {
        windows_sys::Win32::System::IO::CancelSynchronousIo(worker.as_raw_handle());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quotes_empty_spaces_quotes_and_trailing_slashes() {
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote("a\\"), "\"a\\\\\"");
    }
    #[test]
    fn child_cwd_preserves_unicode_spaces_and_unc_without_rewriting_device_paths() {
        for (input, output) in [
            (
                r"\\?\C:\project 世界 with spaces",
                r"C:\project 世界 with spaces",
            ),
            (
                r"\\?\UNC\server\share\project 世界",
                r"\\server\share\project 世界",
            ),
            (r"C:\ordinary folder", r"C:\ordinary folder"),
            (r"\\?\Volume{fixture}\folder", r"\\?\Volume{fixture}\folder"),
        ] {
            assert_eq!(child_path(Path::new(input)), OsStr::new(output));
        }
    }
}
