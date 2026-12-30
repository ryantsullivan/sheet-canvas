//! What differs between Linux and Windows. The rest of the engine asks here, and knows neither.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Create a file that only this person can read. It must not be there yet.
#[cfg(unix)]
pub fn create_private(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Create a file that only this person can read. It must not be there yet. A project can be in a
/// folder that everyone on the machine reads, so the file does not take its rights from there.
#[cfg(windows)]
pub fn create_private(path: &Path) -> std::io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL};

    // One entry, "allow everything to this person", and none from the folder.
    let rights: Vec<u16> =
        format!("D:P(A;;FA;;;{})", this_person()?).encode_utf16().chain([0]).collect();
    let name: Vec<u16> = long_form(path)?.into_iter().chain([0]).collect();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: both texts end with a zero. Windows allocates the descriptor, and it is freed once the
    // file is there. A handle that is valid is ours to close.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rights.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &raw const attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        let problem = std::io::Error::last_os_error();
        LocalFree(descriptor);
        if handle == INVALID_HANDLE_VALUE {
            return Err(problem);
        }
        Ok(File::from_raw_handle(handle))
    }
}

/// The identifier of the person this process runs for, such as `S-1-5-21-…-1001`.
#[cfg(windows)]
fn this_person() -> std::io::Result<String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let failed = std::io::Error::last_os_error;
    // SAFETY: `about` is large enough for the longest identifier and aligned for a TOKEN_USER, which
    // points into it. The text ends with a zero and is freed once it is copied.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return Err(failed());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut about = [0_u64; 32];
        let mut length = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            about.as_mut_ptr().cast(),
            size_of_val(&about) as u32,
            &raw mut length,
        ) == 0
        {
            return Err(failed());
        }
        let user = about.as_ptr().cast::<TOKEN_USER>();
        let mut text = std::ptr::null_mut();
        if ConvertSidToStringSidW((*user).User.Sid, &raw mut text) == 0 {
            return Err(failed());
        }
        let length = (0..).take_while(|&at| *text.add(at) != 0).count();
        let person = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(person)
    }
}

/// Open a file to lock, which only this person can hold up on Linux. There is nothing in it to read.
pub(crate) fn open_lock(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Create a folder, and those above it, that only this person can open.
pub(crate) fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(path)
}

/// Whether this is a file of this person's own that nobody else can read. A link is not.
#[cfg(unix)]
pub(crate) fn is_private_file(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(about) = std::fs::symlink_metadata(path) else { return false };
    let own = std::fs::metadata("/proc/self").map(|me| me.uid());
    about.is_file() && own.is_ok_and(|own| own == about.uid()) && about.mode() & 0o077 == 0
}

/// Whether this is a file. Who can read it follows from the folder, which is in the person's own.
#[cfg(windows)]
pub(crate) fn is_private_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|about| about.is_file())
}

/// What changes when a file is written, even with the same content: which file it is, its size and its modification time.
pub(crate) type Stamp = (u64, u64, i64, i64);

#[cfg(unix)]
pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.ino(), meta.size(), meta.mtime(), meta.mtime_nsec()))
}

#[cfg(windows)]
pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
    };
    // Asking for no rights works on a file that another program keeps to itself, and the flag on folders.
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open, and `about` is there to be written.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut about) } == 0 {
        return None;
    }
    let both = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    let written = about.ftLastWriteTime;
    Some((
        both(about.nFileIndexHigh, about.nFileIndexLow),
        both(about.nFileSizeHigh, about.nFileSizeLow),
        both(written.dwHighDateTime, written.dwLowDateTime).cast_signed(),
        0,
    ))
}

