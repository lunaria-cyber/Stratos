//! Signing in with Discord.
//!
//! The browser does the signing in, and Discord sends it back to a page that
//! Stratos serves on this computer only. Stratos asks for nothing but the
//! name and picture, and gives the access up again as soon as it has them.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::net::{self, Cancelled, agent, endpoints, friendly};

const APP_ID: &str = "1586854375085580386";
const PORT: u16 = 47821;
/// Has to match the redirect saved for the application on Discord, letter for letter.
const REDIRECT: &str = "http://127.0.0.1:47821/callback";
const PATIENCE: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub id: String,
    pub username: String,
    pub name: String,
}

fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers available: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn authorize_url(state: &str, verifier: &str) -> String {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    format!(
        "{}/oauth2/authorize?response_type=code&client_id={APP_ID}&scope=identify&state={state}&redirect_uri={}&code_challenge={challenge}&code_challenge_method=S256",
        endpoints().discord,
        encode(REDIRECT)
    )
}

/// Runs the whole sign-in. `avatar` is where the picture is saved.
pub fn sign_in(avatar: &Path, stop: &AtomicBool) -> Result<Profile> {
    let listener = TcpListener::bind(("127.0.0.1", PORT))
        .context("another program is using the connection Stratos needs. Close other launchers and try again")?;
    listener.set_nonblocking(true)?;
    let (state, verifier) = (random()?, random()?);
    let url = authorize_url(&state, &verifier);
    #[cfg(feature = "test-endpoints")]
    if let Ok(file) = std::env::var("STRATOS_TEST_BROWSER") {
        std::fs::write(file, &url)?;
        return finish(&listener, &state, &verifier, avatar, stop);
    }
    open::that_detached(&url).context("could not open your browser")?;
    finish(&listener, &state, &verifier, avatar, stop)
}

fn finish(listener: &TcpListener, state: &str, verifier: &str, avatar: &Path, stop: &AtomicBool) -> Result<Profile> {
    let code = wait_for_code(listener, state, stop, PATIENCE)?;
    let form = [
        ("client_id", APP_ID),
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", REDIRECT),
        ("code_verifier", verifier),
    ];
    let answer = post("/api/oauth2/token", &form)?;
    let token = answer["access_token"].as_str().context("Discord did not finish the sign-in")?;

    let mut response = agent()
        .get(format!("{}/api/users/@me", endpoints().discord))
        .header("authorization", format!("Bearer {token}"))
        .call()
        .map_err(friendly)?;
    if response.status().as_u16() != 200 {
        bail!("Discord would not share your name ({})", response.status().as_u16());
    }
    let user: Value =
        serde_json::from_str(&response.body_mut().read_to_string()?).context("Discord sent an unreadable answer")?;
    let profile = read_profile(&user)?;

    let _ = std::fs::remove_file(avatar);
    if let Some(hash) = user["avatar"].as_str().filter(|h| h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
        let url = format!("{}/avatars/{}/{hash}.png?size=256", endpoints().discord_cdn, profile.id);
        // A missing picture is no reason to refuse the sign-in.
        if let Ok(Some(bytes)) = net::get_small(&url, 8 << 20) {
            let _ = std::fs::write(avatar, bytes);
        }
    }
    let _ = post("/api/oauth2/token/revoke", &[("client_id", APP_ID), ("token", token)]);
    Ok(profile)
}

fn read_profile(user: &Value) -> Result<Profile> {
    let id = user["id"].as_str().filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    let username = user["username"].as_str().unwrap_or_default().to_owned();
    let name = user["global_name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(&username).to_owned();
    Ok(Profile { id: id.context("Discord did not say who you are")?.to_owned(), username, name })
}

fn post(path: &str, form: &[(&str, &str)]) -> Result<Value> {
    let mut response =
        agent().post(format!("{}{path}", endpoints().discord)).send_form(form.iter().copied()).map_err(friendly)?;
    let status = response.status().as_u16();
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string()?).unwrap_or(Value::Null);
    if status != 200 {
        let why = answer["error_description"].as_str().or(answer["error"].as_str()).unwrap_or("no reason given");
        bail!("Discord refused the sign-in: {why} ({status})");
    }
    Ok(answer)
}

