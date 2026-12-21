//! Minimal HTTPS client backed by Windows `WinHTTP` (`winhttp.dll`).
//!
//! Used by the updater (`R9.2`) to fetch GitHub's latest-release JSON and
//! checksums without pulling in any third-party TLS/HTTP crate stack.

use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::ptr;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest,
};
use windows::core::PCWSTR;

/// Result of a completed HTTPS GET request.
#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u32,
    pub body: Vec<u8>,
}

/// Parsed HTTPS URL components passed to `WinHttpConnect` / `WinHttpOpenRequest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedHttpsUrl {
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

/// Parses an `https://` URL into host, port (default 443), and path+query.
/// Rejects non-HTTPS schemes, empty hosts, userinfo, and fragments.
pub fn parse_https_url(url: &str) -> Result<ParsedHttpsUrl, String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "URL must use https://".to_owned())?;
    let rest = rest.split('#').next().unwrap_or(rest);
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("Invalid URL authority".to_owned());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            let port: u16 = p
                .parse()
                .map_err(|_| "Invalid port number in URL".to_owned())?;
            if port == 0 {
                return Err("Invalid port number in URL".to_owned());
            }
            (h, port)
        }
        None => (authority, 443),
    };
    if host.is_empty() {
        return Err("Empty host in URL".to_owned());
    }
    Ok(ParsedHttpsUrl {
        host: host.to_owned(),
        port,
        path_and_query: path_and_query.to_owned(),
    })
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: closes the WinHTTP handle owned by this guard.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

fn open_and_send(
    url: &str,
    user_agent: &str,
    accept: Option<&str>,
) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle, u32), String> {
    let parsed = parse_https_url(url)?;
    let agent_w = wide_null(user_agent);
    // SAFETY: opens a synchronous WinHTTP session with automatic Windows proxy settings.
    let session = unsafe {
        WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("WinHttpOpen failed".to_owned());
    }
    let session = WinHttpHandle(session);

    let host_w = wide_null(&parsed.host);
    // SAFETY: `session` is live and `host_w` is null-terminated.
    let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), parsed.port, 0) };
    if connect.is_null() {
        return Err(format!("WinHttpConnect failed for {}", parsed.host));
    }
    let connect = WinHttpHandle(connect);

    let verb_w = wide_null("GET");
    let path_w = wide_null(&parsed.path_and_query);
    // SAFETY: opens a TLS-secured GET request handle on `connect`.
    let request = unsafe {
        WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if request.is_null() {
        return Err("WinHttpOpenRequest failed".to_owned());
    }
    let request = WinHttpHandle(request);

    let headers_w: Option<Vec<u16>> =
        accept.map(|a| format!("Accept: {a}\r\n").encode_utf16().collect());
    // SAFETY: sends the GET request with optional headers.
    unsafe { WinHttpSendRequest(request.0, headers_w.as_deref(), None, 0, 0, 0) }
        .map_err(|e| format!("HTTP request failed: {e}"))?;

    // SAFETY: waits for the HTTP response headers.
    unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) }
        .map_err(|e| format!("HTTP response failed: {e}"))?;

    let mut status: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    let mut index = 0u32;
    // SAFETY: queries the numeric HTTP status code into `status`.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast::<c_void>()),
            &mut status_len,
            &mut index,
        )
    }
    .map_err(|e| format!("Could not read HTTP status: {e}"))?;

    Ok((session, connect, request, status))
}

/// Performs an HTTPS GET request and buffers up to `max_bytes` in memory.
pub fn get_bytes(
    url: &str,
    user_agent: &str,
    accept: Option<&str>,
    max_bytes: usize,
) -> Result<HttpResponse, String> {
    let (_session, _connect, request, status) = open_and_send(url, user_agent, accept)?;
    let mut body = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let mut avail = 0u32;
        // SAFETY: queries bytes available on the open WinHTTP response stream.
        unsafe { WinHttpQueryDataAvailable(request.0, &mut avail) }
            .map_err(|e| format!("HTTP read failed: {e}"))?;
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(chunk.len()) as u32;
        let mut read = 0u32;
        // SAFETY: `chunk` has at least `to_read` bytes.
        unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read,
                &mut read,
            )
        }
        .map_err(|e| format!("HTTP read failed: {e}"))?;
        if read == 0 {
            break;
        }
        if body.len().saturating_add(read as usize) > max_bytes {
            return Err("The download is larger than the release says.".to_owned());
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(HttpResponse { status, body })
}

/// Streams an HTTPS GET response directly to `dest`, enforcing `max_bytes`.
pub fn download_to_file(
    url: &str,
    dest: &Path,
    user_agent: &str,
    max_bytes: u64,
) -> Result<u64, String> {
    let (_session, _connect, request, status) = open_and_send(url, user_agent, None)?;
    if !(200..300).contains(&status) {
        return Err(format!("Server returned HTTP {status}"));
    }
    let mut file =
        File::create(dest).map_err(|e| format!("Could not create download file: {e}"))?;
    let mut total = 0u64;
    let mut chunk = [0u8; 81_920];
    loop {
        let mut avail = 0u32;
        // SAFETY: queries bytes available on the open WinHTTP response stream.
        unsafe { WinHttpQueryDataAvailable(request.0, &mut avail) }
            .map_err(|e| format!("Download read failed: {e}"))?;
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(chunk.len()) as u32;
        let mut read = 0u32;
        // SAFETY: `chunk` has at least `to_read` bytes.
        unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read,
                &mut read,
            )
        }
        .map_err(|e| format!("Download read failed: {e}"))?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(u64::from(read));
        if total > max_bytes {
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err("The download is larger than the release says.".to_owned());
        }
        file.write_all(&chunk[..read as usize])
            .map_err(|e| format!("Could not write download file: {e}"))?;
    }
    file.flush()
        .map_err(|e| format!("Could not flush download file: {e}"))?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_https_urls_and_rejects_non_https_or_malformed() {
        let p = parse_https_url(
            "https://api.github.com/repos/Riekie3/Folder-Organizer/releases/latest",
        )
        .unwrap();
        assert_eq!(p.host, "api.github.com");
        assert_eq!(p.port, 443);
        assert_eq!(
            p.path_and_query,
            "/repos/Riekie3/Folder-Organizer/releases/latest"
        );

        let custom = parse_https_url("https://example.com:8443/a/b?x=1#frag").unwrap();
        assert_eq!(custom.host, "example.com");
        assert_eq!(custom.port, 8443);
        assert_eq!(custom.path_and_query, "/a/b?x=1");

        assert!(parse_https_url("http://github.com/foo").is_err());
        assert!(parse_https_url("https://user@github.com/foo").is_err());
        assert!(parse_https_url("https:///no-host").is_err());
        assert!(parse_https_url("https://github.com:0/foo").is_err());
    }
}
