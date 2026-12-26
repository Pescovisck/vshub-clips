//! Publishing a saved clip to the player's own YouTube channel.
//!
//! Signing in happens in the player's browser, on Google's page, which sends
//! the answer back to a port on this computer that's open only meanwhile
//! (OAuth for desktop apps, with PKCE). The app asks for one permission,
//! uploading, and keeps one thing: the refresh token, in `Vault`. Access
//! tokens live in memory for as long as an upload takes.
//!
//! Uploads use YouTube's resumable protocol: the file goes in pieces, and
//! after a dropped connection YouTube is asked how much it has.
//!
//! Google's client id isn't in the source, because YouTube's developer
//! policies forbid credentials in open source projects. A build gets it from
//! the environment (docs/youtube.md); without it the feature doesn't show.
//! Nothing secret goes to the log.

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::blocking::{Body, Client, RequestBuilder, Response};
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, LOCATION, RANGE, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The only permission asked for, and the narrowest one that can upload.
const SCOPE: &str = "https://www.googleapis.com/auth/youtube.upload";
/// YouTube's category for games.
const GAMING: &str = "20";

// ------------------------------------------------------------- settings

#[derive(Clone)]
pub struct Config {
    client_id: String,
    /// Google gives desktop apps one too, and says it isn't really secret.
    client_secret: Option<String>,
    /// The app's own privacy policy, which has to be shown before connecting.
    pub privacy_url: String,
    /// This build talks to a stand-in server, not to YouTube.
    pub test: bool,
    auth_url: String,
    token_url: String,
    revoke_url: String,
    upload_url: String,
    /// How long to wait after the first failure; doubles every time.
    first_wait: Duration,
    /// Without any progress for this long, the upload is given up.
    give_up: Duration,
    /// A request that hasn't moved for this long counts as dropped.
    stall: Duration,
    /// How long the player has to sign in.
    sign_in: Duration,
    /// The most sent in one request; YouTube wants a multiple of 256 KB.
    piece: u64,
}

impl Config {
    fn new(client_id: &str, client_secret: Option<&str>, privacy_url: &str) -> Self {
        Config {
            client_id: client_id.into(),
            client_secret: client_secret.map(Into::into),
            privacy_url: privacy_url.into(),
            test: false,
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            revoke_url: "https://oauth2.googleapis.com/revoke".into(),
            upload_url: "https://www.googleapis.com/upload/youtube/v3/videos".into(),
            first_wait: Duration::from_secs(1),
            give_up: Duration::from_secs(10 * 60),
            stall: Duration::from_secs(60),
            sign_in: Duration::from_secs(5 * 60),
            piece: 8 * 1024 * 1024,
        }
    }

    /// The same, with a stand-in for Google and YouTube at `base`.
    fn at(mut self, base: &str) -> Self {
        self.test = true;
        self.auth_url = format!("{base}/auth");
        self.token_url = format!("{base}/token");
        self.revoke_url = format!("{base}/revoke");
        self.upload_url = format!("{base}/upload");
        self
    }

    /// What this build was made with, or None when it can't publish.
    pub fn built_in() -> Option<Self> {
        Self::from_build(
            option_env!("VSHUB_YOUTUBE_CLIENT_ID"),
            option_env!("VSHUB_YOUTUBE_CLIENT_SECRET"),
            option_env!("VSHUB_PRIVACY_URL"),
            option_env!("VSHUB_YOUTUBE_TEST_SERVER"),
        )
    }

    /// For `hud-replay youtube`, which gets the id and secret when it's run.
    pub fn for_trial(client_id: &str, client_secret: &str) -> Self {
        Self::new(client_id.trim(), Some(client_secret.trim()).filter(|s| !s.is_empty()), "")
    }

    fn from_build(id: Option<&str>, secret: Option<&str>, privacy: Option<&str>, test: Option<&str>) -> Option<Self> {
        let set = |v: Option<&'_ str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let (id, privacy) = (set(id)?, set(privacy)?);
        if !privacy.starts_with("https://") {
            return None;
        }
        let config = Self::new(&id, set(secret).as_deref(), &privacy);
        Some(match set(test) {
            // Never anywhere but this computer.
            Some(base) if base.starts_with("http://127.0.0.1:") => config.at(&base),
            Some(_) => return None,
            None => config,
        })
    }
}

/// Where the refresh token is kept.
pub trait Vault: Send + Sync {
    fn load(&self) -> Option<String>;
    fn save(&self, token: &str) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

// ------------------------------------------------------------- what can go wrong

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// The player stopped it.
    Cancelled,
    /// For the player to read.
    Said(String),
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Fail::Cancelled => f.write_str("cancelled"),
            Fail::Said(s) => f.write_str(s),
        }
    }
}

fn said<T>(s: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Said(s.into()))
}

/// One request that didn't work out.
enum Bad {
    /// Worth trying again, after this long if YouTube said so.
    Again(Option<Duration>),
    /// The access token isn't accepted (anymore).
    Token,
    Final(Fail),
}

impl From<Fail> for Bad {
    fn from(f: Fail) -> Self {
        Bad::Final(f)
    }
}

/// No answer. The address stays out of the log, since an upload's is a key to it.
fn no_answer(e: reqwest::Error) -> Bad {
    log::warn!("youtube: no answer: {}", e.without_url());
    Bad::Again(None)
}

const RECONNECT: &str = "YouTube no longer accepts this connection. Connect your channel again.";

