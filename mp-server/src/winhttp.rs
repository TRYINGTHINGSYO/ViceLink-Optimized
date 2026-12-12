// SPDX-License-Identifier: GPL-3.0-or-later
//! Blocking HTTP(S) client on WinHTTP (system proxy settings and certificate store), shared by
//! the mod's server browser and the dedicated server's list heartbeat and account checks
//! (beta.5: the Cloudflare list service is https-only). Not for the game thread.

/// One request. `headers` are `(name, value)` pairs.
pub struct Request<'a> {
    pub secure: bool,
    pub host: &'a str,
    pub port: u16,
    pub method: &'a str,
    pub path: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a [u8]>,
    pub user_agent: &'a str,
    pub timeout_ms: i32,
    pub max_body: usize,
}

pub fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

#[cfg(windows)]
fn wide_nul(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn format_winhttp_error(code: u32) -> String {
    match code {
        12002 => "timed out".to_owned(),
        12007 => "could not resolve host".to_owned(),
        12029 => "cannot connect".to_owned(),
        12030 => "connection reset".to_owned(),
        12031 => "connection closed".to_owned(),
        12152 => "invalid server response".to_owned(),
        12175 => "TLS handshake failed".to_owned(),
        12037 | 12038 | 12044 | 12045 | 12057 => "TLS certificate error".to_owned(),
        other => format!("network error ({other})"),
    }
}

#[cfg(windows)]
struct WinHttpHandle(*mut std::ffi::c_void);

#[cfg(windows)]
impl WinHttpHandle {
    fn new(raw: *mut std::ffi::c_void) -> Option<Self> {
        if raw.is_null() { None } else { Some(Self(raw)) }
    }

    fn raw(&self) -> *mut std::ffi::c_void {
        self.0
    }
}

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
pub fn request(req: &Request<'_>) -> Result<(u32, Vec<u8>), String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts,
    };

    let ua_w = wide_nul(req.user_agent);
    let host_w = wide_nul(req.host);
    let method_w = wide_nul(req.method);
    let path_w = wide_nul(req.path);

    let access_type = if is_loopback_host(req.host) {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };

    let headers_joined = if req.headers.is_empty() {
        String::new()
    } else {
        let mut s = String::new();
        for (i, (k, v)) in req.headers.iter().enumerate() {
            if i > 0 {
                s.push_str("\r\n");
            }
            s.push_str(k);
            s.push_str(": ");
            s.push_str(v);
        }
        s
    };
    let headers_w = if headers_joined.is_empty() {
        Vec::new()
    } else {
        wide_nul(&headers_joined)
    };

    unsafe {
        let h_session = WinHttpHandle::new(WinHttpOpen(
            ua_w.as_ptr(),
            access_type,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ))
        .ok_or_else(|| format_winhttp_error(GetLastError()))?;

        let _ = WinHttpSetTimeouts(
            h_session.raw(),
            req.timeout_ms,
            req.timeout_ms,
            req.timeout_ms,
            req.timeout_ms,
        );

        let h_connect =
            WinHttpHandle::new(WinHttpConnect(h_session.raw(), host_w.as_ptr(), req.port, 0))
                .ok_or_else(|| format_winhttp_error(GetLastError()))?;

        let flags = if req.secure { WINHTTP_FLAG_SECURE } else { 0 };
        let h_req = WinHttpHandle::new(WinHttpOpenRequest(
            h_connect.raw(),
            method_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        ))
        .ok_or_else(|| format_winhttp_error(GetLastError()))?;

        let resp_timeout = req.timeout_ms as u32;
        let _ = WinHttpSetOption(
            h_req.raw(),
            WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT,
            (&raw const resp_timeout).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );

        let (hdr_ptr, hdr_len) = if headers_w.is_empty() {
            (std::ptr::null(), 0u32)
        } else {
            (headers_w.as_ptr(), (headers_w.len() - 1) as u32)
        };
        let (body_ptr, body_len) = match req.body {
            Some(b) if !b.is_empty() => (b.as_ptr().cast::<c_void>(), b.len() as u32),
            _ => (std::ptr::null(), 0u32),
        };

        if WinHttpSendRequest(
            h_req.raw(),
            hdr_ptr,
            hdr_len,
            body_ptr,
            body_len,
            body_len,
            0,
        ) == 0
        {
            return Err(format_winhttp_error(GetLastError()));
        }

        if WinHttpReceiveResponse(h_req.raw(), std::ptr::null_mut()) == 0 {
            return Err(format_winhttp_error(GetLastError()));
        }

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            h_req.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&raw mut status_code).cast::<c_void>(),
            &raw mut status_len,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(format_winhttp_error(GetLastError()));
        }

        let mut out = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let remaining_plus_one = (req.max_body + 1).saturating_sub(out.len());
            if remaining_plus_one == 0 {
                return Err(format!("response exceeded {} KiB limit", req.max_body / 1024));
            }
            let to_read = chunk.len().min(remaining_plus_one) as u32;
            let mut bytes_read: u32 = 0;
            if WinHttpReadData(
                h_req.raw(),
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read,
                &raw mut bytes_read,
            ) == 0
            {
                return Err(format_winhttp_error(GetLastError()));
            }
            if bytes_read == 0 {
                break;
            }
            let n = bytes_read as usize;
            if out.len() + n > req.max_body {
                return Err(format!("response exceeded {} KiB limit", req.max_body / 1024));
            }
            out.extend_from_slice(&chunk[..n]);
        }

        Ok((status_code, out))
    }
}

#[cfg(not(windows))]
pub fn request(_req: &Request<'_>) -> Result<(u32, Vec<u8>), String> {
    // shortcut: no TLS client off Windows; a Linux build needs rustls or a proxy for https.
    Err("https needs the Windows build (WinHTTP)".to_owned())
}
