//! C ABI for wreq. Every call takes and returns UTF-8 JSON so the surface stays four functions; see `wreq.h`.

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::Mutex;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use wreq::header::{HeaderName, HeaderValue};
use wreq::redirect::Policy;
use wreq::Method;
use wreq_util::{Emulation, Platform, Profile};

/// A client and the runtime its requests run on; requests on one client are serialized.
pub struct WreqClient {
    client: wreq::Client,
    runtime: Mutex<tokio::runtime::Runtime>,
    max_response_bytes: Option<usize>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Options {
    profile: Option<Profile>,
    platform: Option<Platform>,
    timeout_ms: Option<u64>,
    redirects: Option<bool>,
    retries: Option<bool>,
    max_response_bytes: Option<usize>,
    proxy: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    method: String,
    url: String,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: Option<String>,
}

unsafe fn text<'a>(pointer: *const c_char) -> Option<&'a str> {
    if pointer.is_null() {
        return None;
    }
    CStr::from_ptr(pointer).to_str().ok()
}

fn owned(value: Value) -> *mut c_char {
    CString::new(value.to_string()).map_or(ptr::null_mut(), CString::into_raw)
}

fn build(options: &str) -> Result<WreqClient, String> {
    let options: Options = if options.trim().is_empty() {
        Options::default()
    } else {
        serde_json::from_str(options).map_err(|e| e.to_string())?
    };
    if matches!(options.max_response_bytes, Some(0)) {
        return Err("max_response_bytes must be positive".to_string());
    }
    let emulation = Emulation::builder()
        .profile(options.profile.unwrap_or_default())
        .platform(options.platform.unwrap_or(Platform::Windows))
        .build();
    let mut builder = wreq::Client::builder()
        .emulation(emulation)
        .redirect(if options.redirects.unwrap_or(true) { Policy::default() } else { Policy::none() });
    if options.retries == Some(false) {
        builder = builder.retry(wreq::retry::Policy::never());
    }
    if let Some(timeout) = options.timeout_ms {
        builder = builder.timeout(Duration::from_millis(timeout));
    }
    if let Some(proxy) = options.proxy.as_deref().filter(|proxy| !proxy.is_empty()) {
        builder = builder.proxy(wreq::Proxy::all(proxy).map_err(|e| e.to_string())?);
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    Ok(WreqClient { client, runtime: Mutex::new(runtime), max_response_bytes: options.max_response_bytes })
}

async fn send(client: &wreq::Client, request: Request, max_response_bytes: Option<usize>) -> Result<Value, String> {
    let method = Method::from_bytes(request.method.as_bytes()).map_err(|e| e.to_string())?;
    let mut builder = client.request(method, request.url.as_str());
    for (name, value) in &request.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|e| e.to_string())?;
        let value = HeaderValue::from_str(value).map_err(|e| e.to_string())?;
        builder = builder.header(name, value);
    }
    if let Some(body) = request.body {
        builder = builder.body(STANDARD.decode(body).map_err(|e| e.to_string())?);
    }
    let response = builder.send().await.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let url = response.uri().to_string();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(name, value)| (name.as_str().to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned()))
        .collect();
    let body = if let Some(limit) = max_response_bytes {
        if response.content_length().is_some_and(|size| size > limit as u64) {
            return Err("response body exceeds configured limit".to_string());
        }
        let stream = response.bytes_stream();
        futures_util::pin_mut!(stream);
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            if chunk.len() > limit.saturating_sub(body.len()) {
                return Err("response body exceeds configured limit".to_string());
            }
            body.extend_from_slice(&chunk);
        }
        body
    } else {
        response.bytes().await.map_err(|e| e.to_string())?.to_vec()
    };
    Ok(json!({ "status": status, "url": url, "headers": headers, "body": STANDARD.encode(body) }))
}