/// Reads an error answer of the YouTube API.
fn refused(r: Response) -> Bad {
    let status = r.status().as_u16();
    let after = r.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).map(Duration::from_secs);
    let body: Value = r.json().unwrap_or_default();
    let reason = body["error"]["errors"][0]["reason"].as_str().unwrap_or_default().to_string();
    let message = body["error"]["message"].as_str().unwrap_or_default().to_string();
    log::warn!("youtube: refused with {status} {reason}");
    let out = |s: &str| Bad::Final(Fail::Said(s.into()));
    match (status, reason.as_str()) {
        (_, "quotaExceeded" | "dailyLimitExceeded") => out(QUOTA),
        (429 | 403, _) if message.contains("per day") => out(QUOTA),
        (_, "uploadLimitExceeded") => out("Your channel has reached YouTube's limit for uploads. Try again tomorrow."),
        (_, "youtubeSignupRequired") => out("This Google account has no YouTube channel yet. Create one on YouTube, then try again."),
        (_, "insufficientPermissions") => out(RECONNECT),
        (_, "rateLimitExceeded" | "userRateLimitExceeded") | (429 | 500 | 502 | 503 | 504, _) => Bad::Again(after),
        (401, _) => Bad::Token,
        (_, "invalidTitle") => out("YouTube doesn't accept this title."),
        (_, "invalidDescription") => out("YouTube doesn't accept this description."),
        _ if message.is_empty() => Bad::Final(Fail::Said(format!("YouTube refused the video (error {status})."))),
        _ => Bad::Final(Fail::Said(format!("YouTube refused the video: {message}"))),
    }
}
const QUOTA: &str = "VSHUB Clips has used up its YouTube uploads for today, which everyone using the app shares. Try again tomorrow.";

