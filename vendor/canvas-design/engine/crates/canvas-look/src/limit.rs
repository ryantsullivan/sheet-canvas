//! How much memory a child process may use, and that it never outlives the canvas. canvas-motion has
//! this file too.

use std::process::Child;

/// Called by the child on itself, before it reads the design.
#[cfg(unix)]
pub(crate) fn in_child(memory: Option<u64>) -> std::io::Result<()> {
    use rustix::process::{Resource, Rlimit, Signal};
    // If the canvas goes away, so does this.
    let _ = rustix::process::set_parent_process_death_signal(Some(Signal::KILL));
    // It may be under a lower limit already, and that one cannot be raised.
    let most = rustix::process::getrlimit(Resource::As).maximum;
    let memory = [memory, most].into_iter().flatten().min();
    let limit = Rlimit { current: memory, maximum: memory };
    Ok(rustix::process::setrlimit(Resource::As, limit)?)
}

/// On Windows the canvas sets the limits, with [`on_child`].
#[cfg(windows)]
pub(crate) fn in_child(_memory: Option<u64>) -> std::io::Result<()> {
    Ok(())
}

/// What keeps the limits in place.
#[cfg(unix)]
pub(crate) struct Held;
#[cfg(windows)]
pub(crate) type Held = std::os::windows::io::OwnedHandle;

/// On Linux the child sets its own limits, with [`in_child`].
#[cfg(unix)]
pub(crate) fn on_child(_child: &Child, _memory: u64) -> std::io::Result<Held> {
    Ok(Held)
}

/// Called by the canvas before it hands over the design. The limits hold for as long as the answer is
/// kept, and the child ends with it.
#[cfg(windows)]
pub(crate) fn on_child(child: &Child, memory: u64) -> std::io::Result<Held> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    let done = |worked: i32| match worked {
        0 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    };
    // SAFETY: a new job without a name or special rights. A handle that is not null is ours to close.
    let job = unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(handle)
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.ProcessMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
    // SAFETY: the pointer and the size are those of `limits`, and both handles are open.
    unsafe {
        done(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        done(AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()))?;
    }
    Ok(job)
}
