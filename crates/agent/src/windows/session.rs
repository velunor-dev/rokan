//! The desktop a caller may see: the one session somebody is using with the caller's own account, on the console or
//! over RDP. Sessions that are disconnected do not count. An account with two sessions in use gets none of them, since
//! it is not clear which one is meant.
//!
//! The helper runs without administrator rights. An elevated token has a plain counterpart, or none when UAC is off or
//! for the built-in Administrator. Then a normal user's token is made of it, with medium integrity. If any step of
//! that fails there is no helper, never one with the elevated token.
//!
//! What the session calls allocate is read before it is freed. The buffers of the token calls are locals of the type
//! that belongs to the kind of information asked for, which the caller of `information` names. New processes inherit no
//! handles.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use rokan_collect::desktop::NoPicture;
use rokan_winsec::{Sid, token_sid, wide_path};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::AppLocker::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows_sys::Win32::System::Threading::*;
use windows_sys::core::w;

use super::pipe::owned;
use super::services::text;
use super::wide;

pub(super) struct Session {
    pub id: u32,
    pub logon: i64,
    pub user: String,
    pub token: OwnedHandle,
}

struct Seat {
    active: bool,
    own: bool,
    locked: bool,
}

pub(super) fn find(caller: &Sid) -> Result<Session, NoPicture> {
    let mut seats = Vec::new();
    let mut sessions = Vec::new();
    for (id, active) in sessions_here() {
        let Some((session, locked)) = open(id) else { continue };
        seats.push(Seat {
            active,
            own: token_sid(&session.token).is_ok_and(|user| user == *caller),
            locked,
        });
        sessions.push(session);
    }
    choose(&seats).map(|at| sessions.swap_remove(at))
}

fn choose(seats: &[Seat]) -> Result<usize, NoPicture> {
    let mut own = seats.iter().enumerate().filter(|(_, seat)| seat.active && seat.own);
    match (own.next(), own.next()) {
        (Some((_, seat)), None) if seat.locked => Err(NoPicture::Locked),
        (Some((at, _)), None) => Ok(at),
        (None, _) if !seats.iter().any(|seat| seat.active) => Err(NoPicture::NoUser),
        _ => Err(NoPicture::OtherUser),
    }
}

fn sessions_here() -> Vec<(u32, bool)> {
    let (mut rows, mut count) = (null_mut(), 0);
    unsafe {
        if WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut rows, &mut count) == 0 {
            return Vec::new();
        }
        let found = std::slice::from_raw_parts(rows, count as usize);
        let sessions = found.iter().map(|row| (row.SessionId, row.State == WTSActive)).collect();
        WTSFreeMemory(rows.cast());
        sessions
    }
}

fn open(id: u32) -> Option<(Session, bool)> {
    let mut token = null_mut();
    if unsafe { WTSQueryUserToken(id, &mut token) } == 0 {
        return None;
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let (logon, locked) = query(id, WTSSessionInfoEx, |found| unsafe {
        let level = &(*found.cast::<WTSINFOEXW>()).Data.WTSInfoExLevel1;
        (level.LogonTime, level.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK)
    })?;
    let user = query(id, WTSUserName, |found| unsafe { text(found) })?;
    Some((Session { id, logon, user, token }, locked))
}

fn query<T>(id: u32, what: WTS_INFO_CLASS, read: impl FnOnce(*const u16) -> T) -> Option<T> {
    let (mut found, mut length) = (null_mut(), 0);
    unsafe {
        if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, id, what, &mut found, &mut length) == 0 {
            return None;
        }
        let value = read(found);
        WTSFreeMemory(found.cast());
        Some(value)
    }
}

impl Session {
    pub(super) fn is(&self, other: &Self) -> bool {
        (self.id, self.logon) == (other.id, other.logon)
    }