/// Creates a client from JSON options (all optional): {"profile": "chrome_157", "platform": "windows",
/// "timeout_ms": 30000, "redirects": true, "proxy": "socks5h://user:pass@host:1080"}. Cookies are the caller's: send them as headers. Returns null when the
/// options are invalid.
///
/// # Safety
/// `options` is null or a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn wreq_client_new(options: *const c_char) -> *mut WreqClient {
    let options = text(options).unwrap_or("");
    catch_unwind(|| build(options))
        .ok()
        .and_then(Result::ok)
        .map_or(ptr::null_mut(), |client| Box::into_raw(Box::new(client)))
}

/// Sends {"method", "url", "headers": [[name, value], ...], "body": base64?} and returns
/// {"status", "url", "headers": [[name, value], ...], "body": base64} or {"error": message}.
/// Free the result with `wreq_string_free`.
///
/// # Safety
/// `client` comes from `wreq_client_new` and is not freed; `request` is a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn wreq_client_request(client: *mut WreqClient, request: *const c_char) -> *mut c_char {
    let (Some(client), Some(request)) = (client.as_ref(), text(request)) else {
        return owned(json!({ "error": "null client or request" }));
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        let request: Request = serde_json::from_str(request).map_err(|e| e.to_string())?;
        let runtime = client.runtime.lock().map_err(|_| "client runtime poisoned".to_string())?;
        runtime.block_on(send(&client.client, request, client.max_response_bytes))
    }));
    owned(match result {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => json!({ "error": error }),
        Err(_) => json!({ "error": "panic in wreq" }),
    })
}

/// Frees a string returned by `wreq_client_request`.
///
/// # Safety
/// `value` is null or came from `wreq_client_request` and is freed once.
#[no_mangle]
pub unsafe extern "C" fn wreq_string_free(value: *mut c_char) {
    if !value.is_null() {
        drop(CString::from_raw(value));
    }
}

/// Frees a client.
///
/// # Safety
/// `client` is null or came from `wreq_client_new` and is freed once, with no request running on it.
#[no_mangle]
pub unsafe extern "C" fn wreq_client_free(client: *mut WreqClient) {
    if !client.is_null() {
        drop(Box::from_raw(client));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_profile_and_accepts_defaults() {
        assert!(build(r#"{"profile": "no_such_browser"}"#).is_err());
        assert!(build("").is_ok());
        assert!(build(r#"{"profile": "chrome_157", "platform": "windows", "redirects": false}"#).is_ok());
    }

    #[test]
    fn takes_a_socks_proxy_and_rejects_a_bad_one() {
        assert!(build(r#"{"proxy": "socks5h://user:pass@127.0.0.1:1080"}"#).is_ok());
        assert!(build(r#"{"proxy": ""}"#).is_ok());
        assert!(build(r#"{"proxy": "not a url"}"#).is_err());
    }

    #[test]
    fn bounds_streamed_bodies_without_content_length() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = socket.read(&mut request);
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
        });
        let client = build(r#"{"retries":false,"redirects":false,"timeout_ms":1000,"max_response_bytes":4}"#).unwrap();
        let request = Request { method: "GET".into(), url: format!("http://{address}/"),
                                headers: vec![], body: None };
        let result = client.runtime.lock().unwrap().block_on(
            send(&client.client, request, client.max_response_bytes));
        assert_eq!(result.unwrap_err(), "response body exceeds configured limit");
        server.join().unwrap();
        assert!(build(r#"{"max_response_bytes":0}"#).is_err());
    }

    #[test]
    fn request_errors_come_back_as_json() {
        unsafe {
            let client = wreq_client_new(ptr::null());
            assert!(!client.is_null());
            let request = CString::new(r#"{"method": "GET", "url": "not a url"}"#).unwrap();
            let answer = wreq_client_request(client, request.as_ptr());
            let value: Value = serde_json::from_str(CStr::from_ptr(answer).to_str().unwrap()).unwrap();
            assert!(value.get("error").is_some());
            wreq_string_free(answer);
            wreq_client_free(client);
        }
    }
}