/// Put `from` in the place of `to`, which can be there already.
///
/// Windows refuses this while another program has `to` open, as a virus scanner or an indexer does for
/// a moment after each save. So there it tries again, for a second at most.
pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    for _ in 0..50 {
        const SHARING_VIOLATION: i32 = 32;
        match std::fs::rename(from, to) {
            Err(err)
                if err.kind() == std::io::ErrorKind::PermissionDenied
                    || err.raw_os_error() == Some(SHARING_VIOLATION) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

/// A path of any length for a call to Windows itself, which takes 260 characters in the usual form.
#[cfg(windows)]
fn long_form(path: &Path) -> std::io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().collect();
    let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    if path.starts_with(&wide(r"\\?\")) || path.starts_with(&wide(r"\\.\")) {
        return Ok(path);
    }
    // `\\server\share` is `\\?\UNC\server\share`.
    Ok(match path.strip_prefix(wide(r"\\").as_slice()) {
        Some(share) => [&wide(r"\\?\UNC\"), share].concat(),
        None => [wide(r"\\?\"), path].concat(),
    })
}

/// The person's home folder.
pub fn home() -> Option<PathBuf> {
    // Git Bash on Windows sets HOME too, not always to a path that Windows knows.
    folder_in(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

/// Where a program keeps what it remembers for this person between runs. On Windows only the folder
/// that nobody else can write to.
pub(crate) fn state_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return folder_in("LOCALAPPDATA");
    }
    folder_in("XDG_STATE_HOME").or_else(|| home().map(|home| home.join(".local/state")))
}

fn folder_in(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute())
}

/// The folder of the Claude Code settings that an organization manages for this machine.
pub(crate) fn managed_settings() -> PathBuf {
    if cfg!(windows) {
        return folder_in("ProgramFiles")
            .unwrap_or_else(|| r"C:\Program Files".into())
            .join("ClaudeCode");
    }
    "/etc/claude-code".into()
}

/// Is a process still running?
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Is a process still running?
#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    match open_process(pid) {
        // A process that has ended is there while anyone holds it, but waiting for it is over.
        // SAFETY: the handle is open until `process` goes.
        Ok(process) => unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_TIMEOUT },
        // It is there, but for an administrator or another person.
        Err(err) => err.raw_os_error() == Some(ERROR_ACCESS_DENIED.cast_signed()),
    }
}

#[cfg(windows)]
pub(crate) fn open_process(pid: u32) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: the call takes no pointers. A handle that is not null is ours to close.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        match handle.is_null() {
            true => Err(std::io::Error::last_os_error()),
            false => Ok(OwnedHandle::from_raw_handle(handle)),
        }
    }
}

/// When the process that has this id started, in the system's own count. Windows soon gives the id of
/// a process that ended to another one, and the two tell them apart.
#[cfg(windows)]
pub(crate) fn started(pid: u32) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let process = open_process(pid).ok()?;
    let [mut started, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the handle is open, and the four times are there to be written.
    let known = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &raw mut started,
            &raw mut ended,
            &raw mut kernel,
            &raw mut user,
        )
    };
    let count = u64::from(started.dwHighDateTime) << 32 | u64::from(started.dwLowDateTime);
    (known != 0).then_some(count)
}

/// The process that started another one, or 0 for the first one in a container.
#[cfg(unix)]
pub fn parent_of(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line| line.strip_prefix("PPid:"))?.trim().parse().ok()
}

/// The process that started another one. None when it has ended, since its id can be another's now.
#[cfg(windows)]
pub fn parent_of(pid: u32) -> Option<u32> {
    let (_, parent) = listed(pid)?;
    (started(parent)? <= started(pid)?).then_some(parent)
}

/// The name of a process's program, and the id that its parent has or had.
#[cfg(windows)]
pub(crate) fn listed(pid: u32) -> Option<(String, u32)> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: a handle that is valid is ours to close. `entry` tells its size and is there to be
    // written.
    let entry = unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return None;
        }
        let list = OwnedHandle::from_raw_handle(list);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..PROCESSENTRY32W::default()
        };
        let mut is_there = Process32FirstW(list.as_raw_handle(), &raw mut entry) != 0;
        while is_there && entry.th32ProcessID != pid {
            is_there = Process32NextW(list.as_raw_handle(), &raw mut entry) != 0;
        }
        is_there.then_some(entry)?
    };
    let name = entry.szExeFile;
    let end = name.iter().position(|unit| *unit == 0).unwrap_or(name.len());
    Some((String::from_utf16_lossy(&name[..end]), entry.th32ParentProcessID))
}

/// Linux goes through all its ids before it gives one out again, so there the id is enough.
#[cfg(unix)]
pub(crate) fn started(_pid: u32) -> Option<u64> {
    None
}

