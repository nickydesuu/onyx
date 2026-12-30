//! HTTPS downloads through Windows itself, which brings the user's proxy and
//! certificates along. Redirects are followed, but never to plain HTTP.

use std::ffi::c_void;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

#[derive(Debug, PartialEq)]
pub enum Error {
    Status(u32),
    TooBig,
    Network,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self, Error> {
        if h.is_null() { Err(Error::Network) } else { Ok(Self(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// `progress` goes from 0 to 1 when the server announces the size.
pub fn get(url: &str, limit: usize, progress: impl Fn(f32)) -> Result<Vec<u8>, Error> {
    let rest = url.strip_prefix("https://").ok_or(Error::Network)?;
    let (host, path) = rest.split_once('/').ok_or(Error::Network)?;
    let net = |_| Error::Network;
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("appcustom-updater"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 20_000).map_err(net)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(format!("/{path}")),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(net)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(net)?;

        let status = number(&request, WINHTTP_QUERY_STATUS_CODE).ok_or(Error::Network)?;
        if status != 200 {
            return Err(Error::Status(status));
        }
        let size = number(&request, WINHTTP_QUERY_CONTENT_LENGTH).map(|n| n as usize);
        if size.is_some_and(|s| s > limit) {
            return Err(Error::TooBig);
        }
        let mut body = Vec::with_capacity(size.unwrap_or(0));
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut got = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr() as *mut c_void, chunk.len() as u32, &mut got).map_err(net)?;
            if got == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..got as usize]);
            if body.len() > limit {
                return Err(Error::TooBig);
            }
            if let Some(s) = size.filter(|s| *s > 0) {
                progress((body.len() as f32 / s as f32).min(1.0));
            }
        }
        // A cut connection must not pass for a complete file.
        if size.is_some_and(|s| s != body.len()) {
            return Err(Error::Network);
        }
        Ok(body)
    }
}

unsafe fn number(request: &Handle, header: u32) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let query = header | WINHTTP_QUERY_FLAG_NUMBER;
    let out = Some(&mut value as *mut u32 as *mut c_void);
    unsafe { WinHttpQueryHeaders(request.0, query, PCWSTR::null(), out, &mut size, std::ptr::null_mut()) }.ok()?;
    Some(value)
}
