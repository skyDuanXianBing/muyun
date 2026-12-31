//! A non-default SQLite VFS for this source only. mode=ro protects the main
//! database, but SQLite still normally opens the WAL with READWRITE | CREATE.
//! Existence checks alone race the last writer closing its connection.
use rusqlite::{ffi as sql, Connection, OpenFlags};
use std::{
    ffi::{c_char, c_int, CStr},
    fmt::Write,
    path::Path,
    ptr,
    sync::OnceLock,
    time::Duration,
};

type Vfs = sql::sqlite3_vfs;
const NAME: &CStr = c"herdr-codex-readonly-v1";
const UNAVAILABLE: &str = "source_unavailable";

// SAFETY (all callbacks): SQLite passes the registered VFS and its own ABI
// arguments. pAppData is the built-in VFS, valid for the process lifetime.
// Always give the native method *its* VFS, not our wrapper. Native sqlite3_file
// handles/methods retain native locking and SHM protocols without wrapping IO.
unsafe extern "C" fn open(
    vfs: *mut Vfs,
    path: sql::sqlite3_filename,
    file: *mut sql::sqlite3_file,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    (*file).pMethods = ptr::null();
    if flags & (sql::SQLITE_OPEN_MAIN_DB | sql::SQLITE_OPEN_WAL) == 0
        || flags & sql::SQLITE_OPEN_DELETEONCLOSE != 0
    {
        return sql::SQLITE_READONLY;
    }
    let base: *mut Vfs = (*vfs).pAppData.cast();
    let flags = (flags & !(sql::SQLITE_OPEN_READWRITE | sql::SQLITE_OPEN_CREATE))
        | sql::SQLITE_OPEN_READONLY;
    (*base)
        .xOpen
        .map_or(sql::SQLITE_CANTOPEN, |f| f(base, path, file, flags, out))
}
unsafe extern "C" fn deny_delete(_: *mut Vfs, _: *const c_char, _: c_int) -> c_int {
    sql::SQLITE_READONLY
}
macro_rules! forward {
    ($name:ident, $native:ident, $failure:expr, $($arg:ident: $ty:ty),+) => {
        unsafe extern "C" fn $name(vfs: *mut Vfs, $($arg: $ty),+) -> c_int {
            let base: *mut Vfs = (*vfs).pAppData.cast();
            (*base).$native.map_or($failure, |f| f(base, $($arg),+))
        }
    }
}
forward!(access, xAccess, sql::SQLITE_IOERR, p: *const c_char, flags: c_int, out: *mut c_int);
forward!(full_path, xFullPathname, sql::SQLITE_IOERR, p: *const c_char, size: c_int, out: *mut c_char);
forward!(randomness, xRandomness, 0, size: c_int, out: *mut c_char);
forward!(sleep, xSleep, 0, micros: c_int);
forward!(time, xCurrentTime, sql::SQLITE_IOERR, out: *mut f64);
forward!(last_error, xGetLastError, 0, size: c_int, out: *mut c_char);

fn register() -> Result<(), &'static str> {
    static REGISTERED: OnceLock<Result<(), &'static str>> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        // SAFETY: register exactly once, never as the default. SQLite retains
        // the pointer; the tiny descriptor and static name must outlive all DBs.
        unsafe {
            let base = sql::sqlite3_vfs_find(ptr::null());
            if base.is_null()
                || !matches!(CStr::from_ptr((*base).zName).to_bytes(), b"unix" | b"win32")
            {
                return Err(UNAVAILABLE);
            }
            let vfs = Box::new(Vfs {
                iVersion: 1,
                szOsFile: (*base).szOsFile,
                mxPathname: (*base).mxPathname,
                pNext: ptr::null_mut(),
                zName: NAME.as_ptr(),
                pAppData: base.cast(),
                xOpen: Some(open),
                xDelete: Some(deny_delete),
                xAccess: Some(access),
                xFullPathname: Some(full_path),
                xRandomness: Some(randomness),
                xSleep: Some(sleep),
                xCurrentTime: Some(time),
                xGetLastError: Some(last_error),
                xDlOpen: None,
                xDlError: None,
                xDlSym: None,
                xDlClose: None,
                xCurrentTimeInt64: None,
                xSetSystemCall: None,
                xGetSystemCall: None,
                xNextSystemCall: None,
            });
            let p = Box::into_raw(vfs);
            if sql::sqlite3_vfs_register(p, 0) != sql::SQLITE_OK {
                drop(Box::from_raw(p));
                return Err(UNAVAILABLE);
            }
            Ok(())
        }
    })
}

