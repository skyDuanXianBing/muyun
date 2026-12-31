//! Kernel evidence for a specific foreground job, not a machine-wide scan.
use super::{
    bsdinfo_start_token, comm_from_bsdinfo, process_argv, process_bsdinfo, process_group_pids,
    process_start_token,
};
use crate::platform::CodexProcess;
mod service;
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

// sys/proc_info.h: proc_fileinfo and vnode_fdinfowithpath are absent from libc.
#[repr(C)]
struct FileInfo {
    openflags: u32,
    status: u32,
    offset: libc::off_t,
    kind: i32,
    guardflags: u32,
    vnode: libc::vnode_info_path,
}
fn descriptors(pid: u32) -> Option<Vec<libc::proc_fdinfo>> {
    // Probe the actual descriptor count and allow a small concurrent-growth margin.
    let size = size_of::<libc::proc_fdinfo>();
    // SAFETY: null and zero request only the size from libproc.
    let needed = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            std::ptr::null_mut(),
            0,
        )
    };
    if !(1..=1024 * 1024).contains(&needed) {
        return None;
    }
    let mut fds = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        needed as usize / size + 32
    ];
    let bytes = fds.len() * size;
    // SAFETY: buffer holds exactly bytes initialized writable bytes.
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            bytes as i32,
        )
    };
    if n <= 0 || n as usize >= bytes || !(n as usize).is_multiple_of(size) {
        return None;
    }

    fds.truncate(n as usize / size);
    Some(fds)
}

fn paths(pid: u32, out: &mut Vec<PathBuf>) -> Option<Vec<(u64, u64)>> {
    // Keep the normal lock + rollout case allocation-free beyond the
    // existing path list. Use vnode identity, never descriptor numbers.
    let mut pair = [(0, 0); 2];
    let mut extra = Vec::new();
    let base = out.len();
    const VNODE_PATH: i32 = 2;
    for fd in descriptors(pid)? {
        if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
            continue;
        }
        let mut info = std::mem::MaybeUninit::<FileInfo>::zeroed();
        let len = size_of::<FileInfo>() as i32;
        // SAFETY: use only complete successful replies for this exact C structure.
        let n = unsafe {
            libc::proc_pidfdinfo(
                pid as i32,
                fd.proc_fd,
                VNODE_PATH,
                info.as_mut_ptr().cast(),
                len,
            )
        };
        if n != len {
            return None;
        }
        // SAFETY: libproc initialized the path array on the successful call above.
        let info = unsafe { info.assume_init() };
        // proc_fileinfo.fi_openflags uses kernel FREAD/FWRITE, not
        // open(2)'s O_RDONLY/O_WRONLY. Startup scans old rollouts read-only.
        const FWRITE: u32 = 0x0000_0002; // Darwin sys/fcntl.h
        if info.openflags & FWRITE == 0 {
            continue;
        }
        let path = info.vnode.vip_path.as_flattened();
        let end = path.iter().position(|&c| c == 0)?;
        // SAFETY: same storage and lifetime, reinterpret c_char as bytes.
        let bytes = unsafe { std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), end) };
        let path = Path::new(OsStr::from_bytes(bytes));
        if (bytes.ends_with(b".jsonl") && path.file_name()?.as_bytes().starts_with(b"rollout-"))
            || (bytes.ends_with(b".lock")
                && path
                    .parent()
                    .is_some_and(|dir| dir.ends_with("thread-writer-locks")))
        {
            let stat = &info.vnode.vip_vi.vi_stat;
            let identity = (u64::from(stat.vst_dev), stat.vst_ino);
            let index = out.len() - base;
            if index < 2 {
                pair[index] = identity;
            } else {
                if index == 2 {
                    extra.extend(pair);
                }
                extra.push(identity);
            }
            out.push(path.to_path_buf());
        }
    }
    Some(extra)
}

pub(crate) fn codex_process(pid: u32, token: u64) -> Option<CodexProcess> {
    // A short-lived scan FD may close between LISTFDS and VNODEPATHINFO.
    // Discard the entire partial sample; one independent sample can recover.
    // Never substitute a previous target or bypass the process-start fence.
    inspect(pid, token, None).or_else(|| inspect(pid, token, None))
}

