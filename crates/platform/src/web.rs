//! Fetching documents, API requests, and new versions of the program.
//! Enforces HTTPS for all remote hosts; loopback HTTP is only permitted when explicitly opted in.
//! Disables HTTP redirects when sending credentials or targeting loopback hosts to prevent token leakage.
use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Networking::WinHttp::*;

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Handle> {
        if p.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Handle(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

const LIMIT: usize = 8 << 20;

pub fn get(url: &str) -> Result<String> {
    fetch(url, LIMIT, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The server has answered that there is no such thing.
pub fn missing(e: &Error) -> bool {
    e.code() == status(404)
}

pub fn http_status(e: &Error) -> Option<u32> {
    let raw = e.code().0 as u32;
    ((raw & 0xFFFF_0000) == 0x8019_0000).then_some(raw & 0xFFFF)
}

fn status(code: u32) -> HRESULT {
    HRESULT(0x8019_0000u32 as i32 | (code & 0xFFFF) as i32)
}

/// Returns `true` only for literal loopback hosts (never arbitrary LAN/WAN plaintext).
fn is_loopback_host(host: &str) -> bool {
    matches!(host.trim_matches(['[', ']']), "127.0.0.1" | "localhost" | "::1")
}

/// Not more than about `limit` bytes. `so_far` hears how many there are.
pub fn fetch(url: &str, limit: usize, so_far: impl FnMut(usize)) -> Result<Vec<u8>> {
    request("GET", url, &[], None, limit, false, true, so_far)
}

/// Authenticated HTTPS GET returning UTF-8 text. Never logs or embeds `bearer` in errors.
/// Redirects are disabled so `Authorization` headers cannot leak cross-origin.
pub fn get_bearer(url: &str, bearer: &str, extra_headers: &[(&str, &str)]) -> Result<String> {
    let mut headers = Vec::with_capacity(extra_headers.len() + 1);
    let auth = format!("Bearer {bearer}");
    headers.push(("Authorization", auth.as_str()));
    headers.extend_from_slice(extra_headers);
    request("GET", url, &headers, None, LIMIT, false, false, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// HTTPS POST with a form-urlencoded body (used for OAuth token exchange & refresh).
pub fn post_form(url: &str, body: &str) -> Result<String> {
    request("POST", url, &[("Content-Type", "application/x-www-form-urlencoded")], Some(body.as_bytes()), LIMIT, false, false, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// JSON request helper with optional Bearer token and explicit loopback permission for local agents.
/// Disables HTTP redirects to prevent loopback-to-remote or cross-origin token leakage.
pub fn json_request(method: &str, url: &str, bearer: Option<&str>, body: Option<&str>, allow_loopback_http: bool) -> Result<String> {
    let auth = bearer.map(|t| format!("Bearer {t}"));
    let mut headers: Vec<(&str, &str)> = vec![("Accept", "application/json")];
    if body.is_some() {
        headers.push(("Content-Type", "application/json"));
    }
    if let Some(a) = &auth {
        headers.push(("Authorization", a.as_str()));
    }
    request(method, url, &headers, body.map(str::as_bytes), LIMIT, allow_loopback_http, false, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn ptr_in_slice(ptr: *const u16, len: usize, base: &[u16]) -> bool {
    let start = ptr as usize;
    let b_start = base.as_ptr() as usize;
    let b_end = b_start + std::mem::size_of_val(base);
    len.checked_mul(size_of::<u16>()).is_some_and(|bytes| start >= b_start && start.checked_add(bytes).is_some_and(|end| end <= b_end))
}

/// Low-level WinHTTP request with strict scheme check, bounds-checked URL cracking, redirect control,
/// header validation, timeouts, and size cap.
#[allow(clippy::too_many_arguments)]
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    limit: usize,
    allow_loopback_http: bool,
    follow_redirects: bool,
    mut so_far: impl FnMut(usize),
) -> Result<Vec<u8>> {
    unsafe {
        let wide: Vec<u16> = url.encode_utf16().collect();
        if wide.is_empty() {
            return Err(E_INVALIDARG.into());
        }
        let mut u = URL_COMPONENTS { dwStructSize: size_of::<URL_COMPONENTS>() as u32, dwHostNameLength: u32::MAX, dwUrlPathLength: u32::MAX, dwExtraInfoLength: u32::MAX, ..Default::default() };
        WinHttpCrackUrl(&wide, 0, &mut u)?;
        if u.lpszHostName.0.is_null() || u.dwHostNameLength == 0 || !ptr_in_slice(u.lpszHostName.0, u.dwHostNameLength as usize, &wide) {
            return Err(E_INVALIDARG.into());
        }
        let host = HSTRING::from_wide(std::slice::from_raw_parts(u.lpszHostName.0, u.dwHostNameLength as usize));
        let host_str = host.to_string_lossy();
        let secure = match u.nScheme {
            WINHTTP_INTERNET_SCHEME_HTTPS => true,
            WINHTTP_INTERNET_SCHEME_HTTP if allow_loopback_http && is_loopback_host(&host_str) => false,
            _ => return Err(E_INVALIDARG.into()),
        };
        let path_len = if u.lpszUrlPath.0.is_null() {
            0
        } else {
            let start = u.lpszUrlPath.0 as usize;
            let base = wide.as_ptr() as usize;
            let end = base + std::mem::size_of_val(wide.as_slice());
            if start < base || start > end {
                return Err(E_INVALIDARG.into());
            }
            (end - start) / size_of::<u16>()
        };
        let path = if path_len == 0 {
            HSTRING::from("/")
        } else {
            let raw_path = std::slice::from_raw_parts(u.lpszUrlPath.0, path_len);
            // Strip URL #fragment if present before sending HTTP request target.
            let cut = raw_path.iter().position(|&c| c == b'#' as u16).unwrap_or(raw_path.len());
            if cut == 0 {
                HSTRING::from("/")
            } else {
                HSTRING::from_wide(&raw_path[..cut])
            }
        };
        let agent = HSTRING::from(concat!("Smooth/", env!("CARGO_PKG_VERSION")));
        let s = Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 5000, 5000, 5000, 10000)?;
        let c = Handle::new(WinHttpConnect(s.0, &host, u.nPort, 0))?;
        let verb = HSTRING::from(method);
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = Handle::new(WinHttpOpenRequest(c.0, &verb, &path, None, None, std::ptr::null(), flags))?;
        if !follow_redirects || allow_loopback_http {
            let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&policy.to_ne_bytes()));
        }
        let header_wide: Option<Vec<u16>> = if headers.is_empty() {
            None
        } else {
            let mut joined = String::new();
            for (k, v) in headers {
                if k.is_empty() || k.contains(['\r', '\n', ':', '\0']) || v.contains(['\r', '\n', '\0']) {
                    return Err(E_INVALIDARG.into());
                }
                joined.push_str(k);
                joined.push_str(": ");
                joined.push_str(v);
                joined.push_str("\r\n");
            }
            (!joined.is_empty()).then(|| joined.encode_utf16().collect())
        };
        let (ptr, len) = match body {
            Some(b) if b.len() > u32::MAX as usize => return Err(E_INVALIDARG.into()),
            Some(b) if !b.is_empty() => (Some(b.as_ptr() as *const c_void), b.len() as u32),
            _ => (None, 0),
        };
        WinHttpSendRequest(r.0, header_wide.as_deref(), ptr, len, len, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut code as *mut _ as _), &mut n, std::ptr::null_mut())?;
        if !(200..300).contains(&code) {
            return Err(Error::new(status(code), format!("HTTP {code}")));
        }
        let mut out = vec![];
        let mut b = [0u8; 16384];
        loop {
            let mut read = 0;
            WinHttpReadData(r.0, b.as_mut_ptr() as _, b.len() as u32, &mut read)?;
            if read == 0 {
                break;
            }
            let remaining = limit.saturating_sub(out.len());
            if remaining == 0 {
                break;
            }
            out.extend_from_slice(&b[..(read as usize).min(remaining)]);
            so_far(out.len());
        }
        Ok(out)
    }
}
