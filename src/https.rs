use std::ffi::c_void;
use std::io;
use std::ptr;

use anyhow::{Context, Result, anyhow, ensure};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

const PORT: u16 = 443;
const TIMEOUT: i32 = 20_000;

/**
 * A WinHTTP handle that is closed when it is dropped.
 */
struct Handle(*mut c_void);

impl Handle {
    /**
     * Take a handle that a WinHTTP call returned. An empty one means that the call failed.
     */
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() { Err(failure()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    /**
     * Close the handle. It is valid, because only `new` makes one.
     */
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/**
 * The last WinHTTP error in words that help the user.
 */
fn failure() -> anyhow::Error {
    let code = io::Error::last_os_error().raw_os_error().unwrap_or_default();
    match code {
        12002 => anyhow!("The server did not answer in time."),
        12007 | 12029 | 12030 => anyhow!("Cannot reach the server. Check the internet connection."),
        12175 => anyhow!("A secure connection could not be made."),
        _ => anyhow!("The connection failed with Windows error {code}."),
    }
}

/**
 * Turn the answer of a WinHTTP call into a result.
 */
fn done(answer: i32) -> Result<()> {
    if answer == 0 { Err(failure()) } else { Ok(()) }
}

/**
 * Text as WinHTTP reads it, with a zero at the end.
 */
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/**
 * Download `url`, which must start with `https://`, through the proxy of Windows if there is one.
 * `progress` gets the number of bytes so far and answers whether to go on. More than `limit` bytes is an error.
 *
 * WinHTTP checks the certificate and never follows a redirect from https to http. The `unsafe` calls are sound
 * because every string ends with a zero, and all strings, buffers and handles outlive the calls that use them.
 */
pub fn get(url: &str, limit: usize, progress: &mut dyn FnMut(usize) -> bool) -> Result<Vec<u8>> {
    let address = url.strip_prefix("https://").context("The address does not start with https.")?;
    let (host, path) = address.split_once('/').context("The address has no path.")?;
    let (agent, host, path, verb) = (wide("OraFlow"), wide(host), wide(&format!("/{path}")), wide("GET"));
    let none = ptr::null();
    let session =
        Handle::new(unsafe { WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, none, none, 0) })?;
    done(unsafe { WinHttpSetTimeouts(session.0, TIMEOUT, TIMEOUT, TIMEOUT, TIMEOUT) })?;
    let server = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), PORT, 0) })?;
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(server.0, verb.as_ptr(), path.as_ptr(), none, none, ptr::null(), WINHTTP_FLAG_SECURE)
    })?;
    done(unsafe { WinHttpSendRequest(request.0, none, 0, ptr::null(), 0, 0, 0) })?;
    done(unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) })?;

    let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
    done(unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            none,
            (&raw mut status).cast(),
            &mut size,
            ptr::null_mut(),
        )
    })?;
    ensure!(status == 200, "The server answered with status {status}.");

    let mut body = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    loop {
        ensure!(progress(body.len()), "Cancelled.");
        let mut read = 0u32;
        done(unsafe { WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read) })?;
        if read == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&part[..read as usize]);
        ensure!(body.len() <= limit, "The server sent more data than expected.");
    }
}