// Only a newly launched terminal can ask for the single, non-resume CLI
// owner. The regular resolver still requires a native rollout or ID.
pub(crate) fn first_codex_owner(pid: u32, token: u64) -> Option<(u32, u64)> {
    let mut owner = None;
    inspect(pid, token, Some(&mut owner))?;
    owner
}
fn record_files(evidence: &mut CodexProcess, stamp: u64, extra: Vec<(u64, u64)>) -> Option<()> {
    if !extra.is_empty() {
        let files: std::collections::BTreeMap<_, _> =
            evidence.opened.iter().cloned().zip(extra).collect();
        if files.len() != evidence.opened.len() {
            return None;
        }
        evidence.overlap = Some(Box::new(crate::platform::CodexOverlap {
            process_start: std::time::UNIX_EPOCH
                .checked_add(std::time::Duration::from_micros(stamp))?,
            files,
        }));
    }

    Some(())
}
fn inspect(
    pid: u32,
    token: u64,
    mut fresh: Option<&mut Option<(u32, u64)>>,
) -> Option<CodexProcess> {
    if process_start_token(pid) != Some(token) {
        return None;
    }
    let mut evidence = CodexProcess::default();
    let mut owners = vec![];
    let leader = process_bsdinfo(pid)?;
    if leader.pbi_pgid != pid || leader.e_tpgid != pid {
        return None;
    }
    for child in process_group_pids(pid) {
        let info = process_bsdinfo(child)?;
        if child != pid && info.pbi_ppid != pid {
            continue;
        }
        let name = comm_from_bsdinfo(&info)?;
        if name != "codex" && !name.starts_with("codex-") {
            continue;
        }
        if info.e_tdev != leader.e_tdev || info.pbi_pgid != pid {
            return None;
        }
        let stamp = bsdinfo_start_token(&info);
        let previous = evidence.opened.len();
        let extra = paths(child, &mut evidence.opened)?;
        // A lock in one group member cannot attest another member's FD.
        if previous != 0 && previous != evidence.opened.len() {
            return None;
        }
        record_files(&mut evidence, stamp, extra)?;
        let argv = process_argv(child)?;
        if let Some(slot) = fresh.as_mut() {
            if slot.is_some() || !new_cli(&argv) {
                return None;
            }
            **slot = Some((child, stamp));
        }
        if let Some(exe) = argv.first().and_then(|arg| Path::new(arg).file_name()) {
            if exe.to_string_lossy().starts_with("codex")
                && argv.get(1).is_some_and(|arg| arg == "resume")
            {
                evidence
                    .resume
                    .push(argv.get(2).cloned().unwrap_or_default());
            }
        }
        owners.push((child, stamp));
    }
    if owners.is_empty()
        || owners
            .iter()
            .any(|&(p, t)| process_start_token(p) != Some(t))
        || process_start_token(pid) != Some(token)
    {
        return None;
    }
    if evidence.opened.is_empty() && owners.len() == 1 {
        let (client, start) = owners[0];
        service::resolve(client, start, &mut evidence)?;
        if process_start_token(client) != Some(start) || process_start_token(pid) != Some(token) {
            return None;
        }
    }
    evidence.opened.sort();
    evidence.resume.sort();
    Some(evidence)
}
fn new_cli(argv: &[String]) -> bool {
    let Some((exe, rest)) = argv.split_first() else {
        return false;
    };
    if Path::new(exe).file_name().and_then(OsStr::to_str) != Some("codex") {
        return false;
    }
    // Reject every positional command/prompt, including resume and fork.
    // A login wrapper can supply explicit project config overrides.
    rest.len() <= 24
        && rest.len().is_multiple_of(2)
        && rest.chunks_exact(2).all(|pair| {
            let v = &pair[1];
            !v.starts_with('-')
                && !v.is_empty()
                && match pair[0].as_str() {
                    "-m" | "--model" => true,
                    "-s" | "--sandbox" => matches!(v.as_str(), "read-only" | "workspace-write"),
                    "-a" | "--ask-for-approval" => v == "on-request",
                    "-c" | "--config" => {
                        v.starts_with("model_reasoning_effort=") || v.starts_with("projects=")
                    }
                    _ => false,
                }
        })
}

#[test]
fn first_owner_requires_a_promptless_cli_without_resume_or_fork() {
    for mode in [
        "resume",
        "fork",
        "exec",
        "--dangerously-bypass-approvals-and-sandbox",
    ] {
        assert!(!new_cli(&["codex", mode, "id"].map(String::from)));
    }
    assert!(new_cli(
        &[
            "/usr/bin/codex",
            "-m",
            "example",
            "-s",
            "read-only",
            "-a",
            "on-request"
        ]
        .map(String::from)
    ));
    assert!(!new_cli(&["codex", "--", "some text"].map(String::from)));
}

#[test]
fn rollout_observation_excludes_readers_and_includes_writable_descriptors() {
    let path = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("rollout-ownership-{}.jsonl", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    let writer = opts.create_new(true).write(true).open(&path).unwrap();
    let reader = std::fs::File::open(&path).unwrap();
    let count = || {
        let mut files = Vec::new();
        paths(std::process::id(), &mut files).unwrap();
        files.iter().filter(|p| **p == path).count()
    };
    assert_eq!(count(), 1);
    drop(writer);
    assert_eq!(count(), 0);
    let both = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .open(&path)
        .unwrap();
    assert_eq!(count(), 1);
    drop((both, reader));
    std::fs::remove_file(&path).unwrap();
}