#[derive(PartialEq)]
struct Stamp {
    #[cfg(unix)]
    inode: (u64, u64),
    birth: Option<std::time::SystemTime>,
    modified: std::time::SystemTime,
    size: u64,
}
fn stamp(path: &Path) -> Result<Option<Stamp>, &'static str> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let m = match path.symlink_metadata() {
        Ok(m) if m.is_file() => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(UNAVAILABLE),
    };
    Ok(Some(Stamp {
        #[cfg(unix)]
        inode: (m.dev(), m.ino()),
        birth: m.created().ok(),
        modified: m.modified().map_err(|_| UNAVAILABLE)?,
        size: m.len(),
    }))
}
#[derive(PartialEq)]
enum Files {
    Single(Stamp),
    Wal(Stamp, Stamp),
}
fn files(path: &Path) -> Result<Files, &'static str> {
    let main = stamp(path)?.ok_or(UNAVAILABLE)?;
    match (
        stamp(&super::suffix(path, "-wal"))?,
        stamp(&super::suffix(path, "-shm"))?,
    ) {
        (None, None) if stamp(&super::suffix(path, "-journal"))?.is_none() => {
            Ok(Files::Single(main))
        }
        (Some(wal), Some(_)) => Ok(Files::Wal(main, wal)),
        _ => Err(UNAVAILABLE),
    }
}
/// A checkpointed WAL-mode DB cannot create shared memory under this VFS.
/// Never hide a live writer's frames. Validate the snapshot after closing the
/// query too: either sidecar may have appeared during the immutable read.
pub(super) fn query<T>(
    home: &Path,
    mut read: impl FnMut(&mut Connection) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    use std::io::Read;
    if !home.is_absolute() {
        return Err(UNAVAILABLE);
    }
    let path = home.join("state_5.sqlite");
    let attempt = |read: &mut dyn FnMut(&mut Connection) -> Result<T, &'static str>| {
        let before = files(&path)?;
        let mut immutable = false;
        if let Files::Single(_) = before {
            let mut header = [0; 20];
            std::fs::File::open(&path)
                .and_then(|mut f| f.read_exact(&mut header))
                .map_err(|_| UNAVAILABLE)?;
            immutable = &header[..16] == b"SQLite format 3\0" && header[18..] == [2, 2];
            if files(&path)? != before {
                return Err(UNAVAILABLE);
            }
        }
        let mut db = connect(&path, immutable)?;
        let result = read(&mut db);
        drop(db);
        if files(&path)? != before {
            return Err(UNAVAILABLE);
        }
        result
    };
    for _ in 0..2 {
        match attempt(&mut read) {
            Err(UNAVAILABLE) => std::thread::sleep(Duration::from_millis(12)),
            result => return result,
        }
    }
    attempt(&mut read)
}

fn connect(path: &Path, immutable: bool) -> Result<Connection, &'static str> {
    register()?;
    // Keep SQLite URI options constant, even for a home containing ?, % or #.
    let mut uri = String::from("file:");
    for b in path.to_str().ok_or(UNAVAILABLE)?.bytes() {
        if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) {
            uri.push(char::from(b));
        } else {
            write!(&mut uri, "%{b:02X}").map_err(|_| UNAVAILABLE)?;
        }
    }
    uri.push_str(if immutable {
        "?mode=ro&immutable=1"
    } else {
        "?mode=ro&readonly_shm=1"
    });
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags_and_vfs(uri, flags, NAME).map_err(|_| UNAVAILABLE)?;
    db.busy_timeout(Duration::from_millis(50))
        .map_err(|_| UNAVAILABLE)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")
        .map_err(|_| UNAVAILABLE)?;
    Ok(db)
}
