//! Running processes: which one started this engine or hook, and whether it still runs. A canvas uses
//! it to wait for one Claude session, and to know the files that belong to it.

/// A running process. Its id alone can be used again, also by the first processes of a restarted
/// container, so its start is part of what it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Process {
    pub pid: u32,
    started: u64,
}

/// `<id>-<start>`, which can stand in the name of a file. On Linux where the id counts comes after it,
/// since a container that shares the project's folder has ids of its own.
impl std::fmt::Display for Process {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}{}", self.pid, self.started, system::place())
    }
}

/// What the system tells of a process that has not ended.
struct Seen {
    started: u64,
    /// The name of its program, such as `bash` or `bash.exe`.
    name: String,
    parent: u32,
}

impl Process {
    /// The process that has this id now.
    pub fn find(pid: u32) -> Option<Self> {
        Some(Self { pid, started: system::started(pid)? })
    }

    pub fn is_running(&self) -> bool {
        Self::find(self.pid).as_ref() == Some(self)
    }

    /// Whether the process that wrote itself as `name` has ended. False for one in another container,
    /// where nothing can be known of it from here, and for a name that is no process.
    pub fn has_ended(name: &str) -> bool {
        let mut parts = name.splitn(3, '-');
        let Some(pid) = parts.next().and_then(|pid| pid.parse().ok()) else { return false };
        let Some(Ok(_)) = parts.next().map(str::parse::<u64>) else { return false };
        let is_here = parts.next().is_none_or(|place| system::place() == format!("-{place}"));
        is_here && Self::find(pid).is_none_or(|now| now.to_string() != name)
    }

    /// Whether a process that wrote itself as `name` ran in another container, so that nothing can be known
    /// of it from here. The project folder can outlive the container it was written from.
    pub(crate) fn is_elsewhere(name: &str) -> bool {
        name.splitn(3, '-').nth(2).is_some_and(|place| system::place() != format!("-{place}"))
    }

    /// The Claude process whose hook this one is.
    pub fn of_hook() -> Option<Self> {
        let given = std::env::var("CLAUDE_PID").ok().and_then(|pid| pid.parse().ok());
        given.and_then(Self::find).or_else(Self::claude)
    }

    /// The Claude process that started this one, itself or through a shell. None when it has ended.
    pub fn claude() -> Option<Self> {
        let me = std::process::id();
        let (mut at, mut child) = (system::seen(me)?.parent, Self::find(me)?);
        loop {
            let seen = system::seen(at)?;
            let process = Self { pid: at, started: seen.started };
            // Windows leaves the id of a parent that has ended, and another process can have it by now.
            if process.started > child.started {
                return None;
            }
            // Linux gives a process whose parent has ended to one that looks after such processes.
            if takes_in_others(at, &seen.name) {
                return None;
            }
            if !is_shell(&seen.name) {
                return Some(process);
            }
            (at, child) = (seen.parent, process);
        }
    }

    /// What it was started with, the program first, or nothing when the system does not tell.
    pub fn args(&self) -> Option<Vec<String>> {
        let args = system::args(self.pid)?;
        self.is_running().then_some(args)
    }
}

/// Whether this process got its children from others that ended. Claude itself can be the first
/// process of a container.
fn takes_in_others(pid: u32, name: &str) -> bool {
    name == "systemd" || (cfg!(unix) && pid == 1 && !["claude", "node"].contains(&name))
}

/// Whether this is a program that only starts others.
fn is_shell(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    ["sh", "bash", "dash", "zsh", "ksh", "env", "cmd", "powershell", "pwsh"].contains(&name)
}

#[cfg(unix)]
mod system {
    use super::Seen;

    pub(super) fn started(pid: u32) -> Option<u64> {
        Some(seen(pid)?.started)
    }