fn http() -> Result<Client, Fail> {
    // The updater brings ring for TLS; whoever is first sets it for both.
    let _ = rustls::crypto::ring::default_provider().install_default();
    Client::builder()
        .user_agent(concat!("VSHUB-Clips/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(60))
        // An answer that sends us elsewhere is never expected, and would take the token along.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| Fail::Said(format!("Couldn't get ready to connect: {e}")))
}

fn form(fields: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
}

fn random() -> Result<String, Fail> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| Fail::Said(format!("Windows gave no random numbers: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

// ------------------------------------------------------------- connecting

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    scope: String,
}

struct Access {
    token: String,
    until: Instant,
}

/// Lets the player connect their channel: `open` shows Google's page in the
/// browser, and this waits until they're done there.
pub fn connect(config: &Config, vault: &dyn Vault, open: &dyn Fn(&str) -> Result<(), String>, cancelled: &dyn Fn() -> bool) -> Result<(), Fail> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.set_nonblocking(true).map(|_| l));
    let Ok(listener) = listener else { return said("Couldn't get ready for Google's answer. Is a security program blocking VSHUB Clips?") };
    let port = listener.local_addr().map_err(|e| Fail::Said(e.to_string()))?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let (state, verifier) = (random()?, random()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let page = format!(
        "{}?{}",
        config.auth_url,
        form(&[
            ("client_id", &config.client_id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
            // Always ask which account, and always hand out a refresh token.
            ("prompt", "select_account consent"),
        ])
    );
    open(&page).map_err(|e| Fail::Said(format!("Couldn't open your browser: {e}")))?;
    let code = wait_for_code(&listener, &state, Instant::now() + config.sign_in, cancelled)?;
    drop(listener);

    let http = http()?;
    let mut fields = vec![("client_id", config.client_id.as_str()), ("code", &code), ("code_verifier", &verifier), ("grant_type", "authorization_code"), ("redirect_uri", &redirect)];
    fields.extend(config.client_secret.as_deref().map(|s| ("client_secret", s)));
    let tokens = match ask_tokens(config, &http, &fields) {
        Ok(t) => t,
        Err(Bad::Final(f)) => return Err(f),
        Err(_) => return said("Couldn't reach Google to finish connecting. Try again."),
    };
    // The player can untick a permission on Google's page.
    let allowed = tokens.scope.split(' ').any(|s| s == SCOPE);
    let Some(refresh) = tokens.refresh_token.filter(|_| allowed) else {
        revoke(config, &http, &tokens.access_token);
        return said("VSHUB Clips needs the permission to upload videos. Connect again and leave it ticked on Google's page.");
    };
    if cancelled() {
        revoke(config, &http, &refresh);
        return Err(Fail::Cancelled);
    }
    if let Err(e) = vault.save(&refresh) {
        revoke(config, &http, &refresh);
        return said(format!("Windows couldn't store the connection: {e}"));
    }
    log::info!("youtube: connected");
    Ok(())
}

/// Waits for the browser to come back with Google's answer to `state`.
fn wait_for_code(listener: &TcpListener, state: &str, until: Instant, cancelled: &dyn Fn() -> bool) -> Result<String, Fail> {
    loop {
        if cancelled() {
            return Err(Fail::Cancelled);
        }
        if Instant::now() > until {
            return said("Nothing came back from Google. Connect again when you're ready.");
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(60));
            continue;
        };
        let answer = asked_path(&mut stream).and_then(|p| answer_in(&p, state));
        let (code, text) = match &answer {
            Some(Ok(_)) => ("200 OK", "Almost done. Go back to VSHUB Clips; you can close this tab."),
            Some(Err(_)) => ("200 OK", "Nothing was connected. Go back to VSHUB Clips; you can close this tab."),
            None => ("404 Not Found", "There's nothing here."),
        };
        let body = format!("<!doctype html><meta charset=utf-8><title>VSHUB Clips</title><body style=\"font:18px system-ui;display:grid;place-items:center;height:90vh;margin:0\"><p>{text}</p>");
        let _ = write!(stream, "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}", body.len());
        match answer {
            Some(Ok(code)) => return Ok(code),
            Some(Err(e)) if e == "access_denied" => return said("You didn't allow VSHUB Clips to upload, so nothing was connected."),
            Some(Err(e)) => {
                log::warn!("youtube: sign-in failed");
                return said(format!("Google didn't connect the channel ({e})."));
            }
            None => {}
        }
    }
}

/// The path a browser asks for, from the first line of its request.
fn asked_path(stream: &mut TcpStream) -> Option<String> {
    // On Windows it takes over the listener's not waiting.
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    let (mut got, mut buf) = (Vec::new(), [0u8; 2048]);
    while !got.windows(4).any(|w| w == b"\r\n\r\n") && got.len() < 32 * 1024 {
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    let line = String::from_utf8_lossy(&got).lines().next()?.to_string();
    let mut words = line.split(' ');
    (words.next() == Some("GET")).then(|| words.next().map(str::to_string)).flatten()
}

/// Google's code or error in that path; None if it isn't the answer to `state`.
fn answer_in(path: &str, state: &str) -> Option<Result<String, String>> {
    let (at, query) = path.split_once('?')?;
    let get = |k: &str| url::form_urlencoded::parse(query.as_bytes()).find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if at != "/" || get("state")? != state {
        return None;
    }
    match (get("code"), get("error")) {
        (Some(c), None) => Some(Ok(c)),
        (_, Some(e)) => Some(Err(e.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect())),
        _ => None,
    }
}

fn ask_tokens(config: &Config, http: &Client, fields: &[(&str, &str)]) -> Result<Tokens, Bad> {
    let r = http.post(&config.token_url).header(CONTENT_TYPE, "application/x-www-form-urlencoded").body(form(fields)).send().map_err(no_answer)?;
    let status = r.status();
    if status.is_success() {
        return r.json().map_err(|_| Bad::Final(Fail::Said("Google's answer couldn't be read.".into())));
    }
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(Bad::Again(None));
    }
    let body: Value = r.json().unwrap_or_default();
    let error: String = body["error"].as_str().unwrap_or("unknown").chars().take(60).collect();
    log::warn!("youtube: no token: {status} {error}");
    Err(if error == "invalid_grant" { Bad::Token } else { Bad::Final(Fail::Said(format!("Google refused the connection ({error})."))) })
}

/// Trades the kept refresh token for an access token.
fn access(config: &Config, http: &Client, vault: &dyn Vault) -> Result<Access, Bad> {
    let Some(refresh) = vault.load() else { return Err(Fail::Said("Connect your YouTube channel first.".into()).into()) };
    let mut fields = vec![("client_id", config.client_id.as_str()), ("refresh_token", &refresh), ("grant_type", "refresh_token")];
    fields.extend(config.client_secret.as_deref().map(|s| ("client_secret", s)));
    match ask_tokens(config, http, &fields) {
        Ok(t) => Ok(Access { token: t.access_token, until: Instant::now() + Duration::from_secs(t.expires_in.saturating_sub(120)) }),
        // Taken back on Google's side, or too old: it's of no use anymore.
        Err(Bad::Token) => {
            let _ = vault.clear();
            Err(Fail::Said(RECONNECT.into()).into())
        }
        Err(e) => Err(e),
    }
}

fn revoke(config: &Config, http: &Client, token: &str) -> bool {
    let r = http.post(&config.revoke_url).header(CONTENT_TYPE, "application/x-www-form-urlencoded").body(form(&[("token", token)])).send();
    // 400: it wasn't valid anymore.
    r.is_ok_and(|r| r.status().is_success() || r.status().as_u16() == 400)
}

/// Forgets the channel, here and at Google. False if Google couldn't be told.
pub fn disconnect(config: &Config, vault: &dyn Vault) -> Result<bool, Fail> {
    let token = vault.load();
    vault.clear().map_err(|e| Fail::Said(format!("Windows couldn't forget the connection: {e}")))?;
    let told = match token {
        Some(t) => http().is_ok_and(|h| revoke(config, &h, &t)),
        None => true,
    };
    log::info!("youtube: disconnected (Google told: {told})");
    Ok(told)
}

// ------------------------------------------------------------- publishing

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Private,
    Unlisted,
    Public,
}

/// What the player filled in. It goes out as it is, with nothing added.
#[derive(Debug, Clone, Deserialize)]
pub struct Post {
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
    pub made_for_kids: bool,
}

impl Post {
    /// YouTube's rules for the texts, so it won't refuse them after an upload.
    fn check(&self) -> Result<(), Fail> {
        let title = self.title.trim();
        if title.is_empty() {
            return said("Give the video a title.");
        }
        if title.encode_utf16().count() > 100 {
            return said("The title can have up to 100 characters.");
        }
        if self.description.len() > 5000 {
            return said("The description is too long for YouTube.");
        }
        if title.contains(['<', '>']) || self.description.contains(['<', '>']) {
            return said("YouTube doesn't allow < and > in the title or description.");
        }
        Ok(())
    }

    fn body(&self) -> Value {
        // Always with the visibility: YouTube makes a video public without it.
        let visibility = match self.visibility {
            Visibility::Private => "private",
            Visibility::Unlisted => "unlisted",
            Visibility::Public => "public",
        };
        json!({
            "snippet": { "title": self.title.trim(), "description": self.description, "categoryId": GAMING },
            "status": { "privacyStatus": visibility, "selfDeclaredMadeForKids": self.made_for_kids },
        })
    }
}

/// A finished upload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Video {
    pub id: String,
    pub channel: String,
    /// What YouTube made it, which a channel's settings can change.
    pub visibility: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// How much YouTube has, 0 to 1.
    Sending(f64),
    /// The connection is gone; it's tried again.
    Waiting(f64),
}

