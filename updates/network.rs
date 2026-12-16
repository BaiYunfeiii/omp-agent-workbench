//! This client does not share proxies, credentials or cookies with the Gateway.
use super::*;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;

const OFFLINE: &str = "连接 GitHub 失败，请检查网络后重试。";
struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Self> {
        if p.is_null() {
            Err(OFFLINE.into())
        } else {
            Ok(Self(p))
        }
    }
    fn option(&self, k: u32, v: u32) -> Result<()> {
        ensure(
            unsafe { WinHttpSetOption(self.0, k, (&v as *const u32).cast(), 4) } != 0,
            OFFLINE,
        )
    }
    fn header(&self, name: &str) -> Option<String> {
        let mut buf = [0u16; 8192];
        let mut size = (buf.len() * 2) as u32;
        if unsafe {
            WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_CUSTOM,
                wide(name).as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut size,
                null_mut(),
            )
        } == 0
        {
            return None;
        }
        Some(
            String::from_utf16_lossy(&buf[..size as usize / 2])
                .trim_end_matches('\0')
                .trim()
                .to_string(),
        )
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn redirect(s: &str) -> Result<(&str, &str)> {
    let rest = s.strip_prefix("https://").ok_or("下载地址无效。")?;
    let slash = rest.find('/').ok_or("下载地址无效。")?;
    let (host, path) = rest.split_at(slash);
    ensure(
        matches!(
            host,
            "release-assets.githubusercontent.com"
                | "objects.githubusercontent.com"
                | "github-releases.githubusercontent.com"
        ) && path
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'\\' && b != b'#'),
        "下载地址不属于 GitHub 发行服务。",
    )?;
    Ok((host, path))
}
pub(super) fn get(api: bool, path: String, max: usize) -> Result<Vec<u8>> {
    get_progress(api, path, max, None)
}
pub(super) fn get_progress(
    api: bool,
    path: String,
    max: usize,
    progress: Option<Progress>,
) -> Result<Vec<u8>> {
    let budget = if api {
        Duration::from_secs(10)
    } else {
        Duration::from_secs(100)
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("release-https".into())
        .spawn(move || {
            let _ = tx.send(fetch(api, &path, max, Instant::now() + budget, progress));
        })
        .map_err(|_| "不能启动检查线程。")?;
    rx.recv_timeout(budget)
        .map_err(|_| "连接超时，请稍后再试。".to_owned())?
}
fn backoff(
    status: u32,
    at: u64,
    retry: Option<&str>,
    remaining: Option<&str>,
    reset: Option<&str>,
) -> Option<u64> {
    if !matches!(status, 403 | 429) {
        return None;
    }
    let retry = retry.and_then(|s| {
        s.parse::<u64>()
            .ok()
            .map(|n| at.saturating_add(n))
            .or_else(|| {
                httpdate::parse_http_date(s)
                    .ok()?
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|t| t.as_secs())
            })
    });
    let reset = reset
        .filter(|_| remaining == Some("0"))
        .and_then(|s| s.parse::<u64>().ok());
    retry
        .max(reset)
        .or((status == 429 || remaining == Some("0")).then_some(at + 60))
        .map(|end| end.clamp(at + 1, at + 86400))
}
fn fetch(
    api: bool,
    path: &str,
    max: usize,
    until: Instant,
    progress: Option<Progress>,
) -> Result<Vec<u8>> {
    let mut target: Option<String> = None;
    for round in 0..2 {
        let (host, route) = if let Some(next) = target.as_deref() {
            redirect(next)?
        } else {
            (if api { "api.github.com" } else { "github.com" }, path)
        };
        if Instant::now() >= until {
            return Err(OFFLINE.into());
        }
        // System TLS and certificate verification stay enabled. Credentials are
        // never sent, including across the single allowlisted asset redirect.
        let session = Handle::new(unsafe {
            WinHttpOpen(
                wide("OMP-Agent-Workbench").as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        })?;
        ensure(
            unsafe {
                WinHttpSetTimeouts(session.0, 3500, 5000, 5000, if api { 7000 } else { 16000 })
            } != 0,
            OFFLINE,
        )?;
        let conn = Handle::new(unsafe { WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0) })?;
        let req = Handle::new(unsafe {
            WinHttpOpenRequest(
                conn.0,
                wide("GET").as_ptr(),
                wide(route).as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY,
            )
        })?;
        req.option(
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        )?;
        req.option(
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
        )?;
        req.option(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_REDIRECTS,
        )?;
        let headers = wide(if api {
            "Accept: application/vnd.github+json\r\nCache-Control: no-cache\r\n"
        } else {
            "Accept: application/octet-stream\r\n"
        });
        ensure(
            unsafe { WinHttpSendRequest(req.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) } != 0,
            OFFLINE,
        )?;
        ensure(
            unsafe { WinHttpReceiveResponse(req.0, null_mut()) } != 0,
            OFFLINE,
        )?;
        let mut status = 0u32;
        ensure(
            unsafe {
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&mut status as *mut u32).cast(),
                    &mut 4,
                    null_mut(),
                )
            } != 0,
            OFFLINE,
        )?;
        if !api && round == 0 && matches!(status, 301 | 302 | 303 | 307 | 308) {
            target = Some(req.header("location").ok_or("缺少下载地址。")?);
            continue;
        }
        if matches!(status, 403 | 429) {
            let remaining = req.header("x-ratelimit-remaining");
            if let Some(end) = backoff(
                status,
                now(),
                req.header("retry-after").as_deref(),
                remaining.as_deref(),
                req.header("x-ratelimit-reset").as_deref(),
            ) {
                let reason = if api && remaining.as_deref() == Some("0") {
                    QUOTA
                } else {
                    THROTTLE
                };
                let _ = modify(|s| {
                    s.rate_until = end;
                    s.failure = Some(reason.into());
                });
                return Err(reason.into());
            }
        }
        ensure(
            status == 200,
            &format!("GitHub 返回 HTTP {status}，请稍后重试。"),
        )?;
        let length = req
            .header("content-length")
            .and_then(|s| s.parse::<usize>().ok());
        ensure(length.is_none_or(|n| n <= max), "服务器返回内容过大。")?;
        let mut data = Vec::new();
        let mut buf = [0u8; 32768];
        loop {
            ensure(Instant::now() < until, "连接超时，请稍后重试。")?;
            let mut count = 0;
            ensure(
                unsafe {
                    WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut count)
                } != 0,
                OFFLINE,
            )?;
            if count == 0 {
                break;
            }
            ensure(data.len() + count as usize <= max, "下载内容超出限制。")?;
            data.extend_from_slice(&buf[..count as usize]);
            if let Some(counter) = &progress {
                counter.store(data.len(), Ordering::Relaxed);
            }
        }
        ensure(length.is_none_or(|n| n == data.len()), "下载不完整。")?;
        return Ok(data);
    }
    Err(OFFLINE.into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_quota_and_temporary_throttling() {
        assert_eq!(backoff(403, 10, None, None, None), None);
        assert_eq!(backoff(403, 10, None, Some("17"), Some("55")), None);
        assert_eq!(
            backoff(403, 10, Some("90"), Some("0"), Some("55")),
            Some(100)
        );
        assert_eq!(backoff(403, 10, None, Some("0"), Some("55")), Some(55));
        assert_eq!(backoff(429, 10, None, None, None), Some(70));
        assert_eq!(
            backoff(429, 10, Some("Thu, 01 Jan 1970 00:02:00 GMT"), None, None),
            Some(120)
        );
        assert_eq!(backoff(200, 10, None, Some("0"), Some("55")), None);
        let mut s = State {
            rate_until: 100,
            failure: Some(QUOTA.into()),
            ..Default::default()
        };
        assert!(s.retry_notice(19).unwrap().contains("1 分 21 秒"));
        assert!(s.retry_notice(99).unwrap().contains("1 秒"));
        assert!(s.retry_notice(100).unwrap().contains("可以重试"));
        s.failure = Some("GitHub 暂时限制访问。".into());
        assert!(s.retry_notice(101).unwrap().contains("可以重试"));
    }
    #[test]
    fn redirect_is_not_an_arbitrary_url() {
        assert!(redirect("https://release-assets.githubusercontent.com/path?token=1").is_ok());
        for bad in [
            "https://release-assets.githubusercontent.com.evil/path",
            "http://objects.githubusercontent.com/path",
            "https://foo@objects.githubusercontent.com/path",
            "https://localhost/",
            "https://github.com/x",
        ] {
            assert!(redirect(bad).is_err())
        }
    }
}