    pub(super) fn seen(pid: u32) -> Option<Seen> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name is in brackets, and may hold spaces and brackets of its own.
        let (name, rest) = text.split_once('(')?.1.rsplit_once(')')?;
        // A script has its own name there, and what runs it is a shell all the same.
        let program = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
        let program = program.file_name().unwrap_or_default().to_string_lossy();
        let name = if super::is_shell(&program) { &program } else { name };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if matches!(*fields.first()?, "Z" | "X") {
            return None;
        }
        Some(Seen {
            started: fields.get(19)?.parse().ok()?,
            name: name.into(),
            parent: fields.get(1)?.parse().ok()?,
        })
    }

    /// The namespace that this process's ids count in.
    pub(super) fn place() -> String {
        let link = std::fs::read_link("/proc/self/ns/pid").unwrap_or_default();
        let number =
            link.to_string_lossy().chars().filter(char::is_ascii_digit).collect::<String>();
        format!("-{number}")
    }

    pub(super) fn args(pid: u32) -> Option<Vec<String>> {
        let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let args = line.split(|byte| *byte == 0).filter(|arg| !arg.is_empty());
        Some(args.map(|arg| String::from_utf8_lossy(arg).into_owned()).collect())
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows_sys::Win32::Foundation::{LocalFree, UNICODE_STRING};
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    use super::Seen;

    pub(super) fn started(pid: u32) -> Option<u64> {
        // A process that has ended keeps its start for as long as anyone holds it.
        crate::os::pid_alive(pid).then(|| crate::os::started(pid))?
    }

    pub(super) fn seen(pid: u32) -> Option<Seen> {
        let started = started(pid)?;
        let (name, parent) = crate::os::listed(pid)?;
        Some(Seen { started, name, parent })
    }

    pub(super) fn place() -> &'static str {
        ""
    }

    pub(super) fn args(pid: u32) -> Option<Vec<String>> {
        let process = crate::os::open_process(pid).ok()?;
        // The longest command line has 32,767 characters. The answer begins with a UNICODE_STRING that
        // points to the text behind it, so the space is aligned for one, and there is room for a zero.
        let mut answer = vec![0_u64; (size_of::<UNICODE_STRING>() + 2 * 32_768) / 8 + 1];
        let mut length = 0;
        // SAFETY: the handle is open, the size is that of `answer`, and what Windows writes there is a
        // UNICODE_STRING whose text is in `answer` too.
        let line = unsafe {
            let status = NtQueryInformationProcess(
                process.as_raw_handle(),
                ProcessCommandLineInformation,
                answer.as_mut_ptr().cast(),
                size_of_val(answer.as_slice()) as u32,
                &raw mut length,
            );
            if status != 0 {
                return None;
            }
            let text = &*answer.as_ptr().cast::<UNICODE_STRING>();
            if text.Buffer.is_null() || text.Length == 0 {
                return None;
            }
            let units = std::slice::from_raw_parts(text.Buffer, usize::from(text.Length) / 2);
            units.iter().copied().chain([0]).collect::<Vec<u16>>()
        };
        // SAFETY: the line ends with a zero. The list and its texts are one piece of memory, freed once
        // the texts are copied, and each text ends with a zero.
        unsafe {
            let mut count = 0;
            let list = CommandLineToArgvW(line.as_ptr(), &raw mut count);
            if list.is_null() {
                return None;
            }
            let args = (0..usize::try_from(count).unwrap_or_default()).map(|at| {
                let text = *list.add(at);
                let length = (0..).take_while(|&at| *text.add(at) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
            });
            let args = args.collect();
            LocalFree(list.cast());
            Some(args)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_known_by_its_start_until_it_ends() {
        let me = Process::find(std::process::id()).unwrap();
        assert!(me.is_running());
        assert!(!Process { started: me.started + 1, ..me.clone() }.is_running());
        let name = me.to_string();
        assert!(name.starts_with(&format!("{}-{}", me.pid, me.started)), "{name}");
        assert!(!Process::has_ended(&name) && !Process::has_ended("notes"));
        assert!(Process::has_ended(&name.replacen(&format!("-{}", me.started), "-1", 1)));
        #[cfg(unix)]
        assert!(!Process::has_ended(&format!("{}-1-5", me.pid)), "one in another container");
        assert_eq!(Process::find(u32::MAX - 1), None);

        // It waits for its input to end, as a listening hook waits for a comment.
        let program = std::env::current_exe().unwrap();
        let mut child = std::process::Command::new(program)
            .args(["--ignored", "--exact", "process::tests::waits", "a b", r#"c"d\"#])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let found = Process::find(child.id()).unwrap();
        assert_eq!(system::seen(found.pid).unwrap().parent, me.pid);
        // On Linux it has the arguments of this process until its own program is loaded.
        let args = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            found.args().filter(|args| args.len() == 6)
        });
        assert_eq!(args.unwrap()[4..], ["a b", r#"c"d\"#]);
        drop(child.stdin.take());
        child.wait().unwrap();
        // On Windows `child` still holds the process here.
        assert!(!found.is_running());
        assert_eq!(found.args(), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_script_is_a_shell_too() {
        let script = std::env::temp_dir().join(format!("start-me-{}", std::process::id()));
        // Written by the shell that then becomes it, since a file that is open here cannot be run.
        let mut child = std::process::Command::new("sh")
            .args(["-c", r##"printf '#!/bin/sh\nread line\n' > "$0"; chmod +x "$0"; exec "$0""##])
            .arg(&script)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let own_name = format!("/proc/{}/comm", child.id());
        let is_script = (0..250).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::read_to_string(&own_name).unwrap().starts_with("start-me")
        });
        let name = system::seen(child.id()).unwrap().name;
        drop(child.stdin.take());
        child.wait().unwrap();
        std::fs::remove_file(&script).unwrap();
        assert!(is_script && is_shell(&name), "{name}");
    }

    #[test]
    #[ignore = "the child of the test above"]
    fn waits() {
        std::io::stdin().read_line(&mut String::new()).unwrap();
    }

    #[test]
    fn claude_is_found_behind_shells() {
        for shell in ["sh", "bash.exe", "CMD.EXE", "powershell.exe", "env"] {
            assert!(is_shell(shell), "{shell}");
        }
        for other in ["claude", "claude.exe", "node", "bashful"] {
            assert!(!is_shell(other), "{other}");
        }
        assert!(takes_in_others(500, "systemd") && !takes_in_others(500, "claude"));
        assert!(!takes_in_others(1, "claude"));
        #[cfg(unix)]
        assert!(takes_in_others(1, "init"));
        let claude = Process::claude().unwrap();
        assert!(claude.is_running() && claude.pid != std::process::id());
    }
}