/// The page of a video, if that's an id YouTube could have given out.
pub fn video_url(id: &str) -> Option<String> {
    let ok = (6..=20).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    ok.then(|| format!("https://www.youtube.com/watch?v={id}"))
}

/// Part of a file on its way out. Counts what went, and ends when told to.
struct Piece {
    file: std::io::Take<File>,
    went: Arc<AtomicU64>,
    quit: Arc<AtomicBool>,
}

impl Read for Piece {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.quit.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("stopped"));
        }
        let n = self.file.read(buf)?;
        self.went.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// What YouTube says about an upload under way.
enum Got {
    All(Video),
    /// It has this many bytes.
    Some(u64),
    /// It doesn't know the upload anymore.
    Lost,
}

struct Upload<'a> {
    config: &'a Config,
    http: Client,
    vault: &'a dyn Vault,
    access: Option<Access>,
    file: &'a Path,
    size: u64,
    stop: Arc<AtomicBool>,
    /// The end of the file went out, and no answer has come yet.
    all_out: bool,
}

impl Upload<'_> {
    fn token(&mut self) -> Result<String, Bad> {
        if self.access.as_ref().is_none_or(|a| Instant::now() >= a.until) {
            self.access = Some(access(self.config, &self.http, self.vault)?);
        }
        Ok(self.access.as_ref().map(|a| a.token.clone()).unwrap_or_default())
    }

    /// Waits for an answer, but not when the player stops the upload or nothing
    /// moves anymore. `went` says how far the request is.
    fn answer(&self, request: RequestBuilder, went: &dyn Fn() -> u64) -> Result<Response, Bad> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(request.send());
        });
        let mut moved = (Instant::now(), went());
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(r) => return r.map_err(no_answer),
                Err(RecvTimeoutError::Disconnected) => return Err(Bad::Again(None)),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = went();
            if now != moved.1 {
                moved = (Instant::now(), now);
            }
            if self.stop.load(Ordering::Relaxed) || moved.0.elapsed() > self.config.stall {
                return Err(Bad::Again(None));
            }
        }
    }

    /// Announces the video. Returns the address to send it to.
    fn start(&mut self, post: &Post) -> Result<String, Bad> {
        let token = self.token()?;
        let request = self
            .http
            .post(format!("{}?uploadType=resumable&part=snippet,status", self.config.upload_url))
            .bearer_auth(token)
            .header(CONTENT_TYPE, "application/json; charset=UTF-8")
            .header("X-Upload-Content-Length", self.size)
            .header("X-Upload-Content-Type", "video/mp4")
            .body(post.body().to_string());
        let r = self.answer(request, &|| 0)?;
        if !r.status().is_success() {
            return Err(refused(r));
        }
        let to = r.headers().get(LOCATION).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        // The token goes along to that address, so it has to be the same place.
        let origin = |u: &str| url::Url::parse(u).ok().map(|u| u.origin());
        if origin(&to).is_none() || origin(&to) != origin(&self.config.upload_url) {
            return Err(Fail::Said("YouTube's answer couldn't be read.".into()).into());
        }
        Ok(to)
    }

    /// Sends the piece that starts at `from`.
    fn send(&mut self, to: &str, from: u64, progress: &mut dyn FnMut(Progress)) -> Result<Got, Bad> {
        let token = self.token()?;
        let len = self.config.piece.min(self.size - from);
        let gone = |e: std::io::Error| Bad::Final(Fail::Said(format!("The clip's file can't be read: {e}")));
        let mut file = File::open(self.file).map_err(gone)?;
        if file.metadata().map_err(gone)?.len() != self.size {
            return Err(Fail::Said("The clip's file changed during the upload. Try again.".into()).into());
        }
        file.seek(SeekFrom::Start(from)).map_err(gone)?;
        let (went, quit) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let body = Body::sized(Piece { file: file.take(len), went: went.clone(), quit: quit.clone() }, len);
        let request = self
            .http
            .put(to)
            // Long enough for a slow line; a dead one ends here at the latest.
            .timeout(Duration::from_secs(5 * 60))
            .bearer_auth(token)
            .header(CONTENT_TYPE, "video/mp4")
            .header(CONTENT_RANGE, format!("bytes {from}-{}/{}", from + len - 1, self.size))
            .body(body);
        let progress = std::cell::RefCell::new(progress);
        let r = self.answer(request, &|| {
            let n = went.load(Ordering::Relaxed);
            (progress.borrow_mut())(Progress::Sending((from + n) as f64 / self.size as f64));
            n
        });
        // Whatever comes next, this one sends nothing more.
        quit.store(true, Ordering::Relaxed);
        self.all_out = from + went.load(Ordering::Relaxed) >= self.size;
        self.got(r?)
    }

    /// Asks how much of the video has arrived.
    fn ask(&mut self, to: &str) -> Result<Got, Bad> {
        let token = self.token()?;
        let request = self.http.put(to).bearer_auth(token).header(CONTENT_LENGTH, 0).header(CONTENT_RANGE, format!("bytes */{}", self.size));
        self.got(self.answer(request, &|| 0)?)
    }

    fn got(&self, r: Response) -> Result<Got, Bad> {
        match r.status().as_u16() {
            200 | 201 => {
                // It's up. An answer that can't be read doesn't change that.
                let v: Value = r.json().unwrap_or_default();
                let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
                Ok(Got::All(Video { id: text(&v["id"]), channel: text(&v["snippet"]["channelTitle"]), visibility: text(&v["status"]["privacyStatus"]) }))
            }
            308 => {
                let last = r.headers().get(RANGE).and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit_once('-')?.1.trim().parse::<u64>().ok());
                let have = last.map_or(0, |n| n + 1);
                // All of it, but no video yet: ask again.
                if have >= self.size { Err(Bad::Again(None)) } else { Ok(Got::Some(have)) }
            }
            404 | 410 => Ok(Got::Lost),
            _ => Err(refused(r)),
        }
    }
}

