//! Read-only libproc correlation. Never connect to an agent control socket.
use super::{
    comm_from_bsdinfo, descriptors, paths, process_argv, process_bsdinfo, process_start_token,
    record_files, CodexProcess,
};
use crate::platform::CodexService;
use std::{
    ffi::CString,
    os::unix::ffi::OsStrExt,
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, UNIX_EPOCH},
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Link(u64, u64);

// Darwin <sys/proc_info.h>, socket_fdinfo, both macOS 64-bit ABIs.
// Use byte offsets so no C unions or raw kernel addresses are dereferenced.
// The two opaque socket handles are meaningful only for this observation.
fn links(pid: u32, path: &Path, client: bool) -> Option<Vec<Link>> {
    const SOCKET_INFO: i32 = 3;
    const UNIX_KIND: i32 = 3;
    let mut links = Vec::new();
    for entry in descriptors(pid)? {
        if entry.proc_fdtype != libc::PROX_FDTYPE_SOCKET as u32 {
            continue;
        }
        let mut bytes = [0u8; 792];
        // SAFETY: the kernel copies at most the supplied buffer length.
        let n = unsafe {
            libc::proc_pidfdinfo(
                pid as i32,
                entry.proc_fd,
                SOCKET_INFO,
                bytes.as_mut_ptr().cast(),
                bytes.len() as i32,
            )
        };
        if n != bytes.len() as i32 {
            return None;
        }
        let word =
            |pos| i32::from_ne_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        if word(256) != UNIX_KIND || word(176) != libc::SOCK_STREAM || word(184) != libc::AF_UNIX {
            continue;
        }
        let start = if client { 537 } else { 282 }; // unsi_caddr vs unsi_addr sun_path
        let address = bytes[start..start + 104].split(|x| *x == 0).next()?;
        // Codex's control socket can redirect the TUI to a per-user
        // data socket. Its name is only a filter; require the reverse
        // kernel handle pair on the same-account app-server below.
        let address = Path::new(std::ffi::OsStr::from_bytes(address));
        if address != path
            && address.parent()
                != Some(
                    std::path::PathBuf::from(format!(
                        "/private/tmp/codex-daemon-{}",
                        crate::platform::effective_uid()
                    ))
                    .as_path(),
                )
        {
            continue;
        }
        let me = u64::from_ne_bytes(bytes[160..168].try_into().ok()?);
        let peer = u64::from_ne_bytes(bytes[264..272].try_into().ok()?);
        if peer == 0 && !client {
            continue;
        } // listening descriptor
        if me == 0 || peer == 0 || i16::from_ne_bytes([bytes[192], bytes[193]]) & 2 == 0 {
            return None;
        }
        links.push(Link(me, peer));
    }
    Some(links)
}

fn resume_lock(root: &Path, args: &[String]) -> Option<std::path::PathBuf> {
    let [id] = args else { return None };
    (id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        }))
    .then(|| root.join("thread-writer-locks").join(format!("{id}.lock")))
}

fn holders(db: &Path) -> Option<Vec<u32>> {
    unsafe extern "C" {
        fn proc_listpidspath(
            kind: u32,
            uid: u32,
            path: *const libc::c_char,
            flags: u32,
            out: *mut libc::c_void,
            len: i32,
        ) -> i32;
    }
    let db = CString::new(db.as_os_str().as_bytes()).ok()?;
    let mut buf = vec![0u32; 256];
    let size = std::mem::size_of_val(buf.as_slice()) as i32;
    // SAFETY: NUL-terminated path and a writable PID buffer of size bytes.
    // PROC_UID_ONLY restricts discovery to this user's exact state database.
    let n = unsafe {
        proc_listpidspath(
            4,
            libc::geteuid(),
            db.as_ptr(),
            0,
            buf.as_mut_ptr().cast(),
            size,
        )
    };
    if n <= 0 || n >= size || n % 4 != 0 {
        return None;
    }
    buf.truncate(n as usize / 4);
    Some(buf)
}

fn matched(owner: u32, socket: &Path, client: Link) -> Option<(u64, usize)> {
    let info = process_bsdinfo(owner)?;
    if info.pbi_uid != crate::platform::effective_uid() || comm_from_bsdinfo(&info)? != "codex" {
        return None;
    }
    let argv = process_argv(owner)?;
    if argv.get(1)?.as_str() != "app-server"
        || !argv.windows(2).any(|v| v == ["--listen", "unix://"])
    {
        return None;
    }
    let start = super::bsdinfo_start_token(&info);
    let incoming = links(owner, socket, false)?;
    let reverse = Link(client.1, client.0);
    (incoming.iter().filter(|l| **l == reverse).count() == 1).then_some((start, incoming.len()))
}

pub(super) fn resolve(pid: u32, start: u64, e: &mut CodexProcess) -> Option<()> {
    let root = std::env::home_dir()?.join(".codex").canonicalize().ok()?;
    let socket = root.join("app-server-control/app-server-control.sock");
    let outgoing = links(pid, &socket, true)?;
    if outgoing.is_empty() {
        return Some(());
    }
    let [link] = outgoing.as_slice() else {
        return None;
    };
    // Only a lookup hint; always validate PID generation, role and both socket ends.
    static RECENT: AtomicU32 = AtomicU32::new(0);
    let cached = RECENT.load(Ordering::Relaxed);
    let (owner, (stamp, clients)) = if let Some(found) = (cached != 0)
        .then(|| matched(cached, &socket, *link))
        .flatten()
    {
        (cached, found)
    } else {
        // An idle app-server can still own the thread lock and the
        // writable rollout without holding the state index open. A
        // resume argument is only a bounded PID lookup hint, never
        // evidence of which thread is current.
        let find = |path: &Path| {
            holders(path)?
                .into_iter()
                .find_map(|id| matched(id, &socket, *link).map(|v| (id, v)))
        };
        let pair = resume_lock(&root, &e.resume)
            .and_then(|path| find(&path))
            .or_else(|| find(&root.join("state_5.sqlite")))?;
        RECENT.store(pair.0, Ordering::Relaxed);
        pair
    };
    let extra = paths(owner, &mut e.opened)?;
    record_files(e, stamp, extra)?;
    if process_start_token(owner) != Some(stamp)
        || links(pid, &socket, true)? != outgoing
        || matched(owner, &socket, *link) != Some((stamp, clients))
    {
        return None;
    }
    e.service = Some(Box::new(CodexService {
        client: pid,
        owner: (owner, stamp),
        connection: (link.0, link.1),
        clients,
        client_start: UNIX_EPOCH.checked_add(Duration::from_micros(start))?,
    }));
    Some(())
}