fn wait_for_code(listener: &TcpListener, state: &str, stop: &AtomicBool, patience: Duration) -> Result<String> {
    let started = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        if started.elapsed() > patience {
            bail!("the sign-in page was not finished in time. Try again");
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(80));
            continue;
        };
        let Some(target) = request_target(&mut stream) else { continue };
        match read_callback(&target, state) {
            Callback::Code(code) => {
                reply(&mut stream, "200 OK", "You're signed in", "You can close this tab and go back to Stratos.");
                return Ok(code);
            }
            Callback::Declined => {
                reply(&mut stream, "200 OK", "Sign-in cancelled", "Nothing was shared. You can close this tab.");
                return Err(Cancelled.into());
            }
            // Browsers also ask for icons, and other programs may knock.
            Callback::Other => reply(&mut stream, "404 Not Found", "Nothing here", "This page belongs to Stratos."),
        }
    }
}

fn request_target(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut data = Vec::new();
    let mut buffer = [0u8; 2048];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        let got = stream.read(&mut buffer).ok()?;
        if got == 0 || data.len() > 16 * 1024 {
            return None;
        }
        data.extend_from_slice(&buffer[..got]);
    }
    let text = String::from_utf8_lossy(&data);
    text.lines().next()?.strip_prefix("GET ")?.split(' ').next().map(str::to_owned)
}

#[derive(Debug, PartialEq)]
enum Callback {
    Code(String),
    Declined,
    Other,
}

fn read_callback(target: &str, state: &str) -> Callback {
    let Some(query) = target.strip_prefix("/callback?") else { return Callback::Other };
    let get = |key: &str| query.split('&').find_map(|p| p.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v));
    // An answer without our own random value did not come from our request.
    if get("state") != Some(state) {
        return Callback::Other;
    }
    match get("code") {
        Some(code) if code.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) => {
            Callback::Code(code.to_owned())
        }
        _ => Callback::Declined,
    }
}

fn reply(stream: &mut TcpStream, status: &str, title: &str, text: &str) {
    let page = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><title>{title}</title><style>body{{margin:0;min-height:100vh;display:grid;place-content:center;background:#070809;color:#f0eee8;font:18px system-ui;border-top:12px solid #d8121b;box-sizing:border-box;padding:24px}}h1{{font-size:44px;margin:0 0 8px}}p{{margin:0;color:#b4b3ae}}</style><h1>{title}</h1><p>{text}</p>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_request_is_answered() {
        assert_eq!(read_callback("/callback?code=abc&state=s1", "s1"), Callback::Code("abc".into()));
        assert_eq!(read_callback("/callback?code=abc&state=other", "s1"), Callback::Other);
        assert_eq!(read_callback("/callback?code=abc", "s1"), Callback::Other);
        assert_eq!(read_callback("/favicon.ico", "s1"), Callback::Other);
        assert_eq!(read_callback("/callback?error=access_denied&state=s1", "s1"), Callback::Declined);
    }

    #[test]
    fn waits_through_stray_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let visitor = std::thread::spawn(move || {
            for target in ["/favicon.ico", "/callback?code=bad&state=wrong", "/callback?code=good&state=mine"] {
                let mut stream = TcpStream::connect(address).unwrap();
                write!(stream, "GET {target} HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
                let mut answer = String::new();
                stream.read_to_string(&mut answer).unwrap();
            }
        });
        let code = wait_for_code(&listener, "mine", &AtomicBool::new(false), Duration::from_secs(10)).unwrap();
        assert_eq!(code, "good");
        visitor.join().unwrap();
    }

    #[test]
    fn profile_prefers_the_display_name() {
        let user = serde_json::json!({"id": "42", "username": "velow", "global_name": "Velow"});
        assert_eq!(read_profile(&user).unwrap().name, "Velow");
        let user = serde_json::json!({"id": "42", "username": "velow", "global_name": null});
        assert_eq!(read_profile(&user).unwrap().name, "velow");
        assert!(read_profile(&serde_json::json!({"id": "../x"})).is_err());
    }

    #[test]
    fn challenge_matches_the_standard() {
        // The worked example from RFC 7636.
        let url = authorize_url("s", "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert!(url.contains("code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A47821%2Fcallback"));
    }
}
