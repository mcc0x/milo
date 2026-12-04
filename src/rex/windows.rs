//! Read-only recognition in Doctor. These observations never authorize a layout operation.

mod installed;

use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const SECURITY_ANONYMOUS: u32 = 0;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleProcessList(pids: *mut u32, count: u32) -> u32;
    fn GetNamedPipeServerProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
    fn GetSystemWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn QueryFullProcessImageNameW(process: *mut c_void, flags: u32, buffer: *mut u16, size: *mut u32) -> i32;
}

use super::{PROBE_WAIT, exact_block, exact_id, probe_output};
use crate::sys;
use installed::Installed;

pub(crate) fn diagnose(project: Result<Option<&Path>, &'static str>) -> String {
    let Ok(project) = project else {
        return "Rex command, server and current block: not checked (worktree unknown)".into();
    };
    let Ok(excluded) = project.map(|p| sys::identity(&crate::fs_ops::open_dir(p)?)).transpose() else {
        return "Rex command, server and current block: not checked (worktree unknown)".into();
    };
    let cli = match Installed::find(excluded) {
        Ok(cli) => cli,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return "Rex command: standard user installation not found\nRex server and current block: not checked"
                .into();
        }
        _ => {
            return "Rex command: installed executable could not be verified\nRex server and current block: not checked"
                .into();
        }
    };
    let server = match inspect(&cli) {
        Ok(block) => {
            format!("Rex server: verified on the local named pipe for this account\nRex current block: {block}")
        }
        Err(note) => format!("Rex server: {note}\nRex current block: not verified"),
    };
    format!("Rex command: verified installed Rex Server CLI\n{server}")
}

fn inspect(cli: &Installed) -> Result<&'static str, &'static str> {
    const UNKNOWN: &str = "local named pipe could not be verified";
    let sid = sys::user_sid().map_err(|_| UNKNOWN)?;
    let pipe = format!(r"\\.\pipe\rex-{sid}");
    let endpoint = format!("npipe:////./pipe/rex-{sid}");
    if std::env::var_os("REX_SERVER")
        .is_some_and(|s| !s.is_empty() && s != "localhost" && s != OsStr::new(&endpoint) && s != OsStr::new(&pipe))
        || std::env::var_os("REX_RUNTIME_DIR").is_some_and(|s| !s.is_empty())
    {
        return Err("not checked (non-default Rex endpoint)");
    }
    let handle = OpenOptions::new()
        .read(true)
        .security_qos_flags(SECURITY_ANONYMOUS)
        .open(&pipe)
        .map_err(|e| if e.kind() == io::ErrorKind::NotFound { "no default local named pipe" } else { UNKNOWN })?;
    if !account_pipe(&sys::file_security(&handle).map_err(|_| UNKNOWN)?, &sid) {
        return Err(UNKNOWN);
    }
    let (_peer, pid) = peer(&handle, &sid, cli).ok_or(UNKNOWN)?;
    let Some(block) = std::env::var_os("REX_BLOCK") else { return Ok("none supplied") };
    let Some(block) = exact_block(&block) else { return Ok("not verified") };
    let args = format!(r#"{{"block":"{block}","pid":{pid},"sid":"{sid}"}}"#);
    let mut cmd = Command::new(&cli.path);
    cmd.env_clear()
        .env("SystemRoot", system_root().ok_or(UNKNOWN)?)
        .current_dir(cli.path.parent().ok_or(UNKNOWN)?)
        .creation_flags(0x0800_0000)
        .args([
            "--autostart=false",
            "--timeout",
            "1s",
            "-S",
            &endpoint,
            "do",
            "-e",
            include_str!("windows/block.lua"),
            "-s",
            block,
            "-b",
            block,
            "--args",
            &args,
        ]);
    let response = probe_output(&mut cmd, PROBE_WAIT);
    let child = response.as_deref().and_then(|r| block_child(r, std::env::var_os("REX_SESSION").as_deref()));
    Ok(if child.is_some_and(console_contains) { "verified in this console" } else { "not verified" })
}

fn block_child(response: &[u8], expected: Option<&OsStr>) -> Option<u32> {
    let (session, pid) = std::str::from_utf8(response).ok()?.trim_end().split_once(' ')?;
    exact_id(OsStr::new(session), "session:")?;
    (expected.is_none_or(|s| s == session)).then(|| pid.parse::<u32>().ok())?.filter(|&p| p != 0)
}

fn account_pipe(descriptor: &str, sid: &str) -> bool {
    descriptor == format!("O:{sid}D:P(A;;FA;;;{sid})") || descriptor == format!("O:{sid}D:P(A;;GA;;;{sid})")
}

fn peer(pipe: &File, sid: &str, cli: &Installed) -> Option<(OwnedHandle, u32)> {
    let mut pid = 0;
    // SAFETY: The pipe instance remains open and the process ID output is writable.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &raw mut pid) } == 0 || pid == 0 {
        return None;
    }
    // SAFETY: Only query access is requested and the result is checked before use.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: OpenProcess returned an owned handle, closed when this value drops.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    if sys::process_sid(raw).ok()? != sid {
        return None;
    }
    let mut path = vec![0; 32768];
    let mut length = u32::try_from(path.len()).ok()?;
    // SAFETY: The query handle is open and the buffer holds length UTF-16 units.
    if unsafe { QueryFullProcessImageNameW(raw, 0, path.as_mut_ptr(), &raw mut length) } == 0 {
        return None;
    }
    let image = OsString::from_wide(path.get(..length as usize)?);
    (image == cli.path.as_os_str()).then_some((process, pid))
}

fn system_root() -> Option<PathBuf> {
    let mut path = [0; 260];
    // SAFETY: The buffer holds 260 UTF-16 units; a larger required size is rejected.
    let len = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), 260) };
    (len > 0 && len < 260).then(|| PathBuf::from(OsString::from_wide(&path[..len as usize])))
}

fn console_contains(pid: u32) -> bool {
    let mut pids = [0; 256];
    // SAFETY: Windows writes at most 256 process IDs; an incomplete snapshot is rejected.
    let len = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), 256) };
    pid != 0 && pids.get(..len as usize).is_some_and(|pids| pids.contains(&pid) && pids.contains(&std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_needs_the_account_as_owner_and_sole_grantee() {
        let sid = "S-1-5-21-1-2-3-1001";
        assert!(account_pipe(&format!("O:{sid}D:P(A;;FA;;;{sid})"), sid));
        for d in [
            format!("O:SYD:P(A;;FA;;;{sid})"),
            format!("O:{sid}D:P(A;;FA;;;WD)"),
            format!("O:{sid}D:P(A;;FA;;;{sid})(A;;GW;;;BU)"),
            format!("O:{sid}D:NO_ACCESS_CONTROL"),
        ] {
            assert!(!account_pipe(&d, sid));
        }
    }

    #[test]
    fn only_one_complete_session_and_live_process_id_can_identify_the_console() {
        let session = "session:01234567-89ab-cdef-0123-456789abcdef";
        let ok = format!("{session} 42\r\n");
        assert_eq!(block_child(ok.as_bytes(), None), Some(42));
        assert_eq!(block_child(ok.as_bytes(), Some(OsStr::new(session))), Some(42));
        assert_eq!(block_child(ok.as_bytes(), Some(OsStr::new("other"))), None);
        for invalid in [
            "label 42".into(),
            format!("{session} 0"),
            format!("{session} 1\n{session} 2"),
            format!("{session} 4294967296"),
        ] {
            assert_eq!(block_child(invalid.as_bytes(), None), None);
        }
    }
}