/// Is the process that had this id at that start still running? A process that does not tell its start
/// to this person is somebody else's.
pub(crate) fn still_runs(pid: u32, start: Option<u64>) -> bool {
    pid_alive(pid) && (start.is_none() || started(pid) == start)
}

/// Why a file cannot have this name here, though it is a plain path inside the project.
pub fn name_problem(path: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    windows_name_problem(path)
}

/// The same as Windows sees it, on any system.
pub(crate) fn windows_name_problem(path: &str) -> Option<String> {
    path.split('/').filter(|name| !matches!(*name, "" | "." | "..")).find_map(|name| {
        if let Some(bad) = name.chars().find(|c| r#"<>:"|?*"#.contains(*c) || c.is_control()) {
            return Some(format!("Windows allows no `{}` in a file name", bad.escape_default()));
        }
        if name.ends_with(['.', ' ']) {
            return Some("Windows allows no file name that ends with a dot or a space".into());
        }
        let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
        let numbered = port.is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
        (numbered || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()))
            .then(|| format!("Windows keeps the name `{stem}` for itself"))
    })
}

/// The name of the file at `root/path` as it is on disk, when that differs from `path` in upper and
/// lower case only. Windows opens the file by either name, and here they must not become two documents.
/// Of a file that is not there yet, the folders count.
///
/// Opening a document refuses such a name, and one with a [`name_problem`]. A canvas that writes a new
/// document first asks both before it writes, or the file is left behind.
pub fn spelled_otherwise(root: &Path, path: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let given: Vec<&str> = path.split('/').filter(|name| !matches!(*name, "" | ".")).collect();
    let there = |count: &usize| root.join(given[..*count].join("/")).canonicalize().ok();
    let (count, real) = (1..=given.len()).rev().find_map(|n| Some((n, there(&n)?)))?;
    let mut names: Vec<String> = real
        .components()
        .rev()
        .take(count)
        .map(|name| name.as_os_str().to_string_lossy().into_owned())
        .collect();
    names.reverse();
    // Behind a link the names are others altogether.
    let same = names.iter().zip(&given).all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    names.extend(given[count..].iter().map(ToString::to_string));
    (same && names.len() == given.len() && names != given).then(|| names.join("/"))
}

/// The one text for all spellings of a name that lead to the same file.
pub(crate) fn one_spelling(key: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(windows) { key.to_lowercase().into() } else { key.into() }
}

/// How long an engine that the system stops has for its last saves. Windows ends a program five
/// seconds after its window was closed.
pub(crate) const SIGNAL_TIMEOUT: Duration = Duration::from_secs(if cfg!(windows) { 4 } else { 10 });

/// Listen for the signals that ask the process to stop. The future ends when the first one comes.
/// A signal the process was started to ignore (SIGHUP under `nohup`) stays ignored.
#[cfg(unix)]
pub(crate) fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let ignored = ignored_signals();
    let mut signals = Vec::new();
    for kind in [SignalKind::terminate(), SignalKind::interrupt(), SignalKind::hangup()] {
        if ignored & (1 << (kind.as_raw_value() - 1)) == 0 {
            signals.push(signal(kind)?);
        }
    }
    Ok(std::future::poll_fn(move |cx| {
        match signals.iter_mut().any(|s| s.poll_recv(cx).is_ready()) {
            true => std::task::Poll::Ready(()),
            false => std::task::Poll::Pending,
        }
    }))
}

/// The signals this process ignores, one bit each from signal 1 up, as Linux reports them.
#[cfg(unix)]
fn ignored_signals() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let mask = status.lines().find_map(|line| line.strip_prefix("SigIgn:"))?;
            u64::from_str_radix(mask.trim(), 16).ok()
        })
        .unwrap_or(0)
}