    pub(super) fn runs(&self, program: &str) -> bool {
        let (mut rows, mut count) = (null_mut(), 0);
        unsafe {
            if WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut rows, &mut count) == 0 {
                return false;
            }
            let found = std::slice::from_raw_parts(rows, count as usize)
                .iter()
                .any(|row| row.SessionId == self.id && text(row.pProcessName).eq_ignore_ascii_case(program));
            WTSFreeMemory(rows.cast());
            found
        }
    }

    pub(super) fn account(&self) -> io::Result<Sid> {
        token_sid(&self.token)
    }

    pub(super) fn start(&self, program: &Path, words: &str) -> io::Result<(OwnedHandle, u32)> {
        let token = plain(&self.token)?;
        let file = wide_path(program)?;
        let mut line = wide(&format!("\"{}\" {words}", program.display()));
        let mut desktop = wide(r"winsta0\default");
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_mut_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let mut environment = null_mut();
        unsafe {
            if CreateEnvironmentBlock(&mut environment, token.as_raw_handle(), 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let started = CreateProcessAsUserW(
                token.as_raw_handle(),
                file.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                environment,
                w!(r"C:\Windows\System32"),
                &startup,
                &mut process,
            );
            let error = io::Error::last_os_error();
            DestroyEnvironmentBlock(environment);
            if started == 0 {
                return Err(error);
            }
            CloseHandle(process.hThread);
            Ok((OwnedHandle::from_raw_handle(process.hProcess), process.dwProcessId))
        }
    }
}

fn plain(token: &OwnedHandle) -> io::Result<OwnedHandle> {
    if information::<TOKEN_ELEVATION>(token, TokenElevation)?.TokenIsElevated == 0 {
        return token.try_clone();
    }
    if information::<TOKEN_ELEVATION_TYPE>(token, TokenElevationType)? != TokenElevationTypeFull {
        return restricted(token);
    }
    let linked = owned(information::<TOKEN_LINKED_TOKEN>(token, TokenLinkedToken)?.LinkedToken)?;
    let mut primary = null_mut();
    if unsafe {
        DuplicateTokenEx(
            linked.as_raw_handle(),
            TOKEN_ALL_ACCESS,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    owned(primary)
}

pub(super) fn restricted(token: &OwnedHandle) -> io::Result<OwnedHandle> {
    let (mut level, mut made) = (null_mut(), null_mut());
    unsafe {
        if SaferCreateLevel(SAFER_SCOPEID_USER, SAFER_LEVELID_NORMALUSER, SAFER_LEVEL_OPEN, &mut level, null()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let computed = SaferComputeTokenFromLevel(level, token.as_raw_handle(), &mut made, 0, null_mut());
        let error = io::Error::last_os_error();
        SaferCloseLevel(level);
        if computed == 0 {
            return Err(error);
        }
    }
    let made = owned(made)?;
    let mut medium = [0u32; SECURITY_MAX_SID_SIZE.div_ceil(4) as usize];
    let mut length = size_of_val(&medium) as u32;
    unsafe {
        if CreateWellKnownSid(WinMediumLabelSid, null_mut(), medium.as_mut_ptr().cast(), &mut length) == 0 {
            return Err(io::Error::last_os_error());
        }
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: medium.as_mut_ptr().cast(),
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        let size = size_of_val(&label) as u32 + length;
        if SetTokenInformation(made.as_raw_handle(), TokenIntegrityLevel, (&raw const label).cast(), size) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(made)
}

fn information<T>(token: &OwnedHandle, kind: TOKEN_INFORMATION_CLASS) -> io::Result<T> {
    let mut value: T = unsafe { std::mem::zeroed() };
    let mut length = 0;
    if unsafe { GetTokenInformation(token.as_raw_handle(), kind, (&raw mut value).cast(), size_of::<T>() as u32, &mut length) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(value)
}

#[cfg(test)]
#[test]
fn sessions_decide_the_reason() {
    let seat = |active, own, locked| Seat { active, own, locked };
    let (used, locked, other) = (|| seat(true, true, false), || seat(true, true, true), || seat(true, false, false));
    let left = || seat(false, true, false);
    for (what, seats, expected) in [
        ("nobody", vec![], Err(NoPicture::NoUser)),
        ("disconnected", vec![left()], Err(NoPicture::NoUser)),
        ("disconnected, somebody else", vec![left(), other()], Err(NoPicture::OtherUser)),
        ("disconnected and in use", vec![left(), used()], Ok(1)),
        ("somebody else", vec![other()], Err(NoPicture::OtherUser)),
        ("locked", vec![locked()], Err(NoPicture::Locked)),
        ("the account twice", vec![used(), used()], Err(NoPicture::OtherUser)),
        ("the account twice, once locked", vec![used(), locked()], Err(NoPicture::OtherUser)),
        ("in use", vec![used()], Ok(0)),
        ("console and RDP of two accounts", vec![other(), used()], Ok(1)),
    ] {
        assert_eq!(choose(&seats), expected, "{what}");
    }
}
