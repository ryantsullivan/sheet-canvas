//! What the system says of the processes that run: who started one, when, and with what.

pub use system::{args_of, children, parent, stat};

/// Whether a process has not ended.
pub fn is_alive(pid: u32) -> bool {
    stat(pid).is_some()
}

#[cfg(unix)]
mod system {
    pub fn args_of(pid: u32) -> Vec<String> {
        let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let args = line.split(|byte| *byte == 0).filter(|arg| !arg.is_empty());
        args.map(|arg| String::from_utf8_lossy(arg).into_owned()).collect()
    }

    /// The parent and the start time of a process that has not ended.
    pub fn stat(pid: u32) -> Option<(u32, u64)> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name before it is in brackets, and may hold anything.
        let fields: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
        let ended = matches!(*fields.first()?, "Z" | "X");
        (!ended).then_some(())?;
        Some((fields.get(1)?.parse().ok()?, fields.get(19)?.parse().ok()?))
    }

    /// The processes that this one started, each with its start time.
    pub fn children(pid: u32) -> Vec<(u32, u64)> {
        let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        let all = all.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        all.filter_map(|child| {
            let (parent, start) = stat(child)?;
            (parent == pid).then_some((child, start))
        })
        .collect()
    }

    pub fn parent() -> u32 {
        std::os::unix::process::parent_id()
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, PROCESSINFOCLASS, ProcessBasicInformation,
        ProcessCommandLineInformation,
    };
    use windows_sys::Win32::Foundation::{
        FILETIME, INVALID_HANDLE_VALUE, LocalFree, UNICODE_STRING, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    fn open(pid: u32) -> Option<OwnedHandle> {
        // SAFETY: the call takes no pointers. A handle that is not null is ours to close.
        unsafe {
            let handle =
                OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            (!handle.is_null()).then(|| OwnedHandle::from_raw_handle(handle))
        }
    }

    /// Fills `into`, and gives whether that worked.
    fn ask(process: &OwnedHandle, what: PROCESSINFOCLASS, into: &mut [u64]) -> bool {
        let size = u32::try_from(size_of_val(into)).unwrap_or(0);
        // SAFETY: the handle is open, and `into` has room for `size` bytes.
        let status = unsafe {
            NtQueryInformationProcess(
                process.as_raw_handle(),
                what,
                into.as_mut_ptr().cast(),
                size,
                std::ptr::null_mut(),
            )
        };
        status >= 0
    }

    pub fn args_of(pid: u32) -> Vec<String> {
        open(pid).and_then(|process| line_of(&process)).map(|line| split(&line)).unwrap_or_default()
    }

    /// The command line of a process, with a zero at its end.
    fn line_of(process: &OwnedHandle) -> Option<Vec<u16>> {
        // Room for the structure and for the 32,767 characters that a command line can have. The numbers
        // keep the buffer aligned.
        let mut room = vec![0u64; (size_of::<UNICODE_STRING>() + 2 * 32_768).div_ceil(8)];
        ask(process, ProcessCommandLineInformation, &mut room).then_some(())?;
        // SAFETY: the call succeeded, so the buffer starts with this structure, whose text lies in the
        // same buffer behind it.
        let text = unsafe {
            let text = &*room.as_ptr().cast::<UNICODE_STRING>();
            if text.Buffer.is_null() {
                return None;
            }
            std::slice::from_raw_parts(text.Buffer, usize::from(text.Length) / 2)
        };
        Some(text.iter().copied().chain([0]).collect())
    }

    /// The arguments in a command line, as Windows programs read them.
    fn split(line: &[u16]) -> Vec<String> {
        // Of an empty line the call would tell this program's own path.
        if line.first().is_none_or(|first| *first == 0) {
            return Vec::new();
        }
        let mut count = 0;
        // SAFETY: the line ends with a zero. The list has `count` texts that end with one each, and is
        // freed once, after they are copied.
        unsafe {
            let list = CommandLineToArgvW(line.as_ptr(), &raw mut count);
            if list.is_null() {
                return Vec::new();
            }
            let texts = std::slice::from_raw_parts(list, usize::try_from(count).unwrap_or(0));
            let args = texts.iter().map(|text| {
                let length = (0..).take_while(|at| *text.add(*at) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(*text, length))
            });
            let args = args.collect();
            LocalFree(list.cast());
            args
        }
    }

    /// The parent and the start time of a process that has not ended.
    pub fn stat(pid: u32) -> Option<(u32, u64)> {
        let process = open(pid)?;
        // A process that has ended is there while anyone holds it, but waiting for it is over.
        // SAFETY: the handle is open.
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } != WAIT_TIMEOUT {
            return None;
        }
        let mut room = [0u64; size_of::<PROCESS_BASIC_INFORMATION>().div_ceil(8)];
        // SAFETY: the buffer is as large and aligned as the structure, which holds only numbers and
        // pointers that are not followed.
        let about = ask(&process, ProcessBasicInformation, &mut room)
            .then(|| unsafe { room.as_ptr().cast::<PROCESS_BASIC_INFORMATION>().read() })?;
        Some((u32::try_from(about.InheritedFromUniqueProcessId).ok()?, started(&process)?))
    }

    fn started(process: &OwnedHandle) -> Option<u64> {
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: the handle is open, and the four times are there to be written.
        let known = unsafe {
            GetProcessTimes(
                process.as_raw_handle(),
                &raw mut start,
                &raw mut end,
                &raw mut kernel,
                &raw mut user,
            )
        };
        let start = u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime);
        (known != 0).then_some(start)
    }

    /// The processes that this one started, each with its start time.
    pub fn children(pid: u32) -> Vec<(u32, u64)> {
        let mut found = Vec::new();
        // SAFETY: a handle that is valid is ours to close, and the entry says its own size as the calls
        // ask for.
        unsafe {
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if all == INVALID_HANDLE_VALUE {
                return Vec::new();
            }
            let all = OwnedHandle::from_raw_handle(all);
            let mut entry = PROCESSENTRY32W {
                dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap_or(0),
                ..Default::default()
            };
            let mut more = Process32FirstW(all.as_raw_handle(), &raw mut entry);
            while more != 0 {
                if entry.th32ParentProcessID == pid {
                    found.push(entry.th32ProcessID);
                }
                more = Process32NextW(all.as_raw_handle(), &raw mut entry);
            }
        }
        // One of a process before it that had the same id is here too. Start times would not tell them
        // apart, since the clock can be set back.
        found.into_iter().filter_map(|child| Some((child, stat(child)?.1))).collect()
    }

    pub fn parent() -> u32 {
        stat(std::process::id()).map_or(0, |(parent, _)| parent)
    }

    #[test]
    fn a_command_line_is_split_as_programs_read_it() {
        let line = |text: &str| split(&text.encode_utf16().chain([0]).collect::<Vec<_>>());
        assert_eq!(line(r#""C:\A b\x.exe" hook  listen"#), [r"C:\A b\x.exe", "hook", "listen"]);
        assert!(line("").is_empty());
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};

    use super::*;

    /// A program that waits for input, and its arguments.
    fn waiting() -> (Child, &'static [&'static str]) {
        let (program, args): (_, &[&str]) =
            if cfg!(windows) { ("cmd.exe", &["/d", "/k"]) } else { ("cat", &["-u", "-"]) };
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::null());
        (command.spawn().unwrap(), args)
    }

    #[test]
    fn the_arguments_of_a_process_are_known() {
        let (mut child, args) = waiting();
        // On Linux there is no command line for a moment while the program starts.
        let line = (0..500).find_map(|_| {
            let line = args_of(child.id());
            if line.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            (!line.is_empty()).then_some(line)
        });
        assert_eq!(line.unwrap()[1..], *args);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_process_is_known_by_its_parent_until_it_ends() {
        let (mut child, _) = waiting();
        let (me, id) = (std::process::id(), child.id());
        let (parent, start) = stat(id).unwrap();
        assert_eq!(parent, me);
        assert!(stat(me).unwrap().1 <= start);
        assert!(children(me).contains(&(id, start)));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!is_alive(id));
        assert!(!children(me).iter().any(|(child, _)| *child == id));
    }
}