/// Uploads a video file to the connected channel. Only ever called because the
/// player pressed Publish. `stop` ends it, and then there's no video.
pub fn publish(config: &Config, vault: &dyn Vault, post: &Post, file: &Path, progress: &mut dyn FnMut(Progress), stop: Arc<AtomicBool>) -> Result<Video, Fail> {
    post.check()?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return said("The clip's file is gone.");
    }
    let mut up = Upload { config, http: http()?, vault, access: None, file, size, stop: stop.clone(), all_out: false };
    let (mut to, mut have) = (None::<String>, 0u64);
    // `unsure`: something went wrong, so ask before sending more.
    let (mut unsure, mut restarted, mut new_token) = (false, false, false);
    let mut trouble: Option<(Instant, u32)> = None;
    log::info!("youtube: uploading {size} bytes");
    loop {
        if stop.load(Ordering::Relaxed) {
            // Too late to stop what may be there already.
            return if up.all_out { said(MAYBE) } else { Err(Fail::Cancelled) };
        }
        let step = match &to {
            None => up.start(post).map(|u| {
                to = Some(u);
                Got::Some(0)
            }),
            Some(u) if unsure => up.ask(u),
            Some(u) => up.send(u, have, progress),
        };
        match step {
            Ok(Got::All(v)) => {
                log::info!("youtube: published as {}", v.visibility);
                return Ok(v);
            }
            Ok(Got::Some(n)) => {
                // Only getting further ends the trouble, not an answer alone.
                if n > have || !unsure {
                    trouble = None;
                }
                (have, unsure, new_token) = (n, false, false);
                up.all_out = false;
                progress(Progress::Sending(have as f64 / size as f64));
            }
            // Once from the start again, unless that could make a second video.
            Ok(Got::Lost) if up.all_out => return said(MAYBE),
            Ok(Got::Lost) if restarted => return said("YouTube lost the upload. Try again later."),
            Ok(Got::Lost) => (to, have, unsure, restarted) = (None, 0, false, true),
            Err(Bad::Token) if new_token => {
                return said(RECONNECT);
            }
            Err(Bad::Token) => (up.access, new_token, unsure) = (None, true, to.is_some()),
            Err(Bad::Final(f)) => return Err(f),
            Err(Bad::Again(after)) => {
                if stop.load(Ordering::Relaxed) {
                    continue;
                }
                unsure = to.is_some();
                let (since, tries) = trouble.unwrap_or((Instant::now(), 0));
                if since.elapsed() > config.give_up {
                    return said(if up.all_out { MAYBE } else { "The connection was gone for too long. Nothing was published. Try again when it's back." });
                }
                trouble = Some((since, tries + 1));
                progress(Progress::Waiting(have as f64 / size as f64));
                let wait = after.unwrap_or(config.first_wait * 2u32.pow(tries.min(5))).min(Duration::from_secs(60));
                let until = Instant::now() + wait;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50).min(wait));
                }
            }
        }
    }
}
const MAYBE: &str = "All of the video was sent, but YouTube didn't confirm it. Look in YouTube Studio before you try again, or it could end up there twice.";

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Memory(Mutex<Option<String>>);
    impl Vault for Memory {
        fn load(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
        fn save(&self, token: &str) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(token.into());
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }
    fn connected() -> Memory {
        Memory(Mutex::new(Some("refresh-1".into())))
    }

    /// A request the stand-in got.
    #[derive(Clone, Debug)]
    struct Asked {
        path: String,
        head: String,
        body: Vec<u8>,
    }
    impl Asked {
        fn header(&self, name: &str) -> Option<String> {
            self.head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string()))
        }
        fn fields(&self) -> std::collections::HashMap<String, String> {
            url::form_urlencoded::parse(&self.body).into_owned().collect()
        }
    }

    /// How the stand-in misbehaves, once each, in order, on pieces of the video.
    #[derive(Clone, Copy, PartialEq)]
    enum Trick {
        /// Takes this much of the piece, then hangs up.
        Cut(usize),
        /// Takes the piece, but its answer never arrives.
        Mute,
        /// Takes the piece and never answers nor hangs up.
        Hang,
        Status(u16),
    }

    #[derive(Default)]
    struct Server {
        asked: Vec<Asked>,
        got: Vec<u8>,
        tricks: Vec<Trick>,
        /// Answers instead of starting an upload.
        start: Vec<(u16, String)>,
        token: Option<(u16, String)>,
        videos: usize,
        starts: usize,
        /// Everything after the first trick fails.
        down: bool,
    }

    /// Google and YouTube, as far as they matter here, on this computer.
    fn server(setup: Server) -> (Config, Arc<Mutex<Server>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let s = Arc::new(Mutex::new(setup));
        let (s2, b2) = (s.clone(), base.clone());
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (s, b) = (s2.clone(), b2.clone());
                std::thread::spawn(move || serve(c, &s, &b));
            }
        });
        let mut c = Config::new("id.apps", Some("shh"), "https://example.com/privacy").at(&base);
        (c.first_wait, c.give_up, c.stall, c.sign_in) = (Duration::from_millis(5), Duration::from_millis(400), Duration::from_millis(400), Duration::from_secs(5));
        c.piece = 256 * 1024;
        (c, s)
    }

    fn serve(mut c: TcpStream, s: &Mutex<Server>, base: &str) {
        let mut got = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        let end = loop {
            if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            match c.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => return,
            }
        };
        let head = String::from_utf8_lossy(&got[..end]).into_owned();
        let mut a = Asked { path: head.split(' ').nth(1).unwrap().into(), head, body: got[end..].to_vec() };
        let len: usize = a.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let sends = a.path == "/session" && len > 0;
        let trick = if sends { let mut s = s.lock().unwrap(); if s.tricks.is_empty() { None } else { Some(s.tricks.remove(0)) } } else { None };
        let most = if let Some(Trick::Cut(n)) = trick { n.min(len) } else { len };
        while a.body.len() < most {
            match c.read(&mut buf) {
                Ok(n) if n > 0 => a.body.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        a.body.truncate(most);
        let mut s = s.lock().unwrap();
        s.asked.push(a.clone());
        let mut say = |code: u16, head: &str, body: &str| {
            let _ = write!(c, "HTTP/1.1 {code} X\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        };
        match a.path.split('?').next().unwrap() {
            "/token" => {
                let (code, body) = s.token.clone().unwrap_or((200, format!(r#"{{"access_token":"access","expires_in":3600,"refresh_token":"refresh-1","scope":"{SCOPE}"}}"#)));
                say(code, "", &body)
            }
            "/revoke" => say(200, "", "{}"),
            "/upload" => {
                if !s.start.is_empty() {
                    let (code, body) = s.start.remove(0);
                    return say(code, "", &body);
                }
                s.starts += 1;
                s.got.clear();
                say(200, &format!("Location: {base}/session\r\n"), "")
            }
            "/session" => {
                let range = a.header("content-range").unwrap();
                let total: usize = range.rsplit_once('/').unwrap().1.parse().unwrap();
                if s.down && !sends {
                    return;
                }
                match trick {
                    Some(Trick::Status(code)) => return say(code, "", ""),
                    _ if sends => {
                        let from: usize = range["bytes ".len()..].split('-').next().unwrap().parse().unwrap();
                        assert_eq!(from, s.got.len(), "pieces follow each other");
                        s.got.extend_from_slice(&a.body);
                    }
                    _ => {}
                }
                match trick {
                    Some(Trick::Cut(_) | Trick::Mute) => return,
                    Some(Trick::Hang) => {
                        drop(s);
                        std::thread::sleep(Duration::from_secs(2));
                        return;
                    }
                    _ => {}
                }
                if s.got.len() == total {
                    s.videos = 1;
                    say(200, "", r#"{"id":"abcDEF123-_","snippet":{"channelTitle":"Ranger"},"status":{"privacyStatus":"private"}}"#)
                } else {
                    let have = if s.got.is_empty() { String::new() } else { format!("Range: bytes=0-{}\r\n", s.got.len() - 1) };
                    say(308, &have, "")
                }
            }
            _ => say(404, "", ""),
        }
    }

    fn clip(name: &str, len: usize) -> (std::path::PathBuf, Vec<u8>) {
        let p = std::env::temp_dir().join(format!("vshub-youtube-{name}-{}.mp4", std::process::id()));
        let bytes: Vec<u8> = (0..len).map(|i| (i * 7 + i / 251) as u8).collect();
        std::fs::write(&p, &bytes).unwrap();
        (p, bytes)
    }
    fn post() -> Post {
        Post { title: " Team wipe & \"more\" ".into(), description: "Zwölf\nlines".into(), visibility: Visibility::Private, made_for_kids: false }
    }
    fn go(name: &str, len: usize, setup: Server) -> (Result<Video, Fail>, Arc<Mutex<Server>>, Vec<Progress>, bool) {
        let (config, s) = server(setup);
        let (file, bytes) = clip(name, len);
        let mut seen = Vec::new();
        let r = publish(&config, &connected(), &post(), &file, &mut |p| seen.push(p), Default::default());
        let _ = std::fs::remove_file(file);
        let whole = s.lock().unwrap().got == bytes;
        (r, s, seen, whole)
    }
    fn message(r: Result<Video, Fail>) -> String {
        r.unwrap_err().to_string()
    }
    const MB: usize = 1024 * 1024;

    #[test]
    fn uploads_in_pieces_with_what_the_player_wrote() {
        let (r, s, seen, whole) = go("plain", MB + 5, Server::default());
        assert_eq!(r.unwrap(), Video { id: "abcDEF123-_".into(), channel: "Ranger".into(), visibility: "private".into() });
        assert!(whole);
        let s = s.lock().unwrap();
        let start = s.asked.iter().find(|a| a.path.starts_with("/upload")).unwrap();
        assert_eq!(start.path, "/upload?uploadType=resumable&part=snippet,status");
        assert_eq!(start.header("authorization").as_deref(), Some("Bearer access"));
        assert_eq!(start.header("x-upload-content-length"), Some((MB + 5).to_string()));
        let body: Value = serde_json::from_slice(&start.body).unwrap();
        assert_eq!(body, json!({"snippet": {"title": "Team wipe & \"more\"", "description": "Zwölf\nlines", "categoryId": "20"}, "status": {"privacyStatus": "private", "selfDeclaredMadeForKids": false}}));
        assert_eq!(s.asked.iter().filter(|a| a.path == "/session").count(), 5);
        assert!(seen.iter().all(|p| matches!(p, Progress::Sending(_))));
    }

    #[test]
    fn goes_on_where_a_dropped_connection_left_off() {
        for (name, trick) in [("cut", Trick::Cut(100_000)), ("cut0", Trick::Cut(0)), ("mute", Trick::Mute), ("hang", Trick::Hang), ("503", Trick::Status(503))] {
            let (r, s, seen, whole) = go(name, 3 * MB / 2, Server { tricks: vec![trick, trick], ..Default::default() });
            assert!(r.is_ok() && whole, "{name}: {r:?}");
            assert!(seen.iter().any(|p| matches!(p, Progress::Waiting(_))), "{name}");
            assert_eq!(s.lock().unwrap().starts, 1, "{name}");
        }
    }

    #[test]
    fn a_lost_last_answer_doesnt_make_a_second_video() {
        let (r, s, _, whole) = go("last", 1000, Server { tricks: vec![Trick::Mute], ..Default::default() });
        assert!(r.is_ok() && whole);
        let s = s.lock().unwrap();
        assert_eq!((s.starts, s.videos), (1, 1));
        // And when YouTube can't be asked, that's what it says.
        let (r, ..) = go("last-down", 1000, Server { tricks: vec![Trick::Mute], down: true, ..Default::default() });
        assert_eq!(message(r), MAYBE);
        let (r, ..) = go("down", MB, Server { tricks: vec![Trick::Cut(10)], down: true, ..Default::default() });
        assert!(message(r).contains("Nothing was published"));
    }

    #[test]
    fn starts_over_once_when_youtube_lost_the_upload() {
        let (r, s, _, whole) = go("lost", MB, Server { tricks: vec![Trick::Status(404)], ..Default::default() });
        assert!(r.is_ok() && whole);
        assert_eq!(s.lock().unwrap().starts, 2);
        let (r, ..) = go("lost2", MB, Server { tricks: vec![Trick::Status(404); 2], ..Default::default() });
        assert!(message(r).contains("lost the upload"));
    }

    #[test]
    fn an_old_token_is_replaced_once() {
        let (r, s, ..) = go("401", MB, Server { tricks: vec![Trick::Status(401)], ..Default::default() });
        assert!(r.is_ok(), "{r:?}");
        let n = s.lock().unwrap().asked.iter().filter(|a| a.path == "/token").count();
        assert_eq!(n, 2);
    }

    #[test]
    fn says_why_youtube_refuses() {
        let no = |reason: &str, message: &str| format!(r#"{{"error":{{"code":403,"message":"{message}","errors":[{{"reason":"{reason}"}}]}}}}"#);
        for (code, reason, text, says) in [(403, "quotaExceeded", "", "used up its YouTube uploads"), (429, "rateLimitExceeded", "Quota exceeded for quota metric 'Video uploads' and limit 'Video uploads per day'", "used up its YouTube uploads"), (400, "uploadLimitExceeded", "", "limit for uploads"), (401, "youtubeSignupRequired", "", "no YouTube channel yet"), (403, "forbidden", "Nope", "refused the video: Nope")] {
            let (r, s, ..) = go(reason, 1000, Server { start: vec![(code, no(reason, text))], ..Default::default() });
            assert!(message(r).contains(says), "{reason}");
            assert_eq!(s.lock().unwrap().starts, 0);
        }
        // Too many at once goes by itself.
        let (r, ..) = go("busy", 1000, Server { start: vec![(403, no("rateLimitExceeded", ""))], ..Default::default() });
        assert!(r.is_ok());
    }

    #[test]
    fn stopping_leaves_no_video() {
        let (config, s) = server(Server { tricks: vec![Trick::Cut(5), Trick::Cut(5), Trick::Cut(5)], ..Default::default() });
        let (file, _) = clip("stop", MB);
        let stop = Arc::new(AtomicBool::new(false));
        let r = publish(&config, &connected(), &post(), &file, &mut |p| if matches!(p, Progress::Waiting(_)) { stop.store(true, Ordering::Relaxed) }, stop.clone());
        assert_eq!(r, Err(Fail::Cancelled));
        assert_eq!(s.lock().unwrap().videos, 0);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_connection_taken_back_at_google_is_forgotten() {
        let (config, s) = server(Server { token: Some((400, r#"{"error":"invalid_grant"}"#.into())), ..Default::default() });
        let ((file, _), vault) = (clip("gone", 10), connected());
        assert_eq!(message(publish(&config, &vault, &post(), &file, &mut |_| {}, Default::default())), RECONNECT);
        assert_eq!((vault.load(), s.lock().unwrap().starts), (None, 0));
        assert!(message(publish(&config, &vault, &post(), &file, &mut |_| {}, Default::default())).contains("Connect your YouTube channel"));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn texts_youtube_would_refuse_never_go_out() {
        let with = |title: &str, description: &str| Post { title: title.into(), description: description.into(), ..post() }.check().is_ok();
        assert!(with(&"ä".repeat(100), &"a".repeat(5000)));
        assert!(!with("  ", "") && !with(&"a".repeat(101), "") && !with("a", &"ä".repeat(2501)) && !with("a <b>", "") && !with("a", "x > y"));
    }

    fn get(at: &str, path: &str) -> String {
        let mut c = TcpStream::connect(at.trim_start_matches("http://")).unwrap();
        write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        out
    }
    /// Stands in for the player in the browser: `answer` gets the state.
    fn sign_in(config: &Config, vault: &Memory, answer: fn(&str) -> String) -> Result<(), Fail> {
        let open = move |page: &str| {
            let q: std::collections::HashMap<_, _> = url::Url::parse(page).unwrap().query_pairs().into_owned().collect();
            assert_eq!((q["scope"].as_str(), q["code_challenge_method"].as_str(), q["client_id"].as_str()), (SCOPE, "S256", "id.apps"));
            std::thread::spawn(move || {
                let at = &q["redirect_uri"];
                assert!(at.starts_with("http://127.0.0.1:"));
                // Browsers also open connections they don't use and ask for icons.
                drop(TcpStream::connect(at.trim_start_matches("http://")));
                assert!(get(at, "/favicon.ico").starts_with("HTTP/1.1 404"));
                assert!(get(at, "/?code=evil&state=guess").starts_with("HTTP/1.1 404"));
                assert!(get(at, &answer(&q["state"])).starts_with("HTTP/1.1 200"));
            });
            Ok(())
        };
        connect(config, vault, &open, &|| false)
    }

    #[test]
    fn connects_and_disconnects() {
        let (config, s) = server(Server::default());
        let vault = Memory::default();
        sign_in(&config, &vault, |st| format!("/?state={st}&code=4%2Fabc")).unwrap();
        assert_eq!(vault.load().as_deref(), Some("refresh-1"));
        let f = s.lock().unwrap().asked[0].fields();
        assert_eq!((f["code"].as_str(), f["grant_type"].as_str(), f["client_secret"].as_str()), ("4/abc", "authorization_code", "shh"));
        assert!(f["code_verifier"].len() >= 43);
        assert_eq!(disconnect(&config, &vault), Ok(true));
        assert_eq!(vault.load(), None);
        assert_eq!(s.lock().unwrap().asked[1].fields()["token"], "refresh-1");
    }

    #[test]
    fn a_refused_or_unticked_permission_keeps_nothing() {
        let (config, _) = server(Server::default());
        let vault = Memory::default();
        assert!(sign_in(&config, &vault, |st| format!("/?error=access_denied&state={st}")).unwrap_err().to_string().contains("didn't allow"));
        let (config, s) = server(Server { token: Some((200, r#"{"access_token":"a","expires_in":3600,"refresh_token":"r","scope":"openid"}"#.into())), ..Default::default() });
        assert!(sign_in(&config, &vault, |st| format!("/?code=x&state={st}")).unwrap_err().to_string().contains("leave it ticked"));
        assert_eq!(s.lock().unwrap().asked.last().unwrap().path, "/revoke");
        assert_eq!(vault.load(), None);
        assert_eq!(connect(&config, &vault, &|_| Ok(()), &|| true), Err(Fail::Cancelled));
    }

    #[test]
    fn hidden_until_a_build_is_set_up() {
        let made = |id, privacy, test| Config::from_build(id, Some(""), privacy, test);
        assert!(made(None, Some("https://a.b/c"), None).is_none() && made(Some(" "), Some("https://a.b/c"), None).is_none());
        assert!(made(Some("id"), None, None).is_none() && made(Some("id"), Some("http://a.b"), None).is_none());
        assert!(made(Some("id"), Some("https://a.b"), Some("http://evil.example")).is_none());
        assert!(made(Some("id"), Some("https://a.b"), Some("http://127.0.0.1:9")).unwrap().test);
        let c = made(Some("id"), Some("https://a.b"), None).unwrap();
        assert!(!c.test && c.client_secret.is_none() && c.upload_url.starts_with("https://www.googleapis.com/"));
    }

    /// By hand, with a connection: the real Google answers, and turns away an
    /// id that doesn't exist. Nothing is signed in or uploaded.
    #[test]
    #[ignore]
    fn reaches_google() {
        let config = Config::new("nobody.apps.googleusercontent.com", Some("nothing"), "https://example.com");
        let (file, _) = clip("google", 10);
        let r = message(publish(&config, &connected(), &post(), &file, &mut |_| {}, Default::default()));
        let _ = std::fs::remove_file(file);
        assert!(r.contains("Google refused the connection (invalid_client)"), "{r}");
    }

    #[test]
    fn links_only_to_videos() {
        assert_eq!(video_url("abcDEF123-_").as_deref(), Some("https://www.youtube.com/watch?v=abcDEF123-_"));
        for bad in ["", "a&b=cdefg", "../../x", "abc def ghi"] {
            assert_eq!(video_url(bad), None);
        }
    }
}