/// Listen for what asks a console program to stop: Ctrl+C, Ctrl+Break, its window closing, and
/// the person signing out or the machine shutting down. The future ends when the first one comes.
#[cfg(windows)]
pub(crate) fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
    let (mut c, mut brk, mut close) = (ctrl_c()?, ctrl_break()?, ctrl_close()?);
    let (mut logoff, mut shutdown) = (ctrl_logoff()?, ctrl_shutdown()?);
    Ok(async move {
        tokio::select! {
            _ = c.recv() => {}
            _ = brk.recv() => {}
            _ = close.recv() => {}
            _ = logoff.recv() => {}
            _ = shutdown.recv() => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_alive_until_it_ends() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(u32::MAX - 1));
        let program = std::env::current_exe().unwrap();
        let mut child = std::process::Command::new(program)
            .args(["--list"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // On Windows `child` still holds the process here.
        assert!(!pid_alive(pid));
    }

    #[test]
    fn a_process_with_the_id_of_another_is_told_from_it() {
        let me = std::process::id();
        assert_eq!(started(me).is_some(), cfg!(windows));
        assert!(still_runs(me, None) && still_runs(me, started(me)));
        assert!(!still_runs(me, Some(1)));
    }

    #[test]
    fn a_process_knows_the_one_that_started_it() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "waits_a_little"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert_eq!(parent_of(child.id()), Some(std::process::id()));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(parent_of(u32::MAX - 1), None);
    }

    #[test]
    #[ignore = "it is the child of the test above"]
    fn waits_a_little() {
        std::thread::sleep(Duration::from_secs(5));
    }

    #[test]
    fn names_that_windows_refuses_are_found() {
        for fine in ["plans/2027.deck/slides/a.json", "./a b.note", "console.note", "com10.note"] {
            assert_eq!(windows_name_problem(fine), None, "{fine}");
        }
        for bad in
            ["Q1: plan.note", "a/what?.note", "a./b", "a /b", "nul", "x/Con.note", "lpt1.txt"]
        {
            assert!(windows_name_problem(bad).is_some(), "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_private_file_has_one_reader() {
        use std::io::Write;
        let file = std::env::temp_dir().join(format!("canvas-private-{}", std::process::id()));
        create_private(&file).unwrap().write_all(b"secret").unwrap();
        assert!(create_private(&file).is_err(), "it is there already");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "secret");
        let told = std::process::Command::new("icacls").arg(&file).output().unwrap();
        let told = String::from_utf8_lossy(&told.stdout).into_owned();
        // One entry with all rights, and none that comes from the folder, which would say (I).
        assert_eq!(told.matches(":(").count(), 1, "{told}");
        assert!(told.contains(":(F)"), "{told}");
        std::fs::remove_file(&file).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_private_file_can_have_a_long_path() {
        let long = |path: &str| String::from_utf16(&long_form(Path::new(path)).unwrap()).unwrap();
        assert_eq!(long(r"C:\a\b"), r"\\?\C:\a\b");
        assert_eq!(long(r"\\server\share\a\b"), r"\\?\UNC\server\share\a\b");
        assert_eq!(long(r"\\?\C:\a"), r"\\?\C:\a");
        let deep = std::env::temp_dir().join(format!("canvas-deep-{}", std::process::id()));
        let far = deep.join("a".repeat(150)).join("b".repeat(150));
        std::fs::create_dir_all(&far).unwrap();
        create_private(&far.join("c")).unwrap();
        std::fs::remove_dir_all(&deep).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn another_spelling_of_a_name_is_noticed() {
        let root = std::env::temp_dir().join(format!("canvas-spelling-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Plans")).unwrap();
        std::fs::write(root.join("Plans/Budget.note"), "").unwrap();
        let found = |path| spelled_otherwise(&root, path);
        assert_eq!(found("plans/budget.note").as_deref(), Some("Plans/Budget.note"));
        assert_eq!(found("./Plans/Budget.note"), None);
        assert_eq!(found("Plans/new.note"), None);
        assert_eq!(found("plans/New.note").as_deref(), Some("Plans/New.note"));
        assert_eq!(found("other/new.note"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_is_replaced_once_a_reader_lets_go() {
        let dir = std::env::temp_dir().join(format!("canvas-os-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (new, old) = (dir.join("new"), dir.join("old"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&old, "old").unwrap();
        #[allow(unused_mut)]
        let mut options = OpenOptions::new();
        // As programs do that let nobody move what they read.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
        let reader = options.read(true).open(&old).unwrap();
        let letting_go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(reader);
        });
        let before = stamp(&new);
        replace(&new, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(stamp(&old), before, "moving a file keeps what a stamp is made of");
        letting_go.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
